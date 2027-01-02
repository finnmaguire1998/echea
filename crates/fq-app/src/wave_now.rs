//! The wave that a synth makes now, as a line that stands still from side to side.
//!
//! The synth says how long a turn of the wave is. So the next line starts a whole number of
//! turns after the last one, where the sound looks most like it did. Then it moves a little
//! towards where the slowest part of the sound rises through the middle. That keeps the line in
//! its place while the pitch moves, and while two waves drift apart.

use fq_gfx::{Primitive, Scene};
use fq_ui::{
    accesskit,
    tree::{LayoutCtx, PaintCtx, Size, Widget},
};

/// How wide it is, at least and at most. With less room, it is left out.
pub const WIDTHS: [f32; 2] = [96.0, 200.0];
pub const HEIGHT: f32 = 28.0;
const LINE: f32 = 1.25;
/// The most turns that show, and the longest that they can take together, in seconds.
const TURNS: f32 = 3.0;
const LONGEST: f32 = 0.125;
/// How many points of the line make a turn.
const POINTS: usize = 128;
/// How far back the line looks for its start: at least one turn, and up to this many if they
/// take no longer than this. Waves that are a fifth apart only repeat every other turn.
const LOOK_BACK: f32 = 4.0;
const LOOK_BACK_SECONDS: f32 = 0.05;
/// How many samples on each side decide what is between two of them, and how many places
/// between two are worked out beforehand.
const SIDES: usize = 8;
const BETWEEN: usize = 256;
/// Anything quieter than this does not fill the height any more.
const QUIETEST: f32 = 0.003;
/// How long the height takes to follow a sound that gets quieter, in seconds.
const FOLLOW: f32 = 0.15;
/// A newer start is better than one that fits only this much more.
const BETTER: f32 = 0.02;
/// How wrong the number of turns may be, in turns, before the line goes to its place at once.
const SURE: f64 = 0.002;
/// How long it takes otherwise, in seconds, and how far it goes at most in one frame, in turns.
/// The other notes of a chord would make it shake without this.
const SETTLE: f32 = 0.01;
const FURTHEST: f64 = 0.1;

/// Finds the line for each frame.
pub struct Follower {
    /// The newest sound.
    samples: Vec<f32>,
    /// The sum of all samples before each.
    sums: Vec<f64>,
    /// The same sound with `POINTS` for each turn.
    turns: Vec<f32>,
    /// The last line, at its real height.
    line: Vec<f32>,
    /// Which note it was of, where it started in all samples so far, and how often that
    /// sound repeated.
    note: f32,
    started: f64,
    hertz: f32,
    /// The level that fills the height.
    loud: f32,
    /// How much each sample counts for a place between two.
    kernel: Vec<[f32; 2 * SIDES]>,
}

impl Default for Follower {
    fn default() -> Self {
        Self {
            samples: Vec::new(),
            sums: Vec::new(),
            turns: Vec::new(),
            line: Vec::new(),
            note: -1.0,
            started: 0.0,
            hertz: 0.0,
            loud: 0.0,
            kernel: (0..=BETWEEN).map(kernel).collect(),
        }
    }
}

/// The weights for a place this far between two samples, which keep every frequency that the
/// samples can hold.
fn kernel(place: usize) -> [f32; 2 * SIDES] {
    use std::f64::consts::PI;
    let part = place as f64 / BETWEEN as f64;
    let weight = |i: usize| {
        let far = i as f64 - (SIDES - 1) as f64 - part;
        let sinc = if far == 0.0 {
            1.0
        } else {
            (PI * far).sin() / (PI * far)
        };
        let window = (0.5 * PI * far / SIDES as f64).cos();
        sinc * window.max(0.0).powi(2)
    };
    let weights: [f64; 2 * SIDES] = std::array::from_fn(weight);
    let sum: f64 = weights.iter().sum();
    weights.map(|weight| (weight / sum) as f32)
}

/// What to read for a note, in samples.
struct Plan {
    /// One turn.
    turn: f64,
    /// How many turns show.
    shown: usize,
    /// How many points back the start may be.
    back: usize,
}

