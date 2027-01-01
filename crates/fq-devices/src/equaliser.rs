//! An effect with up to eight points that each turn part of a sound up or down.

use std::f32::consts::TAU;
use std::sync::Arc;

use fq_dsp::eq::{Band, BandShape};
use fq_dsp::filter::{Filter, FilterMode};
use fq_dsp::smoother::Smoother;
use fq_engine::device::{
    Curve, Device, DeviceDescriptor, DeviceKind, ParameterDescriptor, ParameterId, ParameterKind,
    ProcessConfig, ProcessContext, Tail,
};

use crate::effect::{Controls, GLIDE_MS, Step, go_through};

/// Permanent, because songs store it.
pub const ID: &str = "freequency.equaliser";

pub const POINTS: usize = 8;

pub const LEVEL: ParameterId = ParameterId(1);
/// 0 is off. 1 to 8 is the point whose part of the sound is heard alone. Never stored in a
/// song.
pub const LISTEN: ParameterId = ParameterId(2);

/// Whether the point at this place, from 0 to 7, is there.
pub const fn on(place: usize) -> ParameterId {
    of_point(place, 0)
}

/// What the point does: its place in the list of types.
pub const fn shape(place: usize) -> ParameterId {
    of_point(place, 1)
}

pub const fn frequency(place: usize) -> ParameterId {
    of_point(place, 2)
}

pub const fn gain(place: usize) -> ParameterId {
    of_point(place, 3)
}

pub const fn width(place: usize) -> ParameterId {
    of_point(place, 4)
}

const fn of_point(place: usize, control: u32) -> ParameterId {
    ParameterId(10 * (place as u32 + 1) + control)
}

/// How many controls a point has, and how many come before the first point's.
const EACH: usize = 5;
const BEFORE: usize = 2;
const CONTROLS: usize = BEFORE + EACH * POINTS;

/// Flat, so that no shelf or cut rings or overshoots.
const FLAT_Q: f32 = 0.707;
/// How long a point takes to fade out before its type changes, and to come back after.
const SWAP_MS: f32 = 10.0;
/// How many samples pass before a moving filter is worked out again. Every sample would take
/// more than twice as long, and more than every 4 can be heard.
const EVERY: usize = 4;
/// How many times quieter 60 dB is, as a natural logarithm.
const LN_60_DB: f32 = 6.91;
const LONGEST_TAIL_SECONDS: f32 = 2.0;

/// One point, as its controls say.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    /// Its place in the list of types.
    pub shape: f32,
    pub hertz: f32,
    pub gain_db: f32,
    pub octaves: f32,
}

impl Point {
    fn band_shape(self) -> BandShape {
        // `limit` keeps the choice in the list.
        match self.shape as u32 {
            0 => BandShape::Bell,
            1 => BandShape::LowShelf,
            2 => BandShape::HighShelf,
            3 => BandShape::LowCut,
            4 => BandShape::HighCut,
            _ => BandShape::Notch,
        }
    }
}

/// How sharp a point of this shape and width is.
fn q(shape: BandShape, octaves: f32) -> f32 {
    match shape {
        BandShape::Bell | BandShape::Notch => {
            let across = octaves.exp2();
            across.sqrt() / (across - 1.0)
        }
        _ => FLAT_Q,
    }
}

/// How loud a steady sine comes out at each frequency, in dB, with these points and at this
/// sample rate. It is worked out from the same filters that play the sound. [`LEVEL`] is left
/// out, because it moves every frequency alike. Not for the audio thread.
pub fn response(points: &[Point], rate: f32) -> impl Fn(f32) -> f32 {
    let bands: Vec<_> = (points.iter())
        .map(|point| {
            let shape = point.band_shape();
            let mut band = Band::new(rate, shape);
            band.set(point.hertz, q(shape, point.octaves), point.gain_db);
            band
        })
        .collect();
    move |hertz| bands.iter().map(|band| band.response_db(hertz)).sum()
}

/// Turns parts of a sound up or down, one for each of its points. Without points, the sound
/// stays exactly as it is.
pub struct Equaliser {
    controls: Controls<CONTROLS>,
    /// Made by `prepare`.
    sound: Option<Sound>,
}

impl Equaliser {
    /// Without any points.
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

impl Default for Equaliser {
    fn default() -> Self {
        Self::new()
    }
}

impl Device for Equaliser {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        Arc::clone(&self.controls.descriptor)
    }

