//! Uses drum tracks as a person would.

use fq_devices::{
    drum_kit::{self, PLACES},
    presets::KITS,
};
use fq_model::{ControlId, Note, Track, TrackId};
use fq_ui::{dial::Dial, tree::Modifiers};

use super::{
    file_tests::{Folder, two_bars},
    tests::Test,
    *,
};
use crate::sound::instrument;

const KICK: u8 = 36;
const SNARE: u8 = 38;
const CLAP: u8 = 39;
const CLOSED: u8 = 42;
const TOM: u8 = 45;
const OPEN: u8 = 46;
/// The menu's items.
const SYNTH: usize = 0;
const DRUMS: usize = 1;
const STEP: i64 = TICKS_PER_SIXTEENTH;
/// A sixteenth at 120 beats per minute, in samples.
const STEP_SAMPLES: usize = 6_000;
const OPTION: Modifiers = Modifiers {
    shift: false,
    command: false,
    word: true,
    control: false,
};
const OPTION_SHIFT: Modifiers = Modifiers {
    shift: true,
    ..OPTION
};

impl Test {
    /// A new song with a second track, for drums, which is chosen.
    pub fn with_drums() -> Self {
        let mut t = Self::with_steps();
        t.studio.run(ActionId::Steps, false, &mut t.text);
        t.studio.refresh();
        t.studio.layout(t.size, &mut t.text);
        t
    }

    /// The same, but as a new drum track opens, which is with steps.
    /// The drum track has a drum kit, as songs made before there were pads do.
    pub fn with_steps() -> Self {
        let mut t = Self::new();
        t.add_kit();
        t
    }

