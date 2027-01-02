//! An Echo and a Reverb that make way: their picture dims while they are turned down.

use std::time::Duration;

use fq_devices::{echo, reverb};
use fq_gfx::{Color, Primitive, Scene};
use fq_model::{ControlId, DeviceId, Effect};

use super::{tests::Test, *};
use crate::actions::ActionId;

const FRAME_SAMPLES: usize = 800;

/// A song with one of these on the chosen track, with the Sound tab open and time that only
/// passes when a test says so.
struct With {
    t: Test,
    id: DeviceId,
    now: Instant,
}

impl With {
    fn new(kind: &str) -> Self {
        let mut t = Test::new();
        t.size = Size::new(1280.0, 800.0);
        t.show_sound_tab();
        let now = Instant::now();
        t.studio.pretend_time = Some(now);
        let id = t.studio.song().new_device_id();
        let chain = t.studio.sound_panel.row_chain();
        let effect = Box::new(Effect::new(kind));
        t.studio.apply(Command::AddEffect(chain, id, 0, effect));
        t.studio.history.end_step();
        t.studio.layout(t.size, &mut t.text);
        t.command_shift_k();
        Self { t, id, now }
    }

    fn set(&mut self, control: fq_engine::device::ParameterId, value: f32) {
        let set = Command::SetControl(self.id, ControlId(control.0), Some(value));
        self.t.studio.apply(set);
        self.t.studio.history.end_step();
    }

    /// One frame of the screen, with this much sound in it.
    fn frame(&mut self, samples: usize) {
        if samples > 0 {
            self.t.listen(samples);
        }
        self.now += Duration::from_secs_f64(1.0 / 60.0);
        self.t.studio.pretend_time = Some(self.now);
        self.t.studio.update();
        self.t.studio.layout(self.t.size, &mut self.t.text);
    }

    fn frames(&mut self, count: usize) {
        (0..count).for_each(|_| self.frame(FRAME_SAMPLES));
    }

    /// The colour of the first bar or line in the picture. The card is darker or lighter than
    /// both, so this says how dim the picture is.
    fn color(&self) -> Color {
        let (picture, _) = self.t.studio.sound_panel.point_keys(0)[0];
        let area = self.t.studio.tree.rect(picture);
        let mut scene = Scene::default();
        self.t.studio.paint(&mut scene);
        let mut found = scene.items().filter_map(|(item, _)| match item {
            Primitive::Line { from, color, .. } => area.contains(*from).then_some(*color),
            Primitive::Quad { rect, fill, .. } => {
                let inside = rect.w < 30.0 && area.contains([rect.x, rect.y]);
                inside.then_some(*fill)
            }
            _ => None,
        });
        found.next().expect("the picture shows something")
    }

    fn is_dim(&self) -> bool {
        self.t.studio.sound_panel.is_dim(0)
    }
}

#[test]
fn the_picture_dims_while_the_sound_plays_and_lights_up_after_it() {
    for (kind, make_way) in [(echo::ID, echo::MAKE_WAY), (reverb::ID, reverb::MAKE_WAY)] {
        let mut w = With::new(kind);
        let bright = w.color();
        // At 0, nothing ever dims.
        w.t.play('a');
        w.frames(20);
        assert!(!w.is_dim() && w.color() == bright, "{kind}");
        w.set(make_way, 24.0);
        w.frames(20);
        assert!(w.is_dim(), "{kind}");
        let dim = w.color();
        assert_ne!(dim, bright, "{kind}");
        // Frames that come before the next block of sound do not flicker.
        for _ in 0..3 {
            w.frame(0);
            assert_eq!(w.color(), dim, "{kind}");
        }
        assert_eq!(w.t.studio.wake_at(w.now), Wake::NextFrame);
        w.t.lift('a');
        w.frames(240);
        assert!(!w.is_dim() && w.color() == bright, "{kind}");
    }
}

#[test]
fn half_as_far_is_less_dim() {
    let [far, near] = [24.0, 6.0].map(|down| {
        let mut w = With::new(echo::ID);
        w.set(echo::MAKE_WAY, down);
        w.t.play('a');
        w.frames(20);
        assert!(w.is_dim());
        w.color()
    });
    let bright = With::new(echo::ID).color();
    assert!(far != near && near != bright && far != bright);
}

#[test]
fn an_effect_that_is_off_or_out_of_sight_is_not_dim() {
    let mut w = With::new(echo::ID);
    let bright = w.color();
    w.set(echo::MAKE_WAY, 24.0);
    w.t.play('a');
    w.frames(20);
    assert!(w.is_dim());
    let [_, switch, _] = w.t.studio.sound_panel.slot(0).unwrap();
    w.t.click_on(switch);
    w.frames(30);
    assert!(!w.is_dim());
    w.t.click_on(switch);
    w.frames(30);
    assert!(w.is_dim());
    w.t.studio.run(ActionId::ShowNotes, false, &mut w.t.text);
    w.frame(FRAME_SAMPLES);
    assert!(!w.is_dim());
    w.t.show_sound_tab();
    assert_eq!(w.color(), bright);
}

/// If the sound stops coming at all, the picture must not stay dim.
#[test]
fn it_lights_up_when_the_sound_stops_coming() {
    let mut w = With::new(reverb::ID);
    w.set(reverb::MAKE_WAY, 24.0);
    w.t.play('a');
    w.frames(20);
    assert!(w.is_dim());
    (0..60).for_each(|_| w.frame(0));
    assert!(!w.is_dim());
}
