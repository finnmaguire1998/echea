//! A reverb, which puts a sound in a room.
//!
//! Sixteen delay lines feed each other through a mix that neither adds nor loses energy. So
//! only the gain and the filter of each line decide how the room fades.

use std::f64::consts::TAU;
use std::hint::black_box;
use std::sync::Arc;

use fq_dsp::filter::{Filter, FilterMode};
use fq_dsp::smoother::Smoother;
use fq_engine::device::{
    Curve, Device, DeviceDescriptor, DeviceKind, ParameterDescriptor, ParameterId, ParameterKind,
    ProcessConfig, ProcessContext, Tail,
};
use fq_engine::meter::Readings;

use crate::echo::{Distance, FASTEST_BPM, Memory, SLOWEST_BPM};
use crate::effect::{Controls, GLIDE_MS, Step, go_through};
use crate::level::narrowed;
use crate::make_way::{self, MakeWay};

/// Permanent, because songs store it.
pub const ID: &str = "freequency.reverb";

pub const SIZE: ParameterId = ParameterId(1);
pub const LENGTH: ParameterId = ParameterId(2);
pub const TONE: ParameterId = ParameterId(3);
pub const WAIT: ParameterId = ParameterId(4);
pub const WAIT_AS: ParameterId = ParameterId(5);
pub const WIDTH: ParameterId = ParameterId(6);
pub const BASS_IN_MIDDLE: ParameterId = ParameterId(7);
pub const AMOUNT: ParameterId = ParameterId(8);
pub const MAKE_WAY: ParameterId = ParameterId(9);
pub const RETURN: ParameterId = ParameterId(10);
pub const HOLD: ParameterId = ParameterId(11);

const CONTROLS: usize = 11;
const LONGEST_WAIT_MS: f32 = 200.0;
/// How many beats each choice of Wait as lasts, after the first.
const BEATS: [f64; 4] = [0.0625, 0.125, 0.25, 0.5];
const LONGEST_BEATS: f64 = 0.5;

/// Fewer ring more, and take longer until a click sounds like a room.
const LINES: usize = 16;
/// The shortest and the longest line, before Size.
const SHORTEST_MS: f64 = 22.0;
const LONGEST_MS: f64 = 79.0;
/// How many times that they are at the ends of Size.
const SMALLEST: f64 = 0.5;
const LARGEST: f64 = 1.6;
/// Moves the lines away from an even spread, which would ring.
const UNEVEN: [f64; 4] = [0.0, 0.13, -0.09, 0.05];
/// The delays that each side goes through first, which turn one click into many.
const SPREAD_MS: [[f64; 4]; 2] = [[4.77, 3.59, 12.73, 9.3], [4.31, 3.97, 11.9, 10.1]];
const SPREAD_GAIN: f32 = 0.65;
/// How long those take to fade.
const SPREAD_SECONDS: f32 = 0.2;
/// How far each line drifts, which hides the tones of the room.
const DRIFT_MS: f64 = 0.35;
/// How long it takes to change from one size, or one wait, to another.
const FADE_SECONDS: f64 = 0.03;
/// How many samples pass before whatever moves slowly is worked out again.
const EVERY: usize = 16;
/// How fast a drift comes to rest on a whole sample when the tail is held, in [`PARTS`] for each
/// sample. Any faster could be heard as a bend.
const SETTLE: i64 = PARTS / 64;
/// How finely the drift is counted: in parts of a sample.
const PARTS: i64 = 1 << 16;
/// Makes the room about as loud as the sound at 50% Amount.
const LOUDNESS: f32 = 1.2;
/// Below this, Bass in middle makes both sides of the room the same.
const BASS_HERTZ: f32 = 120.0;
/// Anything quieter becomes 0, because extremely small numbers can slow a processor down.
const SILENT: f32 = 1e-15;
/// Far louder than any music. It keeps the sums finite.
const LOUDEST: f32 = 1e6;
/// 60 dB, as a natural logarithm.
pub(crate) const LN_60_DB: f64 = 6.907_755;

