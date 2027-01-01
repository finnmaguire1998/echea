//! Measures how long the parts of a 64-voice synth take to render one second.
//!
//! ```bash
//! cargo bench -p fq-dsp --bench voices
//! ```
//!
//! Each voice has two oscillators, a filter and two envelopes, and runs on this
//! one thread. Run it on an otherwise idle computer.

use std::hint::black_box;
use std::time::Instant;

use fq_dsp::envelope::{Envelope, EnvelopeSettings};
use fq_dsp::filter::Filter;
use fq_dsp::oscillator::{Oscillator, Waveform};

const RATE: f32 = 48_000.0;
const VOICES: u8 = 64;
const BLOCK: usize = 128;
const RUNS: usize = 21;

struct Voice {
    oscillators: [Oscillator; 2],
    filter: Filter,
    loudness: Envelope,
    brightness: Envelope,
}

impl Voice {
    fn new(number: u8) -> Self {
        let hertz = 32.7 * 2_f32.powf(f32::from(number) / 12.0);
        let oscillator = |waveform, hertz| {
            let mut oscillator = Oscillator::new(RATE);
            oscillator.set_waveform(waveform);
            oscillator.set_frequency(hertz);
            oscillator
        };
        let envelope = |sustain| {
            let mut envelope = Envelope::new(RATE);
            envelope.set(EnvelopeSettings {
                attack: 0.01,
                decay: 2.0,
                sustain,
                release: 0.5,
            });
            envelope.press();
            envelope
        };
        Self {
            oscillators: [
                oscillator(Waveform::Saw, hertz),
                oscillator(Waveform::Square, hertz * 1.005),
            ],
            filter: Filter::new(RATE),
            loudness: envelope(0.7),
            brightness: envelope(0.3),
        }
    }

    /// Adds a block of sound, moving the filter every `every` samples.
    fn render(&mut self, out: &mut [f32], every: usize) {
        for (i, sample) in out.iter_mut().enumerate() {
            let brightness = self.brightness.next_sample();
            if i.is_multiple_of(every) {
                self.filter.set(200.0 + 8_000.0 * brightness, 2.0);
            }
            let [a, b] = &mut self.oscillators;
            let mixed = a.next_sample() + b.next_sample();
            *sample += self.filter.process(mixed) * self.loudness.next_sample();
        }
    }
}

fn main() {
    let start = Instant::now();
    black_box(Oscillator::new(RATE));
    println!(
        "First oscillator, which makes the tables: {:.1} ms",
        start.elapsed().as_secs_f64() * 1e3
    );

    for (name, every) in [("every sample", 1), ("every 16 samples", 16)] {
        let mut times: Vec<f64> = (0..RUNS)
            .map(|_| {
                let mut voices: Vec<Voice> = (0..VOICES).map(Voice::new).collect();
                let start = Instant::now();
                for _ in 0..RATE as usize / BLOCK {
                    let mut out = [0.0; BLOCK];
                    for voice in &mut voices {
                        voice.render(&mut out, every);
                    }
                    black_box(out);
                }
                start.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        times.sort_by(f64::total_cmp);
        println!(
            "{VOICES} voices for one second, moving the filter {name}: median {:.1} ms, best {:.1} ms, worst {:.1} ms",
            times[RUNS / 2],
            times[0],
            times[RUNS - 1]
        );
    }
}
