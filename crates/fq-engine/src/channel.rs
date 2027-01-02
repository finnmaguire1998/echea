//! The volume and pan of each track, and the final sound.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use crate::meter::{Meter, Peak};
use crate::nodes::check_sample_rate;
use crate::plan::{Node, Stereo, StereoMut};
use crate::recent::{Again, Recent};

/// How long a change of volume or pan takes.
const GLIDE_SECONDS: f64 = 0.01;
/// How long a channel must be silent before it says so.
const SILENT_SECONDS: f64 = 0.05;
/// Sound up to here leaves [`MainOutput`] as it was.
const KNEE: f32 = 0.8;

/// A volume, or `None` if it is below 0 or not a number.
fn checked_gain(gain: f32) -> Option<f32> {
    (gain.is_finite() && gain >= 0.0).then_some(gain)
}

/// Numbers that move to new ones in a straight line, all at once.
#[derive(Clone, Copy)]
struct Glide<const N: usize> {
    now: [f32; N],
    target: [f32; N],
    /// How far each sample moves.
    step: [f32; N],
    /// Samples left until the target.
    left: usize,
    length: usize,
}

impl<const N: usize> Glide<N> {
    fn new(sample_rate: f64, now: [f32; N]) -> Self {
        Self {
            now,
            target: now,
            step: [0.0; N],
            left: 0,
            length: samples(GLIDE_SECONDS, sample_rate),
        }
    }

    fn go_to(&mut self, target: [f32; N]) {
        for ((step, now), target) in self.step.iter_mut().zip(self.now).zip(target) {
            *step = (target - now) / self.length as f32;
        }
        self.target = target;
        self.left = self.length;
    }

    /// The numbers for the next sample.
    fn next(&mut self) -> [f32; N] {
        self.skip(1);
        self.now
    }

    fn skip(&mut self, samples: usize) {
        if self.left == 0 {
            return;
        }
        self.left = self.left.saturating_sub(samples);
        for ((now, target), step) in self.now.iter_mut().zip(self.target).zip(self.step) {
            // Measured back from the target, so that it is reached exactly.
            *now = target - step * self.left as f32;
        }
    }
}

fn samples(seconds: f64, sample_rate: f64) -> usize {
    ((seconds * sample_rate).round() as usize).max(1)
}

struct Shared {
    /// The bits of an `f32`, which is never below 0.
    gain: AtomicU32,
    /// The bits of an `f32`, from -1 to 1.
    pan: AtomicU32,
    /// Whether the channel has been silent for a while, and is not asked to be louder.
    silent: AtomicBool,
    bad_samples: AtomicU64,
    meter: Meter,
}

/// Changes the volume and pan of a [`Channel`] from another thread.
pub struct ChannelControls {
    shared: Arc<Shared>,
}

impl ChannelControls {
    /// 1 leaves the sound as it is, and 0 is silence. Never busy. Ignores a value that is
    /// below 0 or not a number.
    pub fn set_gain(&self, gain: f32) {
        if let Some(gain) = checked_gain(gain) {
            // Relaxed: this value stands alone.
            self.shared.gain.store(gain.to_bits(), Ordering::Relaxed);
        }
    }

    /// -1 is left, 1 is right, and 0 leaves the sound as it is. Never busy. A value further
    /// out is the end on that side. Ignores a value that is not a number.
    ///
    /// Everything moves to that side, so nothing is lost. A sound that is the same on both
    /// sides stays equally loud all the way.
    pub fn set_pan(&self, pan: f32) {
        if pan.is_finite() {
            let pan = pan.clamp(-1.0, 1.0);
            // Relaxed: this value stands alone.
            self.shared.pan.store(pan.to_bits(), Ordering::Relaxed);
        }
    }

    /// Whether the volume is 0, and has been for at least 50 ms of sound. Then the channel
    /// can be removed without a click.
    pub fn is_silent(&self) -> bool {
        // Relaxed: this value stands alone.
        self.shared.silent.load(Ordering::Relaxed)
    }

    /// How many samples of this track were not finite, and were replaced by silence. The
    /// left and right count separately.
    pub fn bad_samples(&self) -> u64 {
        // Relaxed: this value stands alone.
        self.shared.bad_samples.load(Ordering::Relaxed)
    }

    /// The highest level since the last call, after the volume and pan. Never busy.
    pub fn take_peak(&self) -> Peak {
        self.shared.meter.take()
    }
}

/// How much of each side that comes in goes to each side that goes out: left to left, right
/// to left, left to right, right to right.
type Amounts = [f32; 4];

