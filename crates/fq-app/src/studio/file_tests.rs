//! Saves, opens and recovers songs as a person would, with real folders.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

use fq_devices::synth::Synth;
use fq_format::{Identity, OpenError, Project};
use fq_model::{
    Clip, ClipId, ClipTimes, ControlId, DeviceId, LoopRange, Note, NoteId, PresetId, Track, TrackId,
};
use fq_time::{TICKS_PER_SIXTEENTH as STEP, bar_start};
use fq_ui::tree::Modifiers;

use super::{
    layout_tests::{NEW, OPEN, SAVE},
    tests::Test,
    *,
};

/// A new folder that is deleted at the end of the test.
pub struct Folder(PathBuf);

impl Folder {
    pub fn new() -> Self {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let number = COUNT.fetch_add(1, Ordering::Relaxed);
        let name = format!("fq-app-{}-{number}", std::process::id());
        let path = std::env::temp_dir().join(name);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    pub fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    /// Starts the app with no last song.
    pub fn start(&self) -> Test {
        // These fail in the tests that put something else where the folder should be.
        let _ = fs::create_dir(self.join("Data"));
        let _ = fs::write(self.join("Data/last-song.txt"), "");
        self.launch()
    }

    /// Starts the app as it was left.
    pub fn launch(&self) -> Test {
        Test::with_folder(Some(&self.join("Data")))
    }

    /// What the app remembers as the last song.
    pub fn last_song(&self) -> String {
        fs::read_to_string(self.join("Data/last-song.txt")).unwrap()
    }

    /// Closes the app as a crash would. Then nothing has its files open.
    pub fn crash(&self, t: Test) {
        drop(t);
        let (data, moved) = (self.join("Data"), self.join("Moved"));
        once_closed(|| fs::rename(&data, &moved));
        once_closed(|| fs::rename(&moved, &data));
    }

    /// The private folders that are left.
    pub fn private(&self) -> usize {
        fs::read_dir(self.join("Data/Unsaved")).unwrap().count()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Moves or deletes a folder. Windows refuses while a file in it is open, and
/// the thread that forces journals to the disk may take a moment to finish.
fn once_closed(change: impl Fn() -> std::io::Result<()>) {
    for _ in 0..500 {
        if change().is_ok() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    change().unwrap();
}

/// Saves a new song in a folder, without the app.
pub fn create(folder: &Path, song: &Song) -> Result<Project, OpenError> {
    Project::create(folder, song, &Identity::new(SystemTime::now()), None)
}

pub fn two_bars() -> Clip {
    Clip::new(ClipTimes::new(0, bar_start(2)))
}

impl Test {
    pub fn command(&mut self, letter: char, shift: bool) {
        self.send(Event::KeyDown {
            key: Key::Character(letter),
            modifiers: Modifiers {
                command: true,
                shift,
                ..Modifiers::default()
            },
            repeat: false,
        });
    }

    pub fn reply(&mut self, reply: Reply) {
        self.studio.reply(reply, &mut self.text);
        self.studio.layout(Size::new(1000.0, 700.0), &mut self.text);
    }

    pub fn nothing_asked(&mut self) {
        assert_eq!(self.studio.next_request(), None);
    }

    /// Expects a question with this in its title, and presses a button.
    pub fn press(&mut self, title: &str, button: &str) -> String {
        let request = self.studio.next_request();
        let Some(Request::Ask {
            title: asked,
            detail,
            buttons,
        }) = request
        else {
            panic!("expected “{title}”, not {request:?}");
        };
        assert!(asked.contains(title), "{asked}");
        let number = buttons.iter().position(|b| *b == button);
        self.reply(Reply::Button(number.unwrap()));
        detail
    }

    pub fn choose_place(&mut self, path: Option<PathBuf>) -> String {
        let request = self.studio.next_request();
        let Some(Request::ChoosePlace {
            name, extension, ..
        }) = request
        else {
            panic!("expected to choose a place, not {request:?}");
        };
        assert!(name.ends_with(&format!(".{extension}")), "{name}");
        self.reply(Reply::Path(path));
        name
    }

    pub fn choose_project(&mut self, path: Option<PathBuf>) {
        assert_eq!(self.studio.next_request(), Some(Request::ChooseProject));
        self.reply(Reply::Path(path));
    }

    pub fn save_as(&mut self, path: PathBuf) {
        self.command('s', true);
        self.choose_place(Some(path));
        self.nothing_asked();
    }

    pub fn open(&mut self, path: PathBuf) {
        self.command('o', false);
        self.choose_project(Some(path));
    }

    pub fn title(&self) -> (String, bool) {
        self.studio.title()
    }

    fn shown_name(&self) -> String {
        let menu = self.studio.tree.get::<SongMenu>(self.studio.ids.song_menu);
        menu.unwrap().shown()
    }

    pub fn quit(&mut self) {
        self.studio.ask_to_quit(&mut self.text);
        assert_eq!(self.studio.next_request(), Some(Request::Quit));
    }
}

#[test]
fn a_melody_is_the_same_after_saving_quitting_and_opening() {
    let folder = Folder::new();
    let mut t = folder.start();
    assert_eq!(t.title(), ("Untitled".into(), true));
    t.click(60, 4);
    t.click(64, 8);
    t.command('z', false);
    t.click(67, 12);
    assert_eq!(t.title(), ("Untitled".into(), false));
    // The first save asks where.
    t.command('s', false);
    let name = t.choose_place(Some(folder.join("Tune")));
    assert_eq!(name, "Untitled.echea");
    assert_eq!(t.title(), ("Tune".into(), true));
    assert_eq!(t.shown_name(), "Tune");
    // The next does not.
    t.click(71, 16);
    assert!(!t.title().1);
    assert_eq!(t.shown_name(), "Tune (edited)");
    t.command('s', false);
    t.nothing_asked();
    assert!(t.title().1);
    let notes = t.notes();
    t.quit();
    drop(t);
    assert_eq!(folder.private(), 0);

    let mut t = folder.start();
    t.nothing_asked();
    t.open(folder.join("Tune.echea"));
    t.nothing_asked();
    assert_eq!(t.notes(), notes);
    assert_eq!(t.title(), ("Tune".into(), true));
    assert!(!t.undo(), "opening is not an edit");
    t.key(Key::Space);
    t.listen(24_000);
    assert!(t.listen(4_800) > 0.05);
}

#[test]
fn undoing_back_to_the_last_save_leaves_nothing_to_save() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 4);
    t.save_as(folder.join("Tune.echea"));
    t.click(62, 4);
    assert!(!t.title().1);
    t.undo();
    assert!(t.title().1);
    t.quit();
}

#[test]
fn the_songs_menu_starts_opens_and_saves() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 4);
    t.choose_song(SAVE);
    t.choose_place(Some(folder.join("Tune.echea")));
    t.choose_song(NEW);
    t.nothing_asked();
    assert_eq!(t.notes(), []);
    assert_eq!(t.title(), ("Untitled".into(), true));
    t.choose_song(OPEN);
    t.choose_project(Some(folder.join("Tune.echea")));
    assert_eq!(t.notes(), [(60, 4, 1)]);
}