    pub fn add_kit(&mut self) {
        self.studio.add_kit_track(&mut self.text);
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    fn chosen_kind(&self) -> &str {
        let track = self.studio.song().track(self.studio.tracks.chosen);
        track.unwrap().kind()
    }

    /// Adds a note to the chosen track without the grid.
    pub(super) fn put(&mut self, pitch: u8, start: i64, length: i64) {
        let song = self.studio.song();
        let track = song.track(self.studio.tracks.chosen).unwrap();
        let clip = track.clips().next().unwrap().0;
        let note = Note {
            pitch,
            velocity: 100,
            start,
            length,
        };
        let add = Command::AddNote(clip, song.new_note_id(), note);
        self.studio.apply(add);
        self.resize((self.size.w, self.size.h));
        self.studio.refresh();
    }

    fn sum(&mut self, frames: usize) -> f64 {
        let left = self.device.record(frames).0;
        left.iter().map(|s| f64::from(s.abs())).sum()
    }
}

pub(super) fn render(song: &Song, frames: usize) -> (Vec<f32>, Vec<f32>) {
    fq_compiler::render_offline(
        song,
        &fq_compiler::Sounds::default(),
        0,
        instrument,
        48_000,
        256,
        frames,
    )
    .unwrap()
}

/// One drum by itself, played now by a new kit.
fn one_hit(pitch: u8, frames: usize) -> Vec<f32> {
    let mut t = Test::with_drums();
    t.put(pitch, 0, STEP);
    render(t.studio.song(), frames).0
}

#[test]
fn the_menu_adds_each_kind_of_track_as_one_step() {
    let mut t = Test::new();
    t.add_with(DRUMS);
    assert_eq!((t.chosen_track(), t.chosen_kind()), (1, Track::RACK));
    assert_eq!(t.names()[1], "Drums");
    assert_eq!(t.focused(), Some(t.studio.ids.roll));
    t.add_with(SYNTH);
    assert_eq!((t.chosen_track(), t.chosen_kind()), (2, Track::SYNTH));
    assert!(t.undo() && t.undo());
    assert_eq!(t.names().len(), 1);
    assert!(!t.undo());
    assert!(t.redo());
    assert_eq!((t.chosen_track(), t.chosen_kind()), (1, Track::RACK));
    // By keyboard.
    t.focus(t.studio.tracks.list.add());
    t.key(Key::Enter);
    t.key(Key::Down);
    t.key(Key::Enter);
    assert_eq!((t.chosen_track(), t.chosen_kind()), (2, Track::RACK));
    assert_eq!(t.names()[2], "Drums 2");
}

#[test]
fn a_new_drum_track_has_a_name_of_its_own() {
    let mut t = Test::new();
    for expected in ["Drums", "Drums 2", "Drums 3"] {
        t.add_with(DRUMS);
        assert_eq!(*t.names().last().unwrap(), expected);
    }
    t.use_menu(2, crate::track_list::Choice::Delete);
    t.add_with(DRUMS);
    assert_eq!(t.names()[1..], ["Drums", "Drums 3", "Drums 2"]);
}

#[test]
fn a_click_adds_a_short_hit_and_plays_it() {
    let mut t = Test::with_drums();
    for (step, place) in (0..).zip(PLACES) {
        t.click(place.pitch, step * 2);
        let heard = t.device.record(4_000).0;
        assert!(heard == one_hit(place.pitch, 4_000), "{}", place.name);
        while t.listen(4_800) > 0.0 {}
    }
    let expected = [
        (KICK, 0),
        (SNARE, 2),
        (CLAP, 4),
        (CLOSED, 6),
        (OPEN, 8),
        (TOM, 10),
    ];
    assert_eq!(t.on_screen().len(), 6);
    assert_eq!(t.notes(), expected.map(|(pitch, step)| (pitch, step, 1)));
    assert!(t.undo());
    assert_eq!(t.notes().len(), 5, "each is one step");
}

/// A quarter of a step, which is how late the hits below were played.
const LATE: i64 = STEP / 4;

/// The start and length of each kick, in order.
fn kicks(t: &Test) -> Vec<(i64, i64)> {
    let notes = t.studio.song().notes();
    let kicks = notes.filter(|(_, note)| note.pitch == KICK);
    let mut kicks: Vec<_> = kicks.map(|(_, note)| (note.start, note.length)).collect();
    kicks.sort_unstable();
    kicks
}

#[test]
fn a_hit_can_be_added_in_the_step_after_a_late_one() {
    let late = (4 * STEP + LATE, STEP);
    let both = [(late.0, STEP - LATE), (5 * STEP, STEP)];
    for by_mouse in [true, false] {
        let mut t = Test::with_drums();
        t.put(KICK, late.0, late.1);
        if by_mouse {
            let point = t.point(KICK, 5, 0.7);
            t.down(point);
            // It looks as it will be while the button is still down.
            let shown = t.studio.roll().result();
            let mut shown: Vec<_> = shown.iter().map(|note| (note.start, note.length)).collect();
            shown.sort_unstable();
            assert_eq!(shown, both);
            t.send(Event::PointerUp { point });
        } else {
            for _ in 0..5 {
                t.key(Key::Right);
            }
            t.key(Key::Enter);
        }
        assert_eq!(kicks(&t), both, "mouse: {by_mouse}");
        assert!(t.device.record(4_000).0 == one_hit(KICK, 4_000));
        assert!(t.undo());
        assert_eq!(kicks(&t), [late], "one undo takes back both changes");
    }
}

#[test]
fn a_step_in_which_a_hit_starts_gets_no_other() {
    // The grid's steps are longer than a hit, so there is room after it.
    for start in [0, LATE] {
        let mut t = Test::with_drums();
        t.studio.roll().set_grid(GridSize::Quarter);
        t.put(KICK, start, STEP);
        let point = t.point(KICK, 3, 0.5);
        t.drag(point, point);
        assert_eq!(kicks(&t), [(start, STEP)]);
    }
}

#[test]
fn hits_that_are_pasted_duplicated_or_moved_shorten_a_late_one() {
    let late = (4 * STEP + LATE, STEP);
    let short = (late.0, STEP - LATE);
    let start = || {
        let mut t = Test::with_drums();
        t.put(KICK, late.0, late.1);
        t
    };
    // Moved from another row.
    let mut t = start();
    t.click(SNARE, 5);
    t.drag(t.point(SNARE, 5, 0.5), t.point(KICK, 5, 0.5));
    assert_eq!(kicks(&t), [short, (5 * STEP, STEP)]);
    assert!(t.undo());
    assert_eq!(kicks(&t), [late]);
    // The copy is one beat after the first.
    let mut t = start();
    t.click(KICK, 1);
    t.shortcut('d');
    assert_eq!(kicks(&t), [(STEP, STEP), short, (5 * STEP, STEP)]);
    assert!(t.undo());
    assert_eq!(kicks(&t), [(STEP, STEP), late]);
    let mut t = start();
    t.click(KICK, 0);
    t.key(Key::Home);
    t.shortcut('c');
    for _ in 0..5 {
        t.key(Key::Right);
    }
    t.shortcut('v');
    assert_eq!(kicks(&t), [(0, STEP), short, (5 * STEP, STEP)]);
    assert!(t.undo());
    assert_eq!(kicks(&t), [(0, STEP), late]);
}

#[test]
fn a_hit_is_one_step_of_the_grid_but_at_most_a_sixteenth() {
    for size in GridSize::ALL {
        let mut t = Test::with_drums();
        t.studio.roll().set_grid(size);
        let point = t.point(SNARE, 0, 0.1);
        t.drag(point, point);
        let (_, note) = t.studio.song().notes().next().unwrap();
        let expected = size.ticks().min(STEP);
        assert_eq!((note.start, note.length), (0, expected), "{}", size.name());
    }
    // Also after a long note on another track, whose length stays for the next one there.
    let mut t = Test::with_drums();
    t.click_clip(0);
    t.drag(t.point(60, 0, 0.5), t.point(60, 7, 0.5));
    t.click_clip(1);
    t.click(KICK, 0);
    t.click_clip(0);
    t.click(60, 16);
    assert_eq!(t.notes(), [(60, 0, 8), (60, 16, 8), (KICK, 0, 1)]);
}

#[test]
fn a_hit_moves_but_never_stretches() {
    let mut t = Test::with_drums();
    // Dragging while adding does not lengthen it.
    t.drag(t.point(KICK, 4, 0.5), t.point(KICK, 9, 0.5));
    assert_eq!(t.notes(), [(KICK, 4, 1)]);
    // It moves from anywhere, even where a note has its edges.
    let mut at = 4;
    for (along, pitch) in [(0.05, SNARE), (0.5, TOM), (0.95, CLOSED)] {
        let from = t.notes()[0].0;
        t.drag(t.point(from, at, along), t.point(pitch, at + 2, along));
        at += 2;
        assert_eq!(t.notes(), [(pitch, at, 1)]);
    }
    // It stops at the top and bottom.
    t.drag(t.point(CLOSED, at, 0.5), [5_000.0, 5_000.0]);
    assert_eq!(t.notes(), [(KICK, 31, 1)]);
    t.drag(t.point(KICK, 31, 0.5), [-5_000.0, -5_000.0]);
    assert_eq!(t.notes(), [(TOM, 0, 1)]);
    // Just beside a hit is another step.
    t.click(TOM, 1);
    assert_eq!(t.notes(), [(TOM, 0, 1), (TOM, 1, 1)]);
    let point = t.point(TOM, 0, 0.5);
    t.right_click(point);
    t.choose_context("Delete");
    assert_eq!(t.notes(), [(TOM, 1, 1)]);
}

#[test]
fn a_beat_can_be_written_with_the_keyboard() {
    let mut t = Test::with_drums();
    assert_eq!(t.focused(), Some(t.studio.ids.roll));
    t.key(Key::Enter);
    assert_eq!(t.notes(), [(KICK, 0, 1)]);
    // The keys that stretch a note do nothing.
    for key in [Key::Right, Key::Left] {
        t.key_with(key, OPTION_SHIFT);
        assert_eq!(t.notes(), [(KICK, 0, 1)]);
    }
    t.shortcut('a');
    for (key, pitch) in [
        (Key::Down, KICK),
        (Key::Up, SNARE),
        (Key::Up, CLAP),
        (Key::Up, CLOSED),
        (Key::Up, OPEN),
        (Key::Up, TOM),
        (Key::Up, TOM),
        (Key::Down, OPEN),
    ] {
        t.key(key);
        assert_eq!(t.notes(), [(pitch, 0, 1)]);
    }
    // With nothing chosen, the keyboard moves and the hit stays.
    t.key(Key::Escape);
    t.key(Key::Down);
    t.key(Key::Right);
    t.key(Key::Enter);
    assert_eq!(t.notes(), [(OPEN, 0, 1), (CLOSED, 1, 1)]);
    t.key(Key::Delete);
    assert_eq!(t.notes(), [(OPEN, 0, 1)]);
}

#[test]
fn keys_for_length_and_octave_do_nothing_to_a_hit() {
    let mut t = Test::with_drums();
    t.click(SNARE, 4);
    let held = |shift, command| Modifiers {
        shift,
        command,
        ..Modifiers::default()
    };
    for (key, modifiers) in [
        (Key::Up, held(true, false)),
        (Key::Down, held(true, false)),
        (Key::PageUp, held(false, false)),
        (Key::PageDown, held(false, false)),
        (Key::Left, held(true, false)),
        (Key::Right, held(true, false)),
        (Key::Left, held(true, true)),
        (Key::Right, held(true, true)),
    ] {
        t.key_with(key, modifiers);
        assert_eq!(t.notes(), [(SNARE, 4, 1)], "{key:?} {modifiers:?}");
    }
    // Only adding the hit was a step to undo.
    assert!(t.undo());
    assert!(t.notes().is_empty());

    // Command moves finely in the piano roll, but Steps keeps a hit on the grid.
    t.click(SNARE, 4);
    t.key_with(Key::Left, held(false, true));
    assert_eq!(t.notes(), [(SNARE, 3, 1)]);
    t.key_with(Key::Right, held(false, true));
    assert_eq!(t.notes(), [(SNARE, 4, 1)]);
    assert!(t.undo() && t.undo() && t.undo());
    assert!(t.notes().is_empty());
}

#[test]
fn several_hits_move_by_rows_together() {
    let mut t = Test::with_drums();
    for (pitch, step) in [(KICK, 0), (CLAP, 2), (OPEN, 4)] {
        t.click(pitch, step);
    }
    t.choose_action(NoteAction::ChooseAll);
    t.drag(t.point(CLAP, 2, 0.5), t.point(CLOSED, 3, 0.5));
    let moved = [(SNARE, 1, 1), (CLOSED, 3, 1), (TOM, 5, 1)];
    assert_eq!(t.notes(), moved);
    t.drag(t.point(CLOSED, 3, 0.5), t.point(TOM, 3, 0.5));
    assert_eq!(t.notes(), moved, "the highest has nowhere to go");
    for action in [NoteAction::OctaveUp, NoteAction::OctaveDown] {
        assert!(!t.usable().contains(&action));
    }
}

#[test]
fn hits_that_no_row_shows_are_kept_and_counted() {
    let mut t = Test::with_drums();
    t.put(60, 100, STEP);
    assert_eq!(
        t.status(),
        "1 note on this track has no drum, so it is not shown."
    );
    t.put(61, 100, STEP);
    t.put(127, 100, STEP);
    let text = "3 notes on this track have no drum, so they are not shown.";
    assert_eq!(t.status(), text);
    t.click(KICK, 1);
    // Nothing that is done to all of them changes those.
    let hidden = |t: &Test| -> Vec<Note> {
        let notes = t.studio.song().notes().map(|(_, note)| note);
        notes.filter(|note| note.pitch >= 60).collect()
    };
    let before = hidden(&t);
    assert_eq!(before.len(), 3);
    t.click_on(t.studio.ids.quantise);
    t.choose_action(NoteAction::ChooseAll);
    assert_eq!(t.chosen(), [(KICK, STEP, 2 * STEP)]);
    t.key(Key::Up);
    t.key(Key::Delete);
    assert_eq!(hidden(&t), before);
    assert_eq!(t.studio.song().notes().count(), 3);
    // It is only about this track, and a problem comes first.
    t.studio.clipboard_error = Some("A problem".into());
    t.studio.refresh();
    assert_eq!(t.status(), "A problem");
    t.click_clip(0);
    assert_ne!(t.status(), text);
    t.click_clip(1);
    assert_eq!(t.status(), text);
}

#[test]
fn each_track_has_its_own_rows() {
    let mut t = Test::with_drums();
    t.click_clip(0);
    let before = [0, 31].map(|step| t.cell(60, step));
    t.click(60, 0);
    t.click_clip(1);
    assert!(!before.contains(&t.cell(KICK, 0)));
    t.click(KICK, 0);
    // The drums share the height, whatever is scrolled or zoomed.
    let cells = || PLACES.map(|place| place.pitch);
    let rows = |t: &Test| cells().map(|pitch| t.cell(pitch, 0).y);
    let old = rows(&t);
    t.scroll([0.0, 200.0]);
    let grid = t.areas()[0];
    let point = [grid.x + 100.0, grid.y + 40.0];
    t.send(Event::Zoom {
        point,
        amount: [1.0, 3.0],
    });
    assert_eq!(rows(&t), old);
    let width = t.cell(KICK, 0).w;
    t.send(Event::Zoom {
        point,
        amount: [2.0, 1.0],
    });
    assert!(t.cell(KICK, 0).w > width, "time still zooms");
    t.click_clip(0);
    assert_eq!([0, 31].map(|step| t.cell(60, step)), before);
    assert_eq!(t.pitches(0), [60]);
    assert_eq!(t.pitches(1), [KICK]);
}

#[test]
fn changing_tracks_during_a_drag_lets_go() {
    let mut t = Test::with_drums();
    t.click(KICK, 4);
    let from = t.point(KICK, 4, 0.5);
    let to = t.point(TOM, 8, 0.5);
    t.down(from);
    t.send(Event::PointerMove { point: to });
    t.studio.choose_place(0, &mut t.text);
    t.resize((1000.0, 700.0));
    t.send(Event::PointerMove { point: from });
    t.send(Event::PointerUp { point: from });
    assert_eq!(t.notes(), [(KICK, 4, 1)]);
    // And from a synth to drums.
    let point = t.point(60, 2, 0.5);
    t.down(point);
    t.studio.choose_place(1, &mut t.text);
    t.resize((1000.0, 700.0));
    t.send(Event::PointerMove { point: to });
    t.send(Event::PointerUp { point: to });
    let hits = t.notes().into_iter().filter(|(pitch, ..)| *pitch != 60);
    assert_eq!(hits.collect::<Vec<_>>(), [(KICK, 4, 1)]);
}

/// A melody, and a beat below it.
fn melody_and_beat() -> Test {
    let mut t = Test::new();
    for (pitch, step) in [(48, 0), (55, 4), (60, 10)] {
        t.click(pitch, step);
    }
    t.add_with(DRUMS);
    for (pitch, step) in [(KICK, 0), (CLOSED, 2), (SNARE, 4), (CLOSED, 6), (KICK, 10)] {
        t.click(pitch, step);
    }
    t
}

#[test]
fn each_track_plays_its_own_instrument() {
    let t = melody_and_beat();
    let song = t.studio.song();
    let frames = 100_000;
    let ids = t.ids();
    let alone = |other: TrackId| {
        let mut song = song.clone();
        song.apply(Command::RemoveTrack(other)).unwrap();
        render(&song, frames).0
    };
    let (synth, drums) = (alone(ids[1]), alone(ids[0]));
    let together = render(song, frames).0;
    assert!(synth != drums);
    for (i, sample) in together.iter().enumerate() {
        let sum = synth[i] + drums[i];
        assert!(sum.abs() < 0.8, "{sum}");
        assert_eq!(*sample, sum, "sample {i}");
    }
}

#[test]
fn the_app_and_an_export_play_what_the_song_says() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.add_with(DRUMS);
    t.click(SNARE, 0);
    t.studio
        .apply(Command::SetTempo(Tempo::new(300.0).unwrap()));
    // The hit that the click played.
    while t.listen(4_800) > 0.0 {}
    t.key(Key::Space);
    let heard = t.device.record(24_000).0;
    assert!(heard == render(t.studio.song(), 24_000).0);
    t.key(Key::Space);
    let export = |t: &mut Test, name: &str| {
        t.export();
        t.export_to(folder.join(name));
        t.finish();
        std::fs::read(folder.join(name)).unwrap()
    };
    let drums = export(&mut t, "Drums.wav");
    let song = t.studio.song().clone();
    let expected = fq_compiler::render_to_end(
        &song,
        &fq_compiler::Sounds::default(),
        instrument,
        48_000,
        &mut |_| true,
    );
    let (left, right) = expected.unwrap().unwrap();
    let mut file = Vec::new();
    fq_format::wav::write_stereo(&mut file, 48_000, &left, &right).unwrap();
    assert!(drums == file);
    // A synth with the same note sounds different.
    t.click_clip(0);
    t.put(SNARE, 0, STEP);
    t.use_menu(1, crate::track_list::Choice::Delete);
    assert!(export(&mut t, "Synth.wav") != drums);
}

