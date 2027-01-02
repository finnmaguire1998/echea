//! A queue of live notes that lasts longer than any one player.
//!
//! MIDI notes arrive on a thread that never stops, but a new
//! [`Player`](crate::player::Player) is made each time the sound device opens. So the
//! MIDI thread keeps the [`LiveSender`] for ever, and the [`LiveKeeper`] lends the other
//! end to each player in turn. It comes back by itself when that player is dropped, or
//! after [`stop_listening`](crate::player::PlayerControls::stop_listening).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::player::{LiveAction, LiveNote};
use crate::spsc::{Consumer, Producer, channel};

/// How many notes can wait. A player never reads more than this in one block.
pub(crate) const LIVE_QUEUE: usize = 256;

/// A queue of live notes that outlasts any one player. Holds 256 notes.
pub fn live_queue() -> (LiveSender, LiveKeeper) {
    queue_counting(Starts::default())
}

/// As [`live_queue`], this many times over. They count their starts together, so that
/// [`LiveKeeper::starts`] of any one of them tells of a note in any of them.
pub fn live_queues(count: usize) -> (Vec<LiveSender>, Vec<LiveKeeper>) {
    let starts = Starts::default();
    (0..count).map(|_| queue_counting(starts.clone())).unzip()
}

fn queue_counting(starts: Starts) -> (LiveSender, LiveKeeper) {
    let (notes, receiving) = channel(LIVE_QUEUE);
    let lost_an_end = Arc::new(AtomicBool::new(false));
    let sender = LiveSender {
        starts: starts.clone(),
        notes,
        lost_an_end: Arc::clone(&lost_an_end),
    };
    let keeper = LiveKeeper {
        starts,
        home: Arc::new(Mutex::new(Some(receiving))),
        lost_an_end,
    };
    (sender, keeper)
}

/// Counts the notes that have started in a queue, for a
/// [conductor](crate::conductor::ConductorControls::start_on_note) that waits for one.
#[derive(Clone, Debug, Default)]
pub struct Starts(Arc<AtomicU64>);

impl Starts {
    /// Call this once the note is where its player will find it.
    pub(crate) fn add(&self) {
        // Release: whoever sees this also sees the note.
        self.0.fetch_add(1, Ordering::Release);
    }

    pub(crate) fn count(&self) -> u64 {
        // Acquire pairs with the release in `add`.
        self.0.load(Ordering::Acquire)
    }
}

/// For the thread that notes arrive on.
pub struct LiveSender {
    starts: Starts,
    notes: Producer<LiveNote>,
    lost_an_end: Arc<AtomicBool>,
}

impl LiveSender {
    /// Limits pitch and velocity as
    /// [`play_live`](crate::player::PlayerControls::play_live) does. If the queue is full,
    /// the note is lost. If it was an `End`, or put a key, the pedal or a wheel back to rest,
    /// [`LiveKeeper::lost_an_end`] says so. Real-time safe.
    pub fn send(&mut self, note: LiveNote) {
        let ends = match note.action {
            LiveAction::Start { .. } => false,
            LiveAction::End => true,
            LiveAction::Press(pressure) => pressure == 0,
            LiveAction::Move(movement) => movement.is_rest(),
        };
        let starts = matches!(note.action, LiveAction::Start { .. });
        let sent = self.notes.push(note.limited()).is_ok();
        if sent && starts {
            self.starts.add();
        }
        if !sent && ends {
            // Release: whoever sees this also sees everything that did fit, among it
            // the start of what must end.
            self.lost_an_end.store(true, Ordering::Release);
        }
    }
}

/// For the thread that makes players.
pub struct LiveKeeper {
    starts: Starts,
    home: Home,
    lost_an_end: Arc<AtomicBool>,
}

/// Where the receiving half waits while no player has it.
type Home = Arc<Mutex<Option<Consumer<LiveNote>>>>;

impl LiveKeeper {
    /// How many notes have started in this queue.
    pub fn starts(&self) -> Starts {
        self.starts.clone()
    }

    /// The receiving half, or `None` while a player still has it.
    pub fn lend(&mut self) -> Option<LiveReceiver> {
        Some(LiveReceiver {
            notes: Some(lock(&self.home).take()?),
            home: Arc::clone(&self.home),
        })
    }

    /// Whether no player has the queue, so that [`lend`](Self::lend) would work.
    pub fn has_queue(&self) -> bool {
        lock(&self.home).is_some()
    }

    /// Throws away what arrived while no player had the queue. Returns whether any note
    /// started.
    pub fn discard(&mut self) -> bool {
        let mut home = lock(&self.home);
        let Some(notes) = &mut *home else {
            return false;
        };
        let mut started = false;
        // The limit is for a sender that never pauses.
        for _ in 0..LIVE_QUEUE {
            let Some(note) = notes.pop() else { break };
            started |= matches!(note.action, LiveAction::Start { .. });
        }
        started
    }

    /// Whether an `End`, or a movement back to rest, was lost since the last call.
    pub fn lost_an_end(&mut self) -> bool {
        // Acquire pairs with the release in `send`.
        self.lost_an_end.swap(false, Ordering::Acquire)
    }
}

