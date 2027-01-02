//! Opens and closes the sound device on a thread of its own, so that a slow
//! device never holds up the window.
//!
//! Three threads are involved. The caller's never waits for the others, except in
//! [`OutputControl::shutdown`]:
//!
//! - The **caller's** thread, usually the window's, sends requests and reads news.
//! - The **control** thread owns the output. It calls [`MakeRender`], which builds
//!   the engine and its players. It also frees them, inside the output's `start`
//!   or `stop`, once the audio thread can no longer be using them. If the output is
//!   dropped without `shutdown`, this still happens here.
//! - The device's **audio thread** only runs the [`RenderFn`]. Nothing here is
//!   called from it, so this module may allocate and lock.

use std::cell::Cell;
use std::ops::ControlFlow;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use crate::audio::{
    AudioError, AudioEvent, AudioOutput, RenderFn, StreamConfig, StreamStats, SystemOutput,
};
use crate::audio_group::AudioGroup;
use crate::outputs::OutputId;

/// How many times to try to open a device that wants another sample rate.
const RATE_ATTEMPTS: usize = 4;
/// How often to look for news from an open device.
const CHECK_INTERVAL: Duration = Duration::from_millis(100);
/// How long quitting may wait for the device to get its own sample rate back.
const SHUTDOWN_TIME: Duration = Duration::from_secs(5);

/// Builds everything that plays, for a device with this configuration. What the
/// caller keeps, such as the controls of one or many players, it can send itself
/// through a channel that it makes for each `start`.
///
/// This runs on the control thread. It is called again if the device turns out to
/// have another sample rate, and only the last result is used. By then the render
/// function before it has been dropped, unless a callback is stuck, so anything
/// lent to that one is free again.
///
/// The first result may run for a moment at the wrong rate, so it must be silent
/// until [`ControlEvent::Ready`].
pub type MakeRender = Box<dyn FnMut(StreamConfig) -> RenderFn + Send>;

/// An audio output that also reports what happens to it.
pub trait Output: AudioOutput {
    /// The next thing that happened to the stream, if there is one. Never waits.
    fn next_event(&mut self) -> Option<AudioEvent>;
    /// Where threads that help the audio thread belong. By default no device ever opens it,
    /// so they stay asleep.
    fn group(&self) -> AudioGroup {
        AudioGroup::default()
    }
}

impl Output for SystemOutput {
    fn next_event(&mut self) -> Option<AudioEvent> {
        SystemOutput::next_event(self)
    }

    #[cfg(target_os = "macos")]
    fn group(&self) -> AudioGroup {
        SystemOutput::group(self)
    }
}

/// What became of the latest [`OutputControl::start`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ControlEvent {
    /// The device is being opened, which can take a few seconds.
    Opening,
    /// The device is open and runs like this. The render function that was made
    /// last is the one in use.
    Ready(StreamConfig),
    /// There is no sound. The next `start` tries again.
    Failed(AudioError),
    /// Something happened to the open stream.
    Stream(AudioEvent),
}

/// What the caller sends to the control thread.
enum Message {
    /// See [`OutputControl::choose`].
    Choose(Option<OutputId>),
    /// A request, with the number of requests before it.
    Request(u64, Request),
}

enum Request {
    Start(StreamConfig, MakeRender),
    Stop,
    Quit,
}

/// Runs an output on its own thread, so that slow devices hold nobody up.
///
/// Only [`shutdown`](Self::shutdown) waits. Dropping this also stops the output,
/// but does not wait for it.
pub struct OutputControl {
    messages: Sender<Message>,
    /// News, with the number of the request it is about.
    events: Receiver<(u64, ControlEvent)>,
    /// The number of the latest request.
    latest: Cell<u64>,
    /// Whether the caller wants sound and has not heard that there is none.
    wanted: Cell<bool>,
    stats: Arc<Mutex<StreamStats>>,
    group: AudioGroup,
    /// Closes when the control thread has finished with the output.
    finished: Receiver<()>,
}

impl OutputControl {
    pub fn new(output: impl Output + Send + 'static) -> Self {
        Self::with_wake(output, || {})
    }

