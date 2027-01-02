//! Audio output: the interface every system implements, and the parts that
//! need no sound card.
//!
//! The system calls our code from a high-priority thread each time it needs a
//! block of samples. Code marked "real-time safe" may run on that thread: it
//! never allocates, frees, locks, does I/O or panics.

use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(target_os = "macos")]
pub use crate::macos::audio::CoreAudioOutput as SystemOutput;
#[cfg(not(target_os = "macos"))]
pub use UnsupportedOutput as SystemOutput;

use crate::outputs::OutputId;

/// Fills the left and right blocks, which have the same length, and any further outputs. It
/// runs on the audio thread, so it must be real-time safe.
pub type RenderFn = Box<dyn FnMut(&mut [f32], &mut [f32], Extra<'_>) + Send>;

/// What else a [`RenderFn`] is given for each block.
pub struct Extra<'a> {
    /// When the first sample will reach the device, in nanoseconds on the clock that
    /// [`crate::clock`] uses.
    pub time: u64,
    /// Room for the device's further pairs of outputs, one after another: the left of the
    /// first, its right, the left of the second, and so on. Each side is as long as the
    /// block. It is silent at first, and empty if the device has no more than two channels.
    pub more: &'a mut [f32],
}

/// How many pairs of outputs can be used after the first. Any others stay silent.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) const MORE_PAIRS: usize = 31;

/// What a [`RenderFn`] holds.
type Render<'a> = dyn FnMut(&mut [f32], &mut [f32], Extra<'_>) + 'a;

/// How a stream runs, or how the caller would like it to run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamConfig {
    /// Samples per second.
    pub sample_rate: u32,
    /// The most samples `render` is asked for at once.
    pub buffer_frames: u32,
}

impl StreamConfig {
    /// How long one block lasts, which is the time available to render it.
    pub fn block_nanos(&self) -> u64 {
        frames_to_nanos(self.buffer_frames.into(), self.sample_rate)
    }
}

/// Counts since the stream last started. They carry on across device changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StreamStats {
    /// Times the system asked for a block.
    pub callbacks: u64,
    /// Times the device itself reported missing its deadline.
    pub overloads: u64,
    /// Callbacks that finished after the device needed their block.
    pub late_callbacks: u64,
    /// Samples the device moved past without asking for them, because a callback
    /// came too late or not at all. Each one was a gap in the sound. This can
    /// happen without a late callback, because a callback that starts late may
    /// be given a new deadline. A stall that ends in a restart is not counted
    /// here, only reported as [`AudioEvent::Stalled`].
    pub skipped_samples: u64,
    /// The longest time spent in one callback, in microseconds, rounded up.
    pub worst_us: u32,
}

/// A change made to a device's sample rate, in samples per second. The device
/// gets its old rate back when the stream leaves it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RateChange {
    pub from: u32,
    pub to: u32,
}

/// Something that happened to a running stream which the caller should know.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AudioEvent {
    /// The stream moved to another device, or had to start the same one again.
    /// Sound flows again, because the device has asked for its first block. It
    /// now runs as described. `render` is still never asked for more than the
    /// size `start` returned. Threads that joined the old device's workgroup
    /// must join the new one.
    DeviceChanged {
        config: StreamConfig,
        /// Set if the device ran at another rate and was switched to the
        /// stream's. This affects every program that uses the device.
        rate_change: Option<RateChange>,
    },
    /// A device ran at another rate and was switched. This is either the first
    /// device, or one that the stream moved to but could not play on yet. It
    /// affects every program that uses the device.
    DeviceRateSet(RateChange),
    /// The device went away and there is no other to use. The stream is silent
    /// and carries on by itself when a device appears.
    DeviceLost,
    /// The device now runs at this rate, which is not the stream's rate. The
    /// stream has stopped rather than play at the wrong pitch. Start it again.
    SampleRateChanged(u32),
    /// The device stopped asking for samples without saying why. The stream
    /// keeps starting it again, and reports `DeviceChanged` once sound flows.
    /// If it never does, this is not repeated, except after `DeviceLost`.
    Stalled,
    /// `render` panicked. The stream is silent until it is started again.
    RenderPanicked,
    /// The chosen device is not connected, so the Mac's default is used until the
    /// next [`choose`](AudioOutput::choose). Reported once for each `choose`.
    OutputMissing(OutputId),
}

