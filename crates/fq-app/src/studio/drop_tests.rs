//! Drops and chooses sound files as a person would, with real files.

use std::{
    fs,
    path::{Path, PathBuf},
    slice::from_ref,
    thread,
};

use fq_devices::sampler;
use fq_format::Project;
use fq_model::{Chain, ControlId, LoopRange, Note, Pad, PadId, PadInfo, SoundFile, Track, Zone};
use fq_time::bar_start;
use fq_ui::tree::Key;

use super::{
    dropping::TOO_MUCH,
    file_tests::{Folder, create},
    tests::Test,
    *,
};
use crate::{
    drop::{FOLDER, FULL_RACK, NO_PADS_ABOVE, NOWHERE},
    label::Label,
    loader::Trouble,
    sound_panel::{OWN_PITCH, PLAY},
    track_list::{FULL, Landing},
};

const RATE: u32 = 48_000;
/// Longer than the kick.
const AFTER_KICK: usize = 48_000;

/// A short thump that starts and ends at zero.
pub fn kick() -> Vec<f32> {
    tone(0.25, 12_000, 0.02)
}

/// Another sound. It is easy to tell apart.
fn snare() -> Vec<f32> {
    tone(0.25, 9_000, 0.35)
}

fn tone(level: f32, frames: usize, speed: f32) -> Vec<f32> {
    let shape = |i: usize| (i as f32 / frames as f32 * std::f32::consts::PI).sin();
    (0..frames)
        .map(|i| level * shape(i) * (i as f32 * speed).sin())
        .collect()
}

/// A mono WAV that keeps every sample as it is.
pub fn wav(rate: u32, samples: &[f32]) -> Vec<u8> {
    let size = samples.len() as u32 * 4;
    let mut file = Vec::new();
    file.extend(b"RIFF");
    file.extend((36 + size).to_le_bytes());
    file.extend(b"WAVEfmt ");
    file.extend(16_u32.to_le_bytes());
    file.extend(3_u16.to_le_bytes());
    file.extend(1_u16.to_le_bytes());
    file.extend(rate.to_le_bytes());
    file.extend((rate * 4).to_le_bytes());
    file.extend(4_u16.to_le_bytes());
    file.extend(32_u16.to_le_bytes());
    file.extend(b"data");
    file.extend(size.to_le_bytes());
    file.extend(samples.iter().flat_map(|sample| sample.to_le_bytes()));
    file
}

pub fn write(path: &Path, samples: &[f32]) -> PathBuf {
    fs::write(path, wav(RATE, samples)).unwrap();
    path.to_owned()
}

/// Whether this is the same sound, and not louder.
fn is_quieter_copy(heard: &[f32], sound: &[f32]) -> bool {
    let peak = |samples: &[f32]| samples.iter().fold(0.0_f32, |peak, s| peak.max(s.abs()));
    let share = peak(heard) / peak(sound);
    let same = heard.iter().zip(sound);
    (0.05..=1.0).contains(&share)
        && same.fold(0.0_f32, |far, (a, b)| far.max((a - b * share).abs())) < 1e-4
}

impl Test {
    /// Drops files at a point of the window.
    pub fn drop_at(&mut self, files: &[PathBuf], point: Option<[f32; 2]>) {
        for file in files {
            self.studio.hover_file(file.clone());
        }
        self.studio.move_files(point);
        self.studio.layout(self.size, &mut self.text);
        self.studio.drop_files(files.to_vec(), point);
        self.studio.layout(self.size, &mut self.text);
    }

    /// Drops files below the tracks.
    pub fn drop_files(&mut self, files: &[PathBuf]) {
        let point = self.below_tracks();
        self.drop_at(files, Some(point));
    }

    pub fn below_tracks(&self) -> [f32; 2] {
        let list = &self.studio.tracks.list;
        let area = list.landing_area(&self.studio.tree, Landing::New);
        [area.x + 40.0, area.y + area.h / 2.0]
    }

    /// A track's name, where notes play what is dropped.
    pub fn on_track(&self, place: usize) -> [f32; 2] {
        self.middle(self.row(place)[0])
    }

    /// What the sign says while these files are held here.
    pub fn sign_at(&mut self, files: &[PathBuf], point: [f32; 2]) -> String {
        for file in files {
            self.studio.hover_file(file.clone());
        }
        self.studio.move_files(Some(point));
        self.studio.layout(self.size, &mut self.text);
        let label = self.studio.sign().expect("files are over it").label.clone();
        assert!(self.studio.leave_files());
        label
    }

    /// Lets the studio follow until every sound is ready.
    pub fn wait_for_sounds(&mut self) {
        let started = Instant::now();
        while self.studio.loader.is_busy() {
            assert!(started.elapsed().as_secs() < 60, "it never ends");
            thread::sleep(Duration::from_millis(2));
            self.studio.update();
        }
        self.studio.layout(self.size, &mut self.text);
    }

    pub fn drop_and_wait(&mut self, files: &[PathBuf]) {
        self.drop_files(files);
        self.wait_for_sounds();
    }

    fn last_track(&self) -> &Track {
        self.studio.song().tracks().last().unwrap().1
    }

    fn file(&self) -> &SoundFile {
        &self.last_track().zone().unwrap().sound
    }

    /// Plays A and returns what is heard.
    fn hear(&mut self, frames: usize) -> Vec<f32> {
        self.play('a');
        let (left, right) = self.device.record(frames);
        assert!(left == right);
        self.lift('a');
        self.wait(AFTER_KICK);
        left
    }

    /// Adds a note to the last track that plays its sound as it is.
    fn write_note(&mut self) {
        let clip = self.last_track().clips().next().unwrap().0;
        let note = Note {
            pitch: 48,
            start: 0,
            length: 4 * TICKS_PER_SIXTEENTH,
            velocity: 127,
        };
        let add = Command::AddNote(clip, self.studio.song().new_note_id(), note);
        self.studio.apply(add);
        self.studio.history.end_step();
        self.studio.refresh();
    }

    fn file_in(&self, project: &Path) -> PathBuf {
        project.join("media").join(&self.file().file)
    }

    pub fn do_it(&mut self, action: ActionId) {
        self.studio.run(action, false, &mut self.text);
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }
}

/// In the menu of an empty pad, after twelve drums and the names of their two groups.
const SOUND_FILE_ROW: usize = 14;

#[test]
fn a_dropped_sound_plays_from_the_keyboard() {
    let folder = Folder::new();
    let mut t = folder.start();
    let before = t.studio.song().tracks().count();
    let file = write(&folder.join("Kick 04.wav"), &kick());
    t.drop_files(&[file]);
    assert_eq!(t.status(), "Reading “Kick 04.wav”…");
    t.wait_for_sounds();
    let track = t.last_track();
    assert_eq!(track.info().name, "Kick 04");
    assert_eq!(track.kind(), sampler::ID);
    assert_eq!(t.shown_panel(), SOUND);
    assert_eq!(t.chosen_track(), before);
    // It played once by itself. Let that end.
    assert!(t.listen(4_800) > 0.01);
    t.wait(AFTER_KICK);
    let heard = t.hear(kick().len());
    // As loud as the letters play, which is not full.
    assert!(is_quieter_copy(&heard, &kick()));
    t.undo();
    assert_eq!(t.studio.song().tracks().count(), before);
    t.redo();
    let heard = t.hear(kick().len());
    assert!(is_quieter_copy(&heard, &kick()));
}

#[test]
fn a_sound_dropped_on_a_sampler_replaces_its_sound_and_keeps_its_controls() {
    let folder = Folder::new();
    let mut t = folder.start();
    let first = write(&folder.join("Kick 04.wav"), &kick());
    let second = write(&folder.join("Snare.wav"), &snare());
    t.drop_and_wait(&[first]);
    let device = t.last_track().instrument().0;
    let set = Command::SetControl(device, ControlId(3), Some(1.0));
    t.studio.apply(set);
    let zone = t.last_track().zone().unwrap().clone();
    let part = Zone { start: 100, ..zone };
    t.studio
        .apply(Command::SetZone(device, Some(Box::new(part))));
    t.studio.history.end_step();
    let places: [fn(&Test) -> [f32; 2]; 4] = [
        |t| t.on_track(1),
        |t| t.middle(t.row(1)[0]),
        // The Sound tab, which shows this track.
        |t| {
            let panel = t.studio.tree.rect(t.studio.ids.sound.id);
            [panel.x + panel.w - 5.0, panel.y + panel.h - 5.0]
        },
        |t| t.middle(t.studio.sound_panel.cards()[0]),
    ];
    let before = t.studio.song().clone();
    for place in places {
        let point = place(&t);
        let label = t.sign_at(from_ref(&second), point);
        assert_eq!(label, "Replace the sound of “Kick 04”");
        t.drop_at(from_ref(&second), Some(point));
        t.wait_for_sounds();
        assert_eq!(t.studio.song().tracks().count(), 2);
        assert_eq!(t.file().name, "Snare.wav");
        assert_eq!(t.last_track().info().name, "Kick 04");
        let zone = t.last_track().zone().unwrap();
        assert_eq!((zone.start, zone.end), (0, snare().len() as u64));
        let sound = t.last_track().instrument().1;
        assert_eq!(sound.control(ControlId(3)), Some(1.0));
        t.undo();
        assert_eq!(*t.studio.song(), before);
    }
    // While Notes shows, the same place is not about the sound.
    let point = places[2](&t);
    t.studio.show_panel(NOTES, false);
    t.studio.layout(t.size, &mut t.text);
    let label = t.sign_at(&[second], point);
    assert_eq!(label, "New track: play “Snare” as notes");
}

#[test]
fn the_strip_stands_for_the_track_that_it_shows() {
    let folder = Folder::new();
    let mut t = folder.start();
    let file = write(&folder.join("Kick.wav"), &kick());
    t.drop_and_wait(from_ref(&file));
    t.studio.set_expanded(true);
    t.studio.layout(t.size, &mut t.text);
    assert!(!t.studio.tracks.list.is_shown(&t.studio.tree));
    let strip = t.middle(t.studio.tracks.list.id());
    let label = t.sign_at(from_ref(&file), strip);
    assert_eq!(label, "Replace the sound of “Kick”");
    t.studio.choose_place(0, &mut t.text);
    let label = t.sign_at(&[file], strip);
    assert_eq!(label, "New track: play “Kick” as notes");
}

