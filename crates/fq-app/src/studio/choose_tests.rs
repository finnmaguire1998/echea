//! Choosing notes that are alike, and seeing and hearing parts.

use fq_model::{ClipTimes, Command, Song, Track, TrackId};

use fq_model::Note;
use fq_time::TICKS_PER_SIXTEENTH as STEP;

use super::tests::Test;
use super::*;
use crate::piano_roll::NoteAction;

impl Test {
    fn roll_mut(&mut self) -> &mut PianoRoll {
        self.studio.roll()
    }

    fn chosen_pitches(&mut self) -> Vec<u8> {
        let roll = self.roll_mut();
        let chosen = roll.chosen_ids().clone();
        let notes = roll.notes().iter().filter(|(id, _)| chosen.contains(id));
        let mut pitches: Vec<_> = notes.map(|(_, note)| note.pitch).collect();
        pitches.sort_unstable();
        pitches
    }

    /// The middle of the name of a row, at the left of the grid.
    fn name_of(&self, pitch: u8) -> [f32; 2] {
        let cell = self.cell(pitch, 0);
        [self.grid().x - 20.0, cell.y + cell.h / 2.0]
    }
}

fn three_notes() -> Test {
    let mut t = Test::new();
    for (pitch, step) in [(60, 0), (60, 4), (64, 8)] {
        t.click(pitch, step);
    }
    t.send(Event::KeyDown {
        key: Key::Escape,
        modifiers: Modifiers::default(),
        repeat: false,
    });
    t
}

#[test]
fn a_click_on_a_rows_name_chooses_the_row_and_shift_adds() {
    let mut t = three_notes();
    let before = t.studio.song().clone();
    let name = t.name_of(60);
    t.drag(name, name);
    assert_eq!(t.chosen_pitches(), [60, 60]);
    let name = t.name_of(64);
    t.send(Event::PointerDown {
        point: name,
        clicks: 1,
        modifiers: Modifiers {
            shift: true,
            ..Modifiers::default()
        },
    });
    t.send(Event::PointerUp { point: name });
    assert_eq!(t.chosen_pitches(), [60, 60, 64]);
    t.drag(name, name);
    assert_eq!(t.chosen_pitches(), [64]);
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn the_panel_chooses_by_name_and_turns_round_without_changing_the_song() {
    let mut t = three_notes();
    t.resize((1280.0, 800.0));
    let before = t.studio.song().clone();
    t.choose_action(NoteAction::Choose);
    assert!(t.studio.choosing.open);
    let c = t.studio.choose.names[0];
    t.click_on(c);
    assert_eq!(t.chosen_pitches(), [60, 60]);
    t.click_on(t.studio.choose.turn);
    assert_eq!(t.chosen_pitches(), [64]);
    t.click_on(t.studio.choose.turn);
    assert_eq!(t.chosen_pitches(), [60, 60]);
    t.click_on(t.studio.choose.reset);
    assert_eq!(t.chosen_pitches(), [60, 60, 64]);
    t.click_on(t.studio.choose.done);
    assert!(!t.studio.choosing.open);
    assert_eq!(*t.studio.song(), before);
    // Choosing is not a step to undo: the last one added a note.
    assert!(t.undo());
    assert_eq!(t.notes().len(), 2);
}

#[test]
fn the_panel_and_reshape_take_turns() {
    let mut t = three_notes();
    t.resize((1280.0, 800.0));
    t.click_on(t.studio.ids.reshape);
    t.click_on(t.studio.ids.choose_notes);
    assert!(t.studio.choosing.open && !t.studio.reshaping.open);
    t.click_on(t.studio.ids.reshape);
    assert!(!t.studio.choosing.open && t.studio.reshaping.open);
}

#[test]
fn the_panel_fits_the_smallest_window() {
    let mut t = three_notes();
    t.resize((640.0, 420.0));
    t.choose_action(NoteAction::Choose);
    let window = t.studio.tree.rect(t.studio.tree.root());
    for id in [t.studio.choose.done, t.studio.choose.reset] {
        assert!(t.is_visible(id));
        let rect = t.studio.tree.rect(id);
        assert!(rect.x >= 0.0 && rect.x + rect.w <= window.w, "{rect:?}");
        assert!(rect.y + rect.h <= window.h, "{rect:?}");
    }
    t.click_on(t.studio.choose.names[0]);
    assert_eq!(t.chosen_pitches(), [60, 60]);
}

/// A second synth track with a clip that holds one note at middle C's E, two beats in,
/// beside the three notes, with the first track chosen.
fn with_another_track() -> Test {
    let mut t = three_notes();
    let song = t.studio.song();
    let track = Track::new(song.new_track_info(), song.new_device_id());
    let id = song.new_track_id();
    t.studio.apply(Command::AddTrack(id, 1, Box::new(track)));
    let song = t.studio.song();
    let clip = song.new_clip_id();
    let times = ClipTimes::new(0, 32 * STEP);
    let add = Command::AddClip(id, clip, Box::new(fq_model::Clip::new(times)));
    t.studio.apply(add);
    let note = Note {
        pitch: 67,
        velocity: 90,
        start: 8 * STEP,
        length: 4 * STEP,
    };
    let note_id = t.studio.song().new_note_id();
    t.studio.apply(Command::AddNote(clip, note_id, note));
    t.studio.show_song();
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.studio.tracks.chosen, TrackId::new(0));
    t
}

