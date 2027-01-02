//! Runs one effect in a track's row, and switches it without a click.
//!
//! ```text
//!        ┌─ input fade ─ device ─┐
//! in ────┤                       ├─ output fade ─── out
//!        └─ wait as long as it ──┘
//! ```
//!
//! While an effect is not heard, its input is silent. To be heard, its input first fades in,
//! and then the output fades over to it. To be left out, the same happens in reverse.
//!
//! An effect that delays the sound must not come or go with a jump. So the output can also
//! fade over to the sound as it comes in, without the wait.
//!
//! At the very end, the output can fade over to what the effect changes: the sound that waited,
//! minus the output.

use std::fmt;
use std::hint::black_box;
use std::iter;
use std::mem;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::device::{
    Device, DeviceDescriptor, DeviceEvent, EventBuffer, ParameterId, ProcessConfig, ProcessContext,
    TimedEvent,
};
use crate::meter::{Peak, Piece, Reading, Readings, Tap};
use crate::nodes::check_sample_rate;
use crate::plan::{Node, Stereo, StereoMut};
use crate::scope::Scope;
use crate::song_time::SongTime;
use crate::spsc::{Consumer, Producer, channel};

/// How many changes to controls can wait for the next block.
const MESSAGE_QUEUE: usize = 64;
/// How many notes the device can send on in one call. Nothing receives them yet.
const SENT: usize = 256;
/// How long the input takes to fade, and then the output.
const FADE_SECONDS: f64 = 0.01;
/// How long the fade to what the effect changes takes, and the fade back.
const CHANGE_SECONDS: f64 = 0.02;
/// How long what the effect changes takes to come back after it was too loud, to about a third.
const RECOVER_SECONDS: f64 = 0.2;
/// What the effect changes counts as no louder than this, so that one mad sample does not keep
/// it quiet for long. 40 dB over full level.
const LOUDEST_CHANGE: f32 = 100.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffectState {
    /// Heard.
    On,
    /// Not heard, and given silence, but still running. So its echoes carry on.
    Aside,
    /// Not heard and not running. It starts again from silence.
    Off,
    /// Not heard, and given silence, as `Aside`. The sound goes past with no delay. It is
    /// only settled once everything that waits inside came in after it was asked for.
    Straight,
}

impl EffectState {
    /// The number of a request, with this state in its last two bits.
    fn request(self, number: u64) -> u64 {
        let state = match self {
            Self::On => 0,
            Self::Aside => 1,
            Self::Off => 2,
            Self::Straight => 3,
        };
        number << 2 | state
    }

    fn of(request: u64) -> Self {
        match request & 3 {
            0 => Self::On,
            1 => Self::Aside,
            2 => Self::Off,
            _ => Self::Straight,
        }
    }
}

struct Shared {
    /// The latest request. Every one is different, so an old answer is never taken for an
    /// answer to a new one.
    wanted: AtomicU64,
    /// The latest request that has been carried out.
    reached: AtomicU64,
    /// The latest request about hearing only what the effect changes. Its last bit says whether
    /// to, and the rest is its number, as in `wanted`.
    change: AtomicU64,
    /// The latest of those whose fade has been played.
    change_reached: AtomicU64,
    /// The sound that goes on from here, whether or not the effect is heard.
    level: Tap,
}

/// The effect has not kept up, or is not running. Try again later.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EffectBusy;

impl fmt::Display for EffectBusy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the effect is not keeping up")
    }
}

impl std::error::Error for EffectBusy {}

/// Controls an [`EffectNode`] from another thread.
pub struct EffectControls {
    shared: Arc<Shared>,
    messages: Producer<(ParameterId, f32)>,
    descriptor: Arc<DeviceDescriptor>,
    /// Where the device reports what it does, if it does.
    readings: Option<Arc<Readings>>,
    /// Where the device sends its sound, if it does.
    scope: Option<Arc<Scope>>,
    latency: u32,
}

impl EffectControls {
    /// Fades to this state. Never busy.
    pub fn set_state(&mut self, state: EffectState) {
        // Relaxed: only this changes it.
        let last = self.shared.wanted.load(Ordering::Relaxed);
        if EffectState::of(last) != state {
            let request = state.request((last >> 2).wrapping_add(1));
            // Relaxed: this value stands alone.
            self.shared.wanted.store(request, Ordering::Relaxed);
        }
    }

    /// Asks for the same state again. Use this at `Straight` once the engine plays the effect
    /// in a new place. Until that is settled, the sound that waits inside is not whole: some of
    /// it is from the old place, or missing. So any other state would click.
    pub fn start_afresh(&mut self) {
        // Relaxed: only this changes it, and it stands alone.
        let last = self.shared.wanted.load(Ordering::Relaxed);
        let request = EffectState::of(last).request((last >> 2).wrapping_add(1));
        self.shared.wanted.store(request, Ordering::Relaxed);
    }

    /// Whether the last state asked for has been reached, and its fade has been played.
    pub fn is_settled(&self) -> bool {
        // Relaxed: these values stand alone, and each request has its own number.
        let wanted = self.shared.wanted.load(Ordering::Relaxed);
        self.shared.reached.load(Ordering::Relaxed) == wanted
    }

    /// Whether only what the effect changes is heard: the sound that comes in, held back for as
    /// long as the effect delays it, minus the sound that goes on. It is turned down where it
    /// would pass full level. It is silence while the effect is not heard. Never busy.
    pub fn hear_change(&mut self, on: bool) {
        // Relaxed: only this changes it, and it stands alone.
        let last = self.shared.change.load(Ordering::Relaxed);
        if (last & 1 == 1) != on {
            let request = (last >> 1).wrapping_add(1) << 1 | u64::from(on);
            self.shared.change.store(request, Ordering::Relaxed);
        }
    }

