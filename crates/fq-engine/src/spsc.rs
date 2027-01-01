//! A lock-free queue that passes values from one thread to another.
//!
//! Neither side ever waits: a full queue hands the value back, and an empty one
//! returns `None`. Only [`channel`] allocates.
//!
//! **The audio thread must never drop its half of a queue.** Whichever half is
//! dropped last frees the buffer and drops any unread values, and freeing memory
//! can block. The audio thread must also not drop a value it receives if that
//! value owns memory. It should send the value back to be freed elsewhere.

use std::cell::UnsafeCell;
use std::mem::MaybeUninit;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Creates a queue that holds up to `capacity` values.
///
/// A queue with a capacity of 0 is valid but holds nothing, so every `push`
/// returns its value and every `pop` returns `None`.
///
/// # Panics
///
/// Panics if the buffer is too large to describe. If the system cannot provide
/// the memory, the allocation fails and that ends the whole program. Call this
/// away from the audio thread.
pub fn channel<T: Send>(capacity: usize) -> (Producer<T>, Consumer<T>) {
    let slot_count = capacity
        .checked_add(1)
        .expect("queue capacity is too large");
    let shared = Arc::new(Shared {
        slots: (0..slot_count)
            .map(|_| UnsafeCell::new(MaybeUninit::uninit()))
            .collect(),
        read: CacheLine(AtomicUsize::new(0)),
        write: CacheLine(AtomicUsize::new(0)),
    });
    (
        Producer {
            shared: Arc::clone(&shared),
        },
        Consumer { shared },
    )
}

/// The sending half. The audio thread must not drop it: see the [module](self)
/// documentation.
pub struct Producer<T> {
    shared: Arc<Shared<T>>,
}

/// The receiving half. The audio thread must not drop it: see the
/// [module](self) documentation.
pub struct Consumer<T> {
    shared: Arc<Shared<T>>,
}

/// The slots from `read` up to `write`, wrapping round the end, hold values. The
/// rest are uninitialised. One slot always stays empty, so that a full queue
/// looks different from an empty one.
///
/// Only the consumer changes `read`, and only the producer changes `write`. Both
/// start at 0 and only take values from `after`, so they are always valid indices
/// into `slots`. Indexing with them never panics.
struct Shared<T> {
    slots: Box<[UnsafeCell<MaybeUninit<T>>]>,
    read: CacheLine<AtomicUsize>,
    write: CacheLine<AtomicUsize>,
}

/// Keeps a value away from its neighbours in memory. Processors share memory in
/// blocks called cache lines, so two threads that write to the same line slow
/// each other down. Apple processors use 128 bytes, and most others use 64.
#[repr(align(128))]
pub(crate) struct CacheLine<T>(pub(crate) T);

// SAFETY: sharing a queue only moves values between threads, which `T: Send`
// allows, and never gives two threads a reference to the same value. There is
// one producer and one consumer, and their methods take `&mut self`. The
// producer only touches empty slots and the consumer only touches full ones. A
// slot changes hands through a release store and an acquire load of an index,
// so one side's access always finishes before the other's begins.
unsafe impl<T: Send> Sync for Shared<T> {}

impl<T> Shared<T> {
    /// The slot after `index`, wrapping round the end.
    fn after(&self, index: usize) -> usize {
        // Cannot overflow, because `index` is less than the number of slots.
        let next = index + 1;
        if next == self.slots.len() { 0 } else { next }
    }
}

impl<T: Send> Producer<T> {
    /// Adds a value to the queue, or returns it if the queue is full.
    ///
    /// The audio thread must keep a returned value and try again later, such as
    /// on the next block. Dropping it could free memory, which can block.
    pub fn push(&mut self, value: T) -> Result<(), T> {
        let shared = &*self.shared;
        // Relaxed is enough because only this half changes `write`.
        let write = shared.write.0.load(Ordering::Relaxed);
        let next = shared.after(write);
        // Acquire pairs with the release in `pop`, so the consumer has finished
        // with any slot that this shows as empty.
        if next == shared.read.0.load(Ordering::Acquire) {
            return Err(value);
        }
        // SAFETY: the slot at `write` is empty, so the consumer does not touch it
        // until the store below. This is the only producer, and `&mut self`
        // rules out another `push` at the same time.
        unsafe { (*shared.slots[write].get()).write(value) };
        // Release makes the value visible to the consumer along with the index.
        shared.write.0.store(next, Ordering::Release);
        Ok(())
    }

    /// Whether this many more values fit now. Only this half adds any, so they still fit
    /// later.
    pub fn has_room(&self, count: usize) -> bool {
        let slots = self.shared.slots.len();
        // Relaxed: these only say how many slots are empty. `push` checks again.
        let write = self.shared.write.0.load(Ordering::Relaxed);
        let read = self.shared.read.0.load(Ordering::Relaxed);
        let used = if write >= read {
            write - read
        } else {
            slots - read + write
        };
        // One slot always stays empty.
        count < slots - used
    }
}

impl<T: Send> Consumer<T> {
    /// Takes the oldest value, or returns `None` if the queue is empty.
    pub fn pop(&mut self) -> Option<T> {
        let shared = &*self.shared;
        // Relaxed is enough because only this half changes `read`.
        let read = shared.read.0.load(Ordering::Relaxed);
        // Acquire pairs with the release in `push`, so the value is visible.
        if read == shared.write.0.load(Ordering::Acquire) {
            return None;
        }
        // SAFETY: the slot at `read` holds a value that the producer has finished
        // writing, and the producer does not touch it until the store below.
        // That store also marks it as empty, so the value is read only once.
        let value = unsafe { (*shared.slots[read].get()).assume_init_read() };
        // Release tells the producer that this slot is free to reuse.
        shared.read.0.store(shared.after(read), Ordering::Release);
        Some(value)
    }
}

