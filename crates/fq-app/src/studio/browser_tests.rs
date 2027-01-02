//! Uses the Files tab as a person would, with real folders of real files.

use std::{
    fs,
    path::{Path, PathBuf},
    thread,
};

use fq_devices::sampler;
use fq_model::Track;
use fq_ui::tree::{Key, Modifiers};

use super::{
    drop_tests::{kick, write},
    file_tests::Folder,
    tests::Test,
    *,
};
use crate::{
    file_browser::{Chosen, NO_FOLDERS, Part},
    file_scan::Row,
    files::{Reply, Request},
    instruments::{FILES_TAB, INSTRUMENTS_TAB},
};
use fq_gfx::{Primitive, Scene};

pub(super) const WIDE: (f32, f32) = (1280.0, 800.0);

/// A data folder and a folder of sounds.
pub(super) struct Sounds(pub(super) Folder);

impl Sounds {
    pub(super) fn new() -> Self {
        let folder = Folder::new();
        for name in [
            "Samples/Kicks/Kick 2.wav",
            "Samples/Kicks/Kick 10.wav",
            "Samples/Dusty drums/snare.wav",
            "Samples/loop.wav",
        ] {
            let path = folder.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            write(&path, &kick());
        }
        Self(folder)
    }

    pub(super) fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    /// The app, with the Files tab open and no folders.
    pub(super) fn open(&self) -> Test {
        let mut t = self.0.start();
        t.resize(WIDE);
        t.click_tab(FILES_TAB);
        t
    }

    /// The app with the folder added, and it and the one of kicks open.
    pub(super) fn with_folder(&self) -> Test {
        let mut t = self.open();
        t.add_folder(&self.path("Samples"));
        t
    }
}

impl Test {
    pub(super) fn click_point(&mut self, point: [f32; 2]) {
        self.drag(point, point);
    }

    /// Has the panel show this, as the rail does.
    pub(super) fn click_tab(&mut self, tab: usize) {
        if self.studio.instruments.tab(&self.studio.tree) != tab {
            self.click_on(self.studio.rail.button(tab));
        }
        assert_eq!(self.studio.instruments.tab(&self.studio.tree), tab);
    }

    /// How many the instruments and the files found.
    fn counts(&self) -> [Option<usize>; 2] {
        self.studio.instruments.counts(&self.studio.tree)
    }

    /// Lets the studio follow until everything that was asked is shown.
    pub(super) fn wait_for_files(&mut self) {
        let started = Instant::now();
        while self.studio.is_looking() {
            assert!(started.elapsed().as_secs() < 60, "it never ends");
            thread::sleep(Duration::from_millis(1));
            self.studio.update();
        }
        self.studio.layout(self.size, &mut self.text);
    }

    fn answer_folder(&mut self, folder: &Path) {
        assert_eq!(self.studio.next_request(), Some(Request::ChooseSoundFolder));
        let reply = Reply::Path(Some(folder.to_owned()));
        self.studio.reply(reply, &mut self.text);
        self.studio.layout(self.size, &mut self.text);
        self.wait_for_files();
    }

    pub(super) fn add_folder(&mut self, folder: &Path) {
        if self.studio.listed().shows().has_folders {
            let last = self.studio.listed().shows().count() - 1;
            self.click_row(last);
        } else {
            self.click_on(self.studio.instruments.add_folder());
        }
        self.answer_folder(folder);
    }

    /// Each row as words: "> " or "v " for a folder, and two spaces for each level.
    pub(super) fn rows(&self) -> Vec<String> {
        let rows = &self.studio.listed().shows().rows;
        rows.iter()
            .map(|row| match row {
                Row::Folder {
                    name, depth, open, ..
                } => {
                    let arrow = if *open { "v" } else { ">" };
                    format!("{}{arrow} {name}", "  ".repeat((*depth).into()))
                }
                Row::File { file, depth } => {
                    format!("{}{}", "  ".repeat((*depth).into()), file.name())
                }
                Row::Found(file) => format!("{} in {}", file.name(), file.folders()),
            })
            .collect()
    }

    pub(super) fn place(&self, name: &str) -> usize {
        let rows = self.rows();
        let place = rows.iter().position(|row| {
            let row = row.trim_start_matches([' ', '>', 'v']);
            row == name || row.starts_with(&format!("{name} in "))
        });
        place.unwrap_or_else(|| panic!("{name} is not in {rows:?}"))
    }

    pub(super) fn file_row_point(&self, place: usize, add: bool) -> [f32; 2] {
        let id = self.studio.instruments.files();
        let area = self.studio.tree.rect(id);
        let part = if add { Part::Add } else { Part::Name };
        let [x, y] = self.studio.listed().point_of(place, part, area.w);
        [area.x + x, area.y + y]
    }

    pub(super) fn click_row(&mut self, place: usize) {
        let point = self.file_row_point(place, false);
        self.click_point(point);
        self.wait_for_files();
    }

