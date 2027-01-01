//! MIDI input through CoreMIDI.
//!
//! Three threads are involved:
//!
//! - The **caller's** thread starts and stops the input.
//! - CoreMIDI's own high-priority **MIDI thread** calls [`Shared::deliver`],
//!   which must be real-time safe.
//! - The **setup** thread, one for the whole program, hears that sources came or
//!   went, and connects them. CoreMIDI reports changes only on the thread that
//!   first used it, so that thread must live as long as the program.
//!
//! The other threads wait for the MIDI thread, which never waits for them.

use std::cell::{RefCell, UnsafeCell};
use std::ffi::c_void;
use std::mem;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

use block2_06::RcBlock;
use objc2::rc::autoreleasepool;
use objc2_core_foundation::{CFRetained, CFRunLoop, CFString};
use objc2_core_midi::*;

use super::thread::HostClock;
use crate::midi::{
    Change, Listed, MidiError, MidiEvent, MidiFn, MidiInput, MidiMessage, MidiNews, MidiSource,
    MidiSourceId, changes, decode,
};

/// Every input that is running. The setup thread holds this while it connects
/// sources. The MIDI thread never touches it.
static INPUTS: Mutex<Vec<Listening>> = Mutex::new(Vec::new());

/// Receives notes from every MIDI source on the Mac.
pub struct CoreMidiInput {
    /// Never freed, because Apple does not say when a callback can no longer
    /// run. This costs under a hundred bytes per input, not per start.
    shared: &'static Shared,
    news: Option<Receiver<MidiNews>>,
}

impl Default for CoreMidiInput {
    fn default() -> Self {
        Self::new()
    }
}

impl CoreMidiInput {
    pub fn new() -> Self {
        Self {
            shared: Box::leak(Box::new(Shared::new())),
            news: None,
        }
    }
}

impl MidiInput for CoreMidiInput {
    fn start(&mut self, receive: MidiFn) -> Result<(), MidiError> {
        self.stop();
        self.news = None;
        let client = client()?;
        let shared = self.shared;
        // The system keeps a copy of this block and frees it when it likes,
        // perhaps on the MIDI thread. So it owns nothing, only a reference.
        let block = RcBlock::new(move |list: NonNull<MIDIEventList>, gate: *mut c_void| {
            // SAFETY: CoreMIDI passes a valid list, and the pointer that `connect`
            // gave it, which is a `&'static Gate`.
            unsafe { shared.deliver(list, gate) };
        });
        let mut port = 0;
        // SAFETY: `port` is a valid place for the result, and the block takes
        // the arguments that CoreMIDI passes. The system copies it.
        let status = unsafe {
            MIDIInputPortCreateWithProtocol(
                client,
                &CFString::from_static_str("Input"),
                MIDIProtocolID::Protocol_1_0,
                NonNull::from(&mut port),
                RcBlock::as_ptr(&block),
            )
        };
        check("open a MIDI port", status)?;
        // SAFETY: `stop` closed every link, and the new port has none yet.
        unsafe { shared.install(receive) };

        let (sender, news) = channel();
        let mut listening = Listening {
            shared,
            port,
            links: Vec::new(),
            seen: Vec::new(),
            news: sender,
        };
        // Changes announced from here on wait for the lock, so none are missed.
        let mut inputs = lock(&INPUTS);
        listening.update(sources(), &[]);
        inputs.push(listening);
        self.news = Some(news);
        Ok(())
    }

    fn stop(&mut self) {
        let mut inputs = lock(&INPUTS);
        let ours = inputs
            .iter()
            .position(|input| ptr::eq(input.shared, self.shared));
        let Some(listening) = ours.map(|index| inputs.swap_remove(index)) else {
            return;
        };
        drop(inputs);
        for link in &listening.links {
            link.gate.close();
        }
        // SAFETY: this has no requirements. An error means the port is gone.
        unsafe { MIDIPortDispose(listening.port) };
        self.shared.wait_for_callback();
        // SAFETY: every link is closed, and no callback that saw one open is
        // still running.
        let receiver = unsafe { self.shared.take() };
        drop(receiver);
    }

    fn next_news(&mut self) -> Option<MidiNews> {
        self.news.as_ref()?.try_recv().ok()
    }
}

impl Drop for CoreMidiInput {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Tells the MIDI thread which source a message is from, and whether to listen.
struct Gate {
    source: MidiSourceId,
    open: AtomicBool,
}

impl Gate {
    /// Callbacks that start after this ignore the source. One may still be
    /// running, so call [`Shared::wait_for_callback`] next.
    fn close(&self) {
        // SeqCst: see `Shared::deliver`.
        self.open.store(false, Ordering::SeqCst);
    }
}

/// One source connected to a port.
struct Link {
    endpoint: MIDIEndpointRef,
    /// Given to CoreMIDI, which hands it to the callback. Never freed, for the
    /// same reason as `Shared`. This costs eight bytes each time a source
    /// connects, and lets a late callback see that its own link is closed.
    gate: &'static Gate,
}

/// An input that is running, as the setup thread sees it.
struct Listening {
    shared: &'static Shared,
    port: MIDIPortRef,
    links: Vec<Link>,
    seen: Vec<Seen>,
    news: Sender<MidiNews>,
}

impl Listening {
    /// Connects sources that arrived and lets go of ones that went. One that did both
    /// since the last call is reported as gone and then as connected.
    ///
    /// `announced` has an object for each time that the system said it went offline or
    /// came back.
    fn update(&mut self, listed: Vec<Listed>, announced: &[MIDIObjectRef]) {
        for endpoint in self.dropouts(&listed, announced) {
            let link = self.links.iter().find(|link| link.endpoint == endpoint);
            if let Some(id) = link.map(|link| link.gate.source) {
                // It is in the list, so it connects again below.
                self.disconnect(id);
            }
        }
        let known: Vec<_> = self
            .links
            .iter()
            .map(|link| (link.gate.source, link.endpoint))
            .collect();
        for change in changes(&known, listed) {
            match change {
                Change::Connect(listed) => self.connect(listed),
                Change::Disconnect(id) => self.disconnect(id),
            }
        }
    }