fn amounts(gain: f32, pan: f32) -> Amounts {
    // `sin` may be a tiny bit out, and the middle must leave every sample as it is.
    if pan == 0.0 {
        return [gain, 0.0, 0.0, gain];
    }
    let quarter = std::f32::consts::FRAC_PI_2;
    // How much of the far side moves over, and how much stays.
    let moved = (pan.abs() * quarter).sin();
    let kept = ((1.0 - pan.abs()) * quarter).sin();
    // This keeps a sound that is the same on both sides equally loud.
    let gain = gain / (1.0 + moved).sqrt();
    if pan <= 0.0 {
        [gain, gain * moved, 0.0, gain * kept]
    } else {
        [gain * kept, 0.0, gain * moved, gain]
    }
}

/// Whether each side stays on its own.
fn is_apart([_, to_left, to_right, _]: Amounts) -> bool {
    to_left == 0.0 && to_right == 0.0
}

/// A track's volume and pan. A change glides over 10 ms, so that it never clicks. It reads
/// one node. A number that is not finite becomes silence here, before it can spoil the other
/// tracks.
///
/// **Never drop this on the audio thread**, because that frees memory.
pub struct Channel {
    shared: Arc<Shared>,
    /// The volume and pan that `amounts` goes to.
    gain: f32,
    pan: f32,
    amounts: Glide<4>,
    /// How many samples of silence there have been, up to `silence`.
    quiet: usize,
    silence: usize,
}

impl Channel {
    /// Starts at this volume and pan. See [`ChannelControls`]. A volume that is not allowed
    /// is silence, and a pan that is not a number is the middle.
    ///
    /// # Panics
    ///
    /// Panics unless the sample rate is a positive number.
    // A channel without controls could never change.
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, gain: f32, pan: f32) -> (Channel, ChannelControls) {
        check_sample_rate(sample_rate);
        let shared = Arc::new(Shared {
            gain: AtomicU32::new(0.0_f32.to_bits()),
            pan: AtomicU32::new(0.0_f32.to_bits()),
            silent: AtomicBool::new(false),
            bad_samples: AtomicU64::new(0),
            meter: Meter::default(),
        });
        let controls = ChannelControls { shared };
        controls.set_gain(gain);
        controls.set_pan(pan);
        let shared = Arc::clone(&controls.shared);
        // Relaxed: no other thread has these yet.
        let read = |value: &AtomicU32| f32::from_bits(value.load(Ordering::Relaxed));
        let (gain, pan) = (read(&shared.gain), read(&shared.pan));
        let channel = Channel {
            shared,
            gain,
            pan,
            amounts: Glide::new(sample_rate, amounts(gain, pan)),
            quiet: 0,
            silence: samples(SILENT_SECONDS, sample_rate),
        };
        (channel, controls)
    }
}

