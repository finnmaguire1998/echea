//! Checks that a release can be saved and opened, whatever happened to its file.

mod common;

use common::{Random, release};
use fq_devices::{compressor, equaliser, limiter};
use fq_master::{
    Aim, COMPRESSOR, EFFECTS, EQUALISER, LIMITER, MOST_SONGS, Release, Song, Source, Unreadable,
};
use serde_json::{Value, json};

fn full() -> Release {
    let mut release = release();
    release.aim = Aim::Loud;
    let mut first = Song::new(
        7,
        "Low tide “2”\n",
        Source::File("/Mixes/Low tide é.wav".into()),
    );
    first.beside_db = -2.1;
    first.effects[COMPRESSOR].on = false;
    first.effects[LIMITER]
        .values
        .insert(limiter::CEILING.0, 0.1 + 0.2);
    let from = Source::Echea {
        song: "/Songs/Glass.echea".into(),
        id: "5f0c".into(),
    };
    release.songs = vec![first, Song::new(u64::MAX, "", from)];
    release
}

fn value(release: &Release) -> Value {
    serde_json::from_slice(&release.write()).unwrap()
}

fn read(value: &Value) -> Result<Release, Unreadable> {
    Release::read(value.to_string().as_bytes())
}

#[test]
fn a_saved_release_opens_the_same() {
    for release in [release(), full()] {
        let bytes = release.write();
        let opened = Release::read(&bytes).unwrap();
        assert_eq!(opened, release);
        assert_eq!(opened.write(), bytes);
    }
    let text = String::from_utf8(full().write()).unwrap();
    for part in [
        "\"version\": 1",
        "\"aim\": \"loud\"",
        "\"file\": \"/Mixes/Low tide é.wav\"",
        "\"beside_db\": -2.1",
    ] {
        assert!(text.contains(part), "{part} in {text}");
    }
}

#[test]
fn every_value_of_a_control_comes_back_exactly() {
    let mut random = Random(11);
    let mut release = full();
    for control in 0..5_000 {
        let value = f32::from_bits(random.next());
        if value.is_finite() {
            release.songs[0].effects[EQUALISER]
                .values
                .insert(control, value);
        }
    }
    assert_eq!(Release::read(&release.write()).unwrap(), release);
}

#[test]
fn a_new_song_starts_as_agreed() {
    let song = Song::new(1, "A", Source::File("a.wav".into()));
    assert_eq!(release().aim, Aim::Balanced);
    assert_eq!(song.beside_db, 0.0);
    assert!(song.effects.iter().all(|effect| effect.on));
    assert_eq!(
        song.effects.each_ref().map(|effect| &effect.kind[..]),
        EFFECTS
    );
    let value = |place: usize, control: u32| song.effects[place].values[&control];
    // The types are Bell, Low shelf and High shelf, from 0.
    for (point, shape, hertz) in [
        (0, 1.0, 80.0),
        (1, 0.0, 300.0),
        (2, 0.0, 3_000.0),
        (3, 2.0, 8_000.0),
    ] {
        assert_eq!(value(EQUALISER, equaliser::on(point).0), 1.0);
        assert_eq!(value(EQUALISER, equaliser::shape(point).0), shape);
        assert_eq!(value(EQUALISER, equaliser::frequency(point).0), hertz);
        assert_eq!(value(EQUALISER, equaliser::gain(point).0), 0.0);
    }
    // "Glue the mix".
    assert_eq!(value(COMPRESSOR, compressor::STRENGTH.0), 2.0);
    assert_eq!(value(COMPRESSOR, compressor::KEEP_BASS_OUT.0), 100.0);
    assert_eq!(value(COMPRESSOR, compressor::LEVEL.0), 0.0);
    assert_eq!(value(LIMITER, limiter::CEILING.0), -1.0);
}