    pub(super) fn click_name(&mut self, name: &str) {
        self.click_row(self.place(name));
    }

    /// "Play it with notes", from the menu of a file.
    fn play_by_notes(&mut self, name: &str) {
        self.click_name(name);
        self.send(Event::KeyDown {
            key: Key::Enter,
            modifiers: Modifiers {
                shift: true,
                ..Modifiers::default()
            },
            repeat: false,
        });
        for key in [Key::Down, Key::Down, Key::Enter] {
            self.press_key_and_wait(key);
        }
        self.wait_for_sounds();
    }

    fn double_click_name(&mut self, name: &str) {
        let point = self.file_row_point(self.place(name), false);
        self.click_point(point);
        self.send(Event::PointerDown {
            point,
            clicks: 2,
            modifiers: Modifiers::default(),
        });
        self.send(Event::PointerUp { point });
        self.wait_for_files();
    }

    fn open_folders(&mut self) {
        self.click_name("Kicks");
    }

    pub(super) fn search_files(&mut self, typed: &str) {
        self.click_on(self.studio.instruments.field());
        self.shortcut('a');
        self.type_text(typed);
        self.wait_for_files();
    }

    pub(super) fn press_key_and_wait(&mut self, key: Key) {
        self.key(key);
        self.wait_for_files();
    }

    pub(super) fn chosen_name(&mut self) -> Option<String> {
        match self.studio.chosen_in_files()? {
            Chosen::Row(path) => Some(path.file_name()?.to_string_lossy().into_owned()),
            Chosen::AddFolder => Some("Add folder".into()),
        }
    }

    fn footer(&self) -> String {
        self.studio.instruments.files_words_now(&self.studio.tree)[0].clone()
    }

    fn track_count(&self) -> usize {
        self.studio.song().tracks().count()
    }

    fn kind_of_chosen(&self) -> &str {
        let track = self.studio.song().track(self.studio.tracks.chosen);
        track.unwrap().kind()
    }

    pub(super) fn name_of_chosen(&self) -> &str {
        let track = self.studio.song().track(self.studio.tracks.chosen);
        &track.unwrap().info().name
    }
}

#[test]
fn back_and_forward_go_through_the_folders_and_searches_that_were_open() {
    let sounds = Sounds::new();
    let mut t = sounds.with_folder();
    let [back, forward] = t.studio.instruments.trail();
    let shut = t.rows();
    let drums = t.place("Kicks");
    t.click_row(drums);
    t.wait_for_files();
    let open = t.rows();
    assert!(open.len() > shut.len());
    t.search_files("kick");

    t.click_on(back);
    t.wait_for_files();
    assert_eq!(t.studio.instruments.typed(&t.studio.tree), "");
    assert_eq!(t.rows(), open);
    t.click_on(back);
    t.wait_for_files();
    assert_eq!(t.rows(), shut);

    t.click_on(forward);
    t.wait_for_files();
    assert_eq!(t.rows(), open);
    t.click_on(forward);
    t.wait_for_files();
    assert_eq!(t.studio.instruments.typed(&t.studio.tree), "kick");
}

#[test]
fn with_no_folders_it_says_what_to_do_and_has_a_button() {
    let sounds = Sounds::new();
    let mut t = sounds.open();
    assert!(t.rows().is_empty());
    assert!(t.is_visible(t.studio.instruments.add_folder()));
    assert!(!NO_FOLDERS.is_empty());
    t.click_on(t.studio.instruments.add_folder());
    t.answer_folder(&sounds.path("Samples"));
    assert!(!t.is_visible(t.studio.instruments.add_folder()));
}

#[test]
fn an_added_folder_is_open_with_folders_before_files_in_order() {
    let sounds = Sounds::new();
    let mut t = sounds.with_folder();
    assert_eq!(
        t.rows(),
        ["v Samples", "  > Dusty drums", "  > Kicks", "  loop.wav"]
    );
    t.click_name("Kicks");
    assert_eq!(
        t.rows()[2..],
        [
            "  v Kicks",
            "    Kick 2.wav",
            "    Kick 10.wav",
            "  loop.wav"
        ]
    );
    t.click_name("Kicks");
    assert_eq!(t.rows()[2], "  > Kicks");
}

#[test]
fn the_arrows_choose_open_and_close() {
    let sounds = Sounds::new();
    let mut t = sounds.with_folder();
    t.click_name("Dusty drums");
    t.click_name("Dusty drums");
    t.press_key_and_wait(Key::Down);
    assert_eq!(t.chosen_name().as_deref(), Some("Kicks"));
    t.press_key_and_wait(Key::Right);
    assert_eq!(t.rows()[2], "  v Kicks");
    t.press_key_and_wait(Key::Down);
    assert_eq!(t.chosen_name().as_deref(), Some("Kick 2.wav"));
    // Left goes to the folder, and then closes it.
    t.press_key_and_wait(Key::Left);
    assert_eq!(t.chosen_name().as_deref(), Some("Kicks"));
    t.press_key_and_wait(Key::Left);
    assert_eq!(t.rows()[2], "  > Kicks");
    t.press_key_and_wait(Key::Up);
    assert_eq!(t.chosen_name().as_deref(), Some("Dusty drums"));
    assert_eq!(t.track_count(), 1, "choosing changes nothing");
    assert!(!t.studio.history.can_undo());
}

