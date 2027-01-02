//! Audio output through CoreAudio's device interface.
//!
//! Three threads are involved:
//!
//! - The **caller's** thread starts and stops the stream.
//! - The device's **audio thread** calls [`io_proc`], which must be real-time
//!   safe.
//! - A **watcher** thread, one per stream, moves the stream when the default
//!   device or the chosen one changes or disappears. It sleeps until macOS reports
//!   a change or the caller chooses.
//!
//! The watcher takes `render` away from the old device before a new one starts,
//! so only one audio thread ever uses it.

use std::cell::UnsafeCell;
use std::ffi::c_void;
use std::mem;
use std::ops::{ControlFlow, RangeInclusive};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle, Thread};
use std::time::{Duration, Instant};

use objc2_core_audio::*;
use objc2_core_audio_types::*;

use super::hardware::{Claim, CoreAudio, Hardware};
use super::thread::{FlushDenormals, HostClock, Workgroup};
use crate::audio::{
    AudioError, AudioEvent, AudioOutput, Channels, MORE_PAIRS, Meter, RateChange, RenderFn,
    StreamConfig, StreamStats, copy_to_channels, frames_to_nanos, render_in_blocks,
};
use crate::audio_group::AudioGroup;
use crate::outputs::OutputId;

/// macOS may deliver change reports through the main thread's event loop, which
/// a program might not run. The watcher also looks for itself this often.
const CHECK_INTERVAL: Duration = Duration::from_secs(1);
/// How often to look for a device while there is none that works.
const RETRY_INTERVAL: Duration = Duration::from_millis(250);
/// How often to look for the first block from a device that has just started.
const FIRST_BLOCK_INTERVAL: Duration = Duration::from_millis(50);
/// How long a device may take to change its sample rate.
const RATE_CHANGE_TIMEOUT: Duration = Duration::from_secs(2);
/// The buffer sizes that can be right, in samples. We allocate this much memory.
const BUFFER_FRAMES: RangeInclusive<u32> = 1..=16_384;
/// How long to wait for a last callback to finish. It should take one block.
const CALLBACK_TIMEOUT: Duration = Duration::from_secs(2);
/// How long a device may go without asking for samples. Bluetooth devices can
/// take over a second to begin, and must not be restarted while they do.
const STALL_TIME: Duration = Duration::from_secs(3);
/// The longest wait between attempts to restart a stalled device.
const MAX_STALL_TIME: Duration = Duration::from_secs(60);

/// Plays sound on the Mac's default output device, or on a chosen one.
///
/// Without a choice, the stream follows the default device. If a device does not
/// already run at the stream's sample rate, it is switched to it, which affects
/// every program on the Mac. The device gets its own rate back when the stream
/// leaves it, unless something else has changed the rate since. A device that has
/// gone gets it back after it is next used, if that is before the program ends. A
/// crash leaves the changed rate in place.
///
/// If a new device cannot run at the stream's rate, the stream stops and reports
/// [`AudioEvent::SampleRateChanged`].
pub struct CoreAudioOutput {
    /// Never freed, because macOS does not say when a removed callback can no
    /// longer run. This costs a few hundred bytes per output, not per stream.
    shared: &'static Shared,
    watcher: Option<Watcher>,
    events: Option<Receiver<AudioEvent>>,
    /// Held from `start` to `stop`, even if the stream ends by itself.
    claim: Option<Claim>,
}

struct Watcher {
    quit: Arc<AtomicBool>,
    /// Returns the device's borrowed rate, so that the next stream can take it
    /// over.
    thread: JoinHandle<Option<BorrowedRate>>,
}

impl Default for CoreAudioOutput {
    fn default() -> Self {
        Self::new()
    }
}

impl CoreAudioOutput {
    pub fn new() -> Self {
        Self::with_hardware(&CoreAudio)
    }

    fn with_hardware(hardware: &'static dyn Hardware) -> Self {
        Self {
            shared: Box::leak(Box::new(Shared::new(hardware))),
            watcher: None,
            events: None,
            claim: None,
        }
    }

    /// The next thing the caller should know about, if there is one. Check it
    /// regularly while a stream runs. It never waits.
    pub fn next_event(&mut self) -> Option<AudioEvent> {
        self.events.as_ref()?.try_recv().ok()
    }

    /// The workgroup of the device now playing, for
    /// [`enter_realtime`](super::thread::enter_realtime). It changes when the
    /// device does. `None` when nothing is playing.
    pub fn workgroup(&self) -> Option<Workgroup> {
        lock(&self.shared.workgroup).clone()
    }

    /// Open while a device plays. Threads that help the audio thread join it.
    pub fn group(&self) -> AudioGroup {
        self.shared.group.clone()
    }

    /// Ends the stream. Dropping the result gives the device its rate back.
    fn end_stream(&mut self) -> Option<BorrowedRate> {
        let borrowed = self.watcher.take().and_then(|watcher| {
            // Relaxed is enough: this value stands alone, and `join` below
            // synchronises everything else.
            watcher.quit.store(true, Ordering::Relaxed);
            watcher.thread.thread().unpark();
            // An error means the watcher panicked. Unwinding still stopped the
            // device and gave its rate back.
            let borrowed = watcher.thread.join().ok().flatten();
            *lock(&self.shared.watcher) = None;
            borrowed
        });
        // Even without a stream, an earlier callback that got stuck may have
        // left its renderer behind.
        self.shared.renderer.remove();
        borrowed
    }
}

impl AudioOutput for CoreAudioOutput {
    fn start(
        &mut self,
        config: StreamConfig,
        render: RenderFn,
    ) -> Result<StreamConfig, AudioError> {
        // If anything below fails, this is dropped last, once the device has its
        // rate back. A second stream would share the device, and stopping either
        // would change the other's rate.
        let claim = match self.claim.take() {
            Some(claim) => claim,
            None => {
                let state = self.shared.hardware.state();
                state.claim().ok_or(AudioError::AlreadyPlaying)?
            }
        };
        // If anything below fails, dropping this gives the device its rate back.
        let mut borrowed = self.end_stream();
        // The old stream's news is out of date, except that a device is missing.
        let is_missing = |event| matches!(event, AudioEvent::OutputMissing(_));
        if let Some(unread) = self.events.take()
            && unread.try_iter().any(is_missing)
        {
            lock(&self.shared.choice).told = false;
        }
        if config.sample_rate == 0 || config.buffer_frames == 0 {
            return Err(AudioError::InvalidConfig);
        }
        let shared = self.shared;
        shared.meter.reset();
        shared.panicked.store(false, Ordering::Relaxed);
        shared.service_restarted.store(false, Ordering::Relaxed);

        let hardware = shared.hardware;
        let device = shared.target().ok_or(AudioError::NoDevice)?;
        // A stream like the last one takes over the borrowed rate, because
        // switching back and forth can end the new stream on a slow device.
        drop(borrowed.take_if(|borrowed| {
            !borrowed.is_for(device) || borrowed.change.to != config.sample_rate
        }));
        if let Some(borrowed) = &mut borrowed {
            borrowed.reported = false; // The old stream's events are gone.
        }
        let accepted = configure(hardware, device, config, &mut borrowed)?;
        shared.renderer.install(Renderer {
            render,
            scratch: vec![0.0; accepted.buffer_frames as usize * 2].into(),
            more: vec![0.0; accepted.buffer_frames as usize * 2 * MORE_PAIRS].into(),
            sample_rate: accepted.sample_rate,
        })?;
        let session =
            Session::start(shared, device, accepted).inspect_err(|_| shared.renderer.remove())?;

        let (sender, events) = channel();
        if let Some(change) = borrowed.as_mut().and_then(BorrowedRate::news) {
            // This cannot fail, because the receiver is still here.
            let _ = sender.send(AudioEvent::DeviceRateSet(change));
        }
        if let Some(output) = shared.untold_missing() {
            let _ = sender.send(AudioEvent::OutputMissing(output));
        }
        let quit = Arc::new(AtomicBool::new(false));
        let watching = Watching::new(
            shared,
            accepted,
            session,
            borrowed,
            sender,
            Arc::clone(&quit),
        );
        let thread = thread::Builder::new()
            .name("fq-audio-watcher".into())
            .spawn(move || watching.run())
            .map_err(|error| {
                // The failed spawn dropped the session, which stopped the device.
                shared.renderer.remove();
                AudioError::System {
                    operation: "start a thread",
                    status: error.raw_os_error().unwrap_or(-1),
                }
            })?;
        *lock(&shared.watcher) = Some(thread.thread().clone());
        self.watcher = Some(Watcher { quit, thread });
        self.events = Some(events);
        self.claim = Some(claim);
        Ok(accepted)
    }

    fn stop(&mut self) {
        drop(self.end_stream());
        // Not before the device has its rate back, or the next stream would take
        // our rate for the device's own.
        self.claim = None;
    }

    fn stats(&self) -> StreamStats {
        self.shared.meter.stats()
    }

    fn choose(&mut self, output: Option<OutputId>) {
        self.shared.choose(output);
    }
}

impl Drop for CoreAudioOutput {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Everything the callbacks from macOS can reach.
struct Shared {
    hardware: &'static dyn Hardware,
    clock: HostClock,
    meter: Meter,
    renderer: RendererSlot,
    /// The device allowed to call `render`. A late call from an earlier device
    /// plays silence.
    device: AtomicU32,
    panicked: AtomicBool,
    service_restarted: AtomicBool,
    workgroup: Mutex<Option<Workgroup>>,
    /// The audio thread never looks at this.
    group: AudioGroup,
    watcher: Mutex<Option<Thread>>,
    /// The audio thread never looks at this.
    choice: Mutex<Choice>,
}

/// The device that the caller wants.
#[derive(Default)]
struct Choice {
    /// `None` for the Mac's default.
    output: Option<OutputId>,
    /// It was not connected, so the default is used until the next choice.
    missing: bool,
    /// Whether the caller knows that it is missing.
    told: bool,
}

impl Shared {
    fn new(hardware: &'static dyn Hardware) -> Self {
        Self {
            hardware,
            clock: HostClock::new(),
            meter: Meter::default(),
            renderer: RendererSlot::new(),
            device: AtomicU32::new(kAudioObjectUnknown),
            panicked: AtomicBool::new(false),
            service_restarted: AtomicBool::new(false),
            workgroup: Mutex::new(None),
            group: AudioGroup::default(),
            watcher: Mutex::new(None),
            choice: Mutex::default(),
        }
    }

    fn choose(&self, output: Option<OutputId>) {
        *lock(&self.choice) = Choice {
            output,
            ..Choice::default()
        };
        self.wake_watcher();
    }

    fn wake_watcher(&self) {
        if let Some(watcher) = &*lock(&self.watcher) {
            watcher.unpark();
        }
    }

    /// The device to play on now, if there is one. Marks a chosen device that is not
    /// connected as missing, but only once there is another to use instead.
    fn target(&self) -> Option<AudioObjectID> {
        let default = self.hardware.default_output();
        // Held to the end, so that a new choice is not marked for the old one.
        let mut choice = lock(&self.choice);
        let Some(OutputId(uid)) = choice.output.as_ref().filter(|_| !choice.missing) else {
            return default;
        };
        let is_alive = |device: &AudioObjectID| self.hardware.is_alive(*device);
        let chosen = self.hardware.device_with_uid(uid).filter(is_alive);
        if chosen.is_some() {
            return chosen;
        }
        // If the chosen device was the default too, the Mac may still name it for a
        // moment after it has gone.
        let default = default.filter(is_alive);
        choice.missing = default.is_some();
        default
    }

    /// The missing device, if the caller has not been told. Only for telling the caller
    /// now.
    fn untold_missing(&self) -> Option<OutputId> {
        let mut choice = lock(&self.choice);
        if !choice.missing || mem::replace(&mut choice.told, true) {
            return None;
        }
        choice.output.clone()
    }
}

struct Renderer {
    render: RenderFn,
    /// Half for the left and half for the right.
    scratch: Box<[f32]>,
    /// As much again for each further pair of outputs. There is room for the most, because
    /// the stream can move to a device with more of them.
    more: Box<[f32]>,
    sample_rate: u32,
}

/// Hands the renderer to the audio thread without locks.
///
/// Whoever moves `state` from `READY` to `BUSY` has sole use of the renderer.
/// The audio thread tries once and plays silence if it fails. Other threads
/// wait, which takes at most one callback.
struct RendererSlot {
    state: AtomicU8,
    renderer: UnsafeCell<Option<Renderer>>,
}

/// There is no renderer, and the audio thread must not look.
const EMPTY: u8 = 0;
const READY: u8 = 1;
const BUSY: u8 = 2;

// SAFETY: `state` gives one thread at a time access to `renderer`, whose
// contents may move between threads because `RenderFn` is `Send`.
unsafe impl Sync for RendererSlot {}

impl RendererSlot {
    fn new() -> Self {
        Self {
            state: AtomicU8::new(EMPTY),
            renderer: UnsafeCell::new(None),
        }
    }

    /// Runs `action` with the renderer unless it is missing or in use.
    /// Real-time safe if `action` is, and it must not panic.
    fn try_with(&self, action: impl FnOnce(&mut Renderer)) -> bool {
        // Acquire pairs with the Release stores below, so this thread sees
        // everything the last user did to the renderer.
        let claim = self
            .state
            .compare_exchange(READY, BUSY, Ordering::Acquire, Ordering::Relaxed);
        if claim.is_err() {
            return false;
        }
        // SAFETY: this thread moved `state` to BUSY, so no other thread uses
        // the renderer until the store below.
        if let Some(renderer) = unsafe { &mut *self.renderer.get() } {
            action(renderer);
        }
        self.state.store(READY, Ordering::Release);
        true
    }

    /// Puts a renderer in. Only the thread that owns the output calls this.
    /// It fails if `remove` gave up on a callback that never finished.
    fn install(&self, renderer: Renderer) -> Result<(), AudioError> {
        // Acquire pairs with the Release in `remove`.
        if self.state.load(Ordering::Acquire) != EMPTY {
            return Err(AudioError::System {
                operation: "stop the last stream",
                status: -1,
            });
        }
        // SAFETY: the audio thread does not touch an EMPTY slot, and only the
        // owner of the output fills or empties it.
        unsafe { *self.renderer.get() = Some(renderer) };
        // Release publishes the renderer written above.
        self.state.store(READY, Ordering::Release);
        Ok(())
    }

