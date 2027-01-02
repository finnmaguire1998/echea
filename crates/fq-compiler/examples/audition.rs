//! Writes sound files of the synth, to judge by ear.
//!
//! ```bash
//! cargo run --release -p fq-compiler --example audition
//! ```
//!
//! They go to `target/audition/`. The phrases are original, and released under CC0 1.0.

use std::error::Error;
use std::fs;
use std::path::Path;

use fq_compiler::{Sounds, render_offline};
use fq_devices::controls::*;
use fq_devices::presets::{Category, PRESETS};
use fq_devices::synth::Synth;
use fq_engine::device::ParameterId;
use fq_model::{Command, Note, Song};
use fq_time::{TICKS_PER_SIXTEENTH, Tempo};

const RATE: u32 = 48_000;

type Values = [(ParameterId, f32)];
type Stereo = (Vec<f32>, Vec<f32>);

/// A short tune with low, high, soft and loud notes. It ends with a rest, for the
/// sound to fade.
struct Phrase {
    bpm: f64,
    sixteenths: i64,
    /// Each has a pitch, a start and a length in sixteenths, and a velocity.
    notes: &'static [(u8, i64, i64, u8)],
}

/// For the dials, which are easier to compare with a sound that starts and stops.
const DIALS: Phrase = Phrase {
    bpm: 100.0,
    sixteenths: 32,
    notes: &[
        (45, 0, 4, 110),
        (57, 2, 2, 60),
        (64, 4, 2, 80),
        (69, 6, 3, 100),
        (41, 8, 4, 100),
        (67, 10, 2, 40),
        (72, 12, 2, 90),
        (84, 14, 2, 120),
        (36, 16, 8, 120),
        (60, 16, 8, 100),
        (64, 16, 8, 80),
        (67, 16, 8, 80),
        (71, 16, 8, 90),
    ],
};

/// Some notes overlap, to hear them slide.
const BASS: Phrase = Phrase {
    bpm: 100.0,
    sixteenths: 48,
    notes: &[
        (33, 0, 3, 110),
        (33, 3, 1, 60),
        (45, 4, 2, 100),
        (40, 6, 2, 75),
        (36, 8, 3, 110),
        (43, 11, 1, 70),
        (48, 12, 3, 100),
        (47, 14, 2, 90),
        (28, 16, 6, 120),
        (40, 22, 2, 45),
        (43, 24, 3, 90),
        (45, 26, 4, 100),
        (52, 30, 2, 115),
        (33, 32, 10, 110),
    ],
};

const LEAD: Phrase = Phrase {
    bpm: 100.0,
    sixteenths: 56,
    notes: &[
        (64, 0, 3, 90),
        (69, 3, 3, 100),
        (71, 6, 3, 80),
        (72, 8, 6, 110),
        (71, 14, 2, 60),
        (67, 16, 4, 95),
        (62, 20, 2, 50),
        (64, 22, 6, 85),
        (57, 28, 4, 110),
        (76, 32, 4, 120),
        (74, 35, 3, 100),
        (79, 38, 3, 127),
        (76, 40, 10, 105),
    ],
};

const PLUCK: Phrase = Phrase {
    bpm: 104.0,
    sixteenths: 48,
    notes: &[
        (50, 0, 2, 110),
        (62, 2, 1, 70),
        (69, 3, 1, 90),
        (65, 5, 1, 60),
        (74, 6, 2, 105),
        (69, 9, 1, 50),
        (77, 10, 2, 115),
        (76, 13, 1, 80),
        (46, 16, 2, 110),
        (62, 18, 1, 70),
        (70, 19, 1, 90),
        (65, 21, 1, 40),
        (81, 22, 2, 120),
        (77, 25, 1, 60),
        (74, 26, 2, 100),
        (72, 29, 1, 80),
        (43, 32, 4, 110),
        (62, 32, 4, 90),
        (65, 32, 4, 90),
        (70, 32, 4, 100),
    ],
};

const KEYS: Phrase = Phrase {
    bpm: 92.0,
    sixteenths: 56,
    notes: &[
        (48, 0, 7, 95),
        (64, 0, 7, 75),
        (67, 0, 7, 75),
        (74, 2, 4, 90),
        (76, 6, 2, 50),
        (45, 8, 7, 100),
        (60, 8, 7, 75),
        (67, 8, 7, 75),
        (72, 10, 3, 105),
        (71, 13, 2, 60),
        (41, 16, 7, 110),
        (57, 16, 7, 80),
        (64, 16, 7, 80),
        (69, 18, 4, 40),
        (84, 22, 2, 120),
        (43, 24, 7, 90),
        (59, 24, 7, 70),
        (65, 24, 7, 70),
        (79, 26, 3, 100),
        (74, 29, 3, 80),
        (36, 32, 12, 105),
        (55, 32, 12, 80),
        (64, 32, 12, 85),
        (74, 32, 12, 90),
    ],
};

