//! Marks problems while a song plays, as a person would.

use fq_model::MoveKind;
use fq_time::{TICKS_PER_QUARTER as BEAT, bar_start};
use fq_ui::tree::Modifiers;

use super::{context_tests::names, tests::Test, *};

impl Test {
    fn run_mark(&mut self, action: ActionId) {
        self.studio.run(action, false, &mut self.text);
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    fn mark_places(&self) -> Vec<i64> {
        self.studio.song().marks().iter().map(|m| m.at).collect()
    }
}

#[test]
fn the_shortcut_marks_the_cursor_with_what_sounds_there() {
    let mut t = Test::new();
    t.click(60, 0);
    t.studio.move_cursor(0);
    t.send(Event::KeyDown {
        key: Key::Character('m'),
        modifiers: Modifiers {
            command: true,
            shift: true,
            ..Modifiers::default()
        },
        repeat: false,
    });
    let mark = &t.studio.song().marks()[0];
    assert_eq!(mark.at, 0);
    assert_eq!(mark.sounding[0].notes, [60]);
    assert_eq!(t.status(), "Marked bar 1, beat 1.");
    // One step.
    t.undo();
    assert!(t.studio.song().marks().is_empty());
}

#[test]
fn a_mark_made_while_playing_lands_at_what_is_heard() {
    let mut t = Test::new();
    t.click(60, 0);
    t.key(Key::Space);
    t.listen(48_000);
    t.studio.update();
    let tempo = t.studio.song().tempo();
    let heard = t.studio.sound.heard_position(tempo).expect("it plays");
    t.run_mark(ActionId::MarkProblem);
    let swing = t.studio.song().swing();
    assert_eq!(t.mark_places(), [swing.written(heard)]);
    assert!(t.mark_places()[0] > BEAT);
}

#[test]
fn the_list_goes_to_a_mark_takes_words_and_ticks_it_off() {
    let mut t = Test::new();
    for bar in [0, 1] {
        t.studio.move_cursor(bar_start(bar));
        t.run_mark(ActionId::MarkProblem);
    }
    t.studio.move_cursor(bar_start(3));
    t.run_mark(ActionId::ShowMarks);
    let window = t.studio.marks_window;
    let view = window.view(&t.studio.tree);
    assert_eq!(view.lines.len(), 2);
    assert_eq!(view.lines[0].0, "Bar 1, beat 1");
    // By mouse: go to the second, say what is wrong, and tick it off.
    t.click_on(window.row(1)[1]);
    assert_eq!(t.studio.tracks.list.timeline().cursor(), bar_start(1));
    t.click_on(window.words());
    for letter in "too loud".chars() {
        t.send(Event::Text(letter.to_string()));
    }
    assert_eq!(t.studio.song().marks()[1].words, "too loud");
    t.click_on(window.row(1)[0]);
    assert!(t.studio.song().marks()[1].done);
    assert_eq!(
        window.view(&t.studio.tree).lines[1].0,
        "Bar 2, beat 1: too loud"
    );
    // By keyboard: Escape closes, and the words were one step.
    t.key(Key::Escape);
    assert!(!t.studio.shell().is_marks_open());
    t.undo();
    assert!(!t.studio.song().marks()[1].done);
    t.undo();
    assert_eq!(t.studio.song().marks()[1].words, "");
}

#[test]
fn the_list_is_paged_and_a_mark_can_be_removed() {
    let mut t = Test::new();
    for bar in 0..7 {
        t.studio.move_cursor(bar_start(bar));
        t.run_mark(ActionId::MarkProblem);
    }
    t.run_mark(ActionId::ShowMarks);
    let window = t.studio.marks_window;
    let [earlier, later, remove, close] = window.buttons();
    assert_eq!(window.view(&t.studio.tree).lines.len(), 5);
    t.click_on(later);
    assert_eq!(window.view(&t.studio.tree).lines.len(), 2);
    t.click_on(remove);
    assert_eq!(t.studio.song().marks().len(), 6);
    t.click_on(earlier);
    assert_eq!(window.view(&t.studio.tree).lines[0].0, "Bar 1, beat 1");
    t.click_on(close);
    assert!(!t.studio.shell().is_marks_open());
}

#[test]
fn the_ruler_has_the_marks_in_its_menu_and_a_flag_for_each() {
    let mut t = Test::new();
    t.studio.move_cursor(bar_start(1));
    t.run_mark(ActionId::MarkProblem);
    let area = t.studio.tree.rect(t.studio.tracks.list.ruler());
    let x = area.x + t.studio.tracks.list.timeline().place(bar_start(1)) + 3.0;
    let point = [x, area.y + 4.0];
    t.drag(point, point);
    assert!(t.studio.shell().is_marks_open());
    t.key(Key::Escape);
    t.send(Event::SecondaryDown {
        point: [area.x + 40.0, area.y + area.h / 2.0],
        modifiers: Modifiers::default(),
    });
    let items = names(&t);
    assert!(
        items.contains(&"Mark a problem here".to_owned()),
        "{items:?}"
    );
    assert!(items.contains(&"Show the marks".to_owned()));
}

#[test]
fn the_window_fits_at_the_smallest_size() {
    let mut t = Test::new();
    for bar in 0..7 {
        t.studio.move_cursor(bar_start(bar));
        t.run_mark(ActionId::MarkProblem);
    }
    t.resize((640.0, 420.0));
    t.run_mark(ActionId::ShowMarks);
    let window = t.studio.marks_window;
    let [earlier, later, remove, close] = window.buttons();
    for id in [
        window.line(0),
        window.line(4),
        window.words(),
        earlier,
        later,
        remove,
        close,
    ] {
        let rect = t.studio.tree.rect(id);
        assert!(t.studio.tree.is_shown(id));
        assert!(rect.x >= 0.0 && rect.x + rect.w <= 640.0, "{rect:?}");
        assert!(rect.y >= 0.0 && rect.y + rect.h <= 420.0, "{rect:?}");
    }
}

#[test]
fn a_note_that_the_pedal_holds_is_still_sounding() {
    let mut t = Test::new();
    t.click(60, 0);
    let clip = t.studio.tracks.clip.expect("it was drawn in one");
    let pedal = Command::SetMoves(clip, MoveKind::Pedal, 0..Song::LONGEST, vec![(0, 1)]);
    t.studio.history.apply(pedal).unwrap();
    t.studio.move_cursor(3 * BEAT);
    t.run_mark(ActionId::MarkProblem);
    assert_eq!(t.studio.song().marks()[0].sounding[0].notes, [60]);
}

#[test]
fn the_list_goes_to_a_mark_and_ticks_it_off_by_keyboard() {
    let mut t = Test::new();
    for bar in [0, 2] {
        t.studio.move_cursor(bar_start(bar));
        t.run_mark(ActionId::MarkProblem);
    }
    t.run_mark(ActionId::ShowMarks);
    let window = t.studio.marks_window;
    // The keyboard starts on the first line, and Tab goes on to the next tick and line.
    assert_eq!(t.focused(), Some(window.line(0)));
    t.key(Key::Tab);
    assert_eq!(t.focused(), Some(window.row(1)[0]));
    t.key(Key::Space);
    assert!(t.studio.song().marks()[1].done);
    t.focus(window.line(1));
    t.key(Key::Enter);
    assert_eq!(t.studio.tracks.list.timeline().cursor(), bar_start(2));
}
