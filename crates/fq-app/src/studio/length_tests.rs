//! Chooses how many bars repeat, as a person would.

use fq_model::{ClipId, ClipTimes, LoopRange, MoveKind, Note, NoteId, NoteMoveKind};
use fq_time::{TICKS_PER_SIXTEENTH, bar_start};
use fq_ui::menu::{MenuButton, MenuItem};
use fq_ui::text_field::TextField;

use super::{file_tests::Folder, live_tests::offline, tests::Test, *};
use crate::part_length::BARS;

const BUSY: &str = "Another clip is in the way, so the length has not changed.";

impl Test {
    /// Chooses from the length menu with the keyboard.
    fn choose_length(&mut self, bars: i64) {
        self.click_on(self.studio.ids.length);
        self.key(Key::Home);
        let place = BARS.iter().position(|other| *other == bars).unwrap();
        (0..place).for_each(|_| self.key(Key::Down));
        self.key(Key::Enter);
    }

    fn length_menu(&self) -> &MenuButton {
        self.studio.tree.get(self.studio.ids.length).unwrap()
    }

    /// What the button shows, and whether its choices can be used.
    fn length_shown(&self) -> (String, bool) {
        let menu = self.length_menu();
        let items = menu.items().iter();
        let can = items.clone().any(|item| *item != item.clone().disabled());
        (menu.shown()[0].to_owned(), can)
    }

    fn lengths(&self) -> (i64, Vec<(i64, i64)>) {
        let song = self.studio.song();
        let bars = |ticks: i64| ticks / bar_start(1);
        let clips = song.tracks().flat_map(|(_, track)| track.clips());
        let times = clips.map(|(_, clip)| clip.times());
        let each = times.map(|times| (bars(times.loop_length), bars(times.length)));
        (bars(song.loop_length()), each.collect())
    }
}

#[test]
fn the_button_shows_the_length_and_its_menu_changes_it_as_one_step() {
    let mut t = Test::new();
    assert_eq!(t.length_shown(), ("2 bars".into(), true));
    assert_eq!(t.length_menu().chosen(), Some(1));
    t.choose_length(4);
    assert_eq!(t.lengths(), (4, vec![(4, 4)]));
    assert_eq!(t.status(), "This clip is now 4 bars long.");
    assert_eq!(t.length_shown(), ("4 bars".into(), true));
    assert!(t.undo());
    assert_eq!(t.lengths(), (2, vec![(2, 2)]));
    assert!(!t.undo());
}

#[test]
fn hidden_notes_and_repeating_parts_are_said() {
    let mut t = Test::new();
    t.click(60, 20);
    t.choose_length(1);
    let hidden = "This clip is now 1 bar long. Notes after that are hidden, not deleted.";
    assert_eq!(t.status(), hidden);
    assert_eq!(t.studio.song().notes().count(), 1);
    t.choose_length(4);
    assert_eq!(t.studio.song().notes().count(), 1);
    t.add_with(1);
    t.choose_length(1);
    assert_eq!(
        t.status(),
        "This clip is now 1 bar long, and repeats to fill the loop."
    );
    assert_eq!(t.lengths(), (4, vec![(4, 4), (1, 4)]));
}

#[test]
fn find_has_the_same_choices() {
    let mut t = Test::new();
    t.studio.run(ActionId::PartLength(8), false, &mut t.text);
    t.studio.refresh();
    assert_eq!(t.lengths(), (8, vec![(8, 8)]));
    let names: Vec<_> = t.studio.entries().into_iter().map(|e| e.name).collect();
    for name in ["Length: 1 bar", "Length: 16 bars"] {
        assert!(names.iter().any(|other| other == name), "{name}");
    }
}

#[test]
fn a_clip_in_the_way_keeps_the_length() {
    let mut t = Test::new();
    let song = t.studio.song();
    let (track, _) = song.tracks().next().unwrap();
    let clip = fq_model::Clip::new(ClipTimes::new(bar_start(3), bar_start(2)));
    let add = Command::AddClip(track, song.new_clip_id(), Box::new(clip));
    t.studio.apply(add);
    t.studio.refresh();
    t.choose_length(4);
    assert_eq!(t.status(), BUSY);
    assert_eq!(t.lengths().0, 2);
}

