//! The threads that share the work of a large song with the audio thread.
//!
//! Each engine gets threads of its own, which end when it is dropped. They only work while
//! they are in the [`AudioGroup`] of the device that plays, because only then do they have
//! the audio thread's priority. The audio thread may wait for a worker, so one without that
//! priority could hold up the sound. Until they have it, and if they never get it, the
//! audio thread does their share.

use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};

use fq_engine::workers::{Recall, Returned, Worker, WorkerHandle};
use fq_platform::audio_group::{AudioGroup, most_helpers};

/// A thread, and how to call it back.
type Hired = (JoinHandle<()>, Recall);

/// Starts the threads. Clones start the same number for the same device. Not for the audio
/// thread.
#[derive(Clone)]
pub struct Crew {
    group: AudioGroup,
    size: usize,
    threads: Arc<Mutex<Vec<Hired>>>,
}

impl Crew {
    /// As many as this computer has fast cores to spare.
    pub fn new(group: &AudioGroup) -> Self {
        Self::of(most_helpers(), group)
    }

    fn of(size: usize, group: &AudioGroup) -> Self {
        let threads = Arc::new(Mutex::new(Vec::<Hired>::new()));
        let told = Arc::clone(&threads);
        // They come back to join the new device, or to leave the old one.
        group.on_change(move || {
            let threads = lock(&told);
            threads.iter().for_each(|(_, recall)| recall.recall());
        });
        Self {
            group: group.clone(),
            size,
            threads,
        }
    }

    /// Starts the threads for one engine, and returns their places in it. There are fewer
    /// if the system refuses to start some.
    pub fn hire(&self) -> Vec<WorkerHandle> {
        let mut threads = lock(&self.threads);
        threads.retain(|(thread, _)| !thread.is_finished());
        let hired = (0..self.size).map_while(|_| {
            let (sender, place) = channel();
            let group = self.group.clone();
            let thread = thread::Builder::new()
                .name("fq-audio-worker".into())
                .spawn(move || {
                    let (handle, worker) = WorkerHandle::for_this_thread();
                    // Nobody waits only if the app is closing. Then `work` ends at once.
                    let _ = sender.send((handle, worker.recall()));
                    work(worker, &group);
                })
                .ok()?;
            let (handle, recall) = place.recv().ok()?;
            threads.push((thread, recall));
            Some(handle)
        });
        hired.collect()
    }

    /// How many threads have not ended.
    #[cfg(test)]
    pub fn running(&self) -> usize {
        let threads = lock(&self.threads);
        threads
            .iter()
            .filter(|(thread, _)| !thread.is_finished())
            .count()
    }
}

/// Helps the engine while this thread can be in the group, until the engine is dropped.
fn work(mut worker: Worker, group: &AudioGroup) {
    loop {
        // A device that changes after this recalls the worker, so none is missed.
        let returned = match group.join() {
            Some(_member) => worker.run(),
            None => worker.wait(),
        };
        // It has left the group by now, as it must before it joins another.
        if returned == Returned::EngineDropped {
            return;
        }
    }
}

