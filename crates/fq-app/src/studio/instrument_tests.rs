//! Gives tracks other instruments.

use fq_devices::{
    drum_kit, electric_piano,
    presets::{KITS, PIANOS, PRESETS, PresetId},
};
use fq_model::{Note, Track};
use fq_ui::tree::Key;

use super::{tests::Test, *};

const STEP: i64 = TICKS_PER_SIXTEENTH;
const STEP_SAMPLES: usize = 6_000;
/// A pitch that a drum plays.
const SNARE: u8 = 38;

impl Test {
    fn change(&mut self, kind: &'static str, preset: Option<PresetId>) -> bool {
        let changed = self.studio.change_instrument(kind, preset, &mut self.text);
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
        changed
    }

    fn playing_track(&self) -> &Track {
        let song = self.studio.song();
        song.track(self.studio.tracks.chosen).unwrap()
    }

    /// Adds a snare hit at the start.
    fn write_snare(&mut self) {
        let clip = self.playing_track().clips().next().unwrap().0;
        let note = Note {
            pitch: SNARE,
            velocity: 100,
            start: 0,
            length: STEP,
        };
        let add = Command::AddNote(clip, self.studio.song().new_note_id(), note);
        self.studio.apply(add);
        self.studio.history.end_step();
    }
}

#[test]
fn an_empty_synth_becomes_drums_and_back() {
    let mut t = Test::new();
    let before = t.playing_track().clone();
    assert!(t.change(drum_kit::ID, None));
    let kit = t.playing_track().clone();
    assert_eq!(kit.kind(), Track::RACK);
    assert_ne!(kit.instrument().0, before.instrument().0);
    assert_eq!(kit.info(), before.info());
    assert!(kit.clips().eq(before.clips()));
    assert!(t.studio.roll().is_drums());

    assert!(t.change(Track::SYNTH, None));
    assert_eq!(t.playing_track().kind(), Track::SYNTH);
    assert!(t.playing_track().clips().eq(before.clips()));
    assert!(!t.studio.roll().is_drums());

    // Each change is one step.
    assert!(t.undo());
    assert_eq!(t.playing_track(), &kit);
    assert!(t.undo());
    assert_eq!(t.playing_track(), &before);
    assert!(t.redo());
    assert_eq!(t.playing_track(), &kit);
}

#[test]
fn the_instrument_that_a_track_has_only_changes_its_preset() {
    let mut t = Test::new();
    let before = t.playing_track().clone();
    assert!(!t.change(Track::SYNTH, None));
    assert_eq!(t.playing_track(), &before);
    assert!(!t.undo());

    let preset = PRESETS[3].id;
    assert!(t.change(Track::SYNTH, Some(preset)));
    let (device, sound) = t.playing_track().instrument();
    assert_eq!(device, before.instrument().0);
    assert_eq!(sound.preset().map(|p| p.0), Some(preset.0));
    // The one that it has is no change, and no step.
    assert!(!t.change(Track::SYNTH, Some(preset)));
    assert!(t.undo());
    assert_eq!(t.playing_track(), &before);
    assert!(!t.undo());
}

#[test]
fn a_new_synth_can_arrive_with_a_preset() {
    let mut t = Test::new();
    // As if the preset had been chosen from the list.
    let preset = PRESETS[3].id;
    assert!(t.change(Track::SYNTH, Some(preset)));
    let chosen = t.playing_track().instrument().1.clone();

    assert!(t.change(drum_kit::ID, None));
    let kit = t.playing_track().clone();
    assert!(t.change(Track::SYNTH, Some(preset)));
    assert_eq!(t.playing_track().instrument().1, &chosen);
    assert!(t.undo());
    assert_eq!(t.playing_track(), &kit);
}

#[test]
fn a_new_drum_track_can_arrive_with_a_kit() {
    let mut t = Test::new();
    let kit = KITS[2].id;
    assert!(t.change(drum_kit::ID, Some(kit)));
    let chosen = t.playing_track().clone();
    assert_eq!(chosen.kind(), Track::RACK);
    assert_eq!(crate::rack::kit_of(&chosen), Some(kit));
    // As the list of kits leaves it.
    assert!(!t.change(drum_kit::ID, Some(kit)));
    assert_eq!(t.playing_track(), &chosen);
}

#[test]
fn a_song_that_is_playing_carries_on_with_the_new_instrument() {
    let mut t = Test::new();
    t.key(Key::Space);
    t.listen(4_800);
    assert!(t.change(drum_kit::ID, None));
    assert!(t.studio.is_playing());
    t.write_snare();
    // The studio sends a rack over as the engine takes it in.
    t.wait(4_800);
    // Round the loop, back to the snare.
    assert!(t.listen(400_000) > 0.05);
}

#[test]
fn changing_the_instrument_ends_what_is_held() {
    let mut t = Test::new();
    t.command_shift_k();
    t.play('a');
    t.wait(STEP_SAMPLES);
    assert!(!t.held().is_empty());
    assert!(t.change(drum_kit::ID, None));
    assert!(t.held().is_empty());
    t.lift('a');
    // The letter plays a pad at once.
    t.play('c');
    assert_eq!(t.held(), [SNARE]);
}

#[test]
fn a_recording_with_nothing_in_it_ends_when_the_instrument_changes() {
    let mut t = Test::new();
    t.command_shift_k();
    t.shortcut('r');
    t.wait(STEP_SAMPLES);
    assert!(t.is_recording());
    assert!(t.change(drum_kit::ID, None));
    assert!(!t.is_recording());
}

#[test]
fn what_is_being_recorded_keeps_the_track_as_it_is() {
    let mut t = Test::new();
    t.command_shift_k();
    t.shortcut('r');
    t.wait(STEP_SAMPLES);
    t.play('a');
    t.wait(4 * STEP_SAMPLES);
    assert!(!t.change(drum_kit::ID, None));
    assert!(t.is_recording());
    t.lift('a');
    t.wait(STEP_SAMPLES);
    assert!(!t.change(drum_kit::ID, None));
    assert_eq!(t.playing_track().kind(), Track::SYNTH);
}

#[test]
fn a_synth_becomes_an_electric_piano_that_is_heard_and_kept() {
    let mut t = Test::new();
    let before = t.playing_track().clone();
    assert!(t.change(electric_piano::ID, Some(PIANOS[2].id)));
    let piano = t.playing_track().clone();
    assert_eq!(piano.kind(), electric_piano::ID);
    assert!(piano.clips().eq(before.clips()));
    assert_eq!(crate::sound_panel::sound_name(&piano), PIANOS[2].name);
    assert_eq!(unknown_text(t.studio.song()), None);

    t.write_snare();
    t.key(Key::Space);
    assert!(t.listen(96_000) > 0.01);

    let folder = file_tests::Folder::new();
    let path = folder.join("Piano.fq");
    file_tests::create(&path, t.studio.song()).unwrap();
    let opened = fq_format::Project::read_saved(&path).unwrap().song;
    let track = opened.tracks().next().unwrap().1;
    assert_eq!(track.kind(), electric_piano::ID);
    assert_eq!(
        track.instrument().1,
        t.playing_track().instrument().1,
        "the same sound"
    );
}
