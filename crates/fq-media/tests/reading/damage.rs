//! Damaged files. Nothing in one may crash the reader, hang it or fill the memory.

use std::time::{Duration, Instant};

use fq_media::{Audio, MOST_FRAMES, Refused, read};

use crate::files::{
    DECIMAL, EXTENSIBLE, WHOLE, aifc, aiff, aiff_format, aiff_sound, extensible, form, riff, wav,
    wav_format,
};
use crate::{apple, compressed};

/// One of every kind of file, and some that are refused, with 48 bytes of sound each.
fn small_files() -> Vec<Vec<u8>> {
    let sound: Vec<u8> = (100..148).collect();
    let samples = |bits: u16| (1..=384 / u32::from(bits)).collect::<Vec<_>>();
    let mut files = Vec::new();
    for channels in [1, 2] {
        for bits in [8, 16, 24, 32] {
            files.push(wav(48_000, channels, bits, &samples(bits)));
            files.push(aiff(48_000, channels, bits, &samples(bits)));
            files.push(aifc(b"sowt", 48_000, channels, bits, &sound));
        }
        for bits in [32, 64] {
            let format = wav_format(DECIMAL, 48_000, channels, bits);
            files.push(riff(&[(b"fmt ", &format), (b"data", &sound)]));
            let kind = if bits == 32 { b"fl32" } else { b"FL64" };
            files.push(aifc(kind, 48_000, channels, bits, &sound));
        }
    }
    // Other parts around the sound, one of an odd length, and the sound first.
    let format = extensible(WHOLE, 48_000, 2, 24);
    let parts: [(&[u8; 4], &[u8]); 4] = [
        (b"LIST", b"odd"),
        (b"fmt ", &format),
        (b"data", &sound),
        (b"id3 ", b"name"),
    ];
    files.push(riff(&parts));
    files.push(riff(&[parts[2], parts[0], parts[1]]));
    let format = aiff_format(48_000, 2, 16, 12);
    let sound = aiff_sound(&sound);
    files.push(form(
        b"AIFF",
        &[(b"SSND", &sound), (b"NAME", b"odd"), (b"COMM", &format)],
    ));
    // Refused: too many channels, and a kind that this cannot read.
    files.push(wav(48_000, 6, 16, &samples(16)));
    files.push(riff(&[
        (b"fmt ", &wav_format(EXTENSIBLE, 48_000, 1, 16)),
        (b"data", &sound),
    ]));
    files
}

fn files_from_a_mac() -> Vec<Vec<u8>> {
    apple::files().map(|(_, file)| file).collect()
}

const LIMIT: Duration = Duration::from_secs(1);

/// Reads a file, and checks what must hold for every file there could be.
#[track_caller]
fn read_safely(file: &[u8]) -> Result<Audio, Refused> {
    // A sample takes at least a byte.
    read_within(file, file.len())
}

/// The same for a compressed file, where a few bytes can hold a lot of sound.
#[track_caller]
fn unpack_safely(file: &[u8]) -> Result<Audio, Refused> {
    read_within(file, 2 * MOST_FRAMES)
}

/// Only how long the sound is, so that a failed test does not print all of it.
#[track_caller]
fn length_of(file: &[u8]) -> Result<usize, Refused> {
    unpack_safely(file).map(|sound| sound.left.len())
}

#[track_caller]
fn read_within(file: &[u8], most_samples: usize) -> Result<Audio, Refused> {
    let start = Instant::now();
    let result = read(file);
    if start.elapsed() >= LIMIT {
        // Perhaps the computer was busy with something else, so try once more.
        let start = Instant::now();
        let _ = read(file);
        // Only the start, because one of the files is large.
        let beginning = &file[..file.len().min(100)];
        assert!(start.elapsed() < LIMIT, "too slow: {beginning:?}");
    }
    match &result {
        Ok(audio) => {
            let right = audio.right.as_ref();
            assert!(right.is_none_or(|right| right.len() == audio.left.len()));
            // What was reserved counts, and not only what was used.
            let samples = audio.left.capacity() + right.map_or(0, Vec::capacity);
            assert!(samples <= most_samples, "{samples} samples: {file:?}");
            assert!(!audio.left.is_empty());
            let mut all = audio.left.iter().chain(right.into_iter().flatten());
            assert!(all.all(|sample| sample.is_finite()));
            assert!((8_000..=192_000).contains(&audio.sample_rate));
        }
        // The only one with words from the file.
        Err(Refused::Unsupported(kind)) => {
            assert!(
                !kind.is_empty() && !kind.contains(char::is_control),
                "{kind:?}"
            );
        }
        Err(_) => {}
    }
    result
}