#[test]
fn several_files_make_tracks_in_order_as_one_step() {
    let folder = Folder::new();
    let mut t = folder.start();
    let names = ["C.wav", "a.wav", "B.wav"];
    let mut files: Vec<_> = names
        .iter()
        .map(|name| write(&folder.join(name), &kick()))
        .collect();
    let long = tone(0.2, 96_001, 0.1);
    write(&files[0], &long);
    let before = t.studio.song().clone();
    let point = t.below_tracks();
    assert_eq!(t.sign_at(&files, point), "3 new tracks");
    t.drop_and_wait(&files);
    assert_eq!(t.names(), ["Track 1", "a", "B", "C"]);
    assert_eq!(t.chosen_track(), 1);
    // Up to two seconds is a hit, and longer holds.
    let plays = |t: &Test| -> Vec<_> {
        let tracks = t.studio.song().tracks().skip(1);
        tracks
            .map(|(_, track)| track.instrument().1.control(PLAY))
            .collect()
    };
    assert_eq!(plays(&t), [None, None, Some(1.0)]);
    let after = t.studio.song().clone();
    t.undo();
    assert_eq!(*t.studio.song(), before);
    t.redo();
    assert_eq!(*t.studio.song(), after);

    // One that cannot be read does not stop the others.
    let text = folder.join("Notes.txt");
    fs::write(&text, "Buy milk").unwrap();
    files.push(text);
    t.drop_and_wait(&files);
    assert_eq!(t.names()[4..], ["a 2", "B 2", "C 2"]);
    assert_eq!(
        t.status(),
        "1 of 4 files did not go in. “Notes.txt”: Echea cannot read this kind of file. \
         Try a WAV or an AIFF."
    );
}

#[test]
fn the_clip_goes_where_add_track_would_put_it() {
    let folder = Folder::new();
    let file = write(&folder.join("Kick.wav"), &kick());
    for (on, start) in [(true, 4), (false, 2)] {
        let mut t = folder.start();
        let range = LoopRange {
            start: bar_start(4),
            length: bar_start(2),
            on,
        };
        t.studio.apply(Command::SetLoop(range));
        t.studio.history.end_step();
        t.studio.tracks.list.timeline().set_cursor(bar_start(2) + 5);
        let mut places = Vec::new();
        for right in [0.0, 30.0] {
            let [x, y] = t.below_tracks();
            t.drop_at(from_ref(&file), Some([x + right, y]));
            t.wait_for_sounds();
            places.push(t.last_track().clips().next().unwrap().1.times());
        }
        t.do_it(ActionId::AddTrack(Track::SYNTH));
        places.push(t.last_track().clips().next().unwrap().1.times());
        for times in places {
            assert_eq!(
                (times.start, times.length),
                (bar_start(start), bar_start(2))
            );
        }
    }
}

#[test]
fn long_and_taken_names_fit() {
    let folder = Folder::new();
    let mut t = folder.start();
    let name = "é".repeat(110);
    let file = write(&folder.join(&format!("{name}.wav")), &kick());
    for _ in 0..3 {
        t.drop_and_wait(from_ref(&file));
    }
    let names = t.names();
    assert_eq!(names[1], "é".repeat(100));
    assert_eq!(names[2], format!("{} 2", "é".repeat(98)));
    assert_eq!(names[3], format!("{} 3", "é".repeat(98)));
    assert_eq!(t.file().name, format!("{name}.wav"));
}

#[test]
fn the_keys_go_back_to_where_a_plays_the_sound_as_it_is() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.command_shift_k();
    t.play('x');
    t.lift('x');
    let file = write(&folder.join("Kick.wav"), &kick());
    t.drop_and_wait(from_ref(&file));
    assert!(t.studio.live.shows_keys(), "they stay on");
    t.wait(AFTER_KICK);
    t.play('a');
    assert_eq!(t.held(), [48]);
    t.lift('a');
    // It is tried at its own pitch, wherever that is.
    let device = t.last_track().instrument().0;
    t.studio
        .apply(Command::SetControl(device, OWN_PITCH, Some(60.0)));
    t.wait(AFTER_KICK);
    t.drop_at(&[file], Some(t.on_track(1)));
    t.wait_for_sounds();
    let (left, _) = t.device.record(kick().len());
    let start = left.iter().position(|s| *s != 0.0).unwrap();
    assert!(is_quieter_copy(&left[start - 1..], &kick()[..]), "{start}");
}

#[test]
fn a_new_sound_is_not_tried_while_the_song_plays() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.key(Key::Space);
    assert!(t.studio.is_playing());
    let file = write(&folder.join("Kick.wav"), &kick());
    t.drop_and_wait(&[file]);
    assert!(t.studio.is_playing());
    assert_eq!(t.listen(9_600), 0.0);
    t.play('a');
    assert!(t.listen(9_600) > 0.01);
}

#[test]
fn refused_files_say_why_and_change_nothing() {
    let folder = Folder::new();
    let mut t = folder.start();
    let before = t.studio.song().clone();
    let write_bytes = |name: &str, bytes: &[u8]| {
        let path = folder.join(name);
        fs::write(&path, bytes).unwrap();
        path
    };
    let whole = wav(RATE, &kick());
    let mut coded = whole.clone();
    coded[20] = 2;
    let mut wide = whole.clone();
    wide[22] = 6;
    // One second too long, in whole bytes.
    let mut long = wav(
        RATE,
        &vec![0.1; (fq_media::MOST_FRAMES + RATE as usize) / 4],
    );
    for (at, part) in [(20, 1), (32, 1), (34, 8)] {
        long[at] = part;
    }
    long[28..32].copy_from_slice(&RATE.to_le_bytes());
    let gone = folder.join("Gone.wav");
    for (path, says) in [
        (
            write_bytes("Notes.txt", b"Buy milk"),
            "cannot read this kind",
        ),
        (write_bytes("Coded.wav", &coded), "Try a plain WAV"),
        (write_bytes("Wide.wav", &wide), "channels"),
        (
            write_bytes("Empty.wav", &wav(RATE, &[])),
            "no sound in this file",
        ),
        (write_bytes("Long.wav", &long), "minutes"),
        (gone, "not there any more"),
    ] {
        t.drop_and_wait(from_ref(&path));
        let name = path.file_name().unwrap().to_str().unwrap();
        let status = t.status();
        assert!(status.starts_with(&format!("“{name}”: ")), "{status}");
        assert!(status.contains(says), "{status}");
        assert_eq!(*t.studio.song(), before, "{name}");
        t.undo();
        assert_eq!(*t.studio.song(), before, "{name}");
        t.key(Key::Escape);
        assert!(!t.status().contains(name), "a key or click ends it");
    }
    let point = t.below_tracks();
    let inside = folder.join("Data");
    assert_eq!(t.sign_at(from_ref(&inside), point), FOLDER);
    t.drop_and_wait(&[inside]);
    assert_eq!(t.status(), FOLDER);
    assert_eq!(*t.studio.song(), before);
}

#[cfg(unix)]
#[test]
fn a_pipe_is_never_opened_and_a_link_is_followed() {
    let folder = Folder::new();
    let mut t = folder.start();
    let pipe = folder.join("Pipe.wav");
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    t.drop_and_wait(&[pipe]);
    assert_eq!(t.status(), "“Pipe.wav”: This is not an ordinary file.");
    let file = write(&folder.join("Kick.wav"), &kick());
    let link = folder.join("Link.wav");
    std::os::unix::fs::symlink(file, &link).unwrap();
    t.drop_and_wait(&[link]);
    assert_eq!(t.names(), ["Track 1", "Link"]);
}

#[test]
fn a_file_without_an_ending_is_kept_with_one() {
    let folder = Folder::new();
    let mut t = folder.start();
    for name in ["Kick", "Kick.recording", "Kick.w v"] {
        let file = write(&folder.join(name), &kick());
        t.drop_and_wait(&[file]);
        assert_eq!(t.file().name, name);
        assert!(t.file().file.ends_with(".wav"), "{}", t.file().file);
    }
}

#[test]
fn a_song_without_a_place_takes_no_sounds() {
    let folder = Folder::new();
    let file = write(&folder.join("Kick.wav"), &kick());
    let mut t = Test::new();
    let point = t.below_tracks();
    assert_eq!(t.sign_at(from_ref(&file), point), NOWHERE);
    t.drop_and_wait(&[file]);
    assert_eq!(t.status(), NOWHERE);
    assert_eq!(t.studio.song().tracks().count(), 1);
}

#[test]
fn nothing_is_added_past_a_limit() {
    let folder = Folder::new();
    let mut t = folder.start();
    let file = write(&folder.join("Kick.wav"), &kick());
    while t.studio.song().tracks().count() < Song::MOST_TRACKS - 1 {
        t.do_it(ActionId::AddTrack(Track::SYNTH));
    }
    let two = [file.clone(), write(&folder.join("B.wav"), &kick())];
    let point = t.below_tracks();
    assert_eq!(t.sign_at(&two, point), FULL);
    t.drop_and_wait(&two);
    assert_eq!(t.status(), FULL);
    assert_eq!(t.studio.song().tracks().count(), Song::MOST_TRACKS - 1);
    // Someone takes the last place while the file is read.
    let gate = t.studio.loader.gate.clone();
    let closed = gate.lock().unwrap();
    t.drop_files(from_ref(&file));
    t.do_it(ActionId::AddTrack(Track::SYNTH));
    drop(closed);
    t.wait_for_sounds();
    assert_eq!(t.status(), FULL);
    assert_eq!(t.studio.song().tracks().count(), Song::MOST_TRACKS);

    // A song that says it has nearly all the sound that fits.
    let mut t = folder.start();
    t.drop_and_wait(&[file]);
    let device = t.last_track().instrument().0;
    let sound = SoundFile {
        file: "0000000000000001.wav".into(),
        name: "Long.wav".into(),
        sample_rate: RATE,
        frames: Song::MOST_SOUND - 100,
    };
    let zone = Box::new(Zone::whole(sound));
    t.studio.apply(Command::SetZone(device, Some(zone)));
    t.studio.history.end_step();
    let before = t.studio.song().clone();
    let snare = write(&folder.join("Snare.wav"), &snare());
    t.drop_and_wait(&[snare]);
    assert_eq!(t.status(), TOO_MUCH);
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn a_five_minute_file_at_a_high_rate_plays_as_notes() {
    let folder = Folder::new();
    let mut t = folder.start();
    let file = folder.join("Concert.wav");
    let rate = 96_000;
    fs::write(&file, wav(rate, &vec![0.0; 300 * rate as usize])).unwrap();
    t.drop_and_wait(&[file]);
    let zone = t.last_track().zone().expect("a sampler").clone();
    assert_eq!(zone.sound.frames, u64::from(300 * rate));
}

#[test]
fn instruments_have_fifteen_minutes_at_44_100_too() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.drop_and_wait(&[write(&folder.join("Kick.wav"), &snare())]);
    // Fifteen minutes less a moment, at 44,100 a second. Counted in samples it would leave
    // room for more than a minute.
    let device = t.last_track().instrument().0;
    let sound = SoundFile {
        file: "0000000000000001.wav".into(),
        name: "Long.wav".into(),
        sample_rate: 44_100,
        frames: 900 * 44_100 - 100,
    };
    let zone = Box::new(Zone::whole(sound));
    t.studio.apply(Command::SetZone(device, Some(zone)));
    t.studio.history.end_step();
    let before = t.studio.song().clone();
    t.drop_and_wait(&[write(&folder.join("Snare.wav"), &tone(0.25, 9_000, 0.5))]);
    assert_eq!(t.status(), TOO_MUCH);
    assert_eq!(*t.studio.song(), before);
}

