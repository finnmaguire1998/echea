use std::collections::BTreeMap;

use fq_compiler::Sounds;
use fq_devices::recorded;
use fq_model::{Command, Instrument as Played, Recorded, Recording, Song};

use super::*;
use crate::{
    instrument::{Change, Instrument},
    testing::{Folder, item, tone},
};

fn instrument() -> Instrument {
    let mut instrument = Instrument::default();
    instrument.add(vec![
        item(1, "C4.wav", 60, 0.5),
        item(2, "C4 soft.wav", 60, 0.05),
        item(3, "E4.wav", 64, 0.3),
    ]);
    instrument.change(1, Change::Gain(-2.0));
    instrument.change(1, Change::Tuning(7.0));
    instrument.change(3, Change::Trim(1_000, 15_000));
    instrument
}

fn add(folder: &Path, id: &str, name: &str, instrument: &Instrument) -> Result<(), String> {
    Publication::new(folder, id, name, "Keys", instrument.rows().iter())?.write()
}

/// The instrument of the pack, as Echea reads it: its map, its files, and how it prepares
/// them.
fn as_echea_has_it(folder: &Path, id: &str) -> (Song, Sounds) {
    let packs = pack::installed(folder);
    let pack = packs.iter().find(|pack| pack.id == id).unwrap();
    let one = &pack.instruments[0];
    let mut sounds = Sounds::default();
    let mut recordings = Vec::new();
    for (number, zone) in one.zones.iter().enumerate() {
        // Echea copies each into the song under a name of its own.
        let file = format!("{number:016x}.wav");
        let bytes = std::fs::read(folder.join(id).join(&one.id).join(&zone.file)).unwrap();
        let audio = fq_media::read(&bytes).unwrap();
        let right = audio.right.filter(|right| *right != audio.left);
        let sound = recorded::prepare(audio.sample_rate, audio.left, right, None).unwrap();
        sounds.insert_recording(file.clone(), None, sound);
        recordings.push(Recording {
            sound: SoundFile {
                file,
                name: zone.file.clone(),
                sample_rate: zone.sample_rate,
                frames: zone.frames,
            },
            key: zone.key,
            keys: (0, 127),
            soft: zone.soft,
            cents: zone.cents,
            gain_db: zone.gain,
            repeat: None,
            plays_on: false,
        });
    }
    let mut song = Song::default();
    let track = song.tracks().next().unwrap().0;
    let played = Played {
        kind: recorded::ID.into(),
        sound: Default::default(),
        zone: None,
        recorded: Some(std::sync::Arc::new(Recorded {
            name: one.name.clone(),
            recordings,
        })),
    };
    let command = Command::SetInstrument(track, song.new_device_id(), Box::new(played));
    song.apply(command).unwrap();
    (song, sounds)
}

/// A soft and a loud note on several keys, rendered.
fn rendered(song: Song, sounds: Sounds) -> Vec<f32> {
    let (output, device) = crate::testing::Pretend::new();
    let mut player = crate::player::Player::new(Box::new(output));
    player.set_instrument(song, sounds);
    let mut all = Vec::new();
    for (key, pitch, velocity) in [(0, 60, 100), (1, 60, 60), (2, 67, 100), (3, 52, 60)] {
        player.start(fq_engine::player::LiveKey(key), pitch, velocity);
        player.update();
        let mut device = device.lock().unwrap();
        let render = device.as_mut().unwrap();
        for _ in 0..40 {
            let (mut left, mut right) = (vec![0.0; 256], vec![0.0; 256]);
            render(&mut left, &mut right, 0);
            all.extend(left);
            all.extend(right);
        }
    }
    all
}

#[test]
fn a_note_sounds_the_same_in_echea_sample_for_sample() {
    let folder = Folder::new("publish-same");
    let instrument = instrument();
    add(&folder.path(), "my-1", "Neat upright", &instrument).unwrap();
    let here = rendered(instrument.song(), instrument.sounds());
    let (song, sounds) = as_echea_has_it(&folder.path(), "my-1");
    let there = rendered(song, sounds);
    assert!(here.iter().any(|sample| *sample != 0.0));
    assert!(here == there, "they differ");
}

fn files(folder: &Path) -> BTreeMap<String, Vec<u8>> {
    let all = std::fs::read_dir(folder.join("my-1/instrument")).unwrap();
    all.map(|one| {
        let one = one.unwrap();
        let name = one.file_name().into_string().unwrap();
        (name, std::fs::read(one.path()).unwrap())
    })
    .collect()
}

#[test]
fn a_second_add_updates_it_and_a_name_in_use_is_refused() {
    let folder = Folder::new("publish-again");
    let mut instrument = instrument();
    add(&folder.path(), "my-1", "Neat upright", &instrument).unwrap();
    instrument.change(2, Change::Gain(3.0));
    add(&folder.path(), "my-1", " Neat upright ", &instrument).unwrap();
    assert_eq!(pack::installed(&folder.path()).len(), 1);

    let before = files(&folder.path());
    add(&folder.path(), "my-2", "Other", &instrument).unwrap();
    let error = add(&folder.path(), "my-2", "Neat upright", &instrument).unwrap_err();
    assert!(error.contains("already"), "{error}");
    assert_eq!(files(&folder.path()), before);
    assert!(add(&folder.path(), "my-3", "  ", &instrument).is_err());
    assert!(add(&folder.path(), "my-3", "Empty", &Instrument::default()).is_err());
}

#[test]
fn a_two_sided_recording_with_decimals_cut_inside_the_sound_is_the_same_in_both() {
    let folder = Folder::new("publish-decimals");
    let side = |level: f32| -> Vec<f32> {
        let one = tone(60, 0.5, level);
        // Too fine for 16 bits.
        one.iter().map(|sample| sample * 0.999_999).collect()
    };
    let audio = fq_media::Audio {
        sample_rate: crate::testing::RATE,
        left: side(0.5),
        right: Some(side(0.25)),
    };
    let heard = fq_maker::hear(&audio).unwrap();
    let named = fq_maker::Named::read("C4.wav");
    let item = crate::instrument::Item::read(1, "C4.wav".into(), heard, named, audio, vec![0.5]);
    let mut instrument = Instrument::default();
    instrument.add(vec![std::sync::Arc::new(item.unwrap())]);
    // Both ends in the middle of the sound, where a plain cut would click.
    instrument.change(1, Change::Trim(5_000, 15_000));
    add(&folder.path(), "my-1", "Cut", &instrument).unwrap();

    let bytes = std::fs::read(folder.path().join("my-1/instrument/000.wav")).unwrap();
    let audio = fq_media::read(&bytes).unwrap();
    for side in [&audio.left, audio.right.as_ref().unwrap()] {
        assert!(side[0].abs() < 0.001, "{}", side[0]);
        assert!(
            side[side.len() - 1].abs() < 0.001,
            "{}",
            side[side.len() - 1]
        );
        let step = side.windows(2).map(|two| (two[1] - two[0]).abs());
        assert!(step.fold(0.0, f32::max) < 0.05);
    }
    let here = rendered(instrument.song(), instrument.sounds());
    let (song, sounds) = as_echea_has_it(&folder.path(), "my-1");
    assert!(here == rendered(song, sounds), "they differ");
}