#[test]
fn leaving_an_unsaved_song_asks_first() {
    let leave: [fn(&mut Test); 3] = [
        |t| t.command('n', false),
        |t| t.command('o', false),
        |t| t.studio.ask_to_quit(&mut t.text),
    ];
    for (i, leave) in leave.into_iter().enumerate() {
        let folder = Folder::new();
        let mut t = folder.start();
        t.click(60, 4);
        t.save_as(folder.join("Tune.echea"));
        t.click(62, 4);
        let notes = t.notes();
        // Cancel stays here, wherever it is pressed.
        leave(&mut t);
        t.press("“Tune”", "Cancel");
        t.nothing_asked();
        assert_eq!((t.notes(), t.title().1), (notes.clone(), false));
        // Asking again while a question is open does nothing.
        leave(&mut t);
        leave(&mut t);
        t.press("“Tune”", "Save");
        assert!(t.title().1 || i == 0);
        let next = [None, Some(Request::ChooseProject), Some(Request::Quit)];
        assert_eq!(t.studio.next_request(), next[i]);
        t.reply(Reply::Path(None));
        drop(t);
        let mut t = folder.start();
        t.open(folder.join("Tune.echea"));
        assert_eq!(t.notes(), notes, "it was saved");

        t.click(64, 4);
        leave(&mut t);
        t.press("“Tune”", "Don’t Save");
        assert_eq!(t.studio.next_request(), next[i]);
        t.reply(Reply::Path(None));
        if i == 1 {
            // The song stays until another is chosen, even though it is unwanted.
            assert_eq!(t.notes().len(), 3);
            continue;
        }
        drop(t);
        let mut t = folder.start();
        t.nothing_asked();
        t.open(folder.join("Tune.echea"));
        t.nothing_asked();
        assert_eq!(t.notes(), notes, "it was not saved");
    }
}

#[test]
fn saving_an_untitled_song_before_leaving_asks_where() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 4);
    t.studio.ask_to_quit(&mut t.text);
    t.press("“Untitled”", "Save");
    t.choose_place(None);
    t.nothing_asked();
    assert_eq!(t.notes(), [(60, 4, 1)], "cancelling keeps everything");
    t.studio.ask_to_quit(&mut t.text);
    t.press("“Untitled”", "Save");
    t.choose_place(Some(folder.join("Tune.echea")));
    assert_eq!(t.studio.next_request(), Some(Request::Quit));
    drop(t);
    assert_eq!(folder.private(), 0);
}

#[test]
fn an_unsaved_song_comes_back_after_a_crash() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 4);
    t.click(64, 8);
    t.click(67, 8);
    t.undo();
    drop(t);
    // Not now means that it is asked again.
    let mut t = folder.start();
    t.press("unsaved song", "Not Now");
    t.nothing_asked();
    assert_eq!(t.notes(), []);
    t.quit();
    drop(t);
    let mut t = folder.start();
    t.press("unsaved song", "Restore");
    t.nothing_asked();
    assert_eq!(t.notes(), [(60, 4, 1), (64, 8, 1)]);
    assert_eq!(t.title(), ("Untitled".into(), false));
    // It is as safe as before, with what was added since.
    t.click(71, 12);
    drop(t);
    let mut t = folder.start();
    t.press("unsaved song", "Restore");
    assert_eq!(t.notes(), [(60, 4, 1), (64, 8, 1), (71, 12, 1)]);
    t.save_as(folder.join("Tune.echea"));
    t.quit();
    drop(t);
    folder.start().nothing_asked();
}

#[test]
fn unsaved_changes_to_a_project_come_back_after_a_crash() {
    let folder = Folder::new();
    let crash = || {
        let mut t = folder.start();
        t.click(60, 4);
        t.save_as(folder.join("Tune.echea"));
        t.click(64, 8);
    };
    crash();
    let mut t = folder.start();
    t.press("“Tune”", "Restore");
    assert_eq!(t.notes(), [(60, 4, 1), (64, 8, 1)]);
    assert_eq!(t.title(), ("Tune".into(), false));
    t.command('s', false);
    t.quit();
    drop(t);
    folder.start().nothing_asked();

    crash();
    let mut t = folder.start();
    t.press("“Tune”", "Discard Changes");
    t.nothing_asked();
    assert_eq!(t.notes(), []);
    t.open(folder.join("Tune.echea"));
    t.nothing_asked();
    assert_eq!(t.notes(), [(60, 4, 1)]);
    drop(t);

    // Opening it says the same as starting the app.
    crash();
    let mut t = folder.start();
    t.press("“Tune”", "Not Now");
    t.open(folder.join("Tune.echea"));
    t.press("“Tune”", "Not Now");
    assert_eq!(t.title().0, "Untitled");
    t.open(folder.join("Tune.echea"));
    t.press("“Tune”", "Discard Changes");
    assert_eq!((t.title().0, t.notes()), ("Tune".into(), vec![(60, 4, 1)]));
    t.quit();
}

#[test]
fn unsaved_changes_wait_until_a_missing_drive_is_back() {
    let folder = Folder::new();
    let (drive, unplugged) = (folder.join("Drive"), folder.join("Unplugged"));
    fs::create_dir(&drive).unwrap();
    let mut t = folder.start();
    t.click(60, 4);
    t.save_as(drive.join("Tune.echea"));
    t.click(64, 8);
    drop(t);
    once_closed(|| fs::rename(&drive, &unplugged));
    let mut t = folder.start();
    t.nothing_asked();
    t.quit();
    drop(t);
    once_closed(|| fs::rename(&unplugged, &drive));
    let mut t = folder.start();
    t.press("“Tune”", "Restore");
    assert_eq!(t.notes(), [(60, 4, 1), (64, 8, 1)]);
    t.command('s', false);
    t.click(64, 12);
    drop(t);
    // A project that has been deleted is not waited for.
    once_closed(|| fs::remove_dir_all(drive.join("Tune.echea")));
    let mut t = folder.start();
    t.nothing_asked();
    t.quit();
    assert_eq!(folder.private(), 0);
}

#[cfg(unix)]
#[test]
fn unsaved_changes_are_offered_once_where_nothing_can_be_written() {
    use std::os::unix::fs::PermissionsExt;
    let folder = Folder::new();
    let path = folder.join("Tune.echea");
    let mut t = folder.start();
    t.click(60, 4);
    t.save_as(path.clone());
    t.click(64, 8);
    drop(t);
    let mode = |file, folder| {
        let mode = fs::Permissions::from_mode;
        fs::set_permissions(path.join("journal.log"), mode(file)).unwrap();
        fs::set_permissions(&path, mode(folder)).unwrap();
    };
    mode(0o444, 0o555);
    if fs::write(path.join("probe"), "").is_ok() {
        return; // This user may write anywhere.
    }
    let mut t = folder.start();
    t.press("“Tune”", "Restore");
    t.press("could not be used", "OK");
    assert_eq!(t.notes(), [(60, 4, 1), (64, 8, 1)]);
    t.save_as(folder.join("Copy.echea"));
    t.quit();
    drop(t);
    folder.start().nothing_asked();
    mode(0o644, 0o755);
}

#[test]
fn two_windows_do_not_disturb_each_other() {
    let folder = Folder::new();
    let mut a = folder.start();
    a.click(60, 4);
    let mut b = folder.start();
    b.nothing_asked();
    b.click(62, 4);
    a.save_as(folder.join("Tune.echea"));
    b.command('o', false);
    b.press("“Untitled”", "Don’t Save");
    b.choose_project(Some(folder.join("Tune.echea")));
    let detail = b.press("could not be opened", "OK");
    assert!(detail.contains("already open"), "{detail}");
    assert_eq!(b.notes(), [(62, 4, 1)], "the song is still here");
    drop((a, b));
    // Only the second still had something unsaved.
    let mut t = folder.start();
    t.press("unsaved song", "Restore");
    t.nothing_asked();
    assert_eq!(t.notes(), [(62, 4, 1)]);
}

