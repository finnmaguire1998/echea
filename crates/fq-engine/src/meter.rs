//! How loud a sound is, for the screen to show.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// The highest level on each side, where 1 is full level. It can be higher.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Peak {
    pub left: f32,
    pub right: f32,
}

impl Peak {
    /// The higher of the two on each side.
    pub fn max(self, other: Self) -> Self {
        Self {
            left: self.left.max(other.left),
            right: self.right.max(other.right),
        }
    }

    /// The highest level in these samples. Ignores those that are not a number. Real-time safe.
    pub(crate) fn of(left: &[f32], right: &[f32]) -> Self {
        Self {
            left: highest(left),
            right: highest(right),
        }
    }
}

/// Compares the bits as whole numbers, because processors can do that for many samples at
/// once. For numbers that are not negative, both have the same order.
fn highest(samples: &[f32]) -> f32 {
    let bits = samples.iter().map(|sample| {
        let size = sample.abs();
        if size.is_nan() { 0 } else { size.to_bits() }
    });
    f32::from_bits(bits.fold(0, u32::max))
}

/// Holds the highest level until someone takes it. One thread notes, another takes.
#[derive(Default)]
pub(crate) struct Meter {
    /// The bits of an `f32`, which is never below 0.
    left: AtomicU32,
    right: AtomicU32,
}

impl Meter {
    /// Real-time safe.
    pub(crate) fn note(&self, peak: Peak) {
        for (side, level) in [(&self.left, peak.left), (&self.right, peak.right)] {
            // The bits of a number that is negative or not a number would beat every level.
            if level > 0.0 {
                // Relaxed: this value stands alone.
                side.fetch_max(level.to_bits(), Ordering::Relaxed);
            }
        }
    }

    /// The highest since the last call, and starts again from 0.
    pub(crate) fn take(&self) -> Peak {
        // Relaxed: each value stands alone.
        let take = |side: &AtomicU32| f32::from_bits(side.swap(0, Ordering::Relaxed));
        Peak {
            left: take(&self.left),
            right: take(&self.right),
        }
    }
}

/// A [`Meter`] on a sound that only costs anything while someone watches it.
#[derive(Default)]
pub(crate) struct Tap {
    watched: AtomicBool,
    meter: Meter,
}

impl Tap {
    /// Notes the highest level in these samples, if anyone watches. Real-time safe.
    pub(crate) fn note(&self, left: &[f32], right: &[f32]) {
        // Relaxed: this value stands alone.
        if self.watched.load(Ordering::Relaxed) {
            self.meter.note(Peak::of(left, right));
        }
    }

    /// Starts or stops watching. What was heard before is forgotten.
    pub(crate) fn watch(&self, on: bool) {
        // Relaxed: this value stands alone.
        if self.watched.swap(on, Ordering::Relaxed) != on {
            self.meter.take();
        }
    }

