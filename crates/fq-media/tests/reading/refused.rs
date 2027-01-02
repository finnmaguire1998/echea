use fq_media::{MOST_FRAMES, Refused, read};

use crate::files::{
    DECIMAL, EXTENSIBLE, WHOLE, aifc, aiff, aiff_format, aiff_sound, extensible, form, riff, wav,
    wav_format,
};

#[track_caller]
fn check(file: &[u8], refused: Refused, sentence: &str) {
    // Not the samples, because a failure would print them all.
    let frames = read(file).map(|audio| audio.left.len());
    assert_eq!(frames, Err(refused.clone()));
    assert_eq!(refused.to_string(), sentence);
}

fn wav_of(format: &[u8]) -> Vec<u8> {
    riff(&[(b"fmt ", format), (b"data", &[0; 48])])
}

#[test]
fn other_kinds_of_file_are_unknown() {
    let sentence = "Echea cannot read this kind of file. Try a WAV or an AIFF.";
    let mut film = wav(48_000, 1, 16, &[0]);
    film[8..12].copy_from_slice(b"AVI ");
    // Its name may end in .wav, but this is an MP3.
    let files: [&[u8]; 6] = [
        b"",
        b"RIFF",
        b"RIFF\0\0\0\0WAV",
        b"ID3\x04 an MP3",
        b"Hello",
        &film,
    ];
    for file in files {
        check(file, Refused::Unknown, sentence);
    }
}

#[test]
fn ways_of_storing_that_do_not_fit_are_named() {
    let names = [
        (2, 4, "ADPCM"),
        (0x11, 4, "ADPCM"),
        (6, 8, "A-law"),
        (7, 8, "µ-law"),
        (0x55, 0, "MP3"),
        (0x161, 16, "WAV type 353"),
        (WHOLE, 12, "12-bit numbers"),
        (WHOLE, 64, "64-bit numbers"),
        (DECIMAL, 16, "16-bit decimals"),
    ];
    for (kind, bits, name) in names {
        let sentence =
            format!("This sound is stored as {name}, which Echea cannot read. Try a plain WAV.");
        // A film's sound may have more channels, but this is what matters first.
        for channels in [1, 6] {
            let file = wav_of(&wav_format(kind, 48_000, channels, bits));
            check(&file, Refused::Unsupported(name.into()), &sentence);
        }
        let file = wav_of(&extensible(kind, 48_000, 1, bits));
        check(&file, Refused::Unsupported(name.into()), &sentence);
    }
    // The long form can name kinds that have no number.
    let mut format = extensible(WHOLE, 48_000, 1, 16);
    format[39] = 0;
    let refused = Refused::Unsupported(format!("WAV type {EXTENSIBLE}"));
    assert_eq!(read(&wav_of(&format)), Err(refused));
}

#[test]
fn ways_of_storing_in_an_aifc_are_named() {
    let names = [
        (b"ulaw", "µ-law"),
        (b"ULAW", "µ-law"),
        (b"alaw", "A-law"),
        (b"ALAW", "A-law"),
        (b"ima4", "ADPCM"),
        (b"MAC3", "MAC3"),
        (b"GSM ", "GSM"),
        // Nothing strange reaches the screen.
        (b"a\n\xFF\0", "a???"),
        (b"    ", "an unknown kind"),
    ];
    for (kind, name) in names {
        let file = aifc(kind, 48_000, 1, 16, &[0; 4]);
        assert_eq!(read(&file), Err(Refused::Unsupported(name.into())));
    }
    let refused = Err(Refused::Unsupported("12-bit numbers".into()));
    let format = aiff_format(48_000, 1, 12, 1);
    let file = form(
        b"AIFF",
        &[(b"COMM", &format), (b"SSND", &aiff_sound(&[0; 2]))],
    );
    assert_eq!(read(&file), refused);
}

#[test]
fn a_file_that_makes_no_sense_is_damaged() {
    let sentence = "This sound file is damaged.";
    let format = wav_format(WHOLE, 48_000, 1, 16);
    let sound = aiff_sound(&[0; 4]);
    let mut late = sound.clone();
    late[3] = 5;
    let mut wrong_frame = format.clone();
    wrong_frame[12] = 4;
    for file in [
        // Nothing says how it is stored, or not all of it.
        riff(&[]),
        riff(&[(b"data", &[0; 4])]),
        riff(&[(b"fmt ", &format[..15]), (b"data", &[0; 4])]),
        form(b"AIFF", &[(b"SSND", &sound)]),
        form(b"AIFF", &[(b"COMM", &[0; 17]), (b"SSND", &sound)]),
        // An AIFC must name its kind.
        form(
            b"AIFC",
            &[(b"COMM", &aiff_format(48_000, 1, 16, 2)), (b"SSND", &sound)],
        ),
        // The sound starts after its end, or has no start.
        form(
            b"AIFF",
            &[(b"COMM", &aiff_format(48_000, 1, 16, 2)), (b"SSND", &late)],
        ),
        form(
            b"AIFF",
            &[
                (b"COMM", &aiff_format(48_000, 1, 16, 2)),
                (b"SSND", &[0; 5]),
            ],
        ),
        // No channels, or numbers without any bits.
        wav_of(&wav_format(WHOLE, 48_000, 0, 16)),
        wav_of(&wav_format(WHOLE, 48_000, 1, 0)),
        wav_of(&wav_format(DECIMAL, 48_000, 1, 0)),
        // Its two ways of saying how large a frame is disagree. Read either way, it could
        // be very loud noise.
        wav_of(&wrong_frame),
    ] {
        check(&file, Refused::Damaged, sentence);
    }
}