const PAD: Phrase = Phrase {
    bpm: 64.0,
    sixteenths: 64,
    notes: &[
        (41, 0, 12, 95),
        (60, 0, 12, 70),
        (64, 0, 12, 80),
        (69, 0, 12, 85),
        (43, 12, 12, 100),
        (59, 12, 12, 80),
        (62, 12, 12, 50),
        (69, 12, 12, 90),
        (76, 18, 6, 60),
        (45, 24, 26, 110),
        (60, 24, 26, 90),
        (64, 24, 26, 90),
        (71, 24, 26, 100),
    ],
};

const STRINGS: Phrase = Phrase {
    bpm: 84.0,
    sixteenths: 64,
    notes: &[
        (50, 0, 14, 90),
        (57, 0, 14, 80),
        (65, 0, 14, 85),
        (69, 4, 6, 100),
        (72, 10, 5, 95),
        (46, 16, 14, 95),
        (58, 16, 14, 80),
        (65, 16, 14, 85),
        (74, 20, 9, 110),
        (43, 32, 2, 100),
        (62, 32, 2, 100),
        (70, 32, 2, 105),
        (62, 35, 1, 70),
        (70, 35, 1, 75),
        (62, 38, 2, 95),
        (70, 38, 2, 100),
        (45, 40, 2, 100),
        (61, 40, 2, 100),
        (69, 40, 2, 105),
        (61, 43, 1, 70),
        (69, 43, 1, 75),
        (64, 46, 2, 110),
        (50, 48, 10, 105),
        (57, 48, 10, 95),
        (66, 48, 10, 100),
    ],
};

const BRASS: Phrase = Phrase {
    bpm: 104.0,
    sixteenths: 64,
    notes: &[
        (46, 0, 6, 110),
        (58, 0, 6, 100),
        (65, 0, 6, 100),
        (70, 0, 3, 110),
        (72, 3, 3, 100),
        (74, 6, 8, 115),
        (51, 8, 6, 100),
        (58, 8, 6, 90),
        (67, 8, 6, 95),
        (53, 16, 1, 115),
        (65, 16, 1, 115),
        (69, 16, 1, 115),
        (53, 19, 1, 80),
        (65, 19, 1, 80),
        (69, 19, 1, 80),
        (53, 22, 2, 120),
        (65, 22, 2, 120),
        (72, 22, 2, 120),
        (65, 26, 2, 60),
        (67, 28, 2, 80),
        (69, 30, 2, 100),
        (46, 32, 16, 110),
        (62, 32, 16, 100),
        (65, 32, 16, 100),
        (70, 32, 16, 115),
    ],
};

const BELLS: Phrase = Phrase {
    bpm: 96.0,
    sixteenths: 56,
    notes: &[
        (72, 0, 2, 100),
        (76, 2, 2, 80),
        (79, 4, 2, 95),
        (84, 6, 4, 110),
        (83, 10, 2, 70),
        (79, 12, 4, 90),
        (69, 16, 2, 100),
        (72, 18, 2, 60),
        (76, 20, 2, 85),
        (81, 22, 5, 115),
        (79, 27, 1, 60),
        (77, 28, 4, 95),
        (60, 32, 8, 100),
        (67, 32, 8, 85),
        (76, 32, 8, 95),
        (84, 34, 6, 90),
    ],
};

/// Long notes, for sounds that take their time.
const EFFECT: Phrase = Phrase {
    bpm: 60.0,
    sixteenths: 64,
    notes: &[(48, 0, 36, 110), (60, 44, 4, 110), (55, 50, 4, 90)],
};