impl Node for Channel {
    fn process(&mut self, inputs: &[Stereo<'_>], output: StereoMut<'_>) {
        // Relaxed: each value stands alone. If only one of two changes is here yet, the
        // other glides from the next block on.
        let gain = f32::from_bits(self.shared.gain.load(Ordering::Relaxed));
        let pan = f32::from_bits(self.shared.pan.load(Ordering::Relaxed));
        if (gain, pan) != (self.gain, self.pan) {
            (self.gain, self.pan) = (gain, pan);
            self.amounts.go_to(amounts(gain, pan));
        }
        let StereoMut { left, right } = output;
        let frames = left.len().min(right.len());
        let quiet = self.amounts.left == 0 && self.gain == 0.0;
        match inputs.first() {
            Some(input) if !quiet => {
                let mut bad = 0;
                let samples = left.iter_mut().zip(right.iter_mut());
                let samples = samples.zip(input.left.iter().zip(input.right));
                // Without a pan, each side stays exactly as it is, even -0.0.
                if is_apart(self.amounts.now) && is_apart(self.amounts.target) {
                    for ((left, right), (from_left, from_right)) in samples {
                        let [left_to_left, _, _, right_to_right] = self.amounts.next();
                        *left = finite_or_silent(from_left * left_to_left, &mut bad);
                        *right = finite_or_silent(from_right * right_to_right, &mut bad);
                    }
                } else {
                    for ((left, right), (from_left, from_right)) in samples {
                        let [left_to_left, right_to_left, left_to_right, right_to_right] =
                            self.amounts.next();
                        // Checked before they are mixed, or a bad one would silence both sides.
                        let from_left = finite_or_silent(*from_left, &mut bad);
                        let from_right = finite_or_silent(*from_right, &mut bad);
                        let to_left = from_left * left_to_left + from_right * right_to_left;
                        let to_right = from_left * left_to_right + from_right * right_to_right;
                        // Together they can be too large for a number.
                        *left = finite_or_silent(to_left, &mut bad);
                        *right = finite_or_silent(to_right, &mut bad);
                    }
                }
                self.shared.meter.note(Peak::of(left, right));
                if bad > 0 {
                    // Relaxed: this value stands alone.
                    self.shared.bad_samples.fetch_add(bad, Ordering::Relaxed);
                }
            }
            _ => {
                left.fill(0.0);
                right.fill(0.0);
                self.amounts.skip(frames);
            }
        }
        self.quiet = if quiet {
            self.quiet.saturating_add(frames).min(self.silence)
        } else {
            0
        };
        let silent = self.quiet >= self.silence;
        // Relaxed: this value stands alone.
        self.shared.silent.store(silent, Ordering::Relaxed);
    }
}

/// The same number, or 0 if it is not finite, which is then counted.
fn finite_or_silent(sample: f32, bad: &mut u64) -> f32 {
    if sample.is_finite() {
        sample
    } else {
        *bad += 1;
        0.0
    }
}

struct MainShared {
    /// The bits of an `f32`, which is never below 0.
    gain: AtomicU32,
    meter: Meter,
    recent: OnceLock<Arc<Recent>>,
}

/// Changes the volume of a [`MainOutput`] from another thread.
pub struct MainControls {
    shared: Arc<MainShared>,
}

impl MainControls {
    /// 1 leaves the sound as it is, and 0 is silence. Never busy. Ignores a value that is
    /// below 0 or not a number.
    pub fn set_gain(&self, gain: f32) {
        if let Some(gain) = checked_gain(gain) {
            // Relaxed: this value stands alone.
            self.shared.gain.store(gain.to_bits(), Ordering::Relaxed);
        }
    }

    /// From now on, what goes out is also kept in `recent`, but for the
    /// [metronome](crate::recent::Guide). Only the first call counts.
    pub fn keep(&self, recent: Arc<Recent>) {
        // It is already set if this fails.
        let _ = self.shared.recent.set(recent);
    }

    /// The highest level since the last call, after the volume and before the safety net.
    /// Above 1 is too loud. Never busy.
    pub fn take_peak(&self) -> Peak {
        self.shared.meter.take()
    }
}

/// Adds every node that it reads together, changes the volume, and keeps the result within
/// full level. Sound up to 0.8 stays exactly as it is. Louder peaks are bent smoothly, and
/// never pass 1. This is a safety net, not an effect. A change of volume glides over 10 ms.
///
/// **Never drop this on the audio thread**, because that frees memory.
pub struct MainOutput {
    shared: Arc<MainShared>,
    gain: Glide<1>,
    again: Again,
    /// In whole samples a second, for what is kept.
    rate: u32,
}

impl MainOutput {
    /// Starts at this volume. One that is not allowed is silence. See
    /// [`MainControls::set_gain`].
    ///
    /// # Panics
    ///
    /// Panics unless the sample rate is a positive number.
    // Without controls, its volume could never change.
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64, gain: f32) -> (MainOutput, MainControls) {
        check_sample_rate(sample_rate);
        let gain = checked_gain(gain).unwrap_or(0.0);
        let shared = Arc::new(MainShared {
            gain: AtomicU32::new(gain.to_bits()),
            meter: Meter::default(),
            recent: OnceLock::new(),
        });
        let main = MainOutput {
            shared: Arc::clone(&shared),
            gain: Glide::new(sample_rate, [gain]),
            again: Again::default(),
            rate: sample_rate as u32,
        };
        (main, MainControls { shared })
    }
}

