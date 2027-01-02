//! Exports songs as a person would, with real files.

use std::{fs, path::PathBuf, thread};

use fq_ui::tree::Key;

use crate::{export::HELD, files::NEVER_SAVED};

use super::{
    file_tests::Folder,
    tests::{Test, point_at_undo},
    *,
};

const HINT: &str = "Arrows move the chosen notes.";
/// How many times to press Down for Export in the song's menu, which passes over the faint
/// "Earlier saves".
const EXPORT: usize = 9;

/// The app with one note, at the highest tempo so that the tests are quick.
fn start(folder: &Folder) -> Test {
    let mut t = folder.start();
    t.studio
        .apply(Command::SetTempo(Tempo::new(300.0).unwrap()));
    t.click(60, 0);
    t
}

impl Test {
    pub fn export(&mut self) {
        self.command('e', false);
    }

    /// Exports a song that has something wrong, through the list that says what.
    pub fn export_anyway(&mut self) {
        self.export();
        assert!(self.studio.checking.is_some(), "the list opens");
        let [export, ..] = self.studio.check_window.buttons();
        self.click_on(export);
    }

    /// The same for a song that may or may not have something to say.
    pub fn export_either_way(&mut self) {
        self.export();
        if self.studio.checking.is_some() {
            let [export, ..] = self.studio.check_window.buttons();
            self.click_on(export);
        }
    }

    /// Chooses where to export, and checks that it starts. It does not end until
    /// [`finish`](Self::finish) or a cancel, however fast the computer is.
    pub fn export_to(&mut self, place: PathBuf) -> String {
        HELD.set(true);
        let name = self.choose_place(Some(place));
        HELD.set(false);
        assert!(self.studio.export.is_some());
        name
    }

    /// Waits for the thread, as the window would.
    pub fn finish(&mut self) {
        if let Some(export) = &self.studio.export {
            export.release();
        }
        let started = Instant::now();
        while self.studio.export.is_some() {
            assert!(started.elapsed().as_secs() < 60, "it never ends");
            thread::sleep(Duration::from_millis(5));
            self.studio.update();
        }
        self.studio.layout(self.size, &mut self.text);
    }

    /// What the song's menu has.
    fn export_names(&mut self) -> Vec<MenuItem> {
        self.studio.layout(self.size, &mut self.text);
        let mut items = self.studio.song_menu().menu.items().to_vec();
        // Without what the menu beside Export has, which is here while that does not fit.
        items.truncate(super::actions::song_actions(false).len());
        items
    }
}

/// That the sound, the loudness and the peak are said.
fn assert_exported(status: &str, seconds: u32) {
    let start = format!("Exported. The sound lasts {seconds} seconds. Loudness −");
    assert!(status.starts_with(&start), "{status}");
    assert!(status.contains(" LUFS, highest peak "), "{status}");
}

/// The files that people see, and hidden ones.
fn files(folder: &Folder) -> Vec<String> {
    let entries = fs::read_dir(folder.join("")).unwrap();
    let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    let mut names: Vec<_> = names.filter(|name| name != "Data").collect();
    names.sort();
    names
}

#[test]
fn a_song_is_exported_by_button_and_by_key() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.click_on(t.studio.ids.export);
    assert_eq!(t.export_to(folder.join("First.wav")), "Untitled.wav");
    t.leave();
    t.move_to(t.middle(t.studio.ids.export));
    t.rest();
    assert_eq!(t.help().as_deref(), Some("Cancel ⌘E"));
    assert!(t.status().starts_with("Exporting: "), "{}", t.status());
    assert_eq!(
        t.export_names(),
        song_items(
            true,
            Some(NEVER_SAVED),
            false,
            [true; 2],
            &Shortcuts::default()
        )
    );
    t.finish();
    t.nothing_asked();
    assert_exported(t.status(), 2);
    assert_eq!(
        t.export_names(),
        song_items(
            false,
            Some(NEVER_SAVED),
            false,
            [true; 2],
            &Shortcuts::default()
        )
    );

    // The name follows the project's.
    t.save_as(folder.join("Tune.echea"));
    t.export();
    assert_eq!(t.export_to(folder.join("Second")), "Tune.wav");
    t.finish();
    assert_eq!(files(&folder), ["First.wav", "Second.wav", "Tune.echea"]);
    let read = |name| fs::read(folder.join(name)).unwrap();
    assert!(read("First.wav") == read("Second.wav"));
    assert!(t.title().1, "exporting is not an edit");
}

#[test]
fn a_song_is_exported_with_its_own_sound() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.show_sound_tab();
    let export = |t: &mut Test, name| {
        t.export();
        t.export_to(folder.join(name));
        t.finish();
        fs::read(folder.join(name)).unwrap()
    };
    let plain = export(&mut t, "Plain.wav");
    t.choose_preset(1);
    assert!(export(&mut t, "Preset.wav") != plain);
    t.undo();
    assert!(export(&mut t, "Undone.wav") == plain);
}