fn phrase(category: Category) -> &'static Phrase {
    match category {
        Category::Bass => &BASS,
        Category::Lead => &LEAD,
        Category::Pluck => &PLUCK,
        // The synth has no drum sounds, so this is never asked for.
        Category::Keys
        | Category::Organ
        | Category::Drums
        | Category::Guitar
        | Category::Woodwind
        | Category::Yours => &KEYS,
        Category::Pad => &PAD,
        Category::Strings => &STRINGS,
        Category::Brass => &BRASS,
        Category::Bells => &BELLS,
        Category::Effects => &EFFECT,
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/audition");
    fs::create_dir_all(&folder)?;
    let folder = folder.canonicalize()?;

    for preset in PRESETS {
        let name = format!("{} - {}", preset.category.name(), preset.name);
        let sound = play(phrase(preset.category), preset.values)?;
        save(&folder, &name, &sound)?;
    }
    let dials = [
        ("Brightness", BRIGHTNESS),
        ("Softness", SOFTNESS),
        ("Length", LENGTH),
        ("Movement", MOVEMENT),
        ("Thickness", THICKNESS),
        ("Width", WIDTH),
    ];
    for (name, dial) in dials {
        let mut sound = Stereo::default();
        for value in [-100.0, 0.0, 100.0] {
            let (left, right) = play(&DIALS, &[(dial, value)])?;
            sound.0.extend(left);
            sound.1.extend(right);
        }
        save(&folder, &format!("Dial {name}, left middle right"), &sound)?;
    }
    // Each is the nearest note, and how far away it is in cents.
    for (hertz, pitch, cents) in [(2_200, 97, -13.7), (4_000, 107, 21.3)] {
        let values = [
            (FINE_1, cents),
            (LEVEL_2, -60.0),
            (CUTOFF, 20_000.0),
            (SHAPE_AMOUNT, 0.0),
            (VOLUME_SUSTAIN, 100.0),
            (VIBRATO, 20.0),
        ];
        save(
            &folder,
            &format!("Vibrato at {hertz} Hz"),
            &play_notes(100.0, 32, &[(pitch, 0, 28, 100)], &values)?,
        )?;
    }
    println!("The files are in {}", folder.display());
    Ok(())
}

fn song(bpm: f64, notes: &[(u8, i64, i64, u8)]) -> Result<Song, Box<dyn Error>> {
    let mut song = Song::default();
    let tempo = Tempo::new(bpm / 2.0).ok_or("the tempo is out of range")?;
    song.apply(Command::SetTempo(tempo))?;
    for (pitch, start, length, velocity) in notes {
        let note = Note {
            pitch: *pitch,
            start: start * TICKS_PER_SIXTEENTH / 2,
            length: length * TICKS_PER_SIXTEENTH / 2,
            velocity: *velocity,
        };
        let id = song.new_note_id();
        let clips = song.tracks().flat_map(|(_, track)| track.clips());
        let clip = clips.map(|(id, _)| id).next();
        let clip = clip.expect("a new song has a clip");
        song.apply(Command::AddNote(clip, id, note))?;
    }
    Ok(song)
}

fn play(phrase: &Phrase, values: &Values) -> Result<Stereo, Box<dyn Error>> {
    play_notes(phrase.bpm, phrase.sixteenths, phrase.notes, values)
}

/// Plays the notes once. A song lasts two bars, so this fits in up to four by playing
/// half as fast, with notes half as long.
fn play_notes(
    bpm: f64,
    sixteenths: i64,
    notes: &[(u8, i64, i64, u8)],
    values: &Values,
) -> Result<Stereo, Box<dyn Error>> {
    let seconds = sixteenths as f64 / 4.0 * 60.0 / bpm;
    let frames = (seconds * f64::from(RATE)) as usize;
    let song = song(bpm, notes)?;
    let values = values.to_vec();
    let synth = move |_, _: &_| Box::new(Synth::with_values(&values)) as _;
    let (mut left, mut right) =
        render_offline(&song, &Sounds::default(), 0, synth, RATE, 256, frames)?;
    // A long sound is still fading, so end it gently.
    let fade = RATE as usize / 10;
    for side in [&mut left, &mut right] {
        for (i, sample) in side.iter_mut().rev().take(fade).enumerate() {
            *sample *= i as f32 / fade as f32;
        }
    }
    Ok((left, right))
}