#[test]
fn everything_else_carries_on_while_a_sound_loads() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.studio.tree.get::<PianoRoll>(t.studio.ids.roll).unwrap();
    let file = write(&folder.join("Kick.wav"), &kick());
    let gate = t.studio.loader.gate.clone();
    let closed = gate.lock().unwrap();
    t.drop_files(&[file]);
    assert!(matches!(t.studio.wake(), Wake::After(_)));
    t.click(60, 4);
    t.click(62, 8);
    t.undo();
    assert_eq!(t.status(), "Reading “Kick.wav”…");
    t.key(Key::Space);
    t.listen(4_800);
    assert!(t.studio.is_playing());
    t.key(Key::Space);
    // It waits for the drag to end.
    let (from, to) = (t.point(60, 4, 0.5), t.point(60, 10, 0.5));
    t.down(from);
    t.send(Event::PointerMove { point: to });
    drop(closed);
    while t.studio.loader.ready().is_none() {
        thread::sleep(Duration::from_millis(2));
        t.studio.update();
    }
    t.studio.update();
    assert_eq!(t.studio.song().tracks().count(), 1);
    t.send(Event::PointerUp { point: to });
    t.wait_for_sounds();
    assert_eq!(t.names(), ["Track 1", "Kick"]);
    assert_eq!(t.notes(), [(60, 10, 1)]);
    t.undo();
    assert_eq!((t.names().len(), t.notes()), (1, vec![(60, 10, 1)]));
    t.undo();
    assert_eq!(t.notes(), [(60, 4, 1)]);
}

#[test]
fn a_sound_for_a_track_that_is_gone_is_forgotten() {
    let folder = Folder::new();
    let first = write(&folder.join("Kick.wav"), &kick());
    let second = write(&folder.join("Snare.wav"), &snare());
    let changes: [fn(&mut Test); 2] = [
        |t| t.undo().then_some(()).unwrap(),
        |t| {
            let id = t.studio.tracks.chosen;
            assert_eq!(t.ids()[1], id);
            t.do_it(ActionId::Track(track_list::Choice::Delete));
        },
    ];
    for change in changes {
        let mut t = folder.start();
        t.drop_and_wait(from_ref(&first));
        let gate = t.studio.loader.gate.clone();
        let closed = gate.lock().unwrap();
        t.drop_at(from_ref(&second), Some(t.on_track(1)));
        change(&mut t);
        let before = t.studio.song().clone();
        drop(closed);
        t.wait_for_sounds();
        assert_eq!(*t.studio.song(), before);
        assert_eq!(before.tracks().count(), 1);
    }
}

#[test]
fn no_sound_ends_up_in_another_song() {
    let folder = Folder::new();
    let mut t = folder.start();
    let file = write(&folder.join("Kick.wav"), &kick());
    let gate = t.studio.loader.gate.clone();
    let closed = gate.lock().unwrap();
    t.drop_files(from_ref(&file));
    t.command('n', false);
    assert!(!t.status().starts_with("Reading"));
    drop(closed);
    t.drop_and_wait(&[file]);
    assert_eq!(t.names(), ["Track 1", "Kick"], "only the second one");
}

#[test]
fn a_sound_follows_the_song_to_another_folder() {
    let folder = Folder::new();
    let mut t = folder.start();
    let file = write(&folder.join("Kick.wav"), &kick());
    t.click(60, 0);
    // While it is read, and once it is kept but not in the song.
    for (place, early) in [("One.echea", true), ("Two.echea", false)] {
        let count = t.names().len();
        let gate = t.studio.loader.gate.clone();
        let closed = gate.lock().unwrap();
        t.drop_files(from_ref(&file));
        let place = folder.join(place);
        if early {
            t.save_as(place.clone());
            drop(closed);
        } else {
            drop(closed);
            thread::sleep(Duration::from_millis(300));
            t.save_as(place.clone());
        }
        t.wait_for_sounds();
        assert_eq!(t.names().len(), count + 1, "{}", t.status());
        assert!(t.file_in(&place).exists());
        t.command('s', false);
        t.nothing_asked();
        assert!(t.title().1);
    }
}

#[test]
fn quitting_while_a_sound_loads_does_not_wait() {
    let folder = Folder::new();
    let mut t = folder.start();
    let file = write(&folder.join("Kick.wav"), &kick());
    let gate = t.studio.loader.gate.clone();
    let closed = gate.lock().unwrap();
    t.drop_files(&[file]);
    t.quit();
    t.studio.close(&mut t.text);
    drop(t);
    drop(closed);
}

#[test]
fn a_song_sounds_the_same_after_its_files_are_gone_and_it_is_opened_again() {
    let folder = Folder::new();
    let mut t = folder.start();
    let file = write(&folder.join("Kick 04.wav"), &kick());
    t.drop_and_wait(from_ref(&file));
    t.wait(AFTER_KICK);
    let before = t.hear(kick().len());
    t.save_as(folder.join("Tune.echea"));
    t.quit();
    drop(t);
    fs::remove_file(file).unwrap();
    let mut t = folder.start();
    t.open(folder.join("Tune.echea"));
    t.wait_for_sounds();
    t.studio.choose_place(1, &mut t.text);
    t.command_shift_k();
    assert!(t.hear(kick().len()) == before);
}

/// A saved song with a kick that plays at the start, and the kick's own file.
fn saved(folder: &Folder) -> [PathBuf; 3] {
    let mut t = folder.start();
    let file = write(&folder.join("Kick 04.wav"), &kick());
    t.studio
        .apply(Command::SetTempo(Tempo::new(300.0).unwrap()));
    t.drop_and_wait(from_ref(&file));
    t.write_note();
    let device = t.last_track().instrument().0;
    let zone = Zone {
        end: 11_000,
        ..t.last_track().zone().unwrap().clone()
    };
    t.studio
        .apply(Command::SetZone(device, Some(Box::new(zone))));
    let project = folder.join("Tune.echea");
    t.save_as(project.clone());
    let kept = t.file_in(&project);
    t.quit();
    [file, project, kept]
}

/// Changes a file so that it does not match its name.
fn damage(path: &Path) {
    let mut bytes = fs::read(path).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 1;
    fs::write(path, bytes).unwrap();
}

#[test]
fn a_missing_or_damaged_sound_is_explained_and_can_come_back() {
    for (trouble, word) in [(Trouble::Missing, "missing"), (Trouble::Damaged, "damaged")] {
        let folder = Folder::new();
        let [file, project, kept] = saved(&folder);
        if trouble == Trouble::Missing {
            fs::remove_file(&kept).unwrap();
        } else {
            damage(&kept);
        }
        let mut t = folder.start();
        t.open(project);
        t.wait_for_sounds();
        let says = format!("“Kick 04.wav” is {word}, so “Kick 04” is silent.");
        assert_eq!(t.status(), says);
        t.studio.choose_place(1, &mut t.text);
        t.command_shift_k();
        assert!(t.hear(4_800).iter().all(|sample| *sample == 0.0));
        let before = t.studio.song().clone();
        // The same file brings it back, and is not an edit.
        t.drop_at(&[file], Some(t.on_track(1)));
        t.wait_for_sounds();
        assert_eq!(*t.studio.song(), before);
        assert_eq!(t.studio.unknown, None);
        t.wait(AFTER_KICK);
        assert!(is_quieter_copy(&t.hear(10_000), &kick()[..10_000]));
        assert!(kept.exists());
    }
}

#[test]
fn another_file_replaces_a_missing_sound() {
    let folder = Folder::new();
    let [_, project, kept] = saved(&folder);
    fs::remove_file(&kept).unwrap();
    let mut t = folder.start();
    t.open(project);
    t.wait_for_sounds();
    let snare = write(&folder.join("Snare.wav"), &snare());
    t.drop_at(&[snare], Some(t.on_track(1)));
    t.wait_for_sounds();
    assert_eq!(t.studio.unknown, None);
    assert_eq!(t.file().name, "Snare.wav");
    t.undo();
    assert!(t.status().contains("is missing"), "{}", t.status());
}

#[test]
fn an_export_sounds_like_the_app_sample_for_sample() {
    let folder = Folder::new();
    let mut t = folder.start();
    let file = write(&folder.join("Kick.wav"), &kick());
    t.drop_and_wait(&[file]);
    t.write_note();
    t.wait(AFTER_KICK);
    t.do_it(ActionId::Play);
    let (left, _) = t.device.record(kick().len());
    t.do_it(ActionId::Play);
    assert!(left == kick(), "at full loudness and its own pitch");
    t.export();
    t.export_to(folder.join("Tune.wav"));
    t.finish();
    let written = fq_media::read(&fs::read(folder.join("Tune.wav")).unwrap()).unwrap();
    let far = written.left.iter().zip(kick());
    // The file has 24 bits.
    assert!(far.fold(0.0_f32, |far, (a, b)| far.max((a - b).abs())) < 2e-7);
    assert_eq!(written.right.as_ref(), Some(&written.left));
}