    /// Calls `wake` on the control thread each time that there is news, so that the
    /// caller can sleep until then.
    pub fn with_wake(
        output: impl Output + Send + 'static,
        wake: impl Fn() + Send + 'static,
    ) -> Self {
        let (control, worker) = Self::connect(output, Box::new(wake));
        // If there is no thread, the worker's ends of the channels close, and
        // `next_event` reports that as a failure.
        let _ = thread::Builder::new()
            .name("fq-audio-control".into())
            .spawn(move || worker.run());
        control
    }

    /// Makes no thread, for tests. The requests are carried out by
    /// [`Worker::catch_up`].
    pub fn by_hand<O: Output>(output: O) -> (Self, Worker<O>) {
        Self::connect(output, Box::new(|| {}))
    }

    fn connect<O: Output>(output: O, wake: Box<dyn Fn() + Send>) -> (Self, Worker<O>) {
        let (messages, received) = channel();
        let (sender, events) = channel();
        let (finishing, finished) = channel();
        let stats = Arc::default();
        let group = output.group();
        let worker = Worker {
            output,
            messages: received,
            next: None,
            events: sender,
            wake,
            stats: Arc::clone(&stats),
            open: None,
            _finishing: finishing,
        };
        let control = Self {
            messages,
            events,
            latest: Cell::new(0),
            wanted: Cell::new(false),
            stats,
            group,
            finished,
        };
        (control, worker)
    }

    /// Opens the device, or opens it again if it is open. Returns at once. A newer
    /// request replaces one that has not begun.
    ///
    /// From now on, [`next_event`](Self::next_event) has no news of earlier
    /// requests, except [`AudioEvent::OutputMissing`].
    pub fn start(&self, config: StreamConfig, render: MakeRender) {
        self.wanted.set(true);
        self.request(Request::Start(config, render));
    }

    /// Closes the device. Returns at once, so the last blocks may still be playing.
    /// There is no more news until the next `start`, except
    /// [`AudioEvent::OutputMissing`].
    pub fn stop(&self) {
        self.wanted.set(false);
        self.request(Request::Stop);
    }

    /// See [`AudioOutput::choose`]. Returns at once.
    ///
    /// Unlike the other requests, this replaces none and is never replaced by one. It
    /// takes effect before any request sent after it, and the news of an open stream
    /// carries on. While a device is being opened, it waits for that to end.
    pub fn choose(&self, output: Option<OutputId>) {
        // Without a thread, `next_event` reports the failure.
        let _ = self.messages.send(Message::Choose(output));
    }

    /// The next piece of news, if there is any: opening, ready, failed, or an
    /// event from the stream. Never waits.
    pub fn next_event(&mut self) -> Option<ControlEvent> {
        loop {
            match self.events.try_recv() {
                // This is about the choice, not the stream, and is never repeated.
                Ok((_, event @ ControlEvent::Stream(AudioEvent::OutputMissing(_)))) => {
                    return Some(event);
                }
                Ok((request, _)) if request != self.latest.get() => {}
                Ok((_, event)) => {
                    if matches!(event, ControlEvent::Failed(_)) {
                        self.wanted.set(false);
                    }
                    return Some(event);
                }
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    // The thread could not start, or something in it panicked.
                    return self.wanted.replace(false).then_some(ControlEvent::Failed(
                        AudioError::System {
                            operation: "keep the sound device running",
                            status: -1,
                        },
                    ));
                }
            }
        }
    }

    /// Counts since the device last opened, at most a moment old. They stay
    /// readable after `stop`.
    pub fn stats(&self) -> StreamStats {
        // Held only to copy a few numbers, and never by the audio thread.
        *self.stats.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Open while a device plays. See [`AudioGroup`].
    pub fn group(&self) -> &AudioGroup {
        &self.group
    }

    /// Stops and waits, for when the app quits. The device then has its own sample
    /// rate back. Gives up after 5 seconds. The counts stay readable, but nothing can
    /// open the device again.
    pub fn shutdown(&mut self) {
        self.shutdown_within(SHUTDOWN_TIME);
    }

    fn shutdown_within(&mut self, limit: Duration) {
        self.wanted.set(false);
        self.request(Request::Quit);
        // Nothing is ever sent. This waits for the other end to close.
        let _ = self.finished.recv_timeout(limit);
    }

    fn request(&self, request: Request) {
        self.latest.set(self.latest.get() + 1);
        // Without a thread, `next_event` reports the failure.
        let message = Message::Request(self.latest.get(), request);
        let _ = self.messages.send(message);
    }
}

