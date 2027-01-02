//! Gets, adds, uses and removes packs, with a pretend server.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
    time::Duration,
};

use fq_format::pack::{self, Changes};
use fq_platform::download::DownloadError;
use fq_ui::tree::Key;

use super::{drop_tests::wav, file_tests::Folder, tests::Test, *};
use crate::{
    drop,
    instruments::Item,
    packs::{self, Act, Fetch},
};

const LIST: &str = "packs.json";

/// A flute and a violin, small enough to read at once.
fn orchestra() -> Vec<u8> {
    let sound = |wave: f32| {
        let samples: Vec<_> = (0..24_000)
            .map(|i| 0.25 * (i as f32 / wave * std::f32::consts::TAU).sin())
            .collect();
        wav(48_000, &samples)
    };
    let map = |name: &str, group: &str| {
        format!(
            r#"{{"name":"{name}","group":"{group}","zones":[{{"file":"060.wav","key":60,
            "w":"loud","cents":0,"gain":0,"loop":[4000,24000]}}]}}"#
        )
        .into_bytes()
    };
    pack::zip(&[
        ("flute-plain/060.wav", sound(200.0)),
        ("flute-plain/map.json", map("Flute, plain", "Woodwind")),
        ("violin-short/060.wav", sound(100.0)),
        (
            "violin-short/map.json",
            map("Solo violin, short", "Strings"),
        ),
    ])
}

/// What the pretend server does when the pack is asked for.
#[derive(Clone, Copy, PartialEq)]
enum Does {
    Send,
    Lose,
    FillTheDisk,
    SendAnother,
    /// Until it is cancelled.
    Stall,
    Hide,
    NoInternet,
}

struct Server {
    does: Mutex<Does>,
    asked: Mutex<Vec<String>>,
}

impl Server {
    fn new(does: Does) -> Arc<Self> {
        Arc::new(Self {
            does: Mutex::new(does),
            asked: Mutex::default(),
        })
    }

    fn set(&self, does: Does) {
        *self.does.lock().unwrap() = does;
    }
}

fn send(to: &Path, bytes: &[u8]) -> Result<(), DownloadError> {
    fs::write(to, bytes).unwrap();
    Ok(())
}

impl Fetch for Server {
    fn fetch(
        &self,
        url: &str,
        to: &Path,
        progress: &AtomicU64,
        cancel: &AtomicBool,
    ) -> Result<(), DownloadError> {
        self.asked.lock().unwrap().push(url.to_owned());
        let does = *self.does.lock().unwrap();
        match does {
            Does::Hide => return Err(DownloadError::NotFound),
            Does::NoInternet => return Err(DownloadError::Offline),
            _ => {}
        }
        let zip = orchestra();
        if url.ends_with(LIST) {
            let hash = pack::sha256(&mut zip.as_slice()).unwrap();
            let list = format!(
                r#"{{"packs":[{{"id":"orchestra","name":"Orchestra","about":"Strings and wind",
                "size":{},"version":1,"url":"https://github.com/x/orchestra.zip",
                "sha256":"{hash}","needs":"0.0.0"}}]}}"#,
                zip.len()
            );
            return send(to, list.as_bytes());
        }
        progress.store(zip.len() as u64 / 2, Ordering::Relaxed);
        match does {
            Does::Lose => {
                fs::write(to, &zip[..zip.len() / 2]).unwrap();
                Err(DownloadError::Offline)
            }
            Does::FillTheDisk => Err(DownloadError::NotKept(std::io::ErrorKind::StorageFull)),
            Does::SendAnother => send(to, &zip[1..]),
            Does::Stall => {
                while !cancel.load(Ordering::Relaxed) {
                    thread::sleep(Duration::from_millis(5));
                }
                Err(DownloadError::Cancelled)
            }
            _ => send(to, &zip),
        }
    }
}