#[test]
fn an_export_is_followed_as_before_once_nothing_moves() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.studio.sound.forget_last_use();
    t.studio.update();
    t.export();
    t.export_to(folder.join("Tune.wav"));
    let now = Instant::now();
    point_at_undo(&mut t, now);
    assert_eq!(t.studio.wake_at(now), Wake::NextFrame);
    let later = now + Duration::from_millis(160);
    assert_eq!(t.studio.wake_at(later), Wake::After(CHECK_EXPORT));
    t.finish();
}

#[test]
fn the_news_goes_away_after_a_while() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.studio.sound.forget_last_use();
    t.studio.update();
    assert_eq!(t.studio.wake(), Wake::Never);
    t.export();
    t.export_to(folder.join("Tune.wav"));
    assert_eq!(t.studio.wake(), Wake::After(CHECK_EXPORT));
    t.finish();
    assert!(matches!(t.studio.wake(), Wake::After(time) if time > CHECK_SOUND));
    t.studio.exported.as_mut().unwrap().1 = Instant::now();
    assert!(t.studio.update());
    assert!(t.status().starts_with(HINT), "{}", t.status());
    assert_eq!(t.studio.wake(), Wake::Never);
}

#[test]
fn an_empty_song_is_not_exported() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.export();
    let detail = t.press("nothing to export yet", "OK");
    assert_eq!(detail, "Add a note first.");
    t.nothing_asked();
}

#[test]
fn closing_the_save_window_exports_nothing() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.export();
    // The window is still open.
    t.export();
    t.choose_place(None);
    t.nothing_asked();
    assert!(t.studio.export.is_none());
    assert!(t.status().starts_with(HINT));
    assert_eq!(files(&folder), [""; 0]);
}

#[test]
fn an_export_can_be_cancelled_in_every_way() {
    let folder = Folder::new();
    let mut t = start(&folder);
    let cancel: [fn(&mut Test); 3] = [
        |t| t.click_on(t.studio.ids.export),
        |t| t.export(),
        |t| {
            t.studio.set_window_buttons(crate::WINDOW_BUTTONS);
            t.size = Size::new(640.0, 420.0);
            t.studio.layout(t.size, &mut t.text);
            t.choose_song(EXPORT);
        },
    ];
    for cancel in cancel {
        t.export();
        t.export_to(folder.join("Tune.wav"));
        cancel(&mut t);
        t.leave();
        t.finish();
        t.nothing_asked();
        assert!(t.status().starts_with(HINT), "{}", t.status());
        assert_eq!(files(&folder), [""; 0]);
    }
    // The menu exports again now.
    t.choose_song(EXPORT);
    t.choose_place(None);
}

#[test]
fn edits_and_playing_carry_on_during_an_export() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.export();
    t.export_to(folder.join("Before.wav"));
    t.click(64, 8);
    t.key(Key::Space);
    assert_eq!(t.studio.wake(), Wake::NextFrame);
    t.finish();
    assert!(t.studio.is_playing());
    t.undo();
    t.export();
    t.export_to(folder.join("After.wav"));
    t.finish();
    let read = |name| fs::read(folder.join(name)).unwrap();
    assert!(read("Before.wav") == read("After.wav"), "it used the edit");
}

#[test]
fn the_result_waits_until_a_question_is_answered() {
    let folder = Folder::new();
    let mut t = start(&folder);
    // The question comes first, because this export ends almost at once.
    t.studio.ask_to_quit(&mut t.text);
    let song = t.studio.song().clone();
    let export = Export::start(
        song,
        fq_compiler::Sounds::default(),
        folder.join("Gone/Tune.wav"),
    );
    t.studio.export = Some(export.unwrap());
    t.finish();
    // The answer still counts, so the news did not take the question's place.
    t.press("save the changes", "Save");
    t.choose_place(None);
    let detail = t.press("could not be exported", "OK");
    assert!(detail.contains("could not be written"), "{detail}");
    t.nothing_asked();
    assert!(t.status().starts_with(HINT));
}

#[test]
fn another_song_can_be_opened_during_an_export() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.save_as(folder.join("Tune.echea"));
    t.export();
    t.export_to(folder.join("Tune.wav"));
    t.command('n', false);
    assert_eq!(t.notes(), []);
    t.finish();
    t.nothing_asked();
    assert_eq!(files(&folder), ["Tune.echea", "Tune.wav"]);
}

#[test]
fn quitting_cancels_an_export() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.save_as(folder.join("Tune.echea"));
    t.export();
    t.export_to(folder.join("Tune.wav"));
    t.quit();
    t.studio.close(&mut t.text);
    assert_eq!(files(&folder), ["Tune.echea"]);
}

