//! Plays the on-screen keys and drum pads loud and soft by where they are clicked.

use fq_gfx::Rect;
use fq_ui::piano::Piano;

use super::{file_tests::Folder, live_tests::STEP, tests::Test, *};

fn run(t: &mut Test, action: ActionId) {
    t.studio.run(action, false, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
}

/// Where a piano key is on the screen.
fn key(t: &mut Test, pitch: u8) -> Rect {
    let whole = t.studio.tree.rect(t.studio.ids.keys);
    let size = fq_ui::tree::Size::new(whole.w, whole.h);
    let body = t.studio.keys().body(size.area());
    let key = Piano::new().key_rect(body, pitch);
    Rect::new(whole.x + key.x, whole.y + key.y, key.w, key.h)
}

/// A point this far down a key, from 0 at the top to 1 at the bottom.
fn at(t: &mut Test, pitch: u8, down: f32) -> [f32; 2] {
    let key = key(t, pitch);
    // Black keys lie over the edges of white ones, so this keeps to the middle.
    [key.x + key.w / 2.0, key.y + (key.h - 0.2) * down + 0.1]
}

/// Clicks a key and holds it for one step.
fn click(t: &mut Test, pitch: u8, down: f32) {
    let point = at(t, pitch, down);
    t.down(point);
    t.wait(STEP);
    t.send(Event::PointerUp { point });
    t.wait(STEP);
}

/// How loud each note of a recording is, in the order they were played.
fn velocities(t: &Test) -> Vec<u8> {
    let mut notes = t.all_notes();
    notes.sort_by_key(|note| note.start);
    notes.iter().map(|note| note.velocity).collect()
}

fn recorded(t: &mut Test, play: impl FnOnce(&mut Test)) -> Vec<u8> {
    t.shortcut('r');
    play(t);
    t.shortcut('r');
    t.wait(STEP);
    velocities(t)
}

#[test]
fn low_on_a_key_is_loud_and_high_is_soft() {
    let mut t = Test::with_keys();
    let heard = recorded(&mut t, |t| {
        for down in [1.0, 0.5, 0.0] {
            click(t, 48, down);
        }
    });
    assert_eq!(heard, [120, 80, 40]);
}

#[test]
fn a_black_key_goes_by_its_own_height() {
    let mut t = Test::with_keys();
    let heard = recorded(&mut t, |t| {
        click(t, 49, 1.0);
        click(t, 49, 0.0);
    });
    assert_eq!(heard, [120, 40]);
}

#[test]
fn letters_play_as_before() {
    let mut t = Test::with_keys();
    let heard = recorded(&mut t, |t| {
        t.tap('a');
        t.play('5');
        t.lift('5');
        t.tap('a');
        click(t, 48, 1.0);
    });
    assert_eq!(heard, [100, 80, 120]);
}

#[test]
fn a_slide_takes_the_loudness_of_where_each_key_is_entered() {
    let mut t = Test::with_keys();
    let heard = recorded(&mut t, |t| {
        let first = at(t, 48, 1.0);
        t.down(first);
        t.wait(STEP);
        // Down the same key, which changes nothing.
        let point = at(t, 48, 0.0);
        t.send(Event::PointerMove { point });
        t.wait(STEP);
        let point = at(t, 50, 0.75);
        t.send(Event::PointerMove { point });
        t.wait(STEP);
        t.send(Event::PointerUp { point });
        t.wait(STEP);
    });
    assert_eq!(heard, [120, 100]);
}

#[test]
fn the_status_line_says_how_loud_a_pressed_key_is() {
    let mut t = Test::with_keys();
    let point = at(&mut t, 48, 0.7);
    t.down(point);
    assert_eq!(t.status(), "Loudness 96");
    t.send(Event::PointerUp { point });
    assert_ne!(t.status(), "Loudness 96");
}

#[test]
fn a_softly_pressed_key_is_lit_less_strongly() {
    let mut t = Test::with_keys();
    let strength = |t: &mut Test, down: f32| {
        let point = at(t, 48, down);
        t.down(point);
        let strength = t.studio.keys().strength(48);
        t.send(Event::PointerUp { point });
        strength
    };
    let (soft, loud) = (strength(&mut t, 0.0), strength(&mut t, 1.0));
    assert!(soft < loud && loud == 1.0, "{soft} {loud}");
    // A letter lights it fully.
    t.play('a');
    assert_eq!(t.studio.keys().strength(48), 1.0);
}

#[test]
fn it_can_be_switched_off_and_stays_off() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.save_as(folder.join("Song"));
    t.command_shift_k();
    run(&mut t, ActionId::ClickLoudness);
    assert_eq!(t.status(), "Every click is as loud as the letters.");
    let heard = recorded(&mut t, |t| {
        t.play('5');
        t.lift('5');
        click(t, 48, 1.0);
        click(t, 48, 0.0);
    });
    assert_eq!(heard, [80, 80]);
    let point = at(&mut t, 48, 0.0);
    t.down(point);
    assert_eq!(t.studio.keys().strength(48), 1.0);
    assert!(!t.status().starts_with("Loudness"), "{}", t.status());
    t.send(Event::PointerUp { point });
    folder.crash(t);

    let mut t = folder.launch();
    t.command_shift_k();
    assert!(!t.studio.keys().goes_by_place());
    run(&mut t, ActionId::ClickLoudness);
    assert!(t.studio.keys().goes_by_place());
    assert_eq!(
        t.status(),
        "A click is loud low on a key or pad, and soft high up."
    );
}

