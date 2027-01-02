//! The words of a song, typed, timed and followed.

use crate::windows::Place;
use fq_model::{LoopRange, WordLine};
use fq_time::bar_start;
use fq_ui::{
    text_area::{MARGIN, TextArea},
    tree::{Key, Modifiers},
};

use super::{action_tests::SMALLEST, tests::Test, *};
use crate::words::{Shown, Stage, WordsPanel};

const FRAMES_PER_BAR: usize = 96_000;
/// A 13-inch screen, less the window's title bar.
const THIRTEEN_INCHES: Size = Size::new(1280.0, 770.0);
const SMALL: Size = Size::new(SMALLEST.0, SMALLEST.1);

impl Test {
    fn lyrics(&self) -> Vec<(String, Option<i64>)> {
        let lines = self.studio.song().words().iter();
        lines.map(|line| (line.text.clone(), line.bar())).collect()
    }

    fn typing(&self) -> &TextArea {
        self.studio.tree.get(self.studio.words.typing).unwrap()
    }

    fn stage(&self, full: bool) -> &Stage {
        let words = &self.studio.words;
        let id = if full { words.full } else { words.stage };
        self.studio.tree.get(id).unwrap()
    }

    /// The present line and the ones below it.
    fn sung(&self, full: bool) -> (Option<String>, Vec<String>) {
        let Shown { present, next, .. } = self.stage(full).shown();
        (present.clone(), next.clone())
    }

    fn command_press(&mut self, key: Key) {
        self.send(Event::KeyDown {
            key,
            modifiers: Modifiers {
                command: true,
                ..Modifiers::default()
            },
            repeat: false,
        });
    }

    /// Types as a keyboard does, with a key for each line break.
    fn write_words(&mut self, text: &str) {
        for c in text.chars() {
            match c {
                '\n' => self.key(Key::Enter),
                c => {
                    self.send(Event::Text(c.to_string()));
                }
            }
        }
    }

    fn open_words_panel(&mut self) {
        self.studio.run(ActionId::ShowWords, false, &mut self.text);
        self.studio.layout(self.size, &mut self.text);
    }

    fn with_words(text: &str) -> Self {
        let mut t = Self::new();
        t.open_words_panel();
        t.write_words(text);
        t
    }

    /// Plays on by this many bars.
    fn play_bars(&mut self, bars: usize) {
        self.listen(bars * FRAMES_PER_BAR);
        self.studio.update();
        self.studio.layout(self.size, &mut self.text);
    }

    fn loop_bars(&mut self, bars: i64, on: bool) {
        let range = LoopRange {
            start: 0,
            length: bar_start(bars),
            on,
        };
        self.studio.apply(Command::SetLoop(range));
    }

    /// Clicks the number beside a line, which is one row high.
    fn click_number(&mut self, line: usize) {
        let area = self.studio.tree.rect(self.studio.words.typing);
        let row = 15.1;
        let point = [
            area.x + MARGIN / 2.0,
            area.y + 6.0 + (line as f32 + 0.5) * row,
        ];
        self.down(point);
        self.send(Event::PointerUp { point });
    }
}

fn line(text: &str, bar: i64) -> (String, Option<i64>) {
    (text.into(), (bar > 0).then_some(bar))
}

fn words(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).into()).collect()
}

#[test]
fn find_anything_opens_a_place_to_type() {
    let mut t = Test::new();
    t.show_box();
    t.write_words("words");
    t.key(Key::Enter);
    assert_eq!(t.studio.shell().shown_panel(), WORDS);
    assert_eq!(t.focused(), Some(t.studio.words.typing));
    t.write_words("one line\nand space\n");
    assert!(!t.studio.is_playing());
    assert_eq!(
        t.lyrics(),
        [line("one line", 0), line("and space", 0), line("", 0)]
    );
    assert_eq!(t.typing().text(), "one line\nand space\n");
}

#[test]
fn typing_is_undone_a_word_at_a_time_and_saved_in_the_song() {
    let mut t = Test::with_words("la di");
    assert!(t.undo());
    assert_eq!(t.lyrics(), [line("la ", 0)]);
    assert_eq!(t.typing().text(), "la ");
    assert!(t.undo());
    assert_eq!(t.lyrics(), []);
    assert_eq!(t.typing().text(), "");
    assert!(t.redo());
    assert!(t.redo());
    assert_eq!(t.typing().text(), "la di");
}

