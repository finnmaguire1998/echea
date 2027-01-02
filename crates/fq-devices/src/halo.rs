//! A long reverb whose tail climbs in octaves.
//!
//! Three rooms of eight delay lines each fade side by side: one at the pitch of the sound, and
//! two that are an octave further each. Whatever leaves one room for the next is played an
//! octave higher or lower on the way. The first room gives away as much energy as the next one
//! gets, and no room ever feeds an earlier one. So nothing can build up.

use std::f32::consts::FRAC_PI_2;
use std::f64::consts::TAU;
use std::sync::Arc;

use fq_dsp::filter::{Filter, FilterMode};
use fq_dsp::smoother::Smoother;
use fq_engine::device::{
    Curve, Device, DeviceDescriptor, DeviceKind, ParameterDescriptor, ParameterId, ParameterKind,
    ProcessConfig, ProcessContext, Tail,
};

use crate::effect::{Controls, GLIDE_MS, Step, go_through};
use crate::level::narrowed;
use crate::reverb::{LN_60_DB, Line, Spread, kept_for, next_prime, without_tiny};

/// Permanent, because songs store it.
pub const ID: &str = "freequency.halo";

pub const LENGTH: ParameterId = ParameterId(1);
pub const CLIMB: ParameterId = ParameterId(2);
pub const DIRECTION: ParameterId = ParameterId(3);
pub const TONE: ParameterId = ParameterId(4);
pub const LEAVE_BASS: ParameterId = ParameterId(5);
pub const MIX: ParameterId = ParameterId(6);

/// Values of [`DIRECTION`].
pub const UP: f32 = 0.0;
pub const DOWN: f32 = 1.0;
pub const BOTH: f32 = 2.0;

const CONTROLS: usize = 6;
/// The room at the pitch of the sound, and the two that are octaves away.
const ROOMS: usize = 3;
const LINES: usize = 8;
/// How long each line is. Short and long ones take turns, so that both sides have both.
const LINE_MS: [f64; LINES] = [34.1, 71.3, 47.9, 94.7, 41.3, 82.9, 58.7, 65.1];
/// How many times longer the lines of each room are, so that they do not ring together.
const ROOM_SIZES: [f64; ROOMS] = [1.0, 0.94, 1.07];
/// The delays that each side goes through first, which turn one click into many.
const SPREAD_MS: [[f64; 4]; 2] = [[5.23, 8.17, 13.9, 21.7], [5.71, 7.43, 14.8, 20.3]];
/// How far each line drifts, which hides the tones of the room. More than this would be heard
/// as a pitch that wanders, because the drift adds up each time the sound goes round.
const DRIFT_MS: f64 = 0.15;
/// How many samples pass before whatever moves slowly is worked out again.
const EVERY: usize = 16;
/// Makes the tail about as loud as the sound at 100% Mix.
const LOUDNESS: f32 = 1.0;
/// How loud each room is heard. An octave further needs less to be noticed.
const HEARD: [f32; ROOMS] = [1.0, 0.85, 0.7];
/// Far louder than any music. It keeps the sums finite.
const LOUDEST: f32 = 1e6;
/// How long it takes until the sound has gone through the changes of pitch.
const SHIFT_SECONDS: f64 = 0.5;

/// A reverb whose tail climbs in octaves.
pub struct Halo {
    controls: Controls<CONTROLS>,
    /// Made by `prepare`.
    sound: Option<Sound>,
}

impl Halo {
    /// Every control at its default.
    pub fn new() -> Self {
        Self::with_values(&[])
    }

    /// Starts with these values instead. Limits them to what each control allows, and
    /// ignores controls it does not have.
    pub fn with_values(values: &[(ParameterId, f32)]) -> Self {
        Self {
            controls: Controls::new(descriptor(), values),
            sound: None,
        }
    }
}

impl Default for Halo {
    fn default() -> Self {
        Self::new()
    }
}

