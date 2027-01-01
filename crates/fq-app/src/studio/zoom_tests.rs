//! Zooming the whole window.

use super::{file_tests::Folder, tests::Test, *};
use crate::actions::{Keys, Shortcuts};

const LARGE: Size = Size {
    w: 1600.0,
    h: 1000.0,
};
const SMALL: Size = Size {
    w: crate::SMALLEST_WINDOW.0,
    h: crate::SMALLEST_WINDOW.1,
};

#[test]
fn command_plus_minus_and_0_zoom_the_window() {
    let mut t = Test::new();
    assert_eq!(t.studio.zoom_for(LARGE), 1.0);
    for (letter, shift, size) in [
        ('=', false, 1.1),
        // How many keyboards type a plus.
        ('+', true, 1.25),
        ('-', false, 1.1),
        ('0', false, 1.0),
        ('-', false, 0.9),
    ] {
        t.command(letter, shift);
        assert_eq!(t.studio.zoom_for(LARGE), size, "{letter}");
    }
}

#[test]
fn it_works_from_every_panel_and_while_typing() {
    let mut t = Test::new();
    t.studio.zoom_for(LARGE);
    t.studio.run(ActionId::ShowSound, false, &mut t.text);
    t.command('=', false);
    assert_eq!(t.studio.zoom_for(LARGE), 1.1);
    t.click_on(t.studio.ids.tempo);
    t.command('=', false);
    assert_eq!(t.studio.zoom_for(LARGE), 1.25);
}

#[test]
fn it_says_why_it_will_not_go_further_in() {
    let mut t = Test::new();
    assert_eq!(t.studio.zoom_for(SMALL), 1.0);
    t.command('=', false);
    assert_eq!(
        t.studio.status(),
        "Make the window bigger to zoom in further."
    );
    assert_eq!(t.studio.zoom_for(LARGE), 1.0, "nothing was chosen");
    for _ in 0..8 {
        t.command('=', false);
    }
    assert_eq!(t.studio.status(), "This is as far in as it goes.");
    assert_eq!(t.studio.zoom_for(LARGE), 2.0);
}

#[test]
fn the_size_comes_back_next_time() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.studio.zoom_for(LARGE);
    t.command('=', false);
    drop(t);
    let mut t = folder.start();
    assert_eq!(t.studio.zoom_for(LARGE), 1.1);
}

#[test]
fn the_song_and_the_grid_zoom_with_brackets_and_fit_with_9() {
    let shown = |action| Shortcuts::default().keys(action).map(Keys::shown);
    for (action, keys) in [
        (ActionId::WindowZoomIn, "⌘="),
        (ActionId::WindowZoomOut, "⌘-"),
        (ActionId::WindowZoomReset, "⌘0"),
        (ActionId::ZoomIn, "⌘]"),
        (ActionId::ZoomOut, "⌘["),
        (ActionId::Note(NoteAction::Fit), "⌘9"),
    ] {
        assert_eq!(shown(action).as_deref(), Some(keys), "{action:?}");
    }
}