#[test]
fn a_song_that_cannot_be_saved_or_opened_is_explained() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 4);
    fs::write(folder.join("File.echea"), "not a folder").unwrap();
    t.studio.ask_to_quit(&mut t.text);
    t.press("“Untitled”", "Save");
    t.choose_place(Some(folder.join("File.echea")));
    t.press("could not be saved", "OK");
    t.nothing_asked();
    assert_eq!(t.title(), ("Untitled".into(), false), "it did not quit");
    t.save_as(folder.join("Tune.echea"));
    t.open(folder.join("File.echea"));
    let detail = t.press("could not be opened", "OK");
    assert!(detail.contains("not an Echea project"), "{detail}");
    assert_eq!(t.title().0, "Tune");
    // Edits are still recorded in the project that stayed open.
    t.click(62, 4);
    drop(t);
    folder.start().press("“Tune”", "Restore");
}

#[test]
fn a_damaged_project_opens_as_a_copy() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 4);
    t.click(64, 8);
    let path = folder.join("Tune.echea");
    t.save_as(path.clone());
    t.command('n', false);
    let file = path.join("project.json");
    let damaged = fs::read_to_string(&file)
        .unwrap()
        .replace(r#""pitch": 64"#, r#""pitch": 640"#);
    fs::write(&file, &damaged).unwrap();
    t.open(path.clone());
    let detail = t.press("could not be used", "OK");
    assert!(detail.contains("Note 2"), "{detail}");
    assert!(detail.contains("has not been changed"), "{detail}");
    assert_eq!(t.notes(), [(60, 4, 1)]);
    assert_eq!(t.title(), ("Untitled".into(), false));
    // It cannot replace the original.
    t.command('s', false);
    t.choose_place(Some(path.clone()));
    t.press("another name", "OK");
    // Even the copy is safe from a crash.
    drop(t);
    assert_eq!(fs::read_to_string(&file).unwrap(), damaged);
    let mut t = folder.start();
    t.press("unsaved song", "Restore");
    assert_eq!(t.notes(), [(60, 4, 1)]);
    // The restored copy cannot replace it either.
    t.command('s', false);
    t.choose_place(Some(path.clone()));
    t.press("another name", "OK");
    t.save_as(folder.join("Repaired.echea"));
    assert_eq!(fs::read_to_string(&file).unwrap(), damaged);
}

#[test]
fn opening_stops_the_sound_and_ends_a_drag() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 0);
    t.save_as(folder.join("Tune.echea"));
    t.key(Key::Space);
    t.command('n', false);
    assert!(!t.studio.is_playing());
    t.listen(20_000);
    assert_eq!(t.listen(200_000), 0.0);
    t.open(folder.join("Tune.echea"));
    // Delete must not remove a note that only had the same number.
    t.key(Key::Delete);
    assert_eq!(t.notes(), [(60, 0, 1)]);
}

#[test]
fn songs_can_be_written_without_a_private_folder() {
    let folder = Folder::new();
    // Something else is where the folder should be.
    fs::write(folder.join("Data"), "").unwrap();
    let mut t = folder.start();
    t.nothing_asked();
    assert!(t.status().contains("not safe"), "{}", t.status());
    t.click(60, 4);
    t.save_as(folder.join("Tune.echea"));
    assert!(!t.status().contains("not safe"), "{}", t.status());
    t.click(64, 4);
    drop(t);
    let mut t = folder.start();
    t.open(folder.join("Tune.echea"));
    t.press("“Tune”", "Restore");
    assert_eq!(t.notes().len(), 2);
}

#[test]
fn closing_without_a_question_keeps_unsaved_edits() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 4);
    t.studio.close(&mut t.text);
    drop(t);
    let mut t = folder.start();
    t.press("unsaved song", "Restore");
    t.save_as(folder.join("Tune.echea"));
    t.studio.close(&mut t.text);
    drop(t);
    assert_eq!(folder.private(), 0);
    folder.start().nothing_asked();
}

#[test]
fn an_unsaved_song_survives_a_damaged_song_file() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 4);
    drop(t);
    let song = folder.join("Data/Unsaved/1/Untitled.echea/project.json");
    fs::write(&song, [0; 100]).unwrap();
    let mut t = folder.start();
    t.press("unsaved song", "Restore");
    t.nothing_asked();
    assert_eq!(t.notes(), [(60, 4, 1)]);
}

#[test]
fn an_unsaved_song_that_cannot_be_restored_is_kept_and_reported_once() {
    let folder = Folder::new();
    for name in ["1.echea", "2.echea"] {
        let mut t = folder.start();
        t.click(60, 4);
        folder.crash(t);
        let journal = folder.join("Data/Unsaved/1/Untitled.echea/journal.log");
        let damaged = fs::read_to_string(&journal).unwrap().replacen('{', "[", 1);
        fs::write(&journal, &damaged).unwrap();
        let mut t = folder.start();
        let detail = t.press("could not be restored", "OK");
        assert!(detail.contains(name), "{detail}");
        let kept = folder.join("Data/Damaged").join(name).join("journal.log");
        assert_eq!(fs::read_to_string(kept).unwrap(), damaged);
        t.quit();
        drop(t);
        folder.start().nothing_asked();
    }
}

#[test]
fn a_damaged_song_that_cannot_be_moved_is_still_reported() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 4);
    folder.crash(t);
    let song = folder.join("Data/Unsaved/1/Untitled.echea");
    let journal = song.join("journal.log");
    let damaged = fs::read_to_string(&journal).unwrap().replacen('{', "[", 1);
    fs::write(&journal, &damaged).unwrap();
    // A file is in the way of the folder for damaged songs.
    fs::write(folder.join("Data/Damaged"), "").unwrap();
    for _ in 0..2 {
        let mut t = folder.start();
        let detail = t.press("could not be restored", "OK");
        // Compared as paths, because Windows has two ways to write one.
        assert_eq!(detail.lines().last().map(PathBuf::from), Some(song.clone()));
        t.quit();
        drop(t);
        assert_eq!(fs::read_to_string(&journal).unwrap(), damaged);
    }
}

#[test]
fn another_windows_song_is_never_tidied_away() {
    let folder = Folder::new();
    let mut a = folder.start();
    a.click(60, 4);
    // Without this, a window that is starting could be taken for an old one.
    fs::remove_file(folder.join("Data/Unsaved/1/lock")).unwrap();
    folder.start().nothing_asked();
    a.click(62, 4);
    drop(a);
    let mut t = folder.start();
    t.press("unsaved song", "Restore");
    assert_eq!(t.notes().len(), 2);
}

#[test]
fn the_warning_stays_while_unsaved_songs_cannot_be_kept() {
    let folder = Folder::new();
    fs::write(folder.join("Data"), "").unwrap();
    let mut t = folder.start();
    t.click(60, 4);
    t.save_as(folder.join("Tune.echea"));
    t.command('n', false);
    t.click(62, 4);
    assert!(t.status().contains("not safe"), "{}", t.status());
    // Once there is a place for them, the next edit makes the song safe.
    fs::remove_file(folder.join("Data")).unwrap();
    t.click(64, 4);
    assert!(!t.status().contains("not safe"), "{}", t.status());
    drop(t);
    let mut t = folder.start();
    t.press("unsaved song", "Restore");
    assert_eq!(t.notes(), [(62, 4, 1), (64, 4, 1)]);
}

#[test]
fn closing_without_a_question_makes_a_last_attempt_to_keep_the_song() {
    let folder = Folder::new();
    fs::write(folder.join("Data"), "").unwrap();
    let mut t = folder.start();
    t.click(60, 4);
    fs::remove_file(folder.join("Data")).unwrap();
    t.studio.close(&mut t.text);
    drop(t);
    folder.start().press("unsaved song", "Restore");
}