#[test]
fn return_and_a_double_click_do_what_the_bottom_says_as_one_step() {
    let sounds = Sounds::new();
    let mut t = sounds.with_folder();
    t.open_folders();
    t.click_name("Kick 2.wav");
    assert_eq!(t.track_count(), 1);
    assert_eq!(t.footer(), "Return: New track: “Kick 2” at bar 1");
    t.press_key_and_wait(Key::Enter);
    t.wait_for_sounds();
    assert_eq!(t.track_count(), 2);
    assert_eq!(t.kind_of_chosen(), Track::SOUND);
    assert_eq!(t.footer(), "Return: “Kick 2” on Kick 2 at bar 1");
    assert!(t.undo());
    assert_eq!(t.track_count(), 1);
    t.play_by_notes("Kick 2.wav");
    assert_eq!(t.track_count(), 2);
    assert_eq!(t.kind_of_chosen(), sampler::ID);
    // The new track is chosen, and is a sampler.
    assert_eq!(t.footer(), "Return: Replace the sound of “Kick 2”");
    t.double_click_name("Kick 10.wav");
    t.wait_for_sounds();
    assert_eq!(t.track_count(), 2);
    let track = t.studio.song().track(t.studio.tracks.chosen).unwrap();
    assert_eq!(track.zone().unwrap().sound.name, "Kick 10.wav");
    assert!(t.undo());
    let track = t.studio.song().track(t.studio.tracks.chosen).unwrap();
    assert_eq!(track.zone().unwrap().sound.name, "Kick 2.wav");
    assert!(t.undo());
    assert_eq!(t.track_count(), 1);
    assert!(!t.undo(), "adding the folder was no step");
}

#[test]
fn plus_adds_a_track_even_beside_a_sampler() {
    let sounds = Sounds::new();
    let mut t = sounds.with_folder();
    t.play_by_notes("loop.wav");
    assert_eq!(t.track_count(), 2);
    let point = t.file_row_point(t.place("loop.wav"), true);
    t.move_to(point);
    t.click_point(point);
    t.wait_for_sounds();
    assert_eq!(t.track_count(), 3);
    assert!(t.undo());
    assert_eq!(t.track_count(), 2);
}

#[test]
fn on_a_sound_track_put_in_the_song_uses_it_and_plus_makes_another() {
    let sounds = Sounds::new();
    let mut t = sounds.with_folder();
    t.click_name("loop.wav");
    t.press_key_and_wait(Key::Enter);
    t.wait_for_sounds();
    assert_eq!(t.track_count(), 2);
    let later = t.studio.tracks.list.timeline().cursor() + fq_time::bar_start(8);
    t.studio.move_cursor(later);
    // "Put in the song", the first item of the menu of a file.
    t.click_name("loop.wav");
    t.send(Event::KeyDown {
        key: Key::Enter,
        modifiers: Modifiers {
            shift: true,
            ..Modifiers::default()
        },
        repeat: false,
    });
    for key in [Key::Down, Key::Enter] {
        t.press_key_and_wait(key);
    }
    t.wait_for_sounds();
    assert_eq!(t.track_count(), 2, "it went on the chosen sound track");
    let point = t.file_row_point(t.place("loop.wav"), true);
    t.move_to(point);
    t.click_point(point);
    t.wait_for_sounds();
    assert_eq!(t.track_count(), 3);
    assert_eq!(t.kind_of_chosen(), Track::SOUND);
}

#[test]
fn a_file_is_dragged_onto_the_song_with_the_words_of_a_drop() {
    let sounds = Sounds::new();
    let mut t = sounds.with_folder();
    let from = t.file_row_point(t.place("loop.wav"), false);
    let list = &t.studio.tracks.list;
    let below = list.landing_area(&t.studio.tree, crate::track_list::Landing::New);
    // The track names, where notes play it.
    let to = [below.x + 40.0, below.y + below.h / 2.0];
    t.down(from);
    t.move_to(to);
    let sign = t.studio.sign().expect("it says what would happen");
    assert_eq!(sign.label, "New track: play “loop” as notes");
    // Back over the panel, nothing would happen.
    t.move_to(from);
    assert!(t.studio.sign().is_none());
    t.move_to(to);
    t.send(Event::PointerUp { point: to });
    t.wait_for_sounds();
    assert_eq!(t.track_count(), 2);
    assert_eq!(t.name_of_chosen(), "loop");
    assert!(t.studio.sign().is_none());
    assert!(t.undo());
    assert!(!t.undo());
}