    /// Whether the fade that [`hear_change`](Self::hear_change) asked for last has been played.
    pub fn is_change_settled(&self) -> bool {
        // Relaxed: these values stand alone, and each request has its own number.
        let wanted = self.shared.change.load(Ordering::Relaxed);
        self.shared.change_reached.load(Ordering::Relaxed) == wanted
    }

    /// Takes effect at the start of the next block, limited to what the parameter
    /// allows. This ignores a parameter that the device does not have, and a value
    /// that is not a number.
    pub fn set_parameter(&mut self, id: ParameterId, value: f32) -> Result<(), EffectBusy> {
        let mut parameters = self.descriptor.parameters.iter();
        let parameter = parameters.find(|parameter| parameter.id == id);
        match parameter.and_then(|parameter| parameter.limit(value)) {
            Some(value) => self.messages.push((id, value)).map_err(|_| EffectBusy),
            None => Ok(()),
        }
    }

    /// Whether to measure the sound after the effect, for [`take_peak`](Self::take_peak), and
    /// what the device does, for [`take_reading`](Self::take_reading). Never busy.
    pub fn watch(&self, on: bool) {
        self.shared.level.watch(on);
        if let Some(readings) = &self.readings {
            readings.watch(on);
        }
    }

    /// The highest level after the effect since the last call, while watched. When the effect
    /// is not heard, this is the sound that goes past it. Never busy.
    pub fn take_peak(&self) -> Peak {
        self.shared.level.take()
    }

    /// What the device heard and did since the last call, while watched. `None` if it never
    /// says. Nothing while it is off, because it does not run then. Never busy.
    pub fn take_reading(&self) -> Option<Reading> {
        self.readings.as_ref().map(|readings| readings.take())
    }

    /// Where the device sends its sound for a picture. `None` if it never does. Nothing comes
    /// while it is off, because it does not run then.
    pub fn scope(&self) -> Option<&Arc<Scope>> {
        self.scope.as_ref()
    }

    /// The pieces that the device started since the last call, while watched. None if it never
    /// plays any. Never busy.
    pub fn take_pieces(&self) -> Vec<Piece> {
        let readings = self.readings.as_ref();
        readings.map_or_else(Vec::new, |readings| readings.take_pieces())
    }

    /// The device's description, for drawing its controls.
    pub fn descriptor(&self) -> &DeviceDescriptor {
        &self.descriptor
    }

    /// How late the device's sound comes out. It never changes.
    pub fn latency_samples(&self) -> u32 {
        self.latency
    }
}

/// How much of the input the device gets, and how much of the device is heard.
#[derive(Clone, Copy)]
struct Fade {
    /// These count samples, from 0 up to `length`.
    input: usize,
    output: usize,
    /// How much of the sound goes past with no delay. It is 0 unless the other two are, and
    /// always if there is no delay.
    straight: usize,
    length: usize,
    /// How long the device has had all of its input, up to `latency`. Its sound only
    /// matches the sound that goes past it once that has come out.
    full: usize,
    latency: usize,
}

impl Fade {
    fn new(length: usize, latency: usize, state: EffectState) -> Self {
        let on = state == EffectState::On;
        Self {
            input: if on { length } else { 0 },
            output: if on { length } else { 0 },
            straight: if state == EffectState::Straight && latency > 0 {
                length
            } else {
                0
            },
            length,
            full: if on { latency } else { 0 },
            latency,
        }
    }

    /// Whether nothing changes any more.
    fn is_done(&self, state: EffectState) -> bool {
        match state {
            EffectState::On => self.output >= self.length,
            EffectState::Straight if self.latency > 0 => self.straight >= self.length,
            _ => self.input == 0 && self.output == 0 && self.straight == 0,
        }
    }

    /// Moves on by one sample.
    fn step(&mut self, state: EffectState) {
        let straight = state == EffectState::Straight && self.latency > 0;
        if self.straight > 0 && !straight {
            self.straight -= 1;
        } else if state != EffectState::On {
            if self.output > 0 {
                self.output -= 1;
            } else if self.input > 0 {
                self.input -= 1;
                self.full = 0;
            } else if straight && self.straight < self.length {
                self.straight += 1;
            }
        } else if self.input < self.length {
            self.input += 1;
        } else if self.full < self.latency {
            self.full += 1;
        } else if self.output < self.length {
            self.output += 1;
        }
    }

    /// From 0 to 1. The length is never 0.
    fn input(&self) -> f32 {
        self.input as f32 / self.length as f32
    }

    /// Fades from the sound that went past to the sound of the device, or to the sound as it
    /// comes in.
    fn mix(&self, past: f32, device: f32, now: f32) -> f32 {
        let (to, share) = if self.straight > 0 {
            (now, self.straight)
        } else {
            (device, self.output)
        };
        // Exact at both ends, even if the device's sound is not a number.
        if share == 0 {
            past
        } else if share >= self.length {
            to
        } else {
            past + (to - past) * (share as f32 / self.length as f32)
        }
    }
}

/// Fades between the sound that goes on from the effect and what the effect changes.
struct Change {
    /// How much of the change is heard. Counts samples, from 0 up to `length`.
    share: usize,
    length: usize,
    /// How loud the change has been lately, and at least 1. It is turned down by this much.
    loudest: f32,
    /// What is left of `loudest` after each sample.
    kept: f32,
}