#[test]
fn a_song_the_user_did_not_want_is_not_offered_again() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 4);
    t.studio.ask_to_quit(&mut t.text);
    t.press("“Untitled”", "Don’t Save");
    assert_eq!(t.studio.next_request(), Some(Request::Quit));
    // The window does this whenever it closes.
    t.studio.close(&mut t.text);
    drop(t);
    assert_eq!(folder.private(), 0);
}

#[cfg(unix)]
#[test]
fn a_song_is_safe_when_its_project_is_deleted_or_moved() {
    let folder = Folder::new();
    let place = folder.join("Tune.echea");
    let moved = folder.join("Moved.echea");
    let start = |folder: &Folder| {
        let mut t = folder.start();
        t.click(60, 4);
        t.save_as(place.clone());
        t
    };

    // Deleted. The next edit is kept elsewhere.
    let mut t = start(&folder);
    fs::remove_dir_all(&place).unwrap();
    t.click(62, 4);
    assert!(t.status().contains("moved or deleted"), "{}", t.status());
    assert_eq!(t.title(), ("Untitled".into(), false));
    drop(t);
    let mut t = folder.start();
    t.press("unsaved song", "Restore");
    assert_eq!(t.notes().len(), 2);
    t.save_as(place.clone());
    t.quit();
    drop(t);

    // Deleted, then saved again in the same place.
    let mut t = folder.start();
    t.open(place.clone());
    fs::remove_dir_all(&place).unwrap();
    t.command('s', false);
    t.choose_place(Some(place.clone()));
    t.nothing_asked();
    assert_eq!(t.title(), ("Tune".into(), true));
    assert!(!t.status().contains("moved or deleted"));

    // Moved, then saved where it is now.
    t.click(64, 4);
    fs::rename(&place, &moved).unwrap();
    t.click(65, 4);
    t.save_as(moved.clone());
    assert_eq!(t.title(), ("Moved".into(), true));
    t.quit();
    drop(t);
    let mut t = folder.start();
    t.nothing_asked();
    t.open(moved);
    t.nothing_asked();
    assert_eq!(t.notes().len(), 4);
}

const SOFTNESS: ControlId = ControlId(fq_devices::controls::SOFTNESS.0);

#[test]
fn a_sound_is_the_same_after_saving_quitting_and_opening() {
    let folder = Folder::new();
    let place = folder.join("Tune.echea");
    let render = |song: &Song| {
        let synth = |_, _: &_| Box::new(Synth::new()) as _;
        fq_compiler::render_offline(
            song,
            &fq_compiler::Sounds::default(),
            0,
            synth,
            48_000,
            256,
            48_000,
        )
        .unwrap()
    };
    let mut t = folder.start();
    t.click(60, 0);
    t.show_sound_tab();
    let plain = render(t.studio.song());
    t.choose_preset(2);
    t.turn(t.dial(SOFTNESS), 37.0);
    let sound = render(t.studio.song());
    assert!(sound != plain);
    t.save_as(place.clone());
    t.quit();
    drop(t);
    let mut t = folder.start();
    t.open(place);
    assert!(render(t.studio.song()) == sound);
}

#[test]
fn the_last_song_opens_with_its_own_sound() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 0);
    t.show_sound_tab();
    t.choose_preset(2);
    t.turn(t.dial(SOFTNESS), 37.0);
    let song = t.studio.song().clone();
    t.save_as(folder.join("Tune.echea"));
    t.quit();
    drop(t);
    let mut t = folder.launch();
    assert_eq!(*t.studio.song(), song);
    let studio = &mut t.studio;
    let track = studio.tracks.chosen;
    let changed = studio
        .sound_panel
        .show(&mut studio.tree, &song, track, |_| Default::default());
    assert!(!changed, "the panel showed another sound");
    t.key(Key::Space);
    let heard = t.device.record(24_000);
    let render = |song| {
        let synth = |_, _: &_| Box::new(Synth::new()) as _;
        fq_compiler::render_offline(
            song,
            &fq_compiler::Sounds::default(),
            0,
            synth,
            48_000,
            256,
            24_000,
        )
        .unwrap()
    };
    assert!(heard == render(&song));
    let mut plain = Song::default();
    let clip = plain.tracks().next().unwrap().1.clips().next().unwrap().0;
    let (_, note) = song.notes().next().unwrap();
    plain
        .apply(Command::AddNote(clip, plain.new_note_id(), note))
        .unwrap();
    assert!(heard != render(&plain));
}

#[test]
fn a_crash_loses_no_change_to_the_sound() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.show_sound_tab();
    t.choose_preset(1);
    t.turn(t.dial(SOFTNESS), 40.0);
    t.choose_preset(2);
    t.undo();
    t.turn(t.dial(SOFTNESS), -10.0);
    let song = t.studio.song().clone();
    assert!(
        t.sound()
            .preset()
            .is_some_and(|preset| preset != PresetId(0))
    );
    folder.crash(t);
    let mut t = folder.start();
    t.press("unsaved song", "Restore");
    assert_eq!(*t.studio.song(), song);

    // Saved, and then the project's folder goes, so the song starts a new journal.
    let place = folder.join("Tune.echea");
    t.save_as(place.clone());
    fs::remove_dir_all(&place).unwrap();
    t.show_sound_tab();
    t.turn(t.dial(SOFTNESS), 5.0);
    assert!(t.status().contains("moved or deleted"), "{}", t.status());
    let song = t.studio.song().clone();
    folder.crash(t);
    let mut t = folder.start();
    t.press("unsaved song", "Restore");
    assert_eq!(*t.studio.song(), song);
}

/// Saves one note as "Tune", then quits.
fn with_a_last_song() -> Folder {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 4);
    t.save_as(folder.join("Tune.echea"));
    t.quit();
    folder
}

#[test]
fn the_last_song_opens_again() {
    let folder = with_a_last_song();
    let mut t = folder.launch();
    t.nothing_asked();
    assert_eq!(t.title(), ("Tune".into(), true));
    assert_eq!(t.shown_name(), "Tune");
    assert_eq!(t.notes(), [(60, 4, 1)]);
    assert!(!t.undo(), "opening is not an edit");
    t.key(Key::Space);
    t.listen(24_000);
    assert!(t.listen(4_800) > 0.05);
    // An empty new song is not worth coming back to.
    t.command('n', false);
    t.quit();
    drop(t);
    assert_eq!(folder.launch().title().0, "Tune");
}

#[test]
fn the_latest_song_saved_or_opened_is_the_last_song() {
    let folder = with_a_last_song();
    let mut t = folder.launch();
    t.save_as(folder.join("Copy.echea"));
    t.quit();
    drop(t);
    let mut t = folder.launch();
    assert_eq!(t.title().0, "Copy");
    t.open(folder.join("Tune.echea"));
    t.nothing_asked();
    // Even if the app does not close properly.
    drop(t);
    assert_eq!(folder.launch().title().0, "Tune");
    let mut names = fs::read_dir(folder.join("Data")).unwrap();
    assert!(names.all(|name| name.unwrap().file_name() != "last-song.txt.new"));
}

#[test]
fn a_last_song_that_has_gone_is_explained_once() {
    let folder = with_a_last_song();
    let place = folder.join("Tune.echea");
    once_closed(|| fs::rename(&place, folder.join("Moved.echea")));
    let mut t = folder.launch();
    let detail = t.press("“Tune” could not be opened", "OK");
    assert!(detail.contains("moved, renamed or deleted"), "{detail}");
    assert!(detail.contains(place.to_str().unwrap()), "{detail}");
    t.nothing_asked();
    assert_eq!((t.title().0, t.notes()), ("Untitled".into(), vec![]));
    t.quit();
    drop(t);
    folder.launch().nothing_asked();
}