impl Node for MainOutput {
    fn process(&mut self, inputs: &[Stereo<'_>], output: StereoMut<'_>) {
        // Relaxed: this value stands alone.
        let gain = f32::from_bits(self.shared.gain.load(Ordering::Relaxed));
        if [gain] != self.gain.target {
            self.gain.go_to([gain]);
        }
        let StereoMut { left, right } = output;
        left.fill(0.0);
        right.fill(0.0);
        for input in inputs {
            for (output, input) in left.iter_mut().zip(input.left) {
                *output += input;
            }
            for (output, input) in right.iter_mut().zip(input.right) {
                *output += input;
            }
        }
        let mut gain_before = self.gain;
        for (left, right) in left.iter_mut().zip(right.iter_mut()) {
            let [gain] = self.gain.next();
            *left *= gain;
            *right *= gain;
        }
        self.shared.meter.note(Peak::of(left, right));
        for sample in left.iter_mut().chain(right.iter_mut()) {
            *sample = within_full_level(*sample);
        }
        let Some(recent) = self.shared.recent.get() else {
            return;
        };
        let guide = recent.take_guide();
        let is_guide = |input: &Stereo<'_>| input.left.as_ptr() as usize == guide;
        if inputs.iter().any(is_guide) {
            // The same sums without the metronome.
            recent.write(
                self.rate,
                (0..left.len().min(right.len())).map(move |at| {
                    let [gain] = gain_before.next();
                    let mut sum = [0.0_f32; 2];
                    for input in inputs.iter().filter(|input| !is_guide(input)) {
                        sum[0] += input.left.get(at).copied().unwrap_or(0.0);
                        sum[1] += input.right.get(at).copied().unwrap_or(0.0);
                    }
                    sum.map(|sample| within_full_level(sample * gain))
                }),
            );
        } else {
            recent.write(
                self.rate,
                left.iter().zip(right.iter()).map(|(l, r)| [*l, *r]),
            );
        }
        self.again.add(recent, self.rate, left, right);
    }
}

fn within_full_level(sample: f32) -> f32 {
    let size = sample.abs();
    if size <= KNEE {
        sample
    } else if size.is_nan() {
        0.0
    } else {
        // The slope is 1 at the knee, and falls smoothly to 0.
        let room = 1.0 - KNEE;
        (KNEE + room * ((size - KNEE) / room).tanh())
            .min(1.0)
            .copysign(sample)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Engine;
    use crate::engine::tests::heap_calls;
    use crate::plan::{GraphSpec, NodeId, compile};

    const RATE: f64 = 48_000.0;

    fn run(node: &mut dyn Node, inputs: &[(&[f32], &[f32])], block: usize) -> (Vec<f32>, Vec<f32>) {
        let frames = inputs.first().map_or(block, |(left, _)| left.len());
        let (mut left, mut right) = (vec![9.0; frames], vec![9.0; frames]);
        for start in (0..frames).step_by(block) {
            let end = (start + block).min(frames);
            let inputs: Vec<_> = (inputs.iter())
                .map(|(left, right)| Stereo {
                    left: &left[start..end],
                    right: &right[start..end],
                })
                .collect();
            let output = StereoMut {
                left: &mut left[start..end],
                right: &mut right[start..end],
            };
            assert_eq!(heap_calls(|| node.process(&inputs, output)), 0);
        }
        (left, right)
    }

    fn noise(frames: usize, mut state: u32) -> Vec<f32> {
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as f32 / u32::MAX as f32 * 2.0 - 1.0
        };
        (0..frames).map(|_| next()).collect()
    }

    #[test]
    fn full_volume_changes_nothing_and_none_is_silence() {
        let (left, right) = (noise(5_000, 1), noise(5_000, 2));
        let (mut channel, _controls) = Channel::new(RATE, 1.0, 0.0);
        let out = run(&mut channel, &[(&left, &right)], 64);
        assert!(out == (left.clone(), right.clone()));
        // Also once it is back in the middle.
        let (mut channel, controls) = Channel::new(RATE, 1.0, 0.7);
        controls.set_pan(0.0);
        let out = run(&mut channel, &[(&left, &right)], 64);
        assert!(out.0[..400] != left[..400]);
        assert!(out.0[479..] == left[479..] && out.1[479..] == right[479..]);
        let (mut channel, _controls) = Channel::new(RATE, 0.0, 0.0);
        let out = run(&mut channel, &[(&left, &right)], 64);
        assert!(out.0.iter().chain(&out.1).all(|sample| *sample == 0.0));
        // Even if what comes in is not a number.
        let bad = [f32::NAN; 100];
        let out = run(&mut channel, &[(&bad, &bad)], 64);
        assert!(out.0.iter().chain(&out.1).all(|sample| *sample == 0.0));
    }

    #[test]
    fn a_change_glides_for_10_ms_at_any_block_size() {
        let level = vec![1.0; 2_000];
        for (from, to) in [(1.0, 0.0), (0.0, 1.0), (0.5, 1.995), (1.0, 0.25)] {
            for block in [1, 64, 256, 1_000] {
                let (mut channel, controls) = Channel::new(RATE, from, 0.0);
                controls.set_gain(to);
                let (out, right) = run(&mut channel, &[(&level, &level)], block);
                assert_eq!(out, right);
                let most = (to - from).abs() / 480.0 * 1.01;
                assert!((out[0] - from).abs() <= most);
                assert!(out.windows(2).all(|pair| (pair[1] - pair[0]).abs() <= most));
                assert_ne!(out[478], to);
                assert!(out[479..].iter().all(|sample| *sample == to));
            }
        }
    }

    #[test]
    fn changes_during_a_glide_never_jump() {
        let (mut channel, controls) = Channel::new(RATE, 1.0, 0.0);
        let level = [1.0; 37];
        let mut last = 1.0;
        // Fewer under Miri, which is very slow. They still change in the middle of glides.
        let changes = if cfg!(miri) { 300 } else { 3_000 };
        for (gain, pan) in noise(changes, 3).into_iter().zip(noise(changes, 6)) {
            controls.set_gain((gain + 1.0).min(1.995));
            controls.set_pan(pan);
            for sample in run(&mut channel, &[(&level, &level)], 37).0 {
                // At one side, a sound that both sides have is √2 times as high.
                assert!((sample - last).abs() <= 2.0 * 2_f32.sqrt() / 480.0 * 1.01);
                last = sample;
            }
        }
        controls.set_pan(0.0);
        for bad in [f32::NAN, f32::INFINITY, -1.0] {
            controls.set_gain(0.5);
            controls.set_gain(bad);
            let level = [1.0; 480];
            let out = run(&mut channel, &[(&level, &level)], 480).0;
            assert_eq!(out[479], 0.5);
        }
    }

    /// The last sample of one block of a steady sound.
    fn steady(mut channel: Channel, left: f32, right: f32) -> (f32, f32) {
        let (left, right) = ([left; 64], [right; 64]);
        let out = run(&mut channel, &[(&left, &right)], 64);
        (out.0[63], out.1[63])
    }

    #[test]
    fn pan_moves_everything_to_one_side() {
        let left_of = |pan, left, right| steady(Channel::new(RATE, 1.0, pan).0, left, right);
        let right_of = |pan: f32, left, right| {
            let (right, left) = steady(Channel::new(RATE, 1.0, -pan).0, right, left);
            (left, right)
        };
        let close =
            |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6;
        // The other way round, everything is the same with the sides swapped.
        for pan in [&left_of as &dyn Fn(f32, f32, f32) -> (f32, f32), &right_of] {
            assert_eq!(pan(0.0, 0.5, -0.25), (0.5, -0.25));
            assert!(close(pan(-1.0, 0.5, 0.5), (0.5 * 2_f32.sqrt(), 0.0)));
            // What was only on the right is still heard.
            assert!(close(pan(-1.0, 0.0, 0.5), (0.5 / 2_f32.sqrt(), 0.0)));
            // The far side is silent, not only quiet.
            assert_eq!(pan(-1.0, 0.5, -0.3).1, 0.0);
            for at in [-0.9, -0.5, -0.1, 0.3, 0.7] {
                let (left, right) = pan(at, 0.5, 0.5);
                let power = left * left + right * right;
                assert!((power - 0.5).abs() < 1e-6, "equally loud at {at}");
            }
        }
    }

    #[test]
    fn in_the_middle_the_sides_never_touch() {
        let (level, bad) = ([0.5; 600], [f32::NAN; 600]);
        let (mut channel, controls) = Channel::new(RATE, 1.0, 0.0);
        controls.set_gain(0.5);
        let (_, right) = run(&mut channel, &[(&bad, &level)], 64);
        assert_eq!(right[599], 0.25);
    }

    #[test]
    fn volume_and_pan_glide_together() {
        // Shorter under Miri, which is very slow. The glide is 480 samples.
        let level = vec![0.5; if cfg!(miri) { 600 } else { 2_000 }];
        // Miri also changes each result of `sin` at random, by a few of its smallest steps.
        let slack = if cfg!(miri) { 5e-7 } else { 0.0 };
        let (from, to) = ((0.25, -1.0), (1.5, 0.6));
        for block in [1, 64, 256, 1_000] {
            let (mut channel, controls) = Channel::new(RATE, from.0, from.1);
            controls.set_gain(to.0);
            controls.set_pan(to.1);
            let out = run(&mut channel, &[(&level, &level)], block);
            let start = steady(Channel::new(RATE, from.0, from.1).0, 0.5, 0.5);
            let end = steady(Channel::new(RATE, to.0, to.1).0, 0.5, 0.5);
            for (side, start, end) in [(&out.0, start.0, end.0), (&out.1, start.1, end.1)] {
                // A straight line of 480 samples. A little more is for rounding.
                let most = (end - start).abs() / 480.0 * 1.01;
                assert!((side[0] - start).abs() <= most);
                assert!(
                    side.windows(2)
                        .all(|pair| (pair[1] - pair[0]).abs() <= most)
                );
                assert!((side[479] - end).abs() <= slack);
                assert_ne!(side[470], side[479]);
                assert!(side[479..].iter().all(|sample| *sample == side[479]));
            }
        }
    }

    #[test]
    fn a_pan_that_is_not_a_number_is_ignored() {
        let (mut channel, controls) = Channel::new(RATE, 1.0, -0.5);
        let level = [0.5; 480];
        let mut settle = |pan| {
            controls.set_pan(pan);
            let (left, right) = run(&mut channel, &[(&level, &level)], 480);
            (left[479], right[479])
        };
        let before = settle(-0.5);
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(settle(bad), before);
            assert_eq!(
                steady(Channel::new(RATE, 1.0, bad).0, 0.5, 0.25),
                (0.5, 0.25)
            );
        }
        // Further than the end is the end.
        assert_eq!(settle(-7.0), settle(-1.0));
    }

