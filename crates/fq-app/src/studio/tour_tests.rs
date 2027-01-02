//! The welcome and the tour of the window.

use crate::windows::Place;
use std::fs;

use fq_gfx::Primitive;
use fq_platform::audio::AudioEvent;
use fq_ui::tree::{Key, Modifiers, Motion};

use super::{action_tests::SMALLEST, file_tests::Folder, tests::Test, *};
use crate::guide::Card;

impl Folder {
    /// As on a Mac that has never had the app.
    fn first(&self) -> Test {
        let data = self.join("Data");
        let _ = fs::create_dir(&data);
        let mut t = Test::as_opened(Some(&data));
        t.studio.offer_tour();
        t.studio.layout(t.size, &mut t.text);
        t
    }
}

impl Test {
    fn card(&self) -> Option<Card> {
        let guide = self.studio.ids.guide;
        self.is_visible(guide.card)
            .then(|| guide.content(&self.studio.tree).clone())
    }

    fn heading(&self) -> String {
        self.card().expect("a card").title
    }

    fn spot(&self) -> Rect {
        self.studio
            .ids
            .guide
            .spot(&self.studio.tree)
            .expect("a spot")
    }

    /// Starts the tour from the menu.
    fn start_tour(&mut self) {
        assert!(self.choose_menu(ActionId::ShowTour));
        assert!(self.card().is_some());
    }

    fn next(&mut self) {
        self.click_on(self.studio.ids.guide.next);
    }

    /// Goes on until the title is this.
    fn go_to_stop(&mut self, title: &str) {
        for _ in 0..20 {
            if self.heading() == title {
                return;
            }
            self.next();
        }
        panic!("no stop called {title}");
    }

    /// Every title from here to the end, and then the tour is over.
    fn titles(&mut self) -> Vec<String> {
        let mut titles = Vec::new();
        while let Some(card) = self.card() {
            titles.push(card.title);
            assert!(titles.len() <= 17);
            self.next();
        }
        titles
    }

    fn click_at_point(&mut self, point: [f32; 2]) {
        self.send(Event::PointerDown {
            point,
            clicks: 1,
            modifiers: Modifiers::default(),
        });
        self.send(Event::PointerUp { point });
    }

    fn set_window(&mut self, (w, h): (f32, f32)) {
        self.size = Size::new(w, h);
        self.studio.layout(self.size, &mut self.text);
    }
}

const TITLES: [&str; 17] = [
    "Play the loop",
    "Set the speed and key",
    "Play it yourself",
    "Record what you play",
    "Pick a sound",
    "Use your own sounds",
    "Add tracks",
    "Arrange your clips",
    "Repeat a part",
    "Write the notes",
    "Set the grid",
    "Shape the sound",
    "Add effects",
    "Balance the tracks",
    "Save your song",
    "Share it",
    "Find anything",
];

#[test]
fn the_welcome_shows_on_a_first_launch_until_it_is_answered() {
    let folder = Folder::new();
    let t = folder.first();
    assert_eq!(t.heading(), "Welcome to Echea");
    assert_eq!(t.card().unwrap().next, "Show me around");
    assert_eq!(
        t.card().unwrap().other.as_deref(),
        Some("Start making music")
    );
    drop(t);
    // Closed without an answer, so it is offered again.
    let mut t = folder.first();
    assert_eq!(t.heading(), "Welcome to Echea");
    t.click_on(t.studio.ids.guide.other);
    assert!(t.card().is_none());
    drop(t);
    assert!(folder.first().card().is_none());
}

#[test]
fn escape_answers_the_welcome_too() {
    let folder = Folder::new();
    let mut t = folder.first();
    t.key(Key::Escape);
    assert!(t.card().is_none());
    drop(t);
    assert!(folder.first().card().is_none());
}

#[test]
fn someone_who_updates_the_app_is_not_welcomed() {
    // One who has saved or opened a song.
    let folder = Folder::new();
    drop(folder.start());
    assert!(folder.first().card().is_none());
    // One who only ever looked at the starter loop.
    let folder = Folder::new();
    let data = folder.join("Data");
    fs::create_dir(&data).unwrap();
    drop(Test::as_opened(Some(&data)));
    assert!(folder.first().card().is_none());
    // A run that keeps no files cannot remember an answer.
    let mut t = Test::new();
    t.studio.offer_tour();
    t.studio.layout(t.size, &mut t.text);
    assert!(t.card().is_none());
}

