//! MP3, AAC, Ogg and FLAC files. `sounds/README.md` says how they were made.

use std::path::PathBuf;
use std::process::Command;

use fq_media::{EXTENSIONS, MOST_FRAMES, Refused, read};

use crate::files::wav;

/// The kinds of file, and what `ffmpeg` needs to make one.
const KINDS: [(&str, &[&str]); 4] = [
    ("mp3", &["-c:a", "libmp3lame", "-b:a", "128k"]),
    ("m4a", &["-c:a", "aac", "-b:a", "128k"]),
    ("ogg", &["-c:a", "libvorbis", "-q:a", "5"]),
    ("flac", &["-c:a", "flac"]),
];
const IN_PARTS: [&str; 8] = [
    "-c:a",
    "aac",
    "-b:a",
    "128k",
    "-movflags",
    "frag_keyframe+delay_moov",
    "-frag_duration",
    "50000",
];
/// The name of each version of our sound, its channels and its sample rate.
const VERSIONS: [(&str, u16, u32); 4] = [
    ("mono-44100", 1, 44_100),
    ("mono-48000", 1, 48_000),
    ("stereo-44100", 2, 44_100),
    ("stereo-48000", 2, 48_000),
];

fn path(name: &str) -> PathBuf {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/reading/sounds");
    PathBuf::from(folder).join(name)
}

pub fn file(name: &str) -> Vec<u8> {
    std::fs::read(path(name)).unwrap()
}

/// One of each kind, in stereo at 44.1 kHz and in mono at 48 kHz.
pub fn one_of_each() -> Vec<(&'static str, Vec<u8>)> {
    let files = KINDS.iter().flat_map(|(kind, _)| {
        ["stereo-44100", "mono-48000"].map(|version| (*kind, file(&format!("{version}.{kind}"))))
    });
    files.collect()
}

/// Two falling notes and a little noise. The sides differ, so that swapping them shows.
fn our_sound(channels: u16, rate: u32) -> Vec<u8> {
    let frames = rate * 14 / 100;
    let mut noise = 1_u32;
    let mut samples = Vec::new();
    for frame in 0..frames {
        let time = f64::from(frame) / f64::from(rate);
        noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let hiss = (f64::from(noise >> 16) / 32_768.0 - 1.0) * 0.02;
        for (start, pitch) in [(0.0, 440.0), (0.05, 1_250.0)].iter().take(channels.into()) {
            // Each side has its own note, which starts suddenly and dies away.
            let since = time - start;
            let note = if since < 0.0 {
                0.0
            } else {
                (since * pitch * std::f64::consts::TAU).sin() * (-since * 25.0).exp() * 0.6
            };
            samples.push(((note + hiss) * 32_767.0) as i32 as u32);
        }
    }
    wav(rate, channels, 16, &samples)
}

#[test]
#[ignore = "it writes the files that the other tests read, and needs ffmpeg"]
fn make_the_compressed_files() {
    for (version, channels, rate) in VERSIONS {
        let original = path(&format!("original-{version}.wav"));
        std::fs::write(&original, our_sound(channels, rate)).unwrap();
        for (kind, options) in KINDS {
            let mut command = Command::new("ffmpeg");
            command
                .args(["-y", "-loglevel", "error", "-i"])
                .arg(&original);
            command.args(options).args(["-map_metadata", "-1"]);
            let made = command.arg(path(&format!("{version}.{kind}"))).status();
            assert!(made.unwrap().success(), "{version}.{kind}");
        }
    }
    // Written in parts of 50 ms, as if it were being recorded.
    let mut command = Command::new("ffmpeg");
    command.args(["-y", "-loglevel", "error", "-i"]);
    command
        .arg(path("original-stereo-44100.wav"))
        .args(IN_PARTS);
    assert!(
        command
            .arg(path("in-parts.m4a"))
            .status()
            .unwrap()
            .success()
    );
}

/// How far `a` must move to fit `b` best, in samples, and how alike they are then: 1 is the
/// same shape. What hangs over the edge counts against it, or falling notes would fit
/// themselves wherever their waves line up.
fn best_shift(a: &[f32], b: &[f32]) -> (isize, f64) {
    let product = |x: &[f32], y: &[f32]| {
        let products = x.iter().zip(y).map(|(x, y)| f64::from(*x) * f64::from(*y));
        products.sum::<f64>()
    };
    let most = (product(a, a) * product(b, b)).sqrt();
    let alike = |shift: isize| {
        let start = shift.unsigned_abs();
        let sum = if shift < 0 {
            product(a, &b[start..])
        } else {
            product(&a[start..], b)
        };
        sum / most
    };
    let shifts = (-1_200..=1_200).map(|shift| (shift, alike(shift)));
    shifts.max_by(|a, b| a.1.total_cmp(&b.1)).unwrap()
}