/// Whoever panicked left nothing half done.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use fq_engine::engine::{Controller, Engine};
    use fq_engine::plan::{GraphSpec, Node, NodeId, Stereo, StereoMut, compile};
    use fq_platform::audio::StreamConfig;

    use super::*;

    const CONFIG: StreamConfig = StreamConfig {
        sample_rate: 48_000,
        buffer_frames: 64,
    };

    /// Plays 1 if another thread was in one of these at the same time.
    struct Meets(Arc<AtomicUsize>, Duration);
    impl Node for Meets {
        fn process(&mut self, _: &[Stereo<'_>], output: StereoMut<'_>) {
            self.0.fetch_add(1, Ordering::AcqRel);
            let start = Instant::now();
            while self.0.load(Ordering::Acquire) < 2 && start.elapsed() < self.1 {
                thread::yield_now();
            }
            let met = self.0.load(Ordering::Acquire) >= 2;
            output.left.fill(f32::from(met));
            output.right.fill(0.0);
        }
    }

    /// Whether a worker takes one of two nodes within this time. If not, the first waits in
    /// vain.
    fn has_help(engine: &mut Engine, control: &mut Controller, patience: Duration) -> bool {
        // They have new numbers each time, because the last plan's nodes would stay.
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let first = NEXT.fetch_add(3, Ordering::Relaxed) as u32;
        let [a, b, output] = [0, 1, 2].map(|i| NodeId(first + i));
        let inside = Arc::new(AtomicUsize::new(0));
        let meets = || Box::new(Meets(inside.clone(), patience)) as Box<dyn Node>;
        let graph = GraphSpec {
            nodes: vec![(a, vec![]), (b, vec![]), (output, vec![a, b])],
            output,
        };
        struct Least;
        impl Node for Least {
            fn process(&mut self, inputs: &[Stereo<'_>], output: StereoMut<'_>) {
                let least = inputs.iter().map(|input| input.left[0]).fold(1.0, f32::min);
                output.left.fill(least);
                output.right.fill(least);
            }
        }
        let added = vec![(a, meets()), (b, meets()), (output, Box::new(Least) as _)];
        assert!(control.submit(compile(&graph, 64).unwrap(), added).is_ok());
        let (mut left, mut right) = ([0.0; 64], [0.0; 64]);
        engine.render(&mut left, &mut right);
        control.collect_garbage();
        left[0] == 1.0
    }

    const SOON: Duration = Duration::from_millis(50);
    const PATIENT: Duration = Duration::from_secs(60);

    fn wait_for_the_end(crew: &Crew) {
        let start = Instant::now();
        while crew.running() > 0 {
            assert!(start.elapsed() < PATIENT, "a worker never stopped");
            thread::yield_now();
        }
    }

    #[test]
    fn they_help_only_while_a_device_plays() {
        let group = AudioGroup::default();
        let crew = Crew::of(2, &group);
        let (mut engine, mut control) = Engine::with_workers(64, crew.hire());
        assert!(!has_help(&mut engine, &mut control, SOON));
        for _ in 0..3 {
            // Another device.
            group.open(CONFIG);
            assert!(has_help(&mut engine, &mut control, PATIENT));
        }
        group.close();
        // They may still be on their way out for a moment.
        let start = Instant::now();
        while has_help(&mut engine, &mut control, SOON) {
            assert!(start.elapsed() < PATIENT, "they never left");
        }
        group.open(CONFIG);
        assert!(has_help(&mut engine, &mut control, PATIENT));
        drop(engine);
        wait_for_the_end(&crew);
    }

    #[test]
    fn each_engine_has_its_own_and_they_end_with_it() {
        let group = AudioGroup::default();
        let crew = Crew::of(2, &group);
        group.open(CONFIG);
        for _ in 0..3 {
            // The control thread makes another if the device wants another sample rate.
            let (engine, _control) = Engine::with_workers(64, crew.hire());
            drop(engine);
            let (mut engine, mut control) = Engine::with_workers(64, crew.hire());
            assert!(has_help(&mut engine, &mut control, PATIENT));
            drop(engine);
            wait_for_the_end(&crew);
        }
        // Those that have ended are forgotten when more are needed.
        drop(crew.hire());
        assert_eq!(lock(&crew.threads).len(), 2);
        wait_for_the_end(&crew);
    }

    #[test]
    fn a_song_plays_without_any() {
        let crew = Crew::of(0, &AudioGroup::default());
        let workers = crew.hire();
        assert!(workers.is_empty());
        let (mut engine, mut control) = Engine::with_workers(64, workers);
        struct Plays;
        impl Node for Plays {
            fn process(&mut self, _: &[Stereo<'_>], output: StereoMut<'_>) {
                output.left.fill(1.0);
                output.right.fill(1.0);
            }
        }
        let graph = GraphSpec {
            nodes: vec![(NodeId(0), vec![])],
            output: NodeId(0),
        };
        let added = vec![(NodeId(0), Box::new(Plays) as Box<dyn Node>)];
        assert!(control.submit(compile(&graph, 64).unwrap(), added).is_ok());
        let (mut left, mut right) = ([0.0; 64], [0.0; 64]);
        engine.render(&mut left, &mut right);
        assert_eq!((left, right), ([1.0; 64], [1.0; 64]));
    }
}
