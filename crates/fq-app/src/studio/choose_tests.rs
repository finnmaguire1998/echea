//! Choosing notes that are alike, and seeing and hearing parts.

use fq_model::{ClipTimes, Command, LoopRange, Song, Track, TrackId};

use fq_model::Note;
use fq_time::TICKS_PER_SIXTEENTH as STEP;

use fq_gfx::{Primitive, Scene};
use fq_ui::look::Theme;

use super::tests::Test;
use super::*;
use crate::label::Label;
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
    // Wide enough for both buttons to be beside the notes.
    t.resize((1600.0, 800.0));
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

#[test]
fn playing_the_chosen_notes_stops_with_a_loop_that_ends_at_the_last_of_them() {
    let mut t = three_notes();
    t.resize((1280.0, 800.0));
    let range = LoopRange {
        start: 0,
        length: 9 * STEP,
        on: true,
    };
    t.studio.apply(Command::SetLoop(range));
    let name = t.name_of(64);
    t.drag(name, name);
    t.listen(40_000);
    t.choose_action(NoteAction::PlayChosen);
    for _ in 0..60 {
        t.listen(4_800);
        t.studio.refresh();
    }
    assert!(!t.studio.sound.is_playing());
    assert_eq!(t.studio.song().loop_range(), range);
}

#[test]
fn record_while_the_chosen_notes_play_goes_on_with_every_note() {
    let mut t = three_notes();
    t.resize((1280.0, 800.0));
    let name = t.name_of(64);
    t.drag(name, name);
    t.listen(40_000);
    t.choose_action(NoteAction::PlayChosen);
    t.click_on(t.studio.ids.record);
    assert_eq!(t.studio.plays_chosen_until, None);
    for _ in 0..40 {
        t.listen(4_800);
        t.studio.refresh();
    }
    assert!(t.studio.sound.is_playing() && t.studio.live.is_recording());
}

#[test]
fn the_keyboard_can_add_a_row_to_the_choice() {
    let mut t = three_notes();
    t.resize((1280.0, 800.0));
    let name = t.name_of(60);
    t.drag(name, name);
    // Up to the row of the note at 64.
    t.roll_mut().set_keyboard_pitch(64);
    t.choose_action(NoteAction::AddRow);
    assert_eq!(t.chosen_pitches(), [60, 60, 64]);
}

#[test]
fn a_note_that_is_off_does_not_show_behind() {
    let mut t = with_another_track();
    let behind = t.studio.song().notes().find(|(_, note)| note.pitch == 67);
    let id = behind.unwrap().0;
    t.studio.apply(Command::SwitchNote(id, false));
    t.resize((1280.0, 800.0));
    t.choose_action(NoteAction::ShowOthers);
    assert!(!t.roll_mut().can(NoteAction::SwitchPart));
}

/// Run by hand in a release build to report the measurement.
#[test]
#[ignore = "a measurement"]
fn measure_choosing_among_four_thousand_notes() {
    let mut song = with_another_track().studio.song().clone();
    let clips: Vec<_> = song.tracks().flat_map(|(_, of)| of.clips()).collect();
    let clips: Vec<_> = clips.iter().map(|(id, _)| *id).collect();
    let old: Vec<_> = song.notes().map(|(id, _)| id).collect();
    for id in old {
        song.apply(Command::RemoveNote(id)).unwrap();
    }
    for clip in clips {
        for n in 0..4096_i64 {
            let note = Note {
                pitch: (n / 32) as u8,
                velocity: 80,
                start: (n % 32) * STEP,
                length: STEP,
            };
            let add = Command::AddNote(clip, song.new_note_id(), note);
            song.apply(add).unwrap();
        }
    }
    let mut t = Test::new();
    t.studio.replace_song(Some(song), &mut t.text);
    t.resize((1280.0, 800.0));
    t.studio.refresh();
    t.choose_action(NoteAction::ShowOthers);
    t.choose_action(NoteAction::Choose);
    let c = t.studio.choose.names[0];
    let mut worst = std::time::Duration::ZERO;
    for _ in 0..20 {
        let rect = t.studio.tree.rect(c);
        let point = [rect.x + rect.w / 2.0, rect.y + rect.h / 2.0];
        t.down(point);
        // Letting the button go is what makes the change, so time from there to the list of
        // what to draw.
        let start = std::time::Instant::now();
        t.send(Event::PointerUp { point });
        t.studio.refresh();
        t.studio.paint(&mut fq_gfx::Scene::default());
        worst = worst.max(start.elapsed());
    }
    assert!(!t.chosen_pitches().is_empty() && t.roll_mut().can(NoteAction::SwitchPart));
    let [own, faint] = [t.roll_mut().notes().len(), t.roll_mut().behind_count()];
    assert_eq!([own, faint], [4096, 4096]);
    println!("worst update with {own} notes and {faint} faint ones: {worst:?}");
}