#[test]
fn a_flac_holds_exactly_the_original() {
    for (version, ..) in VERSIONS {
        let original = read(&file(&format!("original-{version}.wav"))).unwrap();
        let sound = read(&file(&format!("{version}.flac"))).unwrap();
        assert!(sound == original, "{version}");
    }
}

#[test]
fn a_compressed_sound_starts_and_ends_where_the_original_does() {
    for (version, channels, rate) in VERSIONS {
        let original = read(&file(&format!("original-{version}.wav"))).unwrap();
        for kind in ["mp3", "m4a", "ogg"] {
            let name = format!("{version}.{kind}");
            let sound = read(&file(&name)).unwrap_or_else(|refused| panic!("{name}: {refused}"));
            assert_eq!(sound.sample_rate, rate, "{name}");
            assert_eq!(sound.right.is_some(), channels == 2, "{name}");
            let sides = [
                (Some(sound.left), Some(&original.left)),
                (sound.right, original.right.as_ref()),
            ];
            for (side, original) in sides {
                let (Some(side), Some(original)) = (side, original) else {
                    continue;
                };
                // 1 ms.
                let most = rate as usize / 1_000;
                let (length, wanted) = (side.len(), original.len());
                assert!(
                    length.abs_diff(wanted) <= most,
                    "{name}: {length}, {wanted}"
                );
                let (shift, alike) = best_shift(&side, original);
                assert!(shift.unsigned_abs() <= most, "{name}: {shift}");
                assert!(alike > 0.95, "{name}: {alike}");
            }
        }
    }
}

#[test]
fn the_file_window_offers_compressed_files() {
    for (kind, _) in KINDS {
        assert!(EXTENSIONS.contains(&kind), "{kind}");
    }
}

/// An MP3 of this many pieces, each 384 bytes long and 24 ms of sound. One more at the start
/// only says how many follow, which is `claimed`.
pub fn longer_mp3(pieces: usize, claimed: u32) -> Vec<u8> {
    const PIECE: usize = 384;
    let short = file("mono-48000.mp3");
    let start = short.windows(4).position(|four| four == b"Info").unwrap() - 21;
    let (first, sound) = short[start..].split_at(PIECE);
    let sound = &sound[..sound.len() / PIECE * PIECE];
    let mut long = first.to_vec();
    long.extend(sound.iter().cycle().take(pieces * PIECE));
    // After the name and four bytes that say what else is there.
    long[21 + 8..21 + 12].copy_from_slice(&claimed.to_be_bytes());
    long
}

#[test]
fn a_damaged_piece_is_left_out_if_enough_is_left() {
    let whole = longer_mp3(110, 110);
    let frames = read(&whole).unwrap().left.len();
    let damage = |pieces: std::ops::Range<usize>| {
        let mut file = whole.clone();
        file[pieces.start * 384..pieces.end * 384].fill(0);
        read(&file).map(|sound| sound.left.len())
    };
    for lost in [1, 10] {
        let left = damage(50..50 + lost).unwrap();
        // The silence at the end is no longer where the file says, so some of it can stay.
        let least = frames - lost * 1_152;
        assert!((least..least + 1_152).contains(&left), "{lost}: {left}");
    }
    assert_eq!(damage(50..70), Err(Refused::Damaged));
}

#[test]
fn a_name_and_pictures_before_the_sound_are_skipped() {
    for name in ["stereo-44100.mp3", "stereo-44100.flac"] {
        let plain = file(name);
        // 300 bytes, in 7 bits each. A picture can hold what looks like the start of a sound.
        let mut tagged = b"ID3\x04\0\0\0\0\x02\x2C".to_vec();
        tagged.extend([0xFF, 0xFB, 0x90, 0x64].repeat(75));
        tagged.extend(&plain);
        assert!(read(&tagged) == read(&plain), "{name}");
    }
}

/// Puts `new` where `old` is, which must be in the file once.
fn replace(file: &mut [u8], old: &[u8], new: &[u8]) {
    let mut places = file.windows(old.len()).enumerate();
    let mut places = places.by_ref().filter(|(_, bytes)| *bytes == old);
    let (at, _) = places.next().unwrap();
    assert!(places.next().is_none());
    file[at..at + new.len()].copy_from_slice(new);
}