#[test]
fn a_last_song_that_cannot_be_read_is_explained_once() {
    let newer = r#"{"format": "freequency", "version": 1000}"#;
    for (text, reason) in [(newer, "newer version"), ("{}", "not an Echea project")] {
        let folder = with_a_last_song();
        let place = folder.join("Tune.echea");
        fs::write(place.join("project.json"), text).unwrap();
        let mut t = folder.launch();
        let detail = t.press("“Tune” could not be opened", "OK");
        assert!(detail.contains(reason), "{detail}");
        assert!(detail.contains(place.to_str().unwrap()), "{detail}");
        t.nothing_asked();
        assert_eq!(t.notes(), []);
        t.quit();
        drop(t);
        folder.launch().nothing_asked();
    }
}

#[test]
fn a_damaged_last_song_opens_as_a_copy_once() {
    // Edits that were never saved no longer match a damaged song, so they stay in
    // the original for someone to repair.
    for unsaved in [false, true] {
        let folder = with_a_last_song();
        if unsaved {
            let mut t = folder.launch();
            t.click(64, 8);
        }
        let file = folder.join("Tune.echea/project.json");
        let text = fs::read_to_string(&file).unwrap();
        let damaged = text.replace(r#""tempo": 120.0"#, r#""tempo": 0.0"#);
        assert_ne!(damaged, text);
        fs::write(&file, &damaged).unwrap();
        let journal = || fs::read_to_string(folder.join("Tune.echea/journal.log")).ok();
        let edits = journal();
        assert_eq!(edits.is_some(), unsaved);
        let mut t = folder.launch();
        let detail = t.press("could not be used", "OK");
        assert!(detail.contains("tempo"), "{detail}");
        t.nothing_asked();
        assert_eq!(t.title().0, "Untitled");
        assert_eq!(t.notes(), [(60, 4, 1)]);
        assert_eq!(folder.last_song(), "");
        t.studio.ask_to_quit(&mut t.text);
        if let Some(request) = t.studio.next_request()
            && request != Request::Quit
        {
            t.reply(Reply::Button(2)); // Don't save.
        }
        drop(t);
        let mut t = folder.launch();
        t.nothing_asked();
        assert_eq!(t.notes(), []);
        assert_eq!(fs::read_to_string(&file).unwrap(), damaged);
        assert_eq!(journal(), edits);
    }
}

#[test]
fn opening_a_damaged_song_does_not_change_the_last_song() {
    let folder = with_a_last_song();
    let mut t = folder.launch();
    t.save_as(folder.join("Damaged.echea"));
    t.open(folder.join("Tune.echea"));
    let file = folder.join("Damaged.echea/project.json");
    let text = fs::read_to_string(&file).unwrap();
    fs::write(&file, text.replace(r#""pitch": 60"#, r#""pitch": 600"#)).unwrap();
    t.open(folder.join("Damaged.echea"));
    t.press("could not be used", "OK");
    assert!(folder.last_song().ends_with("Tune.echea"));
}

#[test]
fn unsaved_edits_are_asked_about_before_the_last_song_opens() {
    for (button, notes) in [("Restore", 2), ("Not Now", 0), ("Discard Changes", 1)] {
        let folder = with_a_last_song();
        let mut t = folder.launch();
        t.click(64, 8);
        drop(t); // A crash.
        let mut t = folder.launch();
        t.press("“Tune”", button);
        t.nothing_asked();
        assert_eq!(t.notes().len(), notes, "{button}");
    }
}

#[test]
fn the_last_song_follows_an_untitled_one_that_is_not_wanted_now() {
    for (button, name) in [
        ("Restore", "Untitled"),
        ("Not Now", "Tune"),
        ("Discard Song", "Tune"),
    ] {
        let folder = with_a_last_song();
        let mut t = folder.launch();
        t.command('n', false);
        t.click(64, 8);
        drop(t); // A crash.
        let mut t = folder.launch();
        t.press("unsaved song", button);
        t.nothing_asked();
        assert_eq!(t.title().0, name, "{button}");
    }
}

#[test]
fn edits_made_before_a_question_is_answered_are_kept() {
    let folder = with_a_last_song();
    let mut t = folder.launch();
    t.command('n', false);
    t.click(64, 8);
    drop(t); // A crash.
    let mut t = folder.launch();
    t.click(67, 12);
    t.press("unsaved song", "Not Now");
    assert_eq!(t.notes(), [(67, 12, 1)]);
}

#[test]
fn a_second_window_starts_empty_and_says_nothing() {
    let folder = with_a_last_song();
    let first = folder.launch();
    let mut second = folder.launch();
    second.nothing_asked();
    assert_eq!(
        (second.title().0, second.notes()),
        ("Untitled".into(), vec![])
    );
    assert!(folder.last_song().ends_with("Tune.echea"));
    assert_eq!(first.title().0, "Tune");
}

#[test]
fn unsaved_edits_that_only_the_last_song_knows_of_are_asked_about() {
    for (button, notes) in [("Restore", 2), ("Not Now", 0), ("Discard Changes", 1)] {
        let folder = with_a_last_song();
        let mut t = folder.launch();
        t.click(64, 8);
        folder.crash(t);
        // Nothing else says that a window crashed.
        fs::remove_dir_all(folder.join("Data/Unsaved")).unwrap();
        let mut t = folder.launch();
        t.press("“Tune”", button);
        t.nothing_asked();
        assert_eq!(t.notes().len(), notes, "{button}");
    }
}

/// The app has no list of tracks yet, but songs can have several.
#[test]
fn a_song_with_two_tracks_shows_the_first_and_plays_both() {
    let folder = Folder::new();
    let path = folder.join("Two.echea");
    let mut song = Song::default();
    // The new track goes first, so its clip is not the one that a new song has.
    let clip = song.new_clip_id();
    let track = Track::new(song.new_track_info(), song.new_device_id());
    let track = Box::new(track.with_clip(clip, two_bars()));
    song.apply(Command::AddTrack(song.new_track_id(), 0, track))
        .unwrap();
    let other = song.tracks().last().unwrap().1.clips().next().unwrap().0;
    let hidden = Note {
        pitch: 60,
        start: 0,
        length: song.loop_length(),
        velocity: 100,
    };
    let add = Command::AddNote(other, song.new_note_id(), hidden);
    song.apply(add).unwrap();
    create(&path, &song).unwrap().close().unwrap();

    let mut t = folder.start();
    t.open(path.clone());
    t.nothing_asked();
    t.key(Key::Space);
    assert!(t.listen(48_000) > 0.05, "the hidden track is heard");
    t.key(Key::Space);
    // The hidden note is not in the way, and does not change.
    t.click(60, 0);
    let count = |t: &Test, clip| t.studio.song().clip(clip).unwrap().notes().count();
    assert_eq!((count(&t, clip), count(&t, other)), (1, 1));
    t.key(Key::Space);
    t.listen(4_800);
    assert!(t.listen(4_800) > 0.05);
    let edited = t.studio.song().clone();
    t.command('s', false);
    t.quit();
    drop(t);
    assert_eq!(Project::open(&path).unwrap().song, edited);
}

#[cfg(unix)]
#[test]
fn a_last_song_without_permission_is_explained_once() {
    use std::os::unix::fs::PermissionsExt;
    // The first cannot be read. The second opens as a copy, because nothing can be
    // written there.
    for (name, mode, title, notes) in [
        (
            "Tune.echea/project.json",
            0o000,
            "“Tune” could not be opened",
            0,
        ),
        ("Tune.echea", 0o555, "could not be used", 1),
    ] {
        let folder = with_a_last_song();
        let place = folder.join("Tune.echea");
        let locked = folder.join(name);
        let before = fs::metadata(&locked).unwrap().permissions();
        fs::set_permissions(&locked, fs::Permissions::from_mode(mode)).unwrap();
        if fs::read(place.join("project.json")).is_ok()
            && fs::write(place.join("probe"), "").is_ok()
        {
            return; // This user may do anything.
        }
        let mut t = folder.launch();
        let detail = t.press(title, "OK");
        if notes == 0 {
            assert!(detail.contains(place.to_str().unwrap()), "{detail}");
        }
        t.nothing_asked();
        assert_eq!((t.title().0, t.notes().len()), ("Untitled".into(), notes));
        assert_eq!(folder.last_song(), "");
        drop(t);
        fs::set_permissions(&locked, before).unwrap();
    }
}

/// The app cannot make other clips yet, but it can open a song that has them. Each track
/// plays only its first clip. That of the first track is shown and recorded into.
#[test]
fn songs_with_other_clips_can_be_used_without_losing_notes() {
    let note = |pitch, start, length| Note {
        pitch,
        start,
        length,
        velocity: 100,
    };
    let clip = |start, bars, first: u64, notes: &[Note]| {
        let clip = Clip::new(ClipTimes::new(bar_start(start), bar_start(bars)));
        clip.with_notes((first..).map(NoteId::new).zip(notes.iter().copied()))
    };
    let track = |device| Track::new(Song::default().new_track_info(), DeviceId::new(device));
    let none = || track(0);
    let several = || {
        let first = clip(0, 1, 0, &[note(60, 0, STEP)]);
        let second = clip(3, 2, 10, &[note(62, 0, STEP)]);
        let clips = track(1).with_clip(ClipId::new(9), second);
        clips.with_clip(ClipId::new(3), first)
    };
    // One goes on past the loop, one starts after it, and one only just ends in it.
    let long = || {
        let notes = [
            note(60, STEP, bar_start(3)),
            note(64, bar_start(2), bar_start(1)),
            note(67, bar_start(2) - STEP, STEP),
        ];
        let clip = clip(5, 4, 20, &notes);
        track(2).with_clip(ClipId::new(20), clip)
    };
    type Make<'a> = &'a dyn Fn() -> Track;
    let kinds: [Make; 3] = [&none, &several, &long];
    // Each is first in the list once.
    for first in 0..3 {
        let folder = Folder::new();
        let mut song = Song::with_track(TrackId::new(0), kinds[first]()).unwrap();
        for i in 1..3 {
            let track = Box::new(kinds[(first + i) % 3]());
            let add = Command::AddTrack(TrackId::new(i as u64), i, track);
            song.apply(add).unwrap();
        }
        let range = LoopRange {
            start: bar_start(1),
            length: bar_start(2),
            on: false,
        };
        song.apply(Command::SetLoop(range)).unwrap();
        let path = folder.join("Clips.echea");
        create(&path, &song).unwrap().close().unwrap();

        let mut t = folder.start();
        t.open(path.clone());
        t.nothing_asked();
        assert_eq!(*t.studio.song(), song);
        let clip = song.first_clip(TrackId::new(0));
        if clip.is_some() {
            // The cursor is not in the third one's.
            t.click_clip(0);
        }
        let shown = clip.map_or(0, |(_, clip)| clip.notes().count());
        assert_eq!(t.on_screen().len(), shown);

        // Whichever is shown, every clip is heard where it is. These are six bars.
        const FRAMES: usize = 576_000;
        let synth = |_, _: &_| Box::new(Synth::new()) as _;
        let expected = fq_compiler::render_offline(
            &song,
            &fq_compiler::Sounds::default(),
            0,
            synth,
            48_000,
            256,
            FRAMES,
        );
        t.key(Key::Space);
        assert!(t.device.record(FRAMES) == expected.unwrap(), "{first}");
        t.key(Key::Space);

        // Drawing, with the pointer and the keyboard.
        t.click(72, 8);
        t.key(Key::Enter);
        // Every note that is shown can be pulled about.
        t.drag(t.point(60, 1, 0.5), t.point(65, 9, 0.5));
        t.drag(t.point(60, 0, 0.5), t.point(60, 31, 0.5));
        t.undo();
        t.redo();
        // Recording.
        t.command_shift_k();
        t.shortcut('r');
        t.tap('a');
        t.tap('d');
        t.key(Key::Space);
        let edited = t.studio.song().clone();
        assert!(edited.notes().count() > song.notes().count(), "{first}");
        // No note is lost, and nothing else changes.
        for (id, before) in song.notes() {
            let after = edited.note(id).expect("a note is lost");
            // The one that was on screen, or that recording went into.
            let first_track = song.track(TrackId::new(0)).unwrap();
            let is_shown = first_track
                .clips()
                .any(|(_, clip)| clip.notes().any(|(n, _)| n == id));
            assert!(is_shown || after == before);
        }
        for (one, other) in song.tracks().zip(edited.tracks()) {
            let times = |track: &Track| -> Vec<_> {
                let clips = track.clips().map(|(id, clip)| (id, clip.times()));
                clips.collect()
            };
            // Recording may add a clip where there was none, but moves no other.
            let after = times(other.1);
            // A note past a part's end makes it longer, and nothing else changes.
            let kept = |(id, old): &(ClipId, ClipTimes)| {
                after.iter().any(|(other, new)| {
                    other == id && new.start == old.start && new.length >= old.length
                })
            };
            assert!(times(one.1).iter().all(kept));
        }

        t.export();
        t.export_to(folder.join("Clips.wav"));
        t.finish();
        t.nothing_asked();
        assert!(folder.join("Clips.wav").exists());

        t.command('s', false);
        t.nothing_asked();
        t.quit();
        drop(t);
        let opened = Project::open(&path).unwrap();
        assert_eq!(opened.problems, [""; 0]);
        assert_eq!((opened.song, opened.unsaved), (edited, None));
    }
}

#[test]
fn a_crash_brings_clips_back() {
    let folder = Folder::new();
    let mut t = folder.start();
    let song = t.studio.song().clone();
    let track = song.tracks().next().unwrap().0;
    let times = ClipTimes::new(bar_start(3), bar_start(1));
    let new = Clip::new(times).with_notes([(
        song.new_note_id(),
        Note {
            pitch: 60,
            start: 0,
            length: STEP,
            velocity: 100,
        },
    )]);
    let clip = song.new_clip_id();
    t.studio.apply(Command::AddClip(track, clip, Box::new(new)));
    let edited = t.studio.song().clone();
    assert_ne!(edited, song);
    // The app writes edits down after each event.
    t.key(Key::Left);
    folder.crash(t);
    let mut t = folder.start();
    t.press("unsaved song", "Restore");
    assert_eq!(*t.studio.song(), edited);
}

/// The app always repeats two bars for now, but a song can say otherwise.
#[test]
fn songs_with_other_loops_can_be_used() {
    for length in [
        STEP,
        STEP + 1,
        bar_start(3) - 7,
        bar_start(100),
        Song::LONGEST,
    ] {
        let folder = Folder::new();
        let mut song = Song::default();
        let range = LoopRange {
            start: 0,
            length,
            on: true,
        };
        song.apply(Command::SetLoop(range)).unwrap();
        let note = Note {
            pitch: 60,
            start: 0,
            length: STEP / 2,
            velocity: 100,
        };
        let clip = song.first_clip(TrackId::new(0)).unwrap().0;
        song.apply(Command::AddNote(clip, NoteId::new(0), note))
            .unwrap();
        let path = folder.join("Loop.echea");
        create(&path, &song).unwrap().close().unwrap();
        let mut t = folder.start();
        t.open(path);
        t.nothing_asked();
        t.key(Key::Space);
        assert!(t.listen(4_800) > 0.05, "{length}");
        t.studio.update();
        let mut scene = Scene::default();
        t.studio.paint(&mut scene);
        for key in [Key::End, Key::Enter, Key::Left, Key::Home, Key::Right] {
            t.key(key);
        }
        t.drag(t.point(60, 0, 0.2), t.point(64, 0, 0.9));
        t.command_shift_k();
        t.shortcut('r');
        t.tap('a');
        t.key(Key::Space);
        for (_, note) in t.studio.song().notes() {
            assert!(note.end() <= length.max(bar_start(2)), "{length}: {note:?}");
        }
        assert_eq!(t.studio.song().loop_range(), range);
    }
}

#[test]
fn a_song_without_clips_is_silent() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 0);
    // The click plays the new note once. Let that fade.
    assert!(t.listen(48_000) > 0.05);
    assert_eq!(t.listen(96_000), 0.0);
    t.studio.apply(Command::RemoveClip(ClipId::new(0)));
    t.key(Key::Space);
    assert_eq!(t.listen(48_000), 0.0);
    t.key(Key::Space);
    t.export();
    t.press("nothing to export", "OK");
}

/// What a project's file says about which song it is: its ID, when it was made, and which
/// song it was copied from. The app may have it open.
fn identity(project: &Path) -> [String; 3] {
    let text = fs::read_to_string(project.join("project.json")).unwrap();
    ["song_id", "created", "made_from"].map(|name| {
        let (_, rest) = text.split_once(&format!("\"{name}\": ")).unwrap();
        rest.split_once(",\n").unwrap().0.trim_matches('"').into()
    })
}

/// Where the first window keeps a song that has not been saved.
fn untitled(folder: &Folder) -> PathBuf {
    folder.join("Data/Unsaved/1/Untitled.echea")
}

fn copy_folder(from: &Path, to: &Path) {
    fs::create_dir(to).unwrap();
    for file in fs::read_dir(from).unwrap() {
        let file = file.unwrap();
        // Windows lets nobody read a journal that is open, and Finder copies saved songs.
        if file.file_name() == "project.json" {
            fs::copy(file.path(), to.join(file.file_name())).unwrap();
        }
    }
}

#[test]
fn every_new_song_has_its_own_id() {
    let seconds = || {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        now.unwrap().as_secs()
    };
    let from = seconds();
    // The starter loop, then two empty songs.
    let folder = Folder::new();
    let mut t = folder.launch();
    let mut found = vec![identity(&untitled(&folder))];
    for _ in 0..2 {
        t.command('n', false);
        found.push(identity(&untitled(&folder)));
    }
    let to = seconds();
    for [_, created, made_from] in &found {
        let created: u64 = created.parse().unwrap();
        assert!((from..=to).contains(&created), "{created}");
        assert_eq!(made_from, "null");
    }
    assert!(found[0][0] != found[1][0] && found[1][0] != found[2][0] && found[0][0] != found[2][0]);
}

#[test]
fn the_first_save_keeps_the_id() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 4);
    let first = identity(&untitled(&folder));
    let place = folder.join("Tune.echea");
    t.save_as(place.clone());
    assert_eq!(identity(&place), first);
}

