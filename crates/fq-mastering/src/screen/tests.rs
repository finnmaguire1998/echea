use std::{fs, path::PathBuf, thread, time::Duration};

use fq_master::Aim;

use super::*;
use crate::testing::{Device, Folder, Pretend, play, song, wav};

const WINDOW: Size = Size {
    w: 1280.0,
    h: 760.0,
};
const SMALLEST: Size = Size {
    w: SMALLEST_WINDOW.0,
    h: SMALLEST_WINDOW.1,
};
const COMMAND: Modifiers = Modifiers {
    command: true,
    shift: false,
    word: false,
    control: false,
};
const OPTION: Modifiers = Modifiers {
    command: false,
    shift: false,
    word: true,
    control: false,
};

struct NoClipboard;

impl Clipboard for NoClipboard {
    fn read(&mut self) -> Result<Option<String>, String> {
        Ok(None)
    }

    fn write(&mut self, _: &str) -> Result<(), String> {
        Ok(())
    }
}

struct App {
    screen: Screen,
    device: Device,
    text: TextSystem,
    size: Size,
}

impl App {
    fn new(folder: Option<&Path>) -> Self {
        let (output, device) = Pretend::new();
        let mut app = Self {
            screen: Screen::new(folder, Box::new(output), || {}),
            device,
            text: TextSystem::default(),
            size: WINDOW,
        };
        app.draw();
        app
    }

    fn draw(&mut self) {
        self.screen.update(Instant::now());
        self.screen.layout(self.size, &mut self.text);
        let mut scene = Scene::default();
        self.screen.paint(&mut scene);
    }

    fn send(&mut self, event: Event) {
        self.screen.event(&event, &mut self.text, &mut NoClipboard);
        self.draw();
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        self.send(Event::KeyDown {
            key,
            modifiers,
            repeat: false,
        });
    }

    fn click(&mut self, point: [f32; 2]) {
        self.send(Event::PointerDown {
            point,
            clicks: 1,
            modifiers: Modifiers::default(),
        });
        self.send(Event::PointerUp { point });
    }

    fn click_middle(&mut self, id: WidgetId) {
        let rect = self.screen.tree.rect(id);
        self.click([rect.x + rect.w / 2.0, rect.y + rect.h / 2.0]);
    }

    /// The middle of the row of the song at this place.
    fn row(&self, place: usize) -> [f32; 2] {
        let rect = self.screen.tree.rect(self.screen.ids.list);
        let list = self.screen.tree.get::<List>(self.screen.ids.list).unwrap();
        [rect.x + 100.0, rect.y + list.middle_of(place)]
    }

