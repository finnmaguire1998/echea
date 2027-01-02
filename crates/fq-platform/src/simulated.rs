//! A pretend sound device whose delay is known, for tests. Its microphone hears its speakers.
//!
//! Everything runs on the thread that calls it, as fast as that can, and always the same way.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use crate::audio::{AudioError, frames_to_nanos};
use crate::input::{
    Capture, InputClock, InputConfig, InputControl, InputId, InputRequest, InputStream,
    InputSystem, InputWorker, Look,
};
use crate::slot::Slot;

/// When the device starts, in nanoseconds. A real clock has run for a while too.
const START: u64 = 1_000_000_000_000;
/// The id of its input.
const ID: &str = "simulated";

/// All delays are in samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SimulatedConfig {
    pub sample_rate: u32,
    /// How many samples the input hands over at a time.
    pub input_frames: usize,
    /// How many samples the output asks for at a time.
    pub output_frames: usize,
    /// What the device says that its input adds.
    pub input_delay: u32,
    /// What it says that its output adds.
    pub output_delay: u32,
    /// What it adds and does not say.
    pub hidden_delay: u32,
}

struct State {
    config: SimulatedConfig,
    is_connected: bool,
    /// Set while the input is open.
    stream: Option<InputStream>,
    callbacks: u64,
    /// The next samples to play and to capture.
    play: i64,
    capture: i64,
    /// What was played, up to `play`.
    played: VecDeque<f32>,
}

struct Shared {
    state: Mutex<State>,
    slot: Slot<Capture>,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

struct System(Arc<Shared>);

/// Closes the input when dropped.
struct Session(Arc<Shared>);

impl Drop for Session {
    fn drop(&mut self) {
        self.0.state().stream = None;
    }
}

impl InputSystem for System {
    type Session = Session;

    fn connected(&mut self, chosen: Option<&InputId>) -> Option<InputId> {
        let is_this = chosen.is_none_or(|id| id.0 == ID);
        (is_this && self.0.state().is_connected).then(|| InputId(ID.into()))
    }

    fn open(
        &mut self,
        device: &InputId,
        _: &InputRequest,
        number: u32,
    ) -> Result<(Session, InputConfig), AudioError> {
        let mut state = self.0.state();
        let config = state.config;
        let clock = InputClock::SameDevice;
        state.stream = Some(InputStream {
            number,
            sample_rate: config.sample_rate,
            clock,
        });
        let opened = InputConfig {
            device: device.clone(),
            sample_rate: config.sample_rate,
            buffer_frames: config.input_frames as u32,
            delay: config.input_delay,
            clock,
        };
        Ok((Session(Arc::clone(&self.0)), opened))
    }

    fn look(&mut self, _: &Session) -> Look {
        let state = self.0.state();
        Look {
            is_alive: state.is_connected,
            sample_rate: Some(state.config.sample_rate),
            callbacks: state.callbacks,
        }
    }

    fn slot(&self) -> &Slot<Capture> {
        &self.0.slot
    }
}

/// The device. Its output always plays. Its input can be unplugged.
pub struct SimulatedDevice {
    shared: Arc<Shared>,
    worker: Mutex<Option<InputWorker<System>>>,
    began: Instant,
}

impl SimulatedDevice {
    pub fn new(config: SimulatedConfig) -> Self {
        let state = State {
            config,
            is_connected: true,
            stream: None,
            callbacks: 0,
            play: 0,
            capture: 0,
            played: VecDeque::new(),
        };
        Self {
            shared: Arc::new(Shared {
                state: Mutex::new(state),
                slot: Slot::new(),
            }),
            worker: Mutex::new(None),
            began: Instant::now(),
        }
    }

    /// A control for its input, in place of any earlier one. It does what it is asked in the
    /// next [`play_block`](Self::play_block) or [`catch_up`](Self::catch_up).
    pub fn input(&self) -> InputControl {
        let (control, worker) = InputControl::by_hand(System(Arc::clone(&self.shared)));
        *self.worker() = Some(worker);
        control
    }

    /// What its output adds, in samples. The input says its own when it opens.
    pub fn output_delay(&self) -> u32 {
        self.shared.state().config.output_delay
    }

    pub fn unplug(&self) {
        self.shared.state().is_connected = false;
    }

    pub fn plug_in(&self) {
        self.shared.state().is_connected = true;
    }

    /// Carries out what was asked of the input.
    pub fn catch_up(&self) {
        let state = self.shared.state();
        let played = frames_to_nanos(state.play.max(0) as u64, state.config.sample_rate);
        drop(state);
        let now = self.began + Duration::from_nanos(played);
        let mut worker = self.worker();
        if worker.as_mut().is_some_and(|worker| !worker.turn(now)) {
            *worker = None;
        }
    }

    /// Asks `render` for the next block, after the input has handed over everything that it
    /// captured before. `render` gets the left, the right and when they are heard, as a
    /// [`RenderFn`](crate::audio::RenderFn) does. Returns how many samples it played.
    pub fn play_block(&self, render: impl FnOnce(&mut [f32], &mut [f32], u64)) -> u64 {
        self.catch_up();
        let state = self.shared.state();
        let SimulatedConfig {
            input_frames,
            output_frames,
            ..
        } = state.config;
        let play = state.play;
        drop(state);
        // The output asks one block ahead.
        let now = play - output_frames as i64;
        while self.shared.state().capture + input_frames as i64 <= now {
            self.capture_block();
        }
        let (mut left, mut right) = (vec![0.0; output_frames], vec![0.0; output_frames]);
        render(&mut left, &mut right, self.nanos(play));
        let mut state = self.shared.state();
        state.played.extend(left);
        state.play += output_frames as i64;
        output_frames as u64
    }

    fn capture_block(&self) {
        let mut state = self.shared.state();
        let config = state.config;
        let delay = i64::from(config.input_delay)
            + i64::from(config.output_delay)
            + i64::from(config.hidden_delay);
        // The oldest sample that is still in `played`.
        let first = state.play - state.played.len() as i64;
        let heard = |frame: i64| {
            let played = usize::try_from(frame - delay - first).ok();
            played.and_then(|index| state.played.get(index)).copied()
        };
        let frames = state.capture..state.capture + config.input_frames as i64;
        let samples: Vec<f32> = frames.clone().map(|f| heard(f).unwrap_or(0.0)).collect();
        state.capture = frames.end;
        // Nothing before this is heard again.
        let over = (frames.end - delay - first).max(0) as usize;
        let over = over.min(state.played.len());
        state.played.drain(..over);
        let stream = state.stream.filter(|_| state.is_connected);
        state.callbacks += u64::from(stream.is_some());
        drop(state);
        let Some(stream) = stream else {
            return;
        };
        let time = (self.nanos(frames.start), Some(frames.start));
        self.shared.slot.try_with(|capture| {
            capture.take(samples.len(), time, stream, |offset, _, out| {
                out.copy_from_slice(&samples[offset..offset + out.len()]);
            });
        });
    }

    fn nanos(&self, frame: i64) -> u64 {
        let rate = self.shared.state().config.sample_rate;
        START + frames_to_nanos(frame.max(0) as u64, rate)
    }

    fn worker(&self) -> MutexGuard<'_, Option<InputWorker<System>>> {
        self.worker.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