#[test]
fn a_file_is_dragged_from_the_list_onto_the_timeline() {
    let sounds = Sounds::new();
    let mut t = sounds.with_folder();
    let from = t.file_row_point(t.place("loop.wav"), false);
    let list = &t.studio.tracks.list;
    let below = list.landing_area(&t.studio.tree, crate::track_list::Landing::New);
    let to = [below.x + 400.0, below.y + below.h / 2.0];
    t.down(from);
    t.move_to(to);
    let label = t
        .studio
        .sign()
        .expect("it says what would happen")
        .label
        .clone();
    assert!(label.starts_with("New track: “loop” at bar "), "{label}");
    t.send(Event::PointerUp { point: to });
    t.wait_for_sounds();
    assert_eq!(t.kind_of_chosen(), Track::SOUND);
    assert!(t.undo());
    assert!(!t.undo());
}

#[test]
fn a_right_click_on_a_file_offers_both_ways_to_use_it() {
    let sounds = Sounds::new();
    let mut t = sounds.with_folder();
    let point = t.file_row_point(t.place("loop.wav"), false);
    t.secondary(point);
    for key in [Key::Down, Key::Down, Key::Enter] {
        t.press_key_and_wait(key);
    }
    t.wait_for_sounds();
    assert_eq!(t.track_count(), 2);
    assert_ne!(t.kind_of_chosen(), Track::SOUND);
}

#[test]
fn escape_gives_up_a_drag() {
    let sounds = Sounds::new();
    let mut t = sounds.with_folder();
    let from = t.file_row_point(t.place("loop.wav"), false);
    let list = &t.studio.tracks.list;
    let below = list.landing_area(&t.studio.tree, crate::track_list::Landing::New);
    let to = [below.x + 400.0, below.y + below.h / 2.0];
    t.down(from);
    t.move_to(to);
    t.key(Key::Escape);
    assert!(t.studio.sign().is_none());
    t.send(Event::PointerUp { point: to });
    t.wait_for_sounds();
    assert_eq!(t.track_count(), 1);
}

#[test]
fn typing_lists_the_files_alone_and_counts_both_tabs() {
    let sounds = Sounds::new();
    let mut t = sounds.with_folder();
    t.search_files("kick samples");
    assert_eq!(
        t.rows(),
        [
            "Kick 2.wav in Samples / Kicks",
            "Kick 10.wav in Samples / Kicks"
        ]
    );
    assert_eq!(t.counts(), [Some(0), Some(2)]);
    // The words stay with the other tab.
    t.click_tab(INSTRUMENTS_TAB);
    assert_eq!(t.studio.instruments.typed(&t.studio.tree), "kick samples");
    t.click_tab(FILES_TAB);
    assert_eq!(t.rows().len(), 2);
    t.search_files("xyz");
    assert!(t.rows().is_empty());
    assert!(!t.is_visible(t.studio.instruments.add_folder()));
}

#[test]
fn down_goes_to_the_first_result_and_escape_clears_and_then_leaves() {
    let sounds = Sounds::new();
    let mut t = sounds.with_folder();
    t.search_files("kick");
    t.press_key_and_wait(Key::Down);
    assert_eq!(t.focused(), Some(t.studio.instruments.files()));
    assert_eq!(t.chosen_name().as_deref(), Some("Kick 2.wav"));
    t.click_on(t.studio.instruments.field());
    t.press_key_and_wait(Key::Escape);
    assert_eq!(t.studio.instruments.typed(&t.studio.tree), "");
    assert_eq!(t.rows()[0], "v Samples");
    assert_eq!(t.focused(), Some(t.studio.instruments.field()));
    t.press_key_and_wait(Key::Escape);
    assert_ne!(t.focused(), Some(t.studio.instruments.field()));
}

#[test]
fn command_f_opens_the_panel_and_selects_the_words() {
    let sounds = Sounds::new();
    let mut t = sounds.with_folder();
    t.search_files("kick");
    t.studio.run(ActionId::Instruments, false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    assert!(t.shortcut('f'));
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.focused(), Some(t.studio.instruments.field()));
    t.type_text("loop");
    assert_eq!(t.studio.instruments.typed(&t.studio.tree), "loop");
}

#[test]
fn letters_play_notes_while_the_list_has_the_keyboard() {
    let sounds = Sounds::new();
    let mut t = sounds.with_folder();
    t.click_name("loop.wav");
    assert!(!t.studio.tree.takes_text());
}