    fn prepare(&mut self, config: &ProcessConfig) {
        let rate = config.sample_rate as f32;
        self.sound = Some(Sound::new(rate, &self.controls.values));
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
                    sound.follow(&controls.values);
                }
            }
        });
    }

    fn reset(&mut self) {
        if let Some(sound) = &mut self.sound {
            sound.reset(&self.controls.values);
        }
    }

    fn latency_samples(&self) -> u32 {
        0
    }

    fn tail(&self) -> Tail {
        Tail::Samples(self.sound.as_ref().map_or(0, Sound::tail))
    }
}

/// Everything that `prepare` makes.
struct Sound {
    rate: f32,
    points: [PlayedPoint; POINTS],
    listener: Listener,
    /// How many times louder the sound gets.
    level: Smoother,
    /// Where that is going, in dB.
    level_db: f32,
    /// Samples since the moving filters were worked out, below [`EVERY`].
    count: usize,
    /// Nothing has been played since `prepare` or `reset`, so changes need no glide.
    fresh: bool,
}

impl Sound {
    fn new(rate: f32, values: &[f32; CONTROLS]) -> Self {
        let mut sound = Self {
            rate,
            points: std::array::from_fn(|_| PlayedPoint::new(rate)),
            listener: Listener::new(rate),
            level: Smoother::new(rate, GLIDE_MS / 1_000.0, 1.0),
            level_db: 0.0,
            count: 0,
            fresh: true,
        };
        sound.follow(values);
        sound
    }

    /// Takes the values, in the order of the descriptor.
    fn follow(&mut self, values: &[f32; CONTROLS]) {
        let [level, listen, points @ ..] = values;
        if *level != self.level_db || self.fresh {
            self.level_db = *level;
            glide(&mut self.level, 10_f32.powf(level / 20.0), self.fresh);
        }
        let mut listened = None;
        let places = self.points.iter_mut().zip(points.as_chunks::<EACH>().0);
        for (number, (played, values)) in (1_u32..).zip(places) {
            let &[on, shape, hertz, gain_db, octaves] = values;
            let point = Point {
                shape,
                hertz,
                gain_db,
                octaves,
            };
            let on = on >= 0.5;
            played.follow(on, point, self.fresh);
            if on && number == *listen as u32 {
                listened = Some(point);
            }
        }
        self.listener.follow(listened, self.fresh);
    }

    fn reset(&mut self, values: &[f32; CONTROLS]) {
        for point in &mut self.points {
            point.forget();
        }
        self.listener.forget();
        self.count = 0;
        self.fresh = true;
        self.follow(values);
    }

    fn render(&mut self, mut left: &mut [f32], mut right: &mut [f32]) {
        while !left.is_empty() && !right.is_empty() {
            self.fresh = false;
            // Counted across blocks, so that the size of a block changes nothing.
            if self.count == 0 {
                for point in &mut self.points {
                    point.advance();
                }
                self.listener.advance();
            }
            let length = (EVERY - self.count).min(left.len()).min(right.len());
            self.count = (self.count + length) % EVERY;
            // The lengths were limited above, so these cannot panic.
            let (left_now, left_later) = left.split_at_mut(length);
            let (right_now, right_later) = right.split_at_mut(length);
            self.render_few(left_now, right_now);
            (left, right) = (left_later, right_later);
        }
    }

    /// Up to [`EVERY`] samples. Each point plays all of them before the next one starts, which
    /// is quicker than going through the points for every sample.
    fn render_few(&mut self, left: &mut [f32], right: &mut [f32]) {
        let mut few = [Moment::default(); EVERY];
        for ((moment, left), right) in few.iter_mut().zip(&*left).zip(&*right) {
            moment.input = [*left, *right].map(|it| if it.is_finite() { it } else { 0.0 });
            moment.wide = moment.input.map(f64::from);
        }
        let length = left.len().min(EVERY);
        // Never longer than `few`, by the line above.
        let few = &mut few[..length];
        for point in &mut self.points {
            point.process(few);
        }
        for ((moment, left), right) in few.iter().zip(left).zip(right) {
            // The sums could change the last bit, so leave them out where they do nothing.
            let steady = self.level_db == 0.0 && !self.level.is_moving();
            let level = f64::from(self.level.next_sample());
            let mut output = if steady && !moment.changed {
                moment.input
            } else {
                moment.wide.map(|sample| narrowed(sample * level))
            };
            if self.listener.is_there() {
                output = self.listener.process(moment.input, output);
            }
            [*left, *right] = output;
        }
    }

    /// Until the ringing is 60 dB quieter.
    fn tail(&self) -> u64 {
        let there = self.points.iter().filter(|point| point.is_there());
        let seconds: f32 = there.map(PlayedPoint::rings).sum();
        (seconds.min(LONGEST_TAIL_SECONDS) * self.rate).ceil() as u64
    }
}

