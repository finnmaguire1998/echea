//! Shares exported songs as a person would. What the Mac would be asked to do is taken
//! from the studio instead of done.

use std::{fs, time::Instant};

use fq_ui::tree::Key;

use super::{file_tests::Folder, share::Share, tests::Test, *};

/// The places in the menu.
const UPLOAD: usize = 0;
const SEND: usize = 1;
const REVEAL: usize = 2;

/// The app with one note, at the highest tempo so that the tests are quick.
fn start(folder: &Folder) -> Test {
    let mut t = folder.start();
    t.studio
        .apply(Command::SetTempo(Tempo::new(300.0).unwrap()));
    t.click(60, 0);
    t
}

/// Exports to this name, and waits.
fn export(t: &mut Test, folder: &Folder, name: &str) {
    t.export();
    t.export_to(folder.join(name));
    t.finish();
}

impl Test {
    fn shows_share(&mut self) -> bool {
        self.studio.update();
        self.studio.layout(self.size, &mut self.text);
        self.is_visible(self.studio.ids.share)
    }

    fn press_share(&mut self) {
        assert!(self.shows_share(), "no button: {}", self.studio.status());
        self.click_on(self.studio.ids.share);
    }

    fn share_items(&mut self) -> Vec<String> {
        let menu = self
            .studio
            .tree
            .get::<MenuButton>(self.studio.ids.share_menu);
        let menu = menu.expect("this widget is a menu");
        assert!(menu.is_open(), "the menu is not open");
        menu.items()
            .iter()
            .map(|item| item.label().into())
            .collect()
    }

    fn choose_share(&mut self, item: usize) {
        self.studio.layout(self.size, &mut self.text);
        self.key(Key::Home);
        (0..item).for_each(|_| self.key(Key::Down));
        self.key(Key::Enter);
    }

    fn share_asked(&mut self) -> Option<Share> {
        self.studio.take_share()
    }
}

#[test]
fn a_finished_export_has_a_share_button_beside_its_message() {
    let folder = Folder::new();
    let mut t = start(&folder);
    assert!(!t.shows_share());
    export(&mut t, &folder, "Tune.wav");
    assert!(t.status().starts_with("Exported."), "{}", t.status());
    t.press_share();
    assert_eq!(
        t.share_items(),
        ["Upload to SoundCloud…", "Send…", "Show in Finder"]
    );
    let menu = t.studio.tree.get::<MenuButton>(t.studio.ids.share_menu);
    assert!(menu.unwrap().items()[REVEAL].has_line_above());
    assert_eq!(t.share_asked(), None, "nothing is done before a choice");
}

#[test]
fn each_choice_asks_the_mac_for_its_own_thing() {
    let folder = Folder::new();
    let mut t = start(&folder);
    // Spaces, accents and quotation marks.
    let name = "Low tide “café” 'n' \"more\".wav";
    export(&mut t, &folder, name);
    let place = folder.join(name);
    for (item, asked) in [
        (UPLOAD, Share::Upload(place.clone())),
        (SEND, Share::Send(place.clone())),
        (REVEAL, Share::Reveal(place.clone())),
    ] {
        export(&mut t, &folder, name);
        t.press_share();
        t.choose_share(item);
        assert_eq!(t.share_asked(), Some(asked));
        assert_eq!(t.share_asked(), None, "once");
    }
}

#[test]
fn after_upload_the_message_says_what_to_drag() {
    let folder = Folder::new();
    let mut t = start(&folder);
    export(&mut t, &folder, "Low tide.wav");
    t.press_share();
    t.choose_share(UPLOAD);
    t.share_asked().unwrap();
    t.studio.upload_opened(true);
    assert!(!t.shows_share(), "another message took its place");
    assert_eq!(
        t.status(),
        "Drag “Low tide.wav” onto the page to upload it."
    );
}

