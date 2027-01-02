//! Dims the picture of an effect while the effect is turned down.

use std::time::{Duration, Instant};

use fq_devices::make_way::MOST_DB;
use fq_engine::meter::Reading;
use fq_ui::{
    graph::Graph,
    tree::{Tree, WidgetId},
};

/// The sound comes in blocks, so some frames bring none. A picture waits this long for more, so
/// that it never flickers.
const WAIT: Duration = Duration::from_millis(100);
/// After that, how long it takes to get most of its light back.
const FADE_SECONDS: f32 = 0.05;
/// Too little to see, from 0 to 1.
const HARDLY: f32 = 0.005;

/// How dim a picture is.
pub struct Dimming {
    picture: WidgetId,
    /// From 0 to 1.
    dim: f32,
    /// When it last heard anything, and when it was last asked.
    heard: Option<Instant>,
    asked: Option<Instant>,
}

impl Dimming {
    pub fn new(picture: WidgetId) -> Self {
        Self {
            picture,
            dim: 0.0,
            heard: None,
            asked: None,
        }
    }

    /// Takes what the effect did since the last call, or `None` if it is off. Returns whether
    /// that is a change.
    pub fn follow(&mut self, tree: &mut Tree, reading: Option<Reading>, now: Instant) -> bool {
        let since = self
            .asked
            .map_or(Duration::ZERO, |asked| now.saturating_duration_since(asked));
        self.asked = Some(now);
        let waits = self
            .heard
            .is_some_and(|heard| now.saturating_duration_since(heard) < WAIT);
        match reading {
            Some(reading) if reading != Reading::default() => {
                self.heard = Some(now);
                self.dim = (reading.down_db / MOST_DB).clamp(0.0, 1.0);
            }
            Some(_) if waits => {}
            _ => self.dim *= (-since.as_secs_f32() / FADE_SECONDS).exp(),
        }
        if self.dim < HARDLY {
            self.dim = 0.0;
        }
        self.show(tree)
    }

    /// Lights it up at once. Returns whether that is a change.
    pub fn rest(&mut self, tree: &mut Tree) -> bool {
        *self = Self::new(self.picture);
        self.show(tree)
    }

    pub fn is_dim(&self) -> bool {
        self.dim > 0.0
    }

    fn show(&self, tree: &mut Tree) -> bool {
        let graph = tree.get_mut::<Graph>(self.picture);
        graph.is_some_and(|graph| graph.set_dim(self.dim))
    }
}