/// Puts a sound in a room.
pub struct Reverb {
    controls: Controls<CONTROLS>,
    bpm: f64,
    /// Made by `prepare`.
    sound: Option<Sound>,
    readings: Arc<Readings>,
}

impl Reverb {
    /// Every control at its default.
    pub fn new() -> Self {
        Self::with_values(&[])
    }

    /// Starts with these values instead. Limits them to what each control allows, and
    /// ignores controls it does not have.
    pub fn with_values(values: &[(ParameterId, f32)]) -> Self {
        Self {
            controls: Controls::new(descriptor(), values),
            bpm: 120.0,
            sound: None,
            readings: Arc::default(),
        }
    }
}

impl Default for Reverb {
    fn default() -> Self {
        Self::new()
    }
}

impl Device for Reverb {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        Arc::clone(&self.controls.descriptor)
    }

    fn prepare(&mut self, config: &ProcessConfig) {
        let settings = Settings::new(&self.controls.values, self.bpm);
        self.sound = Some(Sound::new(config.sample_rate, settings));
    }

    fn process(&mut self, context: ProcessContext<'_>) {
        let Self {
            controls,
            bpm,
            sound,
            readings,
        } = self;
        let now = context.transport.bpm;
        if now.is_finite() && now != *bpm {
            *bpm = now.clamp(SLOWEST_BPM, FASTEST_BPM);
            if let Some(sound) = sound {
                sound.follow(Settings::new(&controls.values, *bpm));
            }
        }
        go_through(context, |step| match step {
            Step::Sound(left, right) => {
                if let Some(sound) = sound {
                    sound.render(left, right);
                }
            }
            Step::Set(id, value) => {
                controls.set(id, value);
                if let Some(sound) = sound {
                    sound.follow(Settings::new(&controls.values, *bpm));
                }
            }
        });
        if let Some(sound) = sound {
            // Taken even if nobody asks, so that nothing old is left.
            readings.note(sound.way.take_reading());
        }
    }

    fn reset(&mut self) {
        if let Some(sound) = &mut self.sound {
            sound.reset();
        }
    }

    fn latency_samples(&self) -> u32 {
        0
    }

    fn tail(&self) -> Tail {
        self.sound.as_ref().map_or(Tail::Samples(0), Sound::tail)
    }

    /// How far Make way turns the room down.
    fn readings(&self) -> Option<Arc<Readings>> {
        Some(Arc::clone(&self.readings))
    }
}

/// What the controls and the tempo ask for.
#[derive(Clone, Copy)]
struct Settings {
    /// How many times larger the lines are.
    size: f64,
    /// In octaves above 1 second, so that a glide sounds even.
    length: f32,
    /// In octaves above 1 Hz.
    tone: f32,
    /// In seconds.
    wait: f64,
    /// How much of the original sound and of the room is heard, from 0 to 1.
    dry: f32,
    wet: f32,
    /// These are from 0 to 1.
    width: f32,
    bass: f32,
    /// In dB and in milliseconds.
    make_way: f32,
    return_ms: f32,
    /// The room neither fades nor hears anything new.
    hold: bool,
}

impl Settings {
    fn new(values: &[f32; CONTROLS], bpm: f64) -> Self {
        let [
            size,
            length,
            tone,
            wait,
            wait_as,
            width,
            bass,
            hold,
            amount,
            make_way,
            return_ms,
        ] = *values;
        let size = SMALLEST * (LARGEST / SMALLEST).powf(f64::from(size) / 100.0);
        let wait = match (wait_as as usize).checked_sub(1) {
            None => f64::from(wait) / 1_000.0,
            // `limit` keeps the choice in the list.
            Some(place) => BEATS.get(place).unwrap_or(&LONGEST_BEATS) * 60.0 / bpm,
        };
        Self {
            size,
            length: length.log2(),
            tone: tone.log2(),
            wait,
            dry: (2.0 - amount / 50.0).min(1.0),
            wet: (amount / 50.0).min(1.0),
            width: width / 100.0,
            bass,
            make_way,
            return_ms,
            hold: hold >= 0.5,
        }
    }