#[test]
fn the_panel_works_from_the_keyboard_and_each_control_comes_into_sight() {
    let mut t = three_notes();
    t.resize((640.0, 420.0));
    t.choose_action(NoteAction::Choose);
    let ids = &t.studio.choose;
    let [every, first, turn, done] = [ids.every, ids.first, ids.turn, ids.done];
    let mut order: Vec<_> = ids.names.to_vec();
    order.extend([ids.octaves]);
    order.extend(ids.loudness);
    order.extend(ids.length);
    order.extend([every, first]);
    order.extend(ids.beats);
    order.extend([turn, ids.reset, done]);
    // The octave menu does nothing while every octave is asked for.
    t.focus(order[0]);
    assert!(t.is_visible(order[0]));
    for id in &order[1..] {
        t.key(Key::Tab);
        if t.focused() == Some(t.studio.choose.octave) {
            assert!(t.is_visible(t.studio.choose.octave));
            t.key(Key::Tab);
        }
        assert_eq!(t.focused(), Some(*id));
        assert!(t.is_visible(*id));
    }
    t.focus(order[0]);
    t.key(Key::Enter);
    assert_eq!(t.chosen_pitches(), [60, 60]);
    t.focus(turn);
    t.key(Key::Enter);
    assert_eq!(t.chosen_pitches(), [64]);
    t.focus(done);
    t.key(Key::Enter);
    assert!(!t.studio.choosing.open);
}

#[test]
fn the_panel_chooses_by_drum_and_every_other_hit() {
    let hits = [(36, 0, STEP), (38, 4 * STEP, STEP), (36, 8 * STEP, STEP)];
    let mut t = Test::opened_drums_with(&hits);
    t.resize((1280.0, 800.0));
    t.choose_action(NoteAction::Choose);
    let rows = t.roll_mut().drum_rows().unwrap();
    let kick = rows.iter().position(|(pitch, _)| *pitch == 36).unwrap();
    t.pick_item(t.studio.choose.drums, kick + 1);
    assert_eq!(t.chosen_pitches(), [36, 36]);
    t.pick_item(t.studio.choose.every, 1);
    assert_eq!(t.chosen_pitches(), [36]);
}

/// How many faint notes are drawn.
fn drawn_behind(t: &Test) -> usize {
    let faint = Theme::Charcoal.faint_text().with_opacity(0.3);
    let mut scene = Scene::default();
    t.studio.paint(&mut scene);
    let notes = scene
        .items()
        .filter(|(item, _)| matches!(item, Primitive::Quad { fill, .. } if *fill == faint));
    notes.count()
}

#[test]
fn the_other_tracks_notes_are_drawn_only_when_asked_for() {
    let mut t = with_another_track();
    t.resize((1280.0, 800.0));
    assert_eq!(drawn_behind(&t), 0);
    t.choose_action(NoteAction::ShowOthers);
    assert_eq!(drawn_behind(&t), 1);
    t.choose_action(NoteAction::ShowOthers);
    assert_eq!(drawn_behind(&t), 0);
}

#[test]
fn the_panel_says_how_many_are_chosen_and_escape_closes_it() {
    let mut t = three_notes();
    t.resize((1280.0, 800.0));
    t.choose_action(NoteAction::Choose);
    t.click_on(t.studio.choose.names[0]);
    let said = t.studio.tree.get::<Label>(t.studio.choose.count).unwrap();
    assert_eq!(said.text(), "2 notes chosen");
    t.click_on(t.studio.ids.roll);
    t.key(Key::Escape);
    assert!(!t.studio.choosing.open);
}