#[test]
fn an_m4a_says_which_part_to_play() {
    let plain = file("mono-48000.m4a");
    let whole = read(&plain).unwrap().left;
    // The list with one part to play: 140 thousandths of a second from frame 1,024.
    let part = |length: u32, start: i32| {
        let mut file = plain.clone();
        let line = |length: u32, start: i32| {
            [
                &b"elst\0\0\0\0\0\0\0\x01"[..],
                &length.to_be_bytes(),
                &start.to_be_bytes(),
            ]
            .concat()
        };
        replace(&mut file, &line(140, 1_024), &line(length, start));
        read(&file).unwrap().left
    };
    assert!(part(50, 1_024) == whole[..2_400]);
    assert!(part(50, 2_024) == whole[1_000..3_400]);
    assert!(part(0, 1_024) == whole);
    // Far enough in that the first piece is not unpacked at all. AAC makes up its own hiss, so
    // that differs a little.
    let (shift, alike) = best_shift(&part(50, 4_096), &whole[3_072..5_472]);
    assert!(shift == 0 && alike > 0.98, "{shift}, {alike}");
    // A pause before the sound, and nothing after it, plays everything.
    assert_eq!(part(50, -1).len(), 1_024 + whole.len());
}

#[test]
fn the_note_that_itunes_leaves_is_exact() {
    let part = |name: &[u8], contents: &[u8]| {
        let length = contents.len() as u32 + 8;
        [&length.to_be_bytes(), name, contents].concat()
    };
    let words = b"\0\0\0\x01\0\0\0\0 00000000 00000500 00000200 0000000000001000 00000000";
    let note = [
        part(b"mean", b"\0\0\0\0com.apple.iTunes"),
        part(b"name", b"\0\0\0\0iTunSMPB"),
        part(b"data", words),
    ];
    let list = part(b"ilst", &part(b"----", &note.concat()));
    let notes = part(b"udta", &part(b"meta", &[&[0; 4][..], &list].concat()));
    // In place of the notes that are there, at the end of the file.
    let mut file = file("mono-48000.m4a");
    let whole = read(&file).unwrap().left;
    let movie = file.windows(4).position(|name| name == b"moov").unwrap() - 4;
    let old = file.windows(4).position(|name| name == b"udta").unwrap() - 4;
    file.truncate(old);
    file.extend(notes);
    let length = (file.len() - movie) as u32;
    file[movie..movie + 4].copy_from_slice(&length.to_be_bytes());
    // 0x500 is 1,280: 256 later than the list of parts says.
    assert!(read(&file).unwrap().left == whole[256..256 + 0x1000]);
}

#[test]
fn ways_of_compressing_that_do_not_fit_are_named() {
    // The first piece of an Ogg file says what is in it.
    let mut opus = b"OpusHead\x01\x01\0\0\x80\xBB\0\0\0\0\0".to_vec();
    let mut ogg = ogg_page(2, 0, &opus);
    opus.fill(0);
    ogg.extend(ogg_page(0, 1, b"OpusTags\0\0\0\0\0\0\0\0"));
    ogg.extend(ogg_page(4, 2, &opus));
    assert_eq!(read(&ogg), Err(Refused::Unsupported("Opus".into())));

    // A number for the kind of AAC is in the first five bits of its description.
    let mut rare = file("mono-48000.m4a");
    let at = rare.windows(4).position(|name| name == b"esds").unwrap();
    let description = rare[at..]
        .windows(2)
        .position(|two| two == [0x11, 0x88])
        .unwrap();
    rare[at + description] = 0x09;
    let refused = Refused::Unsupported("a rare kind of AAC".into());
    assert_eq!(read(&rare), Err(refused));
}

fn ogg_page(flags: u8, number: u8, packet: &[u8]) -> Vec<u8> {
    let mut lengths = vec![255; packet.len() / 255];
    lengths.push((packet.len() % 255) as u8);
    ogg_page_of(flags, 7, number.into(), &lengths, packet)
}

/// A page of the stream `stream`. A packet goes on until a length below 255, and into the next
/// page if there is none.
fn ogg_page_of(flags: u8, stream: u32, number: u32, lengths: &[u8], contents: &[u8]) -> Vec<u8> {
    let mut page = b"OggS\0".to_vec();
    page.push(flags);
    // How far the sound has come, and which sound it is.
    page.extend([0; 8]);
    page.extend(stream.to_le_bytes());
    page.extend(number.to_le_bytes());
    page.extend([0; 4]);
    page.push(lengths.len() as u8);
    page.extend(lengths);
    page.extend(contents);
    fix_ogg_checksums(&mut page);
    page
}