    /// Without this, a long tail or a small room would be far louder than the others.
    /// `average` is how many milliseconds the lines have on average before Size.
    fn loudness(&self, average: f64) -> f32 {
        let seconds = self.size * average / 1_000.0;
        let falls = 2.0 * LN_60_DB * seconds / f64::from(self.length.exp2());
        LOUDNESS * falls.exp_m1().sqrt() as f32
    }
}

/// How long each line is before Size. Short and long ones take turns, so that both sides
/// have both.
fn line_ms() -> [f64; LINES] {
    let mut all = [0.0; LINES];
    for (i, uneven) in (0..LINES).zip(UNEVEN.iter().cycle()) {
        let place = ((i as f64 + uneven) / (LINES - 1) as f64).clamp(0.0, 1.0);
        // 5 and the number of lines share no factor, so each place gets one line.
        if let Some(ms) = all.get_mut(i * 5 % LINES) {
            *ms = SHORTEST_MS * (LONGEST_MS / SHORTEST_MS).powf(place);
        }
    }
    all
}

/// How many samples each line is, for this size. They are prime, so that the lines rarely
/// repeat at the same moment.
fn line_samples(ms: &[f64; LINES], size: f64, rate: f64) -> [usize; LINES] {
    ms.map(|ms| next_prime((ms * size * rate / 1_000.0) as usize))
}

/// The first prime from here. One is never far, and there are few sums for each.
pub(crate) fn next_prime(from: usize) -> usize {
    let is_prime = |number: usize| {
        (3..)
            .step_by(2)
            .take_while(|part| part * part <= number)
            .all(|part| !number.is_multiple_of(part))
    };
    (from | 1..)
        .step_by(2)
        .find(|number| is_prime(*number))
        .unwrap_or(from)
}

/// Everything that `prepare` makes.
struct Sound {
    rate: f64,
    settings: Settings,
    /// How loud the room is. It stays the same while the tail is held, because neither Size nor
    /// Length changes the sound then.
    loud: f32,
    waiting: Memory,
    wait: Distance,
    spread: [[Spread; 4]; 2],
    room: Room,
    /// Takes the bass out of the difference between the sides.
    filter: Filter,
    loudness: Smoother,
    dry: Smoother,
    wet: Smoother,
    width: Smoother,
    bass: Smoother,
    way: MakeWay,
    /// Nothing has been played since `prepare` or `reset`, so changes need no glide.
    fresh: bool,
}

impl Sound {
    fn new(rate: f64, settings: Settings) -> Self {
        let glide = || Smoother::new(rate as f32, GLIDE_MS / 1_000.0, 0.0);
        let mut filter = Filter::new(rate as f32);
        filter.set_mode(FilterMode::HighPass);
        filter.set(BASS_HERTZ, 0.707);
        let longest_wait =
            f64::from(LONGEST_WAIT_MS / 1_000.0).max(LONGEST_BEATS * 60.0 / SLOWEST_BPM);
        Self {
            rate,
            settings,
            loud: 0.0,
            waiting: Memory::new((longest_wait * rate).round() as usize + 1),
            wait: Distance::new((FADE_SECONDS * rate).round() as usize),
            spread: SPREAD_MS.map(|side| side.map(|ms| Spread::new(ms, rate))),
            room: Room::new(rate),
            filter,
            loudness: glide(),
            dry: glide(),
            wet: glide(),
            width: glide(),
            bass: glide(),
            way: MakeWay::new(rate),
            fresh: true,
        }
    }

    /// Before the first sample, `begin` follows instead, once for all changes.
    fn follow(&mut self, settings: Settings) {
        self.settings = settings;
        if !self.fresh {
            self.wait.wanted = self.wait_samples();
            self.room.follow(&settings);
            self.way
                .follow(settings.make_way, settings.return_ms, false);
            for (control, value) in self.controls() {
                control.set_target(value);
            }
        }
    }

    /// Starts exactly where the controls are.
    fn begin(&mut self) {
        self.fresh = false;
        self.wait.jump(self.wait_samples());
        self.room.begin(&self.settings);
        let Settings {
            make_way,
            return_ms,
            ..
        } = self.settings;
        self.way.follow(make_way, return_ms, true);
        for (control, value) in self.controls() {
            control.jump(value);
        }
    }