/// A 16-bit stereo WAV file.
fn save(folder: &Path, name: &str, sound: &Stereo) -> Result<(), Box<dyn Error>> {
    let (left, right) = sound;
    let data = u32::try_from(left.len() * 4)?;
    let mut file = Vec::with_capacity(44 + left.len() * 4);
    file.extend(b"RIFF");
    file.extend((36 + data).to_le_bytes());
    file.extend(b"WAVEfmt ");
    file.extend(16_u32.to_le_bytes());
    // Plain samples, in two channels.
    file.extend(1_u16.to_le_bytes());
    file.extend(2_u16.to_le_bytes());
    file.extend(RATE.to_le_bytes());
    file.extend((RATE * 4).to_le_bytes());
    file.extend(4_u16.to_le_bytes());
    file.extend(16_u16.to_le_bytes());
    file.extend(b"data");
    file.extend(data.to_le_bytes());
    for sample in left.iter().zip(right).flat_map(|(l, r)| [l, r]) {
        file.extend(((sample * 32_767.0).round() as i16).to_le_bytes());
    }
    fs::write(folder.join(format!("{name}.wav")), file)?;
    println!(
        "{name}: loudness {:.1} LUFS, peak {:.1} dBFS",
        loudness(sound),
        20.0 * peak(sound).log10()
    );
    Ok(())
}

fn peak((left, right): &Stereo) -> f32 {
    let samples = left.iter().chain(right);
    samples.fold(0.0, |peak, sample| peak.max(sample.abs()))
}

/// The loudest 0.4 seconds, in LUFS. This is the momentary loudness of ITU-R BS.1770,
/// which counts what ears hear best the most. The numbers are for 48,000 Hz.
fn loudness((left, right): &Stereo) -> f64 {
    const WINDOW: usize = RATE as usize * 2 / 5;
    let (left, right) = (weighted(left), weighted(right));
    let powers: Vec<f64> = left
        .iter()
        .zip(&right)
        .map(|(l, r)| l * l + r * r)
        .collect();
    let loudest = powers
        .windows(WINDOW)
        .step_by(RATE as usize / 100)
        .map(|window| window.iter().sum::<f64>() / WINDOW as f64)
        .fold(0.0, f64::max);
    -0.691 + 10.0 * loudest.log10()
}

/// The two filters of BS.1770. The first raises high sounds, as a head does. The
/// second takes away very low ones.
fn weighted(sound: &[f32]) -> Vec<f64> {
    const FILTERS: [([f64; 3], [f64; 2]); 2] = [
        (
            [1.53512485958697, -2.69169618940638, 1.19839281085285],
            [-1.69065929318241, 0.73248077421585],
        ),
        ([1.0, -2.0, 1.0], [-1.99004745483398, 0.99007225036621]),
    ];
    let mut sound: Vec<f64> = sound.iter().map(|sample| f64::from(*sample)).collect();
    for (b, a) in FILTERS {
        let (mut first, mut second) = (0.0, 0.0);
        for sample in &mut sound {
            let x = *sample;
            let y = b[0] * x + first;
            first = b[1] * x - a[0] * y + second;
            second = b[2] * x - a[1] * y;
            *sample = y;
        }
    }
    sound
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The standard says that a full 997 Hz sine on one side measures -3.01.
    #[test]
    fn loudness_is_measured_as_the_standard_says() {
        let sine = |i: u32| (f64::from(i) * 997.0 / f64::from(RATE) * std::f64::consts::TAU).sin();
        let sine: Vec<f32> = (0..RATE).map(|i| sine(i) as f32).collect();
        let silence = vec![0.0; sine.len()];
        let found = loudness(&(sine, silence));
        assert!((found + 3.01).abs() < 0.02, "{found}");
    }

    /// The project owner approved these limits. The tests of the synth check every preset's dials,
    /// and that it falls silent.
    #[test]
    fn every_preset_is_as_loud_as_the_others_and_has_room_to_spare() {
        let sounds = PRESETS.iter().map(|preset| {
            let sound = play(phrase(preset.category), preset.values).unwrap();
            let mut samples = sound.0.iter().chain(&sound.1);
            assert!(samples.all(|s| s.is_finite()), "{}", preset.name);
            let peak = 20.0 * peak(&sound).log10();
            assert!(peak < -1.0, "{}: {peak} dBFS", preset.name);
            (preset.name, loudness(&sound))
        });
        let sounds: Vec<_> = sounds.collect();
        let mut sorted: Vec<f64> = sounds.iter().map(|(_, loudness)| *loudness).collect();
        sorted.sort_by(f64::total_cmp);
        let middle = sorted.len() / 2;
        let median = (sorted[(sorted.len() - 1) / 2] + sorted[middle]) / 2.0;
        let wrong: Vec<_> = sounds
            .iter()
            .map(|(name, loudness)| (name, loudness - median))
            .filter(|(_, away)| away.abs() > 2.0)
            .collect();
        assert!(wrong.is_empty(), "from the median of {median}: {wrong:?}");
    }
}