    /// The sources that went and came back, or the reverse, without the list showing it.
    fn dropouts(&mut self, listed: &[Listed], announced: &[MIDIObjectRef]) -> Vec<MIDIEndpointRef> {
        self.seen
            .retain(|seen| listed.iter().any(|now| now.endpoint == seen.endpoint));
        let mut dropouts = Vec::new();
        for Listed {
            endpoint, offline, ..
        } in listed
        {
            let count = announcements(*endpoint, announced);
            match self.seen.iter_mut().find(|seen| seen.endpoint == *endpoint) {
                Some(seen) => {
                    if seen.look(*offline, count) {
                        dropouts.push(*endpoint);
                    }
                }
                None => self.seen.push(Seen::new(*endpoint, *offline)),
            }
        }
        dropouts
    }

    fn connect(&mut self, listed: Listed) {
        let gate: &'static Gate = Box::leak(Box::new(Gate {
            source: listed.source.id,
            open: AtomicBool::new(false),
        }));
        // SeqCst includes Release, which shows callbacks the new receiver. The
        // gate opens first, so that no note is lost once the source connects.
        gate.open.store(true, Ordering::SeqCst);
        // SAFETY: the gate lives for ever.
        let status = unsafe {
            MIDIPortConnectSource(
                self.port,
                listed.endpoint,
                ptr::from_ref(gate).cast_mut().cast(),
            )
        };
        if status != 0 {
            // It probably went again. If not, the next announcement of any
            // change tries once more, because the source is still not known.
            gate.close();
            return;
        }
        self.links.push(Link {
            endpoint: listed.endpoint,
            gate,
        });
        // This fails only if nobody reads news any more.
        let _ = self.news.send(MidiNews::Connected(listed.source));
    }

    fn disconnect(&mut self, id: MidiSourceId) {
        let Some(index) = self.links.iter().position(|link| link.gate.source == id) else {
            return;
        };
        let link = self.links.swap_remove(index);
        link.gate.close();
        // SAFETY: this has no requirements. An error means that the source is
        // gone, which we know.
        unsafe { MIDIPortDisconnectSource(self.port, link.endpoint) };
        self.shared.wait_for_callback();
        let _ = self.news.send(MidiNews::Disconnected(id));
    }
}

/// A source in the last list, whether or not it was there to connect.
///
/// The system announces each change of "offline" once, but perhaps later than the list
/// shows it. So a source dropped out and returned between two lists if there are more
/// announcements than the lists explain.
struct Seen {
    endpoint: MIDIEndpointRef,
    offline: bool,
    /// One change is known already, and its announcement is still to come.
    owed: bool,
}

impl Seen {
    fn new(endpoint: MIDIEndpointRef, offline: bool) -> Self {
        Self {
            endpoint,
            offline,
            owed: false,
        }
    }

    /// Takes in whether the source is offline now, and how many changes were announced
    /// since the last call. Returns whether it changed more than the lists show.
    fn look(&mut self, offline: bool, announced: usize) -> bool {
        let known = usize::from(offline != self.offline);
        let new = announced.saturating_sub(self.owed.into());
        self.offline = offline;
        // Changes come in pairs, except for what the lists show. So if the numbers do not
        // match up, one announcement is still to come.
        self.owed = (known + new) % 2 == 1;
        new > known
    }
}

/// Everything the callback can reach.
struct Shared {
    clock: HostClock,
    /// Goes up by one when a callback enters, and again when it leaves, so an
    /// odd number means that one is running.
    passes: AtomicUsize,
    receiver: UnsafeCell<Option<Receiving>>,
}

struct Receiving {
    receive: MidiFn,
    panicked: bool,
}

// SAFETY: only the callback that made `passes` odd uses `receiver`, and only if
// its gate is open. Other threads use it only while every gate is closed and no
// callback runs. Its contents may move between threads because `MidiFn` is `Send`.
unsafe impl Sync for Shared {}

impl Shared {
    fn new() -> Self {
        Self {
            clock: HostClock::new(),
            passes: AtomicUsize::new(0),
            receiver: UnsafeCell::new(None),
        }
    }

    /// CoreMIDI calls this on its MIDI thread. Real-time safe if `receive` is.
    ///
    /// CoreMIDI has one such thread, so callbacks do not overlap. If they ever
    /// did, the second would be ignored, because it must not wait.
    ///
    /// # Safety
    ///
    /// `list` must be valid, as CoreMIDI promises. `gate` must be null or a
    /// `&'static Gate`.
    unsafe fn deliver(&self, list: NonNull<MIDIEventList>, gate: *mut c_void) {
        // SAFETY: the caller promises this.
        let Some(gate) = (unsafe { gate.cast::<Gate>().as_ref() }) else {
            return;
        };
        // This thread writes `passes` and then reads `open`. A closing thread
        // writes `open` and then reads `passes`. SeqCst puts all four in one
        // order, so either we see the closed gate, or the other thread sees us
        // and waits.
        let before = self.passes.load(Ordering::Relaxed);
        if before % 2 == 1 {
            return;
        }
        let inside = before.wrapping_add(1);
        if self
            .passes
            .compare_exchange(before, inside, Ordering::SeqCst, Ordering::Relaxed)
            .is_err()
        {
            return;
        }
        if gate.open.load(Ordering::SeqCst) {
            // SAFETY: this callback made `passes` odd and saw its gate open, so
            // nothing else uses the receiver until the store below.
            if let Some(receiving) = unsafe { &mut *self.receiver.get() } {
                // SAFETY: the caller promises that the list is valid.
                unsafe { self.receive(receiving, list, gate.source) };
            }
        }
        // Whoever sees this also sees everything we did to the receiver.
        self.passes.store(inside.wrapping_add(1), Ordering::SeqCst);
    }