#[test]
fn saving_undoing_and_starting_empty_keep_the_id() {
    let folder = Folder::new();
    let place = folder.join("Tune.echea");
    let mut t = folder.launch();
    let first = identity(&untitled(&folder));
    t.click_on(t.studio.ids.start_empty);
    assert_eq!(identity(&untitled(&folder)), first);
    t.click(60, 4);
    t.save_as(place.clone());
    t.click(62, 4);
    t.undo();
    t.click(64, 4);
    t.command('s', false);
    t.nothing_asked();
    assert_eq!(identity(&place), first);
}

#[test]
fn save_as_makes_another_song() {
    let folder = Folder::new();
    let (place, other) = (folder.join("Tune.echea"), folder.join("Other.echea"));
    let mut t = folder.start();
    t.click(60, 4);
    t.save_as(place.clone());
    let first = identity(&place);

    // A file is in the way, so the open song stays what it was.
    fs::write(folder.join("Taken.echea"), "").unwrap();
    t.command('s', true);
    t.choose_place(Some(folder.join("Taken.echea")));
    t.press("could not be saved", "OK");
    t.click(62, 4);
    t.command('s', false);
    t.nothing_asked();
    assert_eq!(identity(&place), first);

    t.save_as(other.clone());
    let [id, created, made_from] = identity(&other);
    assert_ne!(id, first[0]);
    assert_eq!(created, first[1]);
    assert_eq!(made_from, first[0]);
    assert_eq!(identity(&place), first, "the old one is as it was");
    // The new one is what is open now.
    let copy = [id, created, made_from];
    t.click(64, 4);
    t.command('s', false);
    assert_eq!(identity(&other), copy);
    // A copy of a copy comes from that copy.
    t.save_as(folder.join("Third.echea"));
    assert_eq!(identity(&folder.join("Third.echea"))[2], copy[0]);
}