    /// Takes the renderer out and drops it, waiting for a callback in progress.
    fn remove(&self) {
        let deadline = Instant::now() + CALLBACK_TIMEOUT;
        loop {
            match self
                .state
                .compare_exchange(READY, BUSY, Ordering::Acquire, Ordering::Relaxed)
            {
                Ok(_) => break,
                Err(EMPTY) => return,
                // Rather leave the renderer in place, unfreed, than free it
                // while a stuck callback is using it.
                Err(_) if Instant::now() > deadline => return,
                Err(_) => thread::sleep(Duration::from_micros(100)),
            }
        }
        // SAFETY: this thread moved `state` to BUSY, as in `try_with`.
        let renderer = unsafe { (*self.renderer.get()).take() };
        self.state.store(EMPTY, Ordering::Release);
        drop(renderer);
    }
}

/// CoreAudio calls this on the device's audio thread for each block.
///
/// Real-time safe if `render` is.
///
/// # Safety
///
/// `client` must be a `&'static Shared`. The other pointers must be valid, as
/// CoreAudio promises. `output` must hold 32-bit floats, which `configure`
/// checks.
unsafe extern "C-unwind" fn io_proc(
    device: AudioObjectID,
    _now: NonNull<AudioTimeStamp>,
    _input: NonNull<AudioBufferList>,
    _input_time: NonNull<AudioTimeStamp>,
    output: NonNull<AudioBufferList>,
    output_time: NonNull<AudioTimeStamp>,
    client: *mut c_void,
) -> i32 {
    // SAFETY: the caller promises this is a `&'static Shared`.
    let shared = unsafe { &*client.cast::<Shared>() };
    let started = shared.clock.now();
    // Relaxed: the value stands alone. The renderer has its own protection.
    if shared.device.load(Ordering::Relaxed) != device {
        return 0; // CoreAudio has already filled the buffers with silence.
    }
    // SAFETY: CoreAudio passes `mNumberBuffers` buffers, one after another.
    // The pointer comes from the whole list, not from its one-element array.
    let buffers = unsafe {
        let first = (&raw mut (*output.as_ptr()).mBuffers).cast::<AudioBuffer>();
        std::slice::from_raw_parts_mut(first, (*output.as_ptr()).mNumberBuffers as usize)
    };
    // SAFETY: the caller promises this is valid.
    let output_time = unsafe { output_time.as_ref() };

    let frames = buffers.iter().map(frames_in).max().unwrap_or(0);
    let channels = buffers.iter().map(|b| b.mNumberChannels as usize);
    let total = channels.fold(0, usize::saturating_add);
    if output_time
        .mFlags
        .contains(AudioTimeStampFlags::SampleTimeValid)
    {
        shared
            .meter
            .record_position(output_time.mSampleTime, frames);
    } else {
        shared.meter.forget_position();
    }
    let mut sample_rate = 0;
    // When the device needs the first sample, if it says so.
    let due = output_time
        .mFlags
        .contains(AudioTimeStampFlags::HostTimeValid)
        .then(|| shared.clock.to_nanos(output_time.mHostTime));
    let time = due.unwrap_or(shared.clock.to_nanos(started));
    let _flush = FlushDenormals::new();
    shared.renderer.try_with(|renderer| {
        sample_rate = renderer.sample_rate;
        // Relaxed: only this thread sets the flag while a stream runs.
        if shared.panicked.load(Ordering::Relaxed) {
            return;
        }
        // Letting a panic continue into CoreAudio would end the whole program.
        // The panic itself allocates and prints, so this one block may be late.
        let result = catch_unwind(AssertUnwindSafe(|| {
            // A channel without a partner stays silent.
            let pairs = (total / 2).saturating_sub(1).min(MORE_PAIRS);
            let room = pairs * renderer.scratch.len();
            let more = renderer.more.get_mut(..room).unwrap_or_default();
            render_in_blocks(
                &mut *renderer.render,
                (&mut renderer.scratch, more),
                frames,
                (time, sample_rate),
                |offset, left, right, more| {
                    let mut first = 0;
                    for buffer in buffers.iter_mut() {
                        // A stream that is turned off counts too, so that the
                        // others keep their places.
                        let channels = Channels {
                            count: buffer.mNumberChannels as usize,
                            first,
                            total,
                        };
                        first = first.saturating_add(channels.count);
                        // SAFETY: CoreAudio owns this buffer and lends it to us
                        // for this call. Nothing else refers to it.
                        let samples = unsafe { samples_in(buffer) };
                        copy_to_channels(left, right, more, samples, channels, offset);
                    }
                },
            );
        }));
        if let Err(panic) = result {
            // Freeing is not allowed here, so leak it. This happens once.
            mem::forget(panic);
            shared.panicked.store(true, Ordering::Relaxed);
        }
    });

    let finished = shared.clock.now();
    // Without a time from the device, allow the length of the block.
    let deadline = due.unwrap_or(time.saturating_add(frames_to_nanos(frames as u64, sample_rate)));
    shared.meter.record(
        shared.clock.to_nanos(started),
        shared.clock.to_nanos(finished),
        deadline,
    );
    0
}

/// Frames that fit in a buffer. Real-time safe.
fn frames_in(buffer: &AudioBuffer) -> usize {
    let samples = buffer.mDataByteSize as usize / size_of::<f32>();
    samples
        .checked_div(buffer.mNumberChannels as usize)
        .unwrap_or(0)
}

/// Real-time safe.
///
/// # Safety
///
/// `buffer` must be null or point to `mDataByteSize` bytes of 32-bit floats
/// that nothing else uses while the result lives.
unsafe fn samples_in(buffer: &mut AudioBuffer) -> &mut [f32] {
    if buffer.mData.is_null() {
        return &mut []; // The device's stream is turned off.
    }
    let length = buffer.mDataByteSize as usize / size_of::<f32>();
    // SAFETY: the caller promises the size and sole use. CoreAudio aligns its
    // buffers for the samples they hold.
    unsafe { std::slice::from_raw_parts_mut(buffer.mData.cast(), length) }
}

/// Counts overloads. CoreAudio usually calls this on the device's audio thread,
/// so it is real-time safe.
///
/// # Safety
///
/// `client` must be a `&'static Shared`.
unsafe extern "C-unwind" fn on_overload(
    _object: AudioObjectID,
    _count: u32,
    _addresses: NonNull<AudioObjectPropertyAddress>,
    client: *mut c_void,
) -> i32 {
    // SAFETY: the caller promises this is a `&'static Shared`.
    let shared = unsafe { &*client.cast::<Shared>() };
    shared.meter.record_overload();
    0
}

/// Wakes the watcher. None of the properties it listens to are reported on the
/// audio thread, so it may lock.
///
/// # Safety
///
/// `client` must be a `&'static Shared`.
unsafe extern "C-unwind" fn on_change(
    _object: AudioObjectID,
    _count: u32,
    _addresses: NonNull<AudioObjectPropertyAddress>,
    client: *mut c_void,
) -> i32 {
    // SAFETY: the caller promises this is a `&'static Shared`.
    let shared = unsafe { &*client.cast::<Shared>() };
    shared.wake_watcher();
    0
}

/// Tells the watcher that the audio service restarted, and wakes it. Like
/// `on_change`, it does not run on the audio thread.
///
/// # Safety
///
/// `client` must be a `&'static Shared`.
unsafe extern "C-unwind" fn on_service_restart(
    object: AudioObjectID,
    count: u32,
    addresses: NonNull<AudioObjectPropertyAddress>,
    client: *mut c_void,
) -> i32 {
    // SAFETY: the caller promises this is a `&'static Shared`.
    let shared = unsafe { &*client.cast::<Shared>() };
    // Relaxed: the value stands alone.
    shared.service_restarted.store(true, Ordering::Relaxed);
    // SAFETY: the caller makes the same promises to us.
    unsafe { on_change(object, count, addresses, client) }
}

/// Asks macOS to report changes to a property until dropped.
struct Listener {
    object: AudioObjectID,
    selector: AudioObjectPropertySelector,
    callback: AudioObjectPropertyListenerProc,
    shared: &'static Shared,
}

impl Listener {
    fn new(
        shared: &'static Shared,
        object: AudioObjectID,
        selector: AudioObjectPropertySelector,
        callback: AudioObjectPropertyListenerProc,
    ) -> Result<Self, AudioError> {
        // SAFETY: the callbacks need a `Shared` that lives for ever, and this
        // one does.
        unsafe {
            shared
                .hardware
                .add_listener(object, selector, callback, client(shared))?;
        }
        Ok(Self {
            object,
            selector,
            callback,
            shared,
        })
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        // SAFETY: these are the values the listener was added with.
        unsafe {
            self.shared.hardware.remove_listener(
                self.object,
                self.selector,
                self.callback,
                client(self.shared),
            );
        }
    }
}

fn client(shared: &'static Shared) -> *mut c_void {
    ptr::from_ref(shared).cast_mut().cast()
}

/// One device playing. Dropping it stops the device.
struct Session {
    shared: &'static Shared,
    device: AudioObjectID,
    io_proc: AudioDeviceIOProcID,
    _listeners: [Listener; 3],
}

impl Session {
    /// Starts a device that `configure` has prepared, with the result of that.
    fn start(
        shared: &'static Shared,
        device: AudioObjectID,
        config: StreamConfig,
    ) -> Result<Self, AudioError> {
        let listeners = [
            Listener::new(
                shared,
                device,
                kAudioDeviceProcessorOverload,
                Some(on_overload),
            )?,
            Listener::new(
                shared,
                device,
                kAudioDevicePropertyDeviceIsAlive,
                Some(on_change),
            )?,
            Listener::new(
                shared,
                device,
                kAudioDevicePropertyNominalSampleRate,
                Some(on_change),
            )?,
        ];
        // SAFETY: `io_proc` gets the `Shared` it requires, which lives for ever.
        let io_proc = unsafe {
            shared
                .hardware
                .connect(device, Some(io_proc), client(shared))?
        };
        // From here on, dropping the session cleans up.
        let session = Self {
            shared,
            device,
            io_proc,
            _listeners: listeners,
        };
        let workgroup = shared.hardware.workgroup(device);
        lock(&shared.workgroup).clone_from(&workgroup);
        shared.meter.forget_position();
        shared.device.store(device, Ordering::Relaxed);
        // SAFETY: `io_proc` was connected to this device above.
        unsafe { shared.hardware.start(device, io_proc)? };
        // The audio thread manages alone until the others have joined.
        shared.group.open_with(config, workgroup);
        Ok(session)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // A callback that still arrives finds another device's number, and
        // plays silence. If the same device has started again by then, the
        // renderer still goes to only one callback at a time.
        // SAFETY: `io_proc` was connected to this device, and this is its last
        // use.
        unsafe { self.shared.hardware.disconnect(self.device, self.io_proc) };
        self.shared
            .device
            .store(kAudioObjectUnknown, Ordering::Relaxed);
        *lock(&self.shared.workgroup) = None;
        self.shared.group.close();
    }
}

/// Remembers a device's own sample rate while a stream uses another one, and
/// puts it back when dropped. If that does not work, because the device has gone
/// or is slow, the rate is kept for the device's next use. Nothing can put it back after a crash.
struct BorrowedRate {
    hardware: &'static dyn Hardware,
    /// Only for a device without a UID. Others may return with another number,
    /// and theirs may pass to another device.
    device: AudioObjectID,
    /// Read before borrowing, because a device that has gone cannot be asked.
    uid: Option<String>,
    change: RateChange,
    /// Whether the caller has been told.
    reported: bool,
}

impl BorrowedRate {
    /// Whether this is the device whose rate was borrowed.
    fn is_for(&self, device: AudioObjectID) -> bool {
        match (&self.uid, self.hardware.uid(device)) {
            (Some(borrowed), Some(uid)) => *borrowed == uid,
            // It may only have stopped answering for a moment.
            (Some(_), None) => self.device == device && !self.hardware.is_alive(device),
            (None, Some(_)) => false,
            // Without UIDs to compare, the number has to do.
            (None, None) => self.device == device,
        }
    }

    /// The number the device has now, if it is connected.
    fn connected(&self) -> Option<AudioObjectID> {
        let device = match &self.uid {
            Some(uid) => self.hardware.device_with_uid(uid)?,
            None => self.device,
        };
        self.hardware.is_alive(device).then_some(device)
    }

    /// The change, if the device now has our rate and the caller has not been
    /// told yet.
    fn news(&mut self) -> Option<RateChange> {
        let device = self.connected()?;
        let took_effect = self.hardware.sample_rate(device) == Ok(self.change.to);
        took_effect.then(|| self.untold()).flatten()
    }

    /// The change, unless the caller has been told. Only for a change that has
    /// taken effect, and only for telling the caller now.
    fn untold(&mut self) -> Option<RateChange> {
        (!mem::replace(&mut self.reported, true)).then_some(self.change)
    }

    /// Returns whether there is nothing left to give back.
    fn give_back(&self) -> bool {
        let Some(device) = self.connected() else {
            return false;
        };
        match self.hardware.sample_rate(device) {
            // Something else chose this rate since.
            Ok(rate) if rate != self.change.to => true,
            // Nobody chooses a rate that cannot be right, so replace that too.
            Ok(_) | Err(AudioError::ImplausibleDevice) => {
                // Waiting lets a stream that starts next see the settled rate.
                let _ = set_sample_rate(self.hardware, device, self.change.from);
                // It may have refused, left or taken too long.
                let rate = self.hardware.sample_rate(device);
                rate.is_ok_and(|rate| rate != self.change.to)
            }
            Err(_) => false,
        }
    }
}

impl Drop for BorrowedRate {
    fn drop(&mut self) {
        if !self.give_back()
            && let Some(uid) = self.uid.take()
        {
            self.hardware.state().keep(uid, self.change);
        }
    }
}

/// What the watcher should do about the devices it sees.
#[derive(Debug, PartialEq, Eq)]
enum Action {
    Keep,
    /// Play on this device instead, or start again if it is the same one.
    Switch(AudioObjectID),
    /// Stop using the device, and wait for another.
    Release,
    /// Stop the stream, because the device now has this rate.
    StopForRate(u32),
}

/// The device in use, as the watcher finds it.
#[derive(Clone, Copy)]
struct Current {
    device: AudioObjectID,
    alive: bool,
    /// `None` if the device did not answer, or its answer cannot be right.
    sample_rate: Option<u32>,
    /// The audio service restarted, so everything must be set up again.
    service_restarted: bool,
    /// It stopped asking for samples.
    stalled: bool,
}

/// `target` is the device to play on, if there is one.
fn next_action(current: Option<Current>, target: Option<AudioObjectID>, wanted: u32) -> Action {
    let Some(current) = current else {
        return target.map_or(Action::Keep, Action::Switch);
    };
    match (target, current.sample_rate) {
        (Some(device), _) if device != current.device => Action::Switch(device),
        _ if !current.alive => Action::Release,
        // The device may have come back at another rate. Setting it up again
        // asks for ours.
        _ if current.service_restarted => Action::Switch(current.device),
        (_, Some(rate)) if rate != wanted => Action::StopForRate(rate),
        _ if current.stalled => Action::Switch(current.device),
        _ => Action::Keep,
    }
}

/// Notices when callbacks stop arriving.
struct Progress {
    device: AudioObjectID,
    callbacks: u64,
    /// When the count last changed, or the device last started.
    since: Instant,
    /// How long to wait for callbacks. It grows after each restart, so that a
    /// very slow device gets the chance to begin.
    patience: Duration,
    reported: bool,
}

impl Progress {
    fn new(device: AudioObjectID, callbacks: u64, since: Instant) -> Self {
        Self {
            device,
            callbacks,
            since,
            patience: STALL_TIME,
            reported: false,
        }
    }

    /// Gives a device that has just started its full time to begin, from this
    /// count. Another device does not inherit the last one's stall.
    fn started(&mut self, device: AudioObjectID, callbacks: u64, now: Instant) {
        if device != self.device {
            *self = Self::new(device, callbacks, now);
        }
        self.callbacks = callbacks;
        self.since = now;
    }

    /// Whether the device has gone too long without asking for samples.
    fn is_stalled(&mut self, callbacks: u64, now: Instant) -> bool {
        if callbacks != self.callbacks {
            *self = Self::new(self.device, callbacks, now);
        }
        now.saturating_duration_since(self.since) >= self.patience
    }
}

/// A device that has started but not asked for a block yet. Until it does, the
/// caller must not hear that sound has returned.
struct Starting {
    config: StreamConfig,
    /// The count when it started.
    callbacks: u64,
}

/// The watcher thread's own state.
struct Watching {
    shared: &'static Shared,
    /// What `start` returned.
    config: StreamConfig,
    // The session drops first, so the device has stopped before it gets its own
    // rate back.
    session: Option<Session>,
    /// Set while a device has our sample rate instead of its own. It outlives
    /// the session, so a device that fails or falls silent for a moment is
    /// neither forgotten nor switched back and forth.
    borrowed: Option<BorrowedRate>,
    events: Sender<AudioEvent>,
    quit: Arc<AtomicBool>,
    reported_panic: bool,
    progress: Progress,
    /// Only set while there is a session.
    starting: Option<Starting>,
    /// Without these, the regular check still notices most changes.
    system: Vec<Listener>,
}

impl Watching {
    fn new(
        shared: &'static Shared,
        config: StreamConfig,
        session: Session,
        borrowed: Option<BorrowedRate>,
        events: Sender<AudioEvent>,
        quit: Arc<AtomicBool>,
    ) -> Self {
        let progress = Progress::new(session.device, 0, Instant::now());
        Self {
            shared,
            config,
            session: Some(session),
            borrowed,
            events,
            quit,
            reported_panic: false,
            progress,
            starting: None,
            system: Vec::new(),
        }
    }

    /// Watches until told to quit, and returns the borrowed rate. A stream that
    /// ends by itself gives the rate back instead.
    fn run(mut self) -> Option<BorrowedRate> {
        self.listen_to_system();
        loop {
            thread::park_timeout(self.pause());
            if self.quit.load(Ordering::Relaxed) {
                // The device must stop before its rate changes.
                self.session = None;
                return self.borrowed.take();
            }
            if self.check(Instant::now()).is_break() {
                return None;
            }
        }
    }

    /// How long to sleep between checks.
    fn pause(&self) -> Duration {
        if self.starting.is_some() {
            FIRST_BLOCK_INTERVAL
        } else if self.session.is_some() {
            CHECK_INTERVAL
        } else {
            RETRY_INTERVAL
        }
    }

    fn listen_to_system(&mut self) {
        // Drop the old ones first. Removing them later would remove the new
        // ones, because macOS cannot tell them apart.
        self.system.clear();
        let callbacks: [(_, AudioObjectPropertyListenerProc); 2] = [
            (kAudioHardwarePropertyDefaultOutputDevice, Some(on_change)),
            (
                kAudioHardwarePropertyServiceRestarted,
                Some(on_service_restart),
            ),
        ];
        let system = kAudioObjectSystemObject as AudioObjectID;
        self.system
            .extend(callbacks.into_iter().filter_map(|(property, callback)| {
                Listener::new(self.shared, system, property, callback).ok()
            }));
    }

