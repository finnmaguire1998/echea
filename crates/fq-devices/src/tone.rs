//! An effect that turns the lows, mids and highs of a sound up or down.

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
pub const ID: &str = "freequency.tone";

pub const LOW: ParameterId = ParameterId(1);
pub const MID: ParameterId = ParameterId(2);
pub const MID_AT: ParameterId = ParameterId(3);
pub const HIGH: ParameterId = ParameterId(4);
pub const RUMBLE: ParameterId = ParameterId(5);
pub const LEVEL: ParameterId = ParameterId(6);

/// Where the low and the high shelf turn.
pub const LOW_HERTZ: f32 = 200.0;
pub const HIGH_HERTZ: f32 = 4_000.0;
/// Below this, Cut rumble takes the sound away.
pub const RUMBLE_HERTZ: f32 = 80.0;
/// Flat, so that no shelf rings or overshoots.
const SHELF_Q: f32 = 0.707;
/// About two octaves wide.
const MID_Q: f32 = 0.7;
/// Longer than any setting rings.
const TAIL_SECONDS: f32 = 0.1;

/// Turns the lows, mids and highs of a sound up or down. At its defaults, the sound stays
/// exactly as it is.
pub struct Tone {
    controls: Controls<6>,
    /// Made by `prepare`.
    sound: Option<Sound>,
}

impl Tone {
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

impl Default for Tone {
    fn default() -> Self {
        Self::new()
    }
}

impl Device for Tone {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        Arc::clone(&self.controls.descriptor)
    }

    fn prepare(&mut self, config: &ProcessConfig) {
        let rate = config.sample_rate as f32;
        self.sound = Some(Sound::new(rate, settings(&self.controls.values)));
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
                    sound.follow(settings(&controls.values));
                }
            }
        });
    }

    fn reset(&mut self) {
        if let Some(sound) = &mut self.sound {
            sound.reset(settings(&self.controls.values));
        }
    }

    fn latency_samples(&self) -> u32 {
        0
    }

    fn tail(&self) -> Tail {
        Tail::Samples(self.sound.as_ref().map_or(0, Sound::tail))
    }
}

/// What the sound is worked out from.
#[derive(Clone, Copy)]
struct Settings {
    low: f32,
    mid: f32,
    mid_at: f32,
    high: f32,
    rumble: f32,
    level: f32,
}

/// From the values in the order of the descriptor.
fn settings(&[low, mid, high, mid_at, rumble, level]: &[f32; 6]) -> Settings {
    Settings {
        low,
        mid,
        mid_at,
        high,
        rumble,
        level,
    }
}

/// The three bands, before any setting.
fn bands(rate: f32) -> [Band; 3] {
    [BandShape::LowShelf, BandShape::Bell, BandShape::HighShelf].map(|shape| Band::new(rate, shape))
}

fn set_bands(
    [low, mid, high]: &mut [Band; 3],
    low_db: f32,
    mid_db: f32,
    mid_at: f32,
    high_db: f32,
) {
    low.set(LOW_HERTZ, SHELF_Q, low_db);
    mid.set(mid_at, MID_Q, mid_db);
    high.set(HIGH_HERTZ, SHELF_Q, high_db);
}

fn rumble_filter(rate: f32) -> Filter {
    let mut filter = Filter::new(rate);
    filter.set_mode(FilterMode::HighPass);
    filter.set(RUMBLE_HERTZ, SHELF_Q);
    filter
}

/// How loud a steady sine comes out at each frequency, in dB, at this sample rate. It is
/// worked out from the same filters that play the sound, with these values of [`LOW`],
/// [`MID`], [`MID_AT`], [`HIGH`] and [`RUMBLE`]. [`LEVEL`] is left out, because it moves
/// every frequency alike. Not for the audio thread.
pub fn response([low, mid, mid_at, high, rumble]: [f32; 5], rate: f32) -> impl Fn(f32) -> f32 {
    let mut bands = bands(rate);
    set_bands(&mut bands, low, mid, mid_at, high);
    let cut = (rumble >= 0.5).then(|| rumble_filter(rate));
    move |hertz| {
        let bands = bands.iter().map(|band| band.response_db(hertz));
        let cut = cut.as_ref().map_or(0.0, |cut| cut.response_db(hertz));
        bands.sum::<f32>() + cut
    }
}

/// Everything that `prepare` makes.
struct Sound {
    rate: f32,
    /// In dB.
    low: Smoother,
    mid: Smoother,
    high: Smoother,
    /// In octaves above 1 Hz, so that a glide sounds even.
    mid_at: Smoother,
    /// How much of Cut rumble is heard, from 0 to 1.
    rumble: Smoother,
    /// How many times louder the sound gets.
    level: Smoother,
    bands: [Band; 3],
    /// On the left and right. They always run, so that they are ready when Cut rumble is
    /// switched on.
    cut: [Filter; 2],
    /// Where the bands are going has no gain, so their frequencies do not matter.
    at_defaults: bool,
    rumble_on: bool,
    /// Nothing has been played since `prepare` or `reset`, so changes need no glide.
    fresh: bool,
}