#[test]
fn sample_rates_have_limits() {
    for rate in [0, 1, 7_999, 192_001, 384_000, u32::MAX] {
        assert_eq!(read(&wav(rate, 1, 16, &[0])), Err(Refused::Damaged));
        assert_eq!(read(&aiff(rate, 1, 16, &[0])), Err(Refused::Damaged));
    }
    for rate in [8_000, 192_000] {
        assert_eq!(read(&wav(rate, 1, 16, &[0])).unwrap().sample_rate, rate);
        assert_eq!(read(&aiff(rate, 1, 16, &[0])).unwrap().sample_rate, rate);
    }
    // A rate below zero, one below 1 and one that is not a number.
    let mut file = aiff(48_000, 1, 16, &[0]);
    for start in [
        [0xC0, 0x0E],
        [0x3F, 0xFE],
        [0, 0],
        [0x7F, 0xFF],
        [0xFF, 0xFF],
    ] {
        file[28..30].copy_from_slice(&start);
        assert_eq!(read(&file), Err(Refused::Damaged));
    }
}

#[test]
fn a_file_without_sound_is_empty() {
    let sentence = "There is no sound in this file.";
    let format = wav_format(WHOLE, 48_000, 2, 16);
    let aiff_format = aiff_format(48_000, 2, 16, 0);
    for file in [
        riff(&[(b"fmt ", &format)]),
        riff(&[(b"fmt ", &format), (b"data", &[])]),
        // What follows is not sound.
        riff(&[(b"fmt ", &format), (b"data", &[]), (b"LIST", b"a name")]),
        // Not even one whole frame.
        riff(&[(b"fmt ", &format), (b"data", &[0; 3])]),
        // AIFF allows this when there is no sound.
        form(b"AIFF", &[(b"COMM", &aiff_format)]),
        form(b"AIFF", &[(b"COMM", &aiff_format), (b"SSND", &[0; 8])]),
        // Some leave out the two numbers as well.
        form(b"AIFF", &[(b"COMM", &aiff_format), (b"SSND", &[])]),
        form(
            b"AIFF",
            &[
                (b"COMM", &aiff_format),
                (b"SSND", &[]),
                (b"NAME", b"a name"),
            ],
        ),
        form(
            b"AIFF",
            &[
                (b"COMM", &aiff_format),
                (b"SSND", &[0; 8]),
                (b"NAME", b"a name"),
            ],
        ),
    ] {
        check(&file, Refused::Empty, sentence);
    }
}

#[test]
fn a_sound_that_is_too_long_says_how_long() {
    // 8 bits and one channel: a byte for each frame.
    let file = |rate, frames: usize| {
        let format = wav_format(WHOLE, rate, 1, 8);
        riff(&[(b"fmt ", &format), (b"data", &vec![0x80; frames])])
    };
    let too_long = |seconds, most| Refused::TooLong { seconds, most };
    check(
        &file(48_000, 7 * 60 * 48_000),
        too_long(420, 300),
        "This sound is 7 minutes long. The longest that fits is 5 minutes.",
    );
    assert_eq!(
        read(&file(48_000, MOST_FRAMES)).unwrap().left.len(),
        MOST_FRAMES
    );
    // Rounded up, so that it never says that a sound is as long as the longest.
    check(
        &file(48_000, MOST_FRAMES + 1),
        too_long(301, 300),
        "This sound is 5 minutes and 1 second long. The longest that fits is 5 minutes.",
    );
    // The limit is in minutes, whatever the rate.
    check(
        &file(192_000, 300 * 192_000 + 1),
        too_long(301, 300),
        "This sound is 5 minutes and 1 second long. The longest that fits is 5 minutes.",
    );
    // What the file says does not count, only what is there.
    let mut short = wav(48_000, 1, 16, &[0]);
    short[40..44].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(read(&short).unwrap().left, [0.0]);
}

#[test]
fn more_than_two_channels_are_refused() {
    let sentence = "This sound has 6 channels. Echea can read one or two.";
    check(
        &wav(48_000, 6, 16, &[0; 6]),
        Refused::TooManyChannels(6),
        sentence,
    );
    check(
        &aiff(48_000, 6, 16, &[0; 6]),
        Refused::TooManyChannels(6),
        sentence,
    );
    let file = wav_of(&wav_format(WHOLE, 48_000, u16::MAX, 32));
    assert_eq!(read(&file), Err(Refused::TooManyChannels(u16::MAX)));
}