#[test]
fn the_other_button_looks_again_or_removes_the_folder_and_never_the_files() {
    let sounds = Sounds::new();
    let mut t = sounds.with_folder();
    write(&sounds.path("Samples/new.wav"), &kick());
    let menu_of = |t: &mut Test| {
        let point = t.file_row_point(t.place("Samples"), false);
        t.send(Event::SecondaryDown {
            point,
            modifiers: Modifiers::default(),
        });
        assert_eq!(t.focused(), Some(t.studio.instruments.menu()));
    };
    menu_of(&mut t);
    t.press_key_and_wait(Key::Down);
    t.press_key_and_wait(Key::Enter);
    assert_eq!(t.rows().last().unwrap(), "  new.wav");
    assert_eq!(t.focused(), Some(t.studio.instruments.files()));
    menu_of(&mut t);
    t.press_key_and_wait(Key::Escape);
    assert!(t.studio.tree.popup().is_none());
    menu_of(&mut t);
    let (_, popup) = t.studio.tree.popup().expect("the menu is open");
    t.click_point([popup.x + 30.0, popup.y + popup.h - 14.0]);
    t.wait_for_files();
    assert!(t.rows().is_empty());
    assert!(sounds.path("Samples/new.wav").is_file());
    assert!(t.is_visible(t.studio.instruments.add_folder()));
}

#[test]
fn folders_inside_each_other_are_listed_once() {
    let sounds = Sounds::new();
    let mut t = sounds.open();
    t.add_folder(&sounds.path("Samples/Kicks"));
    t.add_folder(&sounds.path("Samples"));
    assert_eq!(t.rows()[0], "v Samples");
    assert_eq!(
        t.rows().iter().filter(|row| !row.starts_with(' ')).count(),
        1
    );
    t.add_folder(&sounds.path("Samples/Kicks"));
    assert_eq!(t.status(), "“Kicks” is already in “Samples”.");
}

#[test]
fn a_press_and_a_drag_go_on_while_new_rows_arrive() {
    let sounds = Sounds::new();
    let mut t = sounds.with_folder();
    let again = |t: &mut Test, new: &str| {
        write(&sounds.path(new), &kick());
        t.studio.look_again_for_test(sounds.path("Samples"));
        t.wait_for_files();
    };
    // A click: the row moves down before the button is let go.
    t.down(t.file_row_point(t.place("loop.wav"), false));
    again(&mut t, "Samples/a.wav");
    let point = t.file_row_point(t.place("loop.wav"), false);
    t.send(Event::PointerUp { point });
    let chosen = t
        .studio
        .listed()
        .chosen_file()
        .map(|file| file.name().to_string());
    assert_eq!(chosen.as_deref(), Some("loop.wav"));
    // A drag.
    t.down(point);
    let list = &t.studio.tracks.list;
    let below = list.landing_area(&t.studio.tree, crate::track_list::Landing::New);
    let to = [below.x + 400.0, below.y + below.h / 2.0];
    t.move_to(to);
    again(&mut t, "Samples/b.wav");
    t.send(Event::PointerUp { point: to });
    t.wait_for_sounds();
    assert_eq!(t.track_count(), 2);
    assert_eq!(t.name_of_chosen(), "loop");
    assert!(t.studio.sign().is_none());
}

#[test]
fn no_words_of_the_files_tab_leave_the_panel() {
    let sounds = Sounds::new();
    let long = "a very long name of a sound that goes on and on and on and on.wav";
    write(&sounds.path("Samples").join(long), &kick());
    let mut t = sounds.with_folder();
    t.studio
        .shell()
        .set_instruments_width(crate::instruments::LEAST_WIDTH);
    t.studio.layout(t.size, &mut t.text);
    if !t.rows().iter().any(|row| row.contains("loop")) {
        t.click_name("Samples");
    }
    assert!(
        t.rows().iter().any(|row| row.contains(long)),
        "{:?}",
        t.rows()
    );
    for typed in ["", "very"] {
        if !typed.is_empty() {
            t.search_files(typed);
        }
        t.click_name(long);
        let panel = t.studio.tree.rect(t.studio.instruments.files());
        let mut scene = Scene::default();
        let mut words = 0;
        t.studio.tree.paint(&mut scene);
        for (item, _) in scene.items() {
            if let Primitive::Text { layout, origin, .. } = item
                && origin[0] >= panel.x
                && origin[0] < panel.x + panel.w
                && origin[1] >= panel.y
                // Below this is the line across the window, not the panel.
                && origin[1] < t.size.h - 30.0
            {
                let right = origin[0] + layout.width();
                words += 1;
                assert!(
                    right <= panel.x + panel.w + 0.5,
                    "{right} {panel:?} {typed}"
                );
            }
        }
        assert!(words >= 3, "{words} {typed}");
    }
}

#[test]
fn folders_are_there_the_next_time_and_so_is_the_tab() {
    let sounds = Sounds::new();
    let t = sounds.with_folder();
    drop(t);
    let mut t = sounds.0.launch();
    t.resize(WIDE);
    t.wait_for_files();
    assert_eq!(t.studio.instruments.tab(&t.studio.tree), FILES_TAB);
    assert_eq!(t.rows(), ["> Samples"]);
    t.click_name("Samples");
    assert_eq!(t.rows().len(), 4);
}

