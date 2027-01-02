//! Sound from microphones and other inputs.
//!
//! [`InputControl`] opens a device on a thread of its own, so that a slow one never holds up
//! the window. The device then calls a [`CaptureFn`] from its audio thread. A device that was
//! chosen and is not connected is waited for, and no other takes its place, because a
//! recording from the wrong microphone is worse than none.
//!
//! macOS gives silence, and no error, to a program that may not use the microphone. Ask
//! [`microphone`](crate::microphone) first.

use std::cell::Cell;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread;
use std::time::{Duration, Instant};

use crate::audio::{AudioError, Channels, frames_to_nanos};
use crate::outputs::{DeviceKind, OutputId};
use crate::slot::Slot;

#[cfg(target_os = "macos")]
pub use crate::macos::input::{InputWatch, input_level, set_input_level, watch_inputs};
#[cfg(not(target_os = "macos"))]
pub use unsupported::{InputWatch, input_level, set_input_level, watch_inputs};

/// How often to look whether the device is still there, and whether it is back.
const CHECK_INTERVAL: Duration = Duration::from_millis(250);
/// How long to wait before trying a device again that refused.
const RETRY_INTERVAL: Duration = Duration::from_secs(1);
/// How long a device may send nothing before it is started again. Bluetooth devices can take
/// over a second to begin.
const STALL_TIME: Duration = Duration::from_secs(3);
const MOST_STALL_TIME: Duration = Duration::from_secs(60);
/// The longest block that is handed on at once.
const BLOCK_FRAMES: usize = 4_096;

/// A device's lasting id. It is the same each time the device connects. It can be the same as
/// its [`OutputId`], if it is one device with both.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputId(pub String);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputDevice {
    pub id: InputId,
    /// As the Mac shows it. No two in a list are the same.
    pub name: String,
    pub channels: u32,
    pub kind: DeviceKind,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InputList {
    /// In the Mac's order.
    pub devices: Vec<InputDevice>,
    /// What the Mac listens to. `None` if there is nothing.
    pub default: Option<InputId>,
}

impl InputList {
    /// The device, if it is connected now.
    pub fn find(&self, known: &KnownInput) -> Option<&InputDevice> {
        self.devices.iter().find(|device| device.id == known.id)
    }
}

/// What to remember about a device, so that people still know it when it is away.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KnownInput {
    pub id: InputId,
    /// Its name when it was last seen.
    pub name: String,
}

impl KnownInput {
    /// What to show for it.
    pub fn label(&self, list: &InputList) -> String {
        match list.find(self) {
            Some(device) => device.name.clone(),
            None => format!("{} (not connected)", self.name),
        }
    }
}

/// Which of a device's channels to listen to. The first is 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputChannels {
    Mono(u32),
    /// This one and the next.
    Stereo(u32),
}

impl InputChannels {
    /// How many there are.
    pub fn count(self) -> usize {
        match self {
            Self::Mono(_) => 1,
            Self::Stereo(_) => 2,
        }
    }

    /// The channels for the left and right.
    fn sides(self) -> [usize; 2] {
        match self {
            Self::Mono(first) => [first as usize; 2],
            Self::Stereo(first) => [first as usize, (first as usize).saturating_add(1)],
        }
    }
}

/// How the input's clock relates to the output's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputClock {
    /// One device does both.
    SameDevice,
    /// Two devices follow one clock.
    Shared,
    /// Each has its own, so they drift apart.
    Separate,
}

/// One run of a device, from when it starts until it stops.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InputStream {
    /// Another one each time that a device starts.
    pub number: u32,
    pub sample_rate: u32,
    pub clock: InputClock,
}

/// What a device hands over at once.
#[derive(Clone, Copy, Debug)]
pub struct InputBlock<'a> {
    /// The left and right, which are the same for one channel.
    pub sides: [&'a [f32]; 2],
    /// When the first sample was captured, on the clock that [`crate::clock`] uses.
    pub nanos: u64,
    /// The device's number for the first sample. `None` if it does not say.
    pub position: Option<i64>,
    pub stream: InputStream,
}

/// Gets each block. It runs on the input's audio thread, so it must be real-time safe.
pub type CaptureFn = Box<dyn FnMut(InputBlock<'_>) + Send>;

/// What to listen to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputRequest {
    /// `None` for the Mac's default, also when that changes.
    pub device: Option<InputId>,
    pub channels: InputChannels,
    /// The most samples to wait for. The device may choose another number. One that plays as
    /// well keeps its own.
    pub buffer_frames: u32,
    /// What sound plays on, or `None` for the Mac's default. It decides the
    /// [clock](InputClock), so start again when it changes.
    pub output: Option<OutputId>,
}