    fn controls(&mut self) -> [(&mut Smoother, f32); 5] {
        let settings = self.settings;
        if !settings.hold || self.loud == 0.0 {
            self.loud = settings.loudness(self.room.average_ms);
        }
        let loudness = self.loud;
        [
            (&mut self.loudness, loudness),
            (&mut self.dry, settings.dry),
            (&mut self.wet, settings.wet),
            (&mut self.width, settings.width),
            (&mut self.bass, settings.bass),
        ]
    }

    /// 1 is the sample that has just been written.
    fn wait_samples(&self) -> usize {
        (self.settings.wait * self.rate).round() as usize + 1
    }

    fn reset(&mut self) {
        self.waiting.forget();
        for spread in self.spread.iter_mut().flatten() {
            spread.memory.forget();
        }
        self.room.forget();
        self.way.reset();
        self.filter.reset();
        self.loud = 0.0;
        self.fresh = true;
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        if self.fresh && !left.is_empty() {
            self.begin();
        }
        for (left, right) in left.iter_mut().zip(right) {
            let input = [*left, *right].map(|it| if it.is_finite() { it } else { 0.0 });
            self.waiting
                .write(input.map(|sample| sample.clamp(-LOUDEST, LOUDEST)));
            let (from, to, part) = self.wait.next_sample();
            let mut waited = self.waiting.read(to);
            if part < 1.0 {
                let before = self.waiting.read(from);
                waited = [0, 1].map(|side| before[side] * (1.0 - part) + waited[side] * part);
            }
            for (sample, spread) in waited.iter_mut().zip(&mut self.spread) {
                for spread in spread {
                    *sample = spread.process(*sample);
                }
            }
            let room = self.room.process(waited);

            let middle = (room[0] + room[1]) / 2.0;
            let side = (room[0] - room[1]) / 2.0;
            let without_bass = self.filter.process(side);
            let bass = self.bass.next_sample();
            let side = (side + bass * (without_bass - side)) * self.width.next_sample();
            let loudness = self.loudness.next_sample();
            // The sums could change the last bit, so leave them out where they do nothing.
            let away = self.settings.wet == 0.0 && !self.wet.is_moving();
            let (dry, wet) = (self.dry.next_sample(), self.wet.next_sample() * loudness);
            let wet = wet * self.way.next(input);
            [*left, *right] = if away {
                input
            } else {
                [
                    mixed(input[0], dry, (middle + side) * wet),
                    mixed(input[1], dry, (middle - side) * wet),
                ]
            };
        }
    }

    /// Until the room is 60 dB quieter.
    fn tail(&self) -> Tail {
        if self.settings.wet == 0.0 && (self.fresh || !self.wet.is_moving()) {
            return Tail::Samples(0);
        }
        if self.settings.hold {
            return Tail::Infinite;
        }
        let (wait, length) = if self.fresh {
            (self.wait_samples(), self.settings.length)
        } else {
            let length = self.settings.length.max(self.room.longest_length);
            (self.wait.longest(), length)
        };
        let seconds = length.exp2() + SPREAD_SECONDS;
        Tail::Samples(wait as u64 + (f64::from(seconds) * self.rate).ceil() as u64)
    }
}

/// The dry sound and the room together. Wide enough in between that nothing becomes infinite.
fn mixed(input: f32, dry: f32, room: f32) -> f32 {
    narrowed(f64::from(input) * f64::from(dry) + f64::from(room))
}

pub(crate) fn without_tiny(sample: f32) -> f32 {
    if sample.abs() < SILENT { 0.0 } else { sample }
}

/// Turns each click into many that fade, without changing how loud any frequency is.
pub(crate) struct Spread {
    pub(crate) memory: Line,
    distance: usize,
}

impl Spread {
    pub(crate) fn new(ms: f64, rate: f64) -> Self {
        let distance = ((ms * rate / 1_000.0) as usize).max(1);
        Self {
            memory: Line::new(distance),
            distance,
        }
    }