#[test]
fn a_folder_that_is_not_there_is_faint_and_says_why() {
    let sounds = Sounds::new();
    let mut t = sounds.with_folder();
    drop(t);
    fs::rename(sounds.path("Samples"), sounds.path("Away")).unwrap();
    t = sounds.0.launch();
    t.resize(WIDE);
    t.wait_for_files();
    assert_eq!(t.rows(), ["> Samples"]);
    let shows = t.studio.listed().shows();
    let lost: Vec<_> = shows.lost.values().copied().collect();
    assert_eq!(lost, [crate::file_scan::Lost::NotConnected]);
    let row = shows.rows[0].clone();
    assert!(t.studio.listed().is_faint(&row));
    // It comes back.
    fs::rename(sounds.path("Away"), sounds.path("Samples")).unwrap();
    t.studio.look_again_for_test(sounds.path("Samples"));
    t.wait_for_files();
    assert!(t.studio.listed().shows().lost.is_empty());
    assert!(!t.studio.listed().is_faint(&row));
}

#[test]
fn a_file_that_has_gone_says_so_and_leaves_the_list() {
    let sounds = Sounds::new();
    let mut t = sounds.with_folder();
    t.click_name("loop.wav");
    fs::remove_file(sounds.path("Samples/loop.wav")).unwrap();
    t.press_key_and_wait(Key::Enter);
    assert_eq!(t.status(), "“loop.wav” is no longer there.");
    assert!(!t.rows().contains(&"  loop.wav".to_owned()));
    assert_eq!(t.track_count(), 1);
}

#[test]
fn a_file_that_cannot_be_read_turns_faint_until_the_folder_is_looked_at_again() {
    let sounds = Sounds::new();
    fs::write(sounds.path("Samples/broken.wav"), "not a sound").unwrap();
    let mut t = sounds.with_folder();
    t.click_name("broken.wav");
    t.press_key_and_wait(Key::Enter);
    t.wait_for_sounds();
    t.wait_for_files();
    assert!(t.status().starts_with("“broken.wav”: "), "{}", t.status());
    assert_eq!(t.studio.listed().shows().failed.len(), 1);
    assert_eq!(t.track_count(), 1);
    let folder = sounds.path("Samples");
    t.studio.look_again_for_test(folder);
    t.wait_for_files();
    assert!(t.studio.listed().shows().failed.is_empty());
}

#[test]
fn the_chosen_row_and_the_one_at_the_top_stay_while_files_are_added() {
    let sounds = Sounds::new();
    let many = sounds.path("Many");
    fs::create_dir_all(&many).unwrap();
    for i in 0..200 {
        fs::write(many.join(format!("b{i}.wav")), "").unwrap();
    }
    let mut t = sounds.open();
    t.add_folder(&many);
    t.press_key_and_wait(Key::Tab);
    for _ in 0..3 {
        t.send(Event::Scroll {
            point: t.file_row_point(1, false),
            delta: [0.0, 800.0],
        });
    }
    let shows = |t: &Test| {
        let id = t.studio.instruments.files_scroll();
        let area = t.studio.tree.rect(id);
        let place = ((area.y - t.studio.tree.rect(t.studio.instruments.files()).y) / 28.0).ceil();
        (t.rows()[place as usize].clone(), t.studio.tree.rect(id).h)
    };
    let top = shows(&t);
    // It measures only the rows in view.
    assert!(t.studio.listed().measured_count() < 60);
    for i in 0..50 {
        fs::write(many.join(format!("a{i}.wav")), "").unwrap();
    }
    let folder = many.clone();
    t.studio.look_again_for_test(folder);
    t.wait_for_files();
    assert_eq!(t.rows().len(), 251);
    assert_eq!(shows(&t).0, top.0);
}

#[test]
fn an_empty_list_says_why() {
    let sounds = Sounds::new();
    let mut t = sounds.open();
    assert_eq!(t.studio.listed().empty_words(), NO_FOLDERS);
    t.search_files("kick");
    assert_eq!(t.counts()[1], Some(0));
    t.key(Key::Escape);
    t.wait_for_files();
    t.add_folder(&sounds.path("Samples"));
    t.search_files("xyz");
    assert_eq!(t.studio.listed().empty_words(), "Nothing called “xyz”.");
}

#[test]
fn a_folder_that_cannot_be_looked_through_says_which_way() {
    use crate::{file_browser::why, file_scan::Lost};
    assert_eq!(why(Lost::NotConnected), "Not connected");
    assert_eq!(why(Lost::NoAccess), "No access");
}