/// How an open device runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputConfig {
    pub device: InputId,
    pub sample_rate: u32,
    pub buffer_frames: u32,
    /// How many samples pass before sound that reaches the device counts as captured.
    pub delay: u32,
    pub clock: InputClock,
}

impl InputConfig {
    /// The delay in samples at another rate, such as the engine's.
    pub fn delay_at(&self, sample_rate: u32) -> u32 {
        let delay = f64::from(self.delay) * f64::from(sample_rate);
        (delay / f64::from(self.sample_rate.max(1))).round() as u32
    }
}

/// Something that happened since the last [`InputControl::start`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InputEvent {
    /// The device listens, for the first time or again.
    Opened(InputConfig),
    /// The chosen device is not connected. It is opened as soon as it is.
    NotConnected(InputId),
    /// There is no input at all. The first one to appear is opened.
    NoInput,
    /// The device could not be opened. It is tried again about once a second, and this is not
    /// repeated until it has worked.
    Failed(AudioError),
    /// The device sent nothing for a while. It is started again.
    Stalled,
}

/// What the audio thread needs.
pub(crate) struct Capture {
    capture: CaptureFn,
    channels: InputChannels,
    /// For each side.
    scratch: [Box<[f32]>; 2],
}

impl Capture {
    fn new(capture: CaptureFn, channels: InputChannels, frames: usize) -> Self {
        let side = || vec![0.0; frames].into();
        Self {
            capture,
            channels,
            scratch: [side(), side()],
        }
    }

    /// Hands a device's block on, in parts if it is long. The first sample has this time and
    /// number. `read` copies the samples of one channel, from a frame of the block on. Leaves
    /// silence where it copies nothing. Real-time safe if both functions are.
    pub(crate) fn take(
        &mut self,
        frames: usize,
        (nanos, position): (u64, Option<i64>),
        stream: InputStream,
        mut read: impl FnMut(usize, usize, &mut [f32]),
    ) {
        let [left, right] = &mut self.scratch;
        let longest = left.len().min(right.len());
        let mut done = 0;
        while done < frames && longest > 0 {
            let length = longest.min(frames - done);
            let (Some(left), Some(right)) = (left.get_mut(..length), right.get_mut(..length))
            else {
                return;
            };
            for (side, channel) in [&mut *left, &mut *right]
                .into_iter()
                .zip(self.channels.sides())
            {
                side.fill(0.0);
                read(done, channel, side);
            }
            let later = frames_to_nanos(done as u64, stream.sample_rate);
            (self.capture)(InputBlock {
                sides: [left, right],
                nanos: nanos.saturating_add(later),
                position: position.map(|position| position.saturating_add_unsigned(done as u64)),
                stream,
            });
            done += length;
        }
    }
}

/// Copies one of a device's channels from an interleaved buffer, starting at frame `offset`, if
/// the channel is in this buffer. Real-time safe.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn copy_from_channels(
    buffer: &[f32],
    channels: Channels,
    wanted: usize,
    out: &mut [f32],
    offset: usize,
) {
    let Some(place) = wanted.checked_sub(channels.first) else {
        return;
    };
    if place >= channels.count {
        return;
    }
    let frames = buffer.chunks_exact(channels.count).skip(offset);
    for (out, frame) in out.iter_mut().zip(frames) {
        *out = frame.get(place).copied().unwrap_or(0.0);
    }
}

/// How an open device does.
pub(crate) struct Look {
    pub(crate) is_alive: bool,
    /// `None` if it does not say.
    pub(crate) sample_rate: Option<u32>,
    /// How many blocks have come, from any device.
    pub(crate) callbacks: u64,
}

/// The inputs of a system. Nothing here is real-time safe.
pub(crate) trait InputSystem {
    /// An open device. Dropping it closes the device, and returns once nothing more comes.
    type Session;
    /// The chosen device if it is connected, or without a choice the system's default.
    fn connected(&mut self, chosen: Option<&InputId>) -> Option<InputId>;
    /// Opens it. Its stream has this number. Blocks go to the [`slot`](Self::slot).
    fn open(
        &mut self,
        device: &InputId,
        request: &InputRequest,
        number: u32,
    ) -> Result<(Self::Session, InputConfig), AudioError>;
    fn look(&mut self, session: &Self::Session) -> Look;
    fn slot(&self) -> &Slot<Capture>;
}