    #[test]
    fn it_is_silent_only_after_50_ms_of_silence() {
        let (mut channel, controls) = Channel::new(RATE, 1.0, 0.0);
        let level = [1.0; 240];
        let block = |channel: &mut Channel| run(channel, &[(&level, &level)], 240);
        block(&mut channel);
        assert!(!controls.is_silent());
        controls.set_gain(0.0);
        // The glide lasts 2 blocks, and 50 ms is 10 more.
        for _ in 0..11 {
            block(&mut channel);
            assert!(!controls.is_silent());
        }
        block(&mut channel);
        assert!(controls.is_silent());
        controls.set_gain(1.0);
        block(&mut channel);
        assert!(!controls.is_silent());
    }

    /// Plays one number for ever.
    struct Plays(f32);
    impl Node for Plays {
        fn process(&mut self, _: &[Stereo<'_>], output: StereoMut<'_>) {
            output.left.fill(self.0);
            output.right.fill(self.0);
        }
    }

    #[test]
    fn bad_numbers_silence_only_their_own_track_and_are_counted() {
        let [bad_id, good_id, bad_channel, good_channel, main] = [0, 1, 2, 3, 4].map(NodeId);
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let spec = GraphSpec {
                nodes: vec![
                    (bad_id, vec![]),
                    (good_id, vec![]),
                    (bad_channel, vec![bad_id]),
                    (good_channel, vec![good_id]),
                    (main, vec![bad_channel, good_channel]),
                ],
                output: main,
            };
            let (first, bad_controls) = Channel::new(RATE, 0.5, 0.0);
            let (second, good_controls) = Channel::new(RATE, 0.5, 0.0);
            let added: Vec<(NodeId, Box<dyn Node>)> = vec![
                (bad_id, Box::new(Plays(bad))),
                (good_id, Box::new(Plays(0.5))),
                (bad_channel, Box::new(first)),
                (good_channel, Box::new(second)),
                (main, Box::new(MainOutput::new(RATE, 1.0).0)),
            ];
            let (mut engine, mut control) = Engine::new(64);
            control.submit(compile(&spec, 64).unwrap(), added).unwrap();
            let (mut left, mut right) = ([9.0; 100], [9.0; 100]);
            engine.render(&mut left, &mut right);
            assert_eq!((left, right), ([0.25; 100], [0.25; 100]), "{bad}");
            assert_eq!(bad_controls.bad_samples(), 200, "{bad}");
            assert_eq!(good_controls.bad_samples(), 0);
        }
    }

