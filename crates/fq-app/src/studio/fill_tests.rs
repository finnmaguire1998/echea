//! Fill, used as a person would.

use fq_time::TICKS_PER_SIXTEENTH as STEP;
use fq_ui::tree::Key;

use super::tests::Test;
use crate::{actions::ActionId, reshape::ToolKind};

/// A drum track with a kick on every beat of the first bar of two.
fn drummed() -> Test {
    let mut t = Test::new();
    t.close_instruments();
    t.add_with(1);
    for step in [0, 4, 8, 12] {
        t.click(36, step);
    }
    t
}

fn fill(t: &mut Test) {
    t.studio
        .run(ActionId::Reshape(ToolKind::DrumFill), false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
}

fn starts(t: &Test) -> Vec<i64> {
    let mut starts: Vec<_> = t
        .studio
        .song()
        .notes()
        .map(|(_, note)| note.start / STEP)
        .collect();
    starts.sort_unstable();
    starts
}

#[test]
fn it_fills_the_last_beat_and_the_menu_makes_it_the_last_bar() {
    let mut t = drummed();
    let before = starts(&t);
    fill(&mut t);
    let beat = starts(&t);
    assert!(beat.len() > before.len());
    assert!(
        beat.iter().skip(before.len()).all(|step| *step >= 28),
        "{beat:?}"
    );
    let length = t.studio.reshape.rhythms.length;
    t.pick_item(length, 1);
    let bar = starts(&t);
    assert!(
        bar.iter().skip(before.len()).all(|step| *step >= 16),
        "{bar:?}"
    );
    assert!(bar.iter().any(|step| *step < 28), "{bar:?}");
}

#[test]
fn dice_gives_another_and_keep_is_one_step_to_undo() {
    let mut t = drummed();
    let before = t.studio.song().clone();
    fill(&mut t);
    t.pick_item(t.studio.reshape.rhythms.length, 1);
    let first = starts(&t);
    let others = (0..4).any(|_| {
        t.click_on(t.studio.reshape.dice);
        starts(&t) != first
    });
    assert!(others);
    t.click_on(t.studio.reshape.keep);
    assert!(!t.studio.is_reshaping());
    assert!(t.undo());
    assert!(*t.studio.song() == before);
    // The step before is the last kick.
    assert!(t.undo());
    assert_eq!(starts(&t), [0, 4, 8]);
}

#[test]
fn cancel_puts_back_the_exact_song() {
    let mut t = drummed();
    let before = t.studio.song().clone();
    fill(&mut t);
    t.click_on(t.studio.reshape.cancel);
    assert!(*t.studio.song() == before);
    // The step before is the last kick.
    assert!(t.undo());
    assert_eq!(starts(&t), [0, 4, 8]);
}

#[test]
fn it_works_by_keyboard_in_the_smallest_window() {
    let mut t = drummed();
    t.resize((640.0, 420.0));
    fill(&mut t);
    let length = t.studio.reshape.rhythms.length;
    for id in [length, t.studio.reshape.dice] {
        t.reach(id);
        let rect = t.studio.tree.rect(id);
        assert!(rect.h > 0.0 && rect.y + rect.h <= 420.0, "{rect:?}");
    }
    let beat = starts(&t);
    t.focus(length);
    t.key(Key::Enter);
    t.key(Key::Down);
    t.key(Key::Enter);
    assert_ne!(starts(&t), beat);
    t.focus(t.studio.ids.roll);
    t.key(Key::Enter);
    assert!(!t.studio.is_reshaping());
}