    /// Waits until nothing is being read or worked out.
    fn settle(&mut self) {
        for _ in 0..6_000 {
            self.draw();
            if self.screen.running.is_none() && self.screen.quiet.is_none() {
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("it never finished");
    }

    fn add(&mut self, files: &[PathBuf]) {
        self.screen.drop_files(files);
        self.settle();
    }

    fn names(&self) -> Vec<String> {
        let songs = &self.screen.doc.release().songs;
        songs.iter().map(|song| song.name.clone()).collect()
    }

    fn chosen(&self) -> &str {
        let id = self.screen.chosen.unwrap();
        &self.screen.doc.song(id).unwrap().name
    }

    fn status(&self) -> String {
        self.screen.status()
    }

    fn layout_words(&self) -> &Words {
        let root = self.screen.tree.root();
        &self.screen.tree.get::<Layout>(root).unwrap().words
    }

    fn known(&self) -> &Known {
        &self.screen.known[&self.screen.chosen.unwrap()]
    }

    fn loudness(&self) -> f32 {
        let worked_out = self.known().worked_out.as_ref().unwrap();
        worked_out.finished.loudness.unwrap()
    }
}

/// Three songs of different loudness.
fn three(folder: &Folder) -> [PathBuf; 3] {
    [
        folder.song("Paper lanterns.wav", 220.0, 0.1),
        folder.song("Low tide.wav", 330.0, 0.2),
        folder.song("Signal box.wav", 440.0, 0.4),
    ]
}

#[test]
fn dropped_songs_join_the_list_and_are_worked_out() {
    let folder = Folder::new("dropped");
    let mut app = App::new(None);
    assert_eq!(app.status(), "");
    assert!(!app.screen.can(Choice::Remove));
    app.add(&three(&folder));
    assert_eq!(app.names(), ["Paper lanterns", "Low tide", "Signal box"]);
    assert_eq!(app.chosen(), "Paper lanterns");
    assert!((app.loudness() - -14.0).abs() < 0.2);
    for known in app.screen.known.values() {
        let finished = known.worked_out.as_ref().unwrap().finished;
        assert!((finished.loudness.unwrap() - -14.0).abs() < 0.2);
    }
    assert_eq!(app.status(), "Press Space to play, and B to compare.");
    let words = app.layout_words();
    assert_eq!(words.song, "Paper lanterns");
    assert_eq!(words.time, "0:00 / 0:02");
    let names: Vec<_> = words
        .readings
        .iter()
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(names, ["Loudness", "Highest peak", "Held back"]);
    assert!(
        words.readings[0].1.ends_with("→ −14.0 LUFS"),
        "{:?}",
        words.readings
    );
    // Only the chosen song is kept in memory.
    assert_eq!(
        app.screen.in_memory.as_ref().map(|m| m.id),
        app.screen.chosen
    );
}

#[test]
fn a_folder_gives_its_sound_files_and_other_files_are_left() {
    let folder = Folder::new("folder");
    folder.song("album/b.wav", 220.0, 0.1);
    folder.song("album/a.wav", 220.0, 0.1);
    folder.write("album/notes.txt", b"not a song");
    let mut app = App::new(None);
    app.add(&[folder.path().join("album")]);
    assert_eq!(app.names(), ["a", "b"]);
    app.add(&[folder.path().join("album/notes.txt")]);
    assert_eq!(app.status(), "There are no sound files in that.");
    let many: Vec<_> = (0..31).map(|_| folder.path().join("album/a.wav")).collect();
    app.screen.drop_files(&many);
    assert_eq!(app.names().len(), 30);
    assert_eq!(
        app.status(),
        "A release can have 30 songs. The rest were left out."
    );
}

#[test]
fn songs_are_chosen_reordered_and_removed_and_it_can_all_be_undone() {
    let folder = Folder::new("order");
    let files = three(&folder);
    let mut app = App::new(None);
    app.add(&files);
    app.click(app.row(1));
    assert_eq!(app.chosen(), "Low tide");
    app.key(Key::Up, OPTION);
    assert_eq!(app.names(), ["Low tide", "Paper lanterns", "Signal box"]);
    app.key(Key::Down, OPTION);
    app.key(Key::Down, OPTION);
    assert_eq!(app.names(), ["Paper lanterns", "Signal box", "Low tide"]);
    // Dragging the first below the last.
    let (from, to) = (app.row(0), app.row(2));
    app.send(Event::PointerDown {
        point: from,
        clicks: 1,
        modifiers: Modifiers::default(),
    });
    app.send(Event::PointerMove { point: to });
    app.send(Event::PointerUp { point: to });
    assert_eq!(app.names(), ["Signal box", "Low tide", "Paper lanterns"]);
    app.key(Key::Backspace, Modifiers::default());
    assert_eq!(app.names(), ["Signal box", "Low tide"]);
    assert!(app.status().starts_with("Removed “Paper lanterns”."));
    assert!(files[0].exists(), "its file is never touched");
    app.key(Key::Character('z'), COMMAND);
    assert_eq!(app.names(), ["Signal box", "Low tide", "Paper lanterns"]);
    app.key(
        Key::Character('z'),
        Modifiers {
            shift: true,
            ..COMMAND
        },
    );
    assert_eq!(app.names(), ["Signal box", "Low tide"]);
}

#[test]
fn space_plays_and_b_compares_and_equally_loud_turns_the_louder_one_down() {
    let folder = Folder::new("playing");
    let quiet = folder.song("Quiet.wav", 220.0, 0.05);
    let mut app = App::new(None);
    app.add(&[quiet]);
    let sound = song(220.0, 0.05, 2.0);
    app.key(Key::Space, Modifiers::default());
    assert!(app.screen.player.playing());
    let heard = play(&app.device, 9_600);
    let peak = |side: &[f32]| side.iter().fold(0.0_f32, |m, s| m.max(s.abs()));
    // The finished song is much louder, so it is turned down to the original.
    let original = peak(&sound.left);
    assert!(
        (peak(&heard[0]) / original - 1.0).abs() < 0.15,
        "{}",
        peak(&heard[0])
    );
    app.click_middle(app.screen.ids.equally);
    play(&app.device, 2_400);
    assert!(peak(&play(&app.device, 4_800)[0]) > original * 3.0);
    app.key(Key::Character('b'), Modifiers::default());
    play(&app.device, 2_400);
    assert!((peak(&play(&app.device, 4_800)[0]) / original - 1.0).abs() < 0.01);
    app.draw();
    assert!(app.layout_words().time.starts_with("0:00"));
    app.key(Key::Space, Modifiers::default());
    assert!(!app.screen.player.playing());
    play(&app.device, 4_800);
    assert!(peak(&play(&app.device, 4_800)[0]) == 0.0);
}

#[test]
fn a_click_on_the_picture_plays_from_there_and_another_song_plays_from_its_start() {
    let folder = Folder::new("seek");
    let mut app = App::new(None);
    app.add(&three(&folder));
    let picture = app.screen.tree.rect(app.screen.ids.picture);
    app.click([picture.x + picture.w / 2.0, picture.y + picture.h / 2.0]);
    assert!(app.screen.player.playing());
    play(&app.device, 4_800);
    app.draw();
    let at = app.screen.player.position();
    assert!((at - 1.1).abs() < 0.05, "{at}");
    app.click(app.row(2));
    play(&app.device, 4_800);
    app.settle();
    play(&app.device, 4_800);
    app.draw();
    assert!(app.screen.player.playing());
    let at = app.screen.player.position();
    assert!(at < 0.35, "{at}");
}

#[test]
fn another_aim_works_every_song_out_again() {
    let folder = Folder::new("aim");
    let mut app = App::new(None);
    app.add(&three(&folder));
    let tabs = app.screen.tree.rect(app.screen.ids.aim);
    app.click([tabs.x + 10.0, tabs.y + tabs.h / 2.0]);
    assert_eq!(app.screen.doc.release().aim, Aim::Gentle);
    assert!(app.status().starts_with("Working out"));
    app.settle();
    for known in app.screen.known.values() {
        let worked_out = known.worked_out.as_ref().unwrap();
        assert_eq!(worked_out.aim, Aim::Gentle);
        assert!((worked_out.finished.loudness.unwrap() - -16.0).abs() < 0.2);
    }
    app.key(Key::Character('z'), COMMAND);
    assert_eq!(app.screen.doc.release().aim, Aim::Balanced);
}

#[test]
fn a_new_aim_stops_the_work_for_the_old_one_and_starts_with_the_chosen_song() {
    let folder = Folder::new("new-aim");
    let mut app = App::new(None);
    app.screen.drop_files(&three(&folder));
    app.screen.layout(app.size, &mut app.text);
    assert!(app.screen.running.is_some(), "still working");
    let tabs = app.screen.tree.rect(app.screen.ids.aim);
    app.click([tabs.x + 10.0, tabs.y + tabs.h / 2.0]);
    let running = app.screen.running.as_ref().unwrap();
    assert_eq!(running.aim, Some(Aim::Gentle));
    assert_eq!(Some(running.id), app.screen.chosen);
}

#[test]
fn a_song_that_is_held_back_hard_or_cannot_get_loud_says_so() {
    let folder = Folder::new("warnings");
    // Quiet all through but for one loud click, which has to be held back to get there.
    let mut spiky = song(220.0, 0.02, 2.0);
    spiky.left[48_000] = 0.9;
    let spiky = folder.write("spiky.wav", &wav(&spiky, 48_000));
    let silent = folder.write("silent.wav", &wav(&song(220.0, 0.0, 2.0), 48_000));
    let mut app = App::new(None);
    app.add(&[spiky, silent]);
    assert_eq!(app.status(), "This may sound squashed. Try a gentler aim.");
    app.click(app.row(1));
    app.settle();
    assert_eq!(app.status(), "This song can't get that loud.");
}

#[test]
fn a_file_that_has_gone_or_cannot_be_read_says_so_and_can_come_back() {
    let folder = Folder::new("gone");
    let file = folder.song("Here.wav", 220.0, 0.1);
    let other = folder.song("Other.wav", 220.0, 0.1);
    let bad = folder.write("bad.wav", b"not a sound");
    let bytes = fs::read(&file).unwrap();
    let mut app = App::new(None);
    app.add(&[other, file.clone(), bad]);
    app.click(app.row(2));
    app.settle();
    assert!(
        app.status().starts_with("Couldn't read “bad”: "),
        "{}",
        app.status()
    );
    fs::remove_file(&file).unwrap();
    app.click(app.row(1));
    app.settle();
    assert_eq!(
        app.status(),
        "“Here” can't be found. Put it back, or remove it here."
    );
    app.key(Key::Space, Modifiers::default());
    assert!(!app.screen.player.playing());
    fs::write(&file, bytes).unwrap();
    app.click(app.row(0));
    app.click(app.row(1));
    app.settle();
    assert_eq!(app.status(), "Press Space to play, and B to compare.");
}

#[test]
fn a_file_at_another_rate_is_turned_into_48_000() {
    let folder = Folder::new("rate");
    let file = folder.write("cd.wav", &wav(&song(220.0, 0.1, 1.0), 44_100));
    let mut app = App::new(None);
    app.add(&[file]);
    let memory = app.screen.in_memory.as_ref().unwrap();
    assert_eq!(memory.sound.frames(), 52_245);
}

#[test]
fn the_last_release_opens_again_and_earlier_ones_can_be_opened() {
    let folder = Folder::new("kept");
    let files = three(&folder);
    let data = folder.path().join("data");
    let mut app = App::new(Some(&data));
    app.add(&files[..2]);
    assert!(app.screen.choose(Choice::NewRelease));
    assert!(app.names().is_empty());
    app.add(&files[2..]);
    drop(app);
    let mut app = App::new(Some(&data));
    assert_eq!(app.screen.doc.release().name, "New release 2");
    assert_eq!(app.names(), ["Signal box"]);
    assert_eq!(app.screen.label(Choice::Open(0)), "New release");
    assert!(app.screen.choose(Choice::Open(0)));
    assert_eq!(app.names(), ["Paper lanterns", "Low tide"]);
    app.settle();
    drop(app);
    assert_eq!(
        App::new(Some(&data)).names(),
        ["Paper lanterns", "Low tide"]
    );
}

#[test]
fn a_damaged_release_is_said_and_never_written_over() {
    let folder = Folder::new("damaged");
    let data = folder.path().join("data");
    folder.write("data/releases/release-1.json", b"nonsense");
    folder.write(
        "data/releases/recent.txt",
        b"release-1.json\n../escape.json",
    );
    let mut app = App::new(Some(&data));
    assert_eq!(
        app.status(),
        "This release is damaged and cannot be opened."
    );
    app.add(&three(&folder));
    let kept = fs::read(data.join("releases/release-1.json")).unwrap();
    assert_eq!(kept, b"nonsense");
    assert!(data.join("releases/release-2.json").exists());
}

#[test]
fn nothing_is_cut_off_in_the_smallest_window() {
    let folder = Folder::new("small");
    let mut app = App::new(None);
    app.size = SMALLEST;
    app.draw();
    let inside = |app: &App, id| {
        let rect = app.screen.tree.rect(id);
        let right = rect.x + rect.w;
        let bottom = rect.y + rect.h;
        assert!(rect.x >= 0.0 && rect.y >= 0.0, "{rect:?}");
        assert!(right <= SMALLEST.w && bottom <= SMALLEST.h, "{rect:?}");
        assert!(rect.w > 0.0 && rect.h > 0.0, "{rect:?}");
    };
    inside(&app, app.screen.ids.drop_box);
    app.add(&three(&folder));
    let ids = &app.screen.ids;
    for id in [
        ids.name,
        ids.equally,
        ids.compare,
        ids.list,
        ids.aim,
        ids.play,
        ids.picture,
    ] {
        inside(&app, id);
    }
}

#[test]
fn the_menus_have_every_choice_and_tick_the_theme() {
    let mut app = App::new(None);
    app.screen.choose(Choice::Theme(Theme::Light));
    let bar = crate::menus::menus(&app.screen, false);
    let titles: Vec<_> = bar.iter().map(|menu| menu.title.as_str()).collect();
    assert_eq!(
        titles,
        [crate::menus::APP, "File", "Edit", "View", "Window"]
    );
    let items = app.screen.menu_items();
    assert_eq!(items.len(), app.screen.choices().len());
    let debug = format!("{items:?}");
    for label in [
        "Add songs",
        "New release",
        "Undo",
        "Remove song",
        "Actual size",
    ] {
        assert!(debug.contains(label), "{label} is missing");
    }
}

#[test]
fn the_list_shows_each_loudness_as_soon_as_it_is_worked_out() {
    let folder = Folder::new("list");
    let mut app = App::new(None);
    app.add(&three(&folder));
    let list = app.screen.tree.get::<List>(app.screen.ids.list).unwrap();
    let shown: Vec<_> = list.lines().iter().map(|line| &line.loudness).collect();
    assert!(shown.iter().all(|loudness| *loudness != "–"), "{shown:?}");
}

#[test]
fn undo_takes_away_the_words_about_what_was_removed() {
    let folder = Folder::new("words");
    let mut app = App::new(None);
    app.add(&three(&folder));
    app.key(Key::Delete, Modifiers::default());
    assert!(app.status().starts_with("Removed"));
    app.key(Key::Character('z'), COMMAND);
    app.settle();
    assert_eq!(app.names().len(), 3);
    assert!(!app.status().starts_with("Removed"), "{}", app.status());
}

#[test]
fn a_change_that_cannot_be_kept_is_said() {
    let folder = Folder::new("unkept");
    let data = folder.path().join("data");
    let mut app = App::new(Some(&data));
    app.add(&three(&folder));
    // A file where the folder was, so that nothing can be written.
    fs::remove_dir_all(data.join("releases")).unwrap();
    folder.write("data/releases", b"");
    let (from, to) = (app.row(0), app.row(2));
    app.send(Event::PointerDown {
        point: from,
        clicks: 1,
        modifiers: Modifiers::default(),
    });
    app.send(Event::PointerMove { point: to });
    app.send(Event::PointerUp { point: to });
    assert_eq!(app.names()[2], "Paper lanterns");
    assert!(
        app.status().starts_with("Couldn't save"),
        "{}",
        app.status()
    );
}

#[test]
fn the_menus_do_not_read_the_release_files_each_time() {
    let folder = Folder::new("menus");
    let files = three(&folder);
    let data = folder.path().join("data");
    let mut app = App::new(Some(&data));
    app.add(&files[..1]);
    assert!(app.screen.choose(Choice::NewRelease));
    app.add(&files[1..]);
    fs::remove_file(data.join("releases/release-1.json")).unwrap();
    assert_eq!(app.screen.label(Choice::Open(0)), "New release");
}

#[test]
fn space_still_plays_once_the_arrow_keys_have_chosen_a_song() {
    let folder = Folder::new("ring");
    let mut app = App::new(None);
    app.add(&three(&folder));
    app.click(app.row(0));
    app.key(Key::Down, Modifiers::default());
    assert_eq!(app.chosen(), "Low tide");
    app.settle();
    assert!(app.screen.tree.shows_ring());
    app.key(Key::Space, Modifiers::default());
    play(&app.device, 512);
    app.draw();
    assert!(app.screen.player.playing());
}

#[test]
fn a_file_put_back_is_read_again_by_a_click_or_space_on_the_same_song() {
    let folder = Folder::new("back");
    let first = folder.song("First.wav", 220.0, 0.1);
    let file = folder.song("Here.wav", 220.0, 0.1);
    let bytes = fs::read(&file).unwrap();
    let mut app = App::new(None);
    app.add(&[first, file.clone()]);
    for by_click in [true, false] {
        app.click(app.row(0));
        app.settle();
        fs::remove_file(&file).unwrap();
        app.click(app.row(1));
        app.settle();
        assert!(app.status().starts_with("“Here” can't be found."));
        fs::write(&file, &bytes).unwrap();
        if by_click {
            app.click(app.row(1));
        } else {
            app.key(Key::Space, Modifiers::default());
        }
        app.settle();
        assert_eq!(app.status(), "Press Space to play, and B to compare.");
    }
}

#[test]
fn add_songs_asks_for_files_where_there_is_a_dialog_for_them() {
    let mut app = App::new(None);
    app.screen.choose(Choice::AddSongs);
    assert_eq!(app.screen.take_wants_files(), cfg!(target_os = "macos"));
    assert!(!app.screen.take_wants_files());
}

#[test]
fn a_click_on_original_or_finished_switches_what_is_heard() {
    let folder = Folder::new("switch");
    let quiet = folder.song("Quiet.wav", 220.0, 0.05);
    let mut app = App::new(None);
    app.add(&[quiet]);
    // Each side as it is, so that the two differ.
    app.click_middle(app.screen.ids.equally);
    app.key(Key::Space, Modifiers::default());
    let peak = |side: &[f32]| side.iter().fold(0.0_f32, |m, s| m.max(s.abs()));
    let heard = |app: &App| {
        play(&app.device, 2_400);
        peak(&play(&app.device, 4_800)[0])
    };
    let finished = heard(&app);
    let tabs = app.screen.tree.rect(app.screen.ids.compare);
    let y = tabs.y + tabs.h / 2.0;
    app.click([tabs.x + 8.0, y]);
    let original = heard(&app);
    assert!(finished > original * 3.0, "{finished} {original}");
    app.click([tabs.x + tabs.w - 8.0, y]);
    assert!((heard(&app) / finished - 1.0).abs() < 0.05);
}

mod cards_tests;
mod echea_tests;
mod export_tests;