#[test]
fn the_pads_of_a_rack_under_the_notes_do_the_same() {
    let mut t = Test::with_keys();
    // A drum rack.
    t.add_with(1);
    let heard = recorded(&mut t, |t| {
        let whole = t.studio.tree.rect(t.studio.ids.keys);
        // The bottom line of four, and the first pad in it.
        let h = (whole.h - 6.0) / 4.0;
        for y in [whole.y + whole.h - 0.1, whole.y + whole.h - h + 0.1] {
            let point = [whole.x + 10.0, y];
            t.down(point);
            t.wait(STEP);
            t.send(Event::PointerUp { point });
            t.wait(STEP);
        }
    });
    assert_eq!(heard, [120, 40]);
}

#[test]
fn a_pad_on_the_sound_tab_plays_louder_low_down() {
    let peak = |down: f32| {
        let mut t = Test::new();
        t.resize((1280.0, 800.0));
        t.add_with(1);
        t.show_sound_tab();
        let pad = t.studio.tree.rect(t.studio.sound_panel.board.pads[0]);
        let point = [pad.x + pad.w / 2.0, pad.y + (pad.h - 0.2) * down + 0.1];
        t.down(point);
        t.send(Event::PointerUp { point });
        t.listen(9_600)
    };
    let (soft, loud) = (peak(0.0), peak(1.0));
    assert!(soft > 0.0 && soft < loud, "{soft} {loud}");
}

#[test]
fn return_and_space_play_a_pad_at_the_usual_loudness() {
    let peak = |key: Option<Key>| {
        let mut t = Test::new();
        t.resize((1280.0, 800.0));
        t.add_with(1);
        t.show_sound_tab();
        let pad = t.studio.sound_panel.board.pads[0];
        // The keyboard moves to the pad, so that Space plays it and not the song.
        t.focus(pad);
        t.key(Key::Right);
        t.key(Key::Left);
        while t.listen(4_800) > 0.0 {}
        match key {
            Some(key) => t.key(key),
            // The top of a pad is 40, well below the usual 100.
            None => {
                let rect = t.studio.tree.rect(pad);
                let point = [rect.x + rect.w / 2.0, rect.y + 0.1];
                t.down(point);
                t.send(Event::PointerUp { point });
            }
        }
        t.listen(9_600)
    };
    let soft = peak(None);
    for key in [Key::Enter, Key::Space] {
        let pressed = peak(Some(key));
        assert!(pressed > soft, "{key:?} {pressed} {soft}");
    }
}

#[test]
fn nothing_is_cut_off_in_the_smallest_window() {
    let mut t = Test::with_keys();
    t.resize((640.0, 420.0));
    let heard = recorded(&mut t, |t| {
        click(t, 48, 1.0);
        click(t, 48, 0.0);
        t.wait(4 * STEP);
    });
    assert_eq!(heard, [120, 40]);
}