#[test]
fn a_file_may_end_anywhere() {
    for file in [small_files(), files_from_a_mac()].concat() {
        let whole = read_safely(&file);
        for length in 0..file.len() {
            if let Ok(part) = read_safely(&file[..length]) {
                let whole = whole.as_ref().unwrap();
                assert!(whole.left.starts_with(&part.left), "{length} of {file:?}");
            }
        }
    }
}

/// Marsaglia's xorshift, so that every run makes the same changes.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as usize % limit
    }
}

// Four tests, because they run side by side.
#[test]
fn any_bytes_of_a_wav_may_be_wrong() {
    change_bytes(small_files(), b"RIFF");
}

#[test]
fn any_bytes_of_an_aiff_may_be_wrong() {
    change_bytes(small_files(), b"FORM");
}

#[test]
fn any_bytes_of_a_wav_from_a_mac_may_be_wrong() {
    change_bytes(files_from_a_mac(), b"RIFF");
}

#[test]
fn any_bytes_of_an_aiff_from_a_mac_may_be_wrong() {
    change_bytes(files_from_a_mac(), b"FORM");
}

/// Changes each of the files that start with this 100,000 times.
fn change_bytes(files: Vec<Vec<u8>>, start: &[u8]) {
    let mut random = Random(0x5EED);
    let (mut read, mut refused) = (0, 0);
    for file in files.iter().filter(|file| file.starts_with(start)) {
        let mut changed = file.clone();
        for _ in 0..100_000 {
            changed.copy_from_slice(file);
            change_a_few(&mut changed, &mut random);
            match read_safely(&changed) {
                Ok(_) => read += 1,
                Err(_) => refused += 1,
            }
        }
    }
    // Otherwise the changes reach too little of the reader. Few of them matter in the files
    // from a Mac, which are mostly filler.
    assert!(
        read > 10_000 && refused > 1_000,
        "{read} read, {refused} refused"
    );
}

fn change_a_few(file: &mut [u8], random: &mut Random) {
    // Numbers at the edges find more than others do.
    const LIKELY: [u8; 6] = [0, 1, 0x7F, 0x80, 0xFE, 0xFF];
    for _ in 0..=random.below(4) {
        let at = random.below(file.len());
        file[at] = match LIKELY.get(random.below(12)) {
            Some(likely) => *likely,
            None => random.below(256) as u8,
        };
    }
}

// A test for each kind, because they run side by side.
#[test]
fn an_mp3_may_be_damaged_anywhere() {
    damage_compressed("mp3");
}

#[test]
fn an_m4a_may_be_damaged_anywhere() {
    damage_compressed("m4a");
}

#[test]
fn an_ogg_may_be_damaged_anywhere() {
    damage_compressed("ogg");
}

#[test]
fn a_flac_may_be_damaged_anywhere() {
    damage_compressed("flac");
}

/// Cuts two files of this kind at every byte, and changes them 25,000 times. That makes
/// 100,000 for all four kinds.
fn damage_compressed(kind: &str) {
    let mut random = Random(0x5EED);
    let (mut read, mut refused) = (0, 0);
    let files = compressed::one_of_each().into_iter();
    for (_, file) in files.filter(|(name, _)| *name == kind) {
        for length in 0..file.len() {
            let _ = unpack_safely(&file[..length]);
        }
        let mut changed = file.clone();
        // The start of a file says the most about it, so half of the changes are there.
        for time in 0..12_500 {
            changed.copy_from_slice(&file);
            let most = if time % 2 == 0 { 512 } else { file.len() };
            change_a_few(&mut changed[..most], &mut random);
            if kind == "ogg" && time % 4 < 2 {
                compressed::fix_ogg_checksums(&mut changed);
            }
            match unpack_safely(&changed) {
                Ok(_) => read += 1,
                Err(_) => refused += 1,
            }
        }
    }
    // Otherwise the changes reach too little of the reader.
    assert!(
        read > 1_000 && refused > 1_000,
        "{read} read, {refused} refused"
    );
}

#[test]
fn a_small_file_with_hours_of_sound_is_refused_quickly() {
    let file = compressed::an_hour_of_flac();
    assert!(file.len() < 50_000);
    let hour = Refused::TooLong {
        seconds: 3_601,
        most: 300,
    };
    assert_eq!(
        unpack_safely(&file).map(|sound| sound.left.len()),
        Err(hour)
    );

    let refused = unpack_safely(&compressed::six_hours_of_m4a(0, 0)).map(|sound| sound.left.len());
    let Err(Refused::TooLong { seconds, most: 300 }) = refused else {
        panic!("{refused:?}");
    };
    assert!(seconds.abs_diff(1_024_000_000 / 48_000) < 2, "{seconds}");
}