#[test]
fn an_export_waits_for_sounds_and_ignores_later_edits() {
    let folder = Folder::new();
    let [_, project, _] = saved(&folder);
    let mut t = folder.start();
    t.open(project.clone());
    t.wait_for_sounds();
    t.export();
    t.export_to(folder.join("First.wav"));
    t.finish();
    t.command('n', false);

    let gate = t.studio.loader.gate.clone();
    // Later edits, and then another song.
    for (name, leaves) in [("Second.wav", false), ("Third.wav", true)] {
        let closed = gate.lock().unwrap();
        t.open(project.clone());
        t.export();
        t.choose_place(Some(folder.join(name)));
        assert_eq!(t.status(), "Exporting: waiting for the sounds…");
        assert!(matches!(t.studio.wake(), Wake::After(_)));
        let id = t.ids()[1];
        t.studio.apply(Command::RemoveTrack(id));
        if leaves {
            t.command('n', false);
            t.press("save the changes", "Don’t Save");
        }
        drop(closed);
        t.finish_waiting();
        assert!(t.status().starts_with("Exported. "), "{}", t.status());
        t.command('n', false);
        if !leaves {
            t.press("save the changes", "Don’t Save");
        }
    }
    let read = |name| fs::read(folder.join(name)).unwrap();
    assert!(read("First.wav") == read("Second.wav"));
    assert!(read("First.wav") == read("Third.wav"));

    // It can be cancelled.
    let closed = gate.lock().unwrap();
    t.open(project);
    t.export();
    t.choose_place(Some(folder.join("Fourth.wav")));
    // The menu bar offers that while it waits, too.
    let menus = t.studio.menus(false);
    let cancel = menus.iter().flat_map(|menu| &menu.items).any(|item| {
        matches!(item, fq_platform::menu::Item::Choice { name, .. } if name == "Cancel export")
    });
    assert!(cancel);
    t.export();
    assert!(!t.studio.is_exporting());
    drop(closed);
    t.wait_for_sounds();
    assert!(!folder.join("Fourth.wav").exists());
}

impl Test {
    /// Waits for the sounds and then for the export.
    fn finish_waiting(&mut self) {
        let started = Instant::now();
        while self.studio.is_exporting() {
            assert!(started.elapsed().as_secs() < 60, "it never ends");
            thread::sleep(Duration::from_millis(2));
            self.studio.update();
        }
    }
}

#[test]
fn an_export_says_what_it_leaves_out() {
    let folder = Folder::new();
    let [_, project, kept] = saved(&folder);
    fs::remove_file(kept).unwrap();
    let mut t = folder.start();
    t.open(project);
    t.wait_for_sounds();
    // Nothing else plays.
    t.export_anyway();
    t.export_to(folder.join("Tune.wav"));
    t.finish();
    let why = t.press("There is nothing to export", "OK");
    assert_eq!(why, "“Kick 04.wav” is missing, so the song makes no sound.");
    assert!(!folder.join("Tune.wav").exists());

    t.studio.choose_place(0, &mut t.text);
    t.studio.show_panel(NOTES, true);
    t.click(60, 0);
    let check = |t: &mut Test, says: &str| {
        t.export_either_way();
        t.export_to(folder.join("Tune.wav"));
        t.finish();
        assert!(folder.join("Tune.wav").exists());
        assert!(t.status().starts_with(says), "{}", t.status());
        fs::remove_file(folder.join("Tune.wav")).unwrap();
    };
    check(
        &mut t,
        "Exported, but “Kick 04” is silent: its sound is missing.",
    );
    // A copy of the track.
    let copy = t.last_track().clone();
    let song = t.studio.song();
    let mut info = song.new_track_info();
    info.name = "Kick 05".into();
    let mut track = Track::new(info, song.new_device_id())
        .with_kind(sampler::ID)
        .with_zone(copy.zone().cloned());
    let clip = copy.clips().next().unwrap().1;
    let notes: Vec<_> = clip.notes().map(|(_, note)| note).collect();
    let notes = notes.into_iter().map(|note| (song.new_note_id(), note));
    let again = fq_model::Clip::new(clip.times()).with_notes(notes);
    track = track.with_clip(song.new_clip_id(), again);
    let add = Command::AddTrack(song.new_track_id(), usize::MAX, Box::new(track));
    t.studio.apply(add);
    check(
        &mut t,
        "Exported, but 2 tracks are silent: sounds are missing.",
    );
    // Nobody would hear a muted one.
    for place in [1, 2] {
        t.click_on(t.row(place)[1]);
    }
    check(&mut t, "Exported. ");
}

#[test]
fn undo_brings_back_a_sound_that_was_forgotten() {
    let folder = Folder::new();
    let mut t = folder.start();
    let file = write(&folder.join("Kick.wav"), &kick());
    t.drop_and_wait(&[file]);
    t.wait(AFTER_KICK);
    let before = t.hear(kick().len());
    let name = t.file().file.clone();
    t.undo();
    assert!(t.studio.loader.sounds().get(&name).is_some());
    // As if there had been too many.
    t.studio.loader.forget_all();
    t.redo();
    t.wait_for_sounds();
    t.studio.choose_place(1, &mut t.text);
    assert!(t.hear(kick().len()) == before);
}