/// Goes to a value smoothly, or at once.
fn glide(control: &mut Smoother, value: f32, at_once: bool) {
    if at_once {
        control.jump(value);
    } else {
        control.set_target(value);
    }
}

/// Moves on by [`EVERY`] samples, and returns where that is.
fn later(control: &mut Smoother) -> f32 {
    for _ in 1..EVERY {
        control.next_sample();
    }
    control.next_sample()
}

/// Limits the sample to what fits.
fn narrowed(sample: f64) -> f32 {
    sample.max(f64::from(f32::MIN)).min(f64::from(f32::MAX)) as f32
}

/// One sample of the left and right, on its way through the points.
#[derive(Clone, Copy, Default)]
struct Moment {
    input: [f32; 2],
    wide: [f64; 2],
    /// A point was in it.
    changed: bool,
}

/// A point and the filter that plays it.
struct PlayedPoint {
    rate: f32,
    band: Band,
    /// What `band` does now. It becomes the target's shape once `swap` is at 0.
    shape: BandShape,
    target: Point,
    on: bool,
    /// How much of the point is heard, from 0 to 1.
    fade: Smoother,
    /// The same, for the moment in which its type changes.
    swap: Smoother,
    swapping: bool,
    /// In octaves above 1 Hz and in octaves, so that a glide sounds even.
    at: Smoother,
    across: Smoother,
    /// In dB.
    gain: Smoother,
    /// It has been part of the sound since it was last away, so changes must glide.
    heard: bool,
    /// What it has been on the way to `target`, with whatever rings longest: the lowest
    /// frequency, the most gain and the least width.
    longest: Point,
}

impl PlayedPoint {
    fn new(rate: f32) -> Self {
        let glide = |ms: f32, value| Smoother::new(rate, ms / 1_000.0, value);
        let target = Point {
            shape: 0.0,
            hertz: 1_000.0,
            gain_db: 0.0,
            octaves: 1.0,
        };
        Self {
            rate,
            band: Band::new(rate, BandShape::Bell),
            shape: BandShape::Bell,
            target,
            on: false,
            fade: glide(GLIDE_MS, 0.0),
            swap: glide(SWAP_MS, 1.0),
            swapping: false,
            at: glide(GLIDE_MS, 1_000_f32.log2()),
            across: glide(GLIDE_MS, 0.0),
            gain: glide(GLIDE_MS, 0.0),
            heard: false,
            longest: target,
        }
    }

    /// Whether any of it is in the sound.
    fn is_there(&self) -> bool {
        self.on || self.fade.is_moving()
    }

    fn follow(&mut self, on: bool, target: Point, fresh: bool) {
        if on != self.on || fresh {
            self.on = on;
            glide(&mut self.fade, f32::from(on), fresh);
        }
        if target == self.target && (self.heard || !on) {
            return;
        }
        self.target = target;
        glide(&mut self.at, target.hertz.log2(), !self.heard);
        glide(&mut self.across, target.octaves.log2(), !self.heard);
        glide(&mut self.gain, target.gain_db, !self.heard);
        if self.heard {
            let longest = &mut self.longest;
            longest.hertz = longest.hertz.min(target.hertz);
            longest.gain_db = longest.gain_db.abs().max(target.gain_db.abs());
            longest.octaves = longest.octaves.min(target.octaves);
            if target.band_shape() != self.shape && !self.swapping {
                self.swapping = true;
                self.swap.set_target(0.0);
            }
        } else {
            self.longest = target;
            self.take_shape();
            self.swap.jump(1.0);
            self.swapping = false;
        }
    }

    /// Starts again with the target's shape, without the sound so far.
    fn take_shape(&mut self) {
        self.shape = self.target.band_shape();
        self.band = Band::new(self.rate, self.shape);
        let Point {
            hertz,
            gain_db,
            octaves,
            ..
        } = self.target;
        self.band.set(hertz, q(self.shape, octaves), gain_db);
    }

    fn is_moving(&self) -> bool {
        self.at.is_moving() || self.across.is_moving() || self.gain.is_moving()
    }

    /// Works out the filter for the next [`EVERY`] samples.
    fn advance(&mut self) {
        if self.is_moving() {
            self.set_band();
            self.settle();
        }
    }

    /// How many seconds it rings, at most.
    fn rings(&self) -> f32 {
        // The type may not have changed yet, or only just.
        let widths = [self.shape, self.target.band_shape()];
        let q = widths.map(|shape| q(shape, self.longest.octaves));
        rings(q[0].max(q[1]), self.longest)
    }