#[test]
fn a_file_is_only_replaced_if_the_user_was_asked() {
    let folder = Folder::new();
    let mut t = start(&folder);
    let place = folder.join("Tune.wav");
    fs::write(&place, "old").unwrap();
    // The window asked about "Tune", which is not there.
    t.export();
    t.choose_place(Some(folder.join("Tune")));
    let detail = t.press("already exists", "OK");
    assert_eq!(detail, "Choose another name.");
    assert!(t.studio.export.is_none());
    assert_eq!(fs::read(&place).unwrap(), b"old");

    // This one appears after the user chose, but before the export is done.
    let other = folder.join("Other.wav");
    t.export();
    t.export_to(other.clone());
    fs::write(&other, "theirs").unwrap();
    t.finish();
    t.press("already exists", "OK");
    assert_eq!(fs::read(&other).unwrap(), b"theirs");

    t.export();
    t.export_to(place.clone());
    t.finish();
    t.nothing_asked();
    assert!(fs::read(&place).unwrap().starts_with(b"RIFF"));
    assert_eq!(files(&folder), ["Other.wav", "Tune.wav"]);
}

#[test]
fn a_projects_folder_is_left_alone() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.save_as(folder.join("Tune.echea"));
    let mut places = vec![folder.join("Tune.echea/Tune.wav")];
    #[cfg(unix)]
    {
        let link = folder.join("Link");
        std::os::unix::fs::symlink(folder.join("Tune.echea"), &link).unwrap();
        places.push(link.join("Tune.wav"));
    }
    for place in places {
        t.export();
        t.choose_place(Some(place.clone()));
        t.press("Choose another place", "OK");
        assert!(t.studio.export.is_none() && !place.exists());
    }
}

#[test]
fn a_song_that_makes_no_sound_is_explained() {
    let folder = Folder::new();
    let mut t = start(&folder);
    let (track, muted) = {
        let (id, track) = t.studio.song().tracks().next().unwrap();
        (id, track.info().clone())
    };
    let muted = fq_model::TrackInfo {
        muted: true,
        ..muted
    };
    t.studio.apply(Command::ChangeTrack(track, muted));
    t.export_anyway();
    // It can end before anything could look, so this does not check that it runs.
    t.choose_place(Some(folder.join("Tune.wav")));
    t.finish();
    let detail = t.press("nothing to export", "OK");
    assert_eq!(detail, "The song makes no sound.");
    assert_eq!(files(&folder), [""; 0]);
}

#[test]
fn warnings_come_before_the_progress() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.export();
    t.export_to(folder.join("Tune.wav"));
    t.studio.clipboard_error = Some("a warning".into());
    t.studio.update();
    assert_eq!(t.status(), "a warning");
    t.studio.clipboard_error = None;
    t.studio.update();
    let status = t.status();
    assert!(status.starts_with("Export"), "{status}");
}

#[test]
fn the_length_is_said_in_words() {
    let text = |millis| exported_text(Duration::from_millis(millis), None);
    assert_eq!(text(1_400), "Exported. The sound lasts 1 second.");
    assert_eq!(text(96_600), "Exported. The sound lasts 97 seconds.");
}

#[test]
fn the_loudness_and_peak_are_said_after_the_length() {
    let text = |loudness, peak| {
        let level = Level { loudness, peak };
        exported_text(Duration::from_secs(192), Some(level))
    };
    assert_eq!(
        text(-14.24, -1.0),
        "Exported. The sound lasts 192 seconds. Loudness −14.2 LUFS, highest peak −1.0 dB."
    );
    assert_eq!(
        text(-0.04, 0.44),
        "Exported. The sound lasts 192 seconds. Loudness 0.0 LUFS, highest peak +0.4 dB."
    );
}

#[test]
fn a_typed_tempo_counts() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.click_on(t.studio.ids.tempo);
    for digit in ["2", "5", "0"] {
        t.send(Event::Text(digit.into()));
    }
    t.export();
    t.export_to(folder.join("Tune.wav"));
    t.finish();
    assert_eq!(t.studio.song().tempo().bpm(), 250.0);
    // Two bars at 250 beats per minute, and the end. At 120, they alone last 4 seconds.
    assert_exported(t.status(), 2);
}

#[test]
fn a_song_played_slowly_is_exported_at_full_speed() {
    let folder = Folder::new();
    let mut t = start(&folder);
    let lasts = |t: &mut Test, name: &str| {
        t.export();
        t.export_to(folder.join(name));
        t.finish();
        t.studio.status().to_owned()
    };
    let full = lasts(&mut t, "Full.wav");
    t.do_it(ActionId::Speed(50));
    assert_eq!(lasts(&mut t, "Slow.wav"), full);
    let read = |name: &str| fs::read(folder.join(name)).unwrap();
    assert!(read("Full.wav") == read("Slow.wav"));
}
