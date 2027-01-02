//! Turns the lines of a song into what the engine plays.
//!
//! A control has the value that someone set by hand, or else that of its line, or else the one
//! that the song stores. See [`fq_engine::automation`].

use std::collections::BTreeMap;
use std::sync::Arc;

use fq_engine::automation::{
    Automated, AutomatedChannel, AutomationControls, Line, LinePoint, Rest, Source,
};
pub use fq_engine::automation::{Scale, bent};
use fq_engine::channel::Channel;
use fq_engine::device::{Curve, Device, ParameterId};
use fq_engine::song_time::SongTime;
use fq_model::ControlId;
use fq_model::automation::{self, Lines, Owner, Target, mix_values};
use fq_time::TICKS_PER_QUARTER;

use crate::row::Controls;

/// The values that someone set by hand on controls that have a line. Each line waits. They are
/// no part of the song.
pub type Hands = BTreeMap<Target, f32>;

/// How the line of a track's or a pad's own control moves, or `None` if it has no such control.
pub fn mix_scale(control: ControlId) -> Option<Scale> {
    let values = mix_values(control)?;
    Some(Scale::Number {
        min: *values.start(),
        max: *values.end(),
        curve: Curve::Linear,
    })
}

/// A line of the song as the engine plays it, so that whoever draws it shows what is heard.
/// `None` if it has no points.
pub fn playable(line: &automation::Line, scale: Scale) -> Option<Line> {
    let points = line.points().iter().map(|point| LinePoint {
        place: place(point.tick),
        value: point.value,
        bend: point.bend,
        hold: point.hold,
    });
    Line::new(points, scale)
}

/// A time in ticks as the engine counts it.
pub fn place(tick: i64) -> f64 {
    tick as f64 / TICKS_PER_QUARTER as f64
}

/// What one control was last told to follow.
#[derive(Clone, PartialEq)]
enum Given {
    Hand(f32),
    Line(automation::Line),
}

/// Keeps a device or a channel in the engine following the lines of its owner.
pub(crate) struct Follows {
    controls: AutomationControls,
    given: Vec<(ControlId, Given)>,
}

impl Follows {
    /// Wraps a device that has not played yet.
    pub fn device(rate: f64, device: Box<dyn Device>, rest: &Arc<Rest>) -> (Box<dyn Device>, Self) {
        let (device, controls) = Automated::new(rate, device, Arc::clone(rest));
        (Box::new(device), Self::new(controls))
    }

    /// Wraps a channel that has not played yet. The player before it writes this time.
    pub fn channel(
        rate: f64,
        channel: Channel,
        time: Arc<SongTime>,
        rest: &Arc<Rest>,
    ) -> (AutomatedChannel, Self) {
        let (channel, controls) = AutomatedChannel::new(rate, channel, time, Arc::clone(rest));
        (channel, Self::new(controls))
    }

    fn new(controls: AutomationControls) -> Self {
        Self {
            controls,
            given: Vec::new(),
        }
    }

    /// Sends the lines of this device, if they have changed. Returns whether there was room.
    pub fn follow_device(
        &mut self,
        owner: Owner,
        lines: &Lines,
        hands: &Hands,
        controls: &Controls,
    ) -> bool {
        let scale = |id: ControlId| {
            let mut controls = controls.iter().map(|(control, _)| control);
            let control = controls.find(|control| control.id.0 == id.0)?;
            Some(Scale::of(&control.kind))
        };
        self.follow(owner, lines, hands, scale)
    }

    /// The same for the volume and the pan of a track or a pad.
    pub fn follow_mix(&mut self, owner: Owner, lines: &Lines, hands: &Hands) -> bool {
        self.follow(owner, lines, hands, mix_scale)
    }

    fn follow(
        &mut self,
        owner: Owner,
        lines: &Lines,
        hands: &Hands,
        scale: impl Fn(ControlId) -> Option<Scale>,
    ) -> bool {
        let wanted = lines.iter().map(|(control, line)| {
            let hand = hands.get(&Target::new(owner, control));
            (control, line, hand.copied())
        });
        let wanted: Vec<_> = wanted.collect();
        let same = wanted.len() == self.given.len()
            && (wanted.iter().zip(&self.given)).all(|((control, line, hand), (old, given))| {
                control == old
                    && match (hand, given) {
                        (Some(value), Given::Hand(old)) => value == old,
                        (None, Given::Line(old)) => *line == old,
                        _ => false,
                    }
            });
        if same {
            return true;
        }
        let sources = wanted.iter().filter_map(|&(control, line, hand)| {
            let scale = scale(control)?;
            let source = match hand {
                Some(value) => Source::Hand(scale.limit(value)),
                None => Source::Line(Arc::new(playable(line, scale)?)),
            };
            Some((ParameterId(control.0), source))
        });
        let sent = self.controls.set(sources.collect()).is_ok();
        if sent {
            let given = wanted.into_iter().map(|(control, line, hand)| {
                let given = hand.map_or_else(|| Given::Line(line.clone()), Given::Hand);
                (control, given)
            });
            self.given = given.collect();
        }
        sent
    }
}

/// The volume that a track or a pad gets in the engine, where 0 silences it whatever its line
/// says. So one that is heard has a little, if it has a line.
pub(crate) fn heard_gain(gain: f32, lines: &Lines) -> f32 {
    if lines.get(automation::VOLUME).is_some() {
        gain.max(f32::MIN_POSITIVE)
    } else {
        gain
    }
}