impl Change {
    fn new(sample_rate: f64) -> Self {
        Self {
            share: 0,
            length: ((CHANGE_SECONDS * sample_rate).round() as usize).max(1),
            loudest: 1.0,
            kept: (-1.0 / (RECOVER_SECONDS * sample_rate)).exp() as f32,
        }
    }

    /// Whether the sound that goes on stays as it is.
    fn is_out(&self, on: bool) -> bool {
        !on && self.share == 0
    }

    /// Whether nothing fades any more.
    fn is_done(&self, on: bool) -> bool {
        self.share == if on { self.length } else { 0 }
    }

    /// Takes one sample that goes on and the one that it was made from, and gives what is
    /// heard. Real-time safe.
    fn next(&mut self, on: bool, heard: [f32; 2], past: [f32; 2]) -> [f32; 2] {
        if on {
            self.share = (self.share + 1).min(self.length);
        } else {
            self.share = self.share.saturating_sub(1);
        }
        if self.share == 0 {
            self.loudest = 1.0;
            return heard;
        }
        let change = [past[0] - heard[0], past[1] - heard[1]].map(|side| {
            if side.is_finite() {
                side.clamp(-LOUDEST_CHANGE, LOUDEST_CHANGE)
            } else {
                0.0
            }
        });
        let now = change[0].abs().max(change[1].abs());
        self.loudest = (self.loudest * self.kept).max(now).max(1.0);
        let change = change.map(|side| side / self.loudest);
        if self.share >= self.length {
            // Exact, even if the sound that goes on is not a number.
            return change;
        }
        let share = self.share as f32 / self.length as f32;
        [
            heard[0] + (change[0] - heard[0]) * share,
            heard[1] + (change[1] - heard[1]) * share,
        ]
    }
}

/// Holds sound back by a fixed number of samples.
struct Delay {
    sound: Vec<[f32; 2]>,
    /// The oldest sample, which the next one replaces.
    next: usize,
}

impl Delay {
    fn new(samples: usize) -> Self {
        let mut sound = vec![[0.0; 2]; samples];
        // The system only finds the memory when it is first written to, which can be slow.
        // So write to it here. `black_box` stops the compiler from leaving this out.
        black_box(sound.as_mut_slice()).fill([0.0; 2]);
        Self { sound, next: 0 }
    }

    /// Takes in one sample, and gives the one that is due. Real-time safe.
    fn swap(&mut self, sample: [f32; 2]) -> [f32; 2] {
        let Some(place) = self.sound.get_mut(self.next) else {
            // There is no delay.
            return sample;
        };
        let due = mem::replace(place, sample);
        self.next += 1;
        if self.next >= self.sound.len() {
            self.next = 0;
        }
        due
    }
}

/// Runs one effect in a track's row. It reads one node.
///
/// **Never drop this on the audio thread**, because that frees memory.
pub struct EffectNode {
    device: Box<dyn Device>,
    time: Arc<SongTime>,
    shared: Arc<Shared>,
    messages: Consumer<(ParameterId, f32)>,
    /// Changes to controls, for the start of the block.
    events: EventBuffer,
    sent: EventBuffer,
    fade: Fade,
    change: Change,
    /// Whether the device has played anything since it was last silent.
    running: bool,
    past: Delay,
    /// The last request that was seen, and how many samples have come in since, up to the
    /// delay.
    request: u64,
    since: usize,
    /// What the device gets while its input fades. Each side has room for the longest block.
    input: [Vec<f32>; 2],
}

impl EffectNode {
    /// Prepares the device. It begins in this state, with no fade. The sample rate is in
    /// hertz. Never ask the node for more than `max_frames` samples at once.
    ///
    /// In the graph, it must run after the player that writes this time.
    ///
    /// # Panics
    ///
    /// Panics unless the sample rate is a positive number.
    // A node without controls could never change.
    #[allow(clippy::new_ret_no_self)]
    pub fn new(
        sample_rate: f64,
        max_frames: usize,
        mut device: Box<dyn Device>,
        time: Arc<SongTime>,
        state: EffectState,
    ) -> (EffectNode, EffectControls) {
        check_sample_rate(sample_rate);
        device.prepare(&ProcessConfig {
            sample_rate,
            max_frames,
        });
        let request = state.request(0);
        let shared = Arc::new(Shared {
            wanted: AtomicU64::new(request),
            reached: AtomicU64::new(request),
            change: AtomicU64::new(0),
            change_reached: AtomicU64::new(0),
            level: Tap::default(),
        });
        let (messages_in, messages_out) = channel(MESSAGE_QUEUE);
        let controls = EffectControls {
            shared: Arc::clone(&shared),
            messages: messages_in,
            descriptor: device.descriptor(),
            readings: device.readings(),
            scope: device.scope(),
            latency: device.latency_samples(),
        };
        let latency = controls.latency as usize;
        let length = ((FADE_SECONDS * sample_rate).round() as usize).max(1);
        let node = EffectNode {
            device,
            time,
            shared,
            messages: messages_out,
            events: EventBuffer::new(MESSAGE_QUEUE),
            sent: EventBuffer::new(SENT),
            fade: Fade::new(length, latency, state),
            change: Change::new(sample_rate),
            running: state != EffectState::Off,
            past: Delay::new(latency),
            request,
            since: latency,
            input: [vec![0.0; max_frames], vec![0.0; max_frames]],
        };
        (node, controls)
    }