/// Makes the checksum of every page right again. Otherwise the reader leaves out a changed
/// page before it looks inside.
pub fn fix_ogg_checksums(file: &mut [u8]) {
    let mut rest = file;
    while rest.starts_with(b"OggS") && rest.len() > 27 {
        let lines = usize::from(rest[26]);
        let Some(lengths) = rest.get(27..27 + lines) else {
            return;
        };
        let length = 27 + lines + lengths.iter().map(|l| usize::from(*l)).sum::<usize>();
        if length > rest.len() {
            return;
        }
        let (page, after) = rest.split_at_mut(length);
        page[22..26].fill(0);
        let sum = page.iter().fold(0_u32, |sum, byte| {
            (0..8).fold(sum ^ u32::from(*byte) << 24, |sum, _| {
                (sum << 1) ^ if sum >> 31 == 1 { 0x04C1_1DB7 } else { 0 }
            })
        });
        page[22..26].copy_from_slice(&sum.to_le_bytes());
        rest = after;
    }
}

/// An hour of silence in 40 kB: 2,637 pieces of 65,535 frames that are all the same.
pub fn an_hour_of_flac() -> Vec<u8> {
    let mut file = b"fLaC\x80\0\0\x22".to_vec();
    // The shortest and longest piece in frames, then in bytes, where 0 is unknown.
    file.extend([0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0, 0, 0]);
    // 48 kHz, one channel, 16 bits, and an unknown length. Then no checksum of the sound.
    file.extend([0x0B, 0xB8, 0x00, 0xF0, 0, 0, 0, 0]);
    file.extend([0; 16]);
    for number in 0..2_637_u32 {
        let start = file.len();
        // Its length follows in 16 bits. The rest is as it is for the whole file.
        file.extend([0xFF, 0xF8, 0x70, 0x00]);
        // The number is written as a letter is in UTF-8.
        let mut letter = [0; 4];
        let letter = char::from_u32(number).unwrap().encode_utf8(&mut letter);
        file.extend(letter.as_bytes());
        file.extend([0xFF, 0xFE]);
        file.push(checksum(&file[start..], 8, 0x07) as u8);
        // Every sample is the same, and it is 0.
        file.extend([0, 0, 0]);
        let sum = checksum(&file[start..], 16, 0x8005);
        file.extend((sum as u16).to_be_bytes());
    }
    file
}

/// A checksum of this many bits.
fn checksum(bytes: &[u8], bits: u32, key: u32) -> u32 {
    let sum = bytes.iter().fold(0, |sum, byte| {
        (0..8).fold(sum ^ u32::from(*byte) << (bits - 8), |sum, _| {
            (sum << 1) ^ if sum >> (bits - 1) & 1 == 1 { key } else { 0 }
        })
    });
    sum & ((1 << bits) - 1)
}

/// An `.m4a` that says it has a million pieces of one byte each: nearly six hours. It plays
/// this many thousandths of a second, or all if that is 0, from the frame `start`.
pub fn six_hours_of_m4a(length: u32, start: u32) -> Vec<u8> {
    const PIECES: [u8; 4] = 1_000_000_u32.to_be_bytes();
    let mut file = file("mono-48000.m4a");
    let name = |name: &[u8], skip: usize| {
        let at = file.windows(4).position(|four| four == name).unwrap();
        at + 8 + skip
    };
    // How many have the first length, how many are together, how large each is, and how many
    // there are.
    let places = [
        (name(b"stts", 4), PIECES),
        (name(b"stsc", 8), PIECES),
        (name(b"stsz", 0), [0, 0, 0, 1]),
        (name(b"stsz", 4), PIECES),
        (name(b"elst", 4), length.to_be_bytes()),
        (name(b"elst", 8), start.to_be_bytes()),
    ];
    for (at, number) in places {
        file[at..at + 4].copy_from_slice(&number);
    }
    file.resize(1_100_000, 0);
    file
}