/// A song whose first track, with the id that every new song has, is this.
fn song_of(kind: &str, pitch: u8) -> Song {
    let empty = Song::default();
    let (id, track) = empty.tracks().next().unwrap();
    let clip = track.clips().next().unwrap().0;
    let new = Track::new(track.info().clone(), track.instrument().0).with_clip(clip, two_bars());
    let mut song = Song::with_track(id, new.with_kind(kind)).unwrap();
    let note = Note {
        pitch,
        velocity: 100,
        start: 0,
        length: STEP,
    };
    let add = Command::AddNote(clip, song.new_note_id(), note);
    song.apply(add).unwrap();
    song
}

#[test]
fn an_unknown_instrument_is_silent_and_kept() {
    let mut song = song_of("somebody.else", 60);
    let mut t = Test::new();
    let id = song.new_track_id();
    let track = Track::new(song.new_track_info(), song.new_device_id())
        .with_clip(song.new_clip_id(), two_bars());
    let add = Command::AddTrack(id, 1, Box::new(track.with_kind(drum_kit::ID)));
    song.apply(add).unwrap();
    t.studio.replace_song(Some(song), &mut t.text);
    t.studio.refresh();
    t.resize((1000.0, 700.0));
    let name = t.names()[0].clone();
    let text = format!(
        "“{name}” has an instrument that this version of Echea does not have, so it is \
         silent."
    );
    assert_eq!(t.status(), text);
    // Its notes are in the usual grid.
    assert_eq!(t.on_screen().len(), 1);
    t.click(64, 4);
    assert_eq!(t.pitches(0).len(), 2);
    t.key(Key::Space);
    assert_eq!(t.listen(48_000), 0.0);
    t.key(Key::Space);
    // The Sound tab says so, and has nothing to turn.
    t.show_sound_tab();
    assert_eq!(t.controls().len(), 0);
    assert_eq!(
        t.studio.sound_panel.message(&t.studio.tree).as_deref(),
        Some("This version of Echea cannot play this instrument. It is kept in your song.")
    );
    let kind = t.studio.song().tracks().next().unwrap().1.kind();
    assert_eq!(kind, "somebody.else");
    // The other track plays.
    t.click_clip(1);
    assert_eq!(t.status(), text);
    t.click(KICK, 0);
    while t.listen(4_800) > 0.0 {}
    t.key(Key::Space);
    assert!(t.listen(4_800) > 0.05);
    // An effect cannot take the place of an instrument.
    assert!(crate::sound::known_instrument(fq_devices::echo::ID).is_none());
}