#[test]
fn save_as_in_the_same_place_keeps_the_id() {
    let folder = Folder::new();
    let place = folder.join("Tune.echea");
    let mut t = folder.start();
    t.click(60, 4);
    t.save_as(place.clone());
    let first = identity(&place);
    t.click(62, 4);
    t.save_as(place.clone());
    assert_eq!(identity(&place), first);
}

#[test]
fn a_copy_of_the_folder_is_the_same_song() {
    let folder = with_a_last_song();
    let (place, copy) = (folder.join("Tune.echea"), folder.join("Tune copy.echea"));
    let first = identity(&place);
    copy_folder(&place, &copy);
    let renamed = folder.join("Renamed.echea");
    fs::rename(&place, &renamed).unwrap();
    for place in [copy, renamed] {
        let mut t = folder.start();
        t.open(place.clone());
        t.click(64, 4);
        t.command('s', false);
        t.nothing_asked();
        assert_eq!(identity(&place), first);
        t.quit();
    }
}

#[test]
fn a_song_whose_folder_goes_keeps_its_id() {
    for is_moved in [false, true] {
        for edits_first in [false, true] {
            let folder = Folder::new();
            let (place, moved) = (folder.join("Tune.echea"), folder.join("Moved.echea"));
            let mut t = folder.start();
            t.click(60, 4);
            t.save_as(place.clone());
            let first = identity(&place);
            if is_moved {
                fs::rename(&place, &moved).unwrap();
            } else {
                fs::remove_dir_all(&place).unwrap();
            }
            if edits_first {
                t.click(62, 4);
                assert_eq!(identity(&untitled(&folder)), first);
            }
            let place = if is_moved { moved } else { place };
            t.save_as(place.clone());
            assert_eq!(identity(&place), first);
        }
    }
}

#[test]
fn a_damaged_song_keeps_its_id_under_another_name() {
    let folder = with_a_last_song();
    let place = folder.join("Tune.echea");
    let first = identity(&place);
    let file = place.join("project.json");
    let text = fs::read_to_string(&file).unwrap();
    fs::write(&file, text.trim_end().strip_suffix('}').unwrap()).unwrap();
    let mut t = folder.start();
    t.open(place);
    t.press("could not be used", "OK");
    let other = folder.join("Repaired.echea");
    t.save_as(other.clone());
    assert_eq!(identity(&other), first);
}