#[test]
fn files_joined_end_to_end_are_read_whole() {
    let ogg = file("stereo-44100.ogg");
    let one = read(&ogg).unwrap().left;
    let two = read(&ogg.repeat(2)).unwrap().left;
    assert!(two == one.repeat(2));

    // Only the first says how long it is, and it speaks for itself alone.
    let mp3 = longer_mp3(110, 110);
    let one = read(&mp3).unwrap().left.len();
    let two = read(&mp3.repeat(2)).unwrap().left.len();
    // The silence between them stays.
    assert!(
        (2 * one..2 * one + 4 * 1_152).contains(&two),
        "{two}, {one}"
    );

    let different = [file("stereo-44100.ogg"), file("mono-48000.ogg")].concat();
    let refused = Refused::Unsupported("several different sounds".into());
    assert_eq!(read(&different), Err(refused));
}

#[test]
fn an_mp3_of_just_five_minutes_fits() {
    // The pieces hold a little more than fits, and the file says that some of it is silence at
    // the edges.
    let length = read(&longer_mp3(12_501, 12_501)).unwrap().left.len();
    const { assert!(12_501 * 1_152 > MOST_FRAMES) };
    assert!(
        (MOST_FRAMES - 1_152..=MOST_FRAMES).contains(&length),
        "{length}"
    );
}

#[test]
fn anything_around_an_mp3_is_left_out() {
    let plain = longer_mp3(110, 110);
    let sound = read(&plain).unwrap();
    assert!(read(&[&[0; 100][..], &plain].concat()).unwrap() == sound);
    // Some of these bytes look like the start of a piece.
    let mut number = 1_u32;
    let junk = std::iter::repeat_with(|| {
        number = number.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (number >> 24) as u8
    });
    let mut long = plain;
    long.extend(junk.take(300_000));
    assert!(read(&long).unwrap() == sound);
}

#[test]
fn a_tag_can_have_an_end_of_its_own() {
    let plain = file("mono-44100.flac");
    let tag = [
        &b"ID3\x04\0\x10\0\0\0\x05hello"[..],
        b"3DI\x04\0\x10\0\0\0\x05",
    ]
    .concat();
    assert!(read(&[tag, plain.clone()].concat()) == read(&plain));
}

#[test]
fn an_m4a_written_in_parts_is_read_whole() {
    let original = read(&file("original-stereo-44100.wav")).unwrap().left;
    let sound = read(&file("in-parts.m4a")).unwrap().left;
    // Nothing says how much silence is at the end, but it is less than one piece.
    let extra = sound.len().checked_sub(original.len()).unwrap();
    assert!(extra < 1_024, "{extra}");
    let (shift, alike) = best_shift(&sound, &original);
    assert!(shift.abs() <= 44 && alike > 0.95, "{shift}, {alike}");
}

#[test]
fn he_aac_is_refused_however_it_says_so() {
    // The description of plain AAC, and then that the high sounds are stored apart.
    let mut marked = file("mono-48000.m4a");
    let at = marked.windows(4).position(|name| name == b"esds").unwrap();
    let start = marked[at..]
        .windows(2)
        .position(|two| two == [0x11, 0x88])
        .unwrap();
    // ffmpeg writes the same mark, with a 0 for "not used".
    let used = &mut marked[at + start + 2..at + start + 5];
    assert_eq!(used, [0x56, 0xE5, 0x00]);
    used[2] = 0x80;
    let refused = || Err(Refused::Unsupported("HE-AAC".into()));
    assert_eq!(read(&marked), refused());

    // Only that the file counts at twice the rate.
    let mut doubled = file("mono-48000.m4a");
    let at = doubled.windows(4).position(|name| name == b"mdhd").unwrap() + 16;
    doubled[at..at + 4].copy_from_slice(&96_000_u32.to_be_bytes());
    assert_eq!(read(&doubled), refused());
}

/// An `.m4a` with this many copies of its track.
pub fn many_tracks(copies: usize) -> Vec<u8> {
    let file = file("mono-48000.m4a");
    let place = |name| file.windows(4).position(|four| four == name).unwrap() - 4;
    let (movie, track) = (place(b"moov"), place(b"trak"));
    let length = u32::from_be_bytes(*file[track..].first_chunk().unwrap()) as usize;
    let copied = file[track..track + length].repeat(copies);
    let mut many = [&file[..track], &copied, &file[track + length..]].concat();
    let length = (many.len() - movie) as u32;
    many[movie..movie + 4].copy_from_slice(&length.to_be_bytes());
    many
}