#[test]
fn hours_that_are_not_played_take_no_time() {
    // Only the start, and only the end.
    let _ = unpack_safely(&compressed::six_hours_of_m4a(100, 1_024));
    let _ = unpack_safely(&compressed::six_hours_of_m4a(100, 1_000_000_000));
    // The library goes through every track for every piece.
    assert!(unpack_safely(&compressed::many_tracks(3)).is_ok());
    let many = compressed::many_tracks(5_100);
    assert_eq!(unpack_safely(&many), Err(Refused::Damaged));
    // An MP3 that says it has one piece, and has 12 minutes of them.
    let file = compressed::longer_mp3(30_000, 1);
    let twelve = Refused::TooLong {
        seconds: 720,
        most: 300,
    };
    assert_eq!(
        unpack_safely(&file).map(|sound| sound.left.len()),
        Err(twelve)
    );
}

#[test]
fn a_small_file_cannot_fill_the_memory() {
    // 4 GB of tables.
    let file = compressed::large_tables(256, 31);
    assert!(file.len() < 7_000);
    assert_eq!(unpack_safely(&file), Err(Refused::Damaged));
    // Joined sounds have tables of their own, which take time to make.
    let sound = compressed::file("stereo-48000.ogg");
    assert!(unpack_safely(&sound.repeat(20)).is_ok());
    assert_eq!(unpack_safely(&sound.repeat(1_000)), Err(Refused::Damaged));
}

#[test]
fn empty_parts_of_an_m4a_cannot_add_up() {
    // The library remembers something about each track for each part.
    assert!(unpack_safely(&compressed::empty_parts(3, 100, &[])).is_ok());
    let many_tracks = compressed::empty_parts(1_000, 10_000, &[]);
    assert_eq!(unpack_safely(&many_tracks), Err(Refused::Damaged));
    // It goes through all of them again for each new one.
    let many_parts = compressed::empty_parts(0, 100_000, &[]);
    assert_eq!(unpack_safely(&many_parts), Err(Refused::Damaged));
    // After a part that is shorter than it can be, nothing more is read.
    let hidden = compressed::empty_parts(0, 100_000, b"\0\0\0\x02free");
    let sound = unpack_safely(&compressed::file("in-parts.m4a"));
    assert!(unpack_safely(&hidden) == sound);
}

#[test]
fn a_jump_over_a_broken_part_of_an_m4a_is_refused() {
    let file = compressed::late_start_before_empty_parts(100_000);
    assert_eq!(length_of(&file), Err(Refused::Damaged));
}

#[test]
fn joined_sounds_with_many_streams_cannot_add_up() {
    // The library looks through the end of the file for each stream of each sound.
    let file = compressed::joined_streams(1_400, 20);
    assert_eq!(length_of(&file), Err(Refused::Damaged));
    // As many joined sounds as an ordinary file could have.
    let sound = compressed::file("mono-48000.ogg");
    assert!(unpack_safely(&sound.repeat(50)).is_ok());
}

#[test]
fn setup_headers_of_an_ogg_cannot_add_up() {
    // The library adds each to those before it.
    let file = compressed::setup_headers(200_000);
    assert_eq!(length_of(&file), Err(Refused::Damaged));
    let file = compressed::setup_headers_across_pages(10_000);
    assert_eq!(length_of(&file), Err(Refused::Damaged));
}

#[test]
fn false_page_starts_in_an_ogg_cannot_add_up() {
    // The library reads as much as each says it has, and then goes back to look for the next.
    let file = compressed::false_pages(524_288, 20_000, 20);
    assert_eq!(length_of(&file), Err(Refused::Damaged));
}

#[test]
fn an_ogg_with_one_false_page_start_is_read_whole() {
    let sound = unpack_safely(&compressed::file("mono-48000.ogg")).unwrap();
    let damaged = compressed::false_pages(1, 0, 19);
    assert_eq!(length_of(&damaged), Ok(20 * sound.left.len()));
}

#[test]
fn the_same_bytes_cannot_be_used_again_and_again() {
    let file = compressed::tracks_with_large_pieces(200);
    assert_eq!(unpack_safely(&file), Err(Refused::Damaged));
}

#[test]
fn a_fault_in_the_library_does_not_stop_the_app() {
    // It works out the size of this table in 32 bits, which is too few. In a build with checks
    // for that, as this one, it panics.
    let file = compressed::large_tables(1, 65_535);
    assert_eq!(unpack_safely(&file), Err(Refused::Damaged));
}

#[test]
fn many_empty_parts_are_no_trouble() {
    // About 130,000 parts, none of them known, with nothing in them. That takes a moment,
    // but looking through the rest of the file for each one would take minutes.
    let mut file = riff(&[]);
    file.resize(1 << 20, 0);
    assert_eq!(read_safely(&file), Err(Refused::Damaged));
}