    #[test]
    fn a_channel_replaces_only_numbers_that_are_not_finite() {
        // The largest number becomes infinite at this volume.
        let left = [f32::NAN, 1.0, f32::MAX, -0.0, f32::NEG_INFINITY, 0.25];
        let right = [0.5, f32::INFINITY, 0.5, 0.5, -f32::MAX, f32::MIN_POSITIVE];
        let (mut channel, controls) = Channel::new(RATE, 1.5, 0.0);
        let out = run(&mut channel, &[(&left, &right)], 6);
        assert_eq!(out.0, [0.0, 1.5, 0.0, 0.0, 0.0, 0.375]);
        assert_eq!(out.0[3].to_bits(), (-0.0_f32).to_bits());
        assert_eq!(out.1, [0.75, 0.0, 0.75, 0.75, 0.0, f32::MIN_POSITIVE * 1.5]);
        assert_eq!(controls.bad_samples(), 5);
        // A volume of 0 is silent anyway, so there is nothing to replace.
        let (mut channel, controls) = Channel::new(RATE, 0.0, 0.0);
        run(&mut channel, &[(&left, &right)], 6);
        assert_eq!(controls.bad_samples(), 0);
    }

    #[test]
    fn the_main_volume_glides_before_the_safety_net() {
        // Shorter under Miri, which is very slow. The glide is 480 samples.
        let level = vec![0.5; if cfg!(miri) { 600 } else { 1_000 }];
        for (from, to) in [(1.0, 0.0), (0.0, 1.0), (1.5, 0.25)] {
            for block in [1, 64, 1_000] {
                let (mut main, controls) = MainOutput::new(RATE, from);
                controls.set_gain(to);
                for bad in [f32::NAN, f32::INFINITY, -1.0] {
                    controls.set_gain(bad);
                }
                let (left, right) = run(&mut main, &[(&level, &level)], block);
                assert_eq!(left, right);
                let most = (to - from).abs() * 0.5 / 480.0 * 1.01;
                assert!((left[0] - from * 0.5).abs() <= most);
                assert!(
                    left.windows(2)
                        .all(|pair| (pair[1] - pair[0]).abs() <= most)
                );
                assert!(left[479..].iter().all(|sample| *sample == to * 0.5));
            }
        }
        // Turned up a lot, it still never passes full level.
        let (mut main, _controls) = MainOutput::new(RATE, 1.995);
        let loud = [0.9; 64];
        let (left, _) = run(&mut main, &[(&loud, &loud)], 64);
        // Miri changes each result of `tanh` at random. See the test of the main output.
        let slack = if cfg!(miri) { f32::EPSILON } else { 0.0 };
        assert!((left[63] - within_full_level(0.9 * 1.995)).abs() <= slack);
        // And turned down, it leaves alone what it would have bent.
        let (mut main, _controls) = MainOutput::new(RATE, 0.5);
        let (left, _) = run(&mut main, &[(&loud, &loud)], 64);
        assert_eq!(left[63], 0.45);
    }