    /// Takes the changes to controls that are waiting. The queue holds no more than the list.
    fn read_messages(&mut self) {
        self.events.clear();
        for _ in 0..MESSAGE_QUEUE {
            let Some((id, value)) = self.messages.pop() else {
                return;
            };
            let event = DeviceEvent::SetParameter { id, value };
            // There is room, because the list was empty.
            let _ = self.events.push(TimedEvent { frame: 0, event });
        }
    }

    /// Runs the device, once for each part of the block. `input` and `output` have the same
    /// length, which may be 0.
    fn run(&mut self, input: Stereo<'_>, mut output: StereoMut<'_>) {
        let frames = output.len();
        let mut parts = self.time.parts().peekable();
        let mut done = 0;
        let mut events = self.events.events();
        while let Some((_, transport)) = parts.next() {
            // The last part lasts until the end.
            let end = parts.peek().map_or(frames, |(frame, _)| *frame);
            let end = end.clamp(done, frames);
            // A part that is over at once would only repeat work, but events must arrive.
            if end == done && events.is_empty() {
                continue;
            }
            let input = Stereo {
                left: input.left.get(done..end).unwrap_or(&[]),
                right: input.right.get(done..end).unwrap_or(&[]),
            };
            self.sent.clear();
            self.device.process(ProcessContext {
                inputs: &[input],
                output: output.take(end - done),
                events,
                sent: &mut self.sent,
                transport,
            });
            events = &[];
            done = end;
        }
    }
}