#[test]
fn for_every_kind_of_track_the_words_at_the_bottom_match_what_return_does() {
    for kind in [None, Some(fq_devices::drum_kit::ID), Some(sampler::ID)] {
        let sounds = Sounds::new();
        let mut t = sounds.with_folder();
        if let Some(kind) = kind.filter(|kind| *kind != sampler::ID) {
            t.studio.run(ActionId::AddTrack(kind), false, &mut t.text);
        }
        if kind == Some(sampler::ID) {
            t.play_by_notes("loop.wav");
        }
        t.click_name("Kicks");
        t.click_name("Kick 2.wav");
        let before = t.track_count();
        let pads = |t: &Test| {
            let track = t.studio.song().track(t.studio.tracks.chosen).unwrap();
            track.pads().count()
        };
        let pads_before = pads(&t);
        let said = t.footer();
        t.press_key_and_wait(Key::Enter);
        t.wait_for_sounds();
        if said.starts_with("Return: Replace") {
            assert_eq!(kind, Some(sampler::ID));
            assert_eq!(t.track_count(), before);
        } else if kind == Some(fq_devices::drum_kit::ID) {
            assert_eq!(said, "Return: New pad: “Kick 2”");
            assert_eq!((t.track_count(), pads(&t)), (before, pads_before + 1));
        } else {
            assert_eq!(said, "Return: New track: “Kick 2” at bar 1");
            assert_eq!(t.track_count(), before + 1);
        }
    }
}

#[test]
fn a_file_is_dragged_onto_the_sound_tab_to_replace_a_sampler_s_sound() {
    let sounds = Sounds::new();
    let mut t = sounds.with_folder();
    t.play_by_notes("loop.wav");
    t.click_name("Kicks");
    let from = t.file_row_point(t.place("Kick 2.wav"), false);
    let area = t.studio.tree.rect(t.studio.ids.sound.id);
    let to = [area.x + area.w / 2.0, area.y + area.h / 2.0];
    t.down(from);
    t.move_to(to);
    let label = &t.studio.sign().expect("it says what would happen").label;
    assert_eq!(label, "Replace the sound of “loop”");
    t.send(Event::PointerUp { point: to });
    t.wait_for_sounds();
    assert_eq!(t.track_count(), 2);
    let track = t.studio.song().track(t.studio.tracks.chosen).unwrap();
    assert_eq!(track.zone().unwrap().sound.name, "Kick 2.wav");
}

#[test]
fn a_file_is_dragged_onto_a_pad_to_replace_its_sound() {
    let sounds = Sounds::new();
    let mut t = sounds.with_folder();
    let kit = fq_devices::drum_kit::ID;
    t.studio.run(ActionId::AddTrack(kit), false, &mut t.text);
    t.show_sound_tab();
    t.click_name("Kicks");
    let from = t.file_row_point(t.place("Kick 2.wav"), false);
    let panel = &t.studio.sound_panel;
    let pad = (0..panel.board.pads.len()).find(|place| panel.pad_note(*place) == 36);
    let area = t.studio.tree.rect(panel.board.pads[pad.unwrap()]);
    let to = [area.x + area.w / 2.0, area.y + area.h / 2.0];
    let before = t.track_count();
    t.down(from);
    t.move_to(to);
    let label = &t.studio.sign().expect("it says what would happen").label;
    assert_eq!(label, "Replace “Kick”");
    t.send(Event::PointerUp { point: to });
    t.wait_for_sounds();
    assert_eq!(t.track_count(), before);
    let track = t.studio.song().track(t.studio.tracks.chosen).unwrap();
    let (_, pad) = track.pads().find(|(_, pad)| pad.info().note == 36).unwrap();
    assert_eq!(pad.zone().unwrap().sound.name, "Kick 2.wav");
}

#[test]
fn a_long_name_is_cut_in_its_middle_and_shows_in_full_on_hover() {
    let sounds = Sounds::new();
    let long = "Dusty kick layered twice and resampled from the old tape_04.wav";
    write(&sounds.path("Samples").join(long), &kick());
    let mut t = sounds.with_folder();
    let place = t.place(long);
    assert!(t.studio.listed().cut(place));
    let point = t.file_row_point(place, false);
    t.move_to(point);
    t.rest();
    assert!(t.help().unwrap().contains(long), "{:?}", t.help());
}

#[test]
fn the_panel_fits_at_every_size_and_width() {
    let sounds = Sounds::new();
    let long = "A very long name of a sound that no panel could ever hold_04.wav";
    write(&sounds.path("Samples").join(long), &kick());
    for size in [(640.0, 420.0), (959.0, 600.0), (960.0, 600.0), WIDE] {
        let mut t = sounds.0.start();
        t.resize(size);
        let _ = fs::remove_file(sounds.path("Data/folders.txt"));
        let shows = t.is_visible(t.studio.rail.button(FILES_TAB));
        assert_eq!(shows, size.0 >= 960.0, "{size:?}");
        if !shows {
            continue;
        }
        for width in [crate::instruments::LEAST_WIDTH, crate::instruments::WIDTH] {
            let shell = t.studio.shell();
            shell.set_instruments_width(width);
            t.studio.layout(t.size, &mut t.text);
            t.click_tab(FILES_TAB);
            if t.studio.listed().shows().has_folders {
                t.click_on(t.studio.instruments.field());
                t.key(Key::Escape);
                t.wait_for_files();
            } else {
                t.add_folder(&sounds.path("Samples"));
            }
            for typed in ["", "a"] {
                if !typed.is_empty() {
                    t.search_files(typed);
                }
                check_panel(&mut t, width);
                t.click_tab(INSTRUMENTS_TAB);
                check_panel(&mut t, width);
                t.click_tab(FILES_TAB);
            }
        }
    }
}