#[test]
fn what_a_newer_version_added_is_kept() {
    let mut newer = value(&full());
    newer["artist"] = json!({"name": "Someone"});
    newer["songs"][0]["fade"] = json!([1, 2.5]);
    newer["songs"][0]["effects"][1]["kind"] = json!("freequency.from-the-future");
    newer["songs"][0]["effects"][1]["side"] = json!("left");
    newer["songs"][0]["effects"][0]["values"]["4000000000"] = json!(0.25);
    let mut release = read(&newer).unwrap();
    assert_eq!(value(&release), newer);
    // And when something else changes.
    release.aim = Aim::Gentle;
    newer["aim"] = json!("gentle");
    assert_eq!(value(&release), newer);
}

#[test]
fn a_newer_format_is_refused_with_a_clear_message() {
    for version in [json!(2), json!(u64::MAX)] {
        let mut newer = value(&full());
        newer["version"] = version;
        // It may look like nothing that this version knows.
        newer["songs"] = json!("elsewhere");
        let error = read(&newer).unwrap_err();
        assert_eq!(error, Unreadable::Newer);
        assert!(error.to_string().contains("newer version"));
        assert!(error.to_string().contains("Update"));
    }
}

#[test]
fn a_release_that_cannot_be_right_is_damaged() {
    let good = value(&full());
    assert!(read(&good).is_ok());
    let changes: [fn(&mut Value); 13] = [
        |all| *all = json!([]),
        |all| all["version"] = json!(0),
        |all| all["version"] = json!("1"),
        |all| all["version"] = json!(-1),
        |all| _ = all.as_object_mut().unwrap().remove("version"),
        |all| _ = all.as_object_mut().unwrap().remove("songs"),
        |all| all["aim"] = json!("loudest"),
        |all| all["songs"][0]["beside_db"] = json!(1e300),
        |all| all["songs"][0]["beside_db"] = json!(null),
        |all| all["songs"][0]["effects"][0]["values"]["11"] = json!(1e300),
        |all| _ = all["songs"][0]["effects"].as_array_mut().unwrap().pop(),
        // Two songs with one id.
        |all| all["songs"][1]["id"] = json!(7),
        |all| {
            let song = all["songs"][0].clone();
            let songs = (0..=MOST_SONGS).map(|id| {
                let mut song = song.clone();
                song["id"] = json!(id);
                song
            });
            all["songs"] = songs.collect();
        },
    ];
    for (i, change) in changes.iter().enumerate() {
        let mut damaged = good.clone();
        change(&mut damaged);
        assert_eq!(read(&damaged), Err(Unreadable::Damaged), "{i}");
    }
    assert!(Unreadable::Damaged.to_string().contains("damaged"));
}

#[test]
fn damaged_bytes_never_crash() {
    let good = full().write();
    for length in 0..good.len() - 2 {
        assert_eq!(Release::read(&good[..length]), Err(Unreadable::Damaged));
    }
    let mut random = Random(5);
    for _ in 0..20_000 {
        let mut bytes = good.clone();
        for _ in 0..=random.next() % 3 {
            let at = random.next() as usize % bytes.len();
            bytes[at] = random.next() as u8;
        }
        // Whatever can still be read can be saved and opened again.
        if let Ok(release) = Release::read(&bytes) {
            assert_eq!(Release::read(&release.write()), Ok(release));
        }
    }
    let deep = [b"{\"songs\":".to_vec(), vec![b'['; 1_000_000]].concat();
    assert_eq!(Release::read(&deep), Err(Unreadable::Damaged));
}

#[test]
fn a_number_that_makes_no_sense_does_not_spoil_the_file() {
    let mut release = full();
    release.songs[0].beside_db = f32::NAN;
    release.songs[1].effects[LIMITER]
        .values
        .insert(limiter::CEILING.0, f32::INFINITY);
    let opened = Release::read(&release.write()).unwrap();
    assert_eq!(opened.songs[0].beside_db, 0.0);
    assert!(
        !opened.songs[1].effects[LIMITER]
            .values
            .contains_key(&limiter::CEILING.0)
    );
}