    /// Real-time safe if `receive` is, and never panics.
    ///
    /// # Safety
    ///
    /// `list` must be valid.
    unsafe fn receive(
        &self,
        receiving: &mut Receiving,
        list: NonNull<MIDIEventList>,
        source: MidiSourceId,
    ) {
        if receiving.panicked {
            return;
        }
        // Letting a panic continue into CoreMIDI would end the whole program.
        let result = catch_unwind(AssertUnwindSafe(|| {
            // SAFETY: the caller promises that the list is valid.
            unsafe {
                for_each_message(list, |time, message| {
                    let time = if time == 0 { self.clock.now() } else { time };
                    (receiving.receive)(MidiEvent {
                        source,
                        time_nanos: self.clock.to_nanos(time),
                        message,
                    });
                });
            }
        }));
        if let Err(panic) = result {
            // Freeing is not allowed here, so leak it. This happens once.
            mem::forget(panic);
            receiving.panicked = true;
        }
    }

    /// Waits until a callback that is running now has left. Close gates first,
    /// or another may already have entered.
    fn wait_for_callback(&self) {
        // SeqCst: see `deliver`. Comparing with the number seen first means that
        // later callbacks, from sources still open, cannot keep us here.
        let seen = self.passes.load(Ordering::SeqCst);
        if seen % 2 == 1 {
            while self.passes.load(Ordering::SeqCst) == seen {
                thread::sleep(Duration::from_micros(100));
            }
        }
    }

    /// # Safety
    ///
    /// Every gate must be closed, followed by `wait_for_callback`.
    unsafe fn install(&self, receive: MidiFn) {
        // SAFETY: the caller promises that no callback uses the receiver.
        unsafe {
            *self.receiver.get() = Some(Receiving {
                receive,
                panicked: false,
            });
        }
    }

    /// # Safety
    ///
    /// As for `install`.
    unsafe fn take(&self) -> Option<Receiving> {
        // SAFETY: the caller promises that no callback uses the receiver.
        unsafe { (*self.receiver.get()).take() }
    }
}

/// Passes each message in a list to `emit`, with its time in clock ticks.
/// Real-time safe if `emit` is.
///
/// # Safety
///
/// `list` must be valid, with as many packets as it says, each with as many
/// words as it says.
unsafe fn for_each_message(
    list: NonNull<MIDIEventList>,
    mut emit: impl FnMut(MIDITimeStamp, MidiMessage),
) {
    let list = list.as_ptr();
    // SAFETY: the caller promises a valid list. Packets vary in length and may
    // not be aligned for their time, so this makes no reference to one, and
    // never uses their declared size. Words are aligned, because packets are
    // packed to four bytes.
    unsafe {
        let mut packet = (&raw const (*list).packet).cast::<MIDIEventPacket>();
        for _ in 0..(*list).numPackets {
            let time = (&raw const (*packet).timeStamp).read_unaligned();
            let count = (*packet).wordCount as usize;
            let words = (&raw const (*packet).words).cast::<u32>();
            decode(std::slice::from_raw_parts(words, count), |message| {
                emit(time, message);
            });
            packet = words.add(count).cast();
        }
    }
}

/// Every source the system knows, including unplugged ones.
fn sources() -> Vec<Listed> {
    // SAFETY: these are constants that CoreMIDI sets before any code runs.
    let (unique_id, display_name, offline) = unsafe {
        (
            kMIDIPropertyUniqueID,
            kMIDIPropertyDisplayName,
            kMIDIPropertyOffline,
        )
    };
    // SAFETY: this has no requirements.
    let count = unsafe { MIDIGetNumberOfSources() };
    (0..count)
        .filter_map(|index| {
            // The number may have changed since, which gives 0 or no id. An
            // announcement of that change is on its way.
            // SAFETY: a number that is too high is allowed.
            let endpoint = unsafe { MIDIGetSource(index) };
            Some(Listed {
                source: MidiSource {
                    id: MidiSourceId(integer(endpoint, unique_id)?),
                    name: text(endpoint, display_name).unwrap_or_else(|| "MIDI device".into()),
                },
                endpoint,
                // Sources without this property are always present.
                offline: integer(endpoint, offline).is_some_and(|value| value != 0),
            })
        })
        .collect()
}

/// How many times a source went offline or came back, from the objects that said so. The
/// whole keyboard can say it, or only a part.
fn announcements(endpoint: MIDIEndpointRef, announced: &[MIDIObjectRef]) -> usize {
    if announced.is_empty() {
        return 0;
    }
    let (mut entity, mut device) = (0, 0);
    // SAFETY: both are valid places for the results. They stay 0, which is no object, for
    // a source that belongs to no device.
    unsafe {
        MIDIEndpointGetEntity(endpoint, &mut entity);
        MIDIEntityGetDevice(entity, &mut device);
    }
    let count = |object| announced.iter().filter(|said| **said == object).count();
    // If several say it, that is still one change.
    let counts =
        [endpoint, entity, device].map(|object| if object == 0 { 0 } else { count(object) });
    counts.into_iter().max().unwrap_or(0)
}

