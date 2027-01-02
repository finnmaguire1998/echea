//! The limits on how long a file can be are in minutes, whatever its sample rate.

use fq_media::{Refused, read, read_long, read_saved, read_saved_long};

use crate::files::{WHOLE, riff, wav_format};

/// 8 bits and one channel: a byte for each frame.
fn file(rate: u32, seconds: usize, more: usize) -> Vec<u8> {
    let format = wav_format(WHOLE, rate, 1, 8);
    riff(&[
        (b"fmt ", &format),
        (b"data", &vec![0x80; rate as usize * seconds + more]),
    ])
}

#[test]
fn every_rate_has_the_same_minutes() {
    for rate in [44_100, 48_000, 96_000] {
        let frames = rate as usize * 300;
        assert_eq!(
            read(&file(rate, 300, 0)).unwrap().left.len(),
            frames,
            "{rate}"
        );
        let too_long = Refused::TooLong {
            seconds: 301,
            most: 300,
        };
        assert_eq!(read(&file(rate, 300, 1)).unwrap_err(), too_long, "{rate}");
        assert!(read_long(&file(rate, 600, 0)).is_ok(), "{rate}");
        let too_long = Refused::TooLong {
            seconds: 601,
            most: 600,
        };
        assert_eq!(
            read_long(&file(rate, 600, 1)).unwrap_err(),
            too_long,
            "{rate}"
        );
    }
    assert!(read(&file(192_000, 300, 0)).is_ok());
    assert!(read(&file(192_000, 300, 1)).is_err());
}

/// A song from before may hold more minutes at a low rate than can be added now.
#[test]
fn what_a_song_already_holds_is_still_read() {
    // 14.4 million samples at 44,100 are 326 seconds.
    let file_44 = file(44_100, 326, 0);
    assert!(read(&file_44).is_err());
    assert!(read_saved(&file_44).is_ok());
    let long = file(44_100, 650, 0);
    assert!(read_long(&long).is_err());
    assert!(read_saved_long(&long).is_ok());
    // And it has the minutes of the high rates too.
    assert!(read_saved(&file(96_000, 300, 0)).is_ok());
    assert!(read_saved_long(&file(96_000, 600, 0)).is_ok());
    assert!(read_saved(&file(96_000, 301, 0)).is_err());
}