#[test]
fn a_new_track_fills_the_loop() {
    let mut t = Test::new();
    t.choose_length(4);
    t.add_with(0);
    assert_eq!(t.lengths(), (4, vec![(4, 4), (4, 4)]));
    // With the loop off, it is two bars as before.
    let range = t.studio.song().loop_range();
    t.studio
        .apply(Command::SetLoop(LoopRange { on: false, ..range }));
    t.add_with(1);
    assert_eq!(t.lengths().1[2], (2, 2));
}

#[test]
fn the_length_stays_in_sight_if_all_of_it_was() {
    let mut t = Test::new();
    let end = |t: &Test| t.cell(60, 31).x + t.cell(60, 31).w;
    let width = end(&t);
    t.choose_length(8);
    let last = t.cell(60, 127);
    assert!((last.x + last.w - width).abs() < 1.0, "{last:?} {width}");
    // Zoomed in, the view stays where it was.
    let mut t = Test::new();
    (0..4).for_each(|_| _ = t.shortcut(']'));
    let first = t.cell(60, 0);
    t.choose_length(8);
    assert_eq!(t.cell(60, 0), first);
}

/// Where the last sixteenth of a part ends, and where the grid does.
fn right_edges(t: &Test, bars: i64) -> (f32, f32) {
    let last = t.cell(60, 16 * bars - 1);
    let grid = t.grid();
    (last.x + last.w, grid.x + grid.w)
}

// The window opens zoomed to a readable size, which leaves no room for a long part when the
// window is small or the Instruments panel is open.
#[test]
fn a_long_part_is_wholly_in_view_in_small_windows() {
    for (size, bars) in [
        ((960.0, 640.0), 8),
        ((1047.0, 700.0), 8),
        (crate::SMALLEST_WINDOW, 8),
        (crate::SMALLEST_WINDOW, 16),
        ((1280.0, 800.0), 16),
    ] {
        let mut t = Test::new();
        t.resize(size);
        t.choose_length(bars);
        let (end, grid) = right_edges(&t, bars);
        assert!(end <= grid + 0.5, "{bars} bars at {size:?}: {end} {grid}");
        // And it stays so when the window changes.
        t.resize(crate::SMALLEST_WINDOW);
        let (end, grid) = right_edges(&t, bars);
        assert!(end <= grid + 0.5, "{bars} bars, made smaller: {end} {grid}");
    }
}

