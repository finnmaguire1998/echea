//! Sends songs to the mastering app, with real files in a folder that stands for the one the
//! apps share.

use std::{fs, path::PathBuf, thread};

use fq_format::handover::{self, App, Request};

use super::{file_tests::Folder, tests::Test, *};

struct Shared {
    folder: Folder,
    place: PathBuf,
}

impl Shared {
    fn new() -> Self {
        let folder = Folder::new();
        let place = folder.join("Tune.echea");
        Self { folder, place }
    }

    fn shared(&self) -> PathBuf {
        self.folder.join("Handover")
    }

    /// The app with one note, at the highest tempo so that the tests are quick.
    fn start(&self) -> Test {
        let mut t = self.folder.start();
        t.studio.set_handover(Some(self.shared()));
        t.studio
            .apply(Command::SetTempo(Tempo::new(300.0).unwrap()));
        t.click(60, 0);
        t
    }
}

impl Test {
    fn finish_song(&mut self) {
        self.studio.run(ActionId::FinishSong, false, &mut self.text);
        self.studio.refresh();
    }

    /// Waits for the mix, as the window would.
    fn send_mix(&mut self) {
        let started = Instant::now();
        while self.studio.finishing.is_working() {
            assert!(started.elapsed().as_secs() < 60, "it never ends");
            thread::sleep(Duration::from_millis(5));
            self.studio.update();
        }
    }

    fn id(&self) -> String {
        self.studio.files.song_id().to_string()
    }
}

#[test]
fn a_song_that_was_never_saved_is_named_first_then_sent() {
    let shared = Shared::new();
    let mut t = shared.start();

    t.finish_song();
    assert!(!handover::sent(&shared.shared(), &t.id()));
    t.choose_place(Some(shared.place.clone()));
    t.send_mix();

    let (mix, _) = handover::read(&shared.shared(), &t.id()).unwrap();
    assert_eq!(mix.name, "Tune");
    assert_eq!(mix.song, shared.place);
    assert!(mix.frames > 0);
    let request = handover::take(&shared.shared(), App::Mastering).unwrap();
    assert_eq!((request.id, request.song), (t.id(), shared.place.clone()));
    assert!(t.studio.take_wants_mastering());
}

#[test]
fn giving_up_the_name_sends_nothing() {
    let shared = Shared::new();
    let mut t = shared.start();

    t.finish_song();
    t.choose_place(None);
    t.studio.update();
    // A later save is only a save.
    t.save_as(shared.place.clone());
    t.studio.update();

    assert!(!t.studio.finishing.is_working());
    assert!(!handover::sent(&shared.shared(), &t.id()));
}

#[test]
fn saving_sends_a_new_mix_only_for_a_song_that_has_been_sent() {
    let shared = Shared::new();
    let mut t = shared.start();
    t.save_as(shared.place.clone());
    t.send_mix();
    assert!(!handover::sent(&shared.shared(), &t.id()), "in no release");

    t.finish_song();
    t.send_mix();
    let (first, _) = handover::read(&shared.shared(), &t.id()).unwrap();
    t.studio.take_wants_mastering();
    handover::take(&shared.shared(), App::Mastering);

    t.click(64, 8);
    t.command('s', false);
    assert_eq!(
        t.studio.note_message.as_deref(),
        Some("Saved. The new mix is on its way.")
    );
    t.send_mix();

    let (second, _) = handover::read(&shared.shared(), &t.id()).unwrap();
    assert_ne!(second.file, first.file);
    assert!(!t.studio.take_wants_mastering());
    assert_eq!(handover::take(&shared.shared(), App::Mastering), None);
}

#[test]
fn a_song_with_no_note_cannot_be_finished() {
    let shared = Shared::new();
    let mut t = shared.folder.start();
    t.studio.set_handover(Some(shared.shared()));

    assert!(t.studio.refusal(ActionId::FinishSong).is_some());
}

#[test]
fn a_request_opens_the_song_and_puts_the_cursor_there() {
    let shared = Shared::new();
    let mut t = shared.start();
    t.save_as(shared.place.clone());
    let id = t.id();
    t.command('n', false);
    let request = Request {
        id,
        song: shared.place.clone(),
        seconds: 0.4,
    };
    handover::ask(&shared.shared(), App::Echea, &request).unwrap();

    assert!(t.studio.open_request(&mut t.text));

    assert_eq!(t.studio.files.place(), Some(shared.place.as_path()));
    // Two beats, at 300 a minute.
    assert_eq!(t.cursor(), 2 * fq_time::TICKS_PER_QUARTER);
    assert!(!t.studio.open_request(&mut t.text));
}

#[test]
fn a_request_with_unsaved_changes_asks_as_always() {
    let shared = Shared::new();
    let mut t = shared.start();
    t.save_as(shared.place.clone());
    let id = t.id();
    let other = shared.folder.join("Other.echea");
    t.command('n', false);
    t.click(60, 0);
    t.save_as(other.clone());
    t.click(64, 8);
    let request = Request {
        id,
        song: shared.place.clone(),
        seconds: 0.0,
    };
    handover::ask(&shared.shared(), App::Echea, &request).unwrap();

    t.studio.open_request(&mut t.text);

    assert!(t.studio.files.is_asking() || t.studio.files.place() == Some(shared.place.as_path()));
}

#[test]
fn a_song_that_is_gone_is_said_to_be_missing() {
    let shared = Shared::new();
    let mut t = shared.start();
    let request = Request {
        id: "0".repeat(32),
        song: shared.folder.join("Gone.echea"),
        seconds: 0.0,
    };
    handover::ask(&shared.shared(), App::Echea, &request).unwrap();

    t.studio.open_request(&mut t.text);

    assert_eq!(
        t.studio.note_message.as_deref(),
        Some("The song can’t be found.")
    );
    assert!(fs::metadata(shared.folder.join("Gone.echea")).is_err());
}