#[test]
fn another_song_opens_with_its_own_instrument() {
    let songs = [song_of(Track::SYNTH, 45), song_of(drum_kit::ID, 45)];
    for (first, second) in [(0, 1), (1, 0)] {
        let mut t = Test::new();
        t.studio
            .replace_song(Some(songs[first].clone()), &mut t.text);
        t.key(Key::Space);
        assert!(t.listen(4_800) > 0.05);
        t.studio
            .replace_song(Some(songs[second].clone()), &mut t.text);
        t.resize((1000.0, 700.0));
        assert_eq!(t.studio.roll().is_drums(), second == 1);
        t.wait(96_000);
        assert_eq!(t.listen(4_800), 0.0);
        t.key(Key::Space);
        let heard = t.device.record(STEP_SAMPLES);
        assert!(heard == render(&songs[second], STEP_SAMPLES));
    }
}

#[test]
fn a_drum_track_is_the_same_after_quitting() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.add_with(DRUMS);
    for (pitch, step) in [(KICK, 0), (OPEN, 2), (CLOSED, 4), (TOM, 7)] {
        t.click(pitch, step);
    }
    t.show_sound_tab();
    let (dial, _) = t.controls()[0];
    t.turn(dial, -30.0);
    t.save_as(folder.join("Beat.echea"));
    let song = t.studio.song().clone();
    let sound = render(&song, 200_000);
    t.quit();
    drop(t);
    let t = folder.launch();
    assert_eq!(*t.studio.song(), song);
    assert!(render(t.studio.song(), 200_000) == sound);
}