    #[test]
    fn levels_are_measured_after_the_volume_and_before_the_safety_net() {
        let (left, right) = ([-0.5; 64], [0.25; 64]);
        let (mut channel, controls) = Channel::new(RATE, 1.5, 0.0);
        run(&mut channel, &[(&left, &right)], 64);
        let expected = Peak {
            left: 0.75,
            right: 0.375,
        };
        assert_eq!(controls.take_peak(), expected);
        // With a pan, it is what comes out.
        let (mut channel, controls) = Channel::new(RATE, 1.0, 1.0);
        let out = run(&mut channel, &[(&right, &right)], 64);
        let expected = Peak {
            left: 0.0,
            right: out.1[0],
        };
        assert!(out.1[0] > 0.3);
        assert_eq!(controls.take_peak(), expected);
        // A sample that was replaced by silence does not count.
        let (mut channel, controls) = Channel::new(RATE, 1.0, 0.0);
        run(&mut channel, &[(&[f32::INFINITY; 4], &[f32::NAN; 4])], 4);
        assert_eq!(controls.take_peak(), Peak::default());

        let inputs = [(&left[..], &right[..]), (&left[..], &right[..])];
        let (mut main, controls) = MainOutput::new(RATE, 1.5);
        let out = run(&mut main, &inputs, 64);
        assert!(out.0.iter().all(|sample| *sample >= -1.0));
        let expected = Peak {
            left: 1.5,
            right: 0.75,
        };
        assert_eq!(controls.take_peak(), expected);
        assert_eq!(controls.take_peak(), Peak::default());
    }