#[test]
fn files_are_chosen_with_the_menu_the_card_and_find() {
    let folder = Folder::new();
    let mut t = folder.start();
    let files = ["A.wav", "B.wav"].map(|name| write(&folder.join(name), &kick()));
    let snare = write(&folder.join("Snare.wav"), &snare());
    let asked = |t: &mut Test, several: bool| {
        let request = t.studio.next_request();
        assert_eq!(request, Some(Request::ChooseSounds { several }));
    };
    assert!(!t.choose_in_box(ActionId::ReplaceSound), "it is a synth");
    // Closes the box.
    t.key(Key::Escape);
    t.key(Key::Escape);
    t.nothing_asked();
    let cancel = |t: &mut Test| {
        t.reply(Reply::Paths(Vec::new()));
        t.wait_for_sounds();
        t.nothing_asked();
    };
    // "Sound file played by notes…", below "Sound file…".
    t.add_with(3);
    asked(&mut t, true);
    cancel(&mut t);
    assert_eq!(t.names().len(), 1);
    t.add_with(3);
    asked(&mut t, true);
    t.reply(Reply::Paths(files.to_vec()));
    t.wait_for_sounds();
    assert_eq!(t.names(), ["Track 1", "A", "B"]);
    assert!(t.choose_in_box(ActionId::AddSound));
    asked(&mut t, true);
    t.reply(Reply::Paths(vec![snare.clone()]));
    t.wait_for_sounds();
    assert_eq!(t.names().last().unwrap(), "Snare");

    t.studio.choose_place(1, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    let replace = t.studio.sound_panel.replace().unwrap();
    let ways: [&dyn Fn(&mut Test); 3] = [
        &|t| t.click_on(replace),
        &|t| {
            t.focus(replace);
            t.key(Key::Enter);
        },
        &|t| assert!(t.choose_in_box(ActionId::ReplaceSound)),
    ];
    for way in ways {
        way(&mut t);
        asked(&mut t, false);
        t.reply(Reply::Paths(vec![snare.clone()]));
        t.wait_for_sounds();
        let song = t.studio.song();
        let track = song.tracks().nth(1).unwrap().1;
        assert_eq!(track.zone().unwrap().sound.name, "Snare.wav");
        assert_eq!(song.tracks().count(), 4);
        t.undo();
    }
}

#[test]
fn every_kind_of_file_plays_with_the_letters() {
    let folder = Folder::new();
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fq-media/tests/reading");
    for ending in fq_media::EXTENSIONS {
        let path = match *ending {
            "wav" | "aiff" | "aifc" => samples.join(format!("apple/16.{ending}")),
            // The same kind of file, with a shorter name.
            "wave" => samples.join("apple/16.wav"),
            "aif" => samples.join("apple/16.aiff"),
            _ => samples.join(format!("sounds/mono-48000.{ending}")),
        };
        let file = folder.join(&format!("Sound.{ending}"));
        fs::copy(&path, &file).unwrap_or_else(|error| panic!("{ending}: {error}"));
        let mut t = folder.start();
        t.drop_and_wait(&[file]);
        assert_eq!(t.names(), ["Track 1", "Sound"], "{ending}: {}", t.status());
        t.wait(AFTER_KICK);
        t.play('a');
        assert!(t.listen(4_800) > 0.001, "{ending}");
    }
}

impl Test {
    /// Every piece of text in the window, with the part of its place that can be seen.
    fn words(&self) -> Vec<(Rect, Rect, fq_gfx::Color)> {
        let mut scene = Scene::default();
        self.studio.paint(&mut scene);
        let texts = scene.items().filter_map(|(item, clip)| match item {
            fq_gfx::Primitive::Text {
                layout,
                origin,
                color,
            } => {
                let area = Rect::new(origin[0], origin[1], layout.width(), layout.height());
                Some((area, area.intersect(clip), *color))
            }
            _ => None,
        });
        texts.collect()
    }

    /// The colours of the text in a widget.
    fn inks(&self, id: WidgetId) -> Vec<fq_gfx::Color> {
        let area = self.studio.tree.rect(id);
        let words = self.words().into_iter();
        let inside = words.filter(|(_, seen, _)| !seen.intersect(area).is_empty());
        inside.map(|(_, _, color)| color).collect()
    }

    fn about_file(&self) -> String {
        let [_, about] = self.studio.sound_panel.file().unwrap();
        let label = self.studio.tree.get::<Label>(about).unwrap();
        label.text().to_owned()
    }
}

#[test]
fn the_card_says_what_the_file_is() {
    let folder = Folder::new();
    let mut t = folder.start();
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fq-media/tests/reading/sounds");
    let short = write(&folder.join("Short.wav"), &[0.1; 480]);
    let long = write(&folder.join("Long.wav"), &vec![0.1; 48_000 * 65]);
    for (file, says) in [
        (samples.join("original-stereo-48000.wav"), "0.1 s stereo"),
        (samples.join("original-mono-44100.wav"), "0.1 s mono"),
        (short, "0.01 s mono"),
        (long, "1 min 5 s mono"),
    ] {
        t.drop_and_wait(&[file]);
        assert_eq!(t.about_file(), says);
    }
    let name = t.studio.sound_panel.shown_name(&t.studio.tree, None).0;
    assert_eq!(name, "Sampler");
    // The last is how far the pitch wheel bends.
    assert_eq!(t.studio.sound_panel.controls().count(), 9);
}

#[test]
fn nothing_on_the_card_is_cut_off_or_overlaps() {
    let folder = Folder::new();
    for (size, expanded) in [
        (crate::SMALLEST_WINDOW, false),
        (crate::SMALLEST_WINDOW, true),
        ((1280.0, 800.0), false),
        ((1280.0, 800.0), true),
    ] {
        let mut widths = Vec::new();
        for name in ["K".to_owned(), "Kick 04".into(), "Wide words ".repeat(18)] {
            let file = write(&folder.join(&format!("{name}.wav")), &kick());
            for effects in [0, Track::MOST_EFFECTS] {
                let mut t = folder.start();
                t.resize(size);
                t.drop_and_wait(from_ref(&file));
                t.expand(expanded);
                for _ in 0..effects {
                    t.do_it(ActionId::AddEffect(fq_devices::echo::ID));
                }
                t.do_it(ActionId::ShowInstrument);
                let panel = &t.studio.sound_panel;
                let [name, about] = panel.file().unwrap();
                let replace = panel.replace().unwrap();
                let mut parts = vec![panel.name(None), name, about, replace];
                parts.extend(panel.controls().map(|(id, _)| id));
                let card = panel.cards()[0];
                for id in &parts {
                    t.reach(*id);
                    let area = t.studio.tree.rect(*id);
                    let holder = t.studio.tree.rect(card);
                    assert!(t.is_visible(*id), "{size:?} {expanded} {area:?}");
                    assert_eq!(area.intersect(holder), area, "{size:?} {holder:?}");
                    for other in parts.iter().filter(|other| *other != id) {
                        let other = t.studio.tree.rect(*other);
                        assert!(area.intersect(other).is_empty(), "{area:?} {other:?}");
                    }
                    // Its words are whole, or were cut by "…".
                    for (words, seen, _) in t.words() {
                        if !seen.intersect(area).is_empty() {
                            assert!(words.w - seen.w < 0.6, "{size:?} {words:?} {seen:?}");
                        }
                    }
                }
                widths.push(t.studio.tree.rect(card).w);
            }
        }
        println!("{size:?} {expanded}: {widths:?}");
    }
}

#[test]
fn fade_out_and_loop_are_faint_with_hit() {
    let folder = Folder::new();
    let mut t = folder.start();
    let file = write(&folder.join("Kick.wav"), &kick());
    t.drop_and_wait(&[file]);
    let [fade_out, own_pitch, play, repeat] = [4, 6, 7, 8].map(|id| t.dial(ControlId(id)));
    let text = t.studio.theme().text();
    let is_faint = |t: &mut Test, id| {
        t.leave();
        t.reach(id);
        !t.inks(id).contains(&text)
    };
    let all = |t: &mut Test| [fade_out, repeat, own_pitch, play].map(|id| is_faint(t, id));
    assert_eq!(all(&mut t), [true, true, false, false]);
    // They can still be set.
    let control = |t: &Test, id| t.last_track().instrument().1.control(ControlId(id));
    t.turn(fade_out, 40.0);
    assert!(control(&t, 4).unwrap() > 5.0);
    let choose = |t: &mut Test, id, key| {
        t.reach(id);
        t.focus(id);
        t.key(Key::Enter);
        t.key(key);
        t.key(Key::Enter);
    };
    choose(&mut t, repeat, Key::End);
    assert_eq!(control(&t, 8), Some(1.0));
    assert_eq!(all(&mut t), [true, true, false, false]);
    choose(&mut t, play, Key::End);
    assert_eq!(control(&t, 7), Some(1.0));
    assert_eq!(all(&mut t), [false; 4]);
    t.undo();
    assert_eq!(all(&mut t), [true, true, false, false]);
}

#[test]
fn every_control_works_by_keyboard_and_makes_no_sound_itself() {
    let folder = Folder::new();
    let mut t = folder.start();
    let file = write(&folder.join("Kick.wav"), &kick());
    t.drop_and_wait(&[file]);
    t.wait(AFTER_KICK);
    let controls: Vec<_> = t.studio.sound_panel.controls().map(|c| c.1.id.0).collect();
    assert_eq!(t.focused(), Some(t.dial(ControlId(controls[0]))));
    for id in controls {
        let widget = t.dial(ControlId(id));
        t.focus(widget);
        let is_dial = t.studio.tree.get::<fq_ui::dial::Dial>(widget).is_some();
        if is_dial {
            t.key(Key::Up);
        } else {
            t.key(Key::Enter);
            t.key(Key::End);
            t.key(Key::Enter);
        }
        let value = t.last_track().instrument().1.control(ControlId(id));
        assert!(value.is_some(), "{id}");
        if ControlId(id) == OWN_PITCH {
            assert_eq!(value.unwrap().fract(), 0.0);
        }
        assert_eq!(t.listen(4_800), 0.0, "{id}");
        assert!(t.undo());
    }
}

#[test]
fn a_song_without_its_sound_says_so_on_the_card() {
    let folder = Folder::new();
    let [file, project, kept] = saved(&folder);
    let bytes = fs::read(&kept).unwrap();
    for word in ["missing", "damaged"] {
        fs::write(&kept, &bytes).unwrap();
        if word == "missing" {
            fs::remove_file(&kept).unwrap();
        } else {
            damage(&kept);
        }
        let mut t = folder.start();
        t.resize(crate::SMALLEST_WINDOW);
        t.open(project.clone());
        t.wait_for_sounds();
        t.studio.choose_place(1, &mut t.text);
        t.show_sound_tab_of_a_sampler();
        let message = t.studio.sound_panel.message(&t.studio.tree);
        let says = format!("This sound is {word}. Drop the file here to bring it back.");
        assert_eq!(message, Some(says));
        assert_eq!(t.about_file(), "0.2 s", "nobody knows if it is in stereo");
        assert_eq!(t.focused(), t.studio.sound_panel.replace());
        let volume = t.dial(ControlId(1));
        assert!(!t.is_visible(volume));
        // Dropping it on the card itself brings everything back.
        let card = t.middle(t.studio.sound_panel.cards()[0]);
        t.drop_at(from_ref(&file), Some(card));
        t.wait_for_sounds();
        assert_eq!(t.studio.sound_panel.message(&t.studio.tree), None);
        assert!(t.is_visible(volume));
        assert_eq!(t.focused(), Some(volume));
        assert_eq!(t.about_file(), "0.2 s mono");
    }
}

impl Test {
    /// The same as for other instruments, but the controls may be hidden.
    fn show_sound_tab_of_a_sampler(&mut self) {
        self.studio.show_panel(SOUND, true);
        self.studio.layout(self.size, &mut self.text);
    }
}

#[test]
#[ignore = "a measurement, which needs a release build"]
fn how_long_until_a_dropped_sound_can_be_played() {
    let folder = Folder::new();
    for seconds in [1, 300] {
        let name = format!("{seconds}.wav");
        let file = write(&folder.join(&name), &tone(0.2, seconds * 48_000, 0.02));
        let mut times: Vec<_> = (0..5)
            .map(|_| {
                let mut t = folder.start();
                let started = Instant::now();
                t.drop_files(from_ref(&file));
                t.wait_for_sounds();
                assert_eq!(t.names().len(), 2);
                started.elapsed()
            })
            .collect();
        times.sort();
        println!(
            "{seconds} s of sound: {:?}, the longest {:?}",
            times[2], times[4]
        );
    }
}

#[test]
fn recording_carries_on_while_a_sound_comes_in() {
    for replace in [true, false] {
        let folder = Folder::new();
        let mut t = folder.start();
        let first = write(&folder.join("Kick.wav"), &kick());
        let second = write(&folder.join("Snare.wav"), &snare());
        t.drop_and_wait(&[first]);
        t.wait(AFTER_KICK);
        t.do_it(ActionId::Record);
        let play = |t: &mut Test| {
            t.play('a');
            t.listen(4_800);
            t.lift('a');
            t.listen(4_800);
            t.studio.update();
        };
        play(&mut t);
        let point = if replace {
            t.on_track(1)
        } else {
            t.below_tracks()
        };
        t.drop_at(&[second], Some(point));
        t.wait_for_sounds();
        play(&mut t);
        t.do_it(ActionId::Record);
        assert!(!t.studio.live.is_recording());
        let notes = |t: &Test| -> usize {
            (0..t.names().len())
                .map(|place| t.pitches(place).len())
                .sum()
        };
        assert_eq!(notes(&t), 2, "{replace}");
        assert_eq!(t.file().name, "Snare.wav");
        while t.undo() && notes(&t) + t.names().len() > 1 {}
        assert_eq!((notes(&t), t.names().len()), (0, 1), "{replace}");
        while t.redo() && (notes(&t) < 2 || t.file().name != "Snare.wav") {}
        assert_eq!((notes(&t), &*t.file().name), (2, "Snare.wav"), "{replace}");
    }
}

#[test]
fn a_sound_that_comes_in_keeps_a_reshaped_part() {
    let folder = Folder::new();
    let mut t = folder.start();
    let file = write(&folder.join("Kick.wav"), &kick());
    t.click(60, 0);
    t.click(64, 6);
    t.command('a', false);
    let before = t.studio.song().clone();
    t.do_it(ActionId::Reshape(crate::reshape::ToolKind::Backwards));
    assert!(t.studio.is_reshaping());
    let reshaped = t.studio.song().clone();
    assert_ne!(reshaped, before);
    t.drop_and_wait(&[file]);
    assert!(!t.studio.is_reshaping());
    assert_eq!(t.names().len(), 2);
    t.undo();
    assert_eq!(*t.studio.song(), reshaped);
    t.undo();
    assert_eq!(*t.studio.song(), before);
}

// Pads of a drum rack.

const KICK: u8 = 36;
/// The usual note of the snare, and an empty one before it.
const SNARE: u8 = 38;
const EMPTY: u8 = 37;
const CLOSED: u8 = 42;
const OPEN: u8 = 46;

impl Folder {
    /// A new song with a drum track, whose pads show.
    fn rack(&self) -> Test {
        let mut t = self.start();
        t.resize((1280.0, 800.0));
        t.add_with(1);
        t.show_sound_tab();
        t
    }
}

impl Test {
    fn on_pad(&self, note: u8) -> [f32; 2] {
        self.middle(self.pad(note))
    }

    /// The pad of the chosen track that plays this note.
    fn pad_at(&self, note: u8) -> (PadId, Pad) {
        let track = self.studio.song().track(self.studio.tracks.chosen).unwrap();
        let mut pads = track.pads();
        let (id, pad) = pads.find(|(_, pad)| pad.info().note == note).unwrap();
        (id, pad.clone())
    }

    fn drop_on_pad(&mut self, files: &[PathBuf], note: u8) {
        self.drop_at(files, Some(self.on_pad(note)));
        self.wait_for_sounds();
    }

    /// The notes and names of the pads that have a sound file.
    fn own_sounds(&self) -> Vec<(u8, String)> {
        let track = self.studio.song().track(self.studio.tracks.chosen).unwrap();
        let own = track.pads().filter(|(_, pad)| pad.zone().is_some());
        own.map(|(_, pad)| (pad.info().note, pad.info().name.clone()))
            .collect()
    }

    /// Presses a letter and returns what is heard.
    fn hear_letter(&mut self, letter: char, frames: usize) -> Vec<f32> {
        self.play(letter);
        let (left, right) = self.device.record(frames);
        assert!(left == right);
        self.lift(letter);
        self.wait(AFTER_KICK);
        left
    }

    /// What the song sounds like, at full loudness.
    fn rendered(&self, frames: usize) -> Vec<f32> {
        let sounds = self.studio.loader.sounds();
        let make = |_, track: &Track| fq_devices::create(track.kind()).unwrap();
        let song = self.studio.song();
        let sides = fq_compiler::render_offline(song, sounds, 0, make, RATE, 256, frames);
        sides.unwrap().0
    }

    fn write_hit(&mut self, pitch: u8, start: i64) {
        let track = self.studio.song().track(self.studio.tracks.chosen).unwrap();
        let clip = track.clips().next().unwrap().0;
        let note = Note {
            pitch,
            start,
            length: TICKS_PER_SIXTEENTH / 4,
            velocity: 127,
        };
        let add = Command::AddNote(clip, self.studio.song().new_note_id(), note);
        self.studio.apply(add);
        self.studio.history.end_step();
        self.studio.refresh();
    }
}

#[test]
fn a_sound_dropped_on_an_empty_pad_plays_from_its_letter() {
    let folder = Folder::new();
    let mut t = folder.rack();
    let file = write(&folder.join("Snare 02.wav"), &snare());
    let before = t.studio.song().clone();
    let label = t.sign_at(from_ref(&file), t.on_pad(EMPTY));
    assert_eq!(label, "New pad: “Snare 02”");
    t.wait(AFTER_KICK);
    t.drop_on_pad(from_ref(&file), EMPTY);
    assert_eq!(t.own_sounds(), [(EMPTY, "Snare 02".into())]);
    assert_eq!(t.chosen_note(), Some(EMPTY));
    assert_eq!(t.shown_panel(), SOUND);
    assert_eq!(t.names().len(), 2, "no new track");
    // It played once by itself.
    assert!(t.listen(4_800) > 0.01);
    t.wait(AFTER_KICK);
    let heard = t.hear_letter('x', snare().len());
    assert!(is_quieter_copy(&heard, &snare()));
    t.is_one_step(&before);
    // A song with one short note plays all of it, exactly as it was recorded.
    t.write_hit(EMPTY, 0);
    let heard = t.rendered(12_000);
    assert!(heard[..9_000] == snare() && heard[9_000..].iter().all(|s| *s == 0.0));
}

#[test]
fn a_name_that_is_being_typed_stays_with_its_pad() {
    let folder = Folder::new();
    let files = ["A.wav", "B.wav"].map(|name| write(&folder.join(name), &snare()));
    let shown = |t: &Test| {
        let field = t.studio.sound_panel.pad_card().name;
        let field = t.studio.tree.get::<fq_ui::text_field::TextField>(field);
        field.unwrap().text().to_owned()
    };
    // On another pad, on the same one, and on a new track.
    for (place, name) in [(0, "A"), (1, "Mine"), (2, "")] {
        let mut t = folder.rack();
        t.pad_menu(SNARE, crate::pads::Choice::Rename);
        t.shortcut('a');
        t.type_text("Mine");
        match place {
            0 => t.drop_on_pad(&files[..1], EMPTY),
            1 => t.drop_on_pad(&files[..1], SNARE),
            _ => t.drop_and_wait(&files),
        }
        if place < 2 {
            assert_eq!(shown(&t), name, "the card shows the pad's own name");
        }
        let names = |t: &Test| -> Vec<_> {
            let tracks = t.studio.song().tracks();
            let pads = tracks.flat_map(|(_, track)| track.pads());
            pads.map(|(_, pad)| pad.info().name.clone()).collect()
        };
        assert!(names(&t).contains(&"Mine".into()), "{place}");
        assert!(!names(&t).contains(&"Snare".into()), "{place}");
    }
}

#[test]
fn a_new_pad_is_not_tried_while_the_song_plays() {
    let folder = Folder::new();
    let mut t = folder.rack();
    let file = write(&folder.join("Snare 02.wav"), &snare());
    t.do_it(ActionId::Play);
    t.wait(AFTER_KICK);
    t.drop_on_pad(&[file], EMPTY);
    assert!(t.studio.is_playing());
    assert_eq!(t.listen(9_600), 0.0);
    assert_eq!(t.chosen_note(), Some(EMPTY));
}

#[test]
fn a_sound_on_a_drum_takes_its_place_and_keeps_everything_else() {
    let folder = Folder::new();
    let mut t = folder.rack();
    let clap = write(&folder.join("Clap 7.wav"), &snare());
    let kick = write(&folder.join("Kick 04.wav"), &kick());
    t.write_hit(CLOSED, 0);
    // The closed hat cuts the open one.
    let (id, pad) = t.pad_at(CLOSED);
    let mut info = pad.info().clone();
    (info.volume_db, info.pan, info.muted) = (-3.0, 0.5, false);
    info.cut_by.insert(t.pad_at(KICK).0);
    let effect = t.studio.song().new_device_id();
    let echo = Box::new(fq_model::Effect::new(fq_devices::echo::ID));
    t.studio.apply(Command::ChangePad(id, info.clone()));
    t.studio
        .apply(Command::AddEffect(Chain::Pad(id), effect, 0, echo));
    t.studio.history.end_step();
    t.studio.refresh();
    let before = t.studio.song().clone();
    let point = t.on_pad(CLOSED);
    assert_eq!(t.sign_at(from_ref(&clap), point), "Replace “Closed hat”");
    t.drop_on_pad(from_ref(&clap), CLOSED);
    let check = |t: &Test, name: &str, file: &str| {
        let (new_id, new) = t.pad_at(CLOSED);
        assert_eq!((new_id, new.kind()), (id, sampler::ID));
        assert_eq!(new.zone().unwrap().sound.name, file);
        let name = name.to_owned();
        assert_eq!(
            *new.info(),
            PadInfo {
                name,
                ..info.clone()
            }
        );
        assert_eq!(
            new.effects().map(|(id, _)| id).collect::<Vec<_>>(),
            [effect]
        );
        assert!(t.pad_at(OPEN).1.info().cut_by.contains(&id));
        assert_eq!(t.pitches(1), [CLOSED]);
    };
    // A name that nobody has changed follows the sound.
    check(&t, "Clap 7", "Clap 7.wav");
    assert_eq!(t.chosen_note(), Some(CLOSED));
    assert!(t.listen(4_800) > 0.001);
    t.is_one_step(&before);

    // Now it is a sampler, whose controls stay.
    let device = t.pad_at(CLOSED).1.instrument().0;
    let tune = Command::SetControl(device, ControlId(2), Some(3.0));
    t.studio.apply(tune);
    t.studio.history.end_step();
    let before = t.studio.song().clone();
    assert_eq!(t.sign_at(from_ref(&kick), point), "Replace “Clap 7”");
    t.drop_on_pad(from_ref(&kick), CLOSED);
    check(&t, "Kick 04", "Kick 04.wav");
    let (_, pad) = t.pad_at(CLOSED);
    assert_eq!(pad.instrument().1.control(ControlId(2)), Some(3.0));
    t.is_one_step(&before);
    // One that someone chose stays.
    let mut own = t.pad_at(CLOSED).1.info().clone();
    own.name = "Mine".into();
    t.studio.apply(Command::ChangePad(id, own));
    t.studio.history.end_step();
    t.drop_on_pad(&[clap], CLOSED);
    check(&t, "Mine", "Clap 7.wav");
}

#[test]
fn several_files_fill_the_empty_pads_from_there_on() {
    let folder = Folder::new();
    let mut t = folder.rack();
    let mut files: Vec<_> = ["C.wav", "a.wav", "B.wav"]
        .iter()
        .map(|name| write(&folder.join(name), &kick()))
        .collect();
    let before = t.studio.song().clone();
    let usual = t.notes_with_pads();
    for note in [SNARE, SNARE + 1, SNARE + 2] {
        let label = t.sign_at(&files, t.on_pad(note));
        assert_eq!(label, "3 new pads");
        t.drop_on_pad(&files, note);
        let expected = [(40, "a".into()), (41, "B".into()), (43, "C".into())];
        assert_eq!(t.own_sounds(), expected);
        assert_eq!(t.chosen_note(), Some(40));
        t.is_one_step(&before);
        t.undo();
        assert_eq!(t.notes_with_pads(), usual);
    }
    // One that cannot be read does not stop the others, and leaves no gap.
    let text = folder.join("aa.txt");
    fs::write(&text, "Buy milk").unwrap();
    files.push(text);
    let label = t.sign_at(&files, t.on_pad(EMPTY));
    assert_eq!(label, "4 new pads");
    t.drop_on_pad(&files, EMPTY);
    let expected = [(37, "a".into()), (40, "B".into()), (41, "C".into())];
    assert_eq!(t.own_sounds(), expected);
    assert!(
        t.status()
            .starts_with("1 of 4 files did not go in. “aa.txt”"),
        "{}",
        t.status()
    );
    t.is_one_step(&before);
}

#[test]
fn beside_the_pads_a_sound_goes_to_the_first_empty_one() {
    let folder = Folder::new();
    let mut t = folder.rack();
    let file = write(&folder.join("Snare 02.wav"), &snare());
    let before = t.studio.song().clone();
    let places: [fn(&Test) -> [f32; 2]; 4] = [
        |t| t.on_track(1),
        |t| t.middle(t.studio.sound_panel.board.range),
        |t| t.middle(*t.studio.sound_panel.cards().last().unwrap()),
        |t| {
            let panel = t.studio.tree.rect(t.studio.ids.sound.id);
            [panel.x + panel.w - 5.0, panel.y + panel.h - 5.0]
        },
    ];
    for place in places {
        // The pads that show are others.
        t.click_on(t.studio.sound_panel.board.after);
        let label = t.sign_at(from_ref(&file), place(&t));
        assert_eq!(label, "New pad: “Snare 02”");
        t.drop_at(from_ref(&file), Some(place(&t)));
        t.wait_for_sounds();
        assert_eq!(t.own_sounds(), [(EMPTY, "Snare 02".into())]);
        assert_eq!(t.chosen_note(), Some(EMPTY));
        assert_eq!(t.studio.sound_panel.bank(), 36, "its pad shows");
        t.is_one_step(&before);
        t.undo();
    }
    // Elsewhere it makes a track, as before.
    let point = t.below_tracks();
    let label = t.sign_at(&[file], point);
    assert_eq!(label, "New track: play “Snare 02” as notes");
}

#[test]
fn a_sound_for_a_pad_that_is_gone_is_forgotten() {
    let folder = Folder::new();
    let file = write(&folder.join("Snare 02.wav"), &snare());
    for note in [SNARE, EMPTY] {
        let mut t = folder.rack();
        let gate = t.studio.loader.gate.clone();
        let closed = gate.lock().unwrap();
        let point = t.on_pad(note);
        t.drop_at(from_ref(&file), Some(point));
        if note == SNARE {
            let (id, _) = t.pad_at(SNARE);
            t.studio.remove_pad(id);
        } else {
            // Without its track.
            t.do_it(ActionId::Track(track_list::Choice::Delete));
        }
        let before = t.studio.song().clone();
        drop(closed);
        t.wait_for_sounds();
        assert_eq!(*t.studio.song(), before);
    }
    // One that was filled meanwhile stays, and the sound goes to the next.
    let mut t = folder.rack();
    let gate = t.studio.loader.gate.clone();
    let closed = gate.lock().unwrap();
    let point = t.on_pad(EMPTY);
    t.drop_at(&[file], Some(point));
    t.studio.add_pad(0, EMPTY);
    drop(closed);
    t.wait_for_sounds();
    assert_eq!(t.own_sounds(), [(40, "Snare 02".into())]);
}

#[test]
fn full_racks_and_songs_take_no_more_pads() {
    let folder = Folder::new();
    let mut t = folder.rack();
    let file = write(&folder.join("A.wav"), &kick());
    let two = [file.clone(), write(&folder.join("B.wav"), &snare())];
    // The last notes there are.
    for _ in 0..5 {
        t.click_on(t.studio.sound_panel.board.after);
    }
    let last = t.studio.sound_panel.board.pads[15];
    let label = t.sign_at(&two, t.middle(last));
    assert_eq!(label, NO_PADS_ABOVE);
    t.drop_at(&two, Some(t.middle(last)));
    t.wait_for_sounds();
    assert_eq!(t.status(), NO_PADS_ABOVE);
    assert_eq!(t.own_sounds(), []);

    let fill = |t: &mut Test, count: usize| {
        let track = t.studio.tracks.chosen;
        while t.notes_with_pads().len() < count {
            let taken = t.notes_with_pads();
            let note = (KICK..).find(|note| !taken.contains(note)).unwrap();
            let song = t.studio.song();
            let pad = crate::rack::drum_pad(song, 0, note, 0, 0);
            let add = Command::AddPad(track, song.new_pad_id(), Box::new(pad));
            t.studio.apply(add);
        }
        t.studio.history.end_step();
        t.studio.refresh();
        t.studio.layout(t.size, &mut t.text);
    };
    fill(&mut t, Track::MOST_PADS - 1);
    let row = t.on_track(1);
    assert_eq!(t.sign_at(from_ref(&file), row), "New pad: “A”");
    assert_eq!(t.sign_at(&two, row), FULL_RACK);
    fill(&mut t, Track::MOST_PADS);
    assert_eq!(t.sign_at(from_ref(&file), row), FULL_RACK);
    for _ in 0..3 {
        t.add_with(1);
        fill(&mut t, Track::MOST_PADS);
    }
    let pads = |t: &Test| -> usize {
        let tracks = t.studio.song().tracks();
        tracks.map(|(_, track)| track.pads().count()).sum()
    };
    assert_eq!(pads(&t), Song::MOST_PADS);
    t.studio.apply(Command::RemovePad(t.pad_at(KICK).0));
    t.studio.history.end_step();
    t.studio.refresh();
    // Beside the pads on the Sound tab.
    t.show_sound_tab();
    let beside = t.middle(t.studio.sound_panel.board.range);
    assert_eq!(t.sign_at(&two, beside), FULL_RACK);
    assert_eq!(t.sign_at(from_ref(&file), beside), "New pad: “A”");
    t.drop_at(from_ref(&file), Some(beside));
    t.wait_for_sounds();
    assert_eq!(pads(&t), Song::MOST_PADS);
}

#[test]
fn a_song_takes_128_sound_files_on_256_pads_and_keeps_them() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.resize((1280.0, 800.0));
    let files: Vec<_> = (0..Song::MOST_SOUND_FILES)
        .map(|number| {
            let sound = [(number + 1) as f32 / 1_000.0; 8];
            write(&folder.join(&format!("{number:03}.wav")), &sound)
        })
        .collect();
    let halves: Vec<_> = files.chunks(Track::MOST_PADS).collect();
    for half in [halves[0], halves[1], halves[0], halves[1]] {
        t.add_with(1);
        let track = t.studio.tracks.chosen;
        let song = t.studio.song().track(track).unwrap();
        let drums: Vec<_> = song.pads().map(|(id, _)| id).collect();
        for pad in drums {
            t.studio.apply(Command::RemovePad(pad));
        }
        t.studio.history.end_step();
        t.studio.refresh();
        let row = t.on_track(t.chosen_track());
        t.drop_at(half, Some(row));
        t.wait_for_sounds();
        assert_eq!(t.studio.note_message, None);
    }
    let song = t.studio.song().clone();
    let all: usize = song.tracks().map(|(_, track)| track.pads().count()).sum();
    assert_eq!(all, Song::MOST_PADS);
    assert_eq!(song.sound_files().count(), Song::MOST_SOUND_FILES);
    // The next one, as a track of its own and on a pad.
    let one_more = write(&folder.join("More.wav"), &[0.5; 8]);
    t.drop_and_wait(from_ref(&one_more));
    assert_eq!(t.status(), "A song can have 128 sound files.");
    assert_eq!(*t.studio.song(), song);
    // One that the song has already is fine.
    t.show_sound_tab();
    t.drop_and_wait(from_ref(&files[5]));
    assert_eq!(t.studio.song().tracks().count(), song.tracks().count() + 1);
    t.undo();

    let check = |t: &Test, project: &Path| {
        assert_eq!(*t.studio.song(), song);
        assert_eq!(t.studio.unknown, None, "all of them can be played");
        let kept = fs::read_dir(project.join("media")).unwrap().count();
        assert_eq!(kept, Song::MOST_SOUND_FILES);
    };
    let names = ["One.echea", "Two.echea", "Moved.echea", "Last.echea"];
    let [one, two, moved, last] = names.map(|name| folder.join(name));
    t.save_as(one.clone());
    t.save_as(two.clone());
    check(&t, &one);
    check(&t, &two);
    // Its folder is moved while it is open, and then it is saved somewhere else.
    fs::rename(&two, &moved).unwrap();
    t.studio.update();
    t.save_as(last.clone());
    check(&t, &last);
    t.quit();
    drop(t);
    for project in [one, moved, last] {
        let mut t = folder.start();
        t.open(project.clone());
        t.wait_for_sounds();
        check(&t, &project);
        for (_, track) in t.studio.song().tracks() {
            for (_, pad) in track.pads() {
                let sound = &pad.zone().unwrap().sound;
                assert!(t.studio.loader.sounds().get(&sound.file).is_some());
            }
        }
        t.quit();
    }
}