#[test]
fn command_return_starts_a_line_at_the_bar_and_goes_to_the_next() {
    let mut t = Test::with_words("one\ntwo\nthree");
    t.loop_bars(8, true);
    t.command_press(Key::Up);
    t.key(Key::Escape);
    t.key(Key::Space);
    assert!(t.studio.is_playing());
    t.play_bars(1);
    t.command_press(Key::Enter);
    t.play_bars(2);
    t.command_press(Key::Enter);
    assert_eq!(
        t.lyrics(),
        [line("one", 2), line("two", 4), line("three", 0)]
    );
    assert_eq!(t.typing().caret_line(), 2);
    assert!(t.undo());
    assert_eq!(
        t.lyrics(),
        [line("one", 2), line("two", 0), line("three", 0)]
    );
}

#[test]
fn a_click_on_a_number_types_another_bar_and_lines_change_places() {
    let mut t = Test::with_words("one\ntwo");
    for (line, bar) in [(0, "1"), (1, "3")] {
        t.click_number(line);
        t.write_words(bar);
        t.key(Key::Enter);
    }
    assert_eq!(t.lyrics(), [line("one", 1), line("two", 3)]);
    t.click_number(0);
    t.write_words("7\n");
    assert_eq!(t.lyrics(), [line("two", 3), line("one", 7)]);
    assert_eq!(t.typing().text(), "two\none");
    t.click_number(0);
    t.write_words("0\n");
    assert!(
        t.status().starts_with("Type a bar from 1"),
        "{}",
        t.status()
    );
    // Nothing takes the bar away.
    t.click_number(0);
    t.write_words("\n");
    assert_eq!(t.lyrics(), [line("two", 0), line("one", 7)]);
}

#[test]
fn find_anything_types_the_bar_without_the_mouse() {
    let mut t = Test::with_words("one");
    t.show_box();
    t.write_words("type the bar of this line");
    t.key(Key::Enter);
    t.write_words("5\n");
    assert_eq!(t.lyrics(), [line("one", 5)]);
}

#[test]
fn the_present_line_and_the_next_two_follow_the_song_round_the_loop() {
    let mut t = Test::with_words("a\nb\nc\nd");
    for (line, bar) in [(0, "1"), (1, "2"), (2, "3"), (3, "4")] {
        t.click_number(line);
        t.write_words(bar);
        t.key(Key::Enter);
    }
    t.loop_bars(4, true);
    t.key(Key::Escape);
    assert_eq!(t.sung(false), (Some("a".into()), words(&["b", "c"])));
    t.key(Key::Space);
    t.play_bars(1);
    assert_eq!(t.sung(false), (Some("b".into()), words(&["c", "d"])));
    t.play_bars(2);
    assert_eq!(t.sung(false), (Some("d".into()), words(&[])));
    t.play_bars(1);
    assert_eq!(t.sung(false), (Some("a".into()), words(&["b", "c"])));
}

#[test]
fn full_window_shows_only_the_words_the_bar_and_the_record_light() {
    let mut t = Test::with_words("la la");
    t.click_on(t.studio.words.open_full);
    let full = t.studio.words.full;
    assert!(t.studio.shell().is_words_full());
    for point in [[5.0, 5.0], [600.0, 400.0]] {
        assert_eq!(t.studio.tree.hit_test(point), Some(full));
    }
    assert_eq!(t.stage(true).shown().bar, 1);
    assert!(!t.stage(true).shown().recording);
    // Space still plays, and a letter plays and types nothing.
    t.key(Key::Space);
    assert!(t.studio.is_playing());
    t.write_words("x");
    assert_eq!(t.lyrics(), [line("la la", 0)]);
    t.key(Key::Escape);
    assert!(!t.studio.shell().is_words_full());
    t.click_on(t.studio.words.open_full);
    t.click_on(t.studio.words.close);
    assert!(!t.studio.shell().is_words_full());
}

#[test]
fn forty_letters_are_at_least_48_points_on_one_line_of_a_13_inch_screen() {
    let forty = "Somewhere over the meadow we were sing";
    let forty = format!("{forty}in");
    assert_eq!(forty.len(), 40);
    let longer = format!("{forty} all night long and into the morning");
    let mut t = Test::with_words(&forty);
    t.size = THIRTEEN_INCHES;
    for (words, rows) in [(&forty, 1), (&longer, 2)] {
        t.studio.history = History::new(Song::default());
        let splice = fq_model::words::Splice {
            at: 0,
            remove: 0,
            insert: vec![WordLine::new(words.as_str(), Some(0))],
        };
        t.studio.apply(Command::SpliceWords(splice));
        t.studio.open_words_full(&mut t.text);
        t.studio.refresh();
        t.studio.layout(t.size, &mut t.text);
        let (letters, lines) = t.stage(true).letters();
        assert!(letters >= 48.0, "{letters}");
        let row = lines[0].caret(0, fq_gfx::CaretSide::Next).h;
        assert!(row >= 48.0);
        assert_eq!((lines[0].height() / row).round() as i32, rows, "{words}");
    }
}