impl Drop for OutputControl {
    fn drop(&mut self) {
        // Replaces any request to open the device that has not begun.
        self.request(Request::Quit);
    }
}

/// Carries out the requests. The control thread owns it.
pub struct Worker<O> {
    output: O,
    messages: Receiver<Message>,
    /// A request that arrived while another was being carried out.
    next: Option<(u64, Request)>,
    events: Sender<(u64, ControlEvent)>,
    stats: Arc<Mutex<StreamStats>>,
    /// See [`OutputControl::with_wake`].
    wake: Box<dyn Fn() + Send>,
    /// The request that opened the device, while it is open.
    open: Option<u64>,
    /// Closes last, once the output has been dropped.
    _finishing: Sender<()>,
}

impl<O: Output> Worker<O> {
    /// The output that is being controlled.
    pub fn output(&self) -> &O {
        &self.output
    }

    pub fn output_mut(&mut self) -> &mut O {
        &mut self.output
    }

    /// Carries out the newest request, if there is one, and passes on news.
    pub fn catch_up(&mut self) {
        if self.is_replaced()
            && let Some((number, request)) = self.next.take()
        {
            let _ = self.carry_out(number, request);
        }
        self.pass_on_news();
    }

    fn run(mut self) {
        while let Some((number, request)) = self.wait() {
            if self.carry_out(number, request).is_break() {
                return;
            }
        }
        self.close();
    }

    /// Breaks if there will be no more requests.
    fn carry_out(&mut self, number: u64, request: Request) -> ControlFlow<()> {
        match request {
            Request::Start(config, make) => self.start(number, config, make),
            Request::Stop => self.close(),
            Request::Quit => {
                self.close();
                return ControlFlow::Break(());
            }
        }
        ControlFlow::Continue(())
    }

    fn pass_on_news(&mut self) {
        if let Some(number) = self.open {
            while let Some(event) = self.output.next_event() {
                self.report(number, ControlEvent::Stream(event));
            }
            self.count();
        }
    }

    /// Waits for the newest request, and passes on news until then. `None` if
    /// nobody can send one any more.
    fn wait(&mut self) -> Option<(u64, Request)> {
        loop {
            if self.is_replaced() {
                return self.next.take();
            }
            if self.open.is_none() {
                let message = self.messages.recv().ok()?;
                self.receive(message);
                continue;
            }
            self.pass_on_news();
            match self.messages.recv_timeout(CHECK_INTERVAL) {
                Ok(message) => self.receive(message),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return None,
            }
        }
    }

    /// Whether there is a newer request than the one being carried out. Keeps only
    /// the newest, and frees the others here.
    fn is_replaced(&mut self) -> bool {
        while let Ok(message) = self.messages.try_recv() {
            self.receive(message);
        }
        self.next.is_some()
    }

    /// Carries out a choice at once, so before every request that has not begun. A
    /// request waits, and replaces the one before it.
    fn receive(&mut self, message: Message) {
        match message {
            Message::Choose(output) => self.output.choose(output),
            Message::Request(number, request) => self.next = Some((number, request)),
        }
    }