/// An `.m4a` of 210 pieces, which are the real ones again and again. Each is filled up to 512
/// bytes. It plays this many thousandths of a second, or all if that is 0, from `start`.
fn longer_m4a(length: u32, start: u32) -> Vec<u8> {
    const PIECES: [u8; 4] = 210_u32.to_be_bytes();
    let mut file = file("mono-48000.m4a");
    let name = |name: &[u8], skip: usize| {
        let at = file.windows(4).position(|four| four == name).unwrap();
        at + 8 + skip
    };
    let number = |at: usize| u32::from_be_bytes(*file[at..].first_chunk().unwrap());
    let mut from = number(name(b"stco", 4)) as usize;
    let mut pieces = Vec::new();
    for piece in 0..8 {
        let length = number(name(b"stsz", 8 + 4 * piece)) as usize;
        let mut filled = file[from..from + length].to_vec();
        filled.resize(512, 0);
        pieces.extend(filled);
        from += length;
    }
    let places = [
        (name(b"stts", 4), PIECES),
        (name(b"stsc", 8), PIECES),
        (name(b"stsz", 0), 512_u32.to_be_bytes()),
        (name(b"stsz", 4), PIECES),
        (name(b"stco", 4), (file.len() as u32 + 8).to_be_bytes()),
        (name(b"elst", 4), length.to_be_bytes()),
        (name(b"elst", 8), start.to_be_bytes()),
    ];
    for (at, number) in places {
        file[at..at + 4].copy_from_slice(&number);
    }
    file.extend((210 * 512 + 8_u32).to_be_bytes());
    file.extend(b"mdat");
    file.extend(pieces.iter().cycle().take(210 * 512));
    file
}

#[test]
fn a_part_far_into_an_m4a_is_the_right_one() {
    let whole = read(&longer_m4a(0, 0)).unwrap().left;
    assert!(whole.len() > 209 * 1_024);
    // Near enough to go through what comes before it, and far enough to jump over that.
    for start in [90 * 1_024 + 100, 150 * 1_024 + 100, 203 * 1_024] {
        let part = read(&longer_m4a(50, start as u32)).unwrap().left;
        let (shift, alike) = best_shift(&part, &whole[start..start + 2_400]);
        // The notes have nearly died away in some places, which leaves mostly made-up hiss.
        assert!(shift == 0 && alike > 0.9, "{start}: {shift}, {alike}");
    }
}

/// Numbers and how many bits each has, one straight after another. The lowest bit comes first.
fn packed(numbers: &[(u32, u32)]) -> Vec<u8> {
    let bits = numbers
        .iter()
        .flat_map(|(number, bits)| (0..*bits).map(move |bit| (number >> bit & 1) as u8));
    let bits: Vec<u8> = bits.collect();
    let bytes = bits.chunks(8);
    bytes
        .map(|byte| byte.iter().rev().fold(0, |sum, bit| sum << 1 | bit))
        .collect()
}

/// An Ogg file with this many tables for unpacking the sound, each with 131,072 lines of 31
/// numbers. That takes 16 MB of memory, but only 20 bytes of the file. Nothing comes after
/// them. In the last table, each line says it has `last` numbers.
pub fn large_tables(count: usize, last: u32) -> Vec<u8> {
    let original = file("mono-48000.ogg");
    let start = original.windows(7).position(|seven| seven == b"\x01vorbis");
    let start = start.unwrap();
    // Each number and how many bits it has.
    let mut numbers = vec![(count as u32 - 1, 8)];
    for table in 1..=count {
        let across = if table == count { last } else { 31 };
        // How every table starts, its size, that each of its lines has a code of 17 bits, and
        // that one number fills all of it.
        numbers.extend([
            (0x56_4342, 24),
            (across, 16),
            (1 << 17, 24),
            (1, 1),
            (16, 5),
        ]);
        numbers.extend([
            (1 << 17, 18),
            (1, 4),
            (0, 32),
            (0, 32),
            (15, 4),
            (0, 1),
            (0, 16),
        ]);
    }
    let tables = [&b"\x05vorbis"[..], &packed(&numbers)].concat();
    [
        ogg_page(2, 0, &original[start..start + 30]),
        ogg_page(0, 1, b"\x03vorbis\0\0\0\0\0\0\0\0\x01"),
        ogg_page(0, 2, &tables),
        ogg_page(4, 3, &[0; 20]),
    ]
    .concat()
}