/// Why audio output could not start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioError {
    /// Echea cannot play sound on this system yet.
    Unsupported,
    /// There is no output device.
    NoDevice,
    /// The sample rate or buffer size asked for is zero.
    InvalidConfig,
    /// The device does not take 32-bit float samples.
    UnsupportedFormat,
    /// The device reports settings that cannot be right.
    ImplausibleDevice,
    /// Another stream is already playing. Stop it first.
    AlreadyPlaying,
    /// The system refused to do something. `status` is its own error code.
    System {
        operation: &'static str,
        status: i32,
    },
}

impl fmt::Display for AudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported => write!(f, "audio output is not available on this system yet"),
            Self::NoDevice => write!(f, "there is no audio output device"),
            Self::InvalidConfig => write!(f, "sample rate and buffer size must not be zero"),
            Self::UnsupportedFormat => write!(f, "the device does not take 32-bit float samples"),
            Self::ImplausibleDevice => {
                write!(f, "the sound device reports settings that Echea cannot use")
            }
            Self::AlreadyPlaying => write!(f, "Echea is already playing sound"),
            Self::System { operation, status } => {
                write!(f, "could not {operation} (system error {status})")
            }
        }
    }
}

impl std::error::Error for AudioError {}

/// Plays sound on the default output device, or on a chosen one.
pub trait AudioOutput {
    /// Starts playing, and returns what the device accepted. That may differ
    /// from `config`, so set up `render` to follow the result if it matters.
    /// A stream that this output is already playing stops first. This can take a
    /// few seconds if the device is slow to change its settings, and so can
    /// `stop`.
    ///
    /// Only one output in the program can play at a time. While another one has
    /// not been stopped or dropped, this returns [`AudioError::AlreadyPlaying`]
    /// and changes nothing, even if the other's stream ended by itself.
    fn start(&mut self, config: StreamConfig, render: RenderFn)
    -> Result<StreamConfig, AudioError>;
    /// Stops playing. `render` has been dropped when this returns, unless it is
    /// stuck. Then it is dropped by the next `stop` or `start` after it ends.
    fn stop(&mut self);
    /// Counts since the last start. They stay readable after `stop`.
    fn stats(&self) -> StreamStats;
    /// Plays on this device from now on, or on the Mac's default for `None`. It moves
    /// a running stream, and is kept for later starts. While the device is away, the
    /// default is used instead, until this is called again, even if the device comes
    /// back before then.
    fn choose(&mut self, output: Option<OutputId>);
}

/// Stands in on systems without audio output. Starting it always fails.
#[derive(Debug, Default)]
pub struct UnsupportedOutput;

impl UnsupportedOutput {
    pub fn new() -> Self {
        Self
    }

    /// There are never any events, because the stream never runs.
    pub fn next_event(&mut self) -> Option<AudioEvent> {
        None
    }
}

impl AudioOutput for UnsupportedOutput {
    fn start(&mut self, _: StreamConfig, _: RenderFn) -> Result<StreamConfig, AudioError> {
        Err(AudioError::Unsupported)
    }

    fn stop(&mut self) {}

    fn stats(&self) -> StreamStats {
        StreamStats::default()
    }

    fn choose(&mut self, _: Option<OutputId>) {}
}

/// How long `frames` samples last. Real-time safe.
pub fn frames_to_nanos(frames: u64, sample_rate: u32) -> u64 {
    let nanos = u128::from(frames) * 1_000_000_000;
    let nanos = nanos.checked_div(sample_rate.into()).unwrap_or(0);
    u64::try_from(nanos).unwrap_or(u64::MAX)
}

/// Collects `StreamStats`. The audio thread writes and any thread may read.
///
/// Every value stands alone and publishes no other data, so all accesses are
/// `Relaxed`.
#[derive(Debug, Default)]
pub(crate) struct Meter {
    callbacks: AtomicU64,
    overloads: AtomicU64,
    late_callbacks: AtomicU64,
    skipped_samples: AtomicU64,
    worst_nanos: AtomicU64,
    /// Where the next block should start on the device's clock, as the bits of
    /// an `f64`. Not a number if there is nothing to compare with.
    next_position: AtomicU64,
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
impl Meter {
    /// Records one callback. All times are in nanoseconds on the same clock,
    /// and `deadline` is when the device needs the block. Real-time safe.
    pub(crate) fn record(&self, started: u64, finished: u64, deadline: u64) {
        self.callbacks.fetch_add(1, Ordering::Relaxed);
        if finished > deadline {
            self.late_callbacks.fetch_add(1, Ordering::Relaxed);
        }
        self.worst_nanos
            .fetch_max(finished.saturating_sub(started), Ordering::Relaxed);
    }