    /// Once nothing changes any more, it rings only as the target does.
    fn settle(&mut self) {
        if !self.is_moving() && !self.swapping {
            self.longest = self.target;
        }
    }

    fn set_band(&mut self) {
        let hertz = later(&mut self.at).exp2();
        let octaves = later(&mut self.across).exp2();
        let gain_db = later(&mut self.gain);
        self.band.set(hertz, q(self.shape, octaves), gain_db);
    }

    /// Forgets the sound so far. `follow` always comes before the point is heard again, and
    /// gives it a new filter.
    fn forget(&mut self) {
        self.heard = false;
    }

    fn process(&mut self, few: &mut [Moment]) {
        for moment in few {
            if !self.is_there() {
                return;
            }
            self.heard = true;
            moment.changed = true;
            let input = moment.wide;
            moment.wide = self.band.process(input);
            if self.fade.is_moving() || self.swap.is_moving() {
                self.mix(input, &mut moment.wide);
            }
        }
    }

    /// Puts back some of what came in, while the point comes, goes or changes its type.
    fn mix(&mut self, input: [f64; 2], output: &mut [f64; 2]) {
        let part = f64::from(self.fade.next_sample() * self.swap.next_sample());
        for (output, input) in output.iter_mut().zip(input) {
            *output = input + (*output - input) * part;
        }
        if self.swapping && !self.swap.is_moving() {
            self.swapping = false;
            // Nothing of it is heard at this moment.
            self.shape = self.target.band_shape();
            self.band = Band::new(self.rate, self.shape);
            self.set_band();
            self.settle();
            self.swap.set_target(1.0);
        }
        if !self.is_there() {
            self.forget();
        }
    }
}

/// How many seconds a point this sharp takes to ring 60 dB quieter, at most.
fn rings(q: f32, point: Point) -> f32 {
    // The gain can make a bell ring longer by this much, and move a shelf down by its root.
    let more = 10_f32.powf(point.gain_db.abs() / 40.0);
    let hertz = point.hertz / more.sqrt();
    let steady = 1.0 / (2.0 * q);
    // A wide point does not ring, but one half of it fades slowly.
    let slow = steady - (steady * steady - 1.0).max(0.0).sqrt();
    LN_60_DB * more / (TAU * hertz * slow)
}

/// Plays only one part of the sound, for people to hear what a point is about.
struct Listener {
    /// On the left and right.
    now: [Filter; 2],
    /// The same with the part from before, which is heard until its fade ends.
    before: [Filter; 2],
    mode: FilterMode,
    wanted: FilterMode,
    /// From the filters before to those now, from 0 to 1.
    change: Smoother,
    /// What it listens to, or did last.
    point: Option<Point>,
    /// In octaves above 1 Hz.
    at: Smoother,
    /// In octaves above 1.
    sharpness: Smoother,
    listening: bool,
    /// How much it replaces the sound, from 0 to 1.
    fade: Smoother,
    /// It has been heard since it was last away, so changes must glide.
    heard: bool,
}

impl Listener {
    fn new(rate: f32) -> Self {
        let filters = || [Filter::new(rate), Filter::new(rate)];
        let glide = |value| Smoother::new(rate, GLIDE_MS / 1_000.0, value);
        Self {
            now: filters(),
            before: filters(),
            mode: FilterMode::LowPass,
            wanted: FilterMode::LowPass,
            change: glide(1.0),
            point: None,
            at: glide(0.0),
            sharpness: glide(0.0),
            listening: false,
            fade: glide(0.0),
            heard: false,
        }
    }

    fn is_there(&self) -> bool {
        self.listening || self.fade.is_moving()
    }

    /// Listens to this point, or to none.
    fn follow(&mut self, point: Option<Point>, fresh: bool) {
        if point.is_some() != self.listening || fresh {
            self.listening = point.is_some();
            glide(&mut self.fade, f32::from(self.listening), fresh);
        }
        let known = self.heard && self.point == point;
        let Some(point) = point.filter(|_| !known) else {
            return;
        };
        self.point = Some(point);
        let shape = point.band_shape();
        self.wanted = match shape {
            BandShape::Bell | BandShape::Notch => FilterMode::BandPass,
            BandShape::LowShelf | BandShape::LowCut => FilterMode::LowPass,
            BandShape::HighShelf | BandShape::HighCut => FilterMode::HighPass,
        };
        glide(&mut self.at, point.hertz.log2(), !self.heard);
        let sharpness = q(shape, point.octaves).log2();
        glide(&mut self.sharpness, sharpness, !self.heard);
        if !self.heard {
            self.mode = self.wanted;
            self.change.jump(1.0);
            for side in &mut self.now {
                side.set_mode(self.mode);
            }
            self.set_filters();
        }
    }