#[test]
fn letters_and_pads_play_the_drums() {
    let mut t = Test::with_drums();
    t.command_shift_k();
    assert_eq!(t.status(), "Play the drums with A S D F G H.");
    for (i, (letter, place)) in "asdfgh".chars().zip(PLACES).enumerate() {
        t.play(letter);
        assert_eq!(t.held(), [place.pitch]);
        let heard = t.device.record(4_000).0;
        assert!(heard == one_hit(place.pitch, 4_000), "{}", place.name);
        t.lift(letter);
        while t.listen(4_800) > 0.0 {}
        let keys = t.studio.tree.rect(t.studio.ids.keys);
        let x = keys.x + keys.w * (i as f32 + 0.5) / 6.0;
        t.down([x, keys.y + 40.0]);
        assert_eq!(t.held(), [place.pitch]);
        let point = [x, keys.y + 40.0];
        t.send(Event::PointerUp { point });
        assert!(t.held().is_empty());
        while t.listen(4_800) > 0.0 {}
    }
    // The other letters do nothing, and nor do Z and X.
    for letter in "wjk;zx".chars() {
        t.play(letter);
        assert!(t.held().is_empty(), "{letter}");
        t.lift(letter);
    }
    t.play('a');
    assert_eq!(t.held(), [KICK]);
    t.lift('a');
    t.click_clip(0);
    assert!(t.status().starts_with("Playing C3 to B4."));
    t.play('a');
    assert_eq!(t.held(), [48], "the piano has not moved");
    t.lift('a');
}

