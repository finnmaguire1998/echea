//! An effect that takes away the high or low part of a sound.

use fq_dsp::filter::{Filter as Side, FilterMode};
use fq_dsp::smoother::Smoother;
use fq_engine::device::{
    Curve, Device, DeviceDescriptor, DeviceKind, ParameterDescriptor, ParameterId, ParameterKind,
    ProcessConfig, ProcessContext, Tail,
};
use fq_engine::scope::Scope;
use std::f32::consts::PI;
use std::sync::Arc;

use crate::effect::{Controls, GLIDE_MS, Step, go_through};
use crate::level::from_db;

/// Permanent, because songs store it.
pub const ID: &str = "freequency.filter";

pub const TYPE: ParameterId = ParameterId(1);
pub const CUTOFF: ParameterId = ParameterId(2);
pub const RESONANCE: ParameterId = ParameterId(3);

/// How many times quieter 60 dB is, as a natural logarithm.
const LN_60_DB: f32 = 6.91;

/// How loud a steady sine comes out of the filter at each frequency, in dB, at this sample
/// rate. It is worked out from the same filter that plays the sound, with these values of
/// [`TYPE`], [`CUTOFF`] and [`RESONANCE`]. Not for the audio thread.
pub fn response(kind: f32, cutoff: f32, resonance: f32, rate: f32) -> impl Fn(f32) -> f32 {
    let mut side = Side::new(rate);
    side.set_mode(mode(kind));
    side.set(cutoff, q(resonance));
    move |hertz| side.response_db(hertz)
}

/// The type at this place in the list of names.
fn mode(kind: f32) -> FilterMode {
    // `limit` keeps the choice in the list.
    match kind as u32 {
        0 => FilterMode::LowPass,
        1 => FilterMode::HighPass,
        _ => FilterMode::BandPass,
    }
}

/// Takes away the high or low part of a sound. Nothing here limits how loud the resonance is.
pub struct Filter {
    controls: Controls<3>,
    /// Made by `prepare`.
    sound: Option<Sound>,
    /// Gets the sound before and after.
    scope: Arc<Scope>,
}

impl Filter {
    /// Every control at its default.
    pub fn new() -> Self {
        Self::with_values(&[])
    }

    /// Starts with these values instead. Limits them to what each control allows, and ignores
    /// controls it does not have.
    pub fn with_values(values: &[(ParameterId, f32)]) -> Self {
        Self {
            controls: Controls::new(descriptor(), values),
            sound: None,
            scope: Arc::default(),
        }
    }
}

impl Default for Filter {
    fn default() -> Self {
        Self::new()
    }
}

impl Device for Filter {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        Arc::clone(&self.controls.descriptor)
    }

    fn prepare(&mut self, config: &ProcessConfig) {
        self.sound = Some(Sound::new(config.sample_rate as f32, self.controls.values));
    }

    fn process(&mut self, context: ProcessContext<'_>) {
        let Self {
            controls,
            sound,
            scope,
        } = self;
        let scope = scope.is_watched().then_some(&**scope);
        go_through(context, |step| match step {
            Step::Sound(left, right) => {
                if let Some(sound) = sound {
                    match scope {
                        Some(scope) => render_seen(sound, left, right, scope),
                        None => sound.render(left, right),
                    }
                }
            }
            Step::Set(id, value) => {
                controls.set(id, value);
                if let Some(sound) = sound {
                    sound.follow(controls.values);
                }
            }
        });
    }

    fn reset(&mut self) {
        if let Some(sound) = &mut self.sound {
            sound.reset(self.controls.values);
        }
    }

    fn latency_samples(&self) -> u32 {
        0
    }

    fn tail(&self) -> Tail {
        Tail::Samples(self.sound.as_ref().map_or(0, Sound::tail))
    }

    fn scope(&self) -> Option<Arc<Scope>> {
        Some(Arc::clone(&self.scope))
    }
}

/// Renders the sound, and sends the middle of its two sides to `scope`.
fn render_seen(sound: &mut Sound, left: &mut [f32], right: &mut [f32], scope: &Scope) {
    const PART: usize = 64;
    let middle = |left: &[f32], right: &[f32]| {
        let mut middle = [0.0; PART];
        for (middle, (left, right)) in middle.iter_mut().zip(left.iter().zip(right)) {
            *middle = 0.5 * (left + right);
        }
        middle
    };
    for (left, right) in left.chunks_mut(PART).zip(right.chunks_mut(PART)) {
        let before = middle(left, right);
        sound.render(left, right);
        let after = &middle(left, right)[..left.len()];
        // It is all that there is to hear.
        scope.write(&before[..left.len()], after, after);
    }
}