#[test]
fn a_long_part_stays_in_view_when_its_clip_is_chosen_again() {
    let mut t = Test::new();
    t.resize(crate::SMALLEST_WINDOW);
    t.choose_length(8);
    let first = t.studio.tracks.clip;
    let drums = ActionId::AddTrack(fq_devices::drum_kit::ID);
    t.studio.run(drums, false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    assert_ne!(t.studio.tracks.clip, first);
    t.studio.run(ActionId::Undo, false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.studio.tracks.clip, first);
    let (end, grid) = right_edges(&t, 8);
    assert!(end <= grid + 0.5, "{end} {grid}");
}

#[test]
fn the_choices_are_faint_while_recording_and_without_a_clip() {
    let mut t = Test::new();
    t.studio.toggle_recording();
    t.studio.refresh();
    assert!(!t.length_shown().1);
    t.studio.run(ActionId::PartLength(4), false, &mut t.text);
    assert_eq!(t.lengths().0, 2);
    t.studio.toggle_recording();
    t.studio.refresh();
    assert!(t.length_shown().1);
    let id = t.studio.tracks.clip.unwrap();
    t.studio.apply(Command::RemoveClip(id));
    t.studio.refresh();
    assert_eq!(t.length_shown(), ("Bars".into(), false));
}

#[test]
fn a_length_that_is_not_in_the_menu_is_shown() {
    let mut t = Test::new();
    let id = t.studio.tracks.clip.unwrap();
    let track = t.studio.tracks.chosen;
    let times = ClipTimes::new(0, bar_start(32));
    t.studio.apply(Command::ChangeClip(id, track, times));
    t.studio.refresh();
    assert_eq!(t.length_shown().0, "32 bars");
    assert_eq!(t.length_menu().chosen(), None);
}

#[test]
fn it_changes_while_the_song_plays() {
    let mut t = Test::new();
    t.click(60, 0);
    t.studio.toggle_playing();
    t.choose_length(4);
    assert!(t.studio.is_playing());
    assert_eq!(t.lengths().0, 4);
}

#[test]
fn a_song_of_four_bars_opens_the_same() {
    let folder = Folder::new();
    let place = folder.join("Tune.echea");
    let mut t = folder.start();
    t.click(60, 4);
    t.choose_length(4);
    t.save_as(place.clone());
    let saved = t.studio.song().clone();
    drop(t);
    let mut t = folder.start();
    t.open(place);
    assert_eq!(t.studio.song().loop_range(), saved.loop_range());
    assert_eq!(t.length_shown().0, "4 bars");
    assert_eq!(t.lengths().1, vec![(4, 4)]);
}

/// The drums play the same hits in bars 3 and 4 as in bars 1 and 2.
#[test]
fn a_two_bar_drum_part_repeats_under_a_longer_bass() {
    let mut t = Test::new();
    t.add_with(1);
    t.click(36, 0);
    t.click(38, 4);
    t.click_clip(0);
    t.choose_length(4);
    let song = t.studio.song();
    let mut drums = song.clone();
    let (bass, _) = drums.tracks().next().unwrap();
    drums.apply(Command::RemoveTrack(bass)).unwrap();
    let bar = 96_000;
    let (left, _) = fq_compiler::render_offline(
        &drums,
        &fq_compiler::Sounds::default(),
        0,
        crate::sound::instrument,
        48_000,
        256,
        4 * bar,
    )
    .unwrap();
    assert!(left[..2 * bar].iter().any(|sample| *sample != 0.0));
    let loudness = |from: usize| {
        let samples = left[from..from + 2 * bar].iter();
        samples.map(|sample| f64::from(sample.abs())).sum::<f64>()
    };
    let (first, second) = (loudness(0), loudness(2 * bar));
    // The kit's noise differs from hit to hit, so compare how loud they are.
    assert!((first - second).abs() < 0.05 * first, "{first} {second}");
}

#[test]
fn the_button_shows_in_the_smallest_window_and_a_large_one() {
    for size in [crate::SMALLEST_WINDOW, (1280.0, 800.0)] {
        let mut t = Test::new();
        t.resize(size);
        let length = t.studio.ids.length;
        assert!(t.is_visible(length), "{size:?}");
        t.studio.run(
            ActionId::AddTrack(fq_devices::drum_kit::ID),
            false,
            &mut t.text,
        );
        t.studio.refresh();
        t.studio.layout(t.size, &mut t.text);
        assert!(t.studio.roll().shows_steps());
        assert!(t.is_visible(length), "drums with steps, {size:?}");
        assert!(t.is_visible(t.studio.ids.note_menu), "{size:?}");
    }
}

impl Test {
    /// Chooses "Other…", types this over the old length, and presses Enter.
    fn type_length(&mut self, typed: &str) {
        self.open_other();
        self.type_text(typed);
        self.key(Key::Enter);
    }

    fn typed_length(&self) -> String {
        let field = self
            .studio
            .tree
            .get::<TextField>(self.studio.ids.length_field);
        field.expect("this widget is a field").text().to_owned()
    }

    fn open_other(&mut self) {
        self.click_on(self.studio.ids.length);
        self.key(Key::End);
        self.key(Key::Enter);
    }
}

#[test]
fn any_length_can_be_typed_as_bars_beats_and_sixteenths() {
    for (typed, length, label, said) in [
        ("5", bar_start(5), "5 bars", "5 bars"),
        (
            "1.2",
            bar_start(1) + 8 * TICKS_PER_SIXTEENTH,
            "1.2.0",
            "1 bar 2 beats",
        ),
        (
            "0.3.1",
            13 * TICKS_PER_SIXTEENTH,
            "0.3.1",
            "3 beats 1 sixteenth",
        ),
        ("32", bar_start(32), "32 bars", "32 bars"),
    ] {
        let mut t = Test::new();
        t.type_length(typed);
        let song = t.studio.song();
        assert_eq!(song.loop_length(), length, "{typed}");
        let times = song.tracks().next().unwrap().1.clips().next().unwrap().1;
        assert_eq!(times.times(), ClipTimes::new(0, length), "{typed}");
        assert_eq!(t.status(), format!("This clip is now {said} long."));
        assert_eq!(t.length_shown().0, label);
        assert_eq!(t.focused(), Some(t.studio.ids.roll));
        assert!(t.undo());
        assert_eq!(t.studio.song().loop_length(), bar_start(2));
        assert!(!t.undo());
    }
}

#[test]
fn the_field_starts_with_the_length_and_escape_leaves_it() {
    let mut t = Test::new();
    t.type_length("1.2");
    t.open_other();
    assert_eq!(t.typed_length(), "1.2.0");
    t.type_text("8");
    t.key(Key::Escape);
    assert_eq!(
        t.studio.song().loop_length(),
        bar_start(1) + 8 * TICKS_PER_SIXTEENTH
    );
    assert!(t.is_visible(t.studio.ids.length));
    assert_eq!(t.focused(), Some(t.studio.ids.roll));
}

#[test]
fn a_click_elsewhere_applies_what_was_typed() {
    let mut t = Test::new();
    t.open_other();
    t.type_text("3");
    t.click(60, 0);
    assert_eq!(t.studio.song().loop_length(), bar_start(3));
    assert!(t.is_visible(t.studio.ids.length));
}

#[test]
fn what_cannot_be_a_length_changes_nothing() {
    let wrong = "Type the length as bars.beats.sixteenths, such as 2.3.0.";
    for typed in ["0", "two", "1.2.3.4", "-1", "1..2", "99999999999"] {
        let mut t = Test::new();
        t.type_length(typed);
        assert_eq!(t.status(), wrong, "{typed}");
        assert_eq!(t.studio.song().loop_length(), bar_start(2));
        // Nothing was put on the list to undo.
        let before = t.studio.song().clone();
        t.undo();
        assert_eq!(*t.studio.song(), before);
    }
    let mut t = Test::new();
    t.type_length("9999");
    assert!(
        t.status()
            .starts_with("The length has not changed, because ")
    );
    assert_eq!(t.studio.song().loop_length(), bar_start(2));
}

#[test]
fn the_field_shows_in_the_smallest_window() {
    let mut t = Test::new();
    t.resize(crate::SMALLEST_WINDOW);
    t.open_other();
    assert!(t.is_visible(t.studio.ids.length_field));
    assert!(t.is_visible(t.studio.ids.note_menu));
}

// The grid changes size under the pointer, so a note would not land where it was aimed.
#[test]
fn a_click_on_the_grid_uses_the_length_and_draws_nothing() {
    let mut t = Test::new();
    let notes = t.studio.song().notes().count();
    t.open_other();
    t.type_text("3");
    t.click(61, 2);
    assert_eq!(t.studio.song().loop_length(), bar_start(3));
    assert_eq!(t.studio.song().notes().count(), notes);
    // From then on a click draws as usual.
    t.click(61, 2);
    assert_eq!(t.studio.song().notes().count(), notes + 1);
}

#[test]
fn tab_uses_what_was_typed_and_undo_drops_it() {
    let mut t = Test::new();
    t.open_other();
    t.type_text("3");
    t.key(Key::Tab);
    assert_eq!(t.studio.song().loop_length(), bar_start(3));
    assert_eq!(t.focused(), Some(t.studio.ids.roll));

    t.open_other();
    t.type_text("5");
    t.do_action(ActionId::Undo);
    assert_eq!(t.studio.song().loop_length(), bar_start(3));
    assert!(t.is_visible(t.studio.ids.length));
}

#[test]
fn find_opens_the_field_too() {
    let mut t = Test::new();
    t.do_action(ActionId::PartLengthOther);
    assert_eq!(t.typed_length(), "2");
    assert_eq!(t.focused(), Some(t.studio.ids.length_field));
    t.type_text("2.1");
    t.key(Key::Enter);
    assert_eq!(t.status(), "This clip is now 2 bars 1 beat long.");
}

impl Test {
    fn do_action(&mut self, action: ActionId) {
        self.studio.run(action, false, &mut self.text);
        self.studio.layout(self.size, &mut self.text);
    }
}

impl Test {
    /// Chooses "Double" from the length menu with the keyboard.
    fn double(&mut self) {
        self.click_on(self.studio.ids.length);
        self.key(Key::Home);
        (0..BARS.len()).for_each(|_| self.key(Key::Down));
        self.key(Key::Enter);
    }

    /// The pitch, start and length of every note, with places in sixteenths.
    fn written(&self) -> Vec<(u8, i64, i64)> {
        let mut notes = self.notes();
        notes.sort_by_key(|&(pitch, start, _)| (start, pitch));
        notes
    }

    fn chosen_clip(&self) -> ClipId {
        self.studio.tracks.clip.unwrap()
    }

    fn put_note(&mut self, pitch: u8, start: i64, length: i64) -> NoteId {
        let id = self.studio.song().new_note_id();
        let note = Note {
            pitch,
            velocity: 100,
            start: start * TICKS_PER_SIXTEENTH,
            length: length * TICKS_PER_SIXTEENTH,
        };
        let clip = self.chosen_clip();
        self.studio.apply(Command::AddNote(clip, id, note));
        self.studio.history.end_step();
        id
    }
}

#[test]
fn double_copies_the_part_into_a_new_half_as_one_step() {
    let mut t = Test::new();
    t.choose_length(1);
    t.put_note(60, 0, 2);
    t.put_note(64, 8, 4);
    let before = t.studio.song().clone();
    t.double();
    assert_eq!(t.lengths(), (2, vec![(2, 2)]));
    assert_eq!(
        t.written(),
        [(60, 0, 2), (64, 8, 4), (60, 16, 2), (64, 24, 4)]
    );
    assert_eq!(
        t.status(),
        "This clip is now 2 bars long, and the new half is a copy of the first."
    );
    assert!(t.undo());
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn a_part_doubled_twice_sounds_like_the_bar_played_four_times() {
    let mut t = Test::new();
    t.choose_length(1);
    t.put_note(60, 0, 2);
    // It crosses the end of the part, where it is cut.
    t.put_note(48, 12, 8);
    let mut repeated = t.studio.song().clone();
    let clip = t.chosen_clip();
    let track = repeated.track_of(clip).unwrap();
    let mut times = repeated.clip(clip).unwrap().times();
    times.length = bar_start(4);
    repeated
        .apply(Command::ChangeClip(clip, track, times))
        .unwrap();
    let range = repeated.loop_range();
    repeated
        .apply(Command::SetLoop(LoopRange {
            length: bar_start(4),
            ..range
        }))
        .unwrap();
    t.double();
    t.double();
    assert_eq!(t.lengths(), (4, vec![(4, 4)]));
    assert_eq!(t.written().len(), 8);
    let doubled = offline(t.studio.song());
    assert!(doubled.0.iter().any(|sample| *sample != 0.0));
    assert!(doubled == offline(&repeated), "they sound different");
}

#[test]
fn hidden_notes_are_replaced_only_in_the_new_half() {
    let mut t = Test::new();
    t.choose_length(4);
    t.put_note(60, 0, 1);
    t.put_note(62, 20, 1);
    t.put_note(65, 40, 1);
    t.choose_length(1);
    let before = t.studio.song().clone();
    t.double();
    assert_eq!(t.written(), [(60, 0, 1), (60, 16, 1), (65, 40, 1)]);
    assert!(t.undo());
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn the_pedal_wheels_and_moving_notes_are_copied_too() {
    let mut t = Test::new();
    t.choose_length(1);
    let id = t.put_note(60, 4, 4);
    let clip = t.chosen_clip();
    let step = TICKS_PER_SIXTEENTH;
    let bend = vec![(2 * step, 100), (6 * step, 0)];
    t.studio.apply(Command::SetMoves(
        clip,
        MoveKind::Bend,
        0..bar_start(1),
        bend,
    ));
    let pitch = vec![(0, 200)];
    t.studio
        .apply(Command::SetNoteMoves(id, NoteMoveKind::Pitch, pitch));
    t.studio.history.end_step();
    t.double();
    let clip = t.studio.song().clip(clip).unwrap();
    let points: Vec<_> = clip.moves(MoveKind::Bend).collect();
    let bar = bar_start(1);
    assert_eq!(
        points,
        [
            (2 * step, 100),
            (6 * step, 0),
            (bar + 2 * step, 100),
            (bar + 6 * step, 0),
        ]
    );
    let moving: Vec<_> = clip.moving_notes().collect();
    assert_eq!(moving.len(), 2);
    assert_eq!(moving[0].1, moving[1].1);
}

#[test]
fn double_is_faint_and_says_why_when_there_is_no_room() {
    let mut t = Test::new();
    assert_eq!(t.studio.refusal(ActionId::DoublePart), None);
    let (track, _) = t.studio.song().tracks().next().unwrap();
    let id = t.studio.song().new_clip_id();
    // Turn the loop off, so that the clip alone gets longer, and put one right after it.
    t.shortcut('l');
    let next = Clip::new(ClipTimes::new(bar_start(2), bar_start(1)));
    t.studio.apply(Command::AddClip(track, id, Box::new(next)));
    t.studio.history.end_step();
    let why = "Another clip is in the way.";
    assert_eq!(t.studio.refusal(ActionId::DoublePart), Some(why));
    t.studio.refresh();
    assert_eq!(t.length_menu().items()[BARS.len()], {
        MenuItem::new("Double").line_above().disabled()
    });
}

#[test]
fn find_can_double_the_part() {
    let mut t = Test::new();
    t.studio.run(ActionId::DoublePart, false, &mut t.text);
    t.studio.refresh();
    assert_eq!(t.lengths(), (4, vec![(4, 4)]));
    assert_eq!(t.studio.name_of(ActionId::DoublePart), "Double the clip");
}

#[test]
fn no_menu_or_find_entry_says_part_for_a_clip() {
    let mut t = Test::new();
    // Every name in Find and the menus, and why one cannot be used now.
    for entry in t.studio.entries() {
        // A kept part is a thing of its own, with its sound, and not a clip.
        if entry.action == ActionId::KeepPart {
            continue;
        }
        let said = format!("{} {}", entry.name, entry.reason.unwrap_or_default());
        let words = said.split(|c: char| !c.is_alphabetic());
        let part = words
            .into_iter()
            .any(|word| ["part", "parts"].contains(&word.to_lowercase().as_str()));
        assert!(!part, "{said}");
    }
    assert_eq!(t.studio.name_of(ActionId::DoublePart), "Double the clip");
    let only = ActionId::Key(crate::actions::KeyChoice::Part);
    assert_eq!(t.studio.name_of(only), "Key only for this clip");
}

/// What is between quotes in this source, comments aside and without the places that a
/// `format!` fills in.
fn said_in(source: &str) -> Vec<String> {
    let (mut said, mut chars) = (Vec::new(), source.chars().peekable());
    while let Some(c) = chars.next() {
        if c == '/' && chars.peek() == Some(&'/') {
            chars.by_ref().find(|c| *c == '\n');
        } else if c == '"' {
            let (mut text, mut filled) = (String::new(), 0);
            while let Some(c) = chars.next() {
                match c {
                    '"' => break,
                    '\\' => _ = chars.next(),
                    '{' => filled += 1,
                    '}' => filled -= 1,
                    c if filled == 0 => text.push(c),
                    _ => {}
                }
            }
            said.push(text);
        }
    }
    said
}

/// Many of the messages are hard to bring about, so this reads them where they are written.
#[test]
fn no_menu_or_length_message_says_part_for_a_clip() {
    let sources = [
        include_str!("../studio.rs"),
        include_str!("actions.rs"),
        include_str!("../part_length.rs"),
    ];
    for source in sources {
        // Its own tests quote the messages.
        let source = source.split("#[cfg(test)]\nmod tests").next().unwrap();
        for text in said_in(source) {
            // A stretch of the song, and not a clip.
            let text = text.replace("the part of the song", "");
            // A kept part is a thing of its own, with its sound, and not a clip.
            let text = text.replace("Keep this part…", "");
            let mut words = text.split(|c: char| !c.is_alphabetic());
            let part = words.any(|word| ["part", "parts"].contains(&&*word.to_lowercase()));
            assert!(!part, "{text:?}");
        }
    }
}