#[test]
fn choosing_another_track_ends_what_is_held() {
    let mut t = Test::with_drums();
    t.command_shift_k();
    t.click_clip(0);
    t.play('a');
    t.wait(STEP_SAMPLES);
    assert!(t.sum(4_800) > 1.0);
    t.click_clip(1);
    assert!(t.held().is_empty());
    assert!(t.is_silent());
    // A letter plays a drum at once, although the other is still down.
    t.play('s');
    assert_eq!(t.held(), [SNARE]);
    assert!(t.listen(4_800) > 0.05);
    t.lift('a');
    assert_eq!(t.held(), [SNARE]);
}

#[test]
fn a_recorded_hit_is_a_sixteenth_however_long_the_key_is_held() {
    let mut t = Test::with_drums();
    t.command_shift_k();
    t.shortcut('r');
    t.wait(STEP_SAMPLES);
    t.play('a');
    t.wait(16 * STEP_SAMPLES);
    t.lift('a');
    t.wait(STEP_SAMPLES);
    t.key(Key::Space);
    let notes: Vec<_> = t.studio.song().notes().map(|(_, note)| note).collect();
    assert_eq!(notes.len(), 1);
    assert_eq!((notes[0].pitch, notes[0].length), (KICK, STEP));
    // A synth's note is as long as it was held.
    t.click_clip(0);
    t.shortcut('r');
    t.wait(STEP_SAMPLES);
    t.play('a');
    t.wait(8 * STEP_SAMPLES);
    t.lift('a');
    t.wait(STEP_SAMPLES);
    t.key(Key::Space);
    let (_, track) = t.studio.song().tracks().next().unwrap();
    let (_, clip) = track.clips().next().unwrap();
    assert!(clip.notes().all(|(_, note)| note.length > 7 * STEP));
}

#[test]
fn the_sound_tab_has_the_controls_of_the_kit() {
    let mut t = Test::with_drums();
    t.size = Size::new(1280.0, 800.0);
    t.show_sound_tab();
    let (name, _) = t.studio.sound_panel.shown_name(&t.studio.tree, None);
    assert_eq!(name, "Drum kit");
    let kit = fq_devices::create(drum_kit::ID).unwrap().descriptor();
    let controls: Vec<_> = t.studio.sound_panel.controls().collect();
    let controls: Vec<_> = controls.iter().map(|(id, p)| (*id, p.id)).collect();
    assert_eq!(controls.len(), 42);
    assert!(kit.parameters.iter().all(|p| {
        let same = controls.iter().filter(|(_, id)| *id == p.id);
        same.count() == 1
    }));
    let chosen = t.studio.tracks.chosen;
    for (i, (widget, id)) in controls.into_iter().enumerate() {
        if i % 7 == 0 {
            // Each drum's controls come with its pad, which also plays it.
            t.click_on(t.studio.sound_panel.pads()[i / 7]);
            t.device.record(96_000);
        }
        let before = t.studio.song().clone();
        // Dirt starts at its lowest, so it can only go up.
        let up = if id.0 % 10 == 5 { 20.0 } else { -20.0 };
        t.turn(widget, up);
        // Only that control changed, and only on this track.
        let track = t.studio.song().track(chosen).unwrap();
        let values: Vec<_> = track.instrument().1.controls().collect();
        assert_eq!(values.len(), 1);
        assert_eq!(values[0].0, ControlId(id.0));
        assert_eq!(t.listen(4_800), 0.0, "{id:?} makes no sound of its own");
        assert!(t.undo());
        assert_eq!(*t.studio.song(), before);
    }
}

