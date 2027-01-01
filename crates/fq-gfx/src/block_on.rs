//! Waits for a future on the current thread.
//!
//! GPU setup is the only asynchronous work in the app, so this avoids
//! depending on an async runtime.

use std::{
    future::Future,
    pin::pin,
    sync::Arc,
    task::{Context, Poll, Wake},
    thread::{self, Thread},
};

struct Unpark(Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
}

pub fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let waker = Arc::new(Unpark(thread::current())).into();
    let mut context = Context::from_waker(&waker);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => return output,
            Poll::Pending => thread::park(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, time::Duration};

    #[test]
    fn returns_a_ready_value() {
        assert_eq!(block_on(async { 7 }), 7);
    }

    #[test]
    fn wakes_when_another_thread_finishes_the_work() {
        let (tx, rx) = mpsc::channel();
        let mut started = false;
        let future = std::future::poll_fn(move |cx| {
            if !started {
                started = true;
                let (waker, tx) = (cx.waker().clone(), tx.clone());
                thread::spawn(move || {
                    thread::sleep(Duration::from_millis(10));
                    tx.send(42).unwrap();
                    waker.wake();
                });
            }
            rx.try_recv().map_or(Poll::Pending, Poll::Ready)
        });
        assert_eq!(block_on(future), 42);
    }
}