#[test]
fn the_tour_has_every_stop_in_order_and_ends() {
    let folder = Folder::new();
    let mut t = folder.first();
    t.next();
    let card = t.card().unwrap();
    assert_eq!(card.chapter.as_deref(), Some("Play"));
    assert_eq!(card.title, TITLES[0]);
    assert_eq!((card.count.as_str(), card.back), ("1 of 4", false));
    assert_eq!(card.next, "Next");
    t.go_to_stop("Record what you play");
    assert_eq!(t.card().unwrap().next, "Next: Sounds");
    t.click_on(t.studio.ids.guide.back);
    assert_eq!(t.heading(), "Play it yourself");
    let mut fresh = Test::new();
    fresh.start_tour();
    assert_eq!(fresh.titles()[1..], TITLES[1..]);
    assert!(fresh.card().is_none());
}

#[test]
fn the_cross_and_escape_end_it() {
    let mut t = Test::new();
    t.start_tour();
    t.click_on(t.studio.ids.guide.close);
    assert!(t.card().is_none());
    t.start_tour();
    t.key(Key::Escape);
    assert!(t.card().is_none());
}

#[test]
fn find_has_the_tour_under_its_own_name_and_under_tour() {
    for typed in ["show me around", "tour"] {
        let mut t = Test::new();
        t.show_box();
        for c in typed.chars() {
            t.send(Event::Text(c.to_string()));
        }
        t.key(Key::Enter);
        assert_eq!(t.heading(), "Play your song", "{typed}");
    }
}

#[test]
fn the_chapter_menu_goes_to_a_chapter() {
    let mut t = Test::new();
    t.start_tour();
    let names: Vec<_> = t.card().unwrap().chapters;
    let names: Vec<_> = names.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names,
        ["Play", "Sounds", "Song", "Notes", "Shape and mix", "Finish"]
    );
    t.click_on(t.studio.ids.guide.chapter);
    // Down to "Notes", the fourth, and choose it.
    for _ in 0..4 {
        t.key(Key::Down);
    }
    t.key(Key::Enter);
    assert_eq!(t.heading(), "Write the notes");
}

#[test]
fn arrows_move_while_the_card_has_the_keyboard() {
    let mut t = Test::new();
    t.start_tour();
    t.key(Key::Right);
    assert_eq!(t.heading(), TITLES[1]);
    t.key(Key::Left);
    assert_eq!(t.heading(), "Play your song");
    // Not past either end.
    t.key(Key::Left);
    assert_eq!(t.heading(), "Play your song");
}

#[test]
fn tab_stays_on_the_card_and_the_part() {
    let mut t = Test::new();
    t.start_tour();
    let mut on_card = false;
    let mut on_part = false;
    for _ in 0..12 {
        t.key(Key::Tab);
        let id = t.focused().expect("something has the keyboard");
        if t.studio.ids.guide.has(id) {
            on_card = true;
        } else {
            let [x, y] = t.middle(id);
            assert!(t.spot().contains([x, y]), "{id:?}");
            on_part = true;
        }
    }
    assert!(on_card && on_part);
}

#[test]
fn the_part_works_and_the_rest_does_not() {
    let mut t = Test::new();
    t.start_tour();
    let play = t.middle(t.studio.ids.play);
    t.click_at_point(play);
    assert!(t.studio.is_playing());
    // It carries on through the tour.
    t.next();
    assert!(t.studio.is_playing());
    // The play button is not in this part, and these words do not mention playing.
    t.click_at_point(play);
    assert!(t.studio.is_playing());
    let find = t.middle(t.studio.ids.find);
    t.click_at_point(find);
    assert!(!t.studio.shell().is_finder_open());
    assert_eq!(t.heading(), TITLES[1]);
    t.go_to_stop("Shape the sound");
    t.click_at_point(play);
    assert!(!t.studio.is_playing());
}

#[test]
fn space_plays_and_stops_at_every_stop() {
    let mut t = Test::new();
    t.start_tour();
    for _ in 0..3 {
        t.key(Key::Space);
        assert!(t.studio.is_playing());
        t.key(Key::Space);
        assert!(!t.studio.is_playing());
        t.next();
    }
}