impl<T> Shared<T> {
    /// Drops the values that were never read.
    fn drop_unread(&mut self) {
        let write = *self.write.0.get_mut();
        loop {
            let read = *self.read.0.get_mut();
            if read == write {
                return;
            }
            // Move on first. If dropping this value panics, the next call then
            // starts at the value after it.
            *self.read.0.get_mut() = self.after(read);
            // SAFETY: slots from `read` up to `write` hold values, and `&mut self`
            // means neither half is using them. `read` has already moved past this
            // slot, so its value is dropped only once.
            unsafe { self.slots[read].get_mut().assume_init_drop() };
        }
    }
}

impl<T> Drop for Shared<T> {
    fn drop(&mut self) {
        /// Drops whatever is left, even while a panic is unwinding.
        struct DropRest<'a, T>(&'a mut Shared<T>);
        impl<T> Drop for DropRest<'_, T> {
            fn drop(&mut self) {
                self.0.drop_unread();
            }
        }
        // If a value panics here, `rest` is still dropped and finishes the job.
        // A second panic ends the program, as it does for a `Vec`.
        let rest = DropRest(self);
        rest.0.drop_unread();
    }
}

#[cfg(test)]
mod tests {
    use std::mem::offset_of;
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::Arc;

    use super::*;

    #[test]
    fn full_queue_returns_the_value() {
        let (mut tx, _rx) = channel(1);
        assert_eq!(tx.push(1), Ok(()));
        assert_eq!(tx.push(2), Err(2));
    }

    #[test]
    fn empty_queue_returns_none() {
        let (mut tx, mut rx) = channel(1);
        assert_eq!(rx.pop(), None);
        tx.push(1).unwrap();
        assert_eq!(rx.pop(), Some(1));
        assert_eq!(rx.pop(), None);
    }

    #[test]
    fn keeps_order_across_threads() {
        // Miri runs far more slowly than compiled code.
        let count: u32 = if cfg!(miri) { 1_000 } else { 1_000_000 };
        let (mut tx, mut rx) = channel(64);
        let writer = std::thread::spawn(move || {
            for i in 0..count {
                while tx.push(i).is_err() {
                    std::hint::spin_loop();
                }
            }
        });
        let mut next = 0;
        while next < count {
            if let Some(v) = rx.pop() {
                assert_eq!(v, next);
                next += 1;
            } else {
                std::hint::spin_loop();
            }
        }
        writer.join().unwrap();
    }

    #[test]
    fn drops_unread_values_once() {
        let item = Arc::new(());
        let (mut tx, rx) = channel(4);
        tx.push(item.clone()).unwrap();
        drop((tx, rx));
        assert_eq!(Arc::strong_count(&item), 1);
    }

    #[test]
    fn drops_unread_values_that_wrap_round_the_end() {
        let item = Arc::new(());
        // Every starting offset, so the unread values cross the end in some.
        for offset in 0..8 {
            let (mut tx, mut rx) = channel(3);
            for _ in 0..offset {
                tx.push(item.clone()).unwrap();
                drop(rx.pop().unwrap());
            }
            for _ in 0..3 {
                tx.push(item.clone()).unwrap();
            }
            assert_eq!(Arc::strong_count(&item), 4);
            drop((tx, rx));
            assert_eq!(Arc::strong_count(&item), 1);
        }
    }

    #[test]
    fn wraps_round_the_end_many_times() {
        let (mut tx, mut rx) = channel(3);
        for round in 0..100 {
            // Values that own memory let Miri catch a stale or repeated read.
            for i in 0..3 {
                assert_eq!(tx.push(Box::new(round * 3 + i)), Ok(()));
            }
            assert_eq!(tx.push(Box::new(-1)), Err(Box::new(-1)));
            for i in 0..3 {
                assert_eq!(rx.pop(), Some(Box::new(round * 3 + i)));
            }
            assert_eq!(rx.pop(), None);
        }
    }

    #[test]
    fn zero_capacity_queue_is_always_full_and_empty() {
        let (mut tx, mut rx) = channel(0);
        assert_eq!(tx.push(1), Err(1));
        assert_eq!(rx.pop(), None);
    }

    #[test]
    fn a_panicking_drop_does_not_leak_the_other_values() {
        struct Item {
            panics: bool,
            _count: Arc<()>,
        }
        impl Drop for Item {
            fn drop(&mut self) {
                assert!(!self.panics, "deliberate panic while dropping");
            }
        }
        let count = Arc::new(());
        let (mut tx, rx) = channel(4);
        for i in 0..4 {
            let item = Item {
                panics: i == 1,
                _count: count.clone(),
            };
            assert!(tx.push(item).is_ok());
        }
        let dropped = catch_unwind(AssertUnwindSafe(|| drop((tx, rx))));
        assert!(dropped.is_err());
        assert_eq!(Arc::strong_count(&count), 1);
    }

    #[test]
    fn positions_are_on_separate_cache_lines() {
        let read = offset_of!(Shared<u8>, read);
        let write = offset_of!(Shared<u8>, write);
        assert!(read.abs_diff(write) >= 128);
        assert_eq!(align_of::<Shared<u8>>() % 128, 0);
    }
}