impl Test {
    /// Waits until every thread has done what it was asked.
    fn settle_packs(&mut self) {
        for _ in 0..2_000 {
            self.studio.update();
            if !self.studio.packs.is_busy() && !self.studio.loader.is_busy() {
                self.studio.update();
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("it never finished");
    }

    fn sounds_folder(&mut self, folder: &Folder, server: &Arc<Server>) -> PathBuf {
        let sounds = folder.join("Sounds");
        self.studio.packs.set_fetch(server.clone());
        self.studio.set_sounds_folder(&sounds);
        sounds
    }

    fn recorded_item(&self, name: &str) -> Option<Item> {
        let items = self.studio.packs.items();
        items.into_iter().find(|item| item.name == name)
    }

    fn open_window(&mut self) {
        self.studio.open_packs(&mut self.text);
        self.settle_packs();
    }

    fn press_pack(&mut self, act: Act) {
        let window = self.studio.pack_window;
        let button = window.button(&self.studio.tree, "orchestra", act);
        let button = button.unwrap_or_else(|| panic!("{:?}", self.pack_row()));
        self.resize_to_show();
        self.click_on(button);
    }

    fn resize_to_show(&mut self) {
        let Rect { w, h, .. } = self.studio.tree.rect(self.studio.tree.root());
        self.studio.layout(Size::new(w, h), &mut self.text);
    }

    fn pack_row(&self) -> (String, Vec<&'static str>) {
        let rows = self.studio.pack_window.rows(&self.studio.tree);
        let Some(row) = rows.first() else {
            return Default::default();
        };
        let words = row.buttons.iter().map(|(_, word)| *word).collect();
        (row.status.clone(), words)
    }

    fn pack_note(&self) -> &str {
        self.studio.pack_window.note(&self.studio.tree)
    }

    fn first_track(&self) -> &Track {
        self.studio.song().tracks().next().unwrap().1
    }
}

/// What is in the shared folder.
fn names(sounds: &Path) -> Vec<String> {
    let all = fs::read_dir(sounds).into_iter().flatten().flatten();
    all.map(|one| one.file_name().into_string().unwrap())
        .filter(|name| name != ".lock")
        .collect()
}

#[test]
fn nothing_is_fetched_until_the_window_opens_and_get_adds_the_pack() {
    let folder = Folder::new();
    let mut t = folder.start();
    let server = Server::new(Does::Send);
    let sounds = t.sounds_folder(&folder, &server);
    t.settle_packs();
    assert!(server.asked.lock().unwrap().is_empty());
    t.open_window();
    assert_eq!(server.asked.lock().unwrap().len(), 1);
    assert_eq!(t.pack_row(), (String::new(), vec!["Get"]));
    t.press_pack(Act::Get);
    t.settle_packs();
    assert_eq!(t.pack_row(), ("Added".into(), vec!["Remove"]));
    assert_eq!(names(&sounds), ["orchestra"]);
    assert!(t.recorded_item("Flute, plain").is_some());
    let shown = t.studio.instruments.shown(&t.studio.tree);
    assert!(shown.iter().any(|item| item.name == "Solo violin, short"));
}

#[test]
fn each_thing_that_goes_wrong_leaves_nothing_behind_and_is_said() {
    let folder = Folder::new();
    let mut t = folder.start();
    let server = Server::new(Does::Send);
    let sounds = t.sounds_folder(&folder, &server);
    t.open_window();
    for (does, why) in [
        (Does::Lose, packs::LOST),
        (Does::FillTheDisk, packs::FULL_DISK),
        (Does::SendAnother, packs::WRONG_FILE),
        (Does::Hide, packs::NOT_AVAILABLE),
    ] {
        server.set(does);
        t.press_pack(Act::Get);
        t.settle_packs();
        assert_eq!(t.pack_note(), why);
        assert!(names(&sounds).is_empty(), "{:?}", names(&sounds));
        assert!(t.studio.packs.items().is_empty());
    }
}

#[test]
fn a_download_shows_how_far_it_is_and_can_be_cancelled() {
    let folder = Folder::new();
    let mut t = folder.start();
    let server = Server::new(Does::Send);
    let sounds = t.sounds_folder(&folder, &server);
    t.open_window();
    server.set(Does::Stall);
    t.press_pack(Act::Get);
    // The download has its own thread, which a busy machine can be slow to run.
    for _ in 0..2_000 {
        t.studio.update();
        if t.pack_row().0 != "Downloading, 0%" {
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    let (status, buttons) = t.pack_row();
    assert!(
        status.starts_with("Downloading, ") && status != "Downloading, 0%",
        "{status}"
    );
    assert_eq!(buttons, ["Cancel"]);
    t.press_pack(Act::Cancel);
    t.settle_packs();
    assert_eq!(t.pack_row(), (String::new(), vec!["Get"]));
    assert!(t.pack_note().is_empty() && names(&sounds).is_empty());
}

#[test]
fn without_internet_the_window_says_so_and_added_packs_work() {
    let folder = Folder::new();
    let mut t = folder.start();
    let server = Server::new(Does::NoInternet);
    t.sounds_folder(&folder, &server);
    let file = folder.join("orchestra.zip");
    fs::write(&file, orchestra()).unwrap();
    t.studio.drop_files(vec![file], None);
    t.settle_packs();
    assert!(t.recorded_item("Flute, plain").is_some());
    t.open_window();
    assert_eq!(t.pack_note(), packs::NEEDS_CONNECTION);
    assert_eq!(t.pack_row(), ("Added".into(), vec!["Remove"]));
    // A repository that is not open to everyone.
    server.set(Does::Hide);
    t.studio
        .follow_pack_window(crate::pack_window::Asked::Close);
    t.open_window();
    assert_eq!(t.pack_note(), packs::NOT_AVAILABLE);
}

#[test]
fn a_damaged_pack_that_is_dropped_changes_nothing_and_is_said() {
    let folder = Folder::new();
    let mut t = folder.start();
    let sounds = t.sounds_folder(&folder, &Server::new(Does::Send));
    let file = folder.join("orchestra.zip");
    let zip = orchestra();
    fs::write(&file, &zip[..zip.len() / 2]).unwrap();
    t.studio.drop_files(vec![file], None);
    t.settle_packs();
    assert_eq!(t.status(), packs::NOT_A_PACK);
    assert!(names(&sounds).is_empty() && t.studio.packs.items().is_empty());
}

#[test]
fn an_instrument_plays_and_after_remove_the_song_still_sounds_the_same() {
    let folder = Folder::new();
    let mut t = folder.start();
    let server = Server::new(Does::Send);
    let sounds = t.sounds_folder(&folder, &server);
    t.open_window();
    t.press_pack(Act::Get);
    t.settle_packs();
    t.studio.close_packs();
    let item = t.recorded_item("Flute, plain").unwrap();
    t.studio
        .use_instruments(crate::instruments::Request::Use(item), &mut t.text);
    t.settle_packs();
    t.wait_for_sounds();
    let recorded = t
        .first_track()
        .recorded()
        .cloned()
        .expect("it has the flute");
    assert_eq!(recorded.name, "Flute, plain");
    assert_eq!(t.studio.instruments.lit(&t.studio.tree), Some(item.id));
    // One undo step.
    t.undo();
    assert!(t.first_track().recorded().is_none());
    t.redo();
    assert!(t.first_track().recorded().is_some());

    let tracks = t.studio.song().tracks().count();
    let violin = t.recorded_item("Solo violin, short").unwrap();
    t.studio
        .use_instruments(crate::instruments::Request::Add(violin), &mut t.text);
    t.settle_packs();
    assert_eq!(t.studio.song().tracks().count(), tracks + 1);

    t.open_window();
    t.press_pack(Act::Remove);
    assert_eq!(t.pack_row().1, ["Remove", "Keep"]);
    assert!(!t.studio.packs.items().is_empty(), "it asks first");
    t.press_pack(Act::Removed);
    t.settle_packs();
    assert!(names(&sounds).is_empty() && t.studio.packs.items().is_empty());
    let song = t.studio.song().clone();
    t.save_as(folder.join("Tune.echea"));
    t.quit();
    drop(t);
    let mut t = folder.start();
    t.open(folder.join("Tune.echea"));
    t.wait_for_sounds();
    assert!(t.studio.song() == &song);
    assert_eq!(t.studio.missing_text(), None);
}

#[test]
fn a_pack_file_can_be_chosen_and_escape_closes_the_window() {
    let folder = Folder::new();
    let mut t = folder.start();
    let server = Server::new(Does::NoInternet);
    t.sounds_folder(&folder, &server);
    t.open_window();
    t.resize_to_show();
    t.click_on(t.studio.pack_window.open_button());
    assert_eq!(t.studio.next_request(), Some(Request::ChoosePack));
    let file = folder.join("Downloads (1).zip");
    fs::write(&file, orchestra()).unwrap();
    t.studio.reply(Reply::Path(Some(file)), &mut t.text);
    t.settle_packs();
    assert!(t.recorded_item("Flute, plain").is_some());
    t.key(Key::Escape);
    assert!(!t.studio.shell().is_packs_open());
}

#[test]
fn a_pack_held_over_the_window_says_what_letting_go_does() {
    let t = Test::new();
    let files = drop::Files::new(vec![PathBuf::from("orchestra.zip")]);
    let (_, words) = drop::plan(t.studio.song(), &files, None, true);
    assert_eq!(words, drop::ADDS_PACK);
}

#[test]
fn a_recorded_instrument_can_be_tried_and_given_back() {
    for keep in [false, true] {
        let folder = Folder::new();
        let mut t = folder.start();
        t.resize((1280.0, 800.0));
        t.sounds_folder(&folder, &Server::new(Does::Send));
        t.open_window();
        t.press_pack(Act::Get);
        t.settle_packs();
        t.studio.close_packs();
        t.resize_to_show();
        let before = t.studio.song().clone();
        t.pick_sound("Deep Water");
        t.pick_sound("Flute, plain");
        t.settle_packs();
        assert_eq!(t.first_track().kind(), Track::RECORDED);
        t.key(if keep { Key::Enter } else { Key::Escape });
        if keep {
            assert!(t.undo());
        }
        assert_eq!(t.studio.song(), &before, "{keep}");
        assert!(!t.studio.history.can_undo());
    }
}

#[test]
fn a_recorded_instrument_given_up_before_it_is_read_never_arrives() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.resize((1280.0, 800.0));
    t.sounds_folder(&folder, &Server::new(Does::Send));
    t.open_window();
    t.press_pack(Act::Get);
    t.settle_packs();
    t.studio.close_packs();
    t.resize_to_show();
    let before = t.studio.song().clone();
    t.pick_sound("Flute, plain");
    t.key(Key::Escape);
    t.settle_packs();
    assert_eq!(t.studio.song(), &before);
}

#[test]
fn a_newer_choice_wins_over_a_recorded_instrument_that_is_being_read() {
    for keep in [false, true] {
        let folder = Folder::new();
        let mut t = folder.start();
        t.resize((1280.0, 800.0));
        t.sounds_folder(&folder, &Server::new(Does::Send));
        t.open_window();
        t.press_pack(Act::Get);
        t.settle_packs();
        t.studio.close_packs();
        t.resize_to_show();
        t.pick_sound("Flute, plain");
        if keep {
            t.key(Key::Enter);
        }
        t.pick_sound("Deep Water");
        assert!(!t.status().starts_with("Reading"), "{}", t.status());
        t.settle_packs();
        assert_eq!(t.first_track().kind(), Track::SYNTH, "{keep}");
    }
}

#[test]
fn looking_at_the_list_makes_no_folder() {
    let folder = Folder::new();
    let mut t = folder.start();
    let server = Server::new(Does::Send);
    let sounds = t.sounds_folder(&folder, &server);
    t.open_window();
    assert_eq!(t.pack_row().1, ["Get"]);
    assert!(!sounds.exists());
}

#[test]
fn a_download_waits_for_another_app_and_can_be_cancelled_meanwhile() {
    let folder = Folder::new();
    let mut t = folder.start();
    let server = Server::new(Does::Send);
    let sounds = t.sounds_folder(&folder, &server);
    t.open_window();
    // As another app holds it while it adds a pack.
    let theirs = Changes::wait(&sounds, &AtomicBool::new(false)).unwrap();
    fs::write(sounds.join(".adding-theirs"), b"half").unwrap();
    t.press_pack(Act::Get);
    // The window carries on.
    t.studio.update();
    assert_eq!(t.pack_row().1, ["Cancel"]);
    t.press_pack(Act::Cancel);
    t.settle_packs();
    assert_eq!(names(&sounds), [".adding-theirs"]);
    assert_eq!(t.pack_row().1, ["Get"]);
    drop(theirs);
    t.press_pack(Act::Get);
    t.settle_packs();
    assert!(names(&sounds).contains(&"orchestra".to_owned()));
}

#[test]
fn a_new_track_takes_a_chosen_instrument_of_a_pack_and_the_usual_sound_once_it_has_gone() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.resize((1280.0, 800.0));
    let sounds = t.sounds_folder(&folder, &Server::new(Does::Send));
    let file = folder.join("orchestra.zip");
    fs::write(&file, orchestra()).unwrap();
    t.studio.drop_files(vec![file], None);
    t.settle_packs();
    let flute = t.recorded_item("Flute, plain").unwrap();
    t.studio.choose_new_sound(Some(flute));
    let usual = crate::sound_panel::sound_name(t.first_track());
    let add = |t: &mut Test| {
        t.studio.add_track(Track::SYNTH, &mut t.text);
        t.settle_packs();
    };
    add(&mut t);
    assert_eq!(t.studio.song().tracks().count(), 2);
    assert_eq!(t.current().kind(), Track::RECORDED);
    assert_eq!(t.current().recorded().unwrap().name, "Flute, plain");
    assert!(t.undo(), "one step");
    assert_eq!(t.studio.song().tracks().count(), 1);

    // Another one, which has never been copied into the song, cannot be read.
    let violin = t.recorded_item("Solo violin, short").unwrap();
    t.studio.choose_new_sound(Some(violin));
    let recording = files_in(&sounds).into_iter().find(|path| {
        let violin = path.to_string_lossy().contains("violin-short");
        violin && path.extension().is_some_and(|ending| ending == "wav")
    });
    let recording = recording.expect("the violin has a recording");
    let bytes = fs::read(&recording).unwrap();
    fs::remove_file(&recording).unwrap();
    add(&mut t);
    assert_eq!(t.studio.song().tracks().count(), 2);
    assert_eq!(t.sound_of_chosen(), usual);
    assert!(!t.status().is_empty(), "it says why");
    assert!(t.undo());
    fs::write(&recording, bytes).unwrap();
    t.studio.choose_new_sound(t.recorded_item("Flute, plain"));

    t.open_window();
    t.press_pack(Act::Remove);
    t.press_pack(Act::Removed);
    t.settle_packs();
    t.studio
        .follow_pack_window(crate::pack_window::Asked::Close);
    add(&mut t);
    assert_eq!(t.studio.song().tracks().count(), 2);
    assert_eq!(t.sound_of_chosen(), usual);
    assert!(
        t.status().starts_with("“Flute, plain” is not here"),
        "{}",
        t.status()
    );
}

/// Every file below a folder.
fn files_in(folder: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let paths = entries.map(|entry| entry.path());
    paths
        .flat_map(|path| match path.is_dir() {
            true => files_in(&path),
            false => vec![path],
        })
        .collect()
}

fn own_instrument(sounds: &Path, name: &str, key: u8) {
    let samples: Vec<_> = (0..4_800).map(|i| 0.25 * (i as f32 / 20.0).sin()).collect();
    let zone = pack::OwnZone {
        sound: wav(48_000, &samples),
        key,
        soft: false,
        cents: -2.5,
        gain: 1.5,
    };
    let check = |_: &[u8]| Some((48_000, 4_800));
    pack::install_own(sounds, "my-1", name, "Keys", vec![zone], check).unwrap();
}

#[test]
fn an_instrument_made_meanwhile_shows_when_the_window_comes_forward() {
    let folder = Folder::new();
    let mut t = folder.start();
    let sounds = t.sounds_folder(&folder, &Server::new(Does::Send));
    own_instrument(&sounds, "Neat upright", 60);
    assert!(t.recorded_item("Neat upright").is_none());
    t.studio.set_window_active(true);
    let item = t.recorded_item("Neat upright").unwrap();
    // It is what the instrument maker plays.
    let found = t.studio.packs.find(item.id).unwrap();
    assert_eq!(found.release_ms, 350.0);
    let recorded = found.recorded(vec!["a.wav".into()]);
    let one = &recorded.recordings[0];
    assert_eq!((one.cents, one.gain_db, one.plays_on), (-2.5, 1.5, false));
    assert_eq!((one.key, one.keys, one.repeat), (60, (0, 127), None));
    // It is not among the packs that can be removed here.
    t.open_window();
    assert!(t.studio.packs.rows().iter().all(|row| row.id != "my-1"));

    own_instrument(&sounds, "Neat upright", 62);
    t.studio.set_window_active(true);
    let found = t.studio.packs.find(item.id).unwrap();
    assert_eq!(found.recorded(vec!["a.wav".into()]).recordings[0].key, 62);
    pack::remove(&sounds, "my-1").unwrap();
    t.studio.set_window_active(true);
    assert!(t.recorded_item("Neat upright").is_none());
}

#[test]
fn looking_again_takes_little_time_when_nothing_changed() {
    let folder = Folder::new();
    let mut t = folder.start();
    let sounds = t.sounds_folder(&folder, &Server::new(Does::Send));
    for number in 0..40 {
        let one = sounds.join(format!("my-{number}"));
        fs::create_dir_all(&one).unwrap();
        fs::write(one.join("index.json"), b"{}").unwrap();
    }
    assert!(t.studio.packs.look_again());
    let fastest = (0..20)
        .map(|_| {
            let began = std::time::Instant::now();
            assert!(!t.studio.packs.look_again());
            began.elapsed()
        })
        .min()
        .unwrap();
    println!("looking again at 40 packs took {fastest:?}");
    assert!(fastest < Duration::from_millis(5), "{fastest:?}");
}

#[test]
fn tracks_from_a_midi_file_take_a_chosen_instrument_of_a_pack() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.resize((1280.0, 800.0));
    t.sounds_folder(&folder, &Server::new(Does::Send));
    let file = folder.join("orchestra.zip");
    fs::write(&file, orchestra()).unwrap();
    t.studio.drop_files(vec![file], None);
    t.settle_packs();
    t.studio.choose_new_sound(t.recorded_item("Flute, plain"));
    let before = t.studio.song().clone();
    let note = fq_model::Note {
        pitch: 60,
        start: 0,
        length: fq_time::TICKS_PER_QUARTER,
        velocity: 90,
    };
    let midi = fq_format::midi_file::Midi {
        tempo: None,
        parts: ["One", "Two"]
            .map(|name| fq_format::midi_file::Part {
                name: name.into(),
                drums: false,
                notes: vec![note],
            })
            .into(),
    };
    let path = folder.join("Tune.mid");
    fs::write(&path, fq_format::midi_file::write(&midi).unwrap()).unwrap();
    t.studio.import_midi(&path, None);
    t.settle_packs();
    let tracks: Vec<_> = t.studio.song().tracks().map(|(_, track)| track).collect();
    assert_eq!(tracks.len(), 2);
    for track in tracks {
        assert_eq!(track.recorded().unwrap().name, "Flute, plain");
    }
    assert!(t.undo(), "one step");
    assert_eq!(*t.studio.song(), before);
}