    pub(crate) fn process(&mut self, input: f32) -> f32 {
        let [before] = self.memory.read(self.distance);
        let new = without_tiny(input - SPREAD_GAIN * before);
        self.memory.write([new]);
        before + SPREAD_GAIN * new
    }
}

/// The latest samples of lines that are written together. The oldest are replaced first.
pub(crate) struct Line<const N: usize = 1> {
    /// Its length is a power of 2.
    sound: Vec<[f32; N]>,
    /// Where the next samples go.
    next: usize,
    /// How many are not older than the last `forget`.
    known: usize,
}

impl<const N: usize> Line<N> {
    /// Remembers at least this many.
    pub(crate) fn new(length: usize) -> Self {
        let mut sound = vec![[0.0; N]; length.next_power_of_two()];
        // The system only finds the memory when it is first written to, which can be slow.
        // So write to it here, and not on the audio thread. `black_box` stops the compiler
        // from leaving this out.
        black_box(sound.as_mut_slice()).fill([0.0; N]);
        Self {
            sound,
            next: 0,
            known: 0,
        }
    }

    /// Quick, because it leaves the old sound where it is.
    pub(crate) fn forget(&mut self) {
        self.known = 0;
    }

    /// What was written this many samples ago, where 1 is the latest.
    pub(crate) fn read(&self, distance: usize) -> [f32; N] {
        if distance > self.known {
            return [0.0; N];
        }
        let place = self.next.wrapping_sub(distance) & (self.sound.len() - 1);
        self.sound.get(place).copied().unwrap_or([0.0; N])
    }

    /// The same for one of the lines.
    pub(crate) fn read_one(&self, line: usize, distance: usize) -> f32 {
        if distance > self.known {
            return 0.0;
        }
        let place = self.next.wrapping_sub(distance) & (self.sound.len() - 1);
        let samples = self.sound.get(place).and_then(|all| all.get(line));
        samples.copied().unwrap_or(0.0)
    }

    pub(crate) fn write(&mut self, samples: [f32; N]) {
        if let Some(place) = self.sound.get_mut(self.next) {
            *place = samples;
        }
        self.next = (self.next + 1) & (self.sound.len() - 1);
        self.known = (self.known + 1).min(self.sound.len());
    }
}

/// How the lines are for one size.
#[derive(Clone, Copy)]
struct Shape {
    /// In samples, without the drift.
    lengths: [usize; LINES],
    /// How much of each line comes back.
    gains: [f32; LINES],
    /// How much of the last sample each filter keeps.
    kept: [f32; LINES],
}

impl Shape {
    /// `loss` is how much the sound falls with each sample, as a natural logarithm.
    fn set_gains(&mut self, loss: f64) {
        for (length, gain) in self.lengths.iter().zip(&mut self.gains) {
            *gain = (-loss * *length as f64).exp() as f32;
        }
    }

    /// `turn` is the cosine of how far Tone turns with each sample.
    fn set_filters(&mut self, turn: f64) {
        for (gain, kept) in self.gains.iter().zip(&mut self.kept) {
            *kept = kept_for(*gain, turn);
        }
    }
}

/// How much of the last sample the filter of a line keeps. At Tone, it turns the sound down by
/// the same again as the line's gain. `turn` is the cosine of how far Tone turns with each
/// sample.
pub(crate) fn kept_for(gain: f32, turn: f64) -> f32 {
    // This solves (1 - p)² = g² (1 - 2 p turn + p²) for p.
    let g = f64::from(gain);
    let a = 1.0 - g * g;
    let b = 1.0 - g * g * turn;
    let p = (b - (b * b - a * a).max(0.0).sqrt()) / a;
    p.clamp(0.0, 0.9999) as f32
}

impl Shape {
    /// Takes away this much of the fade and of the filters.
    fn hold(&mut self, held: f32) {
        for (gain, kept) in self.gains.iter_mut().zip(&mut self.kept) {
            *gain += (1.0 - *gain) * held;
            *kept *= 1.0 - held;
        }
    }
}