#[test]
fn a_click_on_a_faint_note_goes_to_its_track_and_changes_nothing() {
    for draws in [false, true] {
        let mut t = with_another_track();
        t.resize((1280.0, 800.0));
        t.choose_action(NoteAction::ShowOthers);
        t.roll_mut().set_draws(draws);
        let before = t.studio.song().clone();
        let point = t.point(67, 9, 0.5);
        t.drag(point, point);
        assert_eq!(*t.studio.song(), before, "{draws}");
        assert_eq!(t.studio.tracks.chosen, id_of_second(&before), "{draws}");
    }
}

fn id_of_second(song: &Song) -> TrackId {
    song.tracks().nth(1).unwrap().0
}

#[test]
fn a_drag_from_a_faint_note_draws_a_box() {
    let mut t = with_another_track();
    t.resize((1280.0, 800.0));
    t.choose_action(NoteAction::ShowOthers);
    let before = t.studio.song().clone();
    t.drag(t.point(67, 9, 0.5), t.point(60, 0, 0.5));
    assert_eq!(t.studio.tracks.chosen, TrackId::new(0));
    assert_eq!(t.chosen_pitches(), [60, 60, 64]);
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn the_menu_goes_to_the_track_behind() {
    let mut t = with_another_track();
    t.resize((1280.0, 800.0));
    t.choose_action(NoteAction::ShowOthers);
    t.choose_action(NoteAction::SwitchPart);
    assert_ne!(t.studio.tracks.chosen, TrackId::new(0));
}

#[test]
fn faint_notes_are_not_chosen_or_deleted_with_the_rest() {
    let mut t = with_another_track();
    t.resize((1280.0, 800.0));
    t.choose_action(NoteAction::ShowOthers);
    t.shortcut('a');
    t.key(Key::Delete);
    let left: Vec<_> = t
        .studio
        .song()
        .notes()
        .map(|(_, note)| note.pitch)
        .collect();
    assert_eq!(left, [67]);
}

#[test]
fn a_held_note_sounds_until_the_button_is_let_go() {
    let mut t = Test::new();
    t.click(60, 4);
    t.listen(40_000);
    t.down(t.point(60, 4, 0.5));
    assert!(t.listen(4_800) > 0.05);
    t.listen(48_000);
    assert!(t.listen(4_800) > 0.01, "a preview would have ended by now");
    t.send(Event::PointerUp {
        point: t.point(60, 4, 0.5),
    });
    t.listen(48_000);
    assert_eq!(t.listen(4_800), 0.0);
    // It is not offered to Keep.
    assert!(!t.studio.live.can_keep());
}

#[test]
fn playing_the_chosen_notes_leaves_the_others_out_and_then_stops() {
    let mut t = three_notes();
    t.resize((1280.0, 800.0));
    let before = t.studio.song().clone();
    let name = t.name_of(64);
    t.drag(name, name);
    t.listen(40_000);
    t.choose_action(NoteAction::PlayChosen);
    assert!(t.studio.sound.is_playing());
    assert_eq!(t.studio.plays_chosen_until, Some(9 * STEP));
    // It starts at the chosen note, so it is heard at once.
    assert!(t.listen(4_800) > 0.05);
    for _ in 0..40 {
        t.listen(4_800);
        t.studio.refresh();
    }
    assert!(!t.studio.sound.is_playing());
    assert_eq!(t.studio.plays_chosen_until, None);
    assert_eq!(*t.studio.song(), before);
}