    /// Records that the device reported an overload. Real-time safe.
    pub(crate) fn record_overload(&self) {
        self.overloads.fetch_add(1, Ordering::Relaxed);
    }

    /// Records where on the device's clock a block starts, in samples, and how
    /// long it is. Real-time safe.
    pub(crate) fn record_position(&self, position: f64, frames: usize) {
        let expected = f64::from_bits(self.next_position.load(Ordering::Relaxed));
        // Rounding absorbs tiny errors. Without a number to compare with, or
        // when the clock went back, this gives zero.
        let skipped = (position - expected).round() as u64;
        self.skipped_samples.fetch_add(skipped, Ordering::Relaxed);
        self.next_position
            .store((position + frames as f64).to_bits(), Ordering::Relaxed);
    }

    /// Forgets the last position, because a new device has its own clock.
    pub(crate) fn forget_position(&self) {
        self.next_position
            .store(f64::NAN.to_bits(), Ordering::Relaxed);
    }

    pub(crate) fn reset(&self) {
        self.forget_position();
        self.skipped_samples.store(0, Ordering::Relaxed);
        self.callbacks.store(0, Ordering::Relaxed);
        self.overloads.store(0, Ordering::Relaxed);
        self.late_callbacks.store(0, Ordering::Relaxed);
        self.worst_nanos.store(0, Ordering::Relaxed);
    }

    pub(crate) fn stats(&self) -> StreamStats {
        let worst_us = self.worst_nanos.load(Ordering::Relaxed).div_ceil(1000);
        StreamStats {
            callbacks: self.callbacks.load(Ordering::Relaxed),
            overloads: self.overloads.load(Ordering::Relaxed),
            late_callbacks: self.late_callbacks.load(Ordering::Relaxed),
            skipped_samples: self.skipped_samples.load(Ordering::Relaxed),
            worst_us: u32::try_from(worst_us).unwrap_or(u32::MAX),
        }
    }
}

/// Renders `frames` samples in blocks. Half of `scratch` is for the left and half
/// for the right, so no block is longer than that. `more` is for further pairs, and has the
/// length of `scratch` for each. Passes each block to `write` with its position. The first block is heard at `time`, in nanoseconds, and `render`
/// is told when each one is. Real-time safe if both closures are.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn render_in_blocks(
    render: &mut Render<'_>,
    (scratch, more): (&mut [f32], &mut [f32]),
    frames: usize,
    (time, sample_rate): (u64, u32),
    mut write: impl FnMut(usize, &[f32], &[f32], &[f32]),
) {
    let longest = scratch.len() / 2;
    if longest == 0 {
        return;
    }
    let sides = more.len() / longest;
    // Half is never past the end, so this cannot panic.
    let (left, right) = scratch.split_at_mut(longest);
    let mut done = 0;
    while done < frames {
        let length = longest.min(frames - done);
        let (Some(left), Some(right)) = (left.get_mut(..length), right.get_mut(..length)) else {
            return;
        };
        let Some(more) = more.get_mut(..sides * length) else {
            return;
        };
        left.fill(0.0);
        right.fill(0.0);
        more.fill(0.0);
        let later = frames_to_nanos(done as u64, sample_rate);
        let extra = Extra {
            time: time.saturating_add(later),
            more: &mut *more,
        };
        render(left, right, extra);
        write(done, left, right, more);
        done += length;
    }
}

/// Which of a device's channels a buffer holds. They are counted across all of the
/// device's buffers.
#[derive(Clone, Copy, Debug)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) struct Channels {
    /// How many are in this buffer.
    pub(crate) count: usize,
    /// How many are in the buffers before it.
    pub(crate) first: usize,
    /// How many the device has.
    pub(crate) total: usize,
}