impl Sound {
    fn new(rate: f32, settings: Settings) -> Self {
        let glide = || Smoother::new(rate, GLIDE_MS / 1_000.0, 0.0);
        let mut sound = Self {
            rate,
            low: glide(),
            mid: glide(),
            high: glide(),
            mid_at: glide(),
            rumble: glide(),
            level: glide(),
            bands: bands(rate),
            cut: [rumble_filter(rate), rumble_filter(rate)],
            at_defaults: true,
            rumble_on: false,
            fresh: true,
        };
        sound.follow(settings);
        sound
    }

    fn follow(&mut self, settings: Settings) {
        let Settings {
            low,
            mid,
            mid_at,
            high,
            rumble,
            level,
        } = settings;
        self.rumble_on = rumble >= 0.5;
        self.at_defaults =
            low == 0.0 && mid == 0.0 && high == 0.0 && level == 0.0 && !self.rumble_on;
        let controls = [
            (&mut self.low, low),
            (&mut self.mid, mid),
            (&mut self.high, high),
            (&mut self.mid_at, mid_at.log2()),
            (&mut self.rumble, rumble),
            (&mut self.level, 10_f32.powf(level / 20.0)),
        ];
        for (control, value) in controls {
            if self.fresh {
                control.jump(value);
            } else {
                control.set_target(value);
            }
        }
        if self.fresh {
            set_bands(&mut self.bands, low, mid, mid_at, high);
        }
    }

    fn reset(&mut self, settings: Settings) {
        for band in &mut self.bands {
            band.reset();
        }
        for side in &mut self.cut {
            side.reset();
        }
        self.fresh = true;
        self.follow(settings);
    }

    fn bands_are_moving(&self) -> bool {
        self.low.is_moving()
            || self.mid.is_moving()
            || self.high.is_moving()
            || self.mid_at.is_moving()
    }

    fn is_moving(&self) -> bool {
        self.bands_are_moving() || self.rumble.is_moving() || self.level.is_moving()
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        for (left, right) in left.iter_mut().zip(right) {
            self.fresh = false;
            // The sums could change the last bit, so leave them out where they do nothing.
            let unchanged = self.at_defaults && !self.is_moving();
            if self.bands_are_moving() {
                let low = self.low.next_sample();
                let mid = self.mid.next_sample();
                let mid_at = self.mid_at.next_sample().exp2();
                let high = self.high.next_sample();
                set_bands(&mut self.bands, low, mid, mid_at, high);
            }
            let part = f64::from(self.rumble.next_sample());
            let mut sides = [*left, *right];
            for sample in &mut sides {
                if !sample.is_finite() {
                    *sample = 0.0;
                }
            }
            let mut wide = sides.map(f64::from);
            for ((wide, side), cut) in wide.iter_mut().zip(sides).zip(&mut self.cut) {
                let without_rumble = f64::from(cut.process(side));
                *wide += part * (without_rumble - *wide);
            }
            for band in &mut self.bands {
                wide = band.process(wide);
            }
            let level = f64::from(self.level.next_sample());
            if unchanged {
                [*left, *right] = sides;
            } else {
                [*left, *right] = wide.map(|sample| narrowed(sample * level));
            }
        }
    }

    fn tail(&self) -> u64 {
        if self.at_defaults && !self.is_moving() {
            0
        } else {
            (TAIL_SECONDS * self.rate).ceil() as u64
        }
    }
}

/// Limits the sample to what fits.
fn narrowed(sample: f64) -> f32 {
    sample.max(f64::from(f32::MIN)).min(f64::from(f32::MAX)) as f32
}

fn descriptor() -> DeviceDescriptor {
    let control = |id, name: &'static str, main, kind, help: &'static str| ParameterDescriptor {
        id,
        name: name.into(),
        group: "Tone".into(),
        main,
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
    let gain = |most: f32| number("dB", -most, most, 0.0, Curve::Linear);
    DeviceDescriptor {
        id: ID.into(),
        name: "Tone".into(),
        kind: DeviceKind::Effect,
        parameters: vec![
            control(LOW, "Low", true, gain(15.0), "Turns the bass up or down."),
            control(MID, "Mid", true, gain(12.0), "Turns the middle up or down."),
            control(
                HIGH,
                "High",
                true,
                gain(15.0),
                "Turns the treble up or down.",
            ),
            control(
                MID_AT,
                "Mid at",
                false,
                number("Hz", 120.0, 7_500.0, 1_000.0, Curve::Exponential),
                "Which part of the middle Mid changes.",
            ),
            control(
                RUMBLE,
                "Cut rumble",
                false,
                ParameterKind::Switch { default: false },
                "Takes away the very low sound below 80 Hz.",
            ),
            control(
                LEVEL,
                "Level",
                false,
                gain(24.0),
                "How loud the sound is after this effect.",
            ),
        ],
    }
}