struct Room {
    rate: f64,
    /// How long each line is before Size, and on average.
    line_ms: [f64; LINES],
    average_ms: f64,
    lines: Line<LINES>,
    size: f64,
    shape: Shape,
    /// The shape before, which is heard until the fade ends.
    before: Shape,
    /// How many samples of the fade have been played, up to `fade_length`.
    faded: usize,
    fade_length: usize,
    wanted_size: f64,
    /// In octaves above 1 second and 1 Hz.
    length: Smoother,
    tone: Smoother,
    /// How far the tail is held, from 0 to 1, and how far it will be.
    hold: Smoother,
    held: f32,
    wants_hold: bool,
    /// How much of a new sound comes in, and how that changes with each sample.
    open: f32,
    open_step: f32,
    /// The longest since `length` last arrived.
    longest_length: f32,
    filtered: [f32; LINES],
    /// How far each line has drifted, and how far it goes with each sample, in [`PARTS`].
    /// Whole numbers are quicker to split into samples and what is between them.
    drift: [i64; LINES],
    drift_step: [i64; LINES],
    /// Where each drift is on its way, in whole turns.
    turns: [f64; LINES],
    /// Samples since whatever moves slowly was worked out, below [`EVERY`].
    count: usize,
}

impl Room {
    fn new(rate: f64) -> Self {
        let most = LONGEST_MS * LARGEST + DRIFT_MS;
        let glide = || Smoother::new(rate as f32, GLIDE_MS / 1_000.0, 0.0);
        let shape = Shape {
            lengths: [1; LINES],
            gains: [0.0; LINES],
            kept: [0.0; LINES],
        };
        let fade_length = (FADE_SECONDS * rate).round() as usize;
        let line_ms = line_ms();
        Self {
            rate,
            line_ms,
            average_ms: line_ms.iter().sum::<f64>() / LINES as f64,
            // The next prime is never as much as 200 away.
            lines: Line::new((most * rate / 1_000.0) as usize + 200),
            size: 1.0,
            shape,
            before: shape,
            faded: fade_length,
            fade_length,
            wanted_size: 1.0,
            length: glide(),
            tone: glide(),
            hold: glide(),
            held: 0.0,
            wants_hold: false,
            open: 1.0,
            open_step: 0.0,
            longest_length: 0.0,
            filtered: [0.0; LINES],
            drift: [0; LINES],
            drift_step: [0; LINES],
            turns: [0.0; LINES],
            count: 0,
        }
    }

    fn follow(&mut self, settings: &Settings) {
        self.wanted_size = settings.size;
        self.length.set_target(settings.length);
        self.tone.set_target(settings.tone);
        self.hold.set_target(f32::from(settings.hold));
        self.wants_hold = settings.hold;
        self.longest_length = self.longest_length.max(settings.length);
    }

    fn begin(&mut self, settings: &Settings) {
        self.wanted_size = settings.size;
        self.size = settings.size;
        self.shape.lengths = line_samples(&self.line_ms, self.size, self.rate);
        self.faded = self.fade_length;
        self.length.jump(settings.length);
        self.tone.jump(settings.tone);
        self.held = f32::from(settings.hold);
        self.hold.jump(self.held);
        (self.open, self.open_step) = (1.0 - self.held, 0.0);
        self.wants_hold = settings.hold;
        self.longest_length = settings.length;
        self.set_fade(settings.length, settings.tone);
        self.turns = std::array::from_fn(|line| (line as f64 * 0.169).fract());
        self.drift = self.turns.map(|turn| self.drift_at(turn));
        self.count = 0;
    }

    fn forget(&mut self) {
        self.lines.forget();
        self.filtered = [0.0; LINES];
    }

    /// In [`PARTS`] of a sample, and never below 0.
    fn drift_at(&self, turns: f64) -> i64 {
        let most = DRIFT_MS / 1_000.0 * self.rate * PARTS as f64;
        (((TAU * turns).sin() + 1.0) / 2.0 * most) as i64
    }