/// Copies samples to an interleaved buffer, starting at frame `offset`. Samples
/// that do not fit are left out. Real-time safe.
///
/// A device's first channel gets the left and its second the right. The others get the sides
/// in `more`, as [`Extra::more`] has them, or silence. A device with a single channel gets
/// both sides, at half the level.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn copy_to_channels(
    left: &[f32],
    right: &[f32],
    more: &[f32],
    out: &mut [f32],
    channels: Channels,
    offset: usize,
) {
    let Channels {
        count,
        first,
        total,
    } = channels;
    if count == 0 {
        return;
    }
    let length = left.len();
    let frames = out.chunks_exact_mut(count).skip(offset);
    for (i, (frame, (left, right))) in frames.zip(left.iter().zip(right)).enumerate() {
        if total == 1 {
            frame.fill((left + right) * 0.5);
            continue;
        }
        for (sample, channel) in frame.iter_mut().zip(first..) {
            *sample = match channel {
                0 => *left,
                1 => *right,
                _ => {
                    // No block has so many samples that this is too large.
                    let place = (channel - 2).saturating_mul(length).saturating_add(i);
                    more.get(place).copied().unwrap_or(0.0)
                }
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn block_length_in_time() {
        let config = StreamConfig {
            sample_rate: 48_000,
            buffer_frames: 64,
        };
        assert_eq!(config.block_nanos(), 1_333_333);
        assert_eq!(frames_to_nanos(44_100, 44_100), 1_000_000_000);
        // Neither a zero rate nor a huge count may panic on the audio thread.
        assert_eq!(frames_to_nanos(64, 0), 0);
        assert_eq!(frames_to_nanos(u64::MAX, 1), u64::MAX);
    }

    #[test]
    fn finishing_on_the_deadline_is_not_late() {
        let meter = Meter::default();
        meter.record(1_000, 5_000, 5_000);
        assert_eq!(meter.stats().late_callbacks, 0);
        meter.record(1_000, 5_001, 5_000);
        assert_eq!(meter.stats().late_callbacks, 1);
        assert_eq!(meter.stats().callbacks, 2);
    }

    #[test]
    fn worst_time_is_kept_and_rounded_up() {
        let meter = Meter::default();
        meter.record(0, 2_001, u64::MAX);
        meter.record(0, 1_000, u64::MAX);
        assert_eq!(meter.stats().worst_us, 3);
        // A clock that steps backwards counts as no time.
        meter.record(10, 5, u64::MAX);
        assert_eq!(meter.stats().worst_us, 3);
        meter.record(0, u64::MAX, u64::MAX);
        assert_eq!(meter.stats().worst_us, u32::MAX);
    }

    #[test]
    fn overloads_are_separate_and_reset_clears_everything() {
        let meter = Meter::default();
        meter.record_overload();
        meter.record(0, 9_000, 1);
        assert_eq!(
            meter.stats(),
            StreamStats {
                callbacks: 1,
                overloads: 1,
                late_callbacks: 1,
                skipped_samples: 0,
                worst_us: 9
            }
        );
        meter.reset();
        assert_eq!(meter.stats(), StreamStats::default());
    }

    #[test]
    fn jumps_in_the_device_clock_are_skipped_samples() {
        let meter = Meter::default();
        let skipped = || meter.stats().skipped_samples;
        // The first block has nothing before it.
        meter.reset();
        meter.record_position(1_000.0, 64);
        meter.record_position(1_064.0, 64);
        // A block may differ in size without a gap.
        meter.record_position(1_128.0, 100);
        meter.record_position(1_228.0, 64);
        assert_eq!(skipped(), 0);
        // Two blocks of 64 never came.
        meter.record_position(1_420.0, 64);
        assert_eq!(skipped(), 128);
        // Rounding in the device's clock is not a gap, and going back is not.
        meter.record_position(1_484.2, 64);
        meter.record_position(100.0, 64);
        assert_eq!(skipped(), 128);
        // A new device starts anywhere.
        meter.forget_position();
        meter.record_position(9_000_000.0, 64);
        assert_eq!(skipped(), 128);
        meter.record_position(f64::NAN, 64);
        meter.record_position(5.0, 64);
        assert_eq!(skipped(), 128);
    }

    /// Renders a counting signal and returns the block sizes and the output.
    fn count_up(scratch: usize, frames: usize) -> (Vec<usize>, Vec<f32>) {
        let (mut sizes, mut next) = (Vec::new(), 0.0);
        let mut out = vec![-1.0; frames];
        let mut render = |left: &mut [f32], right: &mut [f32], _: Extra<'_>| {
            assert_eq!(left.len(), right.len());
            sizes.push(left.len());
            for (left, right) in left.iter_mut().zip(right) {
                (*left, *right) = (next, -next);
                next += 1.0;
            }
        };
        let mut scratch = vec![0.0; scratch * 2];
        render_in_blocks(
            &mut render,
            (&mut scratch, &mut []),
            frames,
            (0, 48_000),
            |at, left, right, _| {
                assert!(left.iter().zip(right).all(|(left, right)| *left == -right));
                out[at..at + left.len()].copy_from_slice(left)
            },
        );
        (sizes, out)
    }

    #[test]
    fn oversized_requests_are_split_without_gaps() {
        let (sizes, out) = count_up(64, 150);
        assert_eq!(sizes, [64, 64, 22]);
        assert!(out.iter().enumerate().all(|(i, s)| *s == i as f32));
    }

    #[test]
    fn small_and_empty_requests() {
        assert_eq!(count_up(64, 10).0, [10]);
        assert!(count_up(64, 0).0.is_empty());
        // Without scratch space there is nothing to render into. It must end.
        assert!(count_up(0, 10).0.is_empty());
    }

    #[test]
    fn each_block_has_its_own_time() {
        let mut times = Vec::new();
        let mut render = |_: &mut [f32], _: &mut [f32], extra: Extra<'_>| times.push(extra.time);
        let start = (5_000, 48_000);
        let scratch = (&mut [0.0; 128][..], &mut [][..]);
        render_in_blocks(&mut render, scratch, 150, start, |_, _, _, _| {});
        let later = |frames| 5_000 + frames_to_nanos(frames, 48_000);
        assert_eq!(times, [later(0), later(64), later(128)]);
    }

    #[test]
    fn blocks_start_silent() {
        let mut render = |_: &mut [f32], _: &mut [f32], _: Extra<'_>| {};
        render_in_blocks(
            &mut render,
            (&mut [9.0; 8], &mut [9.0; 16]),
            8,
            (0, 48_000),
            |_, left, right, more| {
                assert_eq!((left, right), (&[0.0; 4][..], &[0.0; 4][..]));
                assert_eq!(more, [0.0; 16]);
            },
        );
    }

    /// Copies left samples of 1 and 2, and right samples of 5 and 6.
    fn copy(out: &mut [f32], channels: Channels, offset: usize) {
        copy_to_channels(&[1.0, 2.0], &[5.0, 6.0], &[], out, channels, offset);
    }

    #[test]
    fn each_channel_gets_its_side() {
        let channels = |count, first, total| Channels {
            count,
            first,
            total,
        };
        let mut out = [9.0; 8];
        copy(&mut out, channels(2, 0, 2), 1);
        assert_eq!(out, [9.0, 9.0, 1.0, 5.0, 2.0, 6.0, 9.0, 9.0]);
        // A device with one channel gets both sides.
        let mut out = [9.0; 2];
        copy(&mut out, channels(1, 0, 1), 0);
        assert_eq!(out, [3.0, 4.0]);
        // One channel out of two or more gets one side, or silence.
        for (first, sound) in [(0, [1.0, 2.0]), (1, [5.0, 6.0]), (2, [0.0, 0.0])] {
            let mut out = [9.0; 2];
            copy(&mut out, channels(1, first, 3), 0);
            assert_eq!(out, sound);
        }
        let mut out = [9.0; 8];
        copy(&mut out, channels(4, 0, 4), 0);
        assert_eq!(out, [1.0, 5.0, 0.0, 0.0, 2.0, 6.0, 0.0, 0.0]);
    }

    #[test]
    fn each_further_channel_gets_its_own_side_and_the_rest_are_silent() {
        // Two samples for each of three more channels.
        let more = [10.0, 11.0, 20.0, 21.0, 30.0, 31.0];
        let mut out = [9.0; 12];
        let channels = Channels {
            count: 6,
            first: 0,
            total: 6,
        };
        copy_to_channels(&[1.0, 2.0], &[5.0, 6.0], &more, &mut out, channels, 0);
        let expected = [
            [1.0, 5.0, 10.0, 20.0, 30.0, 0.0],
            [2.0, 6.0, 11.0, 21.0, 31.0, 0.0],
        ];
        assert_eq!(out, expected.concat()[..]);
    }

    #[test]
    fn copying_never_runs_past_the_buffer() {
        let channels = |count| Channels {
            count,
            first: 0,
            total: count,
        };
        let mut out = [0.0; 5];
        copy_to_channels(&[1.0; 9], &[2.0; 9], &[], &mut out, channels(2), 1);
        assert_eq!(out, [0.0, 0.0, 1.0, 2.0, 0.0]);
        copy_to_channels(&[7.0; 9], &[7.0; 9], &[], &mut out, channels(0), 0);
        copy_to_channels(&[7.0; 9], &[7.0; 9], &[], &mut out, channels(2), 99);
        assert_eq!(out, [0.0, 0.0, 1.0, 2.0, 0.0]);
    }

    #[test]
    fn unsupported_systems_say_so() {
        let config = StreamConfig {
            sample_rate: 48_000,
            buffer_frames: 64,
        };
        let mut output = UnsupportedOutput::new();
        let result = output.start(config, Box::new(|_, _, _| {}));
        assert_eq!(result, Err(AudioError::Unsupported));
        assert_eq!(output.stats(), StreamStats::default());
    }
}