/// A saved song with sounds of its own on two pads, which play one after the other.
fn saved_pads(folder: &Folder) -> [PathBuf; 3] {
    let mut t = folder.rack();
    let files = [
        write(&folder.join("Boom.wav"), &kick()),
        write(&folder.join("Crack.wav"), &snare()),
    ];
    t.drop_on_pad(from_ref(&files[0]), KICK);
    t.drop_on_pad(from_ref(&files[1]), EMPTY);
    t.write_hit(KICK, 0);
    t.write_hit(EMPTY, 8 * TICKS_PER_SIXTEENTH);
    let project = folder.join("Beat.echea");
    t.save_as(project.clone());
    let (_, pad) = t.pad_at(EMPTY);
    let kept = &pad.zone().unwrap().sound.file;
    let kept = project.join("media").join(kept);
    t.quit();
    let [_, crack] = files;
    [crack, project, kept]
}

#[test]
fn a_missing_file_silences_only_its_pad_and_can_come_back() {
    for (trouble, word) in [(Trouble::Missing, "missing"), (Trouble::Damaged, "damaged")] {
        let folder = Folder::new();
        let [file, project, kept] = saved_pads(&folder);
        if trouble == Trouble::Missing {
            fs::remove_file(&kept).unwrap();
        } else {
            damage(&kept);
        }
        let mut t = folder.start();
        t.resize((1280.0, 800.0));
        t.open(project);
        t.wait_for_sounds();
        let says = format!("“Crack.wav” is {word}, so “Crack” is silent.");
        assert_eq!(t.status(), says);
        let beat = t.rendered(60_000);
        assert!(beat[..12_000] == kick(), "the other one plays");
        assert!(beat[12_000..].iter().all(|sample| *sample == 0.0));

        t.studio.choose_place(1, &mut t.text);
        t.show_sound_tab_of_a_sampler();
        t.tap_pad(EMPTY);
        let says = format!("This sound is {word}. Drop the file here to bring it back.");
        assert_eq!(t.studio.sound_panel.message(&t.studio.tree), Some(says));
        t.tap_pad(KICK);
        assert_eq!(t.studio.sound_panel.message(&t.studio.tree), None);

        let before = t.studio.song().clone();
        t.drop_on_pad(&[file], EMPTY);
        assert_eq!(*t.studio.song(), before, "this is no edit");
        assert_eq!(t.studio.unknown, None);
        assert_eq!(t.studio.sound_panel.message(&t.studio.tree), None);
        let beat = t.rendered(60_000);
        let start = beat[12_000..].iter().position(|s| *s != 0.0).unwrap();
        // The first sample of the sound is silent.
        let start = 12_000 + start - 1;
        assert!(beat[start..start + 9_000] == snare());
        assert!(kept.exists());
    }
}