#[test]
fn a_part_that_an_m4a_must_have_once_cannot_come_twice() {
    // The library uses the last. The limits must not be checked on another.
    let paths: [&[&[u8; 4]]; 8] = [
        &[b"moov"],
        &[b"moov", b"mvhd"],
        &[b"moov", b"trak", b"edts"],
        &[b"moov", b"trak", b"edts", b"elst"],
        &[b"moov", b"trak", b"mdia"],
        &[b"moov", b"trak", b"mdia", b"mdhd"],
        &[b"moov", b"trak", b"mdia", b"minf", b"stbl"],
        &[b"moov", b"trak", b"mdia", b"minf", b"stbl", b"stts"],
    ];
    for path in paths {
        let mut file = file("mono-48000.m4a");
        let place = |name: &&[u8; 4]| file.windows(4).position(|four| four == *name).unwrap() - 4;
        let places: Vec<usize> = path.iter().map(place).collect();
        let length =
            |file: &[u8], at: usize| u32::from_be_bytes(*file[at..].first_chunk().unwrap());
        let (last, parents) = places.split_last().unwrap();
        let added = length(&file, *last);
        for parent in parents {
            let longer = length(&file, *parent) + added;
            file[*parent..parent + 4].copy_from_slice(&longer.to_be_bytes());
        }
        let end = last + added as usize;
        file.splice(end..end, file[*last..end].to_vec());
        assert_eq!(read(&file), Err(Refused::Damaged), "{path:?}");
    }
}

/// An `.m4a` of 1 MB with this many more tracks. Each of their pieces is 0.1 MB long, and they
/// all use the same few.
pub fn tracks_with_large_pieces(copies: usize) -> Vec<u8> {
    let mut file = many_tracks(copies + 1);
    let places = |file: &[u8], name: &[u8; 4]| -> Vec<usize> {
        let fours = file.windows(4).enumerate();
        fours
            .filter_map(|(at, four)| (four == name).then_some(at))
            .collect()
    };
    for (track, at) in places(&file, b"tkhd").into_iter().enumerate() {
        file[at + 16..at + 20].copy_from_slice(&(track as u32 + 1).to_be_bytes());
    }
    for at in &places(&file, b"stsz")[1..] {
        file[at + 8..at + 12].copy_from_slice(&100_000_u32.to_be_bytes());
    }
    file.resize(1 << 20, 0);
    file
}

/// A part with nothing in it but its number, and then no sound.
const EMPTY_PART: &[u8] = b"\0\0\0\x18moof\0\0\0\x10mfhd\0\0\0\0\0\0\0\x09\0\0\0\x08mdat";

/// An `.m4a` written in parts, with this many more tracks and more parts, all of them empty.
/// `between` comes before the empty parts.
pub fn empty_parts(tracks: usize, parts: usize, between: &[u8]) -> Vec<u8> {
    let mut file = file("in-parts.m4a");
    let place = |file: &[u8], name: &[u8; 4]| {
        let mut fours = file.windows(4);
        fours.position(|four| four == name).unwrap() - 4
    };
    let length = |file: &[u8], at: usize| u32::from_be_bytes(*file[at..].first_chunk().unwrap());
    // Each has a number of its own, which is this far after its name.
    let copied: [(_, _, &[&[u8; 4]]); 2] =
        [(b"trex", 8, &[b"mvex", b"moov"]), (b"trak", 24, &[b"moov"])];
    for (name, number, parents) in copied {
        let at = place(&file, name);
        let end = at + length(&file, at) as usize;
        let mut copies = file[at..end].repeat(tracks);
        for (track, copy) in copies.chunks_mut(end - at).enumerate() {
            copy[4 + number..8 + number].copy_from_slice(&(track as u32 + 100).to_be_bytes());
        }
        for parent in parents {
            let at = place(&file, parent);
            let longer = length(&file, at) + copies.len() as u32;
            file[at..at + 4].copy_from_slice(&longer.to_be_bytes());
        }
        file.splice(end..end, copies);
    }
    // The real parts say where they are, and they have moved.
    let start = place(&file, b"moof");
    let moved = (start - place(&self::file("in-parts.m4a"), b"moof")) as u64;
    for at in start..file.len() - 24 {
        if file[at..].starts_with(b"tfhd") {
            let place = &mut file[at + 12..at + 20];
            let now = u64::from_be_bytes(*place.first_chunk().unwrap()) + moved;
            place.copy_from_slice(&now.to_be_bytes());
        }
    }
    file.extend(between);
    file.extend(EMPTY_PART.repeat(parts));
    file
}