    /// Looks at the devices once and does what is needed. Breaks if the stream
    /// is over.
    fn check(&mut self, now: Instant) -> ControlFlow<()> {
        if !self.reported_panic && self.shared.panicked.load(Ordering::Relaxed) {
            self.reported_panic = true;
            self.report(AudioEvent::RenderPanicked);
        }
        // Apple says that a restart loses everything a program has set up.
        let restarted = self.shared.service_restarted.swap(false, Ordering::Relaxed);
        if restarted {
            self.listen_to_system();
        }
        let callbacks = self.shared.meter.stats().callbacks;
        let sound_flows = |starting: &mut Starting| starting.callbacks != callbacks;
        if let Some(Starting { config, .. }) = self.starting.take_if(sound_flows) {
            let rate_change = self.untold_change();
            self.report(AudioEvent::DeviceChanged {
                config,
                rate_change,
            });
        }
        let stalled = self.session.is_some() && self.progress.is_stalled(callbacks, now);
        if stalled {
            self.progress.patience = (self.progress.patience * 2).min(MAX_STALL_TIME);
            self.give_up_waiting();
            if !self.progress.reported {
                self.progress.reported = true;
                self.report(AudioEvent::Stalled);
            }
        }
        let hardware = self.shared.hardware;
        let current = self.session.as_ref().map(|session| Current {
            device: session.device,
            alive: hardware.is_alive(session.device),
            sample_rate: hardware.sample_rate(session.device).ok(),
            service_restarted: restarted,
            stalled,
        });
        let target = self.shared.target();
        if let Some(output) = self.shared.untold_missing() {
            self.report(AudioEvent::OutputMissing(output));
        }
        let action = next_action(current, target, self.config.sample_rate);
        if let Some(rate) = self.act(action, now) {
            self.session = None;
            self.report(AudioEvent::SampleRateChanged(rate));
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    }

    /// Returns a sample rate if the stream must stop because of it.
    fn act(&mut self, action: Action, now: Instant) -> Option<u32> {
        if action != Action::Keep {
            self.give_up_waiting();
        }
        match action {
            Action::Keep => {}
            Action::StopForRate(rate) => return Some(rate),
            Action::Release => self.release(),
            Action::Switch(device) => {
                // Stop the old device before another one starts, and give it its
                // own rate back. That comes first because the new device may be
                // a combined one, which follows the old one's rate.
                let was_playing = self.session.take().is_some();
                drop(self.borrowed.take_if(|borrowed| !borrowed.is_for(device)));
                // Changing rates takes time, and `stop` may be waiting.
                if self.quit.load(Ordering::Relaxed) {
                    return None;
                }
                match self.play_on(device, now) {
                    Ok(config) if self.session.is_none() => return Some(config.sample_rate),
                    // `check` reports it once sound flows.
                    Ok(_) => {}
                    // The device may still be appearing. Try again soon.
                    Err(_) => {
                        // It keeps our rate until the stream leaves it.
                        if let Some(change) = self.borrowed.as_mut().and_then(BorrowedRate::news) {
                            self.report(AudioEvent::DeviceRateSet(change));
                        }
                        if was_playing {
                            self.report_lost();
                        }
                    }
                }
            }
        }
        None
    }

    /// Starts a device if it can run at the stream's rate.
    fn play_on(&mut self, device: AudioObjectID, now: Instant) -> Result<StreamConfig, AudioError> {
        let hardware = self.shared.hardware;
        let config = configure(hardware, device, self.config, &mut self.borrowed)?;
        if config.sample_rate == self.config.sample_rate {
            // The old session is over, so its last callbacks are in this count.
            let callbacks = self.shared.meter.stats().callbacks;
            self.session = Some(Session::start(self.shared, device, config)?);
            // Changing the rate may have taken a while.
            let now = now.max(Instant::now());
            self.progress.started(device, callbacks, now);
            self.starting = Some(Starting { config, callbacks });
        }
        Ok(config)
    }

    /// Stops waiting for a device's first block. The caller still hears about
    /// its new rate, because `DeviceChanged` may never come.
    fn give_up_waiting(&mut self) {
        if self.starting.take().is_some()
            && let Some(change) = self.untold_change()
        {
            self.report(AudioEvent::DeviceRateSet(change));
        }
    }

    /// The change to the rate of a device that has started, if the caller has
    /// not been told. A device only starts once it has our rate, so there is no
    /// need to ask it. It may be gone by now.
    fn untold_change(&mut self) -> Option<RateChange> {
        self.borrowed.as_mut().and_then(BorrowedRate::untold)
    }

    fn release(&mut self) {
        self.session = None;
        self.report_lost();
    }

    fn report_lost(&mut self) {
        // If it comes back and is still silent, the caller must hear that.
        self.progress.reported = false;
        self.report(AudioEvent::DeviceLost);
    }

    fn report(&self, event: AudioEvent) {
        // This fails only if the output is being dropped, and then nobody
        // needs to know.
        let _ = self.events.send(event);
    }
}

/// Sets a device up as close to `wanted` as it allows, and returns the result.
///
/// A device may offer a setting and then refuse it. It still works with its own
/// settings, so failed changes are ignored and the result says what it does.
///
/// If this changes the sample rate, `borrowed` says so, even when this fails.
/// It must be empty or belong to the same device.
fn configure(
    hardware: &'static dyn Hardware,
    device: AudioObjectID,
    wanted: StreamConfig,
    borrowed: &mut Option<BorrowedRate>,
) -> Result<StreamConfig, AudioError> {
    let rate = hardware.sample_rate(device)?;
    // The device may stop answering while it changes its rate.
    let uid = hardware.uid(device);
    let borrow = |change| BorrowedRate {
        hardware,
        device,
        uid: uid.clone(),
        change,
        reported: false,
    };
    match borrowed {
        // It may have returned with another number.
        Some(borrowed) => borrowed.device = device,
        // It may have left with our rate, and come back with it. If something
        // else has changed the rate since, that is now the device's own.
        None => {
            let kept = uid.as_ref().and_then(|uid| hardware.state().take_kept(uid));
            *borrowed = kept.filter(|change| change.to == rate).map(borrow);
        }
    }
    // `io_proc` writes 32-bit floats, so refuse a device that wants anything
    // else.
    if !hardware.takes_floats(device)? {
        return Err(AudioError::UnsupportedFormat);
    }
    if rate != wanted.sample_rate
        && hardware.offers_sample_rate(device, wanted.sample_rate) == Ok(true)
        && set_sample_rate(hardware, device, wanted.sample_rate).is_ok()
    {
        // The latest rate that was not ours is the one to go back to.
        let own_rate = match borrowed {
            Some(borrowed) if borrowed.change.to == rate => borrowed.change.from,
            _ => rate,
        };
        let mut remember = |to| {
            let change = RateChange { from: own_rate, to };
            match borrowed {
                Some(borrowed) => {
                    borrowed.change = change;
                    borrowed.reported = false;
                }
                None => *borrowed = Some(borrow(change)),
            }
        };
        if wanted.sample_rate != own_rate {
            remember(wanted.sample_rate);
        }
        if hardware.sample_rate(device) != Ok(wanted.sample_rate) {
            // It took too long or fell silent. Ask for the old rate, in case it
            // still changes. If it changes even later, that looks like another
            // program's doing, and ends the stream with the true rate.
            let _ = set_sample_rate(hardware, device, rate);
            if hardware.sample_rate(device) == Ok(rate) {
                if rate == own_rate {
                    *borrowed = None;
                } else {
                    remember(rate);
                }
            }
        } else {
            if wanted.sample_rate == own_rate {
                // It has its own rate again, so there is nothing to give back.
                *borrowed = None;
            }
            if !hardware.takes_floats(device)? {
                // The new rate came with another format.
                return Err(AudioError::UnsupportedFormat);
            }
        }
    }
    let frames = hardware
        .buffer_frames_range(device)
        .map(|range| wanted.buffer_frames.min(*range.end()).max(*range.start()))
        .ok()
        // Never ask for a size that cannot be right, whatever the device offers.
        .filter(|frames| BUFFER_FRAMES.contains(frames))
        .unwrap_or(wanted.buffer_frames);
    let _ = hardware.set_buffer_frames(device, frames);
    let accepted = StreamConfig {
        sample_rate: hardware.sample_rate(device)?,
        buffer_frames: hardware.buffer_frames(device)?,
    };
    if BUFFER_FRAMES.contains(&accepted.buffer_frames) {
        Ok(accepted)
    } else {
        Err(AudioError::ImplausibleDevice)
    }
}

/// Asks the device to change its rate and waits for that to happen. An error
/// means it refused. It may still be on its way after the wait, so the caller
/// must check the rate.
fn set_sample_rate(
    hardware: &dyn Hardware,
    device: AudioObjectID,
    rate: u32,
) -> Result<(), AudioError> {
    hardware.set_sample_rate(device, rate)?;
    let deadline = Instant::now() + RATE_CHANGE_TIMEOUT;
    let is_changing = || match hardware.sample_rate(device) {
        Ok(now) => now != rate,
        // The device may report nonsense on the way.
        Err(error) => error == AudioError::ImplausibleDevice,
    };
    while is_changing() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

/// Nothing here can leave the value half changed, so a panic elsewhere does not
/// matter.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::audio::Extra;
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;
    use std::sync::atomic::AtomicPtr;

    use crate::macos::hardware::{HardwareState, whole_rate};

    /// Counts allocations and frees on threads that ask for it.
    struct CountingAllocator;

    #[global_allocator]
    static ALLOCATOR: CountingAllocator = CountingAllocator;

    thread_local! {
        static COUNT: Cell<Option<u32>> = const { Cell::new(None) };
    }

    fn count_one() {
        COUNT.set(COUNT.get().map(|count| count + 1));
    }

    // SAFETY: every call goes to the system allocator unchanged.
    unsafe impl GlobalAlloc for CountingAllocator {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            count_one();
            // SAFETY: the caller's promises are passed on.
            unsafe { System.alloc(layout) }
        }

        unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
            count_one();
            // SAFETY: the caller's promises are passed on.
            unsafe { System.dealloc(pointer, layout) }
        }
    }

    fn allocations_in(action: impl FnOnce()) -> u32 {
        COUNT.set(Some(0));
        action();
        COUNT.replace(None).unwrap_or(0)
    }

    const DEVICE: AudioObjectID = 7;

