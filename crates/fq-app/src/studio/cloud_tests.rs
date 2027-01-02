//! Uses the card of a cloud as a person would.

use std::time::Duration;

use fq_devices::cloud;
use fq_model::{DeviceId, Effect};

use super::{tests::Test, *};
use crate::cloud_picture::CloudPicture;

const FRAME_SAMPLES: usize = 800;

/// A song with a cloud on the chosen track, with the Sound tab open and time that only passes
/// when a test says so.
struct With {
    t: Test,
    id: DeviceId,
    now: Instant,
}

impl With {
    fn new() -> Self {
        let mut t = Test::new();
        t.size = Size::new(1280.0, 800.0);
        t.show_sound_tab();
        let now = Instant::now();
        t.studio.pretend_time = Some(now);
        let id = t.studio.song().new_device_id();
        let mut with = Self { t, id, now };
        with.add(id);
        with
    }

    fn add(&mut self, id: DeviceId) {
        let chain = self.t.studio.sound_panel.row_chain();
        let effect = Box::new(Effect::new(cloud::ID));
        self.t
            .studio
            .apply(Command::AddEffect(chain, id, 0, effect));
        self.t.studio.history.end_step();
        self.id = id;
        self.look();
    }

    fn look(&mut self) {
        self.t.studio.layout(self.t.size, &mut self.t.text);
    }

    fn picture(&self) -> &CloudPicture {
        let id = self.t.studio.sound_panel.cloud(0);
        self.t.studio.tree.get::<CloudPicture>(id).unwrap()
    }

    /// Lets this many frames of 1/60 s go by.
    fn frames(&mut self, count: usize) {
        for _ in 0..count {
            self.t.listen(FRAME_SAMPLES);
            self.now += Duration::from_secs_f64(1.0 / 60.0);
            self.t.studio.pretend_time = Some(self.now);
            self.t.studio.update();
            self.look();
        }
    }

    /// Holds a key of the on-screen keyboard for a while.
    fn hold_a_note(&mut self) {
        self.t.command_shift_k();
        self.t.play('a');
        self.frames(60);
    }
}

#[test]
fn the_picture_shows_the_pieces_while_they_play() {
    let mut c = With::new();
    c.frames(30);
    assert!(!c.picture().has_sound() && c.picture().marks().is_empty());
    c.hold_a_note();
    assert!(c.picture().has_sound());
    // 40 start each second, and each lasts 180 ms.
    let marks = c.picture().marks().len();
    assert!((3..=14).contains(&marks), "{marks}");
    c.t.lift('a');
    c.frames(600);
    assert!(c.picture().marks().is_empty());
    assert_ne!(c.t.studio.wake(), Wake::NextFrame, "it stands still");
}

#[test]
fn another_effect_and_a_closed_tab_empty_the_picture() {
    let mut c = With::new();
    c.hold_a_note();
    c.t.studio.run(ActionId::ShowNotes, false, &mut c.t.text);
    c.frames(1);
    c.t.show_sound_tab();
    assert!(!c.picture().has_sound());
    let mut c = With::new();
    c.hold_a_note();
    c.t.studio.apply(Command::RemoveEffect(c.id));
    let id = c.t.studio.song().new_device_id();
    c.add(id);
    assert!(!c.picture().has_sound());
}

#[test]
fn a_cloud_that_is_off_shows_no_pieces() {
    let mut c = With::new();
    c.t.studio.apply(Command::SwitchEffect(c.id, false));
    c.look();
    c.hold_a_note();
    assert!(!c.picture().has_sound() && c.picture().marks().is_empty());
}