#[test]
fn nothing_is_cut_off_in_the_smallest_window() {
    let long = "word ".repeat(100);
    let mut t = Test::with_words("short");
    t.size = SMALL;
    t.studio.layout(t.size, &mut t.text);
    let window = Rect::new(0.0, 0.0, SMALL.w, SMALL.h);
    let words = &t.studio.words;
    for id in [words.typing, words.stage, words.open_full] {
        let area = t.studio.tree.rect(id);
        assert!(
            window.intersect(area) == area && area.w > 40.0 && area.h > 10.0,
            "{area:?}"
        );
    }
    let full = vec![WordLine::new(long.trim(), Some(0))];
    let splice = fq_model::words::Splice {
        at: 0,
        remove: 1,
        insert: full,
    };
    t.studio.apply(Command::SpliceWords(splice));
    t.studio.open_words_full(&mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    let (_, lines) = t.stage(true).letters();
    let height: f32 = lines.iter().map(|line| line.height()).sum();
    assert!(height < SMALL.h - 48.0, "{height}");
}

#[test]
fn escape_leaves_the_typing_so_that_space_plays() {
    let mut t = Test::with_words("a");
    t.key(Key::Escape);
    assert_eq!(t.focused(), Some(t.studio.words.panel));
    assert!(
        t.studio
            .tree
            .get::<WordsPanel>(t.studio.words.panel)
            .is_some()
    );
    t.key(Key::Space);
    assert!(t.studio.is_playing());
    assert_eq!(t.lyrics(), [line("a", 0)]);
}

#[test]
fn a_paste_splits_into_lines_and_the_song_keeps_them() {
    let mut t = Test::new();
    t.studio.clipboard = Box::new(super::menu_tests::Board::default());
    t.studio.clipboard.write("one\r\ntwo\n\nthree").unwrap();
    t.open_words_panel();
    t.shortcut('v');
    let pasted = [
        line("one", 0),
        line("two", 0),
        line("", 0),
        line("three", 0),
    ];
    assert_eq!(t.lyrics(), pasted);
    assert!(t.undo());
    assert_eq!(t.lyrics(), []);
}

#[test]
fn the_full_window_keeps_the_keyboard_after_a_click_and_tab() {
    let mut t = Test::with_words("a");
    t.click_on(t.studio.words.open_full);
    let point = [600.0, 400.0];
    t.down(point);
    t.send(Event::PointerUp { point });
    t.key(Key::Tab);
    t.key(Key::Tab);
    assert_eq!(t.focused(), Some(t.studio.words.full));
    t.key(Key::Escape);
    assert!(!t.studio.shell().is_words_full());
}

#[test]
fn only_what_is_heard_or_closes_works_over_the_full_window() {
    let mut t = Test::with_words("a");
    t.studio.open_words_full(&mut t.text);
    assert!(!t.studio.can_choose(ActionId::Undo));
    assert!(!t.studio.can_choose(ActionId::Save));
    assert!(t.studio.can_choose(ActionId::Play));
    assert!(t.studio.can_choose(ActionId::WordsFull));
}

#[test]
fn there_is_no_bar_to_type_without_words() {
    let mut t = Test::new();
    t.open_words_panel();
    t.studio.run(ActionId::LineBar, false, &mut t.text);
    t.write_words("la");
    assert_eq!(t.typing().text(), "la");
}

#[test]
fn a_letter_past_the_longest_line_goes_from_the_typing_too() {
    let full = "a".repeat(WordLine::LONGEST);
    let mut t = Test::new();
    t.studio.clipboard = Box::new(super::menu_tests::Board::default());
    t.studio.clipboard.write(&full).unwrap();
    t.open_words_panel();
    t.shortcut('v');
    t.write_words("b");
    assert_eq!(t.typing().text(), full);
}

#[test]
fn the_words_show_while_every_other_panel_has_a_window_of_its_own() {
    let mut t = Test::new();
    for place in Place::OWN {
        t.studio.toggle_window(place, &mut t.text);
        t.studio.layout(t.size, &mut t.text);
    }
    t.studio.set_front(Place::Main, &mut t.text);
    t.open_words_panel();
    let typing = t.studio.tree.rect(t.studio.words.typing);
    assert!(typing.h > 100.0, "{typing:?}");
    assert!(!t.is_visible(t.studio.ids.own_window));
    t.write_words("la");
    assert_eq!(t.lyrics(), [line("la", 0)]);
}