    fn shared_with(
        frames: usize,
        mut render: impl FnMut(&mut [f32], &mut [f32]) + Send + 'static,
    ) -> &'static Shared {
        timed_with(frames, move |left, right, _| render(left, right))
    }

    /// As `shared_with`, but `render` is also given the rest of each block.
    fn timed_with(
        frames: usize,
        render: impl FnMut(&mut [f32], &mut [f32], Extra<'_>) + Send + 'static,
    ) -> &'static Shared {
        let shared: &Shared = Box::leak(Box::new(Shared::new(&CoreAudio)));
        shared.device.store(DEVICE, Ordering::Relaxed);
        let installed = shared.renderer.install(Renderer {
            render: Box::new(render),
            scratch: vec![0.0; frames * 2].into(),
            more: vec![0.0; frames * 2 * MORE_PAIRS].into(),
            sample_rate: 48_000,
        });
        assert_eq!(installed, Ok(()));
        shared
    }

    /// The same memory layout as an `AudioBufferList` with up to two buffers.
    #[repr(C)]
    struct TwoBuffers {
        count: u32,
        buffers: [AudioBuffer; 2],
    }

    fn buffer(samples: &mut [f32], channels: u32) -> AudioBuffer {
        AudioBuffer {
            mNumberChannels: channels,
            mDataByteSize: size_of_val(samples) as u32,
            mData: samples.as_mut_ptr().cast(),
        }
    }

    /// Calls `io_proc` as a device with a stereo stream and a mono stream would.
    fn call(
        shared: &'static Shared,
        device: AudioObjectID,
        frames: usize,
        due: Option<u64>,
    ) -> Output {
        call_at(shared, device, frames, due, None)
    }

    /// As `call`, with the block's position on the device's clock.
    fn call_at(
        shared: &'static Shared,
        device: AudioObjectID,
        frames: usize,
        due: Option<u64>,
        position: Option<f64>,
    ) -> Output {
        let streams = &[2, 1];
        call_proc(io_proc, shared, device, streams, frames, due, position)
    }

    type IoProc = unsafe extern "C-unwind" fn(
        AudioObjectID,
        NonNull<AudioTimeStamp>,
        NonNull<AudioBufferList>,
        NonNull<AudioTimeStamp>,
        NonNull<AudioBufferList>,
        NonNull<AudioTimeStamp>,
        *mut c_void,
    ) -> i32;

    /// `callback` must need a `&'static Shared`, as `io_proc` does. `streams` holds
    /// the number of channels in each stream.
    fn call_proc(
        callback: IoProc,
        shared: &'static Shared,
        device: AudioObjectID,
        streams: &[u32],
        frames: usize,
        due: Option<u64>,
        position: Option<f64>,
    ) -> Output {
        let samples = |channels: &u32| vec![0.0; frames * *channels as usize];
        let mut out = Output {
            streams: streams.iter().map(samples).collect(),
            allocations: 0,
        };
        let mut list = TwoBuffers {
            count: streams.len() as u32,
            buffers: [buffer(&mut [], 0), buffer(&mut [], 0)],
        };
        assert!(streams.len() <= list.buffers.len());
        for (i, samples) in out.streams.iter_mut().enumerate() {
            list.buffers[i] = buffer(samples, streams[i]);
        }
        // SAFETY: all fields are numbers, so zero is valid.
        let mut time: AudioTimeStamp = unsafe { mem::zeroed() };
        if let Some(due) = due {
            time.mHostTime = due;
            time.mFlags |= AudioTimeStampFlags::HostTimeValid;
        }
        if let Some(position) = position {
            time.mSampleTime = position;
            time.mFlags |= AudioTimeStampFlags::SampleTimeValid;
        }
        let time = NonNull::from(&mut time);
        let list = NonNull::from(&mut list).cast();
        // SAFETY: the pointers are valid, the buffers hold floats, and `shared`
        // lives for ever.
        out.allocations = allocations_in(|| unsafe {
            callback(device, time, list, time, list, time, client(shared));
        });
        out
    }

    struct Output {
        /// The samples of each stream.
        streams: Vec<Vec<f32>>,
        allocations: u32,
    }

    /// Plays 150 samples on a device with these streams. The left counts up from 0,
    /// and the right is -3 times as much.
    fn play_counting(streams: &[u32]) -> Vec<Vec<f32>> {
        let mut next = 0.0;
        let shared = shared_with(64, move |left, right| {
            assert!(left.len() <= 64 && left.len() == right.len());
            for (left, right) in left.iter_mut().zip(right) {
                (*left, *right) = (next, -3.0 * next);
                next += 1.0;
            }
        });
        let out = call_proc(io_proc, shared, DEVICE, streams, 150, None, None);
        assert_eq!(out.allocations, 0);
        assert_eq!(shared.meter.stats().callbacks, 1);
        out.streams
    }

    #[test]
    fn callback_splits_blocks_and_fills_every_channel() {
        let counting = |step: f32| -> Vec<_> { (0..150).map(|i| i as f32 * step).collect() };
        let (left, right) = (counting(1.0), counting(-3.0));
        let sides = left.iter().zip(&right);
        let both: Vec<_> = sides.flat_map(|(left, right)| [*left, *right]).collect();
        // Half of 1 - 3.
        assert_eq!(play_counting(&[1]), [counting(-1.0)]);
        assert_eq!(play_counting(&[2]), std::slice::from_ref(&both));
        assert_eq!(play_counting(&[1, 1]), [left, right]);
        assert_eq!(play_counting(&[2, 1]), [both, vec![0.0; 150]]);
    }

    /// Every sample says which side it is for and when it is played.
    #[test]
    fn a_device_of_8_channels_gets_each_pair_in_one_stream_or_in_several() {
        for streams in [&[8][..], &[2, 6], &[4, 4], &[1, 7]] {
            let mut next = 0.0;
            let shared = timed_with(64, move |left, right, extra| {
                let length = left.len();
                assert_eq!(extra.more.len(), 6 * length);
                let (first, rest) = extra.more.split_at_mut(2 * length);
                // Nothing is sent to the third pair.
                let last = &mut rest[2 * length..];
                let sides = [left, right].into_iter();
                let sides = sides.chain(first.chunks_exact_mut(length));
                for (side, samples) in sides.chain(last.chunks_exact_mut(length)).enumerate() {
                    for (i, sample) in samples.iter_mut().enumerate() {
                        *sample = 1_000.0 * (side as f32 + 1.0) + next + i as f32;
                    }
                }
                next += length as f32;
            });
            let out = call_proc(io_proc, shared, DEVICE, streams, 150, None, None);
            assert_eq!(out.allocations, 0);
            for frame in 0..150 {
                let heard: Vec<_> = out
                    .streams
                    .iter()
                    .zip(streams)
                    .flat_map(|(samples, count)| {
                        &samples[frame * *count as usize..][..*count as usize]
                    })
                    .copied()
                    .collect();
                let at = |side: f32| 1_000.0 * side + frame as f32;
                let expected = [
                    at(1.0),
                    at(2.0),
                    at(3.0),
                    at(4.0),
                    0.0,
                    0.0,
                    at(5.0),
                    at(6.0),
                ];
                assert_eq!(heard, expected, "{streams:?}");
            }
        }
    }

    #[test]
    fn a_device_has_no_further_pairs_below_four_channels_and_never_too_many() {
        for (channels, pairs) in [(1, 0), (2, 0), (3, 0), (4, 1), (5, 1), (200, MORE_PAIRS)] {
            let shared = timed_with(64, move |left, _, extra| {
                assert_eq!(extra.more.len(), pairs * 2 * left.len());
            });
            let out = call_proc(io_proc, shared, DEVICE, &[channels], 64, None, None);
            assert!(out.streams[0].iter().all(|sample| *sample == 0.0));
            assert!(!shared.panicked.load(Ordering::Relaxed), "{channels}");
        }
    }

    #[test]
    fn a_stream_that_is_off_keeps_its_place() {
        let shared = shared_with(64, |left, right| {
            left.fill(1.0);
            right.fill(2.0);
        });
        let (mut first, mut second) = ([9.0; 64], [9.0; 64]);
        let mut list = TwoBuffers {
            count: 2,
            buffers: [buffer(&mut first, 1), buffer(&mut second, 1)],
        };
        list.buffers[0].mData = std::ptr::null_mut();
        // SAFETY: all fields are numbers, so zero is valid.
        let mut time: AudioTimeStamp = unsafe { mem::zeroed() };
        let time = NonNull::from(&mut time);
        let list = NonNull::from(&mut list).cast();
        // SAFETY: the pointers are valid, the buffer that is on holds floats, and
        // `shared` lives for ever.
        unsafe { io_proc(DEVICE, time, list, time, list, time, client(shared)) };
        assert_eq!((first, second), ([9.0; 64], [2.0; 64]));
    }

    #[test]
    fn each_block_is_told_when_it_will_be_heard() {
        let (sender, times) = channel();
        let shared = timed_with(64, move |_, _, extra| sender.send(extra.time).unwrap());
        let block = frames_to_nanos(64, 48_000);
        let due = shared.clock.now() + shared.clock.to_ticks(20_000_000);
        call(shared, DEVICE, 128, Some(due));
        let first = shared.clock.to_nanos(due);
        assert_eq!(times.try_iter().collect::<Vec<_>>(), [first, first + block]);
        // Without a time from the device, it is when the callback started.
        let before = shared.clock.to_nanos(shared.clock.now());
        call(shared, DEVICE, 128, None);
        let after = shared.clock.to_nanos(shared.clock.now());
        let times: Vec<_> = times.try_iter().collect();
        assert!((before..=after).contains(&times[0]));
        assert_eq!(times[1], times[0] + block);
    }

    #[test]
    fn lateness_follows_the_device_time() {
        let shared = shared_with(64, |_, _| {});
        let now = shared.clock.now();
        call(
            shared,
            DEVICE,
            64,
            Some(now + shared.clock.to_ticks(60_000_000_000)),
        );
        assert_eq!(shared.meter.stats().late_callbacks, 0);
        call(shared, DEVICE, 64, Some(1));
        assert_eq!(shared.meter.stats().late_callbacks, 1);
    }

    #[test]
    fn without_a_device_time_a_block_has_its_own_length() {
        let shared = shared_with(64, |_, _| thread::sleep(Duration::from_millis(5)));
        call(shared, DEVICE, 64, None);
        let stats = shared.meter.stats();
        assert_eq!(stats.late_callbacks, 1);
        assert!(stats.worst_us >= 5_000);
    }

    #[test]
    fn an_old_device_plays_silence() {
        let shared = shared_with(64, |left, _| left.fill(1.0));
        let out = call(shared, DEVICE + 1, 64, None);
        assert!(out.streams[0].iter().all(|s| *s == 0.0));
        assert_eq!(shared.meter.stats().callbacks, 0);
    }

    #[test]
    fn a_removed_renderer_plays_silence_and_is_dropped() {
        let alive = Arc::new(());
        let held = Arc::clone(&alive);
        let shared = shared_with(64, move |left, _| {
            let _ = &held;
            left.fill(1.0);
        });
        shared.renderer.remove();
        assert_eq!(Arc::strong_count(&alive), 1);
        let out = call(shared, DEVICE, 64, None);
        assert!(out.streams[0].iter().all(|s| *s == 0.0));
        assert_eq!(out.allocations, 0);
        // Removing twice does nothing, and the slot can be used again.
        shared.renderer.remove();
        let installed = shared.renderer.install(Renderer {
            render: Box::new(|left, right, _| {
                left.fill(2.0);
                right.fill(2.0);
            }),
            scratch: vec![0.0; 128].into(),
            more: [].into(),
            sample_rate: 48_000,
        });
        assert_eq!(installed, Ok(()));
        assert_eq!(call(shared, DEVICE, 64, None).streams[0], [2.0; 128]);
    }

    #[test]
    fn removing_waits_for_a_callback_in_progress() {
        let running = Arc::new(AtomicBool::new(false));
        let in_callback = Arc::clone(&running);
        let shared = shared_with(64, move |_, _| {
            in_callback.store(true, Ordering::SeqCst);
            thread::sleep(Duration::from_millis(50));
            in_callback.store(false, Ordering::SeqCst);
        });
        let audio = thread::spawn(move || {
            call(shared, DEVICE, 64, None);
        });
        while !running.load(Ordering::SeqCst) {
            thread::yield_now();
        }
        shared.renderer.remove();
        assert!(!running.load(Ordering::SeqCst));
        audio.join().expect("the callback returns");
    }

    #[test]
    fn stopping_again_clears_a_renderer_left_by_a_stuck_callback() {
        let mut output = CoreAudioOutput::new();
        let installed = output.shared.renderer.install(Renderer {
            render: Box::new(|_, _, _| {}),
            scratch: vec![0.0; 128].into(),
            more: [].into(),
            sample_rate: 48_000,
        });
        assert_eq!(installed, Ok(()));
        output.stop();
        assert_eq!(output.shared.renderer.state.load(Ordering::Relaxed), EMPTY);
    }

    #[test]
    fn a_panic_becomes_silence() {
        let shared = shared_with(64, |_, _| panic!("expected in this test"));
        call(shared, DEVICE, 64, None);
        assert!(shared.panicked.load(Ordering::Relaxed));
        let out = call(shared, DEVICE, 64, None);
        assert!(out.streams[0].iter().all(|s| *s == 0.0));
        assert_eq!(out.allocations, 0);
    }

    #[test]
    fn overload_reports_are_counted_without_allocating() {
        let shared: &Shared = Box::leak(Box::new(Shared::new(&CoreAudio)));
        let mut address = AudioObjectPropertyAddress {
            mSelector: kAudioDeviceProcessorOverload,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain,
        };
        let address = NonNull::from(&mut address);
        // SAFETY: `shared` lives for ever.
        let allocations = allocations_in(|| unsafe {
            on_overload(DEVICE, 1, address, client(shared));
        });
        assert_eq!(allocations, 0);
        assert_eq!(shared.meter.stats().overloads, 1);
    }

    #[test]
    fn choosing_what_to_do_about_devices() {
        let playing = Current {
            device: 1,
            alive: true,
            sample_rate: Some(48_000),
            service_restarted: false,
            stalled: false,
        };
        let at = |current, default| next_action(current, default, 48_000);
        assert_eq!(at(Some(playing), Some(1)), Action::Keep);
        // Losing sight of the default device is no reason to stop.
        assert_eq!(at(Some(playing), None), Action::Keep);
        assert_eq!(at(Some(playing), Some(2)), Action::Switch(2));

        let gone = Current {
            alive: false,
            sample_rate: None,
            ..playing
        };
        assert_eq!(at(Some(gone), Some(2)), Action::Switch(2));
        assert_eq!(at(Some(gone), Some(1)), Action::Release);
        assert_eq!(at(Some(gone), None), Action::Release);
        assert_eq!(at(None, None), Action::Keep);
        assert_eq!(at(None, Some(3)), Action::Switch(3));

        let stalled = Current {
            stalled: true,
            ..playing
        };
        let restarted = Current {
            service_restarted: true,
            ..playing
        };
        for broken in [stalled, restarted] {
            assert_eq!(at(Some(broken), Some(1)), Action::Switch(1));
            assert_eq!(at(Some(broken), None), Action::Switch(1));
        }
        // Another program's new rate ends a stalled stream. After a service
        // restart, the rate may only have been lost.
        let sample_rate = Some(44_100);
        let stalled = Current {
            sample_rate,
            ..stalled
        };
        let restarted = Current {
            sample_rate,
            ..restarted
        };
        assert_eq!(at(Some(stalled), Some(1)), Action::StopForRate(44_100));
        assert_eq!(at(Some(restarted), Some(1)), Action::Switch(1));

        let slower = Current {
            sample_rate: Some(44_100),
            ..playing
        };
        assert_eq!(at(Some(slower), Some(1)), Action::StopForRate(44_100));
        // The old device's rate does not matter when moving to another.
        assert_eq!(at(Some(slower), Some(2)), Action::Switch(2));
    }

    #[test]
    fn an_impossible_config_is_refused() {
        let mut output = CoreAudioOutput::new();
        for (sample_rate, buffer_frames) in [(0, 64), (48_000, 0)] {
            let config = StreamConfig {
                sample_rate,
                buffer_frames,
            };
            let result = output.start(config, Box::new(|_, _, _| {}));
            assert_eq!(result, Err(AudioError::InvalidConfig));
        }
        assert!(output.workgroup().is_none());
        assert_eq!(output.next_event(), None);
    }

    #[test]
    fn a_dropout_with_a_fresh_deadline_is_still_seen() {
        let shared = shared_with(64, |_, _| {});
        let next_minute = shared.clock.now() + shared.clock.to_ticks(60_000_000_000);
        for position in [0.0, 64.0, 256.0] {
            let out = call_at(shared, DEVICE, 64, Some(next_minute), Some(position));
            assert_eq!(out.allocations, 0);
        }
        // A block without a valid position was still played, so it is no gap.
        call_at(shared, DEVICE, 64, Some(next_minute), None);
        call_at(shared, DEVICE, 64, Some(next_minute), Some(384.0));
        let stats = shared.meter.stats();
        assert_eq!((stats.late_callbacks, stats.skipped_samples), (0, 128));
    }

    /// Pretend devices, which do what the test says.
    pub(crate) struct Fake(Mutex<FakeState>, HardwareState);

    /// A function to call when a property changes, and what to call it with.
    type Callback = (AudioObjectPropertyListenerProc, AtomicPtr<c_void>);

    #[derive(Default)]
    pub(crate) struct FakeState {
        pub(crate) default: Option<AudioObjectID>,
        pub(crate) devices: Vec<FakeDevice>,
        pub(crate) listeners: Vec<(AudioObjectID, AudioObjectPropertySelector)>,
        /// What the listeners to the system itself want to have called.
        callbacks: Vec<(AudioObjectPropertySelector, Callback)>,
        /// How often the list of outputs was read.
        pub(crate) lists_read: u32,
        refused_listener: Option<AudioObjectPropertySelector>,
        /// A device, and the combined device that always follows its rate.
        combined: Option<(AudioObjectID, AudioObjectID)>,
    }

    #[derive(Clone)]
    pub(crate) struct FakeDevice {
        id: AudioObjectID,
        pub(crate) uid: Option<&'static str>,
        pub(crate) name: Option<&'static str>,
        /// Whether it can be the Mac's default output.
        pub(crate) offered: bool,
        alive: bool,
        floats: bool,
        pub(crate) channels: u32,
        rate: u32,
        offers: Vec<u32>,
        refuses_rate: bool,
        frames: u32,
        frames_range: Option<(u32, u32)>,
        refuses_frames: bool,
        refuses_connect: bool,
        refuses_start: bool,
        connected: u32,
        callback: Option<(IoProc, &'static Shared)>,
        /// Whether it asks for one more block while it stops.
        asks_when_stopped: bool,
        running: bool,
        starts: u32,
        /// Every rate it was set to, in order.
        rates_set: Vec<u32>,
        /// Whether setting the rate makes it want another format.
        rate_changes_format: bool,
        /// Whether it accepts a new rate but never gets there.
        ignores_rate: bool,
        /// How many times its rate is read before a change happens.
        slow_reads: u32,
        /// A change on its way, and the reads left until it happens.
        coming_rate: Option<(u32, u32)>,
        /// Whether it stops answering once it has a new rate.
        falls_silent: bool,
        silent: bool,
    }

    /// A device that does everything it is asked.
    pub(crate) fn device(id: AudioObjectID) -> FakeDevice {
        FakeDevice {
            id,
            uid: None,
            name: None,
            offered: true,
            alive: true,
            floats: true,
            channels: 2,
            rate: 48_000,
            offers: vec![44_100, 48_000],
            refuses_rate: false,
            frames: 512,
            frames_range: Some((16, 4_096)),
            refuses_frames: false,
            refuses_connect: false,
            refuses_start: false,
            connected: 0,
            callback: None,
            asks_when_stopped: false,
            running: false,
            starts: 0,
            rates_set: Vec::new(),
            rate_changes_format: false,
            ignores_rate: false,
            slow_reads: 0,
            coming_rate: None,
            falls_silent: false,
            silent: false,
        }
    }

    const REFUSED: AudioError = AudioError::System {
        operation: "please a pretend device",
        status: -1,
    };

    fn unless(refused: bool) -> Result<(), AudioError> {
        if refused { Err(REFUSED) } else { Ok(()) }
    }

    impl Fake {
        /// The first device is the default.
        pub(crate) fn new(devices: impl Into<Vec<FakeDevice>>) -> &'static Self {
            let devices = devices.into();
            Box::leak(Box::new(Self(
                Mutex::new(FakeState {
                    default: devices.first().map(|device| device.id),
                    devices,
                    ..FakeState::default()
                }),
                HardwareState::default(),
            )))
        }

        pub(crate) fn state(&self) -> MutexGuard<'_, FakeState> {
            lock(&self.0)
        }

        /// Tells whoever listens that a property of the system changed.
        pub(crate) fn report(&self, selector: AudioObjectPropertySelector) {
            let state = self.state();
            let callbacks = state.callbacks.iter().filter(|(of, _)| *of == selector);
            let callbacks: Vec<_> = callbacks
                .map(|(_, (callback, client))| (*callback, client.load(Ordering::Relaxed)))
                .collect();
            // The callbacks run without the lock, as they do in CoreAudio.
            drop(state);
            let mut address = AudioObjectPropertyAddress {
                mSelector: selector,
                mScope: kAudioObjectPropertyScopeGlobal,
                mElement: kAudioObjectPropertyElementMain,
            };
            for (callback, client) in callbacks {
                let callback = callback.expect("a function");
                let system = kAudioObjectSystemObject as AudioObjectID;
                // SAFETY: the address is valid, and whoever added the listener promised
                // that `client` is what the callback needs, for ever.
                unsafe { callback(system, 1, NonNull::from(&mut address), client) };
            }
        }

        /// Forgets everything that programs have set up, and tells them.
        pub(crate) fn restart_service(&self) {
            let mut state = self.state();
            state.listeners.clear();
            let selector = kAudioHardwarePropertyServiceRestarted;
            state.callbacks.retain(|(of, _)| *of == selector);
            drop(state);
            let old = self.state().callbacks.len();
            self.report(selector);
            self.state().callbacks.drain(..old);
        }

        /// Fails if there is no such device, like CoreAudio.
        fn with<T>(
            &self,
            id: AudioObjectID,
            action: impl FnOnce(&mut FakeDevice) -> T,
        ) -> Result<T, AudioError> {
            let mut state = self.state();
            let device = state.devices.iter_mut().find(|device| device.id == id);
            device.map(action).ok_or(REFUSED)
        }

        fn running(&self) -> Vec<AudioObjectID> {
            let state = self.state();
            let running = state.devices.iter().filter(|device| device.running);
            running.map(|device| device.id).collect()
        }

        /// Asks for one block, as a device does when sound flows.
        fn ask(&self, id: AudioObjectID) {
            self.block(id);
        }

        /// As `ask`. Returns the block.
        fn block(&self, id: AudioObjectID) -> Output {
            // The callback runs without the lock, as on a real audio thread.
            let callback = self.with(id, |device| device.callback).expect("exists");
            let (callback, shared) = callback.expect("connected");
            let out = call_proc(callback, shared, id, &[2, 1], 64, None, None);
            assert_eq!(out.allocations, 0);
            out
        }

        /// Whether everything that was set up has been undone.
        fn is_clean(&self) -> bool {
            let state = self.state();
            state.listeners.is_empty()
                && state
                    .devices
                    .iter()
                    .all(|device| device.connected == 0 && !device.running)
        }
    }

    impl Hardware for Fake {
        fn state(&self) -> &HardwareState {
            &self.1
        }

        fn uid(&self, id: AudioObjectID) -> Option<String> {
            let uid = self.with(id, |device| device.uid.filter(|_| !device.silent));
            uid.ok()?.map(String::from)
        }

        fn device_with_uid(&self, uid: &str) -> Option<AudioObjectID> {
            let state = self.state();
            let mut devices = state.devices.iter();
            devices
                .find(|device| device.uid == Some(uid) && !device.silent)
                .map(|device| device.id)
        }

        fn default_output(&self) -> Option<AudioObjectID> {
            self.state().default
        }

        fn outputs(&self) -> Vec<AudioObjectID> {
            let mut state = self.state();
            state.lists_read += 1;
            let offered = state.devices.iter().filter(|device| device.offered);
            offered.map(|device| device.id).collect()
        }

        fn name(&self, id: AudioObjectID) -> Option<String> {
            self.with(id, |device| device.name).ok()?.map(String::from)
        }

        fn is_alive(&self, id: AudioObjectID) -> bool {
            self.with(id, |device| device.alive && !device.silent)
                .unwrap_or(false)
        }

        fn sample_rate(&self, id: AudioObjectID) -> Result<u32, AudioError> {
            self.with(id, |device| {
                device.coming_rate = match device.coming_rate {
                    Some((rate, 0)) => {
                        device.rate = rate;
                        None
                    }
                    coming => coming.map(|(rate, reads)| (rate, reads - 1)),
                };
                unless(device.silent).and_then(|()| whole_rate(device.rate.into()))
            })?
        }

        fn offers_sample_rate(&self, id: AudioObjectID, rate: u32) -> Result<bool, AudioError> {
            self.with(id, |device| device.offers.contains(&rate))
        }

        fn set_sample_rate(&self, id: AudioObjectID, rate: u32) -> Result<(), AudioError> {
            let result = self.with(id, |device| {
                unless(device.refuses_rate || device.silent).map(|()| {
                    device.rates_set.push(rate);
                    device.silent = device.falls_silent;
                    device.floats &= !device.rate_changes_format;
                    if device.slow_reads > 0 {
                        device.coming_rate = Some((rate, device.slow_reads));
                    } else if !device.ignores_rate {
                        device.rate = rate;
                    }
                })
            })?;
            let combined = self.state().combined;
            if let Some((_, whole)) = combined.filter(|(member, _)| *member == id) {
                self.with(whole, |device| device.rate = rate)?;
            }
            result
        }

        fn takes_floats(&self, id: AudioObjectID) -> Result<bool, AudioError> {
            self.with(id, |device| device.floats)
        }

        fn channels(&self, id: AudioObjectID) -> u32 {
            self.with(id, |device| device.channels).unwrap_or(0)
        }

        fn buffer_frames(&self, id: AudioObjectID) -> Result<u32, AudioError> {
            self.with(id, |device| device.frames)
        }

        fn buffer_frames_range(
            &self,
            id: AudioObjectID,
        ) -> Result<RangeInclusive<u32>, AudioError> {
            let range = self.with(id, |device| device.frames_range)?;
            range.map(|(least, most)| least..=most).ok_or(REFUSED)
        }

        fn set_buffer_frames(&self, id: AudioObjectID, frames: u32) -> Result<(), AudioError> {
            self.with(id, |device| {
                unless(device.refuses_frames).map(|()| device.frames = frames)
            })?
        }

        fn workgroup(&self, _: AudioObjectID) -> Option<Workgroup> {
            Some(crate::macos::thread::tests::test_group())
        }

        unsafe fn add_listener(
            &self,
            object: AudioObjectID,
            selector: AudioObjectPropertySelector,
            callback: AudioObjectPropertyListenerProc,
            client: *mut c_void,
        ) -> Result<(), AudioError> {
            let mut state = self.state();
            unless(state.refused_listener == Some(selector))?;
            if object == kAudioObjectSystemObject as AudioObjectID {
                let callback = (callback, AtomicPtr::new(client));
                state.callbacks.push((selector, callback));
            }
            state.listeners.push((object, selector));
            Ok(())
        }

        unsafe fn remove_listener(
            &self,
            object: AudioObjectID,
            selector: AudioObjectPropertySelector,
            _: AudioObjectPropertyListenerProc,
            _: *mut c_void,
        ) {
            let mut state = self.state();
            let found = state
                .listeners
                .iter()
                .position(|listener| *listener == (object, selector));
            // After a service restart, the listeners are gone already.
            if let Some(index) = found {
                state.listeners.remove(index);
                if object == kAudioObjectSystemObject as AudioObjectID {
                    state.callbacks.retain(|(of, _)| *of != selector);
                }
            }
        }

        unsafe fn connect(
            &self,
            id: AudioObjectID,
            io_proc: AudioDeviceIOProc,
            client: *mut c_void,
        ) -> Result<AudioDeviceIOProcID, AudioError> {
            // SAFETY: every callback here needs a `&'static Shared`, and the
            // caller promises that it is one.
            let shared: &'static Shared = unsafe { &*client.cast::<Shared>() };
            self.with(id, |device| {
                unless(device.refuses_connect).map(|()| {
                    device.connected += 1;
                    device.callback = io_proc.map(|callback| (callback, shared));
                    io_proc
                })
            })?
        }

        unsafe fn start(
            &self,
            id: AudioObjectID,
            _: AudioDeviceIOProcID,
        ) -> Result<(), AudioError> {
            self.with(id, |device| {
                unless(device.refuses_start).map(|()| {
                    device.running = true;
                    device.starts += 1;
                })
            })?
        }

        unsafe fn disconnect(&self, id: AudioObjectID, _: AudioDeviceIOProcID) {
            if self.with(id, |device| device.asks_when_stopped) == Ok(true) {
                self.ask(id);
            }
            // The device may be gone, and another may have its number.
            let _ = self.with(id, |device| {
                device.connected = device.connected.saturating_sub(1);
                device.running = false;
                device.callback = None;
            });
        }
    }

    const CONFIG: StreamConfig = StreamConfig {
        sample_rate: 48_000,
        buffer_frames: 64,
    };

    const TO_48: RateChange = RateChange {
        from: 44_100,
        to: 48_000,
    };

    /// Sets device 1 up. Returns what it does, and the change to its rate.
    fn configured(fake: &'static Fake) -> (Result<StreamConfig, AudioError>, Option<RateChange>) {
        let mut borrowed = None;
        let config = configure(fake, 1, CONFIG, &mut borrowed);
        (config, borrowed.as_mut().and_then(BorrowedRate::news))
    }

    /// What device 1 says it does after being asked for `CONFIG`.
    fn accepted(fake: &'static Fake) -> Result<StreamConfig, AudioError> {
        configured(fake).0
    }

    /// The report of a move that left the device's rate alone.
    fn moved() -> AudioEvent {
        AudioEvent::DeviceChanged {
            config: CONFIG,
            rate_change: None,
        }
    }

    #[test]
    fn a_willing_device_gets_the_settings_asked_for() {
        let fake = Fake::new([FakeDevice {
            rate: 44_100,
            ..device(1)
        }]);
        let mut borrowed = None;
        assert_eq!(configure(fake, 1, CONFIG, &mut borrowed), Ok(CONFIG));
        assert_eq!(
            borrowed.as_ref().map(|borrowed| borrowed.change),
            Some(TO_48)
        );
        assert_eq!(fake.with(1, |d| (d.rate, d.frames)), Ok((48_000, 64)));
    }

    #[test]
    fn buffer_sizes_stay_within_the_device_limits() {
        for (range, expected) in [((128, 512), 128), ((16, 32), 32)] {
            let fake = Fake::new([FakeDevice {
                frames_range: Some(range),
                ..device(1)
            }]);
            let accepted = accepted(fake).expect("usable");
            assert_eq!(accepted.buffer_frames, expected);
        }
    }

    #[test]
    fn a_device_that_refuses_settings_reports_its_own() {
        let stubborn = FakeDevice {
            rate: 44_100,
            ..device(1)
        };
        let own_rate = StreamConfig {
            sample_rate: 44_100,
            ..CONFIG
        };
        let own_frames = StreamConfig {
            buffer_frames: 512,
            ..CONFIG
        };
        let cases = [
            // It does not offer the rate.
            (
                FakeDevice {
                    offers: vec![44_100],
                    ..stubborn.clone()
                },
                own_rate,
            ),
            // It offers the rate, but refuses the change.
            (
                FakeDevice {
                    refuses_rate: true,
                    ..stubborn
                },
                own_rate,
            ),
            // It allows the buffer size, but refuses the change.
            (
                FakeDevice {
                    refuses_frames: true,
                    ..device(1)
                },
                own_frames,
            ),
        ];
        for (device, expected) in cases {
            let fake = Fake::new([device]);
            assert_eq!(configured(fake), (Ok(expected), None));
        }
        // It does not say which sizes it allows, but takes this one.
        let vague = FakeDevice {
            frames_range: None,
            ..device(1)
        };
        assert_eq!(accepted(Fake::new([vague])), Ok(CONFIG));
    }

    #[test]
    fn unusable_devices_are_refused_and_left_alone() {
        let fake = Fake::new([FakeDevice {
            floats: false,
            rate: 44_100,
            ..device(1)
        }]);
        assert_eq!(accepted(fake), Err(AudioError::UnsupportedFormat));
        assert_eq!(fake.with(1, |d| (d.rate, d.frames)), Ok((44_100, 512)));
        // There is no device 2.
        assert_eq!(configure(fake, 2, CONFIG, &mut None), Err(REFUSED));
    }

    #[test]
    fn a_start_that_fails_part_way_undoes_everything() {
        let refuse_listener = |selector| {
            let fake = Fake::new([device(1)]);
            fake.state().refused_listener = Some(selector);
            fake
        };
        let fakes = [
            refuse_listener(kAudioDeviceProcessorOverload),
            refuse_listener(kAudioDevicePropertyNominalSampleRate),
            Fake::new([FakeDevice {
                refuses_connect: true,
                ..device(1)
            }]),
            Fake::new([FakeDevice {
                refuses_start: true,
                ..device(1)
            }]),
        ];
        for fake in fakes {
            let mut output = CoreAudioOutput::with_hardware(fake);
            let alive = Arc::new(());
            let held = Arc::clone(&alive);
            let render = move |_: &mut [f32], _: &mut [f32], _: Extra<'_>| {
                let _ = &held;
            };
            assert_eq!(output.start(CONFIG, Box::new(render)), Err(REFUSED));
            assert!(fake.is_clean());
            assert!(output.workgroup().is_none());
            assert_eq!(
                output.shared.device.load(Ordering::Relaxed),
                kAudioObjectUnknown
            );
            assert_eq!(Arc::strong_count(&alive), 1, "render is dropped");

            // The same output works once the device does.
            fake.state().refused_listener = None;
            fake.state().devices = vec![device(1)];
            assert_eq!(output.start(CONFIG, Box::new(|_, _, _| {})), Ok(CONFIG));
            assert_eq!(fake.running(), [1]);
            output.stop();
            assert!(fake.is_clean());
        }
    }

    /// A stream playing on the default device, whose watcher runs only when
    /// the test calls `check`.
    fn playing(fake: &'static Fake) -> (Watching, Receiver<AudioEvent>) {
        let shared: &Shared = Box::leak(Box::new(Shared::new(fake)));
        let device = fake.default_output().expect("a default device");
        let session = Session::start(shared, device, CONFIG).expect("starts");
        let (events, received) = channel();
        let quit = Arc::new(AtomicBool::new(false));
        (
            Watching::new(shared, CONFIG, session, None, events, quit),
            received,
        )
    }

    /// Every running device asks for a block, and the watcher sees it.
    fn sound_flows(fake: &'static Fake, watching: &mut Watching) {
        for device in fake.running() {
            fake.ask(device);
        }
        assert!(watching.check(Instant::now()).is_continue());
    }

    fn events(received: &Receiver<AudioEvent>) -> Vec<AudioEvent> {
        received.try_iter().collect()
    }

    /// Whether a thread could help the audio thread now.
    fn can_join(watching: &Watching) -> bool {
        let group = watching.shared.group.clone();
        let thread = thread::spawn(move || group.join().is_some());
        thread.join().expect("the thread ends")
    }

    #[test]
    fn helpers_hear_of_each_device() {
        let fake = Fake::new([device(1), device(2)]);
        let (mut watching, _received) = playing(fake);
        let changes = Arc::new(AtomicU32::new(0));
        let count = Arc::clone(&changes);
        let told = move || {
            count.fetch_add(1, Ordering::Relaxed);
        };
        watching.shared.group.on_change(told);
        assert!(can_join(&watching));
        sound_flows(fake, &mut watching);
        assert_eq!(changes.load(Ordering::Relaxed), 0);
        fake.state().default = Some(2);
        assert!(watching.check(Instant::now()).is_continue());
        // The first closed and the second opened.
        assert_eq!(changes.load(Ordering::Relaxed), 2);
        assert!(can_join(&watching));
        let group = watching.shared.group.clone();
        drop(watching);
        assert_eq!(changes.load(Ordering::Relaxed), 3);
        assert!(group.join().is_none());
    }

    #[test]
    fn the_stream_follows_the_default_device() {
        let fake = Fake::new([device(1), device(2)]);
        let (mut watching, received) = playing(fake);
        assert!(watching.check(Instant::now()).is_continue());
        assert_eq!(events(&received), []);
        assert_eq!(fake.running(), [1]);

        fake.state().default = Some(2);
        assert!(watching.check(Instant::now()).is_continue());
        sound_flows(fake, &mut watching);
        assert_eq!(events(&received), [moved()]);
        assert_eq!(fake.running(), [2]);
        assert_eq!(watching.shared.device.load(Ordering::Relaxed), 2);
        drop(watching);
        assert!(fake.is_clean());
    }

    #[test]
    fn a_lost_device_is_reported_once_and_replaced_when_possible() {
        let fake = Fake::new([device(1)]);
        let (mut watching, received) = playing(fake);
        fake.with(1, |device| device.alive = false).expect("exists");
        assert!(watching.check(Instant::now()).is_continue());
        assert_eq!(events(&received), [AudioEvent::DeviceLost]);
        assert!(lock(&watching.shared.workgroup).is_none());
        assert!(!can_join(&watching));

        // The next default device is not ready at first.
        fake.state().devices = vec![FakeDevice {
            refuses_start: true,
            ..device(2)
        }];
        fake.state().default = Some(2);
        assert!(watching.check(Instant::now()).is_continue());
        assert_eq!(events(&received), []);
        assert!(fake.running().is_empty());

        fake.with(2, |device| device.refuses_start = false)
            .expect("exists");
        assert!(watching.check(Instant::now()).is_continue());
        sound_flows(fake, &mut watching);
        assert_eq!(events(&received), [moved()]);
        assert_eq!(fake.running(), [2]);
    }

    #[test]
    fn a_failed_move_is_reported_as_a_lost_device() {
        let broken = FakeDevice {
            refuses_connect: true,
            ..device(2)
        };
        let fake = Fake::new([device(1), broken]);
        let (mut watching, received) = playing(fake);
        fake.state().default = Some(2);
        for _ in 0..2 {
            assert!(watching.check(Instant::now()).is_continue());
        }
        assert_eq!(events(&received), [AudioEvent::DeviceLost]);
        assert!(fake.running().is_empty());
    }

    #[test]
    fn a_wrong_sample_rate_ends_the_stream() {
        let stuck = FakeDevice {
            offers: vec![44_100],
            ..slower(2)
        };
        let ended = [AudioEvent::SampleRateChanged(44_100)];

        // The next device cannot run at the stream's rate.
        let fake = Fake::new([device(1), stuck]);
        let (mut watching, received) = playing(fake);
        fake.state().default = Some(2);
        assert!(watching.check(Instant::now()).is_break());
        assert_eq!(events(&received), ended);
        assert!(fake.is_clean());

        // Something else changed the rate of the device in use.
        let fake = Fake::new([device(1)]);
        let (mut watching, received) = playing(fake);
        fake.with(1, |device| device.rate = 44_100).expect("exists");
        assert!(watching.check(Instant::now()).is_break());
        assert_eq!(events(&received), ended);
        assert!(fake.is_clean());
    }

    /// A device whose own rate is not the stream's.
    fn slower(id: AudioObjectID) -> FakeDevice {
        FakeDevice {
            rate: 44_100,
            ..device(id)
        }
    }

    fn rates_set(fake: &Fake, id: AudioObjectID) -> Vec<u32> {
        fake.with(id, |device| device.rates_set.clone())
            .expect("exists")
    }

    #[test]
    fn the_first_device_gets_its_rate_back_when_the_stream_ends() {
        for by_dropping in [false, true] {
            let fake = Fake::new([slower(1)]);
            let mut output = CoreAudioOutput::with_hardware(fake);
            assert_eq!(output.start(CONFIG, Box::new(|_, _, _| {})), Ok(CONFIG));
            assert_eq!(output.next_event(), Some(AudioEvent::DeviceRateSet(TO_48)));
            assert_eq!(rates_set(fake, 1), [48_000]);
            if by_dropping {
                drop(output);
            } else {
                output.stop();
            }
            assert_eq!(rates_set(fake, 1), [48_000, 44_100]);
        }
    }

    /// The device needs longer to change its rate than we wait. If starting
    /// again changed it, that would happen late and end the new stream.
    #[test]
    fn starting_again_never_changes_the_rate() {
        for uid in [None, Some("slow")] {
            let fake = Fake::new([FakeDevice { uid, ..slower(1) }]);
            let mut output = CoreAudioOutput::with_hardware(fake);
            assert_eq!(output.start(CONFIG, Box::new(|_, _, _| {})), Ok(CONFIG));

            // `set_sample_rate` reads at most this often before it gives up.
            let reads = (RATE_CHANGE_TIMEOUT.as_millis() / 10) as u32;
            let set_slowness = |slow_reads| {
                fake.with(1, |device| device.slow_reads = slow_reads)
                    .expect("exists");
            };
            set_slowness(reads + 50);
            assert_eq!(output.start(CONFIG, Box::new(|_, _, _| {})), Ok(CONFIG));

            // Any late change has happened after this many reads.
            for _ in 0..reads + 100 {
                assert!(fake.sample_rate(1).is_ok());
            }
            let watcher = output.watcher.as_ref().expect("playing");
            watcher.thread.thread().unpark();
            thread::sleep(Duration::from_millis(50));
            let events: Vec<_> = std::iter::from_fn(|| output.next_event()).collect();
            // The first stream's news is gone, so the second repeats it.
            assert_eq!(events, [AudioEvent::DeviceRateSet(TO_48)]);
            set_slowness(0);
            output.stop();
            assert_eq!(rates_set(fake, 1), [48_000, 44_100]);
        }
    }

    /// Takes as long as `RATE_CHANGE_TIMEOUT`.
    #[test]
    fn a_rate_that_is_not_given_back_in_time_is_remembered() {
        let fake = Fake::new([headphones(1)]);
        let mut output = CoreAudioOutput::with_hardware(fake);
        let set_stuck = |stuck| {
            fake.with(1, |device| device.ignores_rate = stuck)
                .expect("exists");
        };
        assert_eq!(output.start(CONFIG, Box::new(|_, _, _| {})), Ok(CONFIG));
        set_stuck(true);
        output.stop();
        assert_eq!(fake.sample_rate(1), Ok(48_000));

        // The next stream must not take our rate for the device's own.
        set_stuck(false);
        assert_eq!(output.start(CONFIG, Box::new(|_, _, _| {})), Ok(CONFIG));
        output.stop();
        assert_eq!(fake.sample_rate(1), Ok(44_100));
    }

    #[test]
    fn a_rate_change_is_told_once_if_the_device_stops_answering() {
        let fake = Fake::new([device(1), headphones(2)]);
        let (mut watching, received) = playing(fake);
        fake.state().default = Some(2);
        assert!(watching.check(Instant::now()).is_continue());
        sound_flows(fake, &mut watching);
        let told = AudioEvent::DeviceChanged {
            config: CONFIG,
            rate_change: Some(TO_48),
        };
        assert_eq!(events(&received), [told]);

        for silent in [true, true, false] {
            fake.with(2, |device| device.silent = silent)
                .expect("exists");
            assert!(watching.check(Instant::now()).is_continue());
        }
        sound_flows(fake, &mut watching);
        assert_eq!(events(&received), [AudioEvent::DeviceLost, moved()]);
        drop(watching);
        assert_eq!(rates_set(fake, 2), [48_000, 44_100]);
    }

    #[test]
    fn starting_again_differently_gives_the_rate_back_first() {
        let fake = Fake::new([FakeDevice {
            offers: vec![44_100, 48_000, 96_000],
            ..slower(1)
        }]);
        let mut output = CoreAudioOutput::with_hardware(fake);
        assert_eq!(output.start(CONFIG, Box::new(|_, _, _| {})), Ok(CONFIG));
        let faster = StreamConfig {
            sample_rate: 96_000,
            ..CONFIG
        };
        assert_eq!(output.start(faster, Box::new(|_, _, _| {})), Ok(faster));
        assert_eq!(rates_set(fake, 1), [48_000, 44_100, 96_000]);

        // Another device is the default now.
        fake.state().devices.push(device(2));
        fake.state().default = Some(2);
        assert_eq!(output.start(CONFIG, Box::new(|_, _, _| {})), Ok(CONFIG));
        assert_eq!(rates_set(fake, 1), [48_000, 44_100, 96_000, 44_100]);
        assert!(rates_set(fake, 2).is_empty());
    }

    #[test]
    fn a_failed_second_start_gives_the_rate_back() {
        let impossible = StreamConfig {
            buffer_frames: 0,
            ..CONFIG
        };
        let breaks: [(fn(&mut FakeState), _); 3] = [
            (|_| {}, impossible),
            (|state| state.default = None, CONFIG),
            (|state| state.devices[0].refuses_start = true, CONFIG),
        ];
        for (break_it, config) in breaks {
            let fake = Fake::new([slower(1)]);
            let mut output = CoreAudioOutput::with_hardware(fake);
            assert_eq!(output.start(CONFIG, Box::new(|_, _, _| {})), Ok(CONFIG));
            break_it(&mut fake.state());
            assert!(output.start(config, Box::new(|_, _, _| {})).is_err());
            assert_eq!(rates_set(fake, 1), [48_000, 44_100]);
            assert!(fake.is_clean());
        }
    }

    /// A device that will not change its buffer size.
    fn fixed_buffer(frames: u32) -> FakeDevice {
        FakeDevice {
            frames,
            refuses_frames: true,
            ..slower(1)
        }
    }

    #[test]
    fn a_device_with_impossible_settings_is_refused() {
        let refused = Err(AudioError::ImplausibleDevice);
        let working = device(1);
        let no_rate = FakeDevice {
            rate: 0,
            offers: vec![44_100],
            ..device(1)
        };
        // Each comes with every rate it is set to, ending with its own.
        let cases: [(_, &[u32]); 4] = [
            (no_rate, &[]),
            (fixed_buffer(0), &[48_000, 44_100]),
            (fixed_buffer(16_385), &[48_000, 44_100]),
            (fixed_buffer(u32::MAX), &[48_000, 44_100]),
        ];
        for (device, rates) in cases {
            let fake = Fake::new([device]);
            let mut output = CoreAudioOutput::with_hardware(fake);
            assert_eq!(output.start(CONFIG, Box::new(|_, _, _| {})), refused);
            assert_eq!(rates_set(fake, 1), rates);
            assert!(fake.is_clean());

            // The same output works once the device makes sense.
            fake.state().devices = vec![working.clone()];
            assert_eq!(output.start(CONFIG, Box::new(|_, _, _| {})), Ok(CONFIG));
        }
        for frames in [1, 16_384] {
            let accepted = accepted(Fake::new([fixed_buffer(frames)]));
            assert_eq!(accepted.map(|config| config.buffer_frames), Ok(frames));
        }
    }

    #[test]
    fn an_impossible_range_of_buffer_sizes_is_ignored() {
        for range in [(0, 0), (u32::MAX, u32::MAX)] {
            let fake = Fake::new([FakeDevice {
                frames_range: Some(range),
                ..device(1)
            }]);
            assert_eq!(accepted(fake), Ok(CONFIG), "{range:?}");
        }
    }

    #[test]
    fn an_impossible_rate_while_playing_counts_as_no_answer() {
        let (fake, mut watching, received) = playing_on_slower();
        let set_rate = |rate| fake.with(2, |device| device.rate = rate).expect("exists");
        // Sound still flows, so a wrong reading alone changes nothing.
        set_rate(0);
        sound_flows(fake, &mut watching);
        assert_eq!(events(&received), []);
        assert_eq!(fake.running(), [2]);

        // Once it stops, the device cannot be started again until it makes sense.
        let much_later = Instant::now() + Duration::from_secs(60);
        for _ in 0..2 {
            assert!(watching.check(much_later).is_continue());
        }
        let lost = [AudioEvent::Stalled, AudioEvent::DeviceLost];
        assert_eq!(events(&received), lost);
        assert!(fake.running().is_empty());
        set_rate(48_000);
        assert!(watching.check(Instant::now()).is_continue());
        sound_flows(fake, &mut watching);
        assert_eq!(events(&received), [moved()]);
        drop(watching);
        assert_eq!(rates_set(fake, 2), [48_000, 44_100]);
    }

    #[test]
    fn moving_to_a_device_with_impossible_settings_counts_as_losing_it() {
        let no_rate = FakeDevice {
            rate: 0,
            ..device(1)
        };
        for (broken, rates) in [
            (no_rate, vec![]),
            (fixed_buffer(0), vec![48_000, 44_100]),
            (fixed_buffer(u32::MAX), vec![48_000, 44_100]),
        ] {
            let fake = Fake::new([device(1), FakeDevice { id: 2, ..broken }]);
            let (mut watching, received) = playing(fake);
            fake.state().default = Some(2);
            for _ in 0..2 {
                assert!(watching.check(Instant::now()).is_continue());
            }
            assert_eq!(events(&received).last(), Some(&AudioEvent::DeviceLost));
            assert!(fake.running().is_empty());
            drop(watching);
            assert_eq!(rates_set(fake, 2), rates);
        }
    }

    #[test]
    fn a_rate_is_given_back_even_if_the_device_now_reports_an_impossible_one() {
        assert_eq!(rates_after(|device| device.rate = 0), [48_000, 44_100]);
    }

    /// A rate of 0 on the way to the new one must not look like a refusal.
    #[test]
    fn an_impossible_rate_during_a_change_is_waited_out() {
        let fake = Fake::new([slower(1)]);
        fake.with(1, |device| {
            device.rate = 0;
            device.coming_rate = Some((48_000, 3));
            device.ignores_rate = true;
        })
        .expect("exists");
        assert_eq!(set_sample_rate(fake, 1, 48_000), Ok(()));
        assert_eq!(fake.sample_rate(1), Ok(48_000));
        assert_eq!(rates_set(fake, 1), [48_000]);
    }

    #[test]
    fn a_second_stream_is_refused_until_the_first_stops() {
        let fake = Fake::new([slower(1)]);
        let mut first = CoreAudioOutput::with_hardware(fake);
        let mut second = CoreAudioOutput::with_hardware(fake);
        let start = |output: &mut CoreAudioOutput| output.start(CONFIG, Box::new(|_, _, _| {}));
        let refused = Err(AudioError::AlreadyPlaying);
        assert_eq!(start(&mut first), Ok(CONFIG));
        assert_eq!(start(&mut second), refused);
        assert_eq!(rates_set(fake, 1), [48_000]);
        assert_eq!(fake.with(1, |device| device.starts), Ok(1));
        // Neither stopping nor dropping a refused output frees the claim.
        second.stop();
        assert_eq!(start(&mut second), refused);
        drop(second);
        let mut second = CoreAudioOutput::with_hardware(fake);
        assert_eq!(start(&mut second), refused);
        // Nor does starting the first one again.
        assert_eq!(start(&mut first), Ok(CONFIG));
        assert_eq!(start(&mut second), refused);

        first.stop();
        assert_eq!(start(&mut second), Ok(CONFIG));
        assert_eq!(start(&mut first), refused);
        drop(second);
        assert_eq!(start(&mut first), Ok(CONFIG));

        // A failed start frees it too, even for an output that was playing.
        fake.with(1, |device| device.refuses_start = true)
            .expect("exists");
        for _ in 0..2 {
            assert_eq!(start(&mut first), Err(REFUSED));
            assert!(!fake.1.is_claimed());
        }
        fake.with(1, |device| device.refuses_start = false)
            .expect("exists");
        let mut second = CoreAudioOutput::with_hardware(fake);
        assert_eq!(start(&mut second), Ok(CONFIG));
        // Another set of devices has nothing to do with this one.
        let other = Fake::new([device(1)]);
        assert_eq!(
            start(&mut CoreAudioOutput::with_hardware(other)),
            Ok(CONFIG)
        );
    }

    #[test]
    fn a_stream_that_ended_by_itself_keeps_its_claim() {
        let fake = Fake::new([device(1)]);
        let mut first = CoreAudioOutput::with_hardware(fake);
        assert_eq!(first.start(CONFIG, Box::new(|_, _, _| {})), Ok(CONFIG));
        fake.with(1, |device| device.rate = 44_100).expect("exists");
        let watcher = first.watcher.as_ref().expect("playing");
        watcher.thread.thread().unpark();
        while !watcher.thread.is_finished() {
            thread::yield_now();
        }
        let ended = AudioEvent::SampleRateChanged(44_100);
        assert_eq!(first.next_event(), Some(ended));

        let mut second = CoreAudioOutput::with_hardware(fake);
        let refused = Err(AudioError::AlreadyPlaying);
        assert_eq!(second.start(CONFIG, Box::new(|_, _, _| {})), refused);
        first.stop();
        assert_eq!(second.start(CONFIG, Box::new(|_, _, _| {})), Ok(CONFIG));
    }

    /// The next stream would otherwise take the borrowed rate for the device's
    /// own.
    #[test]
    fn the_claim_is_freed_only_after_the_rate_is_given_back() {
        let fake = Fake::new([slower(1)]);
        let mut first = CoreAudioOutput::with_hardware(fake);
        assert_eq!(first.start(CONFIG, Box::new(|_, _, _| {})), Ok(CONFIG));
        // Giving the rate back now takes as long as `RATE_CHANGE_TIMEOUT`.
        fake.with(1, |device| device.ignores_rate = true)
            .expect("exists");
        let stopping = thread::spawn(move || first.stop());
        while rates_set(fake, 1).len() < 2 {
            thread::yield_now();
        }
        assert!(fake.1.is_claimed());
        stopping.join().expect("stops");
        assert!(!fake.1.is_claimed());
    }

    #[test]
    fn a_rate_that_was_right_already_is_never_set() {
        let fake = Fake::new([device(1)]);
        let mut output = CoreAudioOutput::with_hardware(fake);
        assert_eq!(output.start(CONFIG, Box::new(|_, _, _| {})), Ok(CONFIG));
        assert_eq!(output.next_event(), None);
        output.stop();
        assert!(rates_set(fake, 1).is_empty());
    }

    #[test]
    fn a_failed_start_gives_the_rate_back() {
        let fake = Fake::new([FakeDevice {
            refuses_start: true,
            ..slower(1)
        }]);
        let mut output = CoreAudioOutput::with_hardware(fake);
        assert_eq!(output.start(CONFIG, Box::new(|_, _, _| {})), Err(REFUSED));
        assert_eq!(rates_set(fake, 1), [48_000, 44_100]);
    }

    #[test]
    fn a_rate_that_brings_another_format_is_given_back() {
        let fake = Fake::new([FakeDevice {
            rate_changes_format: true,
            ..slower(1)
        }]);
        assert_eq!(accepted(fake), Err(AudioError::UnsupportedFormat));
        assert_eq!(rates_set(fake, 1), [48_000, 44_100]);
    }

    /// Takes as long as `RATE_CHANGE_TIMEOUT`.
    #[test]
    fn a_rate_change_that_never_happens_is_taken_back() {
        let fake = Fake::new([FakeDevice {
            ignores_rate: true,
            ..slower(1)
        }]);
        let own = StreamConfig {
            sample_rate: 44_100,
            ..CONFIG
        };
        assert_eq!(configured(fake), (Ok(own), None));
        assert_eq!(rates_set(fake, 1), [48_000, 44_100]);
    }

    #[test]
    fn a_service_restart_that_loses_the_rate_sets_it_again() {
        let fake = Fake::new([device(1)]);
        let (mut watching, received) = playing(fake);
        fake.with(1, |device| device.rate = 44_100).expect("exists");
        let restarted = &watching.shared.service_restarted;
        restarted.store(true, Ordering::Relaxed);
        assert!(watching.check(Instant::now()).is_continue());
        sound_flows(fake, &mut watching);
        let set_again = AudioEvent::DeviceChanged {
            config: CONFIG,
            rate_change: Some(TO_48),
        };
        assert_eq!(events(&received), [set_again]);
        assert_eq!(fake.running(), [1]);
    }

    #[test]
    fn each_device_gets_its_rate_back_when_the_stream_moves_on() {
        let fake = Fake::new([device(1), slower(2)]);
        let (mut watching, received) = playing(fake);
        fake.state().default = Some(2);
        assert!(watching.check(Instant::now()).is_continue());
        sound_flows(fake, &mut watching);
        let switched = AudioEvent::DeviceChanged {
            config: CONFIG,
            rate_change: Some(TO_48),
        };
        assert_eq!(events(&received), [switched]);
        assert_eq!(rates_set(fake, 2), [48_000]);

        fake.state().default = Some(1);
        assert!(watching.check(Instant::now()).is_continue());
        sound_flows(fake, &mut watching);
        assert_eq!(events(&received), [moved()]);
        assert_eq!(rates_set(fake, 2), [48_000, 44_100]);
        assert!(rates_set(fake, 1).is_empty());
    }

    /// Plays on device 2, whose rate had to change, and then does `meanwhile`
    /// before the stream ends. Returns every rate device 2 was set to.
    fn rates_after(meanwhile: impl FnOnce(&mut FakeDevice)) -> Vec<u32> {
        let fake = Fake::new([device(1), slower(2)]);
        let (mut watching, _received) = playing(fake);
        fake.state().default = Some(2);
        assert!(watching.check(Instant::now()).is_continue());
        fake.with(2, meanwhile).expect("exists");
        drop(watching);
        rates_set(fake, 2)
    }

    #[test]
    fn a_rate_is_only_given_back_if_it_is_still_ours() {
        assert_eq!(rates_after(|_| {}), [48_000, 44_100]);
        // Another program chose a rate since.
        assert_eq!(rates_after(|device| device.rate = 96_000), [48_000]);
        // The device has gone.
        assert_eq!(rates_after(|device| device.alive = false), [48_000]);
        // It refuses. That must not cause trouble.
        assert_eq!(rates_after(|device| device.refuses_rate = true), [48_000]);
    }

    #[test]
    fn starting_the_same_device_again_keeps_its_rate_until_the_end() {
        let fake = Fake::new([device(1), slower(2)]);
        let (mut watching, received) = playing(fake);
        fake.state().default = Some(2);
        assert!(watching.check(Instant::now()).is_continue());
        sound_flows(fake, &mut watching);
        events(&received);

        let much_later = Instant::now() + Duration::from_secs(60);
        assert!(watching.check(much_later).is_continue());
        sound_flows(fake, &mut watching);
        assert_eq!(events(&received), [AudioEvent::Stalled, moved()]);
        assert_eq!(rates_set(fake, 2), [48_000]);
        drop(watching);
        assert_eq!(rates_set(fake, 2), [48_000, 44_100]);
    }

    /// A stream that has moved to device 2, whose own rate is not the stream's.
    fn playing_on_slower() -> (&'static Fake, Watching, Receiver<AudioEvent>) {
        let fake = Fake::new([device(1), slower(2)]);
        let (mut watching, received) = playing(fake);
        fake.state().default = Some(2);
        assert!(watching.check(Instant::now()).is_continue());
        sound_flows(fake, &mut watching);
        events(&received);
        (fake, watching, received)
    }

    #[test]
    fn a_device_that_is_briefly_silent_still_gets_its_rate_back() {
        let (fake, mut watching, received) = playing_on_slower();
        for alive in [false, true] {
            fake.with(2, |device| device.alive = alive).expect("exists");
            assert!(watching.check(Instant::now()).is_continue());
        }
        sound_flows(fake, &mut watching);
        assert_eq!(events(&received), [AudioEvent::DeviceLost, moved()]);
        drop(watching);
        assert_eq!(rates_set(fake, 2), [48_000, 44_100]);
    }

    #[test]
    fn a_device_that_falls_silent_while_changing_rate_is_remembered() {
        let fake = Fake::new([
            device(1),
            FakeDevice {
                falls_silent: true,
                ..slower(2)
            },
        ]);
        let (mut watching, received) = playing(fake);
        fake.state().default = Some(2);
        assert!(watching.check(Instant::now()).is_continue());
        assert_eq!(events(&received), [AudioEvent::DeviceLost]);

        // It comes back with the rate we asked for.
        fake.with(2, |device| {
            device.silent = false;
            device.falls_silent = false;
        })
        .expect("exists");
        assert!(watching.check(Instant::now()).is_continue());
        sound_flows(fake, &mut watching);
        let switched = AudioEvent::DeviceChanged {
            config: CONFIG,
            rate_change: Some(TO_48),
        };
        assert_eq!(events(&received), [switched]);
        drop(watching);
        assert_eq!(rates_set(fake, 2), [48_000, 44_100]);
    }

    #[test]
    fn retrying_a_device_does_not_flip_its_rate() {
        let cannot_start = FakeDevice {
            refuses_start: true,
            ..slower(2)
        };
        let cannot_play = FakeDevice {
            rate_changes_format: true,
            ..slower(2)
        };
        for broken in [cannot_start, cannot_play] {
            let fake = Fake::new([device(1), broken]);
            let (mut watching, received) = playing(fake);
            fake.state().default = Some(2);
            for _ in 0..3 {
                assert!(watching.check(Instant::now()).is_continue());
            }
            // The caller hears that the rate is different, although nothing
            // plays.
            let told = [AudioEvent::DeviceRateSet(TO_48), AudioEvent::DeviceLost];
            assert_eq!(events(&received), told);
            assert_eq!(rates_set(fake, 2), [48_000]);

            fake.with(2, |device| {
                device.refuses_start = false;
                device.floats = true;
            })
            .expect("exists");
            assert!(watching.check(Instant::now()).is_continue());
            sound_flows(fake, &mut watching);
            assert_eq!(events(&received), [moved()]);
            drop(watching);
            assert_eq!(rates_set(fake, 2), [48_000, 44_100]);
        }
    }

    #[test]
    fn giving_a_rate_back_does_not_disturb_the_next_device() {
        let (fake, mut watching, received) = playing_on_slower();
        {
            let mut state = fake.state();
            state.devices.push(device(3));
            state.combined = Some((2, 3));
            state.default = Some(3);
        }
        for _ in 0..2 {
            assert!(watching.check(Instant::now()).is_continue());
        }
        sound_flows(fake, &mut watching);
        assert_eq!(events(&received).len(), 1);
        assert_eq!(fake.running(), [3]);
        assert_eq!(rates_set(fake, 2), [48_000, 44_100]);
    }

    /// Headphones that run at 44.1 kHz until we change that.
    fn headphones(id: AudioObjectID) -> FakeDevice {
        FakeDevice {
            uid: Some("headphones"),
            ..slower(id)
        }
    }

    #[test]
    fn a_device_that_returns_under_another_number_gets_its_own_rate_back() {
        let fake = Fake::new([device(1), headphones(2)]);
        let (mut watching, _received) = playing(fake);
        fake.state().default = Some(2);
        assert!(watching.check(Instant::now()).is_continue());
        assert_eq!(rates_set(fake, 2), [48_000]);

        // Unplugging them moves the stream back to device 1.
        fake.state().devices.pop();
        fake.state().default = Some(1);
        assert!(watching.check(Instant::now()).is_continue());
        assert_eq!(fake.running(), [1]);

        // They come back with the rate we set.
        fake.state().devices.push(FakeDevice {
            rate: 48_000,
            ..headphones(9)
        });
        fake.state().default = Some(9);
        assert!(watching.check(Instant::now()).is_continue());
        assert_eq!(fake.running(), [9]);
        assert!(rates_set(fake, 9).is_empty());
        drop(watching);
        assert_eq!(rates_set(fake, 9), [44_100]);
    }

    #[test]
    fn a_device_that_returns_before_the_stream_moves_on_is_still_known() {
        let fake = Fake::new([device(1), headphones(2)]);
        let (mut watching, _received) = playing(fake);
        fake.state().default = Some(2);
        assert!(watching.check(Instant::now()).is_continue());

        fake.state().devices[1] = FakeDevice {
            rate: 48_000,
            ..headphones(9)
        };
        fake.state().default = Some(9);
        assert!(watching.check(Instant::now()).is_continue());
        assert!(rates_set(fake, 9).is_empty());
        drop(watching);
        assert_eq!(rates_set(fake, 9), [44_100]);
    }

    #[test]
    fn a_device_that_leaves_while_changing_rate_is_remembered() {
        let fake = Fake::new([FakeDevice {
            falls_silent: true,
            ..headphones(2)
        }]);
        let mut output = CoreAudioOutput::with_hardware(fake);
        assert!(output.start(CONFIG, Box::new(|_, _, _| {})).is_err());
        fake.state().devices = vec![FakeDevice {
            rate: 48_000,
            ..headphones(9)
        }];
        fake.state().default = Some(9);
        assert_eq!(output.start(CONFIG, Box::new(|_, _, _| {})), Ok(CONFIG));
        output.stop();
        assert_eq!(rates_set(fake, 9), [44_100]);
    }

    #[test]
    fn a_number_reused_by_a_device_without_a_uid_is_another_device() {
        let fake = Fake::new([device(1), headphones(2)]);
        let (mut watching, _received) = playing(fake);
        fake.state().default = Some(2);
        assert!(watching.check(Instant::now()).is_continue());
        // Another device takes the number, and needs its own rate changed.
        fake.state().devices[1] = slower(2);
        let restarted = &watching.shared.service_restarted;
        restarted.store(true, Ordering::Relaxed);
        assert!(watching.check(Instant::now()).is_continue());
        drop(watching);
        assert_eq!(rates_set(fake, 2), [48_000, 44_100]);
    }

    #[test]
    fn a_reused_number_does_not_receive_another_devices_rate() {
        let first = FakeDevice {
            uid: Some("a"),
            ..slower(2)
        };
        let second = FakeDevice {
            uid: Some("b"),
            ..device(2)
        };
        for service_restarted in [false, true] {
            let fake = Fake::new([device(1), first.clone()]);
            let (mut watching, _received) = playing(fake);
            fake.state().default = Some(2);
            assert!(watching.check(Instant::now()).is_continue());
            assert_eq!(rates_set(fake, 2), [48_000]);

            fake.state().devices[1] = second.clone();
            if service_restarted {
                let restarted = &watching.shared.service_restarted;
                restarted.store(true, Ordering::Relaxed);
                assert!(watching.check(Instant::now()).is_continue());
            }
            drop(watching);
            assert!(rates_set(fake, 2).is_empty());
        }
    }

    #[test]
    fn a_kept_rate_outlasts_the_stream() {
        // The rate the headphones come back at, the rate the next stream wants,
        // and every rate the headphones are then set to.
        let cases: [(u32, u32, &[u32]); 5] = [
            (48_000, 48_000, &[44_100]),
            (48_000, 44_100, &[44_100]),
            (48_000, 96_000, &[96_000, 44_100]),
            // Something else chose this rate, so it is theirs now.
            (96_000, 48_000, &[48_000, 96_000]),
            (44_100, 48_000, &[48_000, 44_100]),
        ];
        for (rate, wanted, expected) in cases {
            let fake = Fake::new([headphones(2)]);
            let mut output = CoreAudioOutput::with_hardware(fake);
            assert_eq!(output.start(CONFIG, Box::new(|_, _, _| {})), Ok(CONFIG));
            fake.state().devices.clear();
            output.stop();

            fake.state().devices.push(FakeDevice {
                rate,
                offers: vec![44_100, 48_000, 96_000],
                ..headphones(9)
            });
            fake.state().default = Some(9);
            let config = StreamConfig {
                sample_rate: wanted,
                ..CONFIG
            };
            assert_eq!(output.start(config, Box::new(|_, _, _| {})), Ok(config));
            output.stop();
            assert_eq!(rates_set(fake, 9), expected, "{rate} then {wanted}");

            // It was given back, so nothing is remembered.
            assert_eq!(output.start(config, Box::new(|_, _, _| {})), Ok(config));
            let own = expected.last().copied();
            output.stop();
            assert_eq!(fake.with(9, |device| device.rate).ok(), own);
        }
    }

    #[test]
    fn a_kept_rate_is_given_back_even_if_the_next_start_fails() {
        for broken in [
            FakeDevice {
                refuses_start: true,
                ..headphones(9)
            },
            FakeDevice {
                floats: false,
                ..headphones(9)
            },
        ] {
            let fake = Fake::new([headphones(2)]);
            let mut output = CoreAudioOutput::with_hardware(fake);
            assert_eq!(output.start(CONFIG, Box::new(|_, _, _| {})), Ok(CONFIG));
            fake.state().devices.clear();
            output.stop();

            fake.state().devices.push(FakeDevice {
                rate: 48_000,
                ..broken
            });
            fake.state().default = Some(9);
            assert!(output.start(CONFIG, Box::new(|_, _, _| {})).is_err());
            assert_eq!(rates_set(fake, 9), [44_100]);
        }
    }

    #[test]
    fn a_stream_told_to_stop_does_not_start_another_device() {
        let (fake, mut watching, _received) = playing_on_slower();
        fake.state().default = Some(1);
        watching.quit.store(true, Ordering::Relaxed);
        let _ = watching.check(Instant::now());
        // It was started once, at the beginning.
        assert_eq!(fake.with(1, |device| device.starts), Ok(1));
        assert_eq!(rates_set(fake, 2), [48_000, 44_100]);
    }

    #[test]
    fn a_new_device_does_not_inherit_a_stall() {
        let fake = Fake::new([device(1), device(2)]);
        let (mut watching, received) = playing(fake);
        let start = Instant::now();
        let mut check_after = |seconds| {
            let now = start + Duration::from_secs(seconds);
            assert!(watching.check(now).is_continue());
            events(&received)
        };
        check_after(10);
        check_after(20);
        fake.state().default = Some(2);
        assert_eq!(check_after(21), []);
        assert_eq!(check_after(25), [AudioEvent::Stalled]);
    }

    #[test]
    fn a_stalled_device_is_reported_and_started_again() {
        let fake = Fake::new([device(1)]);
        let (mut watching, received) = playing(fake);
        let start = Instant::now();
        let mut check_after = |seconds| {
            let now = start + Duration::from_secs(seconds);
            assert!(watching.check(now).is_continue());
            events(&received)
        };
        assert_eq!(check_after(0), []);
        assert_eq!(check_after(2), []);
        assert_eq!(check_after(10), [AudioEvent::Stalled]);
        assert_eq!(fake.running(), [1]);
        assert_eq!(fake.with(1, |device| device.starts), Ok(2));
        // The new start gets as much time as the first one.
        assert_eq!(check_after(12), []);
        // It is one stall until samples flow again.
        assert_eq!(check_after(20), []);
        assert_eq!(fake.with(1, |device| device.starts), Ok(3));
        // Each attempt gets longer, in case the device is only slow.
        assert_eq!(check_after(30), []);
        assert_eq!(fake.with(1, |device| device.starts), Ok(3));
        assert_eq!(check_after(33), []);
        assert_eq!(fake.with(1, |device| device.starts), Ok(4));
    }

    #[test]
    fn recovery_is_reported_only_once_sound_flows() {
        let fake = Fake::new([device(1)]);
        let (mut watching, received) = playing(fake);
        let much_later = Instant::now() + Duration::from_secs(10);
        assert!(watching.check(much_later).is_continue());
        assert_eq!(events(&received), [AudioEvent::Stalled]);
        assert_eq!(fake.with(1, |device| device.starts), Ok(2));
        assert!(watching.check(much_later).is_continue());
        assert_eq!(events(&received), []);

        fake.ask(1);
        for expected in [vec![moved()], vec![]] {
            assert!(watching.check(much_later).is_continue());
            assert_eq!(events(&received), expected);
        }
    }

    #[test]
    fn the_old_devices_last_block_is_not_the_new_ones_first() {
        let fake = Fake::new([FakeDevice {
            asks_when_stopped: true,
            ..device(1)
        }]);
        let (mut watching, received) = playing(fake);
        let start = Instant::now();
        let mut check_after = |seconds| {
            let now = start + Duration::from_secs(seconds);
            assert!(watching.check(now).is_continue());
            events(&received)
        };
        assert_eq!(check_after(10), [AudioEvent::Stalled]);
        assert_eq!(check_after(11), []);
        // It is still the same stall, so it is not reported again.
        assert_eq!(check_after(30), []);
        assert_eq!(fake.with(1, |device| device.starts), Ok(3));
        fake.ask(1);
        assert_eq!(check_after(31), [moved()]);
    }

    /// Moves a stream to device 2, whose rate has to change, before any sound
    /// flows.
    fn waiting_for_slower() -> (&'static Fake, Watching, Receiver<AudioEvent>) {
        let fake = Fake::new([device(1), slower(2)]);
        let (mut watching, received) = playing(fake);
        fake.state().default = Some(2);
        assert!(watching.check(Instant::now()).is_continue());
        assert_eq!(events(&received), []);
        (fake, watching, received)
    }

    #[test]
    fn a_rate_change_is_told_even_if_the_device_stalls_before_its_first_block() {
        let (fake, mut watching, received) = waiting_for_slower();
        let much_later = Instant::now() + Duration::from_secs(10);
        assert!(watching.check(much_later).is_continue());
        let told = [AudioEvent::DeviceRateSet(TO_48), AudioEvent::Stalled];
        assert_eq!(events(&received), told);
        // Once is enough.
        sound_flows(fake, &mut watching);
        assert_eq!(events(&received), [moved()]);
    }

    #[test]
    fn a_device_that_goes_before_its_first_block_is_lost() {
        let (fake, mut watching, received) = waiting_for_slower();
        fake.with(2, |device| device.alive = false).expect("exists");
        assert!(watching.check(Instant::now()).is_continue());
        let told = [AudioEvent::DeviceRateSet(TO_48), AudioEvent::DeviceLost];
        assert_eq!(events(&received), told);

        // It comes back for a moment, and is lost a second time.
        for (alive, expected) in [(true, vec![]), (false, vec![AudioEvent::DeviceLost])] {
            fake.with(2, |device| device.alive = alive).expect("exists");
            assert!(watching.check(Instant::now()).is_continue());
            assert_eq!(events(&received), expected);
        }

        // Nothing of the wait is left for the next device.
        fake.state().default = Some(1);
        assert!(watching.check(Instant::now()).is_continue());
        assert_eq!(events(&received), []);
        sound_flows(fake, &mut watching);
        assert_eq!(events(&received), [moved()]);
    }

    #[test]
    fn a_stall_is_reported_again_after_the_device_was_lost() {
        let fake = Fake::new([device(1)]);
        let (mut watching, received) = playing(fake);
        let start = Instant::now();
        let mut check_after = |seconds| {
            let now = start + Duration::from_secs(seconds);
            assert!(watching.check(now).is_continue());
            events(&received)
        };
        let set_alive = |alive| {
            fake.with(1, |device| device.alive = alive).expect("exists");
        };
        assert_eq!(check_after(10), [AudioEvent::Stalled]);
        set_alive(false);
        assert_eq!(check_after(11), [AudioEvent::DeviceLost]);
        set_alive(true);
        assert_eq!(check_after(12), []);
        // The caller last heard that it had gone, which is no longer true.
        assert_eq!(check_after(100), [AudioEvent::Stalled]);
    }

    #[test]
    fn a_rate_change_is_told_however_the_wait_ends() {
        let told = AudioEvent::DeviceRateSet(TO_48);
        // Unplugging a device often changes the default at the same moment.
        let (fake, mut watching, received) = waiting_for_slower();
        fake.state().devices.pop();
        fake.state().default = Some(1);
        assert!(watching.check(Instant::now()).is_continue());
        assert_eq!(events(&received), std::slice::from_ref(&told));

        // Another program chooses a rate.
        let (fake, mut watching, received) = waiting_for_slower();
        fake.with(2, |device| device.rate = 96_000).expect("exists");
        assert!(watching.check(Instant::now()).is_break());
        let ended = [told, AudioEvent::SampleRateChanged(96_000)];
        assert_eq!(events(&received), ended);
    }

    #[test]
    fn the_watcher_looks_often_while_it_waits_for_sound() {
        let (fake, mut watching, _received) = waiting_for_slower();
        assert_eq!(watching.pause(), Duration::from_millis(50));
        sound_flows(fake, &mut watching);
        assert_eq!(watching.pause(), CHECK_INTERVAL);
        fake.with(2, |device| device.alive = false).expect("exists");
        assert!(watching.check(Instant::now()).is_continue());
        assert_eq!(watching.pause(), RETRY_INTERVAL);
    }

    #[test]
    fn a_device_that_keeps_asking_is_not_stalled() {
        let fake = Fake::new([device(1)]);
        let (mut watching, received) = playing(fake);
        let start = Instant::now();
        for seconds in 0..10 {
            watching.shared.meter.record(0, 0, 0);
            let now = start + Duration::from_secs(seconds);
            assert!(watching.check(now).is_continue());
        }
        assert_eq!(events(&received), []);
        assert_eq!(fake.with(1, |device| device.starts), Ok(1));
    }

    #[test]
    fn a_service_restart_sets_everything_up_again() {
        let fake = Fake::new([device(1)]);
        let (mut watching, received) = playing(fake);
        watching.listen_to_system();
        // Everything the program had set up is gone.
        fake.state().listeners.clear();
        let mut address = AudioObjectPropertyAddress {
            mSelector: kAudioHardwarePropertyServiceRestarted,
            mScope: kAudioObjectPropertyScopeGlobal,
            mElement: kAudioObjectPropertyElementMain,
        };
        // SAFETY: the address is valid, and `shared` lives for ever.
        unsafe {
            on_service_restart(1, 1, NonNull::from(&mut address), client(watching.shared));
        }
        assert!(watching.check(Instant::now()).is_continue());
        sound_flows(fake, &mut watching);
        assert_eq!(events(&received), [moved()]);
        assert_eq!(fake.with(1, |device| device.starts), Ok(2));
        let system = kAudioObjectSystemObject as AudioObjectID;
        for listener in [
            (system, kAudioHardwarePropertyDefaultOutputDevice),
            (system, kAudioHardwarePropertyServiceRestarted),
            (1, kAudioDeviceProcessorOverload),
        ] {
            assert!(fake.state().listeners.contains(&listener));
        }
        // Once is enough.
        assert!(watching.check(Instant::now()).is_continue());
        assert_eq!(events(&received), []);
        drop(watching);
        assert!(fake.is_clean());
    }

    fn chosen(uid: &str) -> Option<OutputId> {
        Some(OutputId(uid.into()))
    }

    fn missing(uid: &str) -> AudioEvent {
        AudioEvent::OutputMissing(OutputId(uid.into()))
    }

    fn with_uid(id: AudioObjectID, uid: &'static str) -> FakeDevice {
        FakeDevice {
            uid: Some(uid),
            ..device(id)
        }
    }

    /// The Mac's default "a", and "b".
    fn two_devices() -> &'static Fake {
        Fake::new([with_uid(1, "a"), with_uid(2, "b")])
    }

    #[test]
    fn the_stream_moves_to_the_chosen_device_and_ignores_the_default() {
        let fake = two_devices();
        fake.state().devices.push(with_uid(3, "c"));
        let (mut watching, received) = playing(fake);
        watching.shared.choose(chosen("b"));
        sound_flows(fake, &mut watching);
        sound_flows(fake, &mut watching);
        assert_eq!(events(&received), [moved()]);
        assert_eq!(fake.running(), [2]);

        for default in [Some(3), None] {
            fake.state().default = default;
            sound_flows(fake, &mut watching);
            assert_eq!((events(&received), fake.running()), (vec![], vec![2]));
        }

        // Without a choice, it follows the default again.
        fake.state().default = Some(3);
        watching.shared.choose(None);
        sound_flows(fake, &mut watching);
        assert_eq!(fake.running(), [3]);
        drop(watching);
        assert!(fake.is_clean());
    }

    #[test]
    fn choosing_wakes_the_watcher() {
        let fake = two_devices();
        let mut output = CoreAudioOutput::with_hardware(fake);
        assert_eq!(output.start(CONFIG, Box::new(|_, _, _| {})), Ok(CONFIG));
        output.choose(chosen("b"));
        // It would look for itself after a second.
        let end = Instant::now() + Duration::from_secs(20);
        while fake.running() != [2] {
            assert!(Instant::now() < end, "it never moved");
            thread::yield_now();
        }
        // The choice is kept for later starts.
        output.stop();
        assert_eq!(output.start(CONFIG, Box::new(|_, _, _| {})), Ok(CONFIG));
        assert_eq!(fake.running(), [2]);
    }

    #[test]
    fn a_chosen_device_that_goes_is_replaced_by_the_default() {
        let fake = two_devices();
        let (mut watching, received) = playing(fake);
        watching.shared.choose(chosen("b"));
        sound_flows(fake, &mut watching);
        sound_flows(fake, &mut watching);
        events(&received);
        fake.with(2, |device| device.alive = false).expect("exists");
        for _ in 0..3 {
            sound_flows(fake, &mut watching);
        }
        assert_eq!(events(&received), [missing("b"), moved()]);
        assert_eq!(fake.running(), [1]);
    }

    /// The Mac needs a moment to choose another default.
    #[test]
    fn a_chosen_device_that_was_the_default_too_is_replaced_by_the_next() {
        let fake = two_devices();
        let (mut watching, received) = playing(fake);
        watching.shared.choose(chosen("a"));
        sound_flows(fake, &mut watching);
        fake.with(1, |device| device.alive = false).expect("exists");
        sound_flows(fake, &mut watching);
        assert_eq!(events(&received), [AudioEvent::DeviceLost]);
        fake.state().default = Some(2);
        sound_flows(fake, &mut watching);
        sound_flows(fake, &mut watching);
        assert_eq!(events(&received), [missing("a"), moved()]);
        assert_eq!(fake.running(), [2]);
    }

    #[test]
    fn a_chosen_device_that_returns_waits_to_be_chosen_again() {
        let fake = two_devices();
        let (mut watching, received) = playing(fake);
        fake.with(2, |device| device.alive = false).expect("exists");
        watching.shared.choose(chosen("b"));
        sound_flows(fake, &mut watching);
        assert_eq!(events(&received), [missing("b")]);
        fake.with(2, |device| device.alive = true).expect("exists");
        sound_flows(fake, &mut watching);
        assert_eq!((events(&received), fake.running()), (vec![], vec![1]));

        watching.shared.choose(chosen("b"));
        sound_flows(fake, &mut watching);
        assert_eq!(fake.running(), [2]);
        sound_flows(fake, &mut watching);
        assert_eq!(events(&received), [moved()]);

        // Each choice is reported anew.
        fake.with(2, |device| device.alive = false).expect("exists");
        sound_flows(fake, &mut watching);
        assert_eq!(events(&received), [missing("b")]);
    }

    #[test]
    fn a_chosen_device_that_returns_under_another_number_is_found() {
        let fake = two_devices();
        let mut output = CoreAudioOutput::with_hardware(fake);
        output.choose(chosen("b"));
        assert_eq!(output.start(CONFIG, Box::new(|_, _, _| {})), Ok(CONFIG));
        assert_eq!(fake.running(), [2]);
        output.stop();
        fake.state().devices[1] = with_uid(9, "b");
        assert_eq!(output.start(CONFIG, Box::new(|_, _, _| {})), Ok(CONFIG));
        assert_eq!(fake.running(), [9]);
        assert_eq!(output.next_event(), None);
    }

    #[test]
    fn a_chosen_device_that_is_away_at_the_start_is_reported() {
        let fake = two_devices();
        let mut output = CoreAudioOutput::with_hardware(fake);
        output.choose(chosen("z"));
        assert_eq!(output.start(CONFIG, Box::new(|_, _, _| {})), Ok(CONFIG));
        assert_eq!(fake.running(), [1]);
        assert_eq!(output.next_event(), Some(missing("z")));
        assert_eq!(output.start(CONFIG, Box::new(|_, _, _| {})), Ok(CONFIG));
        assert_eq!(output.next_event(), None, "once is enough");
    }

    /// `OutputControl` starts again at once if the device wants another rate.
    #[test]
    fn a_missing_device_is_reported_even_if_the_first_start_is_not_the_last() {
        let fake = Fake::new([FakeDevice {
            refuses_start: true,
            ..with_uid(1, "a")
        }]);
        let mut output = CoreAudioOutput::with_hardware(fake);
        output.choose(chosen("z"));
        assert_eq!(output.start(CONFIG, Box::new(|_, _, _| {})), Err(REFUSED));
        fake.with(1, |device| device.refuses_start = false)
            .expect("exists");
        for _ in 0..2 {
            // Nobody reads the news of the first of these.
            assert_eq!(output.start(CONFIG, Box::new(|_, _, _| {})), Ok(CONFIG));
        }
        assert_eq!(output.next_event(), Some(missing("z")));
        assert_eq!(output.next_event(), None);
    }

    #[test]
    fn with_no_device_at_all_the_first_to_come_is_used() {
        for (first, told) in [("b", vec![]), ("a", vec![missing("b")])] {
            let fake = two_devices();
            let (mut watching, received) = playing(fake);
            fake.state().devices.clear();
            fake.state().default = None;
            watching.shared.choose(chosen("b"));
            sound_flows(fake, &mut watching);
            assert_eq!(events(&received), [AudioEvent::DeviceLost]);

            fake.state().devices.push(with_uid(5, first));
            fake.state().default = Some(5);
            sound_flows(fake, &mut watching);
            assert_eq!((events(&received), fake.running()), (told, vec![5]));

            // The other one comes too late.
            let other = if first == "a" { "b" } else { "a" };
            fake.state().devices.push(with_uid(6, other));
            sound_flows(fake, &mut watching);
            assert_eq!(
                (events(&received), fake.running()),
                (vec![moved()], vec![5])
            );
        }

        // There is nothing to start with either, and that marks nothing.
        let fake = Fake::new([]);
        let mut output = CoreAudioOutput::with_hardware(fake);
        output.choose(chosen("b"));
        let none = Err(AudioError::NoDevice);
        assert_eq!(output.start(CONFIG, Box::new(|_, _, _| {})), none);
        fake.state().devices = vec![with_uid(1, "a"), with_uid(2, "b")];
        fake.state().default = Some(1);
        assert_eq!(output.start(CONFIG, Box::new(|_, _, _| {})), Ok(CONFIG));
        assert_eq!(fake.running(), [2]);
    }

    #[test]
    fn a_chosen_device_that_refuses_to_play_is_not_missing() {
        let fake = two_devices();
        fake.with(2, |device| device.refuses_start = true)
            .expect("exists");
        let mut output = CoreAudioOutput::with_hardware(fake);
        output.choose(chosen("b"));
        assert_eq!(output.start(CONFIG, Box::new(|_, _, _| {})), Err(REFUSED));

        let (mut watching, received) = playing(fake);
        watching.shared.choose(chosen("b"));
        sound_flows(fake, &mut watching);
        sound_flows(fake, &mut watching);
        assert_eq!(events(&received), [AudioEvent::DeviceLost]);
        fake.with(2, |device| device.refuses_start = false)
            .expect("exists");
        sound_flows(fake, &mut watching);
        assert_eq!(fake.running(), [2]);
    }

    #[test]
    fn each_device_gets_its_own_rate_back_when_the_choice_changes() {
        let second = FakeDevice {
            uid: Some("b"),
            ..slower(2)
        };
        let fake = Fake::new([with_uid(1, "a"), second, headphones(3)]);
        let (mut watching, _received) = playing(fake);
        for (uid, number) in [("b", 2), ("headphones", 3), ("a", 1)] {
            watching.shared.choose(chosen(uid));
            sound_flows(fake, &mut watching);
            assert_eq!(fake.running(), [number]);
        }
        assert_eq!(rates_set(fake, 2), [48_000, 44_100]);
        assert_eq!(rates_set(fake, 3), [48_000, 44_100]);
        assert!(rates_set(fake, 1).is_empty());
    }

    #[test]
    fn choosing_a_device_with_another_rate_reports_that_rate() {
        let stuck = FakeDevice {
            offers: vec![44_100],
            ..headphones(2)
        };
        let fake = Fake::new([with_uid(1, "a"), stuck]);
        let (mut watching, received) = playing(fake);
        watching.shared.choose(chosen("headphones"));
        assert!(watching.check(Instant::now()).is_break());
        let ended = [AudioEvent::SampleRateChanged(44_100)];
        assert_eq!(events(&received), ended);
        assert!(fake.is_clean());

        // Starting again stays on it.
        let mut output = CoreAudioOutput::with_hardware(fake);
        output.choose(chosen("headphones"));
        let own_rate = StreamConfig {
            sample_rate: 44_100,
            ..CONFIG
        };
        assert_eq!(output.start(own_rate, Box::new(|_, _, _| {})), Ok(own_rate));
        assert_eq!(fake.running(), [2]);
    }

    #[test]
    fn moving_keeps_the_place() {
        let fake = two_devices();
        let (mut watching, _received) = playing(fake);
        let mut count = 0.0;
        let render = move |left: &mut [f32], _: &mut [f32], _: Extra<'_>| {
            for left in left {
                *left = count;
                count += 1.0;
            }
        };
        let installed = watching.shared.renderer.install(Renderer {
            render: Box::new(render),
            scratch: vec![0.0; 128].into(),
            more: [].into(),
            sample_rate: 48_000,
        });
        assert_eq!(installed, Ok(()));
        let mut heard = Vec::new();
        for (uid, number) in [("a", 1), ("b", 2), ("a", 1)] {
            watching.shared.choose(chosen(uid));
            assert!(watching.check(Instant::now()).is_continue());
            assert_eq!(fake.running(), [number]);
            for _ in 0..3 {
                let block = fake.block(number);
                heard.extend(block.streams[0].iter().step_by(2).copied());
            }
        }
        let expected: Vec<_> = (0..9 * 64).map(|sample| sample as f32).collect();
        assert_eq!(heard, expected);
    }

    /// Plays silence on the real device, so it needs one and is not run by
    /// default: `cargo test -p fq-platform -- --ignored`
    #[test]
    #[ignore = "needs an output device"]
    fn a_real_device_plays_and_shares_its_workgroup() {
        let mut output = CoreAudioOutput::new();
        for _ in 0..2 {
            let config = StreamConfig {
                sample_rate: 48_000,
                buffer_frames: 64,
            };
            let accepted = output
                .start(config, Box::new(|left, _, _| assert!(left.len() <= 64)))
                .expect("starts");
            let group = output.workgroup().expect("the device has a workgroup");
            thread::spawn(move || {
                drop(crate::macos::thread::enter_realtime(Some(&group), accepted).expect("joins"));
            })
            .join()
            .expect("the worker finishes");
            thread::sleep(Duration::from_millis(500));
            output.stop();
            let stats = output.stats();
            assert!(stats.callbacks > 100, "{stats:?}");
            assert_eq!(output.next_event(), None);
            assert!(output.workgroup().is_none());
            // Nothing runs after `stop`.
            thread::sleep(Duration::from_millis(50));
            assert_eq!(output.stats(), stats);
        }
    }
}
