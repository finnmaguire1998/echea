//! Makes the basic waveforms without aliasing.
//!
//! A bright waveform is a sum of sine waves, or harmonics, at whole multiples of
//! the note. Any above half the sample rate would come out as false tones. So
//! each waveform is stored as a series of tables, each with fewer harmonics than
//! the last, and a note plays the brightest one that fits.

use std::array;
use std::f64::consts::{PI, TAU};
use std::sync::OnceLock;

use crate::phase::Phase;
use crate::{checked_rate, limited};

/// The number of points in one cycle, as a power of two.
const BITS: u32 = 12;
const POINTS: usize = 1 << BITS;

/// The most harmonics in a table. At 20 Hz, these reach past 20 kHz.
const MOST_HARMONICS: usize = 1_024;

/// Neighbouring tables are at most this far apart in pitch: a quarter of an
/// octave. At 48 kHz, everything a steady note leaves out is then above 20 kHz.
/// Changing table while a note plays, as vibrato can, adds or removes harmonics
/// at once, which disturbs the sound briefly. Whether that is ever heard is
/// untested.
const SPACING: f64 = 1.189_207_115;

/// One cycle. The last point repeats the first, to draw lines between points.
type Table = [f32; POINTS + 1];

/// All start at 0. Sine, triangle and saw rise from there, and the saw drops
/// halfway through its cycle. Square is high for the first half.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Waveform {
    Sine,
    Triangle,
    Saw,
    Square,
}

/// Plays a steady waveform without audible aliasing.
///
/// The level of the note itself does not change with pitch, but the peaks do.
/// Leaving out harmonics makes a saw or square overshoot its corners, to about
/// 1.2. A note so high that only its first harmonic fits, which is above a third
/// of half the sample rate for a square, and above half of it for a saw, is a
/// single sine. That peaks at 1.27 for a square and 0.64 for a saw.
#[derive(Clone, Debug)]
pub struct Oscillator {
    rate: f64,
    waveform: Waveform,
    phase: Phase,
    tables: &'static Tables,
    /// The one that suits the waveform and frequency.
    table: &'static Table,
}

impl Oscillator {
    /// How many samples late the sound comes out.
    pub const LATENCY_SAMPLES: u32 = 0;

    /// Starts as a sine at 440 Hz, or as close as the sample rate allows.
    ///
    /// Never call this on an audio thread. The first call makes tables that all
    /// oscillators share, which allocates about 2 MB and takes milliseconds. A
    /// call from another thread meanwhile waits for it to finish.
    ///
    /// # Panics
    ///
    /// If the sample rate is not a positive number.
    pub fn new(sample_rate: f32) -> Self {
        static TABLES: OnceLock<Tables> = OnceLock::new();
        let tables = TABLES.get_or_init(Tables::new);
        let mut oscillator = Self {
            rate: checked_rate(sample_rate),
            waveform: Waveform::Sine,
            phase: Phase::default(),
            tables,
            table: &tables.sine,
        };
        oscillator.set_frequency(440.0);
        oscillator
    }

    pub fn set_waveform(&mut self, waveform: Waveform) {
        self.waveform = waveform;
        self.choose_table();
    }

    /// Keeps its place in the cycle. Limited to between 0 and half the sample rate.
    pub fn set_frequency(&mut self, hertz: f32) {
        if let Some(hertz) = limited(hertz, 0.0, f32::MAX) {
            let cycles = (f64::from(hertz) / self.rate).min(0.5);
            self.phase.set_step(cycles);
            self.choose_table();
        }
    }

    /// As [`set_frequency`](Self::set_frequency), but keeps the same table, which makes it
    /// cheap enough to call for every sample of a slide. Call the other one every few samples,
    /// or the sound gets false tones as it rises.
    pub fn slide_to(&mut self, hertz: f32) {
        if let Some(hertz) = limited(hertz, 0.0, f32::MAX) {
            self.phase.set_step((f64::from(hertz) / self.rate).min(0.5));
        }
    }

    /// Starts again at a place in the cycle, from 0 up to 1.
    pub fn reset(&mut self, phase: f32) {
        self.phase.reset(phase);
    }

    /// Plays `other`'s waveform at `times` its frequency, with the table that suits `other`.
    /// This costs far less than [`set_frequency`](Self::set_frequency), so it suits copies
    /// that are within a semitone of each other. Up to there, what the table holds above half
    /// the sample rate comes back above 20 kHz at 48 kHz.
    pub fn play_like(&mut self, other: &Self, times: f32) {
        self.waveform = other.waveform;
        self.table = other.table;
        self.phase.set_step_like(&other.phase, times);
    }

    /// The same as [`next_sample`](Self::next_sample) for each place, but quicker.
    pub fn fill(&mut self, out: &mut [f32]) {
        let table = self.table;
        self.phase
            .run(out, |place, _, out| *out = look_up(table, place));
    }

