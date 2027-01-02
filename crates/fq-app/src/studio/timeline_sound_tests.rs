//! Opens, plays and exports songs that have sound files on their timeline.

use std::fs;

use fq_format::midi_file::{self, Midi, Part};
use fq_model::{Note, SoundClip, SoundFile, SoundTimes, Track};
use fq_time::{TICKS_PER_SIXTEENTH as STEP, Tempo};

use super::{
    drop_tests::kick,
    file_tests::{Folder, create},
    tests::Test,
    *,
};
use crate::loader::Trouble;

/// A song with this file on a sound track, at two places. Returns the song's folder and the
/// name that the file has in it.
fn saved(folder: &Folder, bytes: &[u8]) -> (PathBuf, String) {
    let audio = fq_media::read(bytes).unwrap();
    // The name follows from what is in the file.
    let other = create(&folder.join("Other.echea"), &Song::default()).unwrap();
    let file = other.media().add(bytes, "wav").unwrap();
    other.close().unwrap();
    let sound = SoundFile {
        file: file.clone(),
        name: "Guitar.wav".into(),
        sample_rate: audio.sample_rate,
        frames: audio.left.len() as u64,
    };
    let mut song = Song::default();
    let mut info = song.new_track_info();
    info.name = "Guitars".into();
    let clip = |start| SoundClip {
        times: SoundTimes::whole(start, &sound),
        sound: sound.clone(),
    };
    let first = song.new_clip_id();
    let track = Track::new(info, song.new_device_id())
        .with_kind(Track::SOUND)
        .with_sound_clip(first, clip(0))
        .with_sound_clip(ClipId::new(9), clip(bar_start(1)));
    let add = Command::AddTrack(song.new_track_id(), usize::MAX, Box::new(track));
    song.apply(add).unwrap();
    let place = folder.join("Tune.echea");
    let project = create(&place, &song).unwrap();
    assert_eq!(project.media().add(bytes, "wav").unwrap(), file);
    project.close().unwrap();
    (place, file)
}

/// A stereo file of 24 bits.
fn recording() -> Vec<u8> {
    let left: Vec<_> = kick().iter().map(|sample| sample * 3.0).collect();
    let right: Vec<_> = left.iter().rev().copied().collect();
    let mut file = Vec::new();
    fq_format::wav::write_stereo(&mut file, 48_000, &left, &right).unwrap();
    file
}

fn open(folder: &Folder, project: PathBuf) -> Test {
    let mut t = folder.start();
    t.open(project);
    t.wait_for_sounds();
    t
}

#[test]
fn a_file_on_the_timeline_plays_and_is_exported_as_it_was() {
    let folder = Folder::new();
    let bytes = recording();
    let (project, file) = saved(&folder, &bytes);
    let mut t = open(&folder, project);
    // Every part of the screen can show a track without an instrument.
    for place in [1, 0, 1] {
        t.studio.choose_place(place, &mut t.text);
        t.studio.layout(t.size, &mut t.text);
    }
    let overview = t.studio.loader.overview(&file).unwrap();
    let (low, high) = overview.edges(0..overview.frames()).unwrap();
    assert!(low < -0.5 && high > 0.5, "{low} {high}");

    let sound = fq_media::read(&bytes).unwrap();
    t.do_it(ActionId::Play);
    let (left, right) = t.device.record(sound.left.len());
    t.do_it(ActionId::Play);
    assert!(left == sound.left);
    assert!(Some(right) == sound.right);

    // The menu bar and the box that finds actions ask this first.
    assert_eq!(t.reason(ActionId::Export), None);
    t.export();
    t.export_to(folder.join("Tune.wav"));
    t.finish();
    let exported = fs::read(folder.join("Tune.wav")).unwrap();
    assert!(
        exported[44..bytes.len()] == bytes[44..],
        "not one bit differs"
    );
}

#[test]
fn a_file_that_cannot_be_played_is_explained() {
    for (trouble, word) in [(Trouble::Missing, "missing"), (Trouble::Damaged, "damaged")] {
        let folder = Folder::new();
        let (project, file) = saved(&folder, &recording());
        let kept = project.join("media").join(&file);
        fs::remove_file(&kept).unwrap();
        if trouble == Trouble::Damaged {
            fs::write(&kept, "nothing").unwrap();
        }
        let mut t = open(&folder, project);
        assert_eq!(t.studio.loader.trouble(&file), Some(trouble));
        assert!(t.studio.loader.overview(&file).is_none());
        let says = format!("“Guitar.wav” is {word}, so “Guitars” plays without it.");
        assert_eq!(t.status(), says);
        t.export_anyway();
        t.export_to(folder.join("Tune.wav"));
        t.finish();
        let why = t.press("There is nothing to export", "OK");
        let says = format!("“Guitar.wav” is {word}, so the song makes no sound.");
        assert_eq!(why, says);
        // With something else to hear.
        t.studio.choose_place(0, &mut t.text);
        t.studio.show_panel(NOTES, true);
        t.click(60, 0);
        t.export_anyway();
        t.export_to(folder.join("Tune.wav"));
        t.finish();
        let says = format!("Exported without “Guitar.wav”, because it is {word}.");
        assert!(t.status().starts_with(&says), "{}", t.status());
    }
}

#[test]
fn a_midi_file_dropped_on_a_sound_track_gets_its_own_and_leaves_the_tempo() {
    let folder = Folder::new();
    let (project, _) = saved(&folder, &recording());
    let mut t = open(&folder, project);
    let before = t.studio.song().clone();
    let (sound_track, _) = before.tracks().find(|(_, track)| track.is_sound()).unwrap();
    let midi = Midi {
        tempo: Tempo::new(97.0),
        parts: vec![Part {
            name: "Tune".into(),
            drums: false,
            notes: vec![Note {
                pitch: 60,
                velocity: 90,
                start: 0,
                length: STEP,
            }],
        }],
    };
    let path = folder.join("Tune.mid");
    fs::write(&path, midi_file::write(&midi).unwrap()).unwrap();

    t.studio.import_midi(&path, Some(sound_track));
    let song = t.studio.song();
    assert_eq!(song.tracks().count(), before.tracks().count() + 1);
    assert_eq!(song.track(sound_track), before.track(sound_track));
    assert_eq!(song.notes().count(), 1);
    // Another tempo would move the sounds that are there.
    assert_eq!(song.tempo(), before.tempo());
}

#[test]
fn a_song_with_sound_files_cannot_be_slowed_down() {
    let folder = Folder::new();
    let (project, _) = saved(&folder, &recording());
    let mut t = open(&folder, project);
    t.studio.update();
    t.do_it(ActionId::Speed(50));
    assert_eq!(t.studio.sound.speed(), 100);
    let menu = t.studio.ids.speed_menu;
    let menu = t.studio.tree.get::<fq_ui::menu::MenuButton>(menu).unwrap();
    let usable: Vec<_> = menu
        .items()
        .iter()
        .filter(|item| !item.is_disabled())
        .collect();
    assert_eq!(usable.len(), 1, "only Full: {usable:?}");
    // In a narrow window they are beside Record, which says why too.
    t.resize((640.0, 420.0));
    t.studio.update();
    let menu = t.studio.ids.record_menu;
    let menu = t.studio.tree.get::<fq_ui::menu::MenuButton>(menu).unwrap();
    assert!(
        menu.about_text().contains("sound files"),
        "{}",
        menu.about_text()
    );
}
