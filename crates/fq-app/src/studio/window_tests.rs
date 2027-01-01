//! Gives the Mixer a window of its own, and uses both windows as a person would.

use super::{tests::Test, *};
use crate::{
    SMALLEST_WINDOW,
    mixer::StripIds,
    windows::Place,
};

impl Test {
    /// Does what the app does: brings a window to the front if the studio asks for that.
    /// Returns which.
    fn follow_windows(&mut self) -> Option<Place> {
        let place = self.studio.take_to_front()?;
        self.go_to(place);
        Some(place)
    }

    /// Clicks on a window's title bar, which brings it to the front.
    fn go_to(&mut self, place: Place) {
        self.send(Event::PointerCancel);
        self.studio.set_front(place, &mut self.text);
        self.studio.layout(self.size, &mut self.text);
    }

    /// Three tracks called A, B and C, with B chosen, and the Mixer in its own window, which
    /// is in front.
    fn with_mixer_window() -> Self {
        let mut t = Self::with_three();
        t.show_mixer();
        t.click_on(t.studio.ids.own_window);
        assert_eq!(t.follow_windows(), Some(Place::Mixer));
        t
    }

    fn strip_of(&self, place: usize) -> StripIds {
        self.studio.mixer.strip(place)
    }

    fn mixer_shows(&self) -> bool {
        self.is_visible(self.strip_of(0).fader)
    }

    fn is_in_own_window(&self, id: WidgetId) -> bool {
        let [x, y] = self.middle(id);
        let (w, h) = Place::Mixer.first_size();
        Rect::new(Place::Mixer.corner()[0], Place::Mixer.corner()[1], w, h).contains([x, y])
    }

    /// Whether any of the Mixer still shows beside the song.
    fn has_strips_in_main(&self) -> bool {
        self.mixer_shows() && !self.is_in_own_window(self.strip_of(0).fader)
    }

    fn name(&mut self) -> String {
        self.studio.name_of(ActionId::MixerWindow)
    }

    fn shown_tab(&mut self) -> usize {
        self.studio.shell().shown_panel()
    }

    fn mixer_tab(&self) -> [f32; 2] {
        let tabs = self.studio.tree.rect(self.studio.ids.tabs);
        [tabs.x + tabs.w - 14.0, tabs.y + tabs.h / 2.0]
    }
}

#[test]
fn the_button_opens_the_mixer_in_a_window_and_the_panel_shows_what_it_did_before() {
    for before in [NOTES, SOUND] {
        let mut t = Test::with_three();
        t.studio.show_panel(before, true);
        t.studio.layout(t.size, &mut t.text);
        let button = t.studio.ids.own_window;
        assert!(t.is_visible(button), "the notes and the sound have windows too");
        t.show_mixer();
        let (button, expand) = (
            t.studio.tree.rect(button),
            t.studio.tree.rect(t.studio.ids.expand),
        );
        assert!(button.x + button.w < expand.x && button.y == expand.y);
        let panel = t.studio.tree.rect(t.studio.mixer.area());

        t.click_on(t.studio.ids.own_window);
        assert!(t.studio.has_window(Place::Mixer));
        assert_eq!(t.studio.came_from(Place::Mixer), [panel.x, panel.y]);
        assert_eq!(t.follow_windows(), Some(Place::Mixer));
        assert_eq!(t.shown_tab(), before);
        assert!(!t.has_strips_in_main(), "the mixer has gone");
        for place in 0..3 {
            let strip = t.strip_of(place);
            for id in [strip.name, strip.pan, strip.mute, strip.solo, strip.fader] {
                assert!(t.is_visible(id) && t.is_in_own_window(id), "{place}");
            }
        }
        assert_eq!(t.focused(), Some(t.strip_of(1).name), "the chosen one");
    }
}