    fn set_fade(&mut self, length: f32, tone: f32) {
        let loss = LN_60_DB / (self.rate * f64::from(length.exp2()));
        self.shape.set_gains(loss);
        // The filters come after the fade, so only one shape needs them.
        if self.faded < self.fade_length {
            self.before.set_gains(loss);
        }
        let turn = (f64::from(tone.exp2()) / self.rate).min(0.49);
        self.shape.set_filters((TAU * turn).cos());
        if self.held > 0.0 {
            // Held all the way, whatever goes round comes back as it was.
            self.shape.hold(self.held);
            self.before.hold(self.held);
        }
    }

    /// Works out whatever moves slowly, for the next [`EVERY`] samples.
    fn advance(&mut self) {
        // One fade always finishes before the next one starts.
        // Exact after each glide, so that nothing adds up.
        self.open = 1.0 - self.held;
        self.open_step = 0.0;
        // The sound in a held room would not survive a new size, so that waits.
        let holds = self.wants_hold || self.hold.is_moving();
        let new_size = self.faded >= self.fade_length && self.size != self.wanted_size && !holds;
        if new_size {
            self.size = self.wanted_size;
            self.before = self.shape;
            self.shape.lengths = line_samples(&self.line_ms, self.size, self.rate);
            self.faded = 0;
        }
        if new_size || self.length.is_moving() || self.tone.is_moving() || self.hold.is_moving() {
            let later = |control: &mut Smoother| (0..EVERY).fold(0.0, |_, _| control.next_sample());
            let (length, tone) = (later(&mut self.length), later(&mut self.tone));
            self.held = later(&mut self.hold);
            self.open_step = (1.0 - self.held - self.open) / EVERY as f32;
            self.set_fade(length, tone);
            if !self.length.is_moving() {
                self.longest_length = length;
            }
        }
        if self.wants_hold {
            // Between two samples a little of the treble is lost each time round, so each line
            // comes to rest on one.
            for (drift, step) in self.drift.iter_mut().zip(&mut self.drift_step) {
                let rest = (*drift + PARTS / 2) / PARTS * PARTS - *drift;
                *step = (rest / EVERY as i64).clamp(-SETTLE, SETTLE);
                if *step == 0 {
                    // Less than a thousandth of a sample.
                    *drift += rest;
                }
            }
            return;
        }
        for line in 0..LINES {
            // Each has its own speed, from 0.31 to 0.83 turns a second.
            let speed = 0.31 + (line as f64 * 0.07) % 0.53;
            // `line` is below the length of these arrays.
            let turns = (self.turns[line] + speed * EVERY as f64 / self.rate).fract();
            self.turns[line] = turns;
            let step = (self.drift_at(turns) - self.drift[line]) / EVERY as i64;
            self.drift_step[line] = step.clamp(-SETTLE, SETTLE);
        }
    }

    /// What comes out of the lines, with the shape's gains.
    fn read(&self, shape: &Shape) -> [f32; LINES] {
        let mut out = shape.gains;
        let places = shape.lengths.iter().zip(&self.drift);
        for (line, (out, (length, drift))) in out.iter_mut().zip(places).enumerate() {
            let whole = length + (drift / PARTS) as usize;
            let part = (drift % PARTS) as f32 / PARTS as f32;
            let near = self.lines.read_one(line, whole);
            let far = self.lines.read_one(line, whole + 1);
            *out *= near + (far - near) * part;
        }
        out
    }

    fn process(&mut self, input: [f32; 2]) -> [f32; 2] {
        if self.count == 0 {
            self.advance();
        }
        self.count = (self.count + 1) % EVERY;
        for (drift, step) in self.drift.iter_mut().zip(&self.drift_step) {
            *drift += step;
        }

        self.open += self.open_step;

        let mut sound = self.read(&self.shape);
        if self.faded < self.fade_length {
            self.faded += 1;
            let part = self.faded as f32 / self.fade_length as f32;
            let before = self.read(&self.before);
            for (sound, before) in sound.iter_mut().zip(before) {
                *sound = before + (*sound - before) * part;
            }
        }
        let filters = self.filtered.iter_mut().zip(&self.shape.kept);
        for (sound, (filtered, kept)) in sound.iter_mut().zip(filters) {
            *filtered = without_tiny(*sound + kept * (*filtered - *sound));
            *sound = *filtered;
        }

        let mut output = [0.0; 2];
        for four in sound.as_chunks::<4>().0 {
            output[0] += four[0] - four[2];
            output[1] += four[1] - four[3];
        }
        mix(&mut sound);
        let input = input.map(|sample| sample * self.open);
        for eight in sound.as_chunks_mut::<8>().0 {
            for (place, sample) in eight.iter_mut().enumerate() {
                let input = input[place % 2];
                *sample += if place < 4 { input } else { -input };
            }
        }
        self.lines.write(sound);
        // Half of the lines are on each side.
        output.map(|side| side * (2.0 / LINES as f32).sqrt())
    }
}