#[test]
fn a_browser_that_does_not_open_is_said() {
    let folder = Folder::new();
    let mut t = start(&folder);
    export(&mut t, &folder, "Low tide.wav");
    t.press_share();
    t.choose_share(UPLOAD);
    t.share_asked().unwrap();
    t.studio.upload_opened(false);
    assert!(!t.shows_share());
    assert_eq!(
        t.status(),
        "The browser didn't open. You can upload the file at soundcloud.com."
    );
}

#[test]
fn a_file_that_has_gone_is_not_shared() {
    let folder = Folder::new();
    let mut t = start(&folder);
    export(&mut t, &folder, "Low tide.wav");
    fs::remove_file(folder.join("Low tide.wav")).unwrap();
    for item in [UPLOAD, SEND, REVEAL] {
        t.studio.run(ActionId::ShareLast, false, &mut t.text);
        t.choose_share(item);
        assert_eq!(t.share_asked(), None);
        t.studio.update();
        assert_eq!(
            t.status(),
            "“Low tide.wav” is no longer where it was saved. Export it again to share it."
        );
        assert!(!t.shows_share());
    }
}

#[test]
fn share_works_by_keyboard() {
    let folder = Folder::new();
    let mut t = start(&folder);
    export(&mut t, &folder, "Tune.wav");
    assert!(t.shows_share());
    t.focus(t.studio.ids.share);
    t.key(Key::Enter);
    t.studio.layout(t.size, &mut t.text);
    t.key(Key::Down);
    t.key(Key::Down);
    t.key(Key::Enter);
    assert_eq!(t.share_asked(), Some(Share::Send(folder.join("Tune.wav"))));
    assert!(!t.studio.is_playing(), "Enter did nothing else");
}

#[test]
fn escape_closes_the_menu_and_gives_the_button_the_keyboard_back() {
    let folder = Folder::new();
    let mut t = start(&folder);
    export(&mut t, &folder, "Tune.wav");
    t.press_share();
    t.studio.layout(t.size, &mut t.text);
    t.key(Key::Escape);
    assert_eq!(t.share_asked(), None);
    assert_eq!(t.studio.tree.focused(), Some(t.studio.ids.share));
}

#[test]
fn the_file_menu_and_find_offer_the_last_export() {
    let folder = Folder::new();
    let mut t = start(&folder);
    assert!(t.studio.refusal(ActionId::ShareLast).is_some());
    export(&mut t, &folder, "Tune.wav");
    assert!(t.studio.refusal(ActionId::ShareLast).is_none());
    // The button and its message have gone.
    t.studio.exported.as_mut().unwrap().1 = Instant::now();
    assert!(!t.shows_share());
    t.choose_menu(ActionId::ShareLast);
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.share_items().len(), 3);
    t.choose_share(REVEAL);
    assert_eq!(
        t.share_asked(),
        Some(Share::Reveal(folder.join("Tune.wav")))
    );
    assert!(t.choose_in_box(ActionId::ShareLast));
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.share_items().len(), 3);
}

#[test]
fn only_a_finished_export_can_be_shared() {
    let folder = Folder::new();
    let mut t = start(&folder);
    export(&mut t, &folder, "First.wav");
    // Cancelled.
    t.export();
    t.export_to(folder.join("Second.wav"));
    t.export();
    t.finish();
    assert!(!t.shows_share());
    // Failed.
    let song = t.studio.song().clone();
    let sounds = fq_compiler::Sounds::default();
    let failed = Export::start(song, sounds, folder.join("Gone/Third.wav"));
    t.studio.export = Some(failed.unwrap());
    t.finish();
    t.press("could not be exported", "OK");
    assert!(!t.shows_share());
    t.studio.run(ActionId::ShareLast, false, &mut t.text);
    t.choose_share(REVEAL);
    assert_eq!(
        t.share_asked(),
        Some(Share::Reveal(folder.join("First.wav")))
    );
}

#[test]
fn a_silent_export_is_not_one_to_share() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.studio.run(ActionId::MuteTrack, false, &mut t.text);
    t.export_anyway();
    t.export_to(folder.join("Tune.wav"));
    t.finish();
    t.press("nothing to export", "OK");
    assert!(!t.shows_share());
    assert!(t.studio.refusal(ActionId::ShareLast).is_some());
}