    fn start(&mut self, number: u64, mut config: StreamConfig, mut make: MakeRender) {
        self.report(number, ControlEvent::Opening);
        for _ in 0..RATE_ATTEMPTS {
            // The last render function goes before the next is made. See
            // `MakeRender`.
            self.close();
            if self.is_replaced() {
                return;
            }
            let render = make(config);
            match self.output.start(config, render) {
                Ok(accepted) => {
                    self.open = Some(number);
                    self.count();
                    // What was made depends on the rate, so make it again for
                    // another one.
                    if accepted.sample_rate == config.sample_rate {
                        self.report(number, ControlEvent::Ready(accepted));
                        return;
                    }
                    config.sample_rate = accepted.sample_rate;
                }
                Err(error) => {
                    self.count();
                    self.report(number, ControlEvent::Failed(error));
                    return;
                }
            }
        }
        self.close();
        let error = AudioError::System {
            operation: "agree on a sample rate with the device",
            status: -1,
        };
        self.report(number, ControlEvent::Failed(error));
    }

    fn close(&mut self) {
        if self.open.take().is_some() {
            self.output.stop();
            self.count();
        }
    }

    fn count(&self) {
        let stats = self.output.stats();
        *self.stats.lock().unwrap_or_else(PoisonError::into_inner) = stats;
    }

