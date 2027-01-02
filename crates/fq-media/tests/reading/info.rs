//! What files say about their sound besides the sound.

use std::time::{Duration, Instant};

use fq_media::{Info, info};

use crate::files::{WHOLE, aiff_format, aiff_sound, form, riff, wav_format};

fn le(numbers: &[u32]) -> Vec<u8> {
    numbers.iter().flat_map(|n| n.to_le_bytes()).collect()
}

/// A sampler's part with this note and one loop of this kind, from `start` to `last`.
fn smpl(note: u32, kind: u32, start: u32, last: u32) -> Vec<u8> {
    le(&[0, 0, 0, note, 0, 0, 0, 1, 0, 0, kind, start, last, 0, 0])
}

fn acid(flags: u32, tempo: f32) -> Vec<u8> {
    le(&[flags, 60, 0, 8, 0x0004_0004, tempo.to_bits()])
}

fn wav_with(parts: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let format = wav_format(WHOLE, 48_000, 1, 16);
    let mut all: Vec<(&[u8; 4], &[u8])> = vec![(b"fmt ", &format), (b"data", &[0; 200])];
    all.extend(parts);
    riff(&all)
}

#[test]
fn a_wav_says_its_note_its_loop_and_its_tempo() {
    let file = wav_with(&[(b"smpl", &smpl(57, 0, 10, 89)), (b"acid", &acid(0, 92.4))]);
    let found = info(&file);
    assert_eq!(found.root_note, Some(57));
    assert_eq!(found.loop_within(100), Some((10, 90)));
    assert_eq!(found.tempo, Some(92.4));
    assert_eq!(found.key, None);
    let found = info(&wav_with(&[(b"inst", &[64, 0, 0, 0, 127, 1, 127])]));
    assert_eq!(found.root_note, Some(64));
}

#[test]
fn numbers_that_cannot_be_are_left_out() {
    for file in [
        wav_with(&[(b"smpl", &smpl(128, 0, 50, 10))]),
        // It goes backwards and forwards.
        wav_with(&[(b"smpl", &smpl(200, 1, 10, 50))]),
        wav_with(&[(b"acid", &acid(0, 19.9))]),
        wav_with(&[(b"acid", &acid(0, 301.0))]),
        wav_with(&[(b"acid", &acid(0, f32::NAN))]),
        // A single hit.
        wav_with(&[(b"acid", &acid(1, 120.0))]),
    ] {
        let found = info(&file);
        assert_eq!((found.root_note, found.tempo), (None, None), "{file:?}");
        assert_eq!(found.loop_within(100), None, "{file:?}");
    }
    // Past the end of the sound.
    let found = info(&wav_with(&[(b"smpl", &smpl(60, 0, 10, 100))]));
    assert_eq!(found.loop_within(100), None);
}

#[test]
fn an_aiff_says_its_note_and_its_loop() {
    // Two markers. "beg" with its length is 4 bytes, and "in" is 3 with a spare one.
    let mut marks = vec![0, 2];
    for (number, place, name) in [(1_u16, 20_u32, &b"\x03beg"[..]), (2, 80, b"\x02in\0")] {
        marks.extend(number.to_be_bytes());
        marks.extend(place.to_be_bytes());
        marks.extend(name);
    }
    let mut instrument = vec![55, 0, 0, 127, 1, 127, 0, 0];
    for number in [1_u16, 1, 2, 0, 0, 0] {
        instrument.extend(number.to_be_bytes());
    }
    let format = aiff_format(48_000, 1, 16, 100);
    let sound = aiff_sound(&[0; 200]);
    let file = form(
        b"AIFF",
        &[
            (b"COMM", &format),
            (b"INST", &instrument),
            (b"MARK", &marks),
            (b"SSND", &sound),
        ],
    );
    let found = info(&file);
    assert_eq!(found.root_note, Some(55));
    assert_eq!(found.loop_within(100), Some((20, 80)));
}

fn id3(version: u8, frames: &[(&str, &[u8])]) -> Vec<u8> {
    let mut all = Vec::new();
    for (name, contents) in frames {
        all.extend(name.as_bytes());
        let length = contents.len() as u32;
        if version == 2 {
            all.extend(&length.to_be_bytes()[1..]);
        } else {
            all.extend(length.to_be_bytes());
            all.extend([0, 0]);
        }
        all.extend(*contents);
    }
    let length = all.len() as u8;
    let mut file = vec![b'I', b'D', b'3', version, 0, 0, 0, 0, 0, length];
    file.extend(all);
    file.extend([0xFF, 0xFB, 0x90, 0]);
    file
}

fn says(tempo: f64, key: &str) -> Info {
    let mut found = Info::default();
    (found.tempo, found.key) = (Some(tempo), Some(key.into()));
    found
}

#[test]
fn an_mp3_says_its_tempo_and_key() {
    let wide = b"\x01\xFF\xFEF\0#\0m\0\0\0";
    for version in [3, 4] {
        let file = id3(version, &[("TBPM", b"\x0096"), ("TKEY", wide)]);
        assert_eq!(info(&file), says(96.0, "F#m"), "{version}");
    }
    let file = id3(2, &[("TBP", b"\x00174\0"), ("TKE", b"\x03Am")]);
    assert_eq!(info(&file), says(174.0, "Am"));
}

fn vorbis_comments(comments: &[&str]) -> Vec<u8> {
    let mut list = le(&[4]);
    list.extend(b"echo");
    list.extend(le(&[comments.len() as u32]));
    for comment in comments {
        list.extend(le(&[comment.len() as u32]));
        list.extend(comment.as_bytes());
    }
    list
}