#[cfg(unix)]
#[test]
fn a_song_that_cannot_be_written_to_keeps_its_id_under_another_name() {
    use std::os::unix::fs::PermissionsExt;
    let folder = with_a_last_song();
    let place = folder.join("Tune.echea");
    let first = identity(&place);
    fs::set_permissions(&place, fs::Permissions::from_mode(0o555)).unwrap();
    let is_locked = fs::write(place.join("probe"), "").is_err();
    let mut t = folder.start();
    t.open(place.clone());
    if is_locked {
        t.press("could not be used", "OK");
        let other = folder.join("Mine.echea");
        t.save_as(other.clone());
        assert_eq!(identity(&other), first);
    }
    fs::set_permissions(&place, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn a_recovered_song_keeps_its_id() {
    // Not saved yet, and its own file may be damaged too.
    for damage in [false, true] {
        let folder = Folder::new();
        let mut t = folder.start();
        t.click(60, 4);
        let first = identity(&untitled(&folder));
        folder.crash(t);
        if damage {
            fs::write(untitled(&folder).join("project.json"), [0; 100]).unwrap();
        }
        let mut t = folder.start();
        t.press("unsaved song", "Restore");
        t.nothing_asked();
        t.save_as(folder.join("Tune.echea"));
        assert_eq!(identity(&folder.join("Tune.echea")), first);

        // Saved, with edits since.
        t.click(62, 4);
        folder.crash(t);
        let mut t = folder.start();
        t.press("“Tune”", "Restore");
        t.click(64, 4);
        t.command('s', false);
        assert_eq!(identity(&folder.join("Tune.echea")), first);
    }
}

/// Everything that one event does comes back, or none of it.
#[test]
fn a_crash_never_leaves_part_of_an_action() {
    let folder = Folder::new();
    let mut t = folder.launch();
    let mut shown = vec![t.studio.song().clone()];
    let up = |point| Event::PointerUp { point };
    let mut drag = |t: &mut Test, from: [f32; 2], to: [f32; 2]| {
        t.down(from);
        shown.push(t.studio.song().clone());
        let middle = [(from[0] + to[0]) / 2.0, (from[1] + to[1]) / 2.0];
        for event in [
            Event::PointerMove { point: middle },
            Event::PointerMove { point: to },
            up(to),
        ] {
            t.send(event);
            shown.push(t.studio.song().clone());
        }
    };
    // One event that removes everything in the starter loop.
    let rect = t.studio.tree.rect(t.studio.ids.start_empty);
    let button = [rect.x + rect.w / 2.0, rect.y + rect.h / 2.0];
    drag(&mut t, button, button);
    assert_eq!(*t.studio.song(), Song::default());
    // A long note, then a short one moved onto it, which changes both.
    let points = [t.point(64, 4, 0.5), t.point(64, 7, 0.5)];
    drag(&mut t, points[0], points[1]);
    let points = [t.point(62, 6, 0.5), t.point(64, 6, 0.5)];
    drag(&mut t, points[0], points[0]);
    let before = t.notes();
    drag(&mut t, points[0], points[1]);
    let moved = t.notes();
    assert!(
        !moved.contains(&before[0]) && !moved.contains(&before[1]),
        "{moved:?}"
    );
    t.undo();
    shown.push(t.studio.song().clone());
    t.redo();
    shown.push(t.studio.song().clone());
    t.show_sound_tab();
    let rect = t.studio.tree.rect(t.dial(SOFTNESS));
    let dial = [rect.x + rect.w / 2.0, rect.y + rect.h / 2.0];
    let mut last = Vec::new();
    t.down(dial);
    for up in [10.0, 20.0, 30.0] {
        let point = [dial[0], dial[1] - up];
        t.send(Event::PointerMove { point });
        last.push(t.studio.song().clone());
    }
    t.send(up([dial[0], dial[1] - 30.0]));
    last.push(t.studio.song().clone());
    shown.extend(last);
    shown.dedup();
    assert!(shown.len() > 8, "only {} songs", shown.len());
    folder.crash(t);

    let path = untitled(&folder);
    let journal = path.join("journal.log");
    let whole = fs::read(&journal).unwrap();
    let mut place = 0;
    for cut in 0..=whole.len() {
        fs::write(&journal, &whole[..cut]).unwrap();
        let opened = Project::open(&path).unwrap();
        assert_eq!(opened.problems, [""; 0], "cut at {cut}");
        let song = opened.unsaved.unwrap_or(opened.song);
        // Each cut leads to the same song as the one before it, or a later one.
        let later = shown[place..].iter().position(|shown| *shown == song);
        let later = later.unwrap_or_else(|| panic!("cut at {cut}, it was never like this"));
        place += later;
    }
    assert_eq!(place, shown.len() - 1, "the last song comes back");
}

/// Every file in a folder and below, with what it holds. Locks hold nothing, and an app
/// that looks at one makes it.
fn contents(folder: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    let mut found = std::collections::BTreeMap::new();
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(contents(&path));
        } else if path.file_name().is_some_and(|name| name != "lock") {
            let bytes = fs::read(&path).unwrap();
            found.insert(path, bytes);
        }
    }
    found
}

#[test]
fn unsaved_work_from_before_the_rename_is_left_as_it_is() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 4);
    folder.crash(t);
    let private = folder.join("Data/Unsaved/1");
    once_closed(|| {
        fs::rename(
            private.join("Untitled.echea"),
            private.join("Untitled.freeq"),
        )
    });
    let before = contents(&private);
    for _ in 0..2 {
        let mut t = folder.start();
        t.nothing_asked();
        t.quit();
        drop(t);
        assert_eq!(contents(&private), before);
    }

    // A new ending brings it back, as the only unsaved song.
    once_closed(|| {
        fs::rename(
            private.join("Untitled.freeq"),
            private.join("Untitled.echea"),
        )
    });
    let mut t = folder.start();
    t.press("unsaved song", "Restore");
    assert_eq!(t.notes(), [(60, 4, 1)]);
}

#[test]
fn a_song_from_before_the_rename_is_not_opened_or_changed() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 4);
    t.save_as(folder.join("Tune.echea"));
    let notes = t.notes();
    t.quit();
    drop(t);
    let (old, new) = (folder.join("Tune.freeq"), folder.join("Tune.echea"));
    once_closed(|| fs::rename(&new, &old));
    let before = contents(&old);

    // It was the last song, as it would be after updating.
    fs::write(
        folder.join("Data/last-song.txt"),
        old.to_str().unwrap().as_bytes(),
    )
    .unwrap();
    let mut t = folder.launch();
    let detail = t.press("“Tune” could not be opened", "OK");
    assert!(detail.contains("before the app was renamed"), "{detail}");
    t.nothing_asked();
    assert_eq!(t.title().0, "Untitled");

    t.open(old.clone());
    let detail = t.press("could not be opened", "OK");
    assert!(detail.contains("before the app was renamed"), "{detail}");
    assert_eq!(t.title().0, "Untitled");
    t.quit();
    drop(t);
    assert_eq!(contents(&old), before);
    assert!(!folder.join("Tune.freeq.echea").exists());

    // Nothing in it is different, so a new ending is enough.
    once_closed(|| fs::rename(&old, &new));
    let mut t = folder.start();
    t.open(new);
    t.nothing_asked();
    assert_eq!(t.notes(), notes);
}

#[test]
fn unsaved_edits_to_a_song_from_before_the_rename_are_left_as_they_are() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 4);
    t.save_as(folder.join("Tune.echea"));
    t.click(64, 8);
    folder.crash(t);
    let (old, new) = (folder.join("Tune.freeq"), folder.join("Tune.echea"));
    once_closed(|| fs::rename(&new, &old));
    // The window's private folder points at it, and holds no song of its own.
    let private = folder.join("Data/Unsaved/1");
    once_closed(|| fs::remove_dir_all(private.join("Untitled.echea")));
    fs::write(private.join("project.txt"), old.to_str().unwrap()).unwrap();
    let before = (contents(&old), contents(&private));
    let mut t = folder.start();
    t.nothing_asked();
    t.quit();
    drop(t);
    assert_eq!((contents(&old), contents(&private)), before);
}