/// The parts of the panel's top do not overlap or leave it.
fn check_panel(t: &mut Test, width: f32) {
    let instruments = &t.studio.instruments;
    let panel = t.studio.tree.rect(instruments.id());
    let field = t.studio.tree.rect(instruments.field());
    let close = t.studio.tree.rect(instruments.close());
    assert!(field.intersect(close).is_empty(), "{field:?} {close:?}");
    for part in [field, close] {
        let right = panel.x + width;
        assert!(part.x >= panel.x && part.x + part.w <= right, "{part:?}");
    }
}

/// A folder of sounds with these names, opened.
fn folder_of(names: &[&str]) -> (Sounds, Test) {
    let sounds = Sounds::new();
    std::fs::create_dir_all(sounds.path("Samples/Names")).unwrap();
    for name in names {
        write(&sounds.path(&format!("Samples/Names/{name}")), &kick());
    }
    let mut t = sounds.with_folder();
    t.click_name("Names");
    (sounds, t)
}

/// The names that the rows of the open folder "Names" are shown with.
fn shown_names(t: &Test) -> Vec<String> {
    let shows = t.studio.listed().shows();
    let rows = shows.rows.iter().enumerate();
    let inside = rows.filter(|(_, row)| {
        row.file()
            .is_some_and(|file| file.folders().ends_with("Names"))
    });
    inside
        .map(|(place, _)| shows.name(place).to_owned())
        .collect()
}

#[test]
fn a_file_is_shown_without_its_ending() {
    let names: Vec<_> = fq_media::EXTENSIONS
        .iter()
        .enumerate()
        .map(|(place, ending)| format!("{place:02}.{ending}"))
        .chain(["20 capitals.WAV".into(), "Kick v1.2.wav".into()])
        .collect();
    let (_sounds, t) = folder_of(&names.iter().map(String::as_str).collect::<Vec<_>>());
    let mut wanted: Vec<_> = (0..fq_media::EXTENSIONS.len())
        .map(|place| format!("{place:02}"))
        .collect();
    wanted.extend(["20 capitals".into(), "Kick v1.2".into()]);
    assert_eq!(shown_names(&t), wanted);
}

#[test]
fn files_that_differ_only_in_their_ending_keep_it() {
    let (_sounds, mut t) = folder_of(&["clap.aif", "clap.wav", "tom.wav"]);
    assert_eq!(shown_names(&t), ["clap.aif", "clap.wav", "tom"]);
    // Search results come from many folders, so they keep theirs.
    t.search_files("tom");
    let shows = t.studio.listed().shows();
    assert_eq!(shows.name(0), "tom.wav");
}

#[test]
fn long_names_that_differ_near_their_end_can_be_told_apart() {
    let names = [
        "Dusty loop 84bpm.wav",
        "Dusty loop 90bpm.wav",
        "Dusty loop 96bpm.wav",
    ];
    let (_sounds, mut t) = folder_of(&names);
    t.studio
        .shell()
        .set_instruments_width(crate::instruments::LEAST_WIDTH);
    t.resize(WIDE);
    let shows = t.studio.listed().shows();
    let drawn: Vec<_> = (0..shows.rows.len())
        .filter(|place| shows.name(*place).starts_with("Dusty loop"))
        .map(|place| t.studio.listed().drawn_name(place))
        .collect();
    assert_eq!(drawn.len(), 3);
    for (shown, end) in drawn.iter().zip(["4bpm", "0bpm", "6bpm"]) {
        assert!(shown.contains('…') && shown.ends_with(end), "{drawn:?}");
    }
}

#[test]
fn a_sound_file_s_usual_names_show_in_a_box_inside_the_window() {
    for size in [crate::SMALLEST_WINDOW, (1280.0, 800.0)] {
        let sounds = Sounds::new();
        let mut t = sounds.with_folder();
        t.open_folders();
        t.play_by_notes("Kick 2.wav");
        t.resize(size);
        t.show_sound_tab();
        let controls = t.studio.sound_panel.controls();
        let named: Vec<_> = controls
            .filter_map(|(id, p)| Some((id, crate::usual_names::also_called(sampler::ID, p.id)?)))
            .collect();
        assert_eq!(named.len(), 2, "{size:?}");
        for (id, line) in named {
            t.check_usual_name(id, line);
        }
    }
}
