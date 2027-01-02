//! Adds and removes bars as a person would.

use fq_time::bar_start;
use fq_ui::tree::Modifiers;

use super::{context_tests::names, tests::Test, *};

impl Test {
    fn run_action(&mut self, action: ActionId) {
        self.studio.run(action, false, &mut self.text);
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    fn right_click_ruler(&mut self) {
        let area = self.studio.tree.rect(self.studio.tracks.list.ruler());
        self.send(Event::SecondaryDown {
            point: [area.x + 40.0, area.y + area.h / 2.0],
            modifiers: Modifiers::default(),
        });
    }
}

#[test]
fn bars_are_added_and_removed_from_the_menu_of_the_bar_numbers_and_from_find() {
    let mut t = Test::new();
    t.click(60, 0);
    let before = t.studio.song().clone();
    let length = before.loop_range().length;
    t.right_click_ruler();
    assert_eq!(
        names(&t),
        [
            "Add empty bars here",
            "Remove these bars",
            "-",
            "Mark a problem here",
            "Show the marks",
        ]
    );
    t.choose_context("Add empty bars here");
    let clip = t.studio.song().tracks().next().unwrap().1.clips().next();
    assert_eq!(clip.unwrap().1.times().start, length);
    assert_eq!(t.status(), "Added 2 bars at bar 1.");
    // The loop still marks the new bars, so this takes them out again.
    t.run_action(ActionId::RemoveBars);
    assert_eq!(*t.studio.song(), before);
    assert_eq!(t.status(), "Removed 2 bars at bar 1.");
    // Each was one step.
    t.undo();
    t.undo();
    assert_eq!(*t.studio.song(), before);
    assert!(!t.undo() || t.studio.song().loop_range().length == bar_start(2));
}

#[test]
fn without_a_loop_there_are_no_bars_to_add_or_remove() {
    let mut t = Test::new();
    t.run_action(ActionId::Loop);
    let before = t.studio.song().clone();
    t.right_click_ruler();
    assert_eq!(
        names(&t),
        [
            "(Add empty bars here)",
            "(Remove these bars)",
            "-",
            "Mark a problem here",
            "Show the marks",
        ]
    );
    t.key(Key::Escape);
    t.run_action(ActionId::AddBars);
    t.run_action(ActionId::RemoveBars);
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn bars_are_added_and_removed_from_find_in_the_smallest_window() {
    let mut t = Test::new();
    t.resize(super::action_tests::SMALLEST);
    let before = t.studio.song().clone();
    // There are no bar numbers to right-click at this size, so this goes by Find.
    t.run_action(ActionId::AddBars);
    assert_ne!(*t.studio.song(), before);
    assert_eq!(t.status(), "Added 2 bars at bar 1.");
    t.run_action(ActionId::RemoveBars);
    assert_eq!(*t.studio.song(), before);
}
