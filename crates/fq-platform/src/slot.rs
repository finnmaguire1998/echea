//! Hands something to an audio thread without locks.

use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicU8, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crate::audio::AudioError;

/// How long to wait for a last callback to finish. It should take one block.
const CALLBACK_TIMEOUT: Duration = Duration::from_secs(2);

/// A place for what an audio thread uses in each block.
///
/// Whoever moves `state` from `READY` to `BUSY` has sole use of the value. The audio
/// thread tries once and goes without if it fails. Other threads wait, which takes at most
/// one callback.
pub(crate) struct Slot<T> {
    pub(crate) state: AtomicU8,
    value: UnsafeCell<Option<T>>,
}

/// There is no value, and the audio thread must not look.
pub(crate) const EMPTY: u8 = 0;
const READY: u8 = 1;
const BUSY: u8 = 2;

// SAFETY: `state` gives one thread at a time access to `value`, whose contents may move
// between threads because `T` is `Send`.
unsafe impl<T: Send> Sync for Slot<T> {}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
impl<T> Slot<T> {
    pub(crate) fn new() -> Self {
        Self {
            state: AtomicU8::new(EMPTY),
            value: UnsafeCell::new(None),
        }
    }

    /// Runs `action` with the value unless it is missing or in use.
    /// Real-time safe if `action` is, and it must not panic.
    pub(crate) fn try_with(&self, action: impl FnOnce(&mut T)) -> bool {
        // Acquire pairs with the Release stores below, so this thread sees
        // everything the last user did to the value.
        let claim = self
            .state
            .compare_exchange(READY, BUSY, Ordering::Acquire, Ordering::Relaxed);
        if claim.is_err() {
            return false;
        }
        // SAFETY: this thread moved `state` to BUSY, so no other thread uses
        // the value until the store below.
        if let Some(value) = unsafe { &mut *self.value.get() } {
            action(value);
        }
        self.state.store(READY, Ordering::Release);
        true
    }

    /// Puts a value in. Only the thread that owns the stream calls this.
    /// It fails if `remove` gave up on a callback that never finished.
    pub(crate) fn install(&self, value: T) -> Result<(), AudioError> {
        // Acquire pairs with the Release in `remove`.
        if self.state.load(Ordering::Acquire) != EMPTY {
            return Err(AudioError::System {
                operation: "stop the last stream",
                status: -1,
            });
        }
        // SAFETY: the audio thread does not touch an EMPTY slot, and only the
        // owner of the stream fills or empties it.
        unsafe { *self.value.get() = Some(value) };
        // Release publishes the value written above.
        self.state.store(READY, Ordering::Release);
        Ok(())
    }

    /// Takes the value out and drops it, waiting for a callback in progress.
    pub(crate) fn remove(&self) {
        let deadline = Instant::now() + CALLBACK_TIMEOUT;
        loop {
            match self
                .state
                .compare_exchange(READY, BUSY, Ordering::Acquire, Ordering::Relaxed)
            {
                Ok(_) => break,
                Err(EMPTY) => return,
                // Rather leave the value in place, unfreed, than free it
                // while a stuck callback is using it.
                Err(_) if Instant::now() > deadline => return,
                Err(_) => thread::sleep(Duration::from_micros(100)),
            }
        }
        // SAFETY: this thread moved `state` to BUSY, as in `try_with`.
        let value = unsafe { (*self.value.get()).take() };
        self.state.store(EMPTY, Ordering::Release);
        drop(value);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    #[test]
    fn a_value_is_used_until_it_is_removed() {
        let alive = Arc::new(());
        let slot = Slot::new();
        assert!(!slot.try_with(|_| unreachable!()));
        assert_eq!(slot.install((1, Arc::clone(&alive))), Ok(()));
        assert!(slot.install((2, Arc::clone(&alive))).is_err());
        assert!(slot.try_with(|value| value.0 += 1));
        assert!(slot.try_with(|value| assert_eq!(value.0, 2)));
        slot.remove();
        assert_eq!(Arc::strong_count(&alive), 1);
        assert!(!slot.try_with(|_| unreachable!()));
        slot.remove();
        assert_eq!(slot.install((3, alive)), Ok(()));
    }

    #[test]
    fn removing_waits_for_whoever_uses_it() {
        let slot = Arc::new(Slot::new());
        slot.install(0).unwrap();
        let (started, wait) = std::sync::mpsc::channel();
        let user = Arc::clone(&slot);
        let thread = thread::spawn(move || {
            user.try_with(|value| {
                started.send(()).unwrap();
                thread::sleep(Duration::from_millis(50));
                *value = 1;
            })
        });
        wait.recv().unwrap();
        // While it is in use, nobody else gets it.
        assert!(!slot.try_with(|_| unreachable!()));
        slot.remove();
        assert!(thread.join().unwrap());
        assert_eq!(slot.state.load(Ordering::Relaxed), EMPTY);
    }
}