#[test]
fn the_button_fits_the_smallest_window() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.studio.set_window_buttons(crate::WINDOW_BUTTONS);
    t.size = Size::new(640.0, 420.0);
    t.studio.layout(t.size, &mut t.text);
    export(&mut t, &folder, "Tune.wav");
    assert!(t.shows_share());
    let button = t.studio.tree.rect(t.studio.ids.share);
    assert!(button.x + button.w <= 640.0, "{button:?}");
}

#[test]
fn the_song_keeps_playing_while_the_menu_is_open() {
    let folder = Folder::new();
    let mut t = start(&folder);
    export(&mut t, &folder, "Tune.wav");
    t.key(Key::Space);
    assert!(t.studio.is_playing());
    t.press_share();
    t.studio.update();
    assert!(t.studio.is_playing());
    t.studio.layout(t.size, &mut t.text);
    t.choose_share(SEND);
    assert!(t.studio.is_playing());
}

#[test]
fn what_share_says_fits_the_smallest_window() {
    // Narrow letters, then the widest there are, in the shapes that names come in.
    for name in [
        "A very long name of a song, second take.wav",
        "KICK_HARD_PUNCHY_SUB_LAYER_FINAL_02.wav",
        "Warm Rhodes chord progression in Dm 90.wav",
        "WWWWWWWWWWWWWWWWWWWWWWWWWWWWWW.wav",
        "mmmmmmmmmmmmmmmmmmmmmmmmmmmmmm.wav",
        "夜明けの海と静かな街の歌、二回目の録音、最後の版.wav",
    ] {
        what_is_said_of_it_fits(name);
    }
}

fn what_is_said_of_it_fits(name: &str) {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.resize(crate::SMALLEST_WINDOW);
    export(&mut t, &folder, name);
    assert!(t.shows_share());
    let beside = t.studio.tree.rect(t.studio.ids.status).w;
    let level = Level {
        loudness: -23.5,
        peak: 12.5,
    };
    let loudness = exported_text(Duration::from_secs(1_200), Some(level));
    let silent = dropping::silent_examples(name);
    // Without a button.
    t.studio.upload_opened(false);
    t.studio.update();
    t.studio.layout(t.size, &mut t.text);
    let alone = t.studio.tree.rect(t.studio.ids.status).w;
    let mut after = vec![t.studio.status().to_owned()];
    fs::remove_file(folder.join(name)).unwrap();
    t.studio.run(ActionId::ShareLast, false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    t.choose_share(REVEAL);
    t.studio.update();
    after.push(t.studio.status().to_owned());
    t.studio.sharing_uploads_for_test(name);
    t.studio.upload_opened(true);
    t.studio.update();
    after.push(t.studio.status().to_owned());
    // Text is measured in the system's own font, which is a little wider on a Mac than where
    // these tests also run, so leave that much spare. The loudness line is within it, and has
    // been seen to fit on a Mac.
    let spare = 12.0;
    for (messages, room) in [
        (vec![loudness], beside),
        (silent.to_vec(), beside - spare),
        (after, alone - spare),
    ] {
        for message in messages {
            let width = t
                .text
                .layout(&message, fq_ui::look::SMALL_TEXT, None)
                .width();
            assert!(width <= room, "{width} > {room}: {message}");
        }
    }
}

#[test]
fn from_the_mixers_window_the_menu_brings_the_main_one_forward() {
    let mut t = Test::new();
    t.show_mixer();
    t.click_on(t.studio.ids.own_window);
    assert_eq!(t.studio.take_to_front(), Some(Place::Mixer));
    t.studio.set_front(Place::Mixer, &mut t.text);
    t.studio.offer_share("Exported.");
    t.studio.run(ActionId::ShareLast, false, &mut t.text);
    assert_eq!(t.studio.take_to_front(), Some(Place::Main));
}