    /// Works out the filters for the next [`EVERY`] samples.
    fn advance(&mut self) {
        if self.at.is_moving() || self.sharpness.is_moving() {
            self.set_filters();
        }
    }

    fn set_filters(&mut self) {
        let hertz = later(&mut self.at).exp2();
        let q = later(&mut self.sharpness).exp2();
        for side in self.now.iter_mut().chain(&mut self.before) {
            side.set(hertz, q);
        }
    }

    /// Forgets the sound so far.
    fn forget(&mut self) {
        for side in self.now.iter_mut().chain(&mut self.before) {
            side.reset();
        }
        self.heard = false;
    }

    /// What is heard instead of `output`, from what came into the effect.
    fn process(&mut self, input: [f32; 2], output: [f32; 2]) -> [f32; 2] {
        self.heard = true;
        // One change always finishes before the next one starts.
        if self.mode != self.wanted && !self.change.is_moving() {
            // The mode only decides what comes out, and not what is remembered. So the copy
            // sounds as if it had always had the new one.
            self.before.clone_from(&self.now);
            self.mode = self.wanted;
            for side in &mut self.now {
                side.set_mode(self.mode);
            }
            self.change.jump(0.0);
            self.change.set_target(1.0);
        }
        let changing = self.change.is_moving();
        let change = self.change.next_sample();
        let part = self.fade.next_sample();
        let sides = self.now.iter_mut().zip(&mut self.before);
        let mut heard = output;
        for ((heard, input), (now, before)) in heard.iter_mut().zip(input).zip(sides) {
            let mut alone = now.process(input);
            if changing {
                alone = before.process(input) * (1.0 - change) + alone * change;
            }
            *heard = *heard * (1.0 - part) + alone * part;
        }
        if !self.is_there() {
            self.forget();
        }
        heard
    }
}

fn descriptor() -> DeviceDescriptor {
    let number = |unit: &'static str, min, max, default, curve| ParameterKind::Number {
        unit: unit.into(),
        min,
        max,
        default,
        curve,
        smoothing_ms: GLIDE_MS,
    };
    let control = |id, name: &'static str, main, kind, help: &'static str| ParameterDescriptor {
        id,
        name: name.into(),
        group: "Equaliser".into(),
        main,
        help: Some(help.into()),
        kind,
    };
    let off = ["Off".into()].into_iter();
    let listen = ParameterKind::Choice {
        names: off
            .chain((1..=POINTS).map(|number| format!("Point {number}").into()))
            .collect(),
        default: 0,
    };
    let mut parameters = vec![
        control(
            LEVEL,
            "Level",
            true,
            number("dB", -24.0, 24.0, 0.0, Curve::Linear),
            "How loud the sound is after this effect.",
        ),
        control(
            LISTEN,
            "Listen",
            false,
            listen,
            "Plays only the part of the sound that this point is about.",
        ),
    ];
    for place in 0..POINTS {
        let group = format!("Point {}", place + 1);
        let types = [
            "Bell",
            "Low shelf",
            "High shelf",
            "Cut lows",
            "Cut highs",
            "Notch",
        ];
        let kinds = [
            (
                on(place),
                "on",
                ParameterKind::Switch { default: false },
                "Whether this point changes the sound.",
            ),
            (
                shape(place),
                "type",
                ParameterKind::Choice {
                    names: types.map(Into::into).into(),
                    default: 0,
                },
                "What this point does to its part of the sound.",
            ),
            (
                frequency(place),
                "frequency",
                number("Hz", 20.0, 20_000.0, 1_000.0, Curve::Exponential),
                "Which part of the sound this point changes.",
            ),
            (
                gain(place),
                "gain",
                number("dB", -18.0, 18.0, 0.0, Curve::Linear),
                "How much this point turns the sound up or down.",
            ),
            (
                width(place),
                "width",
                number("oct", 0.2, 4.0, 1.0, Curve::Exponential),
                "How much of the sound around it this point changes, in octaves.",
            ),
        ];
        parameters.extend(kinds.map(|(id, what, kind, help)| ParameterDescriptor {
            id,
            name: format!("{group} {what}").into(),
            group: group.clone().into(),
            main: false,
            help: Some(help.into()),
            kind,
        }));
    }
    DeviceDescriptor {
        id: ID.into(),
        name: "Equaliser".into(),
        kind: DeviceKind::Effect,
        parameters,
    }
}