    fn report(&self, number: u64, event: ControlEvent) {
        // Nobody listens while the app quits.
        let _ = self.events.send((number, event));
        (self.wake)();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Condvar;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread::ThreadId;
    use std::time::Instant;

    use super::*;

    const CONFIG: StreamConfig = StreamConfig {
        sample_rate: 48_000,
        buffer_frames: 256,
    };
    /// Long enough for a very busy computer. Only a failing test waits for it.
    const PATIENCE: Duration = Duration::from_secs(20);

    /// What a pretend device was asked to do.
    #[derive(Clone, Debug, PartialEq, Eq)]
    enum Call {
        Start(u32),
        Stop,
        Choose(Option<OutputId>),
        Drop,
    }

    #[derive(Default)]
    struct State {
        calls: Vec<Call>,
        /// While set, opening the device waits.
        held: bool,
        /// Set while something waits.
        waiting: bool,
        /// The rates it runs at instead of the one asked for, one for each start.
        rates: Vec<u32>,
        failures: usize,
        events: Vec<AudioEvent>,
        stats: StreamStats,
    }

    /// The test's side of a pretend device.
    #[derive(Clone, Default)]
    struct Device(Arc<(Mutex<State>, Condvar)>);

    impl Device {
        fn with<T>(&self, action: impl FnOnce(&mut State) -> T) -> T {
            // A failed test may have poisoned it. Another panic would hide the first.
            let mut state = self.0.0.lock().unwrap_or_else(PoisonError::into_inner);
            let result = action(&mut state);
            drop(state);
            self.0.1.notify_all();
            result
        }

        fn wait_until(&self, mut done: impl FnMut(&State) -> bool) {
            let state = self.0.0.lock().unwrap();
            let (_state, result) = (self.0.1)
                .wait_timeout_while(state, PATIENCE, |state| !done(state))
                .unwrap();
            assert!(!result.timed_out(), "it never happened");
        }

        fn calls(&self) -> Vec<Call> {
            self.with(|state| state.calls.clone())
        }

        fn opened(&self) -> usize {
            let calls = self.calls();
            calls
                .iter()
                .filter(|call| matches!(call, Call::Start(_)))
                .count()
        }

        fn control(&self) -> OutputControl {
            OutputControl::new(Pretend(self.clone(), None))
        }

        /// A control that is opening the device, and stuck there.
        fn stuck(&self) -> OutputControl {
            self.with(|state| state.held = true);
            let control = self.control();
            control.start(CONFIG, silence());
            self.wait_until(|state| state.waiting);
            control
        }

        fn let_go(&self) {
            self.with(|state| state.held = false);
        }
    }

    struct Pretend(Device, Option<RenderFn>);

    impl AudioOutput for Pretend {
        fn start(
            &mut self,
            mut config: StreamConfig,
            render: RenderFn,
        ) -> Result<StreamConfig, AudioError> {
            self.0.with(|state| {
                state.calls.push(Call::Start(config.sample_rate));
                state.waiting = state.held;
            });
            self.0.wait_until(|state| !state.held);
            self.0.with(|state| {
                state.waiting = false;
                if state.failures > 0 {
                    state.failures -= 1;
                    return Err(AudioError::NoDevice);
                }
                if !state.rates.is_empty() {
                    config.sample_rate = state.rates.remove(0);
                }
                self.1 = Some(render);
                Ok(config)
            })
        }

        fn stop(&mut self) {
            self.1 = None;
            self.0.with(|state| state.calls.push(Call::Stop));
        }

        fn stats(&self) -> StreamStats {
            self.0.with(|state| state.stats)
        }

        fn choose(&mut self, output: Option<OutputId>) {
            self.0.with(|state| state.calls.push(Call::Choose(output)));
        }
    }

    impl Output for Pretend {
        fn next_event(&mut self) -> Option<AudioEvent> {
            self.0
                .with(|state| (!state.events.is_empty()).then(|| state.events.remove(0)))
        }
    }

    impl Drop for Pretend {
        fn drop(&mut self) {
            self.0.with(|state| state.calls.push(Call::Drop));
        }
    }

    fn silence() -> MakeRender {
        Box::new(|_| Box::new(|_, _, _| {}))
    }

    /// Waits for the next piece of news.
    fn news(control: &mut OutputControl) -> ControlEvent {
        let end = Instant::now() + PATIENCE;
        loop {
            if let Some(event) = control.next_event() {
                return event;
            }
            assert!(Instant::now() < end, "no news came");
            thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn the_real_output_can_be_controlled() {
        // Building it is enough. Tests must not touch the real device.
        fn check<O: Output + Send + 'static>() {}
        check::<SystemOutput>();
    }

    #[test]
    fn requests_return_while_the_device_is_stuck() {
        let device = Device::default();
        let mut control = device.stuck();
        // If any of these waited, the test would never let the device go.
        control.start(CONFIG, silence());
        control.stop();
        control.start(CONFIG, silence());
        control.stats();
        assert_eq!(control.next_event(), None, "that was about an old request");
        assert_eq!(device.calls(), [Call::Start(48_000)]);
        device.let_go();
        assert_eq!(news(&mut control), ControlEvent::Opening);
        assert_eq!(news(&mut control), ControlEvent::Ready(CONFIG));
    }

    #[test]
    fn no_call_takes_a_millisecond_while_a_device_takes_two_seconds() {
        struct Slow;
        impl AudioOutput for Slow {
            fn start(&mut self, c: StreamConfig, _: RenderFn) -> Result<StreamConfig, AudioError> {
                thread::sleep(Duration::from_secs(2));
                Ok(c)
            }
            fn stop(&mut self) {
                thread::sleep(Duration::from_secs(2));
            }
            fn stats(&self) -> StreamStats {
                StreamStats::default()
            }
            fn choose(&mut self, _: Option<OutputId>) {}
        }
        impl Output for Slow {
            fn next_event(&mut self) -> Option<AudioEvent> {
                None
            }
        }
        fn time(action: impl FnOnce()) -> Duration {
            let start = Instant::now();
            action();
            start.elapsed()
        }

        let mut control = OutputControl::new(Slow);
        // A busy computer can pause this thread at any moment, so the best of a few
        // rounds counts. A call that waited for the device would spoil every one.
        let rounds = (0..5).map(|_| {
            let calls = [
                time(|| control.start(CONFIG, silence())),
                time(|| _ = control.next_event()),
                time(|| _ = control.stats()),
                time(|| control.stop()),
            ];
            thread::sleep(Duration::from_millis(20));
            calls.into_iter().max().unwrap()
        });
        let slowest = rounds.min().unwrap();
        println!("slowest call in the best round: {slowest:?}");
        assert!(slowest < Duration::from_millis(1), "{slowest:?}");
    }

    fn id(name: &str) -> Option<OutputId> {
        Some(OutputId(name.into()))
    }

    #[test]
    fn choosing_does_not_replace_a_start() {
        let device = Device::default();
        let mut control = device.stuck();
        control.start(CONFIG, silence());
        control.choose(id("a"));
        device.let_go();
        assert_eq!(news(&mut control), ControlEvent::Opening);
        assert_eq!(news(&mut control), ControlEvent::Ready(CONFIG));
        let expected = [
            Call::Start(48_000),
            Call::Choose(id("a")),
            Call::Stop,
            Call::Start(48_000),
        ];
        assert_eq!(device.calls(), expected);

        // The news of the open stream carries on.
        control.choose(None);
        device.with(|state| state.events.push(AudioEvent::DeviceLost));
        let lost = ControlEvent::Stream(AudioEvent::DeviceLost);
        assert_eq!(news(&mut control), lost);
        device.wait_until(|state| state.calls.last() == Some(&Call::Choose(None)));
    }

    #[test]
    fn news_of_a_missing_device_outlives_the_stream() {
        let device = Device::default();
        let (mut control, mut worker) = OutputControl::by_hand(Pretend(device.clone(), None));
        control.choose(id("a"));
        control.start(CONFIG, silence());
        let missing = AudioEvent::OutputMissing(OutputId("a".into()));
        let events = vec![AudioEvent::DeviceLost, missing.clone()];
        device.with(|state| state.events = events);
        worker.catch_up();
        // The caller stops before it reads the news. The output will not repeat it.
        control.stop();
        assert_eq!(control.next_event(), Some(ControlEvent::Stream(missing)));
        assert_eq!(control.next_event(), None);
    }

    #[test]
    fn choosing_comes_before_the_next_start() {
        let device = Device::default();
        let (control, mut worker) = OutputControl::by_hand(Pretend(device.clone(), None));
        control.choose(id("a"));
        control.start(CONFIG, silence());
        // Neither of these replaces a choice either.
        control.stop();
        control.choose(id("b"));
        control.start(CONFIG, silence());
        worker.catch_up();
        let expected = [
            Call::Choose(id("a")),
            Call::Choose(id("b")),
            Call::Start(48_000),
        ];
        assert_eq!(device.calls(), expected);
        // Nothing has to be open.
        control.stop();
        control.choose(None);
        worker.catch_up();
        let calls = device.calls();
        assert!(
            calls.ends_with(&[Call::Choose(None), Call::Stop]),
            "{calls:?}"
        );
    }

    #[test]
    fn choosing_while_a_device_opens_returns_at_once() {
        let device = Device::default();
        let mut control = device.stuck();
        // The best of a few, because a busy computer can pause this thread. A call
        // that waited would never return, because the device is let go only below.
        let times = (0..5).map(|_| {
            let start = Instant::now();
            control.choose(id("a"));
            start.elapsed()
        });
        let quickest = times.min().unwrap();
        println!("choosing took {quickest:?}");
        assert!(quickest < Duration::from_millis(1), "{quickest:?}");
        assert_eq!(device.calls(), [Call::Start(48_000)]);
        device.let_go();
        assert_eq!(news(&mut control), ControlEvent::Opening);
        assert_eq!(news(&mut control), ControlEvent::Ready(CONFIG));
        device.wait_until(|state| state.calls.last() == Some(&Call::Choose(id("a"))));
    }

    #[test]
    fn stopping_before_the_device_opens_leaves_it_closed() {
        let device = Device::default();
        // It does not try the device's own rate first.
        device.with(|state| state.rates = vec![44_100]);
        let mut control = device.stuck();
        control.stop();
        device.let_go();
        device.wait_until(|state| state.calls.len() == 2);
        assert_eq!(device.calls(), [Call::Start(48_000), Call::Stop]);
        assert_eq!(control.next_event(), None);
    }

    #[test]
    fn ten_quick_presses_open_the_device_at_most_once_more() {
        for last_stops in [false, true] {
            let device = Device::default();
            let mut control = device.stuck();
            for _ in 0..10 {
                control.stop();
                control.start(CONFIG, silence());
            }
            if last_stops {
                control.stop();
            }
            device.let_go();
            if last_stops {
                control.shutdown();
                assert_eq!(device.opened(), 1);
            } else {
                assert_eq!(news(&mut control), ControlEvent::Opening);
                assert_eq!(news(&mut control), ControlEvent::Ready(CONFIG));
                assert_eq!(device.opened(), 2);
            }
        }
    }

    #[test]
    fn a_failure_is_news_and_the_next_start_tries_again() {
        let device = Device::default();
        device.with(|state| state.failures = 1);
        let mut control = device.control();
        for last in [
            ControlEvent::Failed(AudioError::NoDevice),
            ControlEvent::Ready(CONFIG),
        ] {
            control.start(CONFIG, silence());
            assert_eq!(news(&mut control), ControlEvent::Opening);
            assert_eq!(news(&mut control), last);
        }
    }

    #[test]
    fn another_sample_rate_makes_the_player_again() {
        /// Counts the render functions that exist.
        struct Alive(Arc<AtomicUsize>);
        impl Drop for Alive {
            fn drop(&mut self) {
                self.0.fetch_sub(1, Ordering::SeqCst);
            }
        }

        let device = Device::default();
        device.with(|state| state.rates = vec![44_100]);
        let mut control = device.control();
        let alive = Arc::new(AtomicUsize::new(0));
        let (sender, made) = channel::<(u32, usize, ThreadId)>();
        let make: MakeRender = Box::new(move |config| {
            let before = alive.fetch_add(1, Ordering::SeqCst);
            let made = (config.sample_rate, before, thread::current().id());
            sender.send(made).unwrap();
            let alive = Alive(Arc::clone(&alive));
            Box::new(move |_, _, _| {
                let _ = &alive;
            })
        });
        control.start(CONFIG, make);
        assert_eq!(news(&mut control), ControlEvent::Opening);
        let accepted = StreamConfig {
            sample_rate: 44_100,
            ..CONFIG
        };
        assert_eq!(news(&mut control), ControlEvent::Ready(accepted));
        let made: Vec<_> = made.try_iter().collect();
        let rates: Vec<_> = made
            .iter()
            .map(|(rate, before, _)| (*rate, *before))
            .collect();
        // The first was gone before the second was made, so that they can share.
        assert_eq!(rates, [(48_000, 0), (44_100, 0)]);
        assert!(made.iter().all(|(_, _, id)| *id != thread::current().id()));
    }

    #[test]
    fn a_device_that_never_agrees_on_a_rate_fails_and_is_closed() {
        let device = Device::default();
        device.with(|state| state.rates = vec![1, 2, 3, 4, 5]);
        let mut control = device.control();
        control.start(CONFIG, silence());
        assert_eq!(news(&mut control), ControlEvent::Opening);
        let failed = news(&mut control);
        assert!(matches!(
            failed,
            ControlEvent::Failed(AudioError::System { .. })
        ));
        assert_eq!(device.opened(), RATE_ATTEMPTS);
        assert_eq!(device.calls().last(), Some(&Call::Stop));
    }

    #[test]
    fn news_and_counts_from_the_stream_arrive_in_order() {
        let device = Device::default();
        let mut control = device.control();
        control.start(CONFIG, silence());
        assert_eq!(news(&mut control), ControlEvent::Opening);
        assert_eq!(news(&mut control), ControlEvent::Ready(CONFIG));
        let stats = StreamStats {
            callbacks: 7,
            ..StreamStats::default()
        };
        let events = [
            AudioEvent::DeviceLost,
            AudioEvent::SampleRateChanged(44_100),
        ];
        device.with(|state| {
            state.stats = stats;
            state.events = events.to_vec();
        });
        for event in events {
            assert_eq!(news(&mut control), ControlEvent::Stream(event));
        }
        control.shutdown();
        assert_eq!(control.stats(), stats);
    }

    #[test]
    fn a_new_request_ends_the_news_of_the_last_one() {
        let device = Device::default();
        let mut control = device.control();
        control.start(CONFIG, silence());
        assert_eq!(news(&mut control), ControlEvent::Opening);
        assert_eq!(news(&mut control), ControlEvent::Ready(CONFIG));
        device.with(|state| state.events.push(AudioEvent::DeviceLost));
        device.wait_until(|state| state.events.is_empty());
        control.start(CONFIG, silence());
        assert_eq!(news(&mut control), ControlEvent::Opening);
        assert_eq!(news(&mut control), ControlEvent::Ready(CONFIG));
        let expected = [Call::Start(48_000), Call::Stop, Call::Start(48_000)];
        assert_eq!(device.calls(), expected);
    }

    #[test]
    fn quitting_waits_for_the_device_to_close() {
        let device = Device::default();
        let mut control = device.stuck();
        let release = device.clone();
        let helper = thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            release.let_go();
        });
        control.shutdown();
        let expected = [Call::Start(48_000), Call::Stop, Call::Drop];
        assert_eq!(device.calls(), expected);
        helper.join().unwrap();
    }

    #[test]
    fn quitting_gives_up_on_a_device_that_never_answers() {
        assert_eq!(SHUTDOWN_TIME, Duration::from_secs(5));
        let device = Device::default();
        let mut control = device.stuck();
        control.shutdown_within(Duration::from_millis(20));
        assert_eq!(device.calls(), [Call::Start(48_000)]);
        device.let_go();
    }

    #[test]
    fn dropping_the_control_closes_the_device_too() {
        let device = Device::default();
        let mut control = device.control();
        control.start(CONFIG, silence());
        assert_eq!(news(&mut control), ControlEvent::Opening);
        assert_eq!(news(&mut control), ControlEvent::Ready(CONFIG));
        drop(control);
        device.wait_until(|state| state.calls.contains(&Call::Drop));
        let expected = [Call::Start(48_000), Call::Stop, Call::Drop];
        assert_eq!(device.calls(), expected);
    }

    #[test]
    fn a_panic_while_opening_is_a_failure() {
        let device = Device::default();
        let mut control = device.control();
        control.start(CONFIG, Box::new(|_| panic!("on purpose")));
        assert_eq!(news(&mut control), ControlEvent::Opening);
        for _ in 0..2 {
            assert!(matches!(news(&mut control), ControlEvent::Failed(_)));
            assert_eq!(control.next_event(), None, "once is enough");
            control.start(CONFIG, silence());
        }
        // There is nothing left to wait for.
        control.shutdown();
    }

    #[test]
    fn nothing_opens_the_device_after_quitting() {
        let device = Device::default();
        let mut control = device.control();
        control.start(CONFIG, silence());
        assert_eq!(news(&mut control), ControlEvent::Opening);
        assert_eq!(news(&mut control), ControlEvent::Ready(CONFIG));
        for _ in 0..2 {
            control.shutdown();
            assert_eq!(control.next_event(), None, "quitting is no failure");
        }
        control.start(CONFIG, silence());
        assert!(matches!(news(&mut control), ControlEvent::Failed(_)));
        assert_eq!(device.opened(), 1);
    }

    #[test]
    fn news_wakes_the_caller() {
        let device = Device::default();
        let (sender, wakes) = channel();
        let wake = move || _ = sender.send(());
        let mut control = OutputControl::with_wake(Pretend(device.clone(), None), wake);
        control.start(CONFIG, silence());
        for event in [ControlEvent::Opening, ControlEvent::Ready(CONFIG)] {
            wakes.recv_timeout(PATIENCE).unwrap();
            assert_eq!(control.next_event(), Some(event));
        }
    }

    #[test]
    fn by_hand_nothing_happens_until_it_is_told_to() {
        let device = Device::default();
        let (mut control, mut worker) = OutputControl::by_hand(Pretend(device.clone(), None));
        control.start(CONFIG, silence());
        assert_eq!((control.next_event(), device.opened()), (None, 0));
        worker.catch_up();
        assert_eq!(control.next_event(), Some(ControlEvent::Opening));
        assert_eq!(control.next_event(), Some(ControlEvent::Ready(CONFIG)));
        device.with(|state| state.events.push(AudioEvent::DeviceLost));
        worker.catch_up();
        let lost = ControlEvent::Stream(AudioEvent::DeviceLost);
        assert_eq!(control.next_event(), Some(lost));
        control.stop();
        worker.catch_up();
        assert_eq!(device.calls(), [Call::Start(48_000), Call::Stop]);
    }
}