#[test]
fn the_tab_stays_with_a_mark_and_choosing_it_brings_the_window_forward() {
    let mut t = Test::with_mixer_window();
    let wide = t.studio.tree.rect(t.studio.ids.tabs).w;
    let ways: [fn(&mut Test); 3] = [
        |t| {
            let tab = t.mixer_tab();
            t.drag(tab, tab);
        },
        |t| {
            t.shortcut('3');
        },
        |t| assert!(t.choose_in_box(ActionId::ShowMixer)),
    ];
    for way in ways {
        t.go_to(Place::Main);
        t.studio.take_to_front();
        way(&mut t);
        assert_eq!(t.follow_windows(), Some(Place::Mixer));
        assert_eq!(t.shown_tab(), NOTES, "the main window stays as it was");
        assert!(t.mixer_shows());
        assert_eq!(t.focused(), Some(t.strip_of(1).name));
    }
    t.studio.put_back(Place::Mixer, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    assert!(
        t.studio.tree.rect(t.studio.ids.tabs).w < wide,
        "the mark has gone"
    );
}

#[test]
fn closing_the_window_puts_the_mixer_back_in_its_tab_and_changes_nothing_else() {
    let mut t = Test::with_mixer_window();
    let (song, can_redo) = (t.studio.song().clone(), t.studio.history.can_redo());
    t.studio.put_back(Place::Mixer, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    assert!(!t.studio.has_window(Place::Mixer));
    assert_eq!(t.studio.song(), &song);
    assert_eq!(t.studio.history.can_redo(), can_redo);
    assert_eq!(t.shown_tab(), NOTES);
    assert!(!t.mixer_shows());
    let [x, y] = Place::Mixer.corner();
    assert_eq!(t.studio.tree.hit_test([x + 10.0, y + 10.0]), None);
    assert_eq!(t.focused(), Some(t.studio.ids.roll));
    // The tab works as it always did.
    let tab = t.mixer_tab();
    t.drag(tab, tab);
    assert_eq!(t.shown_tab(), MIXER);
    assert!(t.mixer_shows() && !t.is_in_own_window(t.strip_of(0).fader));
    assert_eq!(t.studio.take_to_front(), None);
    // Closing what is not open does nothing.
    t.studio.put_back(Place::Mixer, &mut t.text);
    assert_eq!(t.shown_tab(), MIXER);
}

#[test]
fn find_opens_the_window_and_then_offers_to_put_the_mixer_back() {
    let mut t = Test::with_three();
    assert_eq!(t.name(), "Open the Mixer in its own window");
    assert!(t.choose_in_box(ActionId::MixerWindow));
    assert!(t.studio.has_window(Place::Mixer));
    assert_eq!(t.follow_windows(), Some(Place::Mixer));
    assert_eq!(t.shown_tab(), NOTES);
    assert_eq!(t.name(), "Put the Mixer back");
    t.go_to(Place::Main);
    assert!(t.choose_in_box(ActionId::MixerWindow));
    assert!(!t.studio.has_window(Place::Mixer));
    assert_eq!(t.studio.take_to_front(), None);
}

#[test]
fn what_changes_in_one_window_shows_in_both_and_undo_works_from_either() {
    let mut t = Test::with_mixer_window();
    let volumes = |t: &Test| -> Vec<f32> { t.infos().iter().map(|i| i.volume_db).collect() };
    let fader = t.middle(t.strip_of(0).fader);
    t.drag(fader, [fader[0], fader[1] + 30.0]);
    assert!(volumes(&t)[0] < -3.0);
    assert_eq!(t.status(), format!("A: −{:.1} dB", -volumes(&t)[0]));
    t.undo();
    assert_eq!(volumes(&t), [0.0; 3], "from the Mixer's window");
    t.redo();
    t.go_to(Place::Main);
    t.undo();
    assert_eq!(volumes(&t), [0.0; 3], "from the main window");

    let faint = |t: &Test| t.studio.mixer.is_faint(&t.studio.tree, 0);
    t.go_to(Place::Mixer);
    t.click_on(t.strip_of(0).mute);
    assert!(t.infos()[0].muted && faint(&t));
    t.go_to(Place::Main);
    // The button in the list of tracks.
    let [_, mute, ..] = t.studio.tracks.list.controls(0);
    t.click_on(mute);
    assert!(!t.infos()[0].muted && !faint(&t));
    t.go_to(Place::Mixer);
    t.click_on(t.strip_of(2).solo);
    assert_eq!(t.status(), "Only C is heard, because solo is on.");
    assert!(faint(&t));

    // Choosing works both ways, and the Mixer's window keeps the keyboard.
    t.click_on(t.strip_of(2).name);
    assert_eq!(t.chosen_track(), 2);
    assert_eq!(t.focused(), Some(t.strip_of(2).name));
    t.go_to(Place::Main);
    t.click_clip(0);
    assert_eq!(t.chosen_track(), 0);
    t.go_to(Place::Mixer);
    t.key(Key::Right);
    assert_eq!(t.chosen_track(), 1);
    assert_eq!(t.studio.take_to_front(), None);
}

#[test]
fn space_record_and_the_letters_work_in_the_mixers_window() {
    let mut t = Test::with_mixer_window();
    t.key(Key::Space);
    assert!(t.studio.is_playing());
    // Going between the windows stops nothing.
    t.go_to(Place::Main);
    t.go_to(Place::Mixer);
    assert!(t.studio.is_playing());
    assert_eq!(t.studio.wake(), Wake::NextFrame, "the meters move");
    t.key(Key::Space);
    assert!(!t.studio.is_playing());
    t.shortcut('r');
    assert!(t.studio.live.is_recording());
    t.shortcut('r');
    assert!(!t.studio.live.is_recording());
    t.studio.run(ActionId::ShowKeys, false, &mut t.text);
    t.play('a');
    assert_eq!(t.held().len(), 1);
    t.lift('a');
    assert!(t.held().is_empty());
}

#[test]
fn a_note_or_a_drag_ends_when_the_other_window_comes_forward() {
    let mut t = Test::with_mixer_window();
    t.studio.run(ActionId::ShowKeys, false, &mut t.text);
    t.play('a');
    let fader = t.middle(t.strip_of(0).fader);
    t.down(fader);
    // As the app does when a window loses the keyboard.
    t.studio.release_keys();
    t.go_to(Place::Main);
    assert!(t.held().is_empty());
    assert!(!t.studio.tree.is_dragging());
    t.send(Event::PointerMove {
        point: [fader[0], fader[1] + 40.0],
    });
    assert_eq!(t.infos()[0].volume_db, 0.0);
}

#[test]
fn boxes_and_fields_of_the_main_window_bring_it_forward() {
    let mut t = Test::with_mixer_window();
    t.shortcut('k');
    assert_eq!(t.follow_windows(), Some(Place::Main));
    assert!(t.is_open(), "and it has the keyboard");
    t.key(Key::Escape);
    assert_eq!(t.focused(), Some(t.studio.ids.roll));

    // A click in the Mixer's window closes it, as one anywhere else does.
    t.show_box();
    t.studio.take_to_front();
    t.go_to(Place::Mixer);
    assert!(!t.studio.shell().is_finder_open());
    assert_eq!(t.focused(), Some(t.strip_of(1).name));

    for (key, panel) in [('2', SOUND), ('1', NOTES)] {
        t.shortcut(key);
        assert_eq!(t.follow_windows(), Some(Place::Main));
        assert_eq!(t.shown_tab(), panel);
        let focus = t.studio.shell().panel().map(|panel| panel.focus);
        assert_eq!(t.focused(), focus);
        t.go_to(Place::Mixer);
    }
    t.shortcut('f');
    assert_eq!(t.follow_windows(), Some(Place::Main));
    assert!(t.studio.tree.takes_text(), "ready to search");
    // Nothing else does.
    t.go_to(Place::Mixer);
    t.shortcut('d');
    assert_eq!(t.follow_windows(), None);
}

#[test]
fn keys_in_the_mixers_window_never_change_the_notes_behind_it() {
    let mut t = Test::with_three();
    t.focus(t.studio.ids.roll);
    t.shortcut('a');
    assert!(t.studio.roll().has_chosen());
    t.studio.run(ActionId::MixerWindow, false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.follow_windows(), Some(Place::Mixer));
    let song = t.studio.song().clone();
    for key in [Key::Delete, Key::Backspace, Key::Up, Key::Escape] {
        t.key(key);
    }
    t.shortcut('x');
    assert_eq!(t.studio.song(), &song);
    assert!(t.studio.roll().has_chosen(), "not even which are chosen");
    // Back in the main window, they are for the notes again.
    t.go_to(Place::Main);
    assert_eq!(t.focused(), Some(t.studio.ids.roll));
    t.key(Key::Delete);
    assert_ne!(t.studio.song(), &song);
}

#[test]
fn each_window_keeps_its_place_and_a_click_lands_on_what_was_clicked() {
    let mut t = Test::with_three();
    for _ in 3..Song::MOST_TRACKS {
        t.add_track();
    }
    t.click_clip(0);
    t.studio.run(ActionId::MixerWindow, false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    t.follow_windows();
    let point = t.middle(t.strip_of(1).fader);
    t.send(Event::Scroll {
        point,
        delta: [900.0, 0.0],
    });
    let scrolled = t.studio.tree.rect(t.strip_of(0).name).x;
    assert!(
        scrolled < Place::Mixer.corner()[0],
        "the chosen strip is out of sight"
    );
    t.go_to(Place::Main);
    t.focus(t.studio.ids.tempo);
    t.go_to(Place::Mixer);
    assert_eq!(t.studio.tree.rect(t.strip_of(0).name).x, scrolled);
    t.go_to(Place::Main);
    assert_eq!(t.focused(), Some(t.studio.ids.tempo));
}

#[test]
fn tab_goes_around_the_mixers_window_only() {
    let mut t = Test::with_mixer_window();
    for _ in 0..40 {
        t.key(Key::Tab);
        let id = t.focused().unwrap();
        assert_eq!(t.studio.tree.window_of_widget(id), Place::Mixer.corner()[0]);
    }
    t.go_to(Place::Main);
    for _ in 0..40 {
        t.key(Key::Tab);
        let id = t.focused().unwrap();
        assert_eq!(t.studio.tree.window_of_widget(id), 0.0);
    }
}

#[test]
fn another_song_shows_in_the_window_that_stays() {
    let mut t = Test::with_mixer_window();
    assert!(t.is_visible(t.strip_of(2).name));
    t.studio.replace_song(Some(Song::default()), &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    assert!(t.studio.has_window(Place::Mixer));
    assert!(t.is_visible(t.strip_of(0).name) && t.is_in_own_window(t.strip_of(0).name));
    assert!(!t.is_visible(t.strip_of(1).name));
}

#[test]
fn expand_and_double_clicking_a_clip_still_work_beside_the_window() {
    let mut t = Test::with_mixer_window();
    t.go_to(Place::Main);
    t.click_on(t.studio.ids.expand);
    assert!(t.studio.shell().is_expanded());
    assert!(t.mixer_shows() && t.is_in_own_window(t.strip_of(0).fader));
    // Escape in the Mixer's window is not about the main one.
    t.go_to(Place::Mixer);
    t.key(Key::Escape);
    assert!(t.studio.shell().is_expanded());
    t.go_to(Place::Main);
    t.key(Key::Escape);
    assert!(!t.studio.shell().is_expanded());
}

#[test]
fn everything_in_the_smallest_window_can_be_reached() {
    let mut t = Test::with_mixer_window();
    let (w, h) = Place::Mixer.smallest_size();
    t.studio.set_window_size(Place::Mixer, Size::new(w, h));
    let (width, height) = SMALLEST_WINDOW;
    t.size = Size::new(width, height);
    t.studio.layout(t.size, &mut t.text);
    let [x, y] = Place::Mixer.corner();
    let window = Rect::new(x, y, w, h);
    let strip = t.strip_of(0);
    let main = t.studio.mixer.main();
    for id in [
        strip.name,
        strip.pan,
        strip.mute,
        strip.solo,
        strip.fader,
        main.fader,
    ] {
        let area = t.studio.tree.rect(id);
        assert!(t.is_visible(id), "{area:?}");
        assert!(area.y >= y + 1.0 && area.y + area.h <= window.h, "{area:?}");
    }
    // The mark leaves room for the tools in the main window.
    assert!(t.is_visible(t.studio.ids.grid) && t.is_visible(t.studio.ids.tabs));
}

#[test]
fn each_window_has_its_own_largest_zoom() {
    let mut t = Test::new();
    let large = Size::new(1600.0, 1200.0);
    assert_eq!(t.studio.zoom_for(large), 1.0);
    for _ in 0..3 {
        t.studio.run(ActionId::WindowZoomIn, false, &mut t.text);
    }
    let chosen = t.studio.zoom_for(large);
    assert_eq!(chosen, 1.5);
    let (w, h) = Place::Mixer.smallest_size();
    assert_eq!(t.studio.zoom_for_window(Place::Mixer, Size::new(w, h)), 1.0);
    assert_eq!(t.studio.zoom_for_window(Place::Mixer, Size::new(w * 1.25, h * 3.0)), 1.25);
    assert_eq!(t.studio.zoom_for_window(Place::Mixer, Size::new(w * 3.0, h * 3.0)), 1.5);
    assert_eq!(
        t.studio.zoom_for(large),
        chosen,
        "the main one is as before"
    );
}

#[test]
fn nothing_is_painted_between_the_windows() {
    let t = Test::with_mixer_window();
    let mut scene = Scene::default();
    t.studio.paint(&mut scene);
    let (mut main, mut mixer) = (0, 0);
    for (item, _) in scene.items() {
        let (left, right) = match item {
            fq_gfx::Primitive::Quad { rect, .. } => (rect.x, rect.x + rect.w),
            fq_gfx::Primitive::Text { layout, origin, .. } => {
                (origin[0], origin[0] + layout.width())
            }
            _ => continue,
        };
        if right < Place::Mixer.corner()[0] / 2.0 {
            main += 1;
        } else {
            assert!(left > Place::Mixer.corner()[0] - 200.0, "{item:?}");
            mixer += 1;
        }
    }
    assert!(main > 50 && mixer > 20, "{main} {mixer}");
}

#[test]
fn nothing_in_the_mixers_window_changes_the_song_while_something_is_asked() {
    let mut t = Test::with_mixer_window();
    t.command_shift_k();
    t.play('a');
    assert_eq!(t.held().len(), 1, "the letters play here");
    t.studio.release_keys();
    let before = t.studio.song().clone();
    t.studio.run(ActionId::Export, false, &mut t.text);
    assert!(t.studio.files.is_asking());
    // The system keeps people out of the main window only.
    t.go_to(Place::Mixer);
    let strip = t.strip_of(0);
    let point = t.middle(strip.fader);
    t.click_on(strip.mute);
    assert_eq!(
        t.follow_windows(),
        Some(Place::Main),
        "the question is there"
    );
    t.go_to(Place::Mixer);
    t.send(Event::Scroll {
        point,
        delta: [0.0, 40.0],
    });
    t.key(Key::Right);
    t.key(Key::Delete);
    t.command_z(false);
    t.play('a');
    assert_eq!(t.held(), [0; 0]);
    t.studio.drop_files(vec!["kick.wav".into()], Some(point));
    t.studio.update();
    assert_eq!(*t.studio.song(), before);

    t.studio.reply(Reply::Path(None), &mut t.text);
    t.click_on(strip.mute);
    assert_ne!(*t.studio.song(), before, "it works again after the answer");
}