impl Device for Halo {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        Arc::clone(&self.controls.descriptor)
    }

    fn prepare(&mut self, config: &ProcessConfig) {
        let settings = Settings::new(&self.controls.values);
        self.sound = Some(Sound::new(config.sample_rate, settings));
    }

    fn process(&mut self, context: ProcessContext<'_>) {
        let Self { controls, sound } = self;
        go_through(context, |step| match step {
            Step::Sound(left, right) => {
                if let Some(sound) = sound {
                    sound.render(left, right);
                }
            }
            Step::Set(id, value) => {
                controls.set(id, value);
                if let Some(sound) = sound {
                    sound.follow(Settings::new(&controls.values));
                }
            }
        });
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
        Tail::Samples(self.sound.as_ref().map_or(0, Sound::tail))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Direction {
    Up,
    Down,
    Both,
}

/// What the controls ask for.
#[derive(Clone, Copy)]
struct Settings {
    /// In octaves above 1 second, so that a glide sounds even.
    length: f32,
    /// From 0 to 1.
    climb: f32,
    direction: Direction,
    /// In octaves above 1 Hz.
    tone: f32,
    bass: f32,
    /// How much of the original sound and of the tail is heard, from 0 to 1.
    dry: f32,
    wet: f32,
}

impl Settings {
    fn new(values: &[f32; CONTROLS]) -> Self {
        let [length, climb, direction, tone, bass, mix] = *values;
        // The tail has little in common with the sound, so these keep the energy the same.
        let (wet, dry) = (mix / 100.0 * FRAC_PI_2).sin_cos();
        Self {
            length: length.log2(),
            climb: climb / 100.0,
            direction: match direction {
                UP => Direction::Up,
                DOWN => Direction::Down,
                _ => Direction::Both,
            },
            tone: tone.log2(),
            bass: bass.log2(),
            dry: if mix >= 100.0 { 0.0 } else { dry },
            wet,
        }
    }
}

/// How much of the energy of a room has gone on to the next one by the time the room has
/// faded, for a value of Climb from 0 to 1, compared with what has faded in it. In the picture
/// too.
fn speed_of(climb: f64) -> f64 {
    climb / (1.02 - climb)
}

/// How loud each octave of the tail is at each moment, compared with its start, for the
/// picture: the pitch of the sound, and the first and the second octave away. `length` and
/// `seconds` are in seconds, and `climb` is from 0 to 1. Not for the audio thread.
pub fn layers(length: f32, climb: f32, both: bool, seconds: f32) -> [f32; ROOMS] {
    let fade = 2.0 * LN_60_DB / f64::from(length);
    let goes = fade * speed_of(f64::from(climb));
    let now = f64::from(seconds);
    let all = (-fade * now).exp();
    let first = (-goes * now).exp();
    let energies = if both {
        let each = (1.0 - first) / 2.0;
        [first, each, each]
    } else {
        let second = goes * now * first;
        [first, second, (1.0 - first - second).max(0.0)]
    };
    let mut heard = energies.map(|energy| (energy * all).sqrt() as f32);
    for (heard, level) in heard.iter_mut().zip(HEARD) {
        *heard *= level;
    }
    heard
}

/// Everything that `prepare` makes.
struct Sound {
    rate: f64,
    settings: Settings,
    spread: [[Spread; 4]; 2],
    /// Take the bass out of what goes into each room.
    filters: [[Filter; 2]; ROOMS],
    rooms: [Room; ROOMS],
    /// How long a line is on average, in seconds.
    average: f64,
    shifters: [Shifter; 2],
    /// Which way the shifters go now. A new direction waits until nothing goes through them.
    direction: Direction,
    /// How much goes through them, from 0 to 1, because of that.
    open: Smoother,
    /// In octaves above 1 second and 1 Hz.
    length: Smoother,
    tone: Smoother,
    bass: Smoother,
    /// The Climb that `goes` was worked out from.
    climb: f32,
    /// How much of a room goes on to the next one each time.
    goes: Smoother,
    /// The longest since `length` last arrived.
    longest_length: f32,
    loudness: Smoother,
    dry: Smoother,
    wet: Smoother,
    /// Samples since whatever moves slowly was worked out, below [`EVERY`].
    count: usize,
    /// Nothing has been played since `prepare` or `reset`, so changes need no glide.
    fresh: bool,
}

impl Sound {
    fn new(rate: f64, settings: Settings) -> Self {
        let glide = || Smoother::new(rate as f32, GLIDE_MS / 1_000.0, 0.0);
        let high_pass = || {
            let mut filter = Filter::new(rate as f32);
            filter.set_mode(FilterMode::HighPass);
            filter
        };
        Self {
            rate,
            settings,
            spread: SPREAD_MS.map(|side| side.map(|ms| Spread::new(ms, rate))),
            filters: [(); ROOMS].map(|()| [(); 2].map(|()| high_pass())),
            rooms: ROOM_SIZES.map(|size| Room::new(size, rate)),
            average: LINE_MS.iter().sum::<f64>() / LINES as f64 / 1_000.0,
            shifters: [(); 2].map(|()| Shifter::new(rate)),
            direction: settings.direction,
            open: glide(),
            length: glide(),
            tone: glide(),
            bass: glide(),
            climb: 0.0,
            goes: glide(),
            longest_length: 0.0,
            loudness: glide(),
            dry: glide(),
            wet: glide(),
            count: 0,
            fresh: true,
        }
    }

    /// Before the first sample, `begin` follows instead, once for all changes.
    fn follow(&mut self, settings: Settings) {
        self.settings = settings;
        if !self.fresh {
            self.longest_length = self.longest_length.max(settings.length);
            for (control, value) in self.controls() {
                control.set_target(value);
            }
        }
    }

    /// Starts exactly where the controls are.
    fn begin(&mut self) {
        self.longest_length = self.settings.length;
        for (control, value) in self.controls() {
            control.jump(value);
        }
        self.open.jump(1.0);
        self.turn(self.settings.direction);
        for (place, room) in self.rooms.iter_mut().enumerate() {
            room.begin(place);
        }
        self.count = 0;
        self.set_slow([self.settings.length, self.settings.tone, self.settings.bass]);
        self.fresh = false;
    }

    fn controls(&mut self) -> [(&mut Smoother, f32); 6] {
        let settings = self.settings;
        // Without this, a long tail would be far louder than a short one.
        let falls = 2.0 * LN_60_DB * self.average / f64::from(settings.length.exp2());
        let loudness = LOUDNESS * falls.exp_m1().sqrt() as f32;
        [
            (&mut self.length, settings.length),
            (&mut self.tone, settings.tone),
            (&mut self.bass, settings.bass),
            (&mut self.loudness, loudness),
            (&mut self.dry, settings.dry),
            (&mut self.wet, settings.wet),
        ]
    }

    fn reset(&mut self) {
        for spread in self.spread.iter_mut().flatten() {
            spread.memory.forget();
        }
        for filter in self.filters.iter_mut().flatten() {
            filter.reset();
        }
        self.rooms.iter_mut().for_each(Room::forget);
        self.shifters.iter_mut().for_each(Shifter::forget);
        self.fresh = true;
    }

    fn turn(&mut self, direction: Direction) {
        self.direction = direction;
        let up = match direction {
            Direction::Up => [true; 2],
            Direction::Down => [false; 2],
            Direction::Both => [true, false],
        };
        for (shifter, up) in self.shifters.iter_mut().zip(up) {
            shifter.up = up;
        }
        for (place, shifter) in self.shifters.iter_mut().enumerate() {
            shifter.begin(place);
        }
    }

    fn set_slow(&mut self, [length, tone, bass]: [f32; 3]) {
        let fade = LN_60_DB / f64::from(length.exp2());
        let turn = (f64::from(tone.exp2()) / self.rate).min(0.49);
        for room in &mut self.rooms {
            room.set_fade(fade / self.rate, (TAU * turn).cos());
        }
        for filter in self.filters.iter_mut().flatten() {
            filter.set(bass.exp2(), 0.707);
        }
        // Energy fades twice as fast as loudness, in dB.
        self.climb = self.settings.climb;
        let goes = 2.0 * fade * speed_of(self.settings.climb.into()) * self.average;
        let goes = (-(-goes).exp_m1()).sqrt() as f32;
        if self.fresh {
            self.goes.jump(goes);
        } else {
            self.goes.set_target(goes);
        }
    }

    /// Works out whatever moves slowly, for the next [`EVERY`] samples.
    fn advance(&mut self) {
        let slow = [&mut self.length, &mut self.tone, &mut self.bass];
        let is_new = self.climb != self.settings.climb;
        if is_new || slow.iter().any(|control| control.is_moving()) {
            let now = slow.map(|control| (0..EVERY).fold(0.0, |_, _| control.next_sample()));
            self.set_slow(now);
            if !self.length.is_moving() {
                self.longest_length = self.settings.length;
            }
        }
        if self.direction != self.settings.direction {
            self.open.set_target(0.0);
            if !self.open.is_moving() {
                self.turn(self.settings.direction);
            }
        } else {
            self.open.set_target(1.0);
        }
        self.rooms.iter_mut().for_each(Room::advance);
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        if self.fresh && !left.is_empty() {
            self.begin();
        }
        for (left, right) in left.iter_mut().zip(right) {
            if self.count == 0 {
                self.advance();
            }
            self.count = (self.count + 1) % EVERY;
            let input = [*left, *right].map(|it| if it.is_finite() { it } else { 0.0 });
            let tail = self.next_tail(input.map(|sample| sample.clamp(-LOUDEST, LOUDEST)));
            let loudness = self.loudness.next_sample();
            // The sums could change the last bit, so leave them out where they do nothing.
            let away = self.settings.wet == 0.0 && !self.wet.is_moving();
            let (dry, wet) = (self.dry.next_sample(), self.wet.next_sample() * loudness);
            [*left, *right] = if away {
                input
            } else {
                [0, 1].map(|side| {
                    let dry = f64::from(input[side]) * f64::from(dry);
                    narrowed(dry + f64::from(tail[side]) * f64::from(wet))
                })
            };
        }
    }

    fn next_tail(&mut self, input: [f32; 2]) -> [f32; 2] {
        let open = self.open.next_sample();
        let goes = self.goes.next_sample() * open;
        let stays = (1.0 - goes * goes).max(0.0).sqrt();
        let (stay, go) = match self.direction {
            Direction::Both => (
                [stays, 1.0, 1.0],
                [goes * std::f32::consts::FRAC_1_SQRT_2; 2],
            ),
            _ => ([stays, stays, 1.0], [goes; 2]),
        };
        let [first, second, third] = self.rooms.each_mut().map(Room::listen);
        let source = if self.direction == Direction::Both {
            first
        } else {
            second
        };
        // Both what goes in and what comes out is silent when the direction changes, or the
        // jump to another sound would click when it comes out later.
        let [one, two] = &mut self.shifters;
        let mut sources = [
            input,
            one.process(first.map(|it| it * open)).map(|it| it * go[0]),
            two.process(source.map(|it| it * open)).map(|it| it * go[1]),
        ];
        for (sound, filters) in sources.iter_mut().zip(&mut self.filters) {
            for (sample, filter) in sound.iter_mut().zip(filters) {
                *sample = filter.process(*sample);
            }
        }
        for (sample, spread) in sources[0].iter_mut().zip(&mut self.spread) {
            for spread in spread {
                *sample = spread.process(*sample);
            }
        }
        for ((room, source), stay) in self.rooms.iter_mut().zip(sources).zip(stay) {
            room.feed(source, stay);
        }
        [0, 1].map(|side| first[side] * HEARD[0] + second[side] * HEARD[1] + third[side] * HEARD[2])
    }

    /// Until the tail is 60 dB quieter.
    fn tail(&self) -> u64 {
        if self.settings.wet == 0.0 && (self.fresh || !self.wet.is_moving()) {
            return 0;
        }
        let length = self.settings.length.max(self.longest_length);
        ((f64::from(length.exp2()) + SHIFT_SECONDS) * self.rate).ceil() as u64
    }
}

/// Eight delay lines that feed each other through a mix that neither adds nor loses energy.
struct Room {
    lines: Line<LINES>,
    /// In samples, without the drift.
    lengths: [usize; LINES],
    /// How much of each line comes back.
    gains: [f32; LINES],
    /// How much of the last sample each filter keeps.
    kept: [f32; LINES],
    filtered: [f32; LINES],
    /// How far each line has drifted, and how far it goes with each sample, in samples.
    drift: [f32; LINES],
    drift_step: [f32; LINES],
    /// Where each drift is on its way, in whole turns, and how far it goes each time.
    turns: [f64; LINES],
    turn_step: [f64; LINES],
    /// How far a line drifts at most, in samples.
    most: f64,
}

impl Room {
    fn new(size: f64, rate: f64) -> Self {
        let lengths = LINE_MS.map(|ms| next_prime((ms * size * rate / 1_000.0) as usize));
        let most = DRIFT_MS / 1_000.0 * rate;
        let longest = lengths.iter().copied().fold(0, usize::max);
        Self {
            lines: Line::new(longest + most as usize + 3),
            lengths,
            gains: [0.0; LINES],
            kept: [0.0; LINES],
            filtered: [0.0; LINES],
            drift: [0.0; LINES],
            drift_step: [0.0; LINES],
            turns: [0.0; LINES],
            // From 0.3 to 0.7 turns a second.
            turn_step: std::array::from_fn(|line| {
                (0.3 + line as f64 * 0.055) / size * EVERY as f64 / rate
            }),
            most,
        }
    }

    fn begin(&mut self, place: usize) {
        let first = place as f64 * 0.31;
        self.turns = std::array::from_fn(|line| (first + line as f64 * 0.169).fract());
        self.drift = self.turns.map(|turn| self.drift_at(turn));
    }

    fn forget(&mut self) {
        self.lines.forget();
        self.filtered = [0.0; LINES];
    }

    /// Never below 0.
    fn drift_at(&self, turns: f64) -> f32 {
        (((TAU * turns).sin() + 1.0) / 2.0 * self.most) as f32
    }

    /// `loss` is how much the sound falls with each sample, as a natural logarithm. `turn` is
    /// the cosine of how far Tone turns with each sample.
    fn set_fade(&mut self, loss: f64, turn: f64) {
        let lines = self.lengths.iter().zip(&mut self.gains).zip(&mut self.kept);
        for ((length, gain), kept) in lines {
            *gain = (-loss * *length as f64).exp() as f32;
            *kept = kept_for(*gain, turn);
        }
    }

    /// Works out the drift for the next [`EVERY`] samples.
    fn advance(&mut self) {
        for line in 0..LINES {
            // `line` is below the length of these arrays.
            let turns = (self.turns[line] + self.turn_step[line]).fract();
            self.turns[line] = turns;
            self.drift_step[line] = (self.drift_at(turns) - self.drift[line]) / EVERY as f32;
        }
    }

    /// What comes out of the lines now. Call [`feed`](Self::feed) after each time.
    fn listen(&mut self) -> [f32; 2] {
        for (drift, step) in self.drift.iter_mut().zip(&self.drift_step) {
            *drift += step;
        }
        let mut sound = [0.0; LINES];
        let places = self.lengths.iter().zip(&self.drift);
        for (line, (sound, (length, drift))) in sound.iter_mut().zip(places).enumerate() {
            let whole = *drift as usize;
            let part = drift - whole as f32;
            let near = self.lines.read_one(line, length + whole);
            let far = self.lines.read_one(line, length + whole + 1);
            *sound = near + (far - near) * part;
        }
        let filters = self.filtered.iter_mut().zip(&self.kept);
        for ((sound, gain), (filtered, kept)) in sound.iter().zip(&self.gains).zip(filters) {
            let sound = sound * gain;
            *filtered = without_tiny(sound + kept * (*filtered - sound));
        }
        let [a, b, c, d, e, f, g, h] = self.filtered;
        // Four lines are on each side, and half of each sum has the energy of one line twice.
        [(a - c + e - g) / 2.0, (b - d + f - h) / 2.0]
    }

    /// Puts what comes out back in, and this sound with it. `stay` is how much comes back.
    fn feed(&mut self, input: [f32; 2], stay: f32) {
        let mut sound = self.filtered;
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
        // The mix made everything as many times louder as the square root of the lines.
        let stay = stay * std::f32::consts::FRAC_1_SQRT_2 / 2.0;
        for (place, sample) in sound.iter_mut().enumerate() {
            let input = input[place % 2];
            let input = if place < LINES / 2 { input } else { -input };
            *sample = *sample * stay + input;
        }
        self.lines.write(sound);
    }
}

/// How long one piece is heard until the next one takes over, in seconds.
const HOP_SECONDS: f64 = 0.045;
/// How far a piece may move to fit the one before. This is a whole turn at 80 Hz.
const SEARCH_SECONDS: f64 = 0.0125;
/// What is compared: this many places, which are this far apart.
const COMPARED: usize = 128;
const COMPARED_HERTZ: f64 = 12_000.0;
/// How many of these steps a piece may move.
const STEPS: usize = (SEARCH_SECONDS * COMPARED_HERTZ) as usize;
/// A piece never gets closer to now than this, because it needs the samples around its place.
const NEAREST: usize = 5;

/// Plays a sound an octave higher or lower, in overlapping pieces. Each piece starts where it
/// fits the one before best, so that a steady tone goes on without a break and keeps its exact
/// pitch.
struct Shifter {
    memory: Line<2>,
    up: bool,
    /// How many samples ago the next sample of each piece was heard. One fades in while the
    /// other fades out.
    now: [Place; 2],
    /// How many samples of the fade have been played, below `hop`.
    faded: usize,
    hop: usize,
    /// How many samples there are between two places that are compared.
    apart: usize,
}

/// A place in the past that is moving.
#[derive(Clone, Copy, Default)]
struct Place {
    distance: usize,
    /// Half a sample further back.
    half: bool,
    up: bool,
}

impl Shifter {
    fn new(rate: f64) -> Self {
        let hop = (HOP_SECONDS * rate) as usize;
        let apart = ((rate / COMPARED_HERTZ).round() as usize).max(1);
        let search = (STEPS + COMPARED + 2) * apart;
        Self {
            memory: Line::new(2 * hop + search + 2 * NEAREST),
            up: true,
            now: [Place::default(); 2],
            faded: 0,
            hop,
            apart,
        }
    }

    fn begin(&mut self, place: usize) {
        self.now = [self.first(0); 2];
        // They take turns, so that both never look for the best place at once.
        self.faded = place * self.hop / 2;
    }

    fn forget(&mut self) {
        self.memory.forget();
    }

    /// Where a piece starts that moved this far back to fit.
    fn first(&self, moved: usize) -> Place {
        // One that plays an octave higher comes closer with each sample.
        let room = if self.up { 2 * self.hop } else { 0 };
        Place {
            distance: room + NEAREST + moved,
            half: false,
            up: self.up,
        }
    }

    fn process(&mut self, input: [f32; 2]) -> [f32; 2] {
        self.memory.write(input);
        if self.faded >= self.hop {
            self.faded = 0;
            let next = self.first(self.best_move());
            self.now = [self.now[1], next];
        }
        let part = self.faded as f32 / self.hop as f32;
        let part = part * part * (3.0 - 2.0 * part);
        self.faded += 1;
        let [old, new] = self.now.each_ref().map(|place| place.read(&self.memory));
        self.now.iter_mut().for_each(Place::step);
        [0, 1].map(|side| old[side] + (new[side] - old[side]) * part)
    }

    /// How many samples further back the next piece fits the one that is heard now.
    fn best_move(&self) -> usize {
        let middle = |distance: usize| {
            let [left, right] = self.memory.read(distance);
            left + right
        };
        // From the oldest on. The next piece goes on from its start, and so does this one.
        let heard = self.now[1].distance;
        let back = COMPARED * self.apart;
        // Both pieces as they were just before, because what comes after may not be there yet.
        let heard: [f32; COMPARED] = std::array::from_fn(|i| middle(heard + back - i * self.apart));
        let first = self.first(0).distance;
        // All that is compared with it, where the last is closest to now.
        let mut past = [0.0; COMPARED + STEPS];
        for (i, sample) in past.iter_mut().enumerate() {
            *sample = middle(first + (COMPARED + STEPS - i) * self.apart);
        }
        let fit = |moved: &[f32]| {
            let (mut same, mut energy) = ([0.0_f32; 8], [1e-12_f32; 8]);
            for (a, b) in heard
                .as_chunks::<8>()
                .0
                .iter()
                .zip(moved.as_chunks::<8>().0)
            {
                for lane in 0..8 {
                    // `lane` is below the length of these arrays.
                    same[lane] += a[lane] * b[lane];
                    energy[lane] += b[lane] * b[lane];
                }
            }
            let (same, energy) = (same.iter().sum::<f32>(), energy.iter().sum::<f32>());
            same / energy.sqrt()
        };
        let mut best = (0, 0.0);
        for steps in 0..STEPS {
            let start = STEPS - steps;
            // `start + COMPARED` is at most the length of `past`.
            let fits = fit(&past[start..start + COMPARED]);
            if fits > best.1 {
                best = (steps * self.apart, fits);
            }
        }
        // Then to the exact sample around there.
        let around = best.0.saturating_sub(self.apart - 1)..best.0 + self.apart;
        let mut exact = best;
        for moved in around {
            let past: [f32; COMPARED] =
                std::array::from_fn(|i| middle(first + moved + back - i * self.apart));
            let fits = fit(&past);
            if fits > exact.1 {
                exact = (moved, fits);
            }
        }
        exact.0
    }
}

impl Place {
    fn read(&self, memory: &Line<2>) -> [f32; 2] {
        let read = |distance| memory.read(distance);
        if self.up {
            // Takes out most of what would be too high, or it would come back as false tones.
            let middle = read(self.distance);
            let pair = |far: usize| {
                let (a, b) = (read(self.distance - far), read(self.distance + far));
                [a[0] + b[0], a[1] + b[1]]
            };
            let (near, far) = (pair(1), pair(3));
            [0, 1].map(|side| (16.0 * middle[side] + 9.0 * near[side] - far[side]) / 32.0)
        } else if self.half {
            let [a, b, c, d] = [0, 1, 2, 3].map(|i| read(self.distance - 1 + i));
            [0, 1].map(|side| (9.0 * (b[side] + c[side]) - a[side] - d[side]) / 16.0)
        } else {
            read(self.distance)
        }
    }

    /// Goes on by a sample, while another one is written.
    fn step(&mut self) {
        if self.up {
            // Two samples on, and everything is one further back.
            self.distance = (self.distance - 1).max(NEAREST - 1);
        } else if self.half {
            // From half a sample further back to the next whole one.
            (self.distance, self.half) = (self.distance + 1, false);
        } else {
            self.half = true;
        }
    }
}

fn descriptor() -> DeviceDescriptor {
    let control = |id, name: &'static str, kind, help: &'static str| ParameterDescriptor {
        id,
        name: name.into(),
        group: "Halo".into(),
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
    DeviceDescriptor {
        id: ID.into(),
        name: "Halo".into(),
        kind: DeviceKind::Effect,
        parameters: vec![
            control(
                LENGTH,
                "Length",
                number("s", 1.0, 12.0, 5.0, Curve::Exponential),
                "How long the tail takes to fade away.",
            ),
            control(
                CLIMB,
                "Climb",
                number("%", 0.0, 100.0, 50.0, Curve::Linear),
                "How much of the tail comes back an octave away each time. At 0 it is a plain reverb.",
            ),
            control(
                DIRECTION,
                "Direction",
                ParameterKind::Choice {
                    names: ["Up", "Down", "Both"].map(Into::into).into(),
                    default: 0,
                },
                "Whether the tail climbs, sinks or does both.",
            ),
            control(
                TONE,
                "Tone",
                number("Hz", 500.0, 18_000.0, 6_000.0, Curve::Exponential),
                "How bright the tail is. Lower makes it duller as it fades.",
            ),
            control(
                LEAVE_BASS,
                "Leave bass alone below",
                number("Hz", 20.0, 500.0, 200.0, Curve::Exponential),
                "Nothing lower than this goes into the tail, so low notes stay clear.",
            ),
            control(
                MIX,
                "Mix",
                number("%", 0.0, 100.0, 35.0, Curve::Linear),
                "How much of the tail is heard. At 0 the sound stays as it is, and at 100% only the tail is left.",
            ),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shifter_keeps_the_exact_pitch_and_loudness_of_a_tone() {
        for rate in [44_100.0, 48_000.0, 192_000.0] {
            for hertz in [110.0, 233.1, 440.0, 1_318.5] {
                for (up, times) in [(true, 2.0), (false, 0.5)] {
                    let mut shifter = Shifter::new(rate);
                    shifter.up = up;
                    shifter.begin(0);
                    let count = (3.0 * rate) as usize;
                    let (mut kept, mut before) = ([[0.0; 2]; 2], [0.0; 2]);
                    let (mut turns, mut energy) = ([0.0; 2], 0.0);
                    for i in 0..count {
                        let angle = TAU * hertz * i as f64 / rate;
                        let out = f64::from(shifter.process([angle.sin() as f32; 2])[0]);
                        // Moves the tone that should be there to 0 Hz, and keeps what is near.
                        let (sin, cos) = (angle * times).sin_cos();
                        let mut now = [out * cos, -out * sin];
                        for stage in &mut kept {
                            for (kept, now) in stage.iter_mut().zip(&mut now) {
                                *kept += (*now - *kept) * TAU * 15.0 / rate;
                                *now = *kept;
                            }
                        }
                        if i > count / 3 {
                            turns[0] += before[0] * now[0] + before[1] * now[1];
                            turns[1] += before[0] * now[1] - before[1] * now[0];
                            energy += out * out;
                        }
                        before = now;
                    }
                    let away = turns[1].atan2(turns[0]) / TAU * rate;
                    let cents = 1_200.0 * (1.0 + away / (hertz * times)).log2();
                    assert!(cents.abs() < 2.0, "{rate} {hertz} {up}: {cents}");
                    // A tone that reaches 1 has half the energy of a steady 1.
                    let loud = 10.0 * (energy / (count as f64 / 3.0)).log10();
                    assert!((-0.7..0.3).contains(&loud), "{rate} {hertz} {up}: {loud}");
                }
            }
        }
    }
}