/// Stands in on systems without input.
#[cfg(not(target_os = "macos"))]
mod unsupported {
    use super::{
        AudioError, Capture, InputConfig, InputId, InputList, InputRequest, InputSystem, Look, Slot,
    };
    pub use crate::outputs::OutputWatch as InputWatch;

    /// Always fails.
    pub fn watch_inputs(
        _: impl FnMut(InputList) + Send + 'static,
    ) -> Result<InputWatch, AudioError> {
        Err(AudioError::Unsupported)
    }

    pub fn input_level(_: &InputId) -> Option<f32> {
        None
    }

    /// Always fails.
    pub fn set_input_level(_: &InputId, _: f32) -> Result<(), AudioError> {
        Err(AudioError::Unsupported)
    }

    /// Opening it always fails.
    pub struct Unsupported(pub Slot<Capture>);

    impl InputSystem for Unsupported {
        type Session = ();

        fn connected(&mut self, chosen: Option<&InputId>) -> Option<InputId> {
            Some(chosen.cloned().unwrap_or(InputId(String::new())))
        }

        fn open(
            &mut self,
            _: &InputId,
            _: &InputRequest,
            _: u32,
        ) -> Result<((), InputConfig), AudioError> {
            Err(AudioError::Unsupported)
        }

        fn look(&mut self, (): &()) -> Look {
            Look {
                is_alive: false,
                sample_rate: None,
                callbacks: 0,
            }
        }

        fn slot(&self) -> &Slot<Capture> {
            &self.0
        }
    }
}

enum Request {
    Start(InputRequest, CaptureFn),
    Stop,
}

/// Listens to one input at a time. Dropping it closes the device, without waiting for that.
pub struct InputControl {
    requests: Sender<Request>,
    /// News, with the number of requests before it.
    events: Receiver<(u64, InputEvent)>,
    sent: Cell<u64>,
}

impl InputControl {
    /// Starts a thread for the system's inputs. Calls `wake` on it each time that there is
    /// news. Nothing is opened yet.
    pub fn new(wake: impl Fn() + Send + 'static) -> Self {
        #[cfg(target_os = "macos")]
        let system = crate::macos::input::CoreAudioInputs::new();
        #[cfg(not(target_os = "macos"))]
        let system = unsupported::Unsupported(Slot::new());
        let (control, mut worker) = Self::by_hand(system);
        worker.wake = Box::new(wake);
        // Without a thread, nothing ever opens, which looks like a very slow device.
        let _ = thread::Builder::new()
            .name("fq-input-control".into())
            .spawn(move || worker.run());
        control
    }

    /// Makes no thread. [`InputWorker::turn`] does the work.
    pub(crate) fn by_hand<S: InputSystem>(system: S) -> (Self, InputWorker<S>) {
        let (requests, received) = channel();
        let (sender, events) = channel();
        let worker = InputWorker {
            session: None,
            system,
            requests: received,
            received: 0,
            events: sender,
            wake: Box::new(|| {}),
            request: None,
            number: 0,
            not_before: None,
            progress: Progress::default(),
            told: None,
        };
        let control = Self {
            requests,
            events,
            sent: Cell::new(0),
        };
        (control, worker)
    }

    /// Listens to this, instead of what it listened to before. Returns at once. `capture` is
    /// dropped on the control thread, never on the audio thread.
    pub fn start(&self, request: InputRequest, capture: CaptureFn) {
        self.send(Request::Start(request, capture));
    }

    /// Closes the device, so that macOS no longer shows that the microphone is used.
    pub fn stop(&self) {
        self.send(Request::Stop);
    }

    /// The next thing that happened, if there is one. Leaves out news from before the last
    /// [`start`](Self::start) or [`stop`](Self::stop). Never waits.
    pub fn next_event(&self) -> Option<InputEvent> {
        let mut events = self.events.try_iter();
        let (_, event) = events.find(|(number, _)| *number == self.sent.get())?;
        Some(event)
    }

    fn send(&self, request: Request) {
        self.sent.set(self.sent.get() + 1);
        // This fails only without a thread. See `new`.
        let _ = self.requests.send(request);
    }
}

/// Notices a device that sends nothing.
#[derive(Default)]
struct Progress {
    callbacks: u64,
    /// When the last block came, or the device was opened.
    since: Option<Instant>,
    /// How often it was opened again since a block came.
    attempts: u32,
}

