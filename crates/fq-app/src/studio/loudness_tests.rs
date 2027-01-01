//! How loud each track is while the song plays: the line beside it and the shapes in clips.

use std::time::{Duration, Instant};

use fq_model::{Chain, ClipId, ControlId, Effect, Note, TrackId};
use fq_time::TICKS_PER_SIXTEENTH as STEP;
use fq_ui::tree::Motion;

use super::{tests::Test, *};
use crate::loudness::{Line, STEP as PLACE};

/// A studio that moves, at a time of the test's own, with one loud note in its first clip.
struct Loud {
    t: Test,
    start: Instant,
    ms: u64,
}

impl Loud {
    /// The note starts this many sixteenths into the song, and lasts two.
    fn new(at: i64) -> Self {
        let start = Instant::now();
        let mut loud = Self {
            t: Test::new(),
            start,
            ms: 0,
        };
        loud.t.studio.set_motion(Motion::Full);
        let (clip, id) = (loud.clip(), loud.t.studio.song().new_note_id());
        let note = Note {
            pitch: 60,
            start: at * STEP,
            length: 2 * STEP,
            velocity: 127,
        };
        loud.t.studio.apply(Command::AddNote(clip, id, note));
        loud.frame(0);
        loud
    }

    fn clip(&self) -> ClipId {
        let song = self.t.studio.song();
        song.first_clip(self.t.studio.tracks.chosen).unwrap().0
    }

    fn track(&self) -> TrackId {
        self.t.studio.tracks.chosen
    }

    fn now(&self) -> Instant {
        self.start + Duration::from_millis(self.ms)
    }

    /// Lets this much of the made-up time go by, and looks at the sound.
    fn frame(&mut self, ms: u64) {
        self.ms += ms;
        self.t.studio.pretend_time = Some(self.now());
        self.t.studio.update();
        self.t.studio.layout(self.t.size, &mut self.t.text);
    }

    fn press_space(&mut self) {
        self.t.key(Key::Space);
        self.frame(0);
    }

    /// Plays on until the playhead is this many sixteenths into the song, looking often.
    fn play_to(&mut self, steps: f64) {
        let target = (steps * STEP as f64) as i64;
        loop {
            self.t.listen(512);
            self.frame(10);
            if self.t.studio.sound.position().expect("it plays") >= target {
                break;
            }
        }
    }

    fn shape(&self) -> Option<Vec<u8>> {
        self.t.studio.tracks.list.timeline().shape_of(self.clip())
    }

    fn line(&self) -> Line {
        self.t.studio.tracks.list.timeline().line(0).unwrap()
    }

    /// Plays past the note and stops, so that the clip has a shape.
    fn played() -> Self {
        let mut loud = Self::new(0);
        loud.press_space();
        loud.play_to(3.0);
        loud.press_space();
        assert!(loud.shape().is_some_and(|levels| levels[0] > 0));
        loud
    }

    fn apply(&mut self, command: Command) {
        self.t.studio.apply(command);
        self.frame(0);
    }
}

/// The 32nd note where this sixteenth starts.
fn place(sixteenth: i64) -> usize {
    (sixteenth * STEP / PLACE) as usize
}

#[test]
fn a_note_shows_in_its_own_place_and_not_before_it() {
    let mut loud = Loud::new(4);
    loud.press_space();
    loud.play_to(7.0);
    let shape = loud.shape().unwrap();
    // The place before can hold the start of it, as levels are read every 10 ms.
    assert!(
        shape[..place(4) - 1].iter().all(|level| *level == 0),
        "{shape:?}"
    );
    assert!(shape[place(4)] > 0 && shape[place(5)] > 0, "{shape:?}");
}

#[test]
fn the_line_follows_the_level_and_the_mixer_shows_it_too() {
    let mut loud = Loud::new(0);
    assert_eq!(
        loud.line(),
        Line {
            turned: 0.0,
            level: 0.0
        }
    );
    loud.t.studio.show_mixer();
    loud.press_space();
    loud.play_to(1.0);
    assert!(loud.line().level > 0.3);
    assert!(loud.line().turned > 0.0);
    assert!(loud.t.studio.mixer.is_moving(&loud.t.studio.tree));
}

#[test]
fn a_muted_track_shows_no_level_and_keeps_its_shapes() {
    let mut loud = Loud::played();
    let before = loud.shape();
    let mute = loud.t.studio.tracks.list.controls(0)[1];
    loud.t.click_on(mute);
    loud.press_space();
    loud.play_to(3.0);
    assert_eq!(loud.line().level, 0.0);
    assert_eq!(loud.shape(), before);
}