    #[test]
    fn a_bad_number_on_one_side_never_spoils_the_other_when_panned() {
        // Fewer under Miri, which is very slow. The glide is 480 samples.
        let frames = if cfg!(miri) { 500 } else { 1_000 };
        let good = (noise(frames, 7), noise(frames, 8));
        // Every third sample is bad on one side, and silent there in what it is compared with.
        let with = |side: &[f32], instead: f32| -> Vec<f32> {
            let samples = side.iter().enumerate();
            let samples = samples.map(|(i, sample)| if i % 3 == 0 { instead } else { *sample });
            samples.collect()
        };
        let every_third = frames.div_ceil(3) as u64;
        // The last goes from one end to the other while it plays.
        for (from, to) in [
            (-1.0, -1.0),
            (-0.4, -0.4),
            (0.7, 0.7),
            (1.0, 1.0),
            (-1.0, 1.0),
        ] {
            // Worked out once, because Miri changes each result of `sin` at random.
            let (start, end) = (amounts(0.9, from), amounts(0.9, to));
            let play = |left: &[f32], right: &[f32]| {
                let (mut channel, controls) = Channel::new(RATE, 0.9, to);
                channel.amounts = Glide::new(RATE, start);
                channel.amounts.go_to(end);
                let out = run(&mut channel, &[(left, right)], 64);
                (out, controls.bad_samples())
            };
            for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
                let (expected, none) = play(&with(&good.0, 0.0), &good.1);
                let (left, count) = play(&with(&good.0, bad), &good.1);
                assert!(left == expected, "{bad} on the left, from {from} to {to}");
                // Each is counted once, though it would reach both sides.
                assert_eq!(
                    (count, none),
                    (every_third, 0),
                    "{bad}, from {from} to {to}"
                );
                let (expected, _) = play(&good.0, &with(&good.1, 0.0));
                let (right, count) = play(&good.0, &with(&good.1, bad));
                assert!(right == expected, "{bad} on the right, from {from} to {to}");
                assert_eq!(count, every_third, "{bad}, from {from} to {to}");
            }
        }
    }

    #[test]
    fn a_panned_sound_that_gets_too_loud_for_a_number_is_silent() {
        // Neither side is too large before they are added, but the left is afterwards.
        let left = [f32::MAX, 0.5, f32::MAX];
        let right = [f32::MAX, 0.5, -f32::MAX];
        let (mut channel, controls) = Channel::new(RATE, 1.0, -1.0);
        let out = run(&mut channel, &[(&left, &right)], 3);
        assert_eq!(out.0[0], 0.0);
        // The sides cancel out. Miri changes each result of `sin` at random, so not exactly.
        let slack = if cfg!(miri) { 5e-7 } else { 0.0 };
        assert!((out.0[2] / f32::MAX).abs() <= slack);
        assert!((out.0[1] - 0.5 * 2_f32.sqrt()).abs() < 1e-6);
        assert_eq!(out.1, [0.0; 3]);
        assert_eq!(controls.bad_samples(), 1);
        // One that is silent anyway has nothing to replace.
        let (mut channel, controls) = Channel::new(RATE, 0.0, -1.0);
        run(&mut channel, &[(&[f32::NAN; 3], &right)], 3);
        assert_eq!(controls.bad_samples(), 0);
    }

    #[test]
    fn the_main_output_adds_and_never_passes_full_level() {
        let quiet: Vec<_> = noise(1_000, 4).iter().map(|s| s * 0.39).collect();
        let other: Vec<_> = noise(1_000, 5).iter().map(|s| s * 0.39).collect();
        let inputs = [(&quiet[..], &other[..]), (&other[..], &other[..])];
        let (left, right) = run(&mut MainOutput::new(RATE, 1.0).0, &inputs, 64);
        for i in 0..1_000 {
            assert_eq!(left[i], quiet[i] + other[i]);
            assert_eq!(right[i], other[i] + other[i]);
        }
        // With nothing to add, it is silent.
        let (left, _) = run(&mut MainOutput::new(RATE, 1.0).0, &[], 64);
        assert!(left.iter().all(|sample| *sample == 0.0));

        // Louder always stays louder, up to full level, with no corner at the knee.
        let rising: Vec<_> = (0..40_000).map(|i| i as f32 / 10_000.0).collect();
        let falling: Vec<_> = rising.iter().map(|sample| -sample).collect();
        let (up, down) = run(
            &mut MainOutput::new(RATE, 1.0).0,
            &[(&rising, &falling)],
            256,
        );
        assert_eq!(up[..=8_000], rising[..=8_000]);
        // Miri changes each result of `tanh` at random, by up to four of its smallest steps.
        // After the curve, this is the most that two results can differ by because of that.
        let slack = if cfg!(miri) { f32::EPSILON } else { 0.0 };
        assert!(up.windows(2).all(|pair| pair[0] - pair[1] <= slack));
        assert!(up.iter().all(|sample| *sample <= 1.0) && up[39_999] > 0.999);
        assert!((up.iter().zip(&down)).all(|(up, down)| (up + down).abs() <= slack));
        let slope = |i: usize| (up[i + 10] - up[i]) / 0.001;
        assert!((slope(7_990) - slope(8_001)).abs() < 0.01);

        let odd = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MAX];
        let (left, _) = run(&mut MainOutput::new(RATE, 1.0).0, &[(&odd, &odd)], 4);
        assert_eq!(left, [0.0, 1.0, -1.0, 1.0]);
    }
}