impl Node for EffectNode {
    fn process(&mut self, inputs: &[Stereo<'_>], output: StereoMut<'_>) {
        // Relaxed: this value stands alone.
        let request = self.shared.wanted.load(Ordering::Relaxed);
        let state = EffectState::of(request);
        let on = state == EffectState::On;
        // Relaxed: this value stands alone.
        let change_request = self.shared.change.load(Ordering::Relaxed);
        let change = change_request & 1 == 1;
        if request != self.request {
            self.request = request;
            self.since = 0;
        }
        self.read_messages();
        self.running |= state != EffectState::Off;

        let StereoMut { left, right } = output;
        // Blocks are never longer than the limit. If one were, the rest would be silent.
        let limit = self.input[0].len();
        let frames = left.len().min(right.len()).min(limit);
        let (left, left_rest) = left.split_at_mut(frames);
        let (right, right_rest) = right.split_at_mut(frames);
        left_rest.fill(0.0);
        right_rest.fill(0.0);
        let silence = Stereo {
            left: &[],
            right: &[],
        };
        let input = inputs.first().copied().unwrap_or(silence);
        let samples = || {
            // Missing sound is silence.
            let left = input.left.iter().copied().chain(iter::repeat(0.0));
            let right = input.right.iter().copied().chain(iter::repeat(0.0));
            left.zip(right).map(|(left, right)| [left, right])
        };

        if self.running {
            let whole = input.left.len() >= frames && input.right.len() >= frames;
            let output = StereoMut {
                left: &mut *left,
                right: &mut *right,
            };
            if on && whole && self.fade.is_done(state) {
                // The device can read the input where it is.
                self.run(input, output);
            } else {
                let mut fade = self.fade;
                let [to_left, to_right] = &mut self.input;
                for ((to_left, to_right), sample) in
                    to_left.iter_mut().zip(to_right).zip(samples()).take(frames)
                {
                    fade.step(state);
                    let level = fade.input();
                    // Silence even if what comes in is not a number.
                    [*to_left, *to_right] = if fade.input == 0 {
                        [0.0; 2]
                    } else {
                        sample.map(|side| side * level)
                    };
                }
                // `run` needs all of `self`. This swaps in empty lists, which need no memory.
                let input = mem::take(&mut self.input);
                let faded = Stereo {
                    left: input[0].get(..frames).unwrap_or(&[]),
                    right: input[1].get(..frames).unwrap_or(&[]),
                };
                self.run(faded, output);
                self.input = input;
            }
        } else if !self.events.events().is_empty() {
            // It is not running, but its controls must be right when it does.
            let nothing = StereoMut {
                left: &mut [],
                right: &mut [],
            };
            self.run(silence, nothing);
        }

        let plain = self.change.is_out(change);
        if !(on && self.fade.is_done(state) && self.past.sound.is_empty() && plain) {
            for ((left, right), sample) in left.iter_mut().zip(&mut *right).zip(samples()) {
                self.fade.step(state);
                let past = self.past.swap(sample);
                let heard = [
                    self.fade.mix(past[0], *left, sample[0]),
                    self.fade.mix(past[1], *right, sample[1]),
                ];
                // The effect changes nothing of a sound that goes past with no delay.
                let from = if self.fade.straight > 0 { heard } else { past };
                [*left, *right] = if plain {
                    heard
                } else {
                    self.change.next(change, heard, from)
                };
            }
        }
        if self.change.is_done(change) {
            // Relaxed: this value stands alone.
            let reached = &self.shared.change_reached;
            reached.store(change_request, Ordering::Relaxed);
        }
        self.shared.level.note(left, right);
        self.since = self.since.saturating_add(frames).min(self.fade.latency);
        let whole = state != EffectState::Straight || self.since >= self.fade.latency;
        if self.fade.is_done(state) && whole {
            if state == EffectState::Off && self.running {
                self.device.reset();
                self.running = false;
            }
            // Relaxed: this value stands alone.
            self.shared.reached.store(request, Ordering::Relaxed);
        }
    }

    fn silence(&mut self) {
        // Its fades go on, because they are about where the sound goes.
        self.device.reset();
        self.past.sound.fill([0.0; 2]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::{Curve, DeviceKind, ParameterDescriptor, ParameterKind, Tail};
    use crate::engine::tests::heap_calls;

    const RATE: f64 = 48_000.0;
    /// How many samples each half of a change takes.
    const FADE: usize = 480;
    const MAX_FRAMES: usize = 1_000;
    const LEVEL: ParameterId = ParameterId(7);

    /// Plays its input some samples late, and adds a quieter copy of what it played then. The
    /// control changes how loud all of it is.
    struct Test {
        late: Delay,
        latency: u32,
        /// How much of what comes out goes in again.
        again: f32,
        level: f32,
        runs: Arc<AtomicU64>,
    }

    impl Test {
        /// Changes nothing, but may be late.
        fn wire(latency: u32) -> Self {
            Self {
                late: Delay::new(latency as usize),
                latency,
                again: 0.0,
                level: 1.0,
                runs: Arc::default(),
            }
        }

        fn echo() -> Self {
            Self {
                again: 0.9,
                latency: 0,
                ..Self::wire(2_000)
            }
        }
    }

    impl Device for Test {
        fn descriptor(&self) -> Arc<DeviceDescriptor> {
            let kind = ParameterKind::Number {
                unit: "".into(),
                min: -2.0,
                max: 2.0,
                default: 1.0,
                curve: Curve::Linear,
                smoothing_ms: 0.0,
            };
            Arc::new(DeviceDescriptor {
                id: "test".into(),
                name: "Test".into(),
                kind: DeviceKind::Effect,
                parameters: vec![ParameterDescriptor {
                    id: LEVEL,
                    name: "Level".into(),
                    group: "".into(),
                    main: true,
                    help: None,
                    kind,
                }],
            })
        }

        fn prepare(&mut self, _: &ProcessConfig) {}

        fn process(&mut self, context: ProcessContext<'_>) {
            self.runs.fetch_add(1, Ordering::Relaxed);
            for event in context.events {
                if let DeviceEvent::SetParameter { value, .. } = event.event {
                    self.level = value;
                }
            }
            let [input] = context.inputs else {
                panic!("an effect has one input");
            };
            let StereoMut { left, right } = context.output;
            assert_eq!(left.len(), input.left.len());
            for (i, (left, right)) in left.iter_mut().zip(right).enumerate() {
                let sample = [input.left[i], input.right[i]];
                let out = if self.again > 0.0 {
                    let [l, r] = self.late.sound[self.late.next];
                    let out = [sample[0] + l * self.again, sample[1] + r * self.again];
                    self.late.swap(out);
                    out
                } else {
                    self.late.swap(sample)
                };
                [*left, *right] = out.map(|side| side * self.level);
            }
        }

        fn reset(&mut self) {
            self.late.sound.fill([0.0; 2]);
        }

        fn latency_samples(&self) -> u32 {
            self.latency
        }

        fn tail(&self) -> Tail {
            Tail::Infinite
        }
    }

    fn node(device: Test, state: EffectState) -> (EffectNode, EffectControls) {
        let time = Arc::new(SongTime::new());
        EffectNode::new(RATE, MAX_FRAMES, Box::new(device), time, state)
    }

    /// Plays one block, and checks that it never uses the heap. The right side is the left
    /// one upside down.
    fn play(node: &mut EffectNode, input: &[f32]) -> Vec<f32> {
        let below: Vec<_> = input.iter().map(|sample| -sample).collect();
        // Old samples, to show that all of them are replaced.
        let (mut left, mut right) = (vec![9.0; input.len()], vec![9.0; input.len()]);
        let calls = heap_calls(|| {
            let input = Stereo {
                left: input,
                right: &below,
            };
            let output = StereoMut {
                left: &mut left,
                right: &mut right,
            };
            node.process(&[input], output);
        });
        assert_eq!(calls, 0);
        let same = |(left, right): (&f32, &f32)| *left == -right || left.is_nan() && right.is_nan();
        assert!(left.iter().zip(&right).all(same));
        left
    }

    struct Random(u64);

    impl Random {
        fn below(&mut self, limit: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % limit
        }

        fn state(&mut self) -> EffectState {
            [EffectState::On, EffectState::Aside, EffectState::Off][self.below(3) as usize]
        }

        fn any_state(&mut self) -> EffectState {
            match self.below(4) {
                0 => EffectState::Straight,
                _ => self.state(),
            }
        }
    }

    #[test]
    fn sound_is_late_in_every_state_but_straight() {
        let mut random = Random(0x9E37_79B9_7F4A_7C15);
        for latency in [0, 100] {
            let (mut node, mut controls) = node(Test::wire(latency), EffectState::Straight);
            assert_eq!(controls.latency_samples(), latency);
            let mut state = EffectState::Straight;
            for _ in 0..if cfg!(miri) { 2 } else { 200 } {
                let sound: Vec<_> = (0..MAX_FRAMES)
                    .map(|_| random.below(2_001) as f32 / 1_000.0 - 1.0)
                    .collect();
                let output = play(&mut node, &sound);
                let late = match state {
                    EffectState::Straight => 0,
                    _ => latency as usize,
                };
                assert!(output[late..] == sound[..MAX_FRAMES - late], "{state:?}");
                state = random.any_state();
                controls.set_state(state);
                // The longest way has three fades, and the device's delay.
                for _ in 0..2 {
                    play(&mut node, &sound);
                }
                assert!(controls.is_settled());
            }
        }
    }

    #[test]
    fn it_can_start_afresh_in_a_new_place() {
        let latency = 1_500;
        let (mut node, mut controls) = node(Test::wire(latency), EffectState::Straight);
        // The sound in the old place, and then in the new one.
        play(&mut node, &[-1.0; 700]);
        assert!(controls.is_settled());
        controls.start_afresh();
        for _ in 0..3 {
            assert!(!controls.is_settled());
            assert_eq!(play(&mut node, &[1.0; 500]), [1.0; 500]);
        }
        assert!(controls.is_settled());
        // Nothing of the old place is left, so the sound is steady.
        controls.set_state(EffectState::On);
        for _ in 0..10 {
            assert_eq!(play(&mut node, &[1.0; 500]), [1.0; 500]);
        }
        assert!(controls.is_settled());
    }

    #[test]
    fn no_change_of_state_clicks_when_the_effect_is_late() {
        // The sine moves by at most this from one sample to the next. A fade also moves the
        // sound between two that are at most 2 apart, spread evenly over its samples. Only
        // one fade is heard at a time. While the device's input fades, nobody hears it. A
        // little is added for rounding.
        let sine = std::f64::consts::TAU * 100.0 / RATE;
        let limit = ((sine + 2.0 / FADE as f64) * 1.001) as f32;
        let mut random = Random(0x2545_F491_4F6C_DD1D);
        // Half a turn late, so that the two sounds are as far apart as they can be.
        for latency in [100, 240] {
            let (mut node, mut controls) = node(Test::wire(latency), EffectState::Straight);
            let (mut time, mut last, mut largest) = (0, 0.0_f32, 0.0_f32);
            for _ in 0..if cfg!(miri) { 10 } else { 5_000 } {
                if random.below(3) == 0 {
                    controls.set_state(random.any_state());
                }
                let frames = random.below(MAX_FRAMES as u64 + 1) as usize;
                let sound: Vec<_> = (time..time + frames)
                    .map(|i| (i as f64 * sine).sin() as f32)
                    .collect();
                time += frames;
                for sample in play(&mut node, &sound) {
                    largest = largest.max((sample - last).abs());
                    last = sample;
                }
            }
            assert!(largest <= limit, "{largest} is over {limit}");
        }
    }

    #[test]
    fn switching_an_effect_that_changes_nothing_is_never_heard() {
        let mut random = Random(0x9E37_79B9_7F4A_7C15);
        // Miri is slow, so it plays fewer blocks. `scripts/check.sh` plays all 1,000.
        let blocks = if cfg!(miri) { 28 } else { 1_000 };
        for latency in [0, 1, 100, 700] {
            for state in [EffectState::On, EffectState::Aside, EffectState::Off] {
                let (mut node, mut controls) = node(Test::wire(latency), state);
                let mut input = Vec::new();
                let mut output = Vec::new();
                for _ in 0..blocks {
                    if random.below(3) == 0 {
                        controls.set_state(random.state());
                    }
                    let frames = if cfg!(miri) {
                        // So few blocks would seldom be empty or as long as they can be.
                        [0, 1, 100, MAX_FRAMES][random.below(4) as usize]
                    } else {
                        random.below(MAX_FRAMES as u64 + 1) as usize
                    };
                    let sound: Vec<_> = (0..frames)
                        .map(|_| random.below(2_001) as f32 / 1_000.0 - 1.0)
                        .collect();
                    output.extend(play(&mut node, &sound));
                    input.extend(sound);
                }
                let latency = latency as usize;
                assert!(output[..latency].iter().all(|sample| *sample == 0.0));
                for (i, (out, right)) in output[latency..].iter().zip(&input).enumerate() {
                    assert!((out - right).abs() <= 1e-6, "sample {i}, {latency} late");
                }
            }
        }
    }

    #[test]
    fn a_change_fades_in_two_halves_and_says_when_it_is_done() {
        let input = [1.0; 1];
        // Upside down, so that the change is as large as it can be.
        let (mut node, mut controls) = node(Test::wire(0), EffectState::Off);
        controls.set_parameter(LEVEL, -1.0).unwrap();
        assert!(controls.is_settled());
        for (state, from, to) in [
            (EffectState::On, 1.0, -1.0),
            (EffectState::Aside, -1.0, 1.0),
            (EffectState::On, 1.0, -1.0),
            (EffectState::Off, -1.0, 1.0),
        ] {
            controls.set_state(state);
            assert!(!controls.is_settled());
            let mut last = from;
            for sample in 1..=2 * FADE {
                assert!(!controls.is_settled(), "{state:?} at {sample}");
                let now = play(&mut node, &input)[0];
                assert!((now - last).abs() <= 2.0 / FADE as f32 * 1.01);
                last = now;
                // Only one of the halves is heard.
                let half = sample == FADE;
                if half {
                    assert_eq!(now, if state == EffectState::On { from } else { to });
                }
            }
            assert_eq!(last, to);
            assert!(controls.is_settled());
        }
        // The same state again is nothing new.
        controls.set_state(EffectState::Off);
        assert!(controls.is_settled());
        // A new request is not mixed up with an old one, even for the same state.
        controls.set_state(EffectState::On);
        controls.set_state(EffectState::Off);
        assert!(!controls.is_settled());
        play(&mut node, &input);
        assert!(controls.is_settled());
    }

    #[test]
    fn changing_a_state_during_a_fade_never_jumps() {
        let mut random = Random(0x2545_F491_4F6C_DD1D);
        let (mut node, mut controls) = node(Test::wire(0), EffectState::On);
        controls.set_parameter(LEVEL, -1.0).unwrap();
        let mut last = -1.0;
        // Miri is slow, so it makes fewer changes. `scripts/check.sh` makes all 5,000.
        let changes = if cfg!(miri) { 100 } else { 5_000 };
        for _ in 0..changes {
            controls.set_state(random.state());
            let block = vec![1.0; random.below(300) as usize];
            for sample in play(&mut node, &block) {
                assert!((sample - last).abs() <= 2.0 / FADE as f32 * 1.01);
                last = sample;
            }
        }
    }

    #[test]
    fn echoes_carry_on_when_set_aside_but_not_when_off() {
        for (state, kept) in [
            (EffectState::Aside, true),
            (EffectState::Straight, true),
            (EffectState::Off, false),
        ] {
            let (mut node, mut controls) = node(Test::echo(), EffectState::On);
            play(&mut node, &[1.0; 1_000]);
            controls.set_state(state);
            for _ in 0..4 {
                play(&mut node, &[0.0; 1_000]);
            }
            assert!(controls.is_settled());
            // Nothing is heard meanwhile.
            assert!(play(&mut node, &[0.0; 1_000]).iter().all(|s| *s == 0.0));
            controls.set_state(EffectState::On);
            let mut loudest = 0.0_f32;
            for _ in 0..4 {
                let sound = play(&mut node, &[0.0; 1_000]);
                loudest = sound.iter().fold(loudest, |peak, s| peak.max(s.abs()));
            }
            assert_eq!(loudest > 0.5, kept, "{state:?}: {loudest}");
            assert_eq!(loudest == 0.0, !kept);
        }
    }

    #[test]
    fn an_effect_that_is_off_does_not_run_but_follows_its_controls() {
        let device = Test::wire(0);
        let runs = Arc::clone(&device.runs);
        let runs = || runs.load(Ordering::Relaxed);
        let (mut node, mut controls) = node(device, EffectState::Off);
        assert_eq!(play(&mut node, &[0.5; 64]), [0.5; 64]);
        assert_eq!(runs(), 0);
        // Too much is limited. A control that it does not have is ignored, and so is a
        // value that is not a number.
        controls.set_parameter(LEVEL, 99.0).unwrap();
        controls.set_parameter(LEVEL, f32::NAN).unwrap();
        controls.set_parameter(ParameterId(1), 0.0).unwrap();
        assert_eq!(play(&mut node, &[0.5; 64]), [0.5; 64]);
        assert_eq!(runs(), 1);
        controls.set_state(EffectState::On);
        play(&mut node, &[0.5; 2 * FADE]);
        assert_eq!(play(&mut node, &[0.5; 64]), [1.0; 64]);

        while controls.set_parameter(LEVEL, 1.0).is_ok() {}
        assert_eq!(controls.set_parameter(LEVEL, 0.5), Err(EffectBusy));
        assert_eq!(play(&mut node, &[0.5; 64]), [0.5; 64]);
        controls.set_parameter(LEVEL, 0.5).unwrap();
        assert_eq!(play(&mut node, &[0.5; 64]), [0.25; 64]);
    }

    #[test]
    fn a_broken_device_is_not_heard_once_it_is_left_out() {
        for state in [EffectState::Aside, EffectState::Off] {
            let mut device = Test::wire(0);
            device.level = f32::NAN;
            let (mut node, mut controls) = node(device, EffectState::On);
            assert!(play(&mut node, &[0.5; 64])[63].is_nan());
            controls.set_state(state);
            play(&mut node, &[0.5; 2 * FADE]);
            assert_eq!(play(&mut node, &[0.5; 64]), [0.5; 64]);
        }
    }

    #[test]
    fn it_copes_without_an_input_and_with_a_block_that_is_too_long() {
        for state in [EffectState::On, EffectState::Aside, EffectState::Off] {
            let (mut node, _controls) = node(Test::wire(0), state);
            let (mut left, mut right) = ([9.0; MAX_FRAMES + 5], [9.0; MAX_FRAMES + 5]);
            let output = StereoMut {
                left: &mut left,
                right: &mut right,
            };
            assert_eq!(heap_calls(|| node.process(&[], output)), 0);
            assert!(left.iter().chain(&right).all(|sample| *sample == 0.0));
        }
    }

    /// Plays the two sides, and checks that this never uses the heap.
    fn play_sides(node: &mut EffectNode, input: [&[f32]; 2]) -> [Vec<f32>; 2] {
        let mut out = input.map(|side| vec![9.0; side.len()]);
        let [left, right] = &mut out;
        let calls = heap_calls(|| {
            let [from_left, from_right] = input;
            let input = Stereo {
                left: from_left,
                right: from_right,
            };
            node.process(&[input], StereoMut { left, right });
        });
        assert_eq!(calls, 0);
        out
    }

    #[test]
    fn an_effect_that_changes_nothing_has_a_silent_change() {
        let mut random = Random(0x9E37_79B9_7F4A_7C15);
        for latency in [0, 1, 100, 700] {
            let (mut node, mut controls) = node(Test::wire(latency), EffectState::On);
            controls.hear_change(true);
            for block in 0..if cfg!(miri) { 4 } else { 50 } {
                let sound: Vec<_> = (0..MAX_FRAMES)
                    .map(|_| random.below(2_001) as f32 / 1_000.0 - 1.0)
                    .collect();
                let out = play(&mut node, &sound);
                // The fade of 20 ms is 960 samples.
                let after = if block == 0 { 2 * FADE } else { 0 };
                assert!(out[after..].iter().all(|s| *s == 0.0), "{latency}");
            }
            // Everything is back after another 20 ms.
            controls.hear_change(false);
            play(&mut node, &[0.5; MAX_FRAMES]);
            play(&mut node, &[0.5; MAX_FRAMES]);
            assert_eq!(play(&mut node, &[0.5; 64]), [0.5; 64]);
        }
    }

    #[test]
    fn the_change_is_what_comes_in_minus_what_goes_on() {
        for latency in [0, 300] {
            let (mut node, mut controls) = node(Test::wire(latency), EffectState::On);
            controls.hear_change(true);
            let play = |node: &mut EffectNode| {
                (0..3).for_each(|_| drop(play(node, &[0.8; MAX_FRAMES])));
                play(node, &[0.8; 64])
            };
            for (level, change) in [(0.25, 0.6), (1.0, 0.0), (1.5, -0.4), (0.0, 0.8)] {
                // It follows the control.
                controls.set_parameter(LEVEL, level).unwrap();
                let out = play(&mut node);
                assert!(out.iter().all(|s| (s - change).abs() < 1e-6), "{level}");
            }
        }
    }

    #[test]
    fn the_change_fades_in_and_out_over_20_ms() {
        // Half of it goes, so the change is the other half upside down on one side.
        let (mut node, mut controls) = node(Test::wire(0), EffectState::On);
        controls.set_parameter(LEVEL, 2.0).unwrap();
        play(&mut node, &[0.5; 64]);
        // From 1 to -0.5 and back.
        for (on, from, to) in [(true, 1.0, -0.5), (false, -0.5, 1.0)] {
            controls.hear_change(on);
            let (mut last, mut out) = (from, Vec::new());
            for _ in 0..3 {
                assert!(!controls.is_change_settled());
                out.extend(play(&mut node, &[0.5; 400]));
            }
            assert!(controls.is_change_settled());
            for (i, now) in out.iter().enumerate() {
                assert!((now - last).abs() <= 1.5 / 960.0 * 1.01, "{on} at {i}");
                last = *now;
                assert_eq!(*now == to, i >= 959, "{on} at {i}: {now}");
            }
        }
    }

    #[test]
    fn the_change_is_never_louder_than_full_level() {
        // Upside down and twice as loud, so the change is three times the input.
        let mut random = Random(0x2545_F491_4F6C_DD1D);
        let (mut node, mut controls) = node(Test::wire(0), EffectState::On);
        controls.set_parameter(LEVEL, -2.0).unwrap();
        controls.hear_change(true);
        play(&mut node, &[0.0; MAX_FRAMES]);
        let mut loudest = 0.0_f32;
        for _ in 0..if cfg!(miri) { 2 } else { 100 } {
            let sides = [0, 1].map(|_| {
                let sound = (0..500).map(|_| random.below(8_001) as f32 / 1_000.0 - 4.0);
                sound.collect::<Vec<_>>()
            });
            let out = play_sides(&mut node, [&sides[0], &sides[1]]);
            for side in &out {
                loudest = side.iter().fold(loudest, |peak, s| peak.max(s.abs()));
            }
        }
        assert!(loudest > 0.9 && loudest <= 1.0, "{loudest}");
        // Both sides are turned down together, so the sound stays where it is.
        let [left, right] = play_sides(&mut node, [&[1.0; 64], &[0.25; 64]]);
        assert!(
            left.iter()
                .zip(&right)
                .all(|(l, r)| (l / r - 4.0).abs() < 1e-4)
        );
        // A quiet change is as loud as it is, once the loud one is forgotten.
        for _ in 0..if cfg!(miri) { 30 } else { 100 } {
            play(&mut node, &[0.1; MAX_FRAMES]);
        }
        let out = play(&mut node, &[0.1; 64]);
        assert!(out.iter().all(|s| (s - 0.3).abs() < 1e-6), "{}", out[0]);
    }

    #[test]
    fn a_broken_sound_has_a_silent_change() {
        for bad in [f32::NAN, f32::INFINITY, f32::MAX] {
            let (mut node, mut controls) = node(Test::wire(0), EffectState::On);
            controls.hear_change(true);
            play(&mut node, &[0.5; MAX_FRAMES]);
            controls.set_parameter(LEVEL, -1.0).unwrap();
            let [left, right] = play_sides(&mut node, [&[bad; 64], &[bad; 64]]);
            assert!(left.iter().chain(&right).all(|s| *s == 0.0), "{bad}");
        }
    }

    /// Nobody hears the effect then, so it changes nothing.
    #[test]
    fn the_change_of_an_effect_that_is_not_heard_is_silent() {
        let mut random = Random(0x9E37_79B9_7F4A_7C15);
        for latency in [0, 100] {
            let (mut node, mut controls) = node(Test::wire(latency), EffectState::On);
            controls.set_parameter(LEVEL, -1.0).unwrap();
            controls.hear_change(true);
            for state in [EffectState::Aside, EffectState::Straight, EffectState::Off] {
                controls.set_state(EffectState::On);
                (0..4).for_each(|_| drop(play(&mut node, &[0.5; MAX_FRAMES])));
                assert_eq!(play(&mut node, &[0.5; 4]), [1.0; 4]);
                controls.set_state(state);
                let mut last = 1.0_f32;
                for _ in 0..if cfg!(miri) { 4 } else { 20 } {
                    for now in play(&mut node, &[0.5; MAX_FRAMES]) {
                        assert!((now - last).abs() <= 2.0 / FADE as f32, "{state:?}");
                        last = now;
                    }
                }
                let sound: Vec<_> = (0..64).map(|_| random.below(100) as f32 / 100.0).collect();
                let out = play(&mut node, &sound);
                assert!(out.iter().all(|s| *s == 0.0), "{state:?}");
            }
        }
    }
}