/// Goes back to its [`LiveKeeper`] when dropped. **Never drop this on the audio thread.**
pub struct LiveReceiver {
    /// Always present until this is dropped.
    notes: Option<Consumer<LiveNote>>,
    home: Home,
}

impl LiveReceiver {
    /// Takes the oldest note. Real-time safe.
    pub(crate) fn pop(&mut self) -> Option<LiveNote> {
        self.notes.as_mut()?.pop()
    }
}

impl Drop for LiveReceiver {
    fn drop(&mut self) {
        *lock(&self.home) = self.notes.take();
    }
}

/// Nothing here can leave the value half changed, so a panic elsewhere does not matter.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::{LiveKey, Movement};

    fn start(key: u64) -> LiveNote {
        LiveNote {
            key: LiveKey(key),
            time_nanos: key,
            action: LiveAction::Start {
                pitch: 60,
                velocity: 100,
            },
        }
    }

    fn end(key: u64) -> LiveNote {
        LiveNote {
            action: LiveAction::End,
            ..start(key)
        }
    }

    #[test]
    fn notes_arrive_in_order() {
        let count = if cfg!(miri) { 300 } else { 100_000 };
        let (mut sender, mut keeper) = live_queue();
        let mut receiver = keeper.lend().unwrap();
        let (go, wait) = std::sync::mpsc::sync_channel(LIVE_QUEUE - 2);
        let midi = std::thread::spawn(move || {
            for key in 0..count {
                // Waits while the queue may be full.
                go.send(()).unwrap();
                sender.send(start(key));
            }
        });
        for key in 0..count {
            let note = loop {
                match receiver.pop() {
                    Some(note) => break note,
                    None => std::thread::yield_now(),
                }
            };
            assert_eq!(note, start(key));
            wait.recv().unwrap();
        }
        midi.join().unwrap();
        assert_eq!(receiver.pop(), None);
        assert!(!keeper.lost_an_end());
    }

    #[test]
    fn pitch_and_velocity_are_limited() {
        let (mut sender, mut keeper) = live_queue();
        for (sent, heard) in [
            ((200, 0), (127, 1)),
            ((0, 255), (0, 127)),
            ((64, 9), (64, 9)),
        ] {
            let action = |(pitch, velocity)| LiveAction::Start { pitch, velocity };
            sender.send(LiveNote {
                action: action(sent),
                ..start(1)
            });
            let got = keeper.lend().unwrap().pop().unwrap();
            assert_eq!(got.action, action(heard));
        }
    }

    #[test]
    fn the_receiver_comes_back_when_its_player_is_dropped() {
        let (mut sender, mut keeper) = live_queue();
        for key in 0..2 {
            let mut receiver = keeper.lend().expect("it is back");
            assert!(keeper.lend().is_none());
            sender.send(start(key));
            // Only its player may read it.
            assert!(!keeper.discard());
            assert_eq!(receiver.pop(), Some(start(key)));
            // Nor does it matter which thread drops the player.
            std::thread::spawn(move || drop(receiver)).join().unwrap();
        }
        assert!(keeper.lend().is_some());
    }

    #[test]
    fn whoever_is_dropped_last_frees_the_queue() {
        let (mut sender, mut keeper) = live_queue();
        let receiver = keeper.lend().unwrap();
        sender.send(start(1));
        drop(keeper);
        drop(receiver);
        sender.send(start(2));
    }

    #[test]
    fn a_full_queue_only_reports_a_lost_end() {
        let (mut sender, mut keeper) = live_queue();
        for key in 0..LIVE_QUEUE as u64 {
            sender.send(end(key));
        }
        assert!(!keeper.lost_an_end(), "they all fit");
        sender.send(start(1_000));
        assert!(!keeper.lost_an_end(), "nobody misses a start");
        sender.send(end(1_000));
        assert!(keeper.lost_an_end());
        assert!(!keeper.lost_an_end(), "it was reported");
        let mut receiver = keeper.lend().unwrap();
        let keys = std::iter::from_fn(|| receiver.pop()).map(|note| note.key.0);
        assert!(keys.eq(0..LIVE_QUEUE as u64));
    }

    #[test]
    fn a_full_queue_reports_a_lost_movement_back_to_rest() {
        let (mut sender, mut keeper) = live_queue();
        for key in 0..LIVE_QUEUE as u64 {
            sender.send(end(key));
        }
        let mut lost = |movement| {
            sender.send(LiveNote {
                action: LiveAction::Move(movement),
                ..start(1)
            });
            keeper.lost_an_end()
        };
        for away in [
            Movement::Pedal(true),
            Movement::Bend(-1),
            Movement::Wheel(1),
        ] {
            assert!(!lost(away), "{away:?}");
        }
        for rest in [
            Movement::Pedal(false),
            Movement::Bend(0),
            Movement::Wheel(0),
        ] {
            assert!(lost(rest), "{rest:?}");
        }
    }

    #[test]
    fn discarding_says_whether_a_note_started() {
        let (mut sender, mut keeper) = live_queue();
        assert!(!keeper.discard());
        sender.send(end(1));
        assert!(!keeper.discard());
        sender.send(start(2));
        sender.send(end(2));
        assert!(keeper.discard());
        assert!(!keeper.discard());
        assert_eq!(keeper.lend().unwrap().pop(), None);
    }
}