/// Mixes all lines into each, with some turned over, so that no energy is added or lost.
fn mix(sound: &mut [f32; LINES]) {
    let mut half = 1;
    while half < LINES {
        for part in sound.chunks_exact_mut(2 * half) {
            // `half` is less than the length of each part.
            let (low, high) = part.split_at_mut(half);
            for (a, b) in low.iter_mut().zip(high) {
                (*a, *b) = (*a + *b, *a - *b);
            }
        }
        half *= 2;
    }
    // The square root of how many there are.
    sound.iter_mut().for_each(|sample| *sample /= 4.0);
}

fn descriptor() -> DeviceDescriptor {
    let control = |id, name: &'static str, kind, help: &'static str| ParameterDescriptor {
        id,
        name: name.into(),
        group: "Reverb".into(),
        main: true,
        help: Some(help.into()),
        kind,
    };
    let number = |unit: &'static str, min, max, default, curve| ParameterKind::Number {
        unit: unit.into(),
        min,
        max,
        default,
        curve,
        smoothing_ms: GLIDE_MS,
    };
    let waits = ["Milliseconds", "1/64", "1/32", "1/16", "1/8"];
    DeviceDescriptor {
        id: ID.into(),
        name: "Reverb".into(),
        kind: DeviceKind::Effect,
        parameters: vec![
            control(
                SIZE,
                "Size",
                number("%", 0.0, 100.0, 35.0, Curve::Linear),
                "How big the room is.",
            ),
            control(
                LENGTH,
                "Length",
                number("s", 0.2, 12.0, 1.2, Curve::Exponential),
                "How long the sound takes to fade away.",
            ),
            control(
                TONE,
                "Tone",
                number("Hz", 500.0, 18_000.0, 5_000.0, Curve::Exponential),
                "How bright the room is. Lower makes the sound duller as it fades.",
            ),
            control(
                WAIT,
                "Wait",
                number("ms", 0.0, LONGEST_WAIT_MS, 10.0, Curve::Linear),
                "How long before the room answers. Longer keeps the start of each note clear.",
            ),
            control(
                WAIT_AS,
                "Wait as",
                ParameterKind::Choice {
                    names: waits.map(Into::into).into(),
                    default: 0,
                },
                "Uses the Wait dial, or a length of note that follows the tempo.",
            ),
            control(
                WIDTH,
                "Width",
                number("%", 0.0, 100.0, 100.0, Curve::Linear),
                "0 is the same in both speakers.",
            ),
            control(
                BASS_IN_MIDDLE,
                "Bass in middle",
                ParameterKind::Switch { default: true },
                "Keeps the low notes of the room the same in both speakers, so they stay solid.",
            ),
            control(
                HOLD,
                "Hold the tail",
                ParameterKind::Switch { default: false },
                "While it is on, the room keeps sounding as it does now. It neither fades nor takes in anything new.",
            ),
            control(
                AMOUNT,
                "Amount",
                number("%", 0.0, 100.0, 20.0, Curve::Linear),
                "How loud the room is. Above 50% the original sound gets quieter, and at 100% only the room is left.",
            ),
            control(
                MAKE_WAY,
                make_way::MAKE_WAY,
                make_way::amount_kind(),
                "Turns the room down while the sound plays, and lets it rise in the gaps.",
            ),
            control(
                RETURN,
                make_way::RETURN,
                make_way::return_kind(),
                make_way::RETURN_HELP,
            ),
        ],
    }
}