#[test]
fn undo_and_redo_work_and_other_shortcuts_wait() {
    let mut t = Test::new();
    t.click(60, 4);
    let with_note = t.studio.song().clone();
    t.start_tour();
    t.shortcut('z');
    assert_ne!(*t.studio.song(), with_note);
    t.send(Event::KeyDown {
        key: Key::Character('z'),
        modifiers: Modifiers {
            command: true,
            shift: true,
            ..Modifiers::default()
        },
        repeat: false,
    });
    assert_eq!(*t.studio.song(), with_note);
    // New and Find act outside the play buttons.
    t.shortcut('k');
    assert!(!t.studio.shell().is_finder_open());
    assert!(!t.can(ActionId::New));
    assert!(!t.can(ActionId::Export));
    assert!(t.can(ActionId::Undo));
    // Delete would act on the notes, which are outside too.
    t.key(Key::Backspace);
    assert_eq!(*t.studio.song(), with_note);
}

#[test]
fn a_request_to_quit_is_asked_as_ever() {
    let mut t = Test::new();
    t.start_tour();
    t.studio.ask_to_quit(&mut t.text);
    assert!(t.studio.next_request().is_some());
}

#[test]
fn moving_between_stops_edits_nothing_and_puts_the_window_back() {
    let mut t = Test::new();
    t.studio.run(ActionId::Instruments, false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    let song = t.studio.song().clone();
    let undo = t.studio.history.can_undo();
    let saved = t.studio.shell().instruments_open();
    assert!(!saved);
    t.start_tour();
    t.titles();
    assert_eq!(*t.studio.song(), song);
    assert_eq!(t.studio.history.can_undo(), undo);
    assert!(!t.studio.shell().instruments_open());
    assert_eq!(t.studio.shell().shown_panel(), NOTES);
    assert!(!t.is_visible(t.studio.ids.keys));
}

#[test]
fn what_the_person_changes_stays_changed() {
    let mut t = Test::new();
    t.start_tour();
    t.go_to_stop("Shape the sound");
    let tabs = t.studio.tree.rect(t.studio.ids.tabs);
    assert_eq!(t.studio.shell().shown_panel(), SOUND);
    // The first tab is Notes, and the third is Mixer.
    t.click_at_point([tabs.x + tabs.w - 10.0, tabs.y + tabs.h / 2.0]);
    assert_eq!(t.studio.shell().shown_panel(), MIXER);
    t.click_on(t.studio.ids.guide.close);
    assert_eq!(t.studio.shell().shown_panel(), MIXER);
}

#[test]
fn the_panel_that_the_tour_opens_is_not_remembered() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.studio.run(ActionId::Instruments, false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    t.start_tour();
    t.go_to_stop("Use your own sounds");
    // Anything that saves the panel while the tour has it open.
    t.studio.save_instruments();
    drop(t);
    let mut t = folder.launch();
    assert!(!t.studio.shell().instruments_open());
}

#[test]
fn stops_whose_part_is_not_on_screen_are_left_out() {
    let mut t = Test::new();
    t.set_window(SMALLEST);
    t.start_tour();
    let first = t.card().unwrap();
    let names: Vec<_> = first.chapters.iter().map(|(name, _)| name).collect();
    assert!(!names.iter().any(|name| *name == "Sounds"), "{names:?}");
    let titles = t.titles();
    assert!(!titles.contains(&"Pick a sound".to_owned()), "{titles:?}");
    assert!(titles.contains(&"Write the notes".to_owned()));
    assert_eq!(titles.len(), titles.iter().collect::<BTreeSet<_>>().len());
}

#[test]
fn the_card_stays_in_the_window_and_follows_its_size() {
    for size in [(1280.0, 800.0), SMALLEST, (900.0, 600.0)] {
        for theme in Theme::ALL {
            let mut t = Test::new();
            t.studio.tree.set_theme(theme);
            t.set_window(size);
            t.start_tour();
            while t.card().is_some() {
                let card = t.studio.tree.rect(t.studio.ids.guide.card);
                let (w, h) = size;
                assert!(card.x >= 0.0 && card.y >= 0.0, "{card:?}");
                assert!(card.x + card.w <= w && card.y + card.h <= h, "{card:?}");
                let next = t.studio.tree.rect(t.studio.ids.guide.next);
                assert!(next.y + next.h <= card.y + card.h, "{}", t.heading());
                // The outlined part is not covered where there is room beside it.
                if size == (1280.0, 800.0) {
                    let over = card.intersect(t.spot());
                    assert!(
                        over.is_empty()
                            || ["Write the notes", "Arrange your clips"]
                                .contains(&t.heading().as_str()),
                        "{}",
                        t.heading()
                    );
                }
                t.next();
            }
        }
    }
    let mut t = Test::new();
    t.start_tour();
    let before = t.spot();
    t.set_window((900.0, 600.0));
    assert_ne!(t.spot(), before);
    let play = t.studio.tree.rect(t.studio.ids.play);
    assert!(t.spot().contains([play.x + 1.0, play.y + 1.0]));
}

#[test]
fn the_words_fit_the_track_that_is_chosen() {
    let mut t = Test::new();
    t.studio
        .run(ActionId::AddTrack(drum_kit::ID), false, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    t.start_tour();
    t.go_to_stop("Write the notes");
    assert_eq!(
        t.card().unwrap().words,
        "Click a box to add a hit, and drag along a row to add several."
    );
    t.go_to_stop("Add effects");
    assert!(t.card().unwrap().words.starts_with("Press + Effect"));
}

#[test]
fn no_stop_has_more_than_two_sentences() {
    for stop in super::tour::STOPS {
        let sentences = stop.words.split_inclusive(['.', '?']).count();
        assert!(sentences <= 2, "{}", stop.words);
    }
}

impl Test {
    /// Where the outline is drawn in a frame of this time.
    fn outline(&mut self, now: Instant) -> Rect {
        let mut scene = Scene::default();
        self.studio.set_time(now);
        self.studio.paint(&mut scene);
        let colour = self.studio.theme().accent_hovered();
        let mut outlines = scene.items().filter_map(|(item, _)| match item {
            Primitive::Quad {
                rect,
                border,
                border_color,
                ..
            } if *border == 1.5 && *border_color == colour => Some(*rect),
            _ => None,
        });
        outlines.next().expect("an outline")
    }
}

#[test]
fn the_outline_glides_unless_motion_is_reduced() {
    for (motion, glides) in [(Motion::Full, true), (Motion::FadesOnly, false)] {
        let mut t = Test::new();
        t.studio.set_motion(motion);
        t.start_tour();
        let start = Instant::now();
        let from = t.outline(start);
        t.next();
        let first = t.outline(start + Duration::from_millis(1));
        let last = t.outline(start + Duration::from_millis(300));
        assert_ne!(from, last);
        assert_eq!(first == last, !glides, "{motion:?}");
    }
}

#[test]
fn a_mixer_in_its_own_window_stays_there_and_has_no_stop() {
    let mut t = Test::new();
    t.studio.run(ActionId::MixerWindow, false, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    assert!(t.studio.has_window(Place::Mixer));
    t.start_tour();
    let titles = t.titles();
    assert!(
        !titles.contains(&"Balance the tracks".to_owned()),
        "{titles:?}"
    );
    assert!(titles.contains(&"Shape the sound".to_owned()), "{titles:?}");
    assert!(t.studio.has_window(Place::Mixer));
    // Nothing of that window is dimmed, so it works as usual.
    t.start_tour();
    t.studio
        .set_window_size(Place::Mixer, Size::new(600.0, 400.0));
    t.studio.layout(t.size, &mut t.text);
    let mute = t.middle(t.studio.mixer.strip(0).mute);
    t.click_at_point(mute);
    assert!(t.studio.song().tracks().next().unwrap().1.info().muted);
}

#[test]
fn notes_and_sound_in_their_own_windows_stay_there_and_have_no_stops() {
    let mut t = Test::new();
    t.studio.run(ActionId::NotesWindow, false, &mut t.text);
    t.studio.run(ActionId::SoundWindow, false, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    let shown = t.studio.shell().shown_panel();
    t.start_tour();
    let titles = t.titles();
    for gone in [
        "Play it yourself",
        "Write the notes",
        "Set the grid",
        "Shape the sound",
        "Add effects",
    ] {
        assert!(!titles.contains(&gone.to_owned()), "{gone}: {titles:?}");
    }
    assert!(
        titles.contains(&"Balance the tracks".to_owned()),
        "{titles:?}"
    );
    assert!(t.studio.has_window(Place::Notes));
    assert!(t.studio.has_window(Place::Sound));
    // The main window never turned to a section that is elsewhere.
    assert_eq!(t.studio.shell().shown_panel(), shown);
}

#[test]
fn command_and_full_stop_stops_all_sound_at_the_welcome_and_at_a_stop() {
    let folder = Folder::new();
    for welcome in [true, false] {
        let mut t = if welcome { folder.first() } else { Test::new() };
        if !welcome {
            t.start_tour();
            t.next();
        }
        t.studio.run(ActionId::Play, false, &mut t.text);
        assert!(t.studio.is_playing(), "welcome: {welcome}");
        t.shortcut('.');
        assert!(!t.studio.is_playing(), "welcome: {welcome}");
        assert_eq!(t.status(), "All sound stopped.");
        // The card stays as it was.
        assert!(t.card().is_some());
    }
}

#[test]
fn the_list_before_an_export_works_at_the_stop_that_shares_the_song() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 0);
    t.studio.change_info(0, |info| info.muted = true);
    t.studio.refresh();
    t.start_tour();
    t.go_to_stop("Share it");
    let open = |t: &Test| {
        let root = t.studio.tree.root();
        let shell = t.studio.tree.get::<crate::shell::Shell>(root).unwrap();
        shell.is_check_open()
    };
    t.click_on(t.studio.ids.export);
    assert!(open(&t));
    // Escape closes the list, and not the tour.
    t.key(Key::Escape);
    assert!(!open(&t));
    assert_eq!(t.heading(), "Share it");
    t.click_on(t.studio.ids.export);
    let [_, cancel, _] = t.studio.check_window.buttons();
    t.click_on(cancel);
    assert!(!open(&t));
    assert_eq!(t.heading(), "Share it");
}

#[test]
fn recording_can_be_started_where_the_record_button_is_outlined() {
    let mut t = Test::new();
    t.start_tour();
    t.shortcut('r');
    assert!(t.studio.live.is_recording());
}

#[test]
fn starting_the_tour_over_the_welcome_answers_it() {
    let folder = Folder::new();
    let mut t = folder.first();
    assert_eq!(t.heading(), "Welcome to Echea");
    t.studio.run(ActionId::ShowTour, false, &mut t.text);
    drop(t);
    assert!(folder.first().card().is_none());
}

#[test]
fn a_lost_output_can_be_replaced_during_the_tour() {
    let mut t = Test::new();
    t.start_tour();
    let output = t.studio.ids.output;
    // While sound works, the button is outside the outline like any other.
    t.click_on(output);
    assert!(t.studio.tree.popup().is_none());
    t.key(Key::Space);
    t.report(AudioEvent::DeviceLost);
    t.click_on(output);
    assert!(t.studio.tree.popup().is_some());
}

#[test]
fn leaving_part_way_puts_the_window_back() {
    let mut t = Test::new();
    t.start_tour();
    t.go_to_stop("Balance the tracks");
    assert_eq!(t.studio.shell().shown_panel(), MIXER);
    t.click_on(t.studio.ids.guide.close);
    assert_eq!(t.studio.shell().shown_panel(), NOTES);
}

#[test]
fn stops_are_found_again_when_the_window_shrinks() {
    let mut t = Test::new();
    t.start_tour();
    t.set_window(SMALLEST);
    let card = t.card().unwrap();
    assert!(card.chapters.iter().all(|(name, _)| name != "Sounds"));
}

#[test]
fn a_take_can_be_ended_at_a_later_stop() {
    let mut t = Test::new();
    t.start_tour();
    t.shortcut('r');
    t.go_to_stop("Set the speed and key");
    assert!(t.studio.live.is_recording());
    let record = t.middle(t.studio.ids.record);
    t.click_at_point(record);
    assert!(!t.studio.live.is_recording());
    // With no take, the button is outside the outline again.
    t.click_at_point(record);
    assert!(!t.studio.live.is_recording());
}

#[test]
fn another_output_can_be_chosen_when_the_device_will_not_open() {
    let mut t = Test::new();
    t.device.0.borrow_mut().break_it();
    t.start_tour();
    t.key(Key::Space);
    t.studio.update();
    t.click_on(t.studio.ids.output);
    assert!(t.studio.tree.popup().is_some(), "{}", t.status());
}

#[test]
fn the_welcome_card_fits_the_smallest_window() {
    let folder = Folder::new();
    let mut t = folder.first();
    // The smallest window is also what a window at 200% is laid out as.
    t.set_window(SMALLEST);
    for theme in Theme::ALL {
        t.studio.tree.set_theme(theme);
        t.studio.layout(t.size, &mut t.text);
        let card = t.studio.tree.rect(t.studio.ids.guide.card);
        assert!(card.x >= 0.0 && card.y >= 0.0, "{card:?}");
        assert!(card.x + card.w <= SMALLEST.0 && card.y + card.h <= SMALLEST.1);
        for button in [t.studio.ids.guide.next, t.studio.ids.guide.other] {
            let area = t.studio.tree.rect(button);
            assert_eq!(area.intersect(card), area);
        }
    }
}