/// An `.m4a` written in parts that starts to play 150 pieces into its sound. All of its parts are
/// empty, and after the first comes one that is shorter than it can be. This many follow it.
pub fn late_start_before_empty_parts(parts: usize) -> Vec<u8> {
    let mut file = empty_parts(0, 0, &[]);
    let place = |name: &[u8]| file.windows(4).position(|four| four == name).unwrap();
    // After the name, 4 bytes, how many lines there are, and the length in the only one.
    let start = place(b"elst") + 4 + 4 + 4 + 4;
    let first = place(b"moof") - 4;
    file[start..start + 4].copy_from_slice(&(150 * 1_024_u32).to_be_bytes());
    file.truncate(first);
    file.extend(EMPTY_PART);
    file.extend(b"\0\0\0\x02free");
    file.extend(EMPTY_PART.repeat(parts));
    file
}

/// This many joined sounds, each with the same stream numbers. The first stream of each has the
/// smallest setup there can be, and a piece without any sound. The others only start.
pub fn joined_streams(sounds: usize, streams: u32) -> Vec<u8> {
    let original = file("mono-48000.ogg");
    let start = original.windows(7).position(|seven| seven == b"\x01vorbis");
    let start = start.unwrap();
    let numbers = [
        // One table: two lines of one number, with codes of one bit each.
        &[
            (0, 8),
            (0x56_4342, 24),
            (1, 16),
            (2, 24),
            (0, 2),
            (0, 5),
            (0, 5),
            (0, 4),
        ][..],
        // A part that is always 0.
        &[(0, 6), (0, 16)],
        // One rough shape of the sound, with one point between its ends.
        &[
            (0, 6),
            (1, 16),
            (1, 5),
            (0, 4),
            (0, 3),
            (0, 2),
            (0, 8),
            (0, 2),
            (1, 4),
            (1, 1),
        ],
        // One way to store the rest, which stores nothing.
        &[
            (0, 6),
            (0, 16),
            (0, 24),
            (0, 24),
            (0, 24),
            (0, 6),
            (0, 8),
            (0, 4),
        ],
        // How those belong together, and one size of piece.
        &[(0, 6), (0, 16), (0, 4), (0, 24)],
        &[(0, 6), (0, 1), (0, 32), (0, 8), (1, 1)],
    ];
    let setup = [&b"\x05vorbis"[..], &packed(&numbers.concat())].concat();
    let mut sound = Vec::new();
    for stream in 0..streams {
        sound.extend(ogg_page_of(
            2,
            stream,
            0,
            &[30],
            &original[start..start + 30],
        ));
    }
    sound.extend(ogg_page_of(0, 0, 1, &[setup.len() as u8], &setup));
    sound.extend(ogg_page_of(4, 0, 2, &[1], &[0]));
    sound.repeat(sounds)
}

/// An Ogg file with this many more setup headers after its sound, as short as they can be.
pub fn setup_headers(count: usize) -> Vec<u8> {
    let mut file = file("mono-48000.ogg");
    let stream = u32::from_le_bytes(*file[14..].first_chunk().unwrap());
    for number in 0..count.div_ceil(250) {
        let here = (count - number * 250).min(250);
        let headers = b"\x05vorbis".repeat(here);
        let number = 100 + number as u32;
        file.extend(ogg_page_of(0, stream, number, &vec![7; here], &headers));
    }
    file
}

/// The same, but each of them starts on one page and ends on the next.
pub fn setup_headers_across_pages(count: usize) -> Vec<u8> {
    let mut file = file("mono-48000.ogg");
    let stream = u32::from_le_bytes(*file[14..].first_chunk().unwrap());
    let mut header = b"\x05vorbis".to_vec();
    header.resize(255, 0);
    // The end of one header, and the start of the next.
    for number in 0..=count {
        let (first, last) = (number == 0, number == count);
        let mut contents = if first { vec![] } else { vec![0] };
        let mut lengths = if first { vec![] } else { vec![1] };
        if !last {
            contents.extend(&header);
            lengths.push(255);
        }
        let flags = u8::from(!first);
        let number = 100 + number as u32;
        file.extend(ogg_page_of(flags, stream, number, &lengths, &contents));
    }
    file
}

/// Joined copies of an Ogg file, with this many false page starts after the first. Each says it
/// goes on for thousands of bytes. The zeros after them are longer than that, so none of the
/// false pages reaches the real ones.
pub fn false_pages(count: usize, zeros: usize, copies_after: usize) -> Vec<u8> {
    let sound = file("mono-48000.ogg");
    let false_pages = b"OggS\0\0\xff\xff".repeat(count);
    [
        &sound[..],
        &false_pages,
        &vec![0; zeros],
        &sound.repeat(copies_after),
    ]
    .concat()
}