    pub(crate) fn take(&self) -> Peak {
        self.meter.take()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::thread;

    use super::*;
    use crate::channel::{Channel, MainOutput};
    use crate::engine::Engine;
    use crate::engine::tests::heap_calls;
    use crate::plan::{GraphSpec, Node, NodeId, Stereo, StereoMut, compile};
    use crate::workers::{Returned, WorkerHandle};

    const RATE: f64 = 48_000.0;

    #[test]
    fn a_tap_notes_only_while_it_is_watched() {
        let tap = Tap::default();
        tap.note(&[0.5], &[0.5]);
        assert_eq!(tap.take(), Peak::default());
        tap.watch(true);
        assert_eq!(heap_calls(|| tap.note(&[0.5], &[-0.25])), 0);
        let heard = Peak {
            left: 0.5,
            right: 0.25,
        };
        assert_eq!(tap.take(), heard);
        // Watching again does not forget, but stopping does.
        tap.note(&[0.5], &[0.5]);
        tap.watch(true);
        assert_eq!(tap.take().left, 0.5);
        tap.note(&[0.5], &[0.5]);
        tap.watch(false);
        tap.note(&[0.5], &[0.5]);
        assert_eq!(tap.take(), Peak::default());
    }

    #[test]
    fn the_highest_level_waits_until_it_is_taken() {
        let meter = Meter::default();
        for left in [0.1, 1.5, 0.2, f32::NAN] {
            meter.note(Peak { left, right: 0.0 });
        }
        assert_eq!(
            meter.take(),
            Peak {
                left: 1.5,
                right: 0.0
            }
        );
        assert_eq!(meter.take(), Peak::default());
        // The bits of these are higher than those of any level.
        for odd in [-0.0, -2.0, -f32::NAN] {
            meter.note(Peak {
                left: 0.5,
                right: odd,
            });
            let peak = meter.take();
            assert_eq!((peak.left, peak.right.to_bits()), (0.5, 0), "{odd}");
        }
    }

    #[test]
    fn the_highest_sample_counts_however_it_points() {
        let nan = f32::NAN;
        let peak = Peak::of(&[0.25, -0.75, nan, -nan, 0.5], &[-0.0, 1.5, -1.0]);
        let expected = Peak {
            left: 0.75,
            right: 1.5,
        };
        assert_eq!(peak, expected);
        assert_eq!(Peak::of(&[nan], &[]), Peak::default());
        let infinite = Peak::of(&[f32::NEG_INFINITY], &[f32::MAX]);
        assert_eq!((infinite.left, infinite.right), (f32::INFINITY, f32::MAX));
    }

    #[test]
    fn no_level_is_lost_or_made_up_between_two_threads() {
        // Fewer under Miri, which is very slow.
        let count = if cfg!(miri) { 200 } else { 1_000_000 };
        let meter = Meter::default();
        let mut taken = Vec::new();
        thread::scope(|scope| {
            let noting = scope.spawn(|| {
                for level in 1..=count {
                    // Whole numbers up to here are exact.
                    let left = level as f32;
                    meter.note(Peak { left, right: -left });
                    meter.note(Peak {
                        left: 0.5,
                        right: left,
                    });
                }
            });
            while !noting.is_finished() {
                taken.push(meter.take());
            }
        });
        taken.push(meter.take());
        for side in [|peak: &Peak| peak.left, |peak: &Peak| peak.right] {
            let levels: Vec<_> = taken.iter().map(side).collect();
            assert!(levels.contains(&(count as f32)), "the last level was lost");
            let noted = |level: f32| level == 0.5 || level.fract() == 0.0;
            assert!(levels.iter().all(|level| noted(*level)));
            assert!(levels.iter().all(|level| *level <= count as f32));
            // Every whole level is taken at most once, and in order.
            let mut whole = levels.into_iter().filter(|level| *level >= 1.0);
            let mut last = 0.0;
            assert!(whole.all(|level| std::mem::replace(&mut last, level) < level));
        }
    }

    /// Plays silence, except for one loud sample on one side.
    struct Spike {
        at: usize,
        on_left: bool,
        played: usize,
    }

    impl Node for Spike {
        fn process(&mut self, _: &[Stereo<'_>], output: StereoMut<'_>) {
            let StereoMut { left, right } = output;
            left.fill(0.0);
            right.fill(0.0);
            let side = if self.on_left { left } else { right };
            if let Some(sample) = (self.at.checked_sub(self.played)).and_then(|at| side.get_mut(at))
            {
                *sample = -0.625;
            }
            self.played += side.len();
        }
    }

    #[test]
    fn one_loud_sample_is_found_anywhere_with_any_number_of_workers() {
        // Every channel has its sample somewhere else, so that none can read another's.
        const TRACKS: usize = if cfg!(miri) { 2 } else { 8 };
        let blocks: &[usize] = if cfg!(miri) {
            &[64]
        } else {
            &[1, 64, 256, 1_000]
        };
        for &block in blocks {
            for count in [0, 3] {
                let (sender, handles) = mpsc::channel();
                let threads: Vec<_> = (0..count)
                    .map(|_| {
                        let sender = sender.clone();
                        thread::spawn(move || {
                            let (handle, mut worker) = WorkerHandle::for_this_thread();
                            sender.send(handle).unwrap();
                            worker.run()
                        })
                    })
                    .collect();
                let handles = handles.iter().take(count).collect();
                let (mut engine, mut control) = Engine::with_workers(block, handles);
                let main = NodeId(1_000);
                let (main_node, main_controls) = MainOutput::new(RATE, 1.0);
                let mut nodes = Vec::new();
                let mut added: Vec<(NodeId, Box<dyn Node>)> = vec![(main, Box::new(main_node))];
                let mut tracks = Vec::new();
                for track in 0..TRACKS {
                    // The first and last sample of a block, and some between.
                    let at = block + track * (block - 1) / (TRACKS - 1);
                    let on_left = track % 2 == 0;
                    let (channel, controls) = Channel::new(RATE, 1.0, 0.0);
                    let [source, id] = [0, 1].map(|i| NodeId((track * 2 + i) as u32));
                    nodes.extend([(source, vec![]), (id, vec![source])]);
                    let spike = Spike {
                        at,
                        on_left,
                        played: 0,
                    };
                    added.push((source, Box::new(spike)));
                    added.push((id, Box::new(channel)));
                    tracks.push((id, on_left, controls));
                }
                nodes.push((main, tracks.iter().map(|(id, ..)| *id).collect()));
                let spec = GraphSpec {
                    nodes,
                    output: main,
                };
                let plan = compile(&spec, block).unwrap();
                control.submit(plan, added).unwrap();
                let (mut left, mut right) = (vec![9.0; block], vec![9.0; block]);
                let mut render = || {
                    let calls = heap_calls(|| engine.render(&mut left, &mut right));
                    assert_eq!(calls, 0);
                };
                render();
                for (_, _, controls) in &tracks {
                    assert_eq!(controls.take_peak(), Peak::default());
                }
                assert_eq!(main_controls.take_peak(), Peak::default());
                // The loud block is not the last, because the screen may be late.
                (0..4).for_each(|_| render());
                for (id, on_left, controls) in &tracks {
                    let (left, right) = if *on_left { (0.625, 0.0) } else { (0.0, 0.625) };
                    let what = format!("{id:?}, blocks of {block}, {count} workers");
                    assert_eq!(controls.take_peak(), Peak { left, right }, "{what}");
                    assert_eq!(controls.take_peak(), Peak::default(), "{what}");
                }
                // In a block of one sample, they all come at once.
                let peak = main_controls.take_peak();
                assert!(peak.left >= 0.625 && peak.right >= 0.625);
                drop(engine);
                for thread in threads {
                    assert_eq!(thread.join().unwrap(), Returned::EngineDropped);
                }
            }
        }
    }
}