fn integer(object: MIDIObjectRef, property: &CFString) -> Option<i32> {
    let mut value = 0;
    // SAFETY: `value` is a valid place for the result.
    let status =
        unsafe { MIDIObjectGetIntegerProperty(object, property, NonNull::from(&mut value)) };
    (status == 0).then_some(value)
}

fn text(object: MIDIObjectRef, property: &CFString) -> Option<String> {
    let mut value: *const CFString = ptr::null();
    // SAFETY: `value` is a valid place for the result.
    let status =
        unsafe { MIDIObjectGetStringProperty(object, property, NonNull::from(&mut value)) };
    let value = NonNull::new(value.cast_mut()).filter(|_| status == 0)?;
    // SAFETY: this reference is ours to release. The notes at the top of Apple's
    // MIDIServices.h say so: "the caller always receives a new reference".
    let value = unsafe { CFRetained::from_raw(value) };
    Some(value.to_string())
}

fn check(operation: &'static str, status: i32) -> Result<(), MidiError> {
    match status {
        0 => Ok(()),
        status => Err(MidiError::System { operation, status }),
    }
}

/// How to reach the setup thread.
struct Setup {
    /// The program's connection to CoreMIDI, once there is one.
    client: Option<MIDIClientRef>,
    /// Asks the thread to try to connect. `None` until it starts.
    requests: Option<Sender<Sender<Result<MIDIClientRef, MidiError>>>>,
}

static SETUP: Mutex<Setup> = Mutex::new(Setup {
    client: None,
    requests: None,
});

/// Set when CoreMIDI announces a change. Only the setup thread uses it.
static CHANGED: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// An object for each time that one went offline or came back, until the setup thread
    /// looks. Only that thread uses it.
    static ANNOUNCED: RefCell<Vec<MIDIObjectRef>> = const { RefCell::new(Vec::new()) };
}

/// The program's connection to CoreMIDI, made on the setup thread. After a
/// failure, the next call tries again on the same thread.
///
/// Trying again does not always help. If a program starts just as the Mac's MIDI
/// service shuts down, because the last program using it has quit, macOS gives
/// error -304 for as long as that program runs. Only restarting it helps.
fn client() -> Result<MIDIClientRef, MidiError> {
    let mut setup = lock(&SETUP);
    if let Some(client) = setup.client {
        return Ok(client);
    }
    let requests = match &setup.requests {
        Some(requests) => requests,
        None => {
            let (sender, requests) = channel();
            thread::Builder::new()
                .name("fq-midi-setup".into())
                .spawn(move || run_setup(&requests))
                .map_err(|error| MidiError::System {
                    operation: "start a thread",
                    status: error.raw_os_error().unwrap_or(-1),
                })?;
            setup.requests.insert(sender)
        }
    };
    let (reply, answer) = channel();
    // If the thread has gone, both of these fail.
    let _ = requests.send(reply);
    let client = answer.recv().unwrap_or(Err(MidiError::System {
        operation: "reach the MIDI setup thread",
        status: -1,
    }))?;
    setup.client = Some(client);
    Ok(client)
}

/// The setup thread. It never ends once it is connected.
fn run_setup(requests: &Receiver<Sender<Result<MIDIClientRef, MidiError>>>) {
    for reply in requests {
        let client = create_client();
        let connected = client.is_ok();
        let _ = reply.send(client);
        if connected {
            break;
        }
    }
    loop {
        // `on_change` ends this, so that the work below does not run inside a
        // call from CoreMIDI.
        CFRunLoop::run();
        // Relaxed: only this thread uses the value.
        if !CHANGED.load(Ordering::Relaxed) {
            // Nothing is listening on this thread. CoreMIDI always is, but if
            // that changes this must not use a whole processor core.
            thread::sleep(Duration::from_secs(1));
        }
        // Another change may be announced during the work, when there is no run
        // loop to end, so look again before going back to it.
        while CHANGED.swap(false, Ordering::Relaxed) {
            autoreleasepool(|_| {
                let mut inputs = lock(&INPUTS);
                let announced = ANNOUNCED.take();
                for input in inputs.iter_mut() {
                    input.update(sources(), &announced);
                }
            });
        }
    }
}

fn create_client() -> Result<MIDIClientRef, MidiError> {
    let mut client = 0;
    // SAFETY: `client` is a valid place for the result, and `on_change` ignores
    // its last argument.
    let status = unsafe {
        MIDIClientCreate(
            &CFString::from_static_str("Echea"),
            Some(on_change),
            ptr::null_mut(),
            NonNull::from(&mut client),
        )
    };
    check("connect to the MIDI system", status)?;
    Ok(client)
}

/// CoreMIDI calls this on the setup thread for each change.
///
/// # Safety
///
/// `notification` must be valid, as CoreMIDI promises.
unsafe extern "C-unwind" fn on_change(notification: NonNull<MIDINotification>, _: *mut c_void) {
    // SAFETY: the caller promises this.
    if let Some(object) = unsafe { offline_changed(notification) } {
        ANNOUNCED.with_borrow_mut(|announced| announced.push(object));
    }
    CHANGED.store(true, Ordering::Relaxed);
    if let Some(run_loop) = CFRunLoop::current() {
        run_loop.stop();
    }
}

/// The object that went offline or came back, if that is what the notification says.
///
/// # Safety
///
/// `notification` must be valid.
unsafe fn offline_changed(notification: NonNull<MIDINotification>) -> Option<MIDIObjectRef> {
    // SAFETY: the caller promises that this is valid. Its first field says which kind it
    // is, and this kind is always a `MIDIObjectPropertyChangeNotification`. The name is a
    // string that lives until the callback ends, and the other name is a constant.
    unsafe {
        if notification.as_ref().messageID != MIDINotificationMessageID::MsgPropertyChanged {
            return None;
        }
        let change = notification
            .cast::<MIDIObjectPropertyChangeNotification>()
            .as_ref();
        (change.propertyName.as_ref() == kMIDIPropertyOffline).then_some(change.object)
    }
}