impl Plan {
    fn new(hertz: f32, rate: f32, most: usize) -> Self {
        // Room for two turns, and for what is around the ends.
        let room = (most - 4 * SIDES) as f64;
        let turn = f64::from(rate / hertz.max(0.1)).clamp(2.0, room / 2.0);
        let fit = f64::from(LONGEST * rate) / turn;
        let shown = fit.min(f64::from(TURNS)).floor().max(1.0);
        let back = f64::from(LOOK_BACK_SECONDS * rate) / turn;
        // A little more than a turn always holds a place that fits.
        let back = back.min(f64::from(LOOK_BACK)).max(1.1);
        let back = back.min(room / turn - shown);
        Self {
            turn,
            shown: shown as usize,
            back: (back * POINTS as f64).floor() as usize,
        }
    }

    /// How many samples there are from each point to the next.
    fn step(&self) -> f64 {
        self.turn / POINTS as f64
    }

    /// How many points and samples there are in all.
    fn points(&self) -> usize {
        self.shown * POINTS + self.back + 1
    }

    fn samples(&self) -> usize {
        let samples = self.points() as f64 * self.step();
        samples.ceil() as usize + 4 * SIDES
    }
}

impl Follower {
    /// Works out the line for the sound now, which `read` gives: it fills the samples with the
    /// newest, oldest first, and returns how many there ever were. `most` is how many there can
    /// be. `hertz` is how often the sound repeats, `note` is another number for each note, and
    /// `gone` is the time since the last line in seconds. Returns whether there is any sound.
    pub fn follow(
        &mut self,
        (hertz, note): (f32, f32),
        (rate, most): (f32, usize),
        gone: f32,
        read: impl FnOnce(&mut [f32]) -> u64,
    ) -> bool {
        let plan = Plan::new(hertz, rate, most);
        self.samples.resize(plan.samples(), 0.0);
        let written = read(&mut self.samples);
        let peak = |sound: &[f32]| sound.iter().fold(0.0_f32, |most, x| most.max(x.abs()));
        if peak(&self.samples) == 0.0 {
            return false;
        }
        self.sums.clear();
        self.sums.push(0.0);
        if plan.turn > POINTS as f64 {
            let mut sum = 0.0;
            self.sums.extend(self.samples.iter().map(|sample| {
                sum += f64::from(*sample);
                sum
            }));
        }
        let mut turns = std::mem::take(&mut self.turns);
        self.draw(&plan, 0.0, plan.points(), &mut turns);
        // Where the oldest point is in all samples so far.
        let oldest = written as f64 - self.samples.len() as f64 + self.first(&plan);
        let is_new = std::mem::replace(&mut self.note, note) != note;
        let rise = rise(&turns);
        let start = if is_new || self.line.is_empty() {
            // In the newest turn.
            let last = plan.back as f64;
            last - (last - rise).rem_euclid(POINTS as f64)
        } else {
            self.next_start(&turns, &plan, (oldest, rise), (hertz, rate), gone)
        };
        self.started = oldest + start * plan.step();
        self.hertz = hertz;
        self.turns = turns;
        let mut line = std::mem::take(&mut self.line);
        self.draw(&plan, start, plan.shown * POINTS + 1, &mut line);
        let now = peak(&line).max(QUIETEST);
        self.line = line;
        // At once when it gets louder, so that it always fits.
        self.loud = if now >= self.loud {
            now
        } else {
            self.loud + (now - self.loud) * (1.0 - (-gone / FOLLOW).exp())
        };
        true
    }

    /// The line, from left to right, where the sound fills the height from -1 to 1.
    pub fn line(&self) -> Vec<f32> {
        let height = |sample: &f32| (sample / self.loud.max(QUIETEST)).clamp(-1.0, 1.0);
        self.line.iter().map(height).collect()
    }

    /// Forgets the last note, once nothing of it shows.
    pub fn forget(&mut self) {
        self.line.clear();
        self.loud = 0.0;
    }

    /// Where the oldest point is in the samples. The last is as new as it can be.
    fn first(&self, plan: &Plan) -> f64 {
        self.samples.len() as f64 - 2.0 * SIDES as f64 - plan.points() as f64 * plan.step()
    }