/// Everything that `prepare` makes.
struct Sound {
    rate: f32,
    /// On the left and right.
    now: [Side; 2],
    /// The same with the type from before, which is heard until its fade ends.
    before: [Side; 2],
    mode: FilterMode,
    wanted: FilterMode,
    /// How many samples of the fade have been played, up to `length`.
    done: u32,
    length: u32,
    /// In octaves above 1 Hz, so that a glide sounds even.
    octaves: Smoother,
    /// In dB.
    resonance: Smoother,
    /// The cutoff in hertz and the `q` that are heard now, and where they are going.
    heard: (f32, f32),
    target: (f32, f32),
    /// Nothing has been played since `prepare` or `reset`, so changes need no glide.
    fresh: bool,
}

impl Sound {
    fn new(rate: f32, values: [f32; 3]) -> Self {
        let sides = || [Side::new(rate), Side::new(rate)];
        let glide = || Smoother::new(rate, GLIDE_MS / 1_000.0, 0.0);
        let length = ((GLIDE_MS / 1_000.0 * rate).round() as u32).max(1);
        let mut sound = Self {
            rate,
            now: sides(),
            before: sides(),
            mode: FilterMode::LowPass,
            wanted: FilterMode::LowPass,
            done: length,
            length,
            octaves: glide(),
            resonance: glide(),
            heard: (0.0, 0.0),
            target: (0.0, 0.0),
            fresh: true,
        };
        sound.follow(values);
        sound
    }

    fn follow(&mut self, [kind, cutoff, resonance]: [f32; 3]) {
        self.wanted = mode(kind);
        self.target = (cutoff, q(resonance));
        if self.fresh {
            self.octaves.jump(cutoff.log2());
            self.resonance.jump(resonance);
            self.heard = self.target;
            self.mode = self.wanted;
            self.done = self.length;
            for side in &mut self.now {
                side.set_mode(self.mode);
                side.set(self.heard.0, self.heard.1);
            }
        } else {
            self.octaves.set_target(cutoff.log2());
            self.resonance.set_target(resonance);
        }
    }

    fn reset(&mut self, values: [f32; 3]) {
        for side in self.now.iter_mut().chain(&mut self.before) {
            side.reset();
        }
        self.fresh = true;
        self.follow(values);
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        for (left, right) in left.iter_mut().zip(right) {
            self.fresh = false;
            // A fade always finishes before the next one starts.
            if self.done >= self.length && self.mode != self.wanted {
                // The type only decides what comes out, and not what is remembered. So the
                // copy sounds as if it had always had the new type.
                self.before.clone_from(&self.now);
                self.mode = self.wanted;
                for side in &mut self.now {
                    side.set_mode(self.mode);
                }
                self.done = 0;
            }
            let fading = self.done < self.length;
            if self.octaves.is_moving() || self.resonance.is_moving() {
                let cutoff = self.octaves.next_sample().exp2();
                self.heard = (cutoff, q(self.resonance.next_sample()));
                for side in self.now.iter_mut().chain(&mut self.before) {
                    side.set(self.heard.0, self.heard.1);
                }
            }
            self.done = (self.done + 1).min(self.length);
            let part = self.done as f32 / self.length as f32;
            for (sample, (now, before)) in [left, right]
                .into_iter()
                .zip(self.now.iter_mut().zip(&mut self.before))
            {
                let input = *sample;
                *sample = now.process(input);
                if fading {
                    *sample = before.process(input) * (1.0 - part) + *sample * part;
                }
            }
        }
    }

    fn tail(&self) -> u64 {
        let cutoff = self.heard.0.min(self.target.0);
        let q = self.heard.1.max(self.target.1);
        (LN_60_DB * q / (PI * cutoff) * self.rate).ceil() as u64
    }
}

/// How sharp the filter is. 0 dB is flat.
fn q(resonance: f32) -> f32 {
    0.707 * from_db(resonance)
}

fn descriptor() -> DeviceDescriptor {
    let control = |id, name: &'static str, kind, help: &'static str| ParameterDescriptor {
        id,
        name: name.into(),
        group: "Filter".into(),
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
        name: "Filter".into(),
        kind: DeviceKind::Effect,
        parameters: vec![
            control(
                TYPE,
                "Type",
                ParameterKind::Choice {
                    names: ["Cut highs", "Cut lows", "Keep middle"]
                        .map(Into::into)
                        .into(),
                    default: 0,
                },
                "Which part of the sound to take away.",
            ),
            control(
                CUTOFF,
                "Cutoff",
                number("Hz", 20.0, 20_000.0, 1_000.0, Curve::Exponential),
                "Where the filter starts to work.",
            ),
            control(
                RESONANCE,
                "Resonance",
                number("dB", 0.0, 24.0, 0.0, Curve::Linear),
                "Makes the sound ring around the cutoff.",
            ),
        ],
    }
}