/// Does the work of an [`InputControl`].
pub(crate) struct InputWorker<S: InputSystem> {
    /// Dropped before the system.
    session: Option<(S::Session, InputConfig)>,
    system: S,
    requests: Receiver<Request>,
    received: u64,
    events: Sender<(u64, InputEvent)>,
    wake: Box<dyn Fn() + Send>,
    request: Option<InputRequest>,
    /// The number of the last stream.
    number: u32,
    /// A device that refused is left alone until then.
    not_before: Option<Instant>,
    progress: Progress,
    /// Why there is no sound, if the caller knows.
    told: Option<InputEvent>,
}

impl<S: InputSystem> InputWorker<S> {
    fn run(mut self) {
        while self.turn(Instant::now()) {
            // Without a request there is nothing to look after.
            let pause = match self.request {
                Some(_) => CHECK_INTERVAL,
                None => Duration::from_secs(3_600),
            };
            match self.requests.recv_timeout(pause) {
                Ok(request) => self.answer(request),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        self.close();
    }

    /// Does what was asked, and looks after the device. Returns `false` once nobody can ask for
    /// anything any more, and everything is closed.
    pub(crate) fn turn(&mut self, now: Instant) -> bool {
        loop {
            match self.requests.try_recv() {
                Ok(request) => self.answer(request),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.close();
                    return false;
                }
            }
        }
        if let Some(request) = self.request.take() {
            self.look_after(&request, now);
            self.request = Some(request);
        }
        true
    }

    fn close(&mut self) {
        self.session = None;
        self.request = None;
        self.system.slot().remove();
    }

    fn answer(&mut self, request: Request) {
        self.close();
        self.received += 1;
        self.not_before = None;
        self.progress = Progress::default();
        self.told = None;
        if let Request::Start(request, capture) = request {
            let capture = Capture::new(capture, request.channels, BLOCK_FRAMES);
            match self.system.slot().install(capture) {
                Ok(()) => self.request = Some(request),
                Err(error) => self.tell(InputEvent::Failed(error)),
            }
        }
    }

    fn tell(&self, event: InputEvent) {
        // This fails only if nobody listens any more.
        let _ = self.events.send((self.received, event));
        (self.wake)();
    }

    /// The same for the reason that there is no sound, unless the caller knows it.
    fn explain(&mut self, event: InputEvent) {
        if self.told.as_ref() != Some(&event) {
            self.tell(event.clone());
            self.told = Some(event);
        }
    }

    fn look_after(&mut self, request: &InputRequest, now: Instant) {
        let wanted = self.system.connected(request.device.as_ref());
        if let Some((session, config)) = &self.session {
            let look = self.system.look(session);
            if look.callbacks != self.progress.callbacks {
                self.progress = Progress {
                    callbacks: look.callbacks,
                    since: Some(now),
                    attempts: 0,
                };
                self.told = None;
            }
            let has_new_rate = look
                .sample_rate
                .is_some_and(|rate| rate != config.sample_rate);
            let since = self.progress.since.unwrap_or(now);
            let doubled = STALL_TIME.saturating_mul(1 << self.progress.attempts.min(5));
            let is_stalled = now.saturating_duration_since(since) >= doubled.min(MOST_STALL_TIME);
            let is_right = wanted.as_ref() == Some(&config.device);
            if look.is_alive && is_right && !has_new_rate && !is_stalled {
                return;
            }
            self.session = None;
            if look.is_alive && is_right && is_stalled {
                self.progress.attempts += 1;
                self.explain(InputEvent::Stalled);
            }
        }
        let Some(device) = wanted else {
            self.explain(match &request.device {
                Some(device) => InputEvent::NotConnected(device.clone()),
                None => InputEvent::NoInput,
            });
            return;
        };
        if self.not_before.is_some_and(|time| now < time) {
            return;
        }
        self.number = self.number.wrapping_add(1);
        match self.system.open(&device, request, self.number) {
            Ok((session, config)) => {
                let look = self.system.look(&session);
                self.progress.callbacks = look.callbacks;
                self.progress.since = Some(now);
                self.not_before = None;
                if self.told != Some(InputEvent::Stalled) {
                    self.told = None;
                }
                self.session = Some((session, config.clone()));
                self.tell(InputEvent::Opened(config));
            }
            Err(error) => {
                self.not_before = Some(now + RETRY_INTERVAL);
                self.explain(InputEvent::Failed(error));
            }
        }
    }
}

#[cfg(test)]
mod tests;