    /// The same as [`next_pulse`](Self::next_pulse) for each place, with a width for each, but
    /// quicker.
    pub fn fill_pulse(&mut self, out: &mut [f32], widths: &[f32]) {
        let table = self.table;
        let frames = out.len().min(widths.len());
        self.phase.run(&mut out[..frames], |place, i, out| {
            // `i` is less than `frames`.
            *out = look_up(table, place) - look_up(table, place.wrapping_add(turn(widths[i])));
        });
    }

    /// Goes to a part of a cycle, from 0 up to 1, ahead of where another one is.
    pub fn follow(&mut self, other: &Self, ahead: f32) {
        self.phase.follow(&other.phase, ahead);
    }

    /// The next sample. Peaks are close to -1 and 1.
    pub fn next_sample(&mut self) -> f32 {
        let place = self.phase.advance();
        self.at(place)
    }

    /// The next sample of a pulse, which is high for `width` of each cycle and then low, without
    /// audible aliasing. A width of 0.5 is the square. **Set the waveform to [`Waveform::Saw`]
    /// first**, because the pulse is one saw minus another that starts later.
    pub fn next_pulse(&mut self, width: f32) -> f32 {
        let place = self.phase.advance();
        self.at(place) - self.at(place.wrapping_add(turn(width)))
    }

    /// The waveform at a place in the cycle, where the range of a `u32` is one cycle.
    fn at(&self, place: u32) -> f32 {
        look_up(self.table, place)
    }

    /// Moves on by this many samples without working them out.
    pub fn skip(&mut self, samples: u32) {
        self.phase.skip(samples);
    }

    fn choose_table(&mut self) {
        let shape = match self.waveform {
            Waveform::Sine => {
                self.table = &self.tables.sine;
                return;
            }
            Waveform::Triangle => &self.tables.triangle,
            Waveform::Saw => &self.tables.saw,
            Waveform::Square => &self.tables.square,
        };
        let most = MOST_HARMONICS as u64;
        let harmonics = self.phase.harmonics().unwrap_or(most).min(most) as usize;
        // Both places exist: `Tables::new` fills `brightest` for every number of
        // harmonics up to the most, with places in these lists.
        self.table = &shape[self.tables.brightest[harmonics]];
    }
}

/// A part of a cycle as a distance in a `u32`. One out of range wraps around, which does no
/// harm.
fn turn(part: f32) -> u32 {
    (f64::from(part) * 4_294_967_296.0) as u64 as u32
}

/// The value of a table at a place in the cycle.
fn look_up(table: &Table, place: u32) -> f32 {
    // The top bits choose a point, and are always less than `POINTS`. The
    // rest say how far it is to the next point.
    let point = (place >> (32 - BITS)) as usize;
    let between = (place << BITS) as f32 / 4_294_967_296.0;
    let (a, b) = (table[point], table[point + 1]);
    a + (b - a) * between
}

#[derive(Debug)]
struct Tables {
    sine: Box<Table>,
    triangle: Vec<Table>,
    saw: Vec<Table>,
    square: Vec<Table>,
    /// For each number of harmonics that fit, which table to use.
    brightest: [usize; MOST_HARMONICS + 1],
}

impl Tables {
    fn new() -> Self {
        // How many harmonics each table has.
        let mut sizes = vec![1];
        let mut last = 1;
        while last < MOST_HARMONICS {
            last = ((last as f64 * SPACING) as usize).clamp(last + 1, MOST_HARMONICS);
            sizes.push(last);
        }
        let odd = |h: usize| if h % 2 == 1 { 1.0 } else { 0.0 };
        // 1 for harmonics 1, 5, 9 and so on, and -1 for 3, 7, 11 and so on.
        let turn = |h: usize| if h % 4 == 1 { 1.0 } else { -1.0 };
        Self {
            sine: Box::new(tables(&[1], |_| 1.0)[0]),
            triangle: tables(&sizes, |h| {
                8.0 / (PI * PI) * odd(h) * turn(h) / (h * h) as f64
            }),
            saw: tables(&sizes, |h| 2.0 / PI * (2.0 * odd(h) - 1.0) / h as f64),
            square: tables(&sizes, |h| 4.0 / PI * odd(h) / h as f64),
            brightest: array::from_fn(|harmonics| {
                sizes
                    .iter()
                    .rposition(|size| *size <= harmonics)
                    .unwrap_or(0)
            }),
        }
    }
}

/// Makes a table for each size, by adding up that many harmonics.
fn tables(sizes: &[usize], level: impl Fn(usize) -> f64) -> Vec<Table> {
    let sine: Vec<f64> = (0..POINTS)
        .map(|i| (TAU * i as f64 / POINTS as f64).sin())
        .collect();
    let mut cycle = vec![0.0; POINTS];
    let mut done = 0;
    sizes
        .iter()
        .map(|size| {
            for h in done + 1..=*size {
                // Drawing straight lines between points makes high harmonics
                // quieter, by the square of this amount. Make up for it here.
                let x = PI * h as f64 / POINTS as f64;
                let level = level(h) / (x.sin() / x).powi(2);
                for (i, sum) in cycle.iter_mut().enumerate() {
                    *sum += level * sine[h * i % POINTS];
                }
            }
            done = *size;
            array::from_fn(|i| cycle[i % POINTS] as f32)
        })
        .collect()
}
