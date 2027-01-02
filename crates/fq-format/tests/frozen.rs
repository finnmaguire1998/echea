//! A frozen track is saved with its song.

mod common;

use common::{open_text, text_of};
use fq_model::{Frozen, Song, SoundFile};

#[test]
fn a_frozen_track_comes_back_from_the_song_file() {
    let song = Song::default();
    let (id, track) = song.tracks().next().unwrap();
    let frozen = Frozen {
        sound: SoundFile {
            file: "0123456789abcdef.wav".into(),
            name: "Track 1".into(),
            sample_rate: 48_000,
            frames: 96_000,
        },
        start: 161_280,
        fingerprint: u64::MAX - 5,
    };
    let track = track.clone().with_frozen(Some(frozen.clone()));
    let frozen_song = Song::with_track(id, track).unwrap();
    let read = open_text(&text_of(&frozen_song)).unwrap();
    assert_eq!(read.problems, [""; 0]);
    assert_eq!(read.song.track(id).unwrap().frozen(), Some(&frozen));
    assert!(!text_of(&song).contains("frozen"));
}