#[test]
fn an_export_says_which_pad_it_leaves_out() {
    let folder = Folder::new();
    let [_, project, kept] = saved_pads(&folder);
    fs::remove_file(kept).unwrap();
    let mut t = folder.start();
    t.resize((1280.0, 800.0));
    t.open(project);
    t.wait_for_sounds();
    let check = |t: &mut Test, says: &str| {
        t.export_either_way();
        t.export_to(folder.join("Beat.wav"));
        t.finish();
        assert!(t.status().starts_with(says), "{}", t.status());
        fs::remove_file(folder.join("Beat.wav")).unwrap();
    };
    check(
        &mut t,
        "Exported, but “Crack” is silent: its sound is missing.",
    );
    // Nobody would hear it when it is muted, or has no notes.
    t.studio.choose_place(1, &mut t.text);
    t.show_sound_tab();
    let (id, pad) = t.pad_at(EMPTY);
    let mut info = pad.info().clone();
    info.muted = true;
    t.studio.apply(Command::ChangePad(id, info));
    check(&mut t, "Exported. ");
    t.undo();
    let notes = t.studio.song().notes();
    let hits: Vec<_> = notes.filter(|(_, note)| note.pitch == EMPTY).collect();
    t.studio.apply(Command::RemoveNote(hits[0].0));
    check(&mut t, "Exported. ");
}