    /// Gets `count` points, `POINTS` to a turn, from `start` points after the oldest.
    fn draw(&self, plan: &Plan, start: f64, count: usize, out: &mut Vec<f32>) {
        let (step, first) = (plan.step(), self.first(plan));
        let places = (0..count).map(|i| first + (start + i as f64) * step);
        out.clear();
        if step > 1.0 {
            // Each point is the mean of the samples around it.
            let sum = |place: f64| {
                let (whole, part) = (place as usize, place.fract());
                let [low, high] = [whole, whole + 1].map(|i| self.sums[i.min(self.samples.len())]);
                low + (high - low) * part
            };
            out.extend(places.map(|place| {
                let middle = place + 0.5;
                ((sum(middle + 0.5 * step) - sum(middle - 0.5 * step)) / step) as f32
            }));
        } else {
            out.extend(places.map(|place| {
                let (whole, part) = (place as usize, place.fract());
                let kernel = &self.kernel[(part * BETWEEN as f64).round() as usize];
                let from = whole + 1 - SIDES;
                let near = &self.samples[from..from + 2 * SIDES];
                near.iter().zip(kernel).map(|(a, b)| a * b).sum::<f32>()
            }));
        }
    }

    /// Where the next line of the same note starts.
    fn next_start(
        &self,
        turns: &[f32],
        plan: &Plan,
        (oldest, rise): (f64, f64),
        (hertz, rate): (f32, f32),
        gone: f32,
    ) -> f64 {
        // How many turns there were since the last start, if the pitch moved evenly.
        let mean = f64::from(self.hertz + hertz) / 2.0;
        let since = (oldest - self.started) * mean / f64::from(rate);
        // The first place that is a whole number of turns later.
        let place = (since.ceil() - since) * POINTS as f64;
        let change = f64::from((hertz - self.hertz).abs());
        let unsure = change / f64::from(rate) * (oldest - self.started).abs();
        let aside = (rise - place) / POINTS as f64;
        let aside = aside - aside.round();
        let aside = if unsure > SURE {
            aside
        } else {
            let part = 1.0 - f64::from(-gone / SETTLE).exp();
            (aside * part).clamp(-FURTHEST, FURTHEST)
        };
        let first = (place + aside * POINTS as f64).rem_euclid(POINTS as f64);

        let fits = self.fits(turns, plan);
        let each = (0..).map(|turn| first + (turn * POINTS) as f64);
        let each = each.take_while(|place| *place <= plan.back as f64);
        let each: Vec<_> = each
            .map(|place| (place, fits[(place.round() as usize).min(plan.back)]))
            .collect();
        let best = each.iter().map(|(_, fit)| *fit).fold(f32::MIN, f32::max);
        // The newest of those that are as good.
        let close = best - BETTER * best.abs();
        let found = each.iter().rev().find(|(_, fit)| *fit >= close);
        found.map_or(0.0, |(place, _)| *place)
    }

    /// How much the sound from each point on looks like the last line.
    fn fits(&self, turns: &[f32], plan: &Plan) -> Vec<f32> {
        let count = (plan.shown * POINTS).min(self.line.len());
        let old = &self.line[..count];
        let mut energy: f32 = turns[..count].iter().map(|x| x * x).sum();
        let fits = (0..=plan.back).map(|start| {
            let new = &turns[start..start + count];
            let alike: f32 = old.iter().zip(new).map(|(a, b)| a * b).sum();
            let fit = alike / energy.max(f32::MIN_POSITIVE).sqrt();
            let (gone, next) = (turns[start], turns.get(start + count));
            energy += next.map_or(0.0, |next| next * next) - gone * gone;
            fit
        });
        fits.collect()
    }
}

/// Where the slowest part of the sound rises through the middle, in points from the oldest. It
/// does so again after each turn.
fn rise(turns: &[f32]) -> f64 {
    use std::f64::consts::TAU;
    // Turned on a little for each point, which is much faster than working out each angle.
    let step = |turn: f64| (TAU * turn).sin_cos();
    let on = |(sin, cos): (f64, f64), (s, c): (f64, f64)| (sin * c + cos * s, cos * c - sin * s);
    let (slowest, fade) = (step(1.0 / POINTS as f64), step(1.0 / turns.len() as f64));
    let (mut angle, mut faded) = ((0.0, 1.0), (0.0, 1.0));
    let (mut real, mut other) = (0.0, 0.0);
    for sample in turns {
        // Fades in and out, so that the ends do not count as sound.
        let sample = f64::from(*sample) * (0.5 - 0.5 * faded.1);
        other += sample * angle.0;
        real += sample * angle.1;
        (angle, faded) = (on(angle, slowest), on(faded, fade));
    }
    -real.atan2(other) / TAU * POINTS as f64
}