/// Nothing here can leave the value half changed, so a panic elsewhere does not
/// matter.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, AtomicU64};
    use std::thread::ThreadId;
    use std::time::Instant;

    /// Long enough for a busy machine. A test that passes does not wait.
    const PATIENCE: Duration = Duration::from_secs(10);
    /// Long enough for something that should not happen to happen.
    const A_MOMENT: Duration = Duration::from_millis(200);

    const NOTE: u32 = 0x2090_3C64;
    const NOTE_ON: MidiMessage = MidiMessage::NoteOn {
        channel: 0,
        note: 60,
        velocity: 100,
    };

    /// Virtual sources are shared by the whole Mac, so these tests run one at a
    /// time.
    fn one_at_a_time() -> MutexGuard<'static, ()> {
        static TURN: Mutex<()> = Mutex::new(());
        lock(&TURN)
    }

    /// Unwraps the result of connecting to CoreMIDI.
    fn reached<T>(result: Result<T, MidiError>) -> T {
        result.unwrap_or_else(|error| {
            panic!(
                "{error}. If this is error -304, run the tests again: macOS gives it to a \
                 program that starts just as the Mac's MIDI service shuts down"
            )
        })
    }

    /// A list of packets as CoreMIDI lays it out, each with a time and words.
    fn packed(packets: &[(u64, &[u32])]) -> Vec<u32> {
        let mut list = vec![1, packets.len() as u32]; // The protocol comes first.
        for (time, words) in packets {
            list.extend([*time as u32, (*time >> 32) as u32, words.len() as u32]);
            list.extend(*words);
        }
        list
    }

    fn pointer(list: &mut [u32]) -> NonNull<MIDIEventList> {
        NonNull::new(list.as_mut_ptr().cast()).expect("a list")
    }

    /// A virtual keyboard, which every program on the Mac can see.
    struct Keyboard {
        endpoint: MIDIEndpointRef,
        id: MidiSourceId,
        name: String,
    }

    impl Keyboard {
        fn plug_in() -> Self {
            static NUMBER: AtomicU32 = AtomicU32::new(0);
            let number = NUMBER.fetch_add(1, Ordering::Relaxed);
            let name = format!("Echea test {} {number}", std::process::id());
            let client = reached(client());
            let mut endpoint = 0;
            // SAFETY: `endpoint` is a valid place for the result.
            let status = unsafe {
                MIDISourceCreateWithProtocol(
                    client,
                    &CFString::from_str(&name),
                    MIDIProtocolID::Protocol_1_0,
                    NonNull::from(&mut endpoint),
                )
            };
            assert_eq!(status, 0);
            // SAFETY: this is a constant.
            let unique_id = unsafe { kMIDIPropertyUniqueID };
            Self {
                endpoint,
                id: MidiSourceId(integer(endpoint, unique_id).expect("an id")),
                name,
            }
        }

        fn send(&self, packets: &[(u64, &[u32])]) {
            let mut list = packed(packets);
            // SAFETY: the list is laid out as CoreMIDI expects.
            let status = unsafe { MIDIReceivedEventList(self.endpoint, pointer(&mut list)) };
            assert_eq!(status, 0);
        }

        fn play(&self) {
            self.send(&[(HostClock::new().now(), &[NOTE])]);
        }

        fn connected(&self) -> MidiNews {
            MidiNews::Connected(MidiSource {
                id: self.id,
                name: self.name.clone(),
            })
        }
    }

    impl Drop for Keyboard {
        fn drop(&mut self) {
            // SAFETY: this has no requirements.
            unsafe { MIDIEndpointDispose(self.endpoint) };
        }
    }

    /// Starts an input that passes its events on.
    fn listen() -> (CoreMidiInput, Receiver<MidiEvent>) {
        let mut input = CoreMidiInput::new();
        let (sender, events) = channel();
        // Real receivers must not use a channel, because it allocates.
        let receive = move |event| {
            let _ = sender.send(event);
        };
        reached(input.start(Box::new(receive)));
        (input, events)
    }

    /// Waits for news about one keyboard, and ignores other programs' sources.
    fn news_about(
        input: &mut CoreMidiInput,
        id: MidiSourceId,
        patience: Duration,
    ) -> Option<MidiNews> {
        let deadline = Instant::now() + patience;
        while Instant::now() < deadline {
            match input.next_news() {
                Some(MidiNews::Connected(source)) if source.id == id => {
                    return Some(MidiNews::Connected(source));
                }
                Some(MidiNews::Disconnected(gone)) if gone == id => {
                    return Some(MidiNews::Disconnected(gone));
                }
                Some(_) => {}
                None => thread::sleep(Duration::from_millis(1)),
            }
        }
        None
    }

    /// The next event from one keyboard.
    fn event_from(
        events: &Receiver<MidiEvent>,
        id: MidiSourceId,
        patience: Duration,
    ) -> Option<MidiEvent> {
        let deadline = Instant::now() + patience;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let event = events.recv_timeout(left).ok()?;
            if event.source == id {
                return Some(event);
            }
        }
    }

    #[test]
    fn notes_arrive_from_a_source_that_was_already_there() {
        let _turn = one_at_a_time();
        let keyboard = Keyboard::plug_in();
        let (mut input, events) = listen();
        // `start` lists what is there before it returns, so nothing waits here.
        let news = std::iter::from_fn(|| input.next_news()).collect::<Vec<_>>();
        assert!(news.contains(&keyboard.connected()), "{news:?}");
        keyboard.play();
        let event = event_from(&events, keyboard.id, PATIENCE).expect("a note");
        assert_eq!(event.message, NOTE_ON);
    }

    #[test]
    fn notes_arrive_from_a_source_that_connects_later() {
        let _turn = one_at_a_time();
        let (mut input, events) = listen();
        let keyboard = Keyboard::plug_in();
        let news = news_about(&mut input, keyboard.id, PATIENCE);
        assert_eq!(news, Some(keyboard.connected()));
        keyboard.play();
        let event = event_from(&events, keyboard.id, PATIENCE).expect("a note");
        assert_eq!(event.message, NOTE_ON);
    }

    #[test]
    fn a_source_that_goes_is_reported_once_and_then_silent() {
        let _turn = one_at_a_time();
        let (staying, leaving) = (Keyboard::plug_in(), Keyboard::plug_in());
        let (mut input, events) = listen();
        let id = leaving.id;
        assert!(news_about(&mut input, id, PATIENCE).is_some());
        // It is playing as it goes.
        for _ in 0..50 {
            leaving.play();
        }
        drop(leaving);
        let news = news_about(&mut input, id, PATIENCE);
        assert_eq!(news, Some(MidiNews::Disconnected(id)));
        // Everything it sent arrived before the news did.
        while events.try_recv().is_ok() {}
        staying.play();
        assert!(event_from(&events, staying.id, PATIENCE).is_some());
        assert_eq!(event_from(&events, id, A_MOMENT), None);
        assert_eq!(news_about(&mut input, id, A_MOMENT), None);
    }

    #[test]
    fn a_source_marked_offline_is_gone_until_it_returns() {
        let _turn = one_at_a_time();
        let keyboard = Keyboard::plug_in();
        let (mut input, events) = listen();
        assert!(news_about(&mut input, keyboard.id, PATIENCE).is_some());
        set_offline(&keyboard, true);
        let news = news_about(&mut input, keyboard.id, PATIENCE);
        assert_eq!(news, Some(MidiNews::Disconnected(keyboard.id)));
        keyboard.play();
        assert_eq!(event_from(&events, keyboard.id, A_MOMENT), None);
        set_offline(&keyboard, false);
        let news = news_about(&mut input, keyboard.id, PATIENCE);
        assert_eq!(news, Some(keyboard.connected()));
        keyboard.play();
        assert!(event_from(&events, keyboard.id, PATIENCE).is_some());
    }

    /// Longer than macOS takes to announce a change, which can be a quarter of a second.
    const ANNOUNCED: Duration = Duration::from_millis(700);

    fn set_offline(keyboard: &Keyboard, offline: bool) {
        // SAFETY: the name is a constant.
        let status = unsafe {
            MIDIObjectSetIntegerProperty(keyboard.endpoint, kMIDIPropertyOffline, offline.into())
        };
        assert_eq!(status, 0);
    }

    #[test]
    fn a_quick_dropout_is_reported() {
        let _turn = one_at_a_time();
        let keyboard = Keyboard::plug_in();
        let (mut input, events) = listen();
        let id = keyboard.id;
        assert!(news_about(&mut input, id, PATIENCE).is_some());
        // Twice, because the first must leave nothing behind.
        for _ in 0..2 {
            {
                // The setup thread cannot look while this is held.
                let _inputs = lock(&INPUTS);
                set_offline(&keyboard, true);
                set_offline(&keyboard, false);
            }
            let news = news_about(&mut input, id, PATIENCE);
            assert_eq!(news, Some(MidiNews::Disconnected(id)));
            let news = news_about(&mut input, id, PATIENCE);
            assert_eq!(news, Some(keyboard.connected()));
            assert_eq!(news_about(&mut input, id, ANNOUNCED), None);
            keyboard.play();
            assert!(event_from(&events, id, PATIENCE).is_some());
            assert_eq!(event_from(&events, id, A_MOMENT), None, "it plays once");
        }
    }

    #[test]
    fn an_ordinary_dropout_is_reported_once() {
        let _turn = one_at_a_time();
        let keyboard = Keyboard::plug_in();
        let (mut input, _events) = listen();
        let id = keyboard.id;
        assert!(news_about(&mut input, id, PATIENCE).is_some());
        set_offline(&keyboard, true);
        let news = news_about(&mut input, id, PATIENCE);
        assert_eq!(news, Some(MidiNews::Disconnected(id)));
        set_offline(&keyboard, false);
        let news = news_about(&mut input, id, PATIENCE);
        assert_eq!(news, Some(keyboard.connected()));
        assert_eq!(news_about(&mut input, id, ANNOUNCED), None);
    }

    #[test]
    fn a_dropout_counts_once_however_it_is_announced() {
        /// Whether each look finds a dropout. A look is whether the source is offline,
        /// and how many announcements came since the last.
        fn looks(looks: &[(bool, usize)]) -> Vec<bool> {
            let mut seen = Seen::new(1, false);
            let looks = looks.iter();
            looks.map(|(now, count)| seen.look(*now, *count)).collect()
        }
        // Nothing happens, and then it drops out between two looks.
        assert_eq!(looks(&[(false, 0), (false, 2)]), [false, true]);
        // The second announcement comes later.
        assert_eq!(looks(&[(false, 1), (false, 1)]), [true, false]);
        // So does the next dropout, which is a new one.
        let twice = looks(&[(false, 1), (false, 3), (false, 0), (false, 2)]);
        assert_eq!(twice, [true, true, false, true]);
        // The list already shows that it went, and came back.
        assert_eq!(looks(&[(true, 1), (false, 1)]), [false, false]);
        // The same, but the list was ahead of the announcements.
        let ahead = looks(&[(true, 0), (true, 1), (false, 0), (false, 1)]);
        assert_eq!(ahead, [false; 4]);
        // It came back and dropped out again before the next look.
        assert_eq!(looks(&[(true, 1), (false, 3)]), [false, true]);
    }

    /// Notices whether it is in use, and where it was dropped.
    struct Witness {
        calls: Arc<AtomicU32>,
        running: Arc<AtomicBool>,
        dropped_on: Arc<Mutex<Option<ThreadId>>>,
    }

    impl Drop for Witness {
        fn drop(&mut self) {
            *lock(&self.dropped_on) = Some(thread::current().id());
        }
    }

    #[test]
    fn stopping_while_notes_arrive_drops_the_receiver_here() {
        let _turn = one_at_a_time();
        let keyboard = Keyboard::plug_in();
        /// Ends the player even if this test fails, or the scope would wait for
        /// it for ever.
        struct SetOnDrop<'a>(&'a AtomicBool);
        impl Drop for SetOnDrop<'_> {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Relaxed);
            }
        }
        let quit = AtomicBool::new(false);
        let (mut heard, mut interrupted) = (0, 0);
        thread::scope(|scope| {
            let _quit = SetOnDrop(&quit);
            scope.spawn(|| {
                while !quit.load(Ordering::Relaxed) {
                    keyboard.play();
                    thread::sleep(Duration::from_micros(50));
                }
            });
            let mut input = CoreMidiInput::new();
            for round in 0..100 {
                let calls = Arc::new(AtomicU32::new(0));
                let running = Arc::new(AtomicBool::new(false));
                let dropped_on = Arc::new(Mutex::new(None));
                let witness = Witness {
                    calls: Arc::clone(&calls),
                    running: Arc::clone(&running),
                    dropped_on: Arc::clone(&dropped_on),
                };
                let receive = move |_| {
                    witness.running.store(true, Ordering::SeqCst);
                    witness.calls.fetch_add(1, Ordering::Relaxed);
                    // Makes it likely that `stop` finds a callback running.
                    thread::sleep(Duration::from_micros(200));
                    witness.running.store(false, Ordering::SeqCst);
                };
                reached(input.start(Box::new(receive)));
                thread::sleep(Duration::from_micros(round * 50));
                interrupted += u32::from(running.load(Ordering::SeqCst));
                input.stop();
                assert!(!running.load(Ordering::SeqCst), "still running");
                let at_stop = calls.load(Ordering::Relaxed);
                assert_eq!(*lock(&dropped_on), Some(thread::current().id()));
                thread::sleep(Duration::from_micros(500));
                assert_eq!(calls.load(Ordering::Relaxed), at_stop);
                heard += at_stop;
            }
        });
        // Otherwise this tested nothing.
        assert!(heard > 0 && interrupted > 0, "{heard}, {interrupted}");
    }

    #[test]
    fn times_match_the_audio_clock() {
        let _turn = one_at_a_time();
        let keyboard = Keyboard::plug_in();
        let (_input, events) = listen();
        let clock = HostClock::new();
        let (first, second) = (clock.now() - 1_000, clock.now());
        keyboard.send(&[(first, &[NOTE]), (second, &[NOTE, NOTE])]);
        let times: Vec<u64> = (0..3)
            .map(|_| event_from(&events, keyboard.id, PATIENCE).expect("a note"))
            .map(|event| event.time_nanos)
            .collect();
        let (first, second) = (clock.to_nanos(first), clock.to_nanos(second));
        assert_eq!(times, [first, second, second]);
        assert!(times[2] <= clock.to_nanos(clock.now()));
    }

    #[test]
    fn a_receiver_that_panics_goes_silent() {
        let _turn = one_at_a_time();
        let keyboard = Keyboard::plug_in();
        let mut input = CoreMidiInput::new();
        let calls = Arc::new(AtomicU32::new(0));
        let id = keyboard.id;
        let counter = Arc::clone(&calls);
        let receive = move |event: MidiEvent| {
            if event.source == id {
                counter.fetch_add(1, Ordering::Relaxed);
                panic!("expected in this test");
            }
        };
        reached(input.start(Box::new(receive)));
        for _ in 0..5 {
            keyboard.play();
        }
        let deadline = Instant::now() + PATIENCE;
        while calls.load(Ordering::Relaxed) == 0 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(1));
        }
        // The other notes would arrive now.
        thread::sleep(A_MOMENT);
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        // Starting again listens again.
        let (sender, events) = channel();
        let receive = move |event| {
            let _ = sender.send(event);
        };
        reached(input.start(Box::new(receive)));
        keyboard.play();
        assert!(event_from(&events, id, PATIENCE).is_some());
    }

    /// Counts what one thread asks of the system's allocator, using the hook
    /// that Apple's own memory tools use. This sees Rust's calls and Apple's.
    mod heap {
        use std::ffi::c_void;
        use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};

        type Hook = unsafe extern "C" fn(u32, usize, usize, usize, usize, u32);

        unsafe extern "C" {
            /// Called for each allocation and free, if it is not null.
            static mut malloc_logger: Option<Hook>;
            fn pthread_self() -> *mut c_void;
        }

        static WATCHED: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());
        static CALLS: AtomicUsize = AtomicUsize::new(0);

        unsafe extern "C" fn hook(_: u32, _: usize, _: usize, _: usize, _: usize, _: u32) {
            // SAFETY: this has no requirements.
            if unsafe { pthread_self() } == WATCHED.load(Ordering::Relaxed) {
                CALLS.fetch_add(1, Ordering::Relaxed);
            }
        }

        /// Starts counting on this thread. Only one thread is counted at once.
        pub(super) fn watch() {
            CALLS.store(0, Ordering::Relaxed);
            // SAFETY: this has no requirements.
            WATCHED.store(unsafe { pthread_self() }, Ordering::Relaxed);
            // SAFETY: the system reads this pointer whole, and `hook` has the
            // type it expects, uses no memory and lives for ever.
            unsafe { (&raw mut malloc_logger).write_volatile(Some(hook)) };
        }

        /// Stops counting, and returns the number of calls since `watch`.
        pub(super) fn calls() -> usize {
            // SAFETY: as in `watch`.
            unsafe { (&raw mut malloc_logger).write_volatile(None) };
            CALLS.load(Ordering::Relaxed)
        }
    }

    #[test]
    fn the_heap_counter_works() {
        let _turn = one_at_a_time();
        heap::watch();
        drop(std::hint::black_box(Box::new([1_u8; 100])));
        assert_eq!(heap::calls(), 2);
    }

    #[test]
    fn a_whole_callback_uses_no_memory() {
        let _turn = one_at_a_time();
        let shared = Shared::new();
        let last_time = Arc::new(AtomicU64::new(0));
        let last = Arc::clone(&last_time);
        // SAFETY: there are no gates yet.
        unsafe {
            shared.install(Box::new(move |event| {
                last.store(event.time_nanos, Ordering::Relaxed);
            }))
        };
        let gate: &'static Gate = Box::leak(Box::new(Gate {
            source: MidiSourceId(1),
            open: AtomicBool::new(true),
        }));
        // An even number of words leaves the second packet's time misaligned.
        // This shows that it is read correctly. It cannot show that the code
        // asks for an unaligned read, because Mac processors allow either.
        let mut list = packed(&[(0, &[NOTE; 8]), (5, &[0x3000_0000, 0, NOTE])]);
        let second_time = list.as_ptr().wrapping_add(2 + 3 + 8).cast::<u64>();
        assert!(!second_time.is_aligned());
        heap::watch();
        // SAFETY: the list is laid out as CoreMIDI's are, and the gate lives
        // for ever.
        unsafe { shared.deliver(pointer(&mut list), ptr::from_ref(gate).cast_mut().cast()) };
        assert_eq!(heap::calls(), 0);
        assert_eq!(last_time.load(Ordering::Relaxed), shared.clock.to_nanos(5));
        assert_eq!(shared.passes.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn a_late_callback_from_a_closed_source_is_ignored() {
        let shared = Shared::new();
        let calls = Arc::new(AtomicU32::new(0));
        let counter = Arc::clone(&calls);
        // SAFETY: there are no gates yet.
        unsafe {
            shared.install(Box::new(move |_| {
                counter.fetch_add(1, Ordering::Relaxed);
            }));
        }
        let mut list = packed(&[(0, &[NOTE])]);
        for (open, expected) in [(true, 1), (false, 1)] {
            let gate: &'static Gate = Box::leak(Box::new(Gate {
                source: MidiSourceId(1),
                open: AtomicBool::new(open),
            }));
            // SAFETY: the list is laid out as CoreMIDI's are, and the gate
            // lives for ever.
            unsafe { shared.deliver(pointer(&mut list), ptr::from_ref(gate).cast_mut().cast()) };
            assert_eq!(calls.load(Ordering::Relaxed), expected);
        }
    }

    /// Today macOS also waits when a port is disposed of, which hides a missing
    /// wait of ours. Apple does not promise that, so this leaves CoreMIDI out.
    #[test]
    fn waiting_lasts_until_a_running_callback_leaves() {
        let shared = Shared::new();
        let (entered, inside) = channel();
        let running = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&running);
        // SAFETY: there are no gates yet.
        unsafe {
            shared.install(Box::new(move |_| {
                flag.store(true, Ordering::SeqCst);
                let _ = entered.send(());
                thread::sleep(Duration::from_millis(50));
                flag.store(false, Ordering::SeqCst);
            }));
        }
        let gate: &'static Gate = Box::leak(Box::new(Gate {
            source: MidiSourceId(1),
            open: AtomicBool::new(true),
        }));
        thread::scope(|scope| {
            scope.spawn(|| {
                let mut list = packed(&[(0, &[NOTE])]);
                let gate = ptr::from_ref(gate).cast_mut().cast();
                // SAFETY: the list is laid out as CoreMIDI's are, and the gate
                // lives for ever.
                unsafe { shared.deliver(pointer(&mut list), gate) };
            });
            inside.recv_timeout(PATIENCE).expect("a callback");
            gate.close();
            shared.wait_for_callback();
            assert!(!running.load(Ordering::SeqCst), "still running");
        });
    }

    #[test]
    fn notes_use_no_memory_on_the_midi_thread() {
        let _turn = one_at_a_time();
        let keyboard = Keyboard::plug_in();
        let mut input = CoreMidiInput::new();
        const NOTES: usize = 60;
        let (sender, result) = channel();
        let (id, mut seen) = (keyboard.id, 0);
        // Counts from the first note of a list to its last, so that what
        // CoreMIDI does between callbacks is left out.
        let receive = move |event: MidiEvent| {
            if event.source != id {
                return;
            }
            seen += 1;
            if seen == 1 {
                heap::watch();
            } else if seen == NOTES {
                let _ = sender.send(heap::calls());
            }
        };
        reached(input.start(Box::new(receive)));
        let now = HostClock::new().now();
        keyboard.send(&[(now, &[NOTE; NOTES / 2]), (now, &[NOTE; NOTES / 2])]);
        assert_eq!(result.recv_timeout(PATIENCE), Ok(0));
    }
}