#[test]
fn a_moved_pad_still_plays_its_sound_as_it_was_recorded() {
    let folder = Folder::new();
    let mut t = folder.rack();
    let [boom, crack] = [("Boom.wav", kick()), ("Crack.wav", snare())]
        .map(|(name, sound)| write(&folder.join(name), &sound));
    t.drop_on_pad(&[boom], EMPTY);
    t.drop_on_pad(&[crack], SNARE);
    let before = t.studio.song().clone();
    // The two change places.
    t.drag(t.on_pad(EMPTY), t.on_pad(SNARE));
    assert_eq!(t.own_sounds(), [(37, "Crack".into()), (38, "Boom".into())]);
    t.wait(AFTER_KICK);
    assert!(is_quieter_copy(&t.hear_letter('x', 9_000), &snare()));
    assert!(is_quieter_copy(&t.hear_letter('c', 12_000), &kick()));
    t.is_one_step(&before);
    t.drag(t.on_pad(SNARE), t.on_pad(43));
    t.wait(AFTER_KICK);
    assert!(is_quieter_copy(&t.hear_letter('f', 12_000), &kick()));
}

#[test]
fn the_card_of_a_pad_leaves_out_what_a_pad_ignores() {
    let folder = Folder::new();
    let mut t = folder.rack();
    let file = write(&folder.join("Snare 02.wav"), &snare());
    t.drop_on_pad(from_ref(&file), EMPTY);
    let ids = |t: &Test| -> Vec<_> {
        let controls = t.studio.sound_panel.controls();
        controls.map(|(_, parameter)| parameter.id.0).collect()
    };
    assert_eq!(ids(&t), [1, 2, 3, 4, 5, 7, 8]);
    assert_eq!(t.about_file(), "0.2 s mono");
    t.drop_and_wait(&[file]);
    assert_eq!(ids(&t), [1, 2, 3, 4, 5, 6, 7, 8, 9], "a track has them");
}

#[test]
fn the_meter_on_the_card_of_a_pad_follows_its_sound() {
    let folder = Folder::new();
    let mut t = folder.rack();
    let file = write(&folder.join("Snare 02.wav"), &snare());
    t.drop_on_pad(&[file], EMPTY);
    let moves = |t: &Test| t.studio.sound_panel.levels_move(&t.studio.tree);
    t.listen(4_800);
    t.studio.update();
    assert!(moves(&t));
    // Another pad has a card of its own, on which nothing is heard.
    t.wait(AFTER_KICK);
    let (snare, _) = t.pad_at(SNARE);
    t.studio.sound_panel.choose_pad(Some(snare));
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    let level = |t: &mut Test, note| {
        let device = t.pad_at(note).1.instrument().0;
        t.studio.sound.take_device_peak(Some(device)).left
    };
    level(&mut t, EMPTY);
    t.play('x');
    t.listen(4_800);
    assert!(level(&mut t, EMPTY) > 0.01);
    assert_eq!(level(&mut t, SNARE), 0.0);
}

#[test]
fn files_for_pads_are_chosen_with_their_menus_and_the_card() {
    let folder = Folder::new();
    let mut t = folder.rack();
    let files = ["A.wav", "B.wav"].map(|name| write(&folder.join(name), &kick()));
    let snare = write(&folder.join("Snare 02.wav"), &snare());
    let asked = |t: &mut Test, several: bool| {
        let request = t.studio.next_request();
        assert_eq!(request, Some(Request::ChooseSounds { several }));
    };
    let answer = |t: &mut Test, files: &[PathBuf]| {
        t.reply(Reply::Paths(files.to_vec()));
        t.wait_for_sounds();
    };
    t.tap_pad(EMPTY);
    t.pick_pad_item(SOUND_FILE_ROW);
    asked(&mut t, true);
    answer(&mut t, &[]);
    assert_eq!(t.own_sounds(), []);
    t.tap_pad(EMPTY);
    t.pick_pad_item(SOUND_FILE_ROW);
    asked(&mut t, true);
    answer(&mut t, &files);
    assert_eq!(t.own_sounds(), [(37, "A".into()), (40, "B".into())]);

    let before = t.studio.song().clone();
    let replace = t.studio.sound_panel.replace().unwrap();
    let ways: [&dyn Fn(&mut Test); 3] = [
        &|t| t.click_on(replace),
        &|t| t.pad_menu(EMPTY, crate::pads::Choice::Replace),
        &|t| assert!(t.choose_in_box(ActionId::ReplaceSound)),
    ];
    for way in ways {
        way(&mut t);
        asked(&mut t, false);
        answer(&mut t, from_ref(&snare));
        assert_eq!(t.own_sounds()[0], (37, "Snare 02".into()));
        assert_eq!(t.own_sounds().len(), 2);
        t.is_one_step(&before);
        t.undo();
    }
    // A drum has it as well.
    t.pad_menu(SNARE, crate::pads::Choice::Replace);
    asked(&mut t, false);
    answer(&mut t, &[snare]);
    assert_eq!(t.own_sounds()[1], (SNARE, "Snare 02".into()));
}

#[test]
fn a_closed_hat_offers_to_cut_off_an_open_one() {
    let folder = Folder::new();
    let file = |name: &str| write(&folder.join(name), &snare());
    let closed = file("Hat Closed 3.wav");
    let offer = "“Hat Closed 3” can stop “My open HAT”. Choose it under “Cut off by”.";
    let mut t = folder.rack();
    // The drums that come with a rack are linked already, so they go.
    for note in [CLOSED, OPEN] {
        let (id, _) = t.pad_at(note);
        t.studio.remove_pad(id);
    }
    t.drop_on_pad(from_ref(&closed), CLOSED);
    assert_eq!(t.studio.note_message, None, "there is no open one");
    t.undo();
    t.drop_on_pad(&[file("My open HAT.wav")], OPEN);
    t.drop_on_pad(&[file("Open door.wav")], OPEN + 1);
    assert_eq!(t.studio.note_message, None);
    t.drop_on_pad(from_ref(&closed), CLOSED);
    assert_eq!(t.status(), offer);
    // It is never done by itself.
    assert!(t.pad_at(OPEN).1.info().cut_by.is_empty());
    let (open, pad) = t.pad_at(OPEN);
    let mut info = pad.info().clone();
    info.cut_by.insert(t.pad_at(CLOSED).0);
    t.studio.apply(Command::ChangePad(open, info));
    t.drop_on_pad(&[closed], CLOSED);
    assert_eq!(t.studio.note_message, None, "they are linked now");
}

#[test]
#[ignore = "a measurement, which needs a release build"]
fn how_long_until_sixteen_dropped_sounds_can_be_played() {
    let folder = Folder::new();
    let files: Vec<_> = (0..16)
        .map(|number| {
            let sound = tone(0.2, 48_000, 0.02 + number as f32 / 100.0);
            write(&folder.join(&format!("{number}.wav")), &sound)
        })
        .collect();
    let mut times: Vec<_> = (0..9)
        .map(|_| {
            let mut t = folder.rack();
            t.do_it(ActionId::Play);
            let started = Instant::now();
            t.drop_on_pad(&files, EMPTY);
            let time = started.elapsed();
            assert_eq!(t.own_sounds().len(), 16);
            time
        })
        .collect();
    times.sort();
    println!("16 sounds: {:?}, the longest {:?}", times[4], times[8]);
}

#[test]
fn a_sound_much_longer_than_its_song_says_counts_as_damaged() {
    // A song has room for only so much sound, which is counted from what the song says.
    let folder = Folder::new();
    let [_, project, kept] = saved(&folder);
    let real = kick().len() as u64;
    for (says, is_kept) in [(real - 1_000, true), (1_000, false)] {
        let mut song = Project::open(&project).unwrap().song;
        let track = song.tracks().last().unwrap().1;
        let sound = SoundFile {
            frames: says,
            ..track.zone().unwrap().sound.clone()
        };
        let (device, file) = (track.instrument().0, sound.file.clone());
        let zone = Some(Box::new(Zone::whole(sound)));
        song.apply(Command::SetZone(device, zone)).unwrap();
        let other = folder.join(&format!("{says}.echea"));
        create(&other, &song).unwrap().close().unwrap();
        fs::create_dir(other.join("media")).unwrap();
        fs::copy(&kept, other.join("media").join(&file)).unwrap();

        let mut t = folder.start();
        t.open(other);
        t.wait_for_sounds();
        let loader = &t.studio.loader;
        assert_eq!(loader.sounds().get(&file).is_some(), is_kept, "{says}");
        let trouble = (!is_kept).then_some(Trouble::Damaged);
        assert_eq!(loader.trouble(&file), trouble, "{says}");
    }
}

#[test]
fn a_file_dropped_on_a_pad_in_the_sound_window_goes_on_that_pad() {
    let folder = Folder::new();
    let mut t = folder.rack();
    t.studio
        .toggle_window(crate::windows::Place::Sound, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    let point = t.on_pad(OPEN);
    assert_eq!(
        crate::windows::Place::nearest(point[0]),
        crate::windows::Place::Sound
    );
    let file = write(&folder.join("A.wav"), &kick());
    assert_eq!(t.sign_at(from_ref(&file), point), "Replace “Open hat”");
    t.drop_on_pad(&[file], OPEN);
    assert_eq!(t.own_sounds(), [(OPEN, "A".to_owned())]);
    // A pad's name is typed in that window too, and the caret is there.
    let name = t.studio.sound_panel.pad_card().name;
    t.studio
        .set_front(crate::windows::Place::Sound, &mut t.text);
    t.click_on(name);
    let caret = t.studio.paint(&mut Scene::default()).unwrap();
    assert_eq!(
        crate::windows::Place::nearest(caret.x),
        crate::windows::Place::Sound
    );
}