/// The line on the card. It is only a picture: the pointer and the keyboard pass it by.
#[derive(Default)]
pub struct WaveNow {
    /// The place of the track's colour.
    color: u8,
    line: Vec<f32>,
    /// How much of its height it has, and how solid it is, from 0 to 1.
    strength: f32,
}

impl WaveNow {
    /// Returns whether that is a change.
    pub fn set_color(&mut self, color: u8) -> bool {
        std::mem::replace(&mut self.color, color) != color
    }

    /// Returns whether that is a change.
    pub fn show(&mut self, line: Vec<f32>, strength: f32) -> bool {
        let line = if strength > 0.0 { line } else { Vec::new() };
        let changed = self.strength != strength || self.line != line;
        (self.line, self.strength) = (line, strength);
        changed
    }

    #[cfg(test)]
    pub fn shown(&self) -> (&[f32], f32) {
        (&self.line, self.strength)
    }
}

impl Widget for WaveNow {
    fn layout(&mut self, _: &mut LayoutCtx, max: Size) -> Size {
        max
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let area = ctx.rect();
        let theme = ctx.theme();
        // Opaque, because the parts of the line lie over each other.
        let color = theme.card().blend(theme.track(self.color), self.strength);
        let inside = (area.h - LINE) / 2.0;
        let each = (area.w - LINE) / self.line.len().saturating_sub(1).max(1) as f32;
        let at = |(i, height): (usize, &f32)| {
            [
                area.x + LINE / 2.0 + i as f32 * each,
                area.y + area.h / 2.0 - height * self.strength * inside,
            ]
        };
        let places: Vec<_> = self.line.iter().enumerate().map(at).collect();
        for ends in places.windows(2) {
            scene.push(Primitive::Line {
                from: ends[0],
                to: ends[1],
                width: LINE,
                color,
            });
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::GenericContainer);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use fq_devices::{
        controls::*,
        synth::{NoteNow, Synth},
    };
    use fq_engine::device::{
        Device, DeviceEvent, EventBuffer, NoteKey, ParameterId, ProcessConfig, ProcessContext,
        TimedEvent, Transport,
    };
    use fq_engine::plan::StereoMut;
    use fq_engine::scope::KEPT;

    use super::*;

    const FRAME: usize = 800;
    /// What a turn of the wave is across, where the line is at its widest.
    const ACROSS: f32 = WIDTHS[1];

    struct Played {
        synth: Synth,
        rate: f32,
        wave: Follower,
    }

    impl Played {
        fn new(values: &[(ParameterId, f32)], rate: f32) -> Self {
            let mut synth = Synth::with_values(values);
            synth.prepare(&ProcessConfig {
                sample_rate: f64::from(rate),
                max_frames: 4 * FRAME,
            });
            synth.scope().unwrap().watch(true);
            let wave = Follower::default();
            Self { synth, rate, wave }
        }

        /// A sixtieth of a second later. Returns whether there is a line.
        fn frame(&mut self, events: &[DeviceEvent]) -> bool {
            let frames = (self.rate / 60.0) as usize;
            let events = events.iter().map(|event| TimedEvent {
                frame: 0,
                event: *event,
            });
            self.synth.process(ProcessContext {
                inputs: &[],
                output: StereoMut {
                    left: &mut vec![0.0; frames],
                    right: &mut vec![0.0; frames],
                },
                events: &events.collect::<Vec<_>>(),
                sent: &mut EventBuffer::new(0),
                transport: Transport {
                    playing: false,
                    bpm: 120.0,
                    position: 0.0,
                },
            });
            let scope = self.synth.scope().unwrap();
            NoteNow::read(&scope).is_some_and(|note| {
                let from = (self.rate, KEPT);
                self.wave
                    .follow((note.hertz, note.note), from, 1.0 / 60.0, |whole| {
                        scope.read_whole(whole)
                    })
            })
        }
    }

    fn on(key: u32, pitch: u8, velocity: u8) -> DeviceEvent {
        DeviceEvent::NoteOn {
            key: NoteKey(key),
            pitch,
            velocity,
        }
    }

    fn one_wave(shape: f32) -> Vec<(ParameterId, f32)> {
        vec![
            (WAVE_1, shape),
            (WAVE_2_ON, 0.0),
            (VOLUME_ATTACK, 1.0),
            (VOLUME_SUSTAIN, 100.0),
            (VOLUME_RELEASE, 50.0),
        ]
    }

    /// Where the slowest part of a line is, in turns.
    fn phase(line: &[f32]) -> f32 {
        let (mut real, mut other) = (0.0, 0.0);
        for (i, height) in line[..line.len() - 1].iter().enumerate() {
            let (sin, cos) = (std::f32::consts::TAU * i as f32 / POINTS as f32).sin_cos();
            real += height * cos;
            other += height * sin;
        }
        other.atan2(real) / std::f32::consts::TAU
    }

    /// How many points a line has moved aside since another.
    fn moved(old: &[f32], new: &[f32]) -> f32 {
        let turns = (new.len() - 1) / POINTS;
        let apart = phase(new) - phase(old);
        (apart - apart.round()).abs() * ACROSS / turns as f32
    }

    #[test]
    fn a_steady_note_stands_still() {
        for rate in [44_100.0, 48_000.0, 192_000.0] {
            for shape in 0..4 {
                // Not every key, as it takes a while.
                let keys = (0..=127).step_by(if rate == 48_000.0 { 7 } else { 42 });
                for key in keys.chain([127]) {
                    let mut played = Played::new(&one_wave(shape as f32), rate);
                    played.frame(&[on(0, key, 100)]);
                    (0..20).for_each(|_| _ = played.frame(&[]));
                    let first = played.wave.line();
                    let mut last = first.clone();
                    for _ in 0..30 {
                        assert!(played.frame(&[]));
                        let next = played.wave.line();
                        let by = moved(&last, &next);
                        assert!(by < 1.0, "{rate} Hz, wave {shape}, key {key}: {by}");
                        last = next;
                    }
                    let by = moved(&first, &last);
                    assert!(by < 1.0, "{rate} Hz, wave {shape}, key {key}: {by} in all");
                }
            }
        }
    }

    #[test]
    fn a_very_low_note_stands_still_too() {
        // Two octaves below the lowest key turns about twice a second.
        for key in [0, 12] {
            let mut values = one_wave(2.0);
            values.push((TUNING_1, -24.0));
            let mut played = Played::new(&values, 48_000.0);
            played.frame(&[on(0, key, 100)]);
            (0..90).for_each(|_| _ = played.frame(&[]));
            let first = played.wave.line();
            for _ in 0..60 {
                assert!(played.frame(&[]));
                let by = moved(&first, &played.wave.line());
                assert!(by < 1.0, "key {key}: {by}");
            }
        }
    }

    #[test]
    fn a_fast_rate_shows_the_same_line() {
        // Three turns of this take more samples than a scope has room for at first.
        let line = |rate: f32| {
            let mut played = Played::new(&one_wave(0.0), rate);
            played.frame(&[on(0, 23, 100)]);
            (0..60).for_each(|_| _ = played.frame(&[]));
            played.wave.line()
        };
        let usual = line(48_000.0);
        for rate in [96_000.0, 192_000.0] {
            let both = usual.iter().zip(line(rate));
            let most = both.fold(0.0, |most, (usual, now)| {
                f32::max(most, (usual - now).abs())
            });
            assert!(most < 0.1, "{rate}: {most}");
        }
    }

    #[test]
    fn two_waves_apart_change_the_shape_and_not_the_place() {
        for (shape, cents) in [(0.0, 7.0), (2.0, 7.0), (2.0, 25.0), (3.0, -12.0)] {
            let mut values = one_wave(shape);
            values.extend([
                (WAVE_2_ON, 1.0),
                (WAVE_2, shape),
                (TUNING_2, 0.0),
                (FINE_2, cents),
                // Quieter, so that the first one leads.
                (LEVEL_2, -4.0),
            ]);
            let mut played = Played::new(&values, 48_000.0);
            played.frame(&[on(0, 57, 100)]);
            (0..10).for_each(|_| _ = played.frame(&[]));
            let first = played.wave.line();
            let mut last = first.clone();
            let (mut most, mut furthest, mut shapes) = (0.0_f32, 0.0_f32, 0.0_f32);
            for _ in 0..600 {
                played.frame(&[]);
                let next = played.wave.line();
                most = most.max(moved(&last, &next));
                furthest = furthest.max(moved(&first, &next));
                let apart = first.iter().zip(&next).map(|(a, b)| (a - b).abs());
                shapes = shapes.max(apart.fold(0.0, f32::max));
                last = next;
            }
            println!("{shape}, {cents} cents: {most:.2} a frame, {furthest:.2} in all");
            // It may sway a little, and never runs away: ten seconds have up to 32 rounds.
            assert!(furthest < 5.0, "{shape}, {cents}: {furthest}");
            assert!(shape == 0.0 || shapes > 0.1, "its shape changes");
        }
    }

    #[test]
    fn it_fills_the_height_however_loud_the_note_is() {
        let highest = |line: &[f32]| line.iter().fold(0.0_f32, |most, x| most.max(x.abs()));
        for velocity in [10, 127] {
            let mut played = Played::new(&one_wave(2.0), 48_000.0);
            played.frame(&[on(0, 60, velocity)]);
            (0..60).for_each(|_| _ = played.frame(&[]));
            assert!(highest(&played.wave.line()) > 0.95, "{velocity}");
        }
        // From loud to quiet it takes a moment, and never jumps.
        let mut played = Played::new(&one_wave(2.0), 48_000.0);
        played.frame(&[on(0, 60, 127)]);
        (0..30).for_each(|_| _ = played.frame(&[]));
        let quiet = DeviceEvent::SetParameter {
            id: OUTPUT_LEVEL,
            value: -20.0,
        };
        played.frame(&[quiet]);
        let heights: Vec<_> = (0..90)
            .map(|_| {
                played.frame(&[]);
                highest(&played.wave.line())
            })
            .collect();
        assert!(heights[89] > 0.95 && heights[3] < 0.9, "{heights:?}");
        let most = heights.windows(2).map(|two| two[1] - two[0]);
        assert!(most.fold(0.0, f32::max) < 0.12, "{heights:?}");
    }

    #[test]
    fn a_new_note_starts_where_its_wave_rises() {
        for shape in 0..4 {
            let mut played = Played::new(&one_wave(shape as f32), 48_000.0);
            played.frame(&[on(0, 60, 100)]);
            let first = played.wave.line();
            assert!(first[0].abs() < 0.2, "{shape}: {}", first[0]);
            let hill: f32 = first[..POINTS / 2].iter().sum();
            assert!(hill > 0.0);
            assert_eq!(first.len(), 3 * POINTS + 1);
        }
        // A very low one shows fewer turns.
        let mut played = Played::new(&one_wave(0.0), 48_000.0);
        played.frame(&[on(0, 0, 100)]);
        (0..30).for_each(|_| _ = played.frame(&[]));
        assert_eq!(played.wave.line().len(), POINTS + 1);
    }

    #[test]
    fn a_chord_ripples_and_stays_with_its_newest_note() {
        let mut played = Played::new(&one_wave(2.0), 48_000.0);
        played.frame(&[on(0, 48, 60), on(1, 55, 60), on(2, 60, 127)]);
        (0..10).for_each(|_| _ = played.frame(&[]));
        let mut last = played.wave.line();
        let mut by: Vec<_> = (0..120)
            .map(|_| {
                assert!(played.frame(&[]));
                let next = played.wave.line();
                let by = moved(&last, &next);
                last = next;
                by
            })
            .collect();
        by.sort_by(f32::total_cmp);
        assert!(by[60] < 1.0, "{by:?}");
    }

    #[test]
    #[ignore = "a measurement, which needs a release build"]
    fn how_long_the_line_takes() {
        for (rate, key) in [
            (48_000.0, 0),
            (48_000.0, 60),
            (48_000.0, 127),
            (192_000.0, 0),
        ] {
            let mut played = Played::new(&one_wave(2.0), rate);
            played.frame(&[on(0, key, 100)]);
            (0..20).for_each(|_| _ = played.frame(&[]));
            let scope = played.synth.scope().unwrap();
            let note = NoteNow::read(&scope).unwrap();
            let mut times: Vec<_> = (0..500)
                .map(|_| {
                    let start = Instant::now();
                    let from = (rate, KEPT);
                    let wave = &mut played.wave;
                    wave.follow((note.hertz, note.note), from, 1.0 / 60.0, |whole| {
                        scope.read_whole(whole)
                    });
                    std::hint::black_box(wave.line());
                    start.elapsed().as_secs_f64() * 1e3
                })
                .collect();
            times.sort_by(f64::total_cmp);
            let (middle, worst) = (times[250], times[499]);
            println!("{rate} Hz, key {key}: median {middle:.3} ms, worst {worst:.3} ms");
        }
    }
}