#[test]
fn only_a_change_that_alters_the_sound_or_the_notes_clears_a_shape() {
    let renamed = |loud: &Loud| {
        let track = loud.t.studio.song().track(loud.track()).unwrap();
        let mut info = track.info().clone();
        info.name = "Another".into();
        info.color = 3;
        info.muted = true;
        Command::ChangeTrack(loud.track(), info)
    };
    let quieter = |loud: &Loud| {
        let track = loud.t.studio.song().track(loud.track()).unwrap();
        let mut info = track.info().clone();
        info.volume_db = -6.0;
        Command::ChangeTrack(loud.track(), info)
    };
    let faster = |_: &Loud| Command::SetTempo(fq_time::Tempo::new(140.0).unwrap());
    let another_note = |loud: &Loud| {
        let note = Note {
            pitch: 64,
            start: 8 * STEP,
            length: STEP,
            velocity: 100,
        };
        Command::AddNote(loud.clip(), loud.t.studio.song().new_note_id(), note)
    };
    let panned = |loud: &Loud| {
        let track = loud.t.studio.song().track(loud.track()).unwrap();
        let mut info = track.info().clone();
        info.pan = 0.5;
        Command::ChangeTrack(loud.track(), info)
    };
    let another_sound = |loud: &Loud| {
        let track = loud.t.studio.song().track(loud.track()).unwrap();
        let cutoff = ControlId(fq_devices::controls::CUTOFF.0);
        Command::SetControl(track.instrument().0, cutoff, Some(800.0))
    };
    let an_effect = |loud: &Loud| {
        let id = loud.t.studio.song().new_device_id();
        let echo = Box::new(Effect::new(fq_devices::echo::ID));
        Command::AddEffect(Chain::Track(loud.track()), id, 0, echo)
    };
    let placed = |loud: &Loud, later: i64, longer: i64| {
        let song = loud.t.studio.song();
        let mut times = song.clip(loud.clip()).unwrap().times();
        times.start += later;
        times.length += longer;
        Command::ChangeClip(loud.clip(), loud.track(), times)
    };
    let moved = |loud: &Loud| placed(loud, 16 * STEP, 0);
    let longer = |loud: &Loud| placed(loud, 0, 16 * STEP);
    type Change<'a> = (&'a str, &'a dyn Fn(&Loud) -> Command, bool);
    let changes: [Change; 9] = [
        ("name, colour and mute", &renamed, true),
        ("a move along the track", &moved, true),
        ("pan", &panned, false),
        ("sound", &another_sound, false),
        ("effects", &an_effect, false),
        ("length", &longer, false),
        ("volume", &quieter, false),
        ("tempo", &faster, false),
        ("notes", &another_note, false),
    ];
    for (what, change, stays) in changes {
        let mut loud = Loud::played();
        let command = change(&loud);
        loud.apply(command);
        assert_eq!(loud.shape().is_some(), stays, "{what}");
        // Undo does not bring back what was cleared.
        loud.t.command_z(false);
        assert_eq!(loud.shape().is_some(), stays, "{what}, undone");
    }
}

#[test]
fn recording_into_a_clip_keeps_its_shape() {
    let mut loud = Loud::played();
    loud.t.command_shift_k();
    let notes = loud.t.all_notes().len();
    loud.t.shortcut('r');
    loud.t.wait(super::live_tests::STEP);
    loud.t.tap('a');
    loud.frame(10);
    assert_eq!(loud.t.all_notes().len(), notes + 1, "it was recorded");
    assert!(loud.shape().is_some_and(|levels| levels[0] > 0));
}

#[test]
fn a_change_by_hand_while_recording_clears_a_shape() {
    let mut loud = Loud::played();
    loud.t.shortcut('r');
    loud.play_to(1.0);
    // Past the playhead, so that it is not heard again before it is looked at.
    let (clip, id) = (loud.clip(), loud.t.studio.song().new_note_id());
    let note = Note {
        pitch: 64,
        start: 12 * STEP,
        length: STEP,
        velocity: 100,
    };
    loud.apply(Command::AddNote(clip, id, note));
    // What was heard is gone. Playing on may already have begun a new shape.
    assert!(loud.shape().is_none_or(|levels| levels[0] == 0));
}

#[test]
fn another_song_starts_with_no_shapes() {
    let mut loud = Loud::played();
    let mut text = std::mem::take(&mut loud.t.text);
    loud.t.studio.replace_song(Some(Song::default()), &mut text);
    loud.t.text = text;
    assert_eq!(loud.shape(), None);
}

#[test]
fn after_stop_the_shapes_are_still_and_no_frame_is_asked_for() {
    let mut loud = Loud::new(0);
    loud.press_space();
    loud.play_to(3.0);
    loud.press_space();
    let shape = loud.shape();
    for _ in 0..10 {
        loud.frame(100);
    }
    assert_eq!(loud.shape(), shape);
    assert_eq!(
        loud.line(),
        Line {
            turned: 0.0,
            level: 0.0
        }
    );
    assert_ne!(loud.t.studio.wake_at(loud.now()), Wake::NextFrame);
}
