//! Tests that the unfinished instrument is there again.

use std::collections::BTreeMap;

use super::*;

fn open(folder: &Path) -> Shown {
    let mut shown = Shown {
        screen: Screen::new(Some(folder), Box::new(Pretend::default())),
        text: TextSystem::default(),
        size: FIRST,
    };
    shown.wait();
    shown
}

impl Shown {
    /// Until everything has been read.
    pub(super) fn wait(&mut self) {
        let started = Instant::now();
        while self.screen.loader.is_busy() {
            assert!(started.elapsed() < Duration::from_secs(60), "it hangs");
            self.screen.update(Instant::now());
            std::thread::sleep(Duration::from_millis(1));
        }
        self.screen.update(Instant::now());
        self.layout();
    }

    /// As time passes, after something was done.
    fn a_second_later(&mut self) {
        let now = Instant::now();
        self.screen.update(now);
        let due = self.screen.due(now);
        assert!(
            due.is_some_and(|due| due <= Duration::from_secs(1)),
            "{due:?}"
        );
        self.screen.update(now + Duration::from_secs(1));
    }
}

/// What Echea would be given.
fn played(screen: &Screen) -> Vec<(u8, bool, f32, f32, u64)> {
    let song = screen.instrument.song();
    song.recordings()
        .map(|r| (r.key, r.soft, r.cents, r.gain_db, r.sound.frames))
        .collect()
}

#[test]
fn the_instrument_is_there_again_after_a_crash_and_the_files_are_not_changed() {
    let app = Folder::new("keep-app");
    let files = Folder::new("keep-files");
    for (name, bytes) in four() {
        files.write(name, &bytes);
    }
    let before: BTreeMap<_, _> = four()
        .iter()
        .map(|(name, _)| (*name, fs::read(files.path().join(name)).unwrap()))
        .collect();

    let mut shown = open(&app.path());
    shown.drop(&[files.path()]);
    shown.screen.change(Change::Gain(-2.0));
    shown.screen.change(Change::Trim(100, 20_000));
    shown.screen.change(Change::Confirm);
    shown.screen.change(Change::Key(70));
    shown.a_second_later();
    let was = played(&shown.screen);
    // Gone without a word, as in a crash. The dropped files can go too.
    drop(shown);
    for (name, bytes) in &before {
        assert_eq!(&fs::read(files.path().join(name)).unwrap(), bytes);
        fs::remove_file(files.path().join(name)).unwrap();
    }

    let shown = open(&app.path());
    assert_eq!(played(&shown.screen), was);
    assert!(!shown.screen.instrument.can_undo());
}

#[test]
fn a_copy_that_cannot_be_read_is_not_forgotten() {
    let app = Folder::new("keep-lost");
    let files = Folder::new("keep-lost-files");
    let path = files.write("C4.wav", &wav(&sine(60, 0.5)));
    let other = files.write("E4.wav", &wav(&sine(64, 0.5)));
    let mut shown = open(&app.path());
    shown.drop(&[path, other]);
    shown.a_second_later();
    let project = shown.screen.project.clone().unwrap();
    let kept = project.load().unwrap().unwrap().recordings;
    fs::write(project.sounds().join(&kept[0].file), b"spoiled").unwrap();
    drop(shown);

    let mut shown = open(&app.path());
    assert_eq!(shown.screen.instrument.len(), 1);
    assert!(
        shown.screen.status().contains("C4.wav"),
        "{}",
        shown.screen.status()
    );
    shown.screen.change(Change::Gain(1.0));
    shown.a_second_later();
    assert_eq!(project.load().unwrap().unwrap().recordings.len(), 2);
    assert!(project.sounds().join(&kept[0].file).exists());
}

#[test]
fn files_dropped_while_the_instrument_is_still_being_read_are_kept() {
    let app = Folder::new("keep-race-app");
    let files = Folder::new("keep-race-files");
    let first = files.write("C4.wav", &wav(&sine(60, 0.5)));
    let mut shown = open(&app.path());
    shown.drop(&[first]);
    shown.a_second_later();
    drop(shown);

    let mut screen = Screen::new(Some(&app.path()), Box::new(Pretend::default()));
    screen.drop_files(&[files.write("E4.wav", &wav(&sine(64, 0.5)))]);
    // Long enough for both to be read before the window hears of either.
    std::thread::sleep(Duration::from_millis(500));
    let mut shown = Shown {
        screen,
        text: TextSystem::default(),
        size: FIRST,
    };
    shown.wait();
    shown.a_second_later();
    drop(shown);

    let shown = open(&app.path());
    assert_eq!(shown.screen.instrument.len(), 2);
    assert!(shown.screen.lost.is_empty(), "{:?}", shown.screen.lost);
}