#[test]
fn each_pad_plays_its_own_drum_and_changes_nothing() {
    let hear = |place: usize| {
        let mut t = Test::with_drums();
        t.size = Size::new(1280.0, 800.0);
        t.show_sound_tab();
        let start = t.studio.song().clone();
        let id = t.studio.sound_panel.pads()[place];
        t.click_on(id);
        assert_eq!(t.studio.song(), &start);
        let heard = t.device.record(9_600);
        assert!(heard.0.iter().any(|sample| sample.abs() > 0.01));
        // Its controls show, and no other drum's.
        let shown = t.studio.sound_panel.controls();
        let shown: Vec<_> = shown.filter(|(id, _)| t.is_visible(*id)).collect();
        let name = drum_kit::PLACES[place].name;
        assert_eq!(shown.len(), 7);
        assert!(shown.iter().all(|(_, p)| p.name == name || p.group == name));
        // Space plays the song, and not the drum again.
        t.key(Key::Space);
        assert!(t.studio.is_playing());
        t.key(Key::Space);
        t.device.record(48_000);
        // The small button plays the same.
        t.click_on(t.studio.sound_panel.hear());
        assert!(
            t.device
                .record(9_600)
                .0
                .iter()
                .any(|sample| sample.abs() > 0.01)
        );
        assert_eq!(t.studio.song(), &start);
        heard
    };
    let heard: Vec<_> = (0..drum_kit::PLACES.len()).map(hear).collect();
    for (i, drum) in heard.iter().enumerate() {
        assert!(heard[..i].iter().all(|other| other != drum), "{i}");
    }
}

#[test]
fn the_synths_panel_is_as_it_was_after_the_drums() {
    let mut t = Test::with_drums();
    t.size = Size::new(1280.0, 800.0);
    t.click_clip(0);
    t.show_sound_tab();
    t.turn(t.controls()[0].0, 20.0);
    t.click_on(t.studio.sound_panel.more());
    let look = |t: &Test| -> Vec<_> {
        let controls = t.controls().into_iter();
        let value = |id| t.studio.tree.get::<Dial>(id).map(Dial::value);
        controls
            .map(|(id, _)| (id, t.studio.tree.rect(id), value(id)))
            .collect()
    };
    let synth = look(&t);
    assert!(synth.len() > 30);
    t.studio.choose_place(1, &mut t.text);
    t.show_sound_tab();
    let drums = look(&t);
    assert_eq!(drums.len(), 42);
    // What belongs to the synth cannot be reached.
    assert!(synth.iter().all(|(id, ..)| !t.is_visible(*id)));
    t.studio.choose_place(0, &mut t.text);
    t.show_sound_tab();
    assert_eq!(look(&t), synth);
    assert!(drums.iter().all(|(id, ..)| !t.is_visible(*id)));
}

#[test]
fn every_drum_fits_at_every_size() {
    let small = crate::SMALLEST_WINDOW;
    let large = (1280.0, 800.0);
    for (size, expanded, keys) in [
        (small, false, false),
        (small, false, true),
        (small, true, true),
        (large, false, false),
        (large, false, true),
        (large, true, false),
        (large, true, true),
    ] {
        let mut t = Test::with_drums();
        t.expand(expanded);
        t.show_keys(keys);
        t.resize(size);
        let grid = t.areas()[0];
        let cells = PLACES.map(|place| t.cell(place.pitch, 0));
        for (i, cell) in cells.iter().enumerate() {
            assert!((18.0..=32.0).contains(&cell.h), "{} at {size:?}", cell.h);
            assert_eq!(cell.h, cells[0].h);
            let inside = cell.y >= grid.y - 0.01 && cell.y + cell.h <= grid.y + grid.h + 0.01;
            assert!(inside, "{cell:?} is not in {grid:?}");
            assert!(cells[..i].iter().all(|other| other.y != cell.y));
        }
        // They use the room that there is.
        assert!(cells[0].h >= 32.0_f32.min(grid.h / 6.0) - 0.01);
        for place in PLACES {
            t.click(place.pitch, 3);
        }
        assert_eq!(t.on_screen().len(), 6, "at {size:?}");
        // Every pad shows too, with the controls of the chosen drum.
        t.show_sound_tab();
        let panel = t.studio.tree.rect(t.studio.ids.sound.id);
        let is_low = panel.h < 264.0;
        let mut shown = t.studio.sound_panel.pads().to_vec();
        shown.extend(t.controls()[..7].iter().map(|(id, _)| *id));
        assert_eq!(shown.len(), 13);
        for id in shown {
            let rect = t.studio.tree.rect(id);
            assert!(rect.x >= panel.x && rect.x + rect.w <= panel.x + panel.w);
            // With the keys as well, the panel scrolls down.
            assert!(rect.y >= panel.y);
            assert!(is_low || rect.y + rect.h <= panel.y + panel.h, "{panel:?}");
        }
    }
}

#[test]
fn messages_about_a_track_fit_the_smallest_window() {
    let mut t = Test::with_drums();
    t.resize(crate::SMALLEST_WINDOW);
    t.put(60, 0, STEP);
    t.put(61, 0, STEP);
    t.resize(crate::SMALLEST_WINDOW);
    let room = t.studio.tree.rect(t.studio.ids.status).w;
    let text = t.status().to_owned();
    let width = t.text.layout(&text, fq_ui::look::SMALL_TEXT, None).width();
    assert!(width <= room, "{width} in {room}");
}

