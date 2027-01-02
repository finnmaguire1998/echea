//! Going to a bar or a time from the top bar.

use fq_model::ClipTimes;
use fq_time::{TICKS_PER_QUARTER, TICKS_PER_SIXTEENTH, Tempo, bar_start};

use super::{tests::Test, *};
use crate::label::Label;

const SMALLEST: (f32, f32) = crate::SMALLEST_WINDOW;
const LARGE: (f32, f32) = (1280.0, 800.0);

impl Test {
    fn shown_position(&self) -> &str {
        let id = self.studio.ids.position;
        self.studio.tree.get::<Position>(id).unwrap().text()
    }

    fn shown_time(&self) -> &str {
        let id = self.studio.ids.time;
        self.studio.tree.get::<Label>(id).unwrap().text()
    }

    fn is_going(&self) -> bool {
        self.is_visible(self.studio.ids.position_field)
    }

    fn open_box(&mut self) {
        self.click_on(self.studio.ids.position);
        assert!(self.is_going());
        assert_eq!(self.focused(), Some(self.studio.ids.position_field));
    }

    fn go(&mut self, typed: &str) {
        self.open_box();
        self.type_text(typed);
        self.key(Key::Enter);
        assert!(!self.is_going(), "{typed}");
    }

    /// Makes the song long enough to play from bar 17.
    fn lengthen(&mut self) {
        let track = self.studio.tracks.chosen;
        let times = ClipTimes::new(bar_start(20), bar_start(4));
        self.studio.place_clip(None, track, times);
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    fn change_tempo(&mut self, bpm: f64) {
        let tempo = Tempo::new(bpm).unwrap();
        self.studio.apply(Command::SetTempo(tempo));
        self.studio.show_song();
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }
}

#[test]
fn a_click_on_the_position_opens_a_box_for_where_to_go() {
    let mut t = Test::new();
    assert!(!t.is_going());
    t.open_box();
    // What is there is chosen, so typing replaces it.
    t.type_text("17");
    let field = t.studio.ids.position_field;
    assert_eq!(t.studio.tree.get::<TextField>(field).unwrap().text(), "17");
}

#[test]
fn every_form_goes_to_its_place() {
    let mut t = Test::new();
    for (typed, at, place, time) in [
        ("17", bar_start(16), "17.1.1", "0:32"),
        (
            "17.3",
            bar_start(16) + 2 * TICKS_PER_QUARTER,
            "17.3.1",
            "0:33",
        ),
        (
            "17.3.2",
            bar_start(16) + 2 * TICKS_PER_QUARTER + TICKS_PER_SIXTEENTH,
            "17.3.2",
            "0:33",
        ),
        ("0:32", bar_start(16), "17.1.1", "0:32"),
        ("1:05.5", 131 * TICKS_PER_QUARTER, "33.4.1", "1:05"),
        ("1", 0, "1.1.1", "0:00"),
    ] {
        t.go(typed);
        assert_eq!(
            (t.cursor(), t.shown_position(), t.shown_time()),
            (at, place, time),
            "{typed}"
        );
    }
}

#[test]
fn the_time_goes_by_the_tempo() {
    let mut t = Test::new();
    t.go("5");
    assert_eq!(t.shown_time(), "0:08");
    t.change_tempo(60.0);
    assert_eq!(t.shown_time(), "0:16");
    t.go("0:32");
    assert_eq!(t.shown_position(), "9.1.1");
}

#[test]
fn the_timeline_shows_where_it_went_and_undo_is_for_other_things() {
    let mut t = Test::new();
    let song = t.studio.song().clone();
    t.go("200");
    let seen = t.studio.tracks.list.timeline().across().visible();
    // With a bar of room after it, so that it is not at the very edge.
    let bar = t.cursor()..t.cursor() + bar_start(1);
    assert!(
        seen.start <= bar.start as f64 && bar.end as f64 <= seen.end,
        "{seen:?}"
    );
    assert_eq!(*t.studio.song(), song);
    assert!(!t.undo());
    assert_eq!(t.cursor(), bar_start(199));
}

#[test]
fn a_place_far_past_the_end_stays_until_the_song_gets_shorter() {
    let mut t = Test::new();
    t.lengthen();
    t.go("200");
    // An edit that leaves the song as long as it was.
    t.change_tempo(90.0);
    assert_eq!(t.cursor(), bar_start(199));
    assert!(t.undo());
    assert!(t.undo());
    assert!(t.cursor() < bar_start(40), "{}", t.cursor());
}

#[test]
fn escape_and_leaving_the_box_change_nothing() {
    let mut t = Test::new();
    let tab = |t: &mut Test| t.key(Key::Tab);
    let leave: [fn(&mut Test); 3] = [
        |t| t.key(Key::Escape),
        |t| {
            let find = t.studio.ids.status;
            t.click_on(find);
        },
        tab,
    ];
    for leave in leave {
        t.open_box();
        t.type_text("17");
        leave(&mut t);
        assert!(!t.is_going());
        assert_eq!((t.cursor(), t.shown_position()), (0, "1.1.1"));
    }
}

#[test]
fn tab_closes_the_box_even_before_anything_is_typed() {
    let mut t = Test::new();
    t.open_box();
    t.key(Key::Tab);
    assert!(!t.is_going(), "opened by a click");
    t.focus_by_key(t.studio.ids.position);
    t.key(Key::Enter);
    t.key(Key::Tab);
    assert!(!t.is_going(), "opened by Return");
}

#[test]
fn return_with_nothing_typed_stays_where_the_song_is() {
    let mut t = Test::new();
    t.lengthen();
    t.key(Key::Space);
    t.listen(4_800);
    t.studio.update();
    t.open_box();
    t.listen(48_000);
    t.studio.update();
    let before = t.studio.sound.position().unwrap();
    t.key(Key::Enter);
    t.listen(256);
    t.studio.update();
    assert!(t.studio.sound.position().unwrap() >= before);
}

#[test]
fn wrong_input_says_why_and_moves_nothing() {
    let mut t = Test::new();
    for (typed, why) in [
        ("soon", crate::go_to::NOT_A_PLACE),
        ("17.5", crate::go_to::NOT_A_PLACE),
        ("0", crate::go_to::BEFORE_THE_START),
        ("-4", crate::go_to::BEFORE_THE_START),
        ("5000", crate::go_to::TOO_FAR),
    ] {
        t.go(typed);
        assert_eq!((t.status(), t.cursor()), (why, 0), "{typed}");
    }
}

#[test]
fn while_playing_the_song_goes_there_without_stopping() {
    let mut t = Test::new();
    t.lengthen();
    t.key(Key::Space);
    t.listen(4_800);
    t.studio.update();
    t.go("17");
    t.listen(4_800);
    t.studio.update();
    assert!(t.studio.is_playing());
    let at = t.studio.sound.position().unwrap();
    assert!((bar_start(16)..bar_start(17)).contains(&at), "{at}");
    assert!(
        t.shown_position().starts_with("17."),
        "{}",
        t.shown_position()
    );
    assert_eq!(t.shown_time(), "0:32");
}

#[test]
fn while_playing_a_place_with_nothing_to_play_says_so() {
    let mut t = Test::new();
    t.key(Key::Space);
    t.listen(4_800);
    t.studio.update();
    t.go("100");
    assert!(t.studio.is_playing());
    assert_eq!(t.cursor(), bar_start(99));
    assert_eq!(
        t.status(),
        "Nothing plays there, so the song carries on where it is."
    );
}

#[test]
fn space_plays_from_there_after_return() {
    let mut t = Test::new();
    t.lengthen();
    t.go("17");
    t.key(Key::Space);
    assert!(t.studio.is_playing());
    t.listen(256);
    t.studio.update();
    assert!(t.studio.sound.position().unwrap() >= bar_start(16));
}

#[test]
fn the_keyboard_opens_the_box_too() {
    let mut t = Test::new();
    for key in [Key::Enter, Key::Space] {
        t.focus_by_key(t.studio.ids.position);
        t.key(key);
        assert!(t.is_going(), "{key:?}");
        assert!(!t.studio.is_playing());
        t.key(Key::Escape);
    }
}

#[test]
fn find_has_go_to_a_bar() {
    let mut t = Test::new();
    t.show_box();
    t.type_text("go to a bar");
    t.key(Key::Enter);
    assert!(!t.is_open());
    assert!(t.is_going());
    assert_eq!(t.focused(), Some(t.studio.ids.position_field));
    t.type_text("9");
    t.key(Key::Enter);
    assert_eq!(t.cursor(), bar_start(8));
}

#[test]
fn copy_and_paste_work_on_what_is_typed() {
    let mut t = Test::new();
    t.open_box();
    assert!(t.studio.is_in_text());
}

#[test]
fn help_on_the_position_gives_the_length_of_the_song() {
    let mut t = Test::new();
    t.lengthen();
    let point = t.middle(t.studio.ids.position);
    t.move_to(point);
    t.rest();
    let help = t.help().unwrap();
    assert!(help.contains("Go to a bar"), "{help}");
    assert!(help.contains("The song lasts 0:48."), "{help}");
    t.change_tempo(60.0);
    t.rest();
    let help = t.help().unwrap();
    assert!(help.contains("The song lasts 1:36."), "{help}");
}

#[test]
fn the_time_is_the_first_thing_to_go() {
    let mut t = Test::new();
    t.resize(LARGE);
    assert!(t.is_visible(t.studio.ids.time));
    let after = t.studio.tree.rect(t.studio.ids.position);
    let time = t.studio.tree.rect(t.studio.ids.time);
    assert!(time.x >= after.x + after.w);
    t.resize(SMALLEST);
    assert!(!t.is_visible(t.studio.ids.time));
    // Wherever it shows, everything else has all of its room.
    for width in 640..=1600 {
        t.resize((width as f32, 700.0));
        if !t.is_visible(t.studio.ids.time) {
            continue;
        }
        let key = t.studio.tree.rect(t.studio.ids.key);
        assert!(key.w > 100.0, "the key is only an icon at {width}");
        let name = t.studio.tree.rect(t.studio.ids.song_menu);
        let room = t.studio.tree.rect(t.studio.ids.play).x - name.x;
        assert!(room >= 160.0, "{room} at {width}");
    }
}

#[test]
fn the_box_and_the_longest_times_fit_and_move_nothing() {
    for size in [SMALLEST, LARGE] {
        let mut t = Test::new();
        t.studio.set_window_buttons(crate::WINDOW_BUTTONS);
        t.resize(size);
        let ids = t.studio.ids.parts();
        let others: Vec<WidgetId> = ids
            .middle
            .iter()
            .chain(&ids.right)
            .map(|item| item.id)
            .collect();
        let before: Vec<Rect> = others.iter().map(|id| t.studio.tree.rect(*id)).collect();
        t.open_box();
        t.type_text("999.4.4");
        let field = t.studio.tree.rect(t.studio.ids.position_field);
        for (id, rect) in others.iter().zip(&before) {
            assert_eq!(t.studio.tree.rect(*id), *rect);
            if *id != t.studio.ids.position {
                let apart = field.x + field.w <= rect.x || rect.x + rect.w <= field.x;
                assert!(apart, "{field:?} covers {rect:?} at {size:?}");
            }
        }
        let text = t.text.layout("999.4.4", fq_ui::look::TEXT, None);
        assert!(text.width() <= field.w - 10.0, "{}", text.width());
        // A click inside the box stays in it.
        t.down([field.x + 3.0, field.y + field.h / 2.0]);
        assert!(t.is_going());
        t.key(Key::Escape);
        let text = t.text.layout("200:00", fq_ui::look::SMALL_TEXT, None);
        assert!(text.width() <= TIME_WIDTH, "{}", text.width());
    }
}