#[test]
fn a_flac_and_an_ogg_say_their_tempo_and_key() {
    let list = vorbis_comments(&["TITLE=Loop", "bpm=96", "INITIALKEY=Am"]);
    let mut flac = b"fLaC".to_vec();
    flac.extend([0, 0, 0, 34]);
    flac.extend([0; 34]);
    flac.extend((0x8400_0000_u32 | list.len() as u32).to_be_bytes());
    flac.extend(&list);
    assert_eq!(info(&flac), says(96.0, "Am"));

    let page = |packet: &[u8]| {
        let mut lengths = vec![255_u8; packet.len() / 255];
        lengths.push((packet.len() % 255) as u8);
        let mut page = b"OggS\0\0".to_vec();
        page.extend([0; 8]);
        page.extend([7, 0, 0, 0]);
        page.extend([0; 8]);
        page.push(lengths.len() as u8);
        page.extend(lengths);
        page.extend(packet);
        page
    };
    // Long enough to need more than one length.
    let long = format!("LYRICS={}", "la ".repeat(200));
    let mut comments = b"\x03vorbis".to_vec();
    comments.extend(vorbis_comments(&[&long, "TEMPO=96", "KEY=Am"]));
    let mut ogg = page(b"\x01vorbis, and how it is stored");
    ogg.extend(page(&comments));
    assert_eq!(info(&ogg), says(96.0, "Am"));
}

fn boxed(name: &[u8; 4], contents: &[u8]) -> Vec<u8> {
    let mut all = (contents.len() as u32 + 8).to_be_bytes().to_vec();
    all.extend(name);
    all.extend(contents);
    all
}

#[test]
fn an_m4a_says_its_tempo_and_key() {
    let data = |value: &[u8]| boxed(b"data", &[&[0, 0, 0, 1, 0, 0, 0, 0], value].concat());
    let tempo = boxed(b"tmpo", &data(&[0, 96]));
    let name = boxed(b"name", b"\0\0\0\0initialkey");
    let mean = boxed(b"mean", b"\0\0\0\0com.apple.iTunes");
    let key = boxed(b"----", &[mean, name, data(b"Am")].concat());
    let list = boxed(b"ilst", &[tempo, key].concat());
    let meta = boxed(b"meta", &[&[0; 4][..], &list].concat());
    let movie = boxed(b"moov", &boxed(b"udta", &meta));
    let file = [boxed(b"ftyp", b"M4A \0\0\0\0"), movie].concat();
    assert_eq!(info(&file), says(96.0, "Am"));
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

#[test]
fn any_bytes_may_be_wrong_or_missing() {
    let list = vorbis_comments(&["bpm=96", "key=Am"]);
    let mut flac = b"fLaC".to_vec();
    flac.extend((0x8400_0000_u32 | list.len() as u32).to_be_bytes());
    flac.extend(&list);
    let data = boxed(b"data", &[0, 0, 0, 1, 0, 0, 0, 0, 0, 96]);
    let meta = boxed(
        b"meta",
        &[&[0; 4][..], &boxed(b"ilst", &boxed(b"tmpo", &data))].concat(),
    );
    let m4a = [
        boxed(b"ftyp", b"M4A "),
        boxed(b"moov", &boxed(b"udta", &meta)),
    ]
    .concat();
    let mut ogg = b"OggS\0\0".to_vec();
    ogg.extend([0; 20]);
    ogg.extend([2, 3, 9]);
    ogg.extend(b"abc\x03vorbis\0\0");
    let mark = [0, 1, 0, 1, 0, 0, 0, 5, 1, b'a'];
    let instrument = [60, 0, 0, 127, 1, 127, 0, 0, 0, 1, 0, 1, 0, 1];
    let files = [
        wav_with(&[(b"smpl", &smpl(57, 0, 10, 89)), (b"acid", &acid(0, 92.4))]),
        form(b"AIFF", &[(b"MARK", &mark), (b"INST", &instrument)]),
        id3(3, &[("TBPM", b"\x0096")]),
        id3(4, &[("TKEY", b"\x01\xFF\xFEA\0")]),
        flac,
        ogg,
        m4a,
    ];
    let mut random = Random(0x5EED);
    for file in &files {
        for length in 0..file.len() {
            let _ = info(&file[..length]);
        }
        let mut changed = file.clone();
        for _ in 0..50_000 {
            changed.copy_from_slice(file);
            for _ in 0..=random.below(4) {
                let at = random.below(changed.len());
                changed[at] = [0, 1, 0x7F, 0x80, 0xFF, random.below(256) as u8][random.below(6)];
            }
            let found = info(&changed);
            assert!(found.tempo.is_none_or(|t| (20.0..=300.0).contains(&t)));
            assert!(found.root_note.is_none_or(|n| n <= 127));
            assert!(found.key.as_ref().is_none_or(|k| k.len() <= 64));
            assert!(
                found
                    .loop_within(1_000)
                    .is_none_or(|(a, b)| a < b && b <= 1_000)
            );
        }
    }
}

#[test]
fn a_large_file_of_nothing_takes_no_time() {
    // Millions of empty parts.
    let mut file = riff(&[]);
    file.resize(64 << 20, 0);
    let start = Instant::now();
    assert_eq!(info(&file), Info::default());
    assert!(start.elapsed() < Duration::from_millis(100));
}