#[test]
fn drum_rows_share_the_height_when_a_song_opens_and_cannot_zoom() {
    let mut t = Test::new();
    t.studio
        .replace_song(Some(song_of(drum_kit::ID, KICK)), &mut t.text);
    t.studio.run(ActionId::Steps, false, &mut t.text);
    for (size, expected) in [
        ((1280.0, 1000.0), Some(32.0)),
        (crate::SMALLEST_WINDOW, None),
    ] {
        t.resize(size);
        let grid = t.areas()[0];
        let expected = expected.unwrap_or((grid.h / 6.0).min(32.0));
        let height = |t: &Test| t.cell(KICK, 0).h;
        assert!((height(&t) - expected).abs() < 0.01, "{}", height(&t));
        for by in [3.0, 0.2] {
            t.send(Event::Zoom {
                point: [grid.x + 100.0, grid.y + 40.0],
                amount: [1.0, by],
            });
            t.resize(size);
            assert!((height(&t) - expected).abs() < 0.01, "{}", height(&t));
        }
    }
    t.show_keys(true);
    t.resize(crate::SMALLEST_WINDOW);
    let grid = t.areas()[0];
    assert!((t.cell(KICK, 0).h - grid.h / 6.0).abs() < 0.01);
    t.send(Event::Zoom {
        point: [grid.x + 100.0, grid.y + 40.0],
        amount: [1.0, 1.4],
    });
    assert!((t.cell(KICK, 0).h - grid.h / 6.0).abs() < 0.01);
}

#[test]
fn a_kit_from_find_is_one_step_and_plays_the_kick() {
    let mut t = Test::with_drums();
    t.put(SNARE, 0, STEP);
    let effect = ActionId::AddEffect(fq_devices::echo::ID);
    t.studio.run(effect, false, &mut t.text);
    t.studio.refresh();
    t.device.record(96_000);
    let start = t.studio.song().clone();
    let kit = &KITS[5];
    let entries = t.studio.entries();
    let found = entries
        .iter()
        .find(|e| e.action == ActionId::Preset(kit.id));
    let found = found.expect("Find lists the kit");
    assert_eq!(
        (found.name.as_str(), found.reason),
        ("Sound: Paper Cuts", None)
    );

    t.studio.run(ActionId::Preset(kit.id), false, &mut t.text);
    t.studio.refresh();
    // The kick, and not another drum.
    let heard = t.device.record(9_600).0;
    assert!(heard.iter().any(|sample| sample.abs() > 0.01));
    let chosen = t.studio.song().track(t.studio.tracks.chosen).unwrap();
    let was = start.track(t.studio.tracks.chosen).unwrap();
    let sound = chosen.instrument().1;
    let values: Vec<_> = sound.controls().map(|(id, v)| (id.0, v)).collect();
    let mut expected: Vec<_> = kit.values.iter().map(|(id, v)| (id.0, *v)).collect();
    expected.sort_by_key(|(id, _)| *id);
    assert_eq!(values, expected);
    assert_eq!(sound.preset().map(|preset| preset.0), Some(kit.id.0));
    assert!(chosen.clips().eq(was.clips()), "the notes stay");
    assert!(chosen.effects().eq(was.effects()));
    assert_eq!(chosen.info(), was.info(), "and its volume");
    assert!(t.undo());
    assert_eq!(*t.studio.song(), start);
}

#[test]
fn each_arrow_and_the_list_choose_a_kit_in_one_undo_step() {
    let mut t = Test::with_drums();
    t.show_sound_tab();
    let start = t.studio.song().clone();
    let [before, after] = t.studio.sound_panel.steps();
    for arrow in [before, after] {
        t.click_on(arrow);
        assert_ne!(*t.studio.song(), start);
        assert!(t.undo());
        assert_eq!(*t.studio.song(), start);
    }
    t.choose_preset(3);
    assert_ne!(*t.studio.song(), start);
    assert!(t.undo());
    assert_eq!(*t.studio.song(), start);
}

#[test]
fn a_kit_chosen_while_the_song_plays_is_not_tried_out() {
    let mut t = Test::with_drums();
    t.key(Key::Space);
    t.device.record(48_000);
    t.studio
        .run(ActionId::Preset(KITS[1].id), false, &mut t.text);
    let heard = t.device.record(9_600).0;
    assert!(heard.iter().all(|sample| *sample == 0.0));
}

#[test]
fn a_kits_pad_plays_as_softly_as_the_keys_and_the_small_button_does_not() {
    let loudest = |softer: bool, small_button: bool| {
        let mut t = Test::with_drums();
        t.size = Size::new(1280.0, 800.0);
        t.command_shift_k();
        if softer {
            t.play('5');
            t.lift('5');
        }
        t.show_sound_tab();
        // Until the instrument that choosing the track tried has faded.
        while t.listen(4_800) > 0.0 {}
        let id = if small_button {
            t.studio.sound_panel.hear()
        } else {
            t.studio.sound_panel.pads()[0]
        };
        t.click_on(id);
        t.listen(9_600)
    };
    let (soft, plain) = (loudest(true, false), loudest(false, false));
    assert!(soft > 0.0 && soft < plain, "{soft} {plain}");
    assert_eq!(loudest(true, true), loudest(false, true));
}
