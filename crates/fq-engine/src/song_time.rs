//! Tells the effects of a track what time it is in the song, and which notes start.
//!
//! Only a track's player knows this. It is the first node of its track, so it writes the
//! time at the start of each block, and the effects that run after it read the same time.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

use crate::device::{DeviceEvent, TimedEvent, Transport};

/// The time before a player has written any.
const START: Transport = Transport {
    playing: false,
    bpm: 120.0,
    position: 0.0,
};

/// What time it is in each part of the current block. A track's player writes it, and the
/// effects after that player read it.
pub struct SongTime {
    // Relaxed is enough for all of these: the graph makes sure that a node runs after the
    // ones it reads from, and that it sees what they wrote.
    /// How many of the parts are in use.
    count: AtomicUsize,
    parts: [Part; Self::MOST_PARTS],
    /// How many notes start in this block, up to [`Self::MOST_NOTES`].
    notes: AtomicUsize,
    /// Each is where it starts in the block, then its pitch in the lowest 8 bits.
    starts: [AtomicU64; Self::MOST_NOTES],
    /// How much of the block the player has rendered.
    rendered: AtomicUsize,
}

struct Part {
    /// Where it begins in the block.
    frame: AtomicUsize,
    playing: AtomicBool,
    /// These are the bits of an `f64`.
    bpm: AtomicU64,
    position: AtomicU64,
}

impl Part {
    fn new() -> Self {
        Self {
            frame: AtomicUsize::new(0),
            playing: AtomicBool::new(START.playing),
            bpm: AtomicU64::new(START.bpm.to_bits()),
            position: AtomicU64::new(START.position.to_bits()),
        }
    }
}

impl SongTime {
    /// A block that crosses the end of the loop or of the song has two parts. More than this
    /// never happens in practice. If it did, the last part would last until the end of the
    /// block.
    pub const MOST_PARTS: usize = 8;

    /// The most notes of one block that the effects hear of. With more, the last one that
    /// they hear is still the last one that started.
    pub const MOST_NOTES: usize = 16;

    /// Stopped, at the beginning.
    pub fn new() -> Self {
        Self {
            count: AtomicUsize::new(1),
            parts: std::array::from_fn(|_| Part::new()),
            notes: AtomicUsize::new(0),
            starts: std::array::from_fn(|_| AtomicU64::new(0)),
            rendered: AtomicUsize::new(0),
        }
    }

    /// Forgets the notes of the last block. Real-time safe.
    pub(crate) fn start_notes(&self) {
        // Relaxed: see `SongTime`.
        self.notes.store(0, Ordering::Relaxed);
        self.rendered.store(0, Ordering::Relaxed);
    }

    /// Takes the notes that start in the next `frames` samples of the block, from what the
    /// instrument is given. Real-time safe.
    pub(crate) fn add_notes(&self, events: &[TimedEvent], frames: usize) {
        // Relaxed: see `SongTime`. This also applies to everything below.
        let before = self.rendered.load(Ordering::Relaxed);
        self.rendered.store(before + frames, Ordering::Relaxed);
        for TimedEvent { frame, event } in events {
            let DeviceEvent::NoteOn {
                pitch, velocity, ..
            } = event
            else {
                continue;
            };
            if *velocity == 0 {
                continue;
            }
            let count = self.notes.load(Ordering::Relaxed);
            let place = count.min(Self::MOST_NOTES - 1);
            if let Some(start) = self.starts.get(place) {
                let frame = (before + frame) as u64;
                start.store(frame << 8 | u64::from(*pitch), Ordering::Relaxed);
                self.notes.store(place + 1, Ordering::Relaxed);
            }
        }
    }

    /// Where each note starts in the block, and its pitch, in order. Real-time safe.
    pub(crate) fn notes(&self) -> impl Iterator<Item = (usize, u8)> + '_ {
        // Relaxed: see `SongTime`.
        let count = self.notes.load(Ordering::Relaxed);
        self.starts.iter().take(count).map(|start| {
            let start = start.load(Ordering::Relaxed);
            ((start >> 8) as usize, start as u8)
        })
    }

    /// Starts a new block, with its first part. Real-time safe.
    pub(crate) fn begin(&self, transport: Transport) {
        // Relaxed: see `SongTime`.
        self.count.store(0, Ordering::Relaxed);
        self.add(0, transport);
    }

    /// Adds a part that begins at this place in the block, after the others. Real-time safe.
    pub(crate) fn add(&self, frame: usize, transport: Transport) {
        // Relaxed: see `SongTime`. This also applies to everything below.
        let count = self.count.load(Ordering::Relaxed);
        let Some(part) = self.parts.get(count) else {
            return;
        };
        part.frame.store(frame, Ordering::Relaxed);
        part.playing.store(transport.playing, Ordering::Relaxed);
        let (bpm, position) = (transport.bpm.to_bits(), transport.position.to_bits());
        part.bpm.store(bpm, Ordering::Relaxed);
        part.position.store(position, Ordering::Relaxed);
        self.count.store(count + 1, Ordering::Relaxed);
    }

    /// Where each part begins in the block, and the time there. Real-time safe.
    pub(crate) fn parts(&self) -> impl Iterator<Item = (usize, Transport)> + '_ {
        // Relaxed: see `SongTime`.
        let count = self.count.load(Ordering::Relaxed);
        self.parts.iter().take(count).map(|part| {
            let transport = Transport {
                playing: part.playing.load(Ordering::Relaxed),
                bpm: f64::from_bits(part.bpm.load(Ordering::Relaxed)),
                position: f64::from_bits(part.position.load(Ordering::Relaxed)),
            };
            (part.frame.load(Ordering::Relaxed), transport)
        })
    }
}

impl Default for SongTime {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex, mpsc};
    use std::thread;

    use super::*;
    use crate::device::{
        Device, DeviceDescriptor, DeviceKind, NoteKey, ProcessConfig, ProcessContext, Tail,
    };
    use crate::effect::{EffectNode, EffectState};
    use crate::engine::Engine;
    use crate::engine::tests::heap_calls;
    use crate::plan::{GraphSpec, NodeId, compile};
    use crate::player::{Pattern, PatternNote, Player, Sounding};
    use crate::workers::WorkerHandle;

    const RATE: f64 = 48_000.0;

    #[test]
    fn each_block_replaces_the_last_and_too_many_parts_are_left_out() {
        let time = SongTime::new();
        assert_eq!(time.parts().collect::<Vec<_>>(), [(0, START)]);
        let at = |position| Transport {
            playing: true,
            bpm: 97.3,
            position,
        };
        let calls = heap_calls(|| {
            time.begin(at(1.0));
            for frame in 1..20 {
                time.add(frame, at(frame as f64));
            }
        });
        assert_eq!(calls, 0);
        let parts: Vec<_> = time.parts().collect();
        assert_eq!(parts.len(), SongTime::MOST_PARTS);
        assert_eq!(parts[0], (0, at(1.0)));
        assert_eq!(parts[7], (7, at(7.0)));
        time.begin(at(2.0));
        assert_eq!(time.parts().collect::<Vec<_>>(), [(0, at(2.0))]);
    }

    /// Writes down the time of every sample. It uses the heap to do so.
    struct Recorder(Arc<Mutex<Vec<Transport>>>);

    impl Device for Recorder {
        fn descriptor(&self) -> Arc<DeviceDescriptor> {
            Arc::new(DeviceDescriptor {
                id: "test".into(),
                name: "Recorder".into(),
                kind: DeviceKind::Effect,
                parameters: Vec::new(),
            })
        }

        fn prepare(&mut self, _: &ProcessConfig) {}

        fn process(&mut self, context: ProcessContext<'_>) {
            let start = context.transport;
            let frames = context.output.left.len();
            context.output.both(|output| output.fill(0.0));
            let quarters = |frame: usize| match start.playing {
                true => frame as f64 * start.bpm / 60.0 / RATE,
                false => 0.0,
            };
            self.0
                .lock()
                .unwrap()
                .extend((0..frames).map(|frame| Transport {
                    position: start.position + quarters(frame),
                    ..start
                }));
        }

        fn reset(&mut self) {}

        fn latency_samples(&self) -> u32 {
            0
        }

        fn tail(&self) -> Tail {
            Tail::Samples(0)
        }
    }

    #[test]
    fn a_block_keeps_the_notes_that_start_in_it_and_the_last_of_too_many() {
        let time = SongTime::new();
        let on = |frame, pitch, velocity| TimedEvent {
            frame,
            event: DeviceEvent::NoteOn {
                key: NoteKey(1),
                pitch,
                velocity,
            },
        };
        let calls = heap_calls(|| {
            time.start_notes();
            time.add_notes(&[on(3, 60, 100), on(4, 61, 0)], 10);
            time.add_notes(&[on(2, 62, 1)], 10);
        });
        assert_eq!(calls, 0);
        assert!(time.notes().eq([(3, 60), (12, 62)]));
        for pitch in 0..40 {
            time.add_notes(&[on(0, pitch, 100)], 0);
        }
        assert_eq!(time.notes().count(), SongTime::MOST_NOTES);
        assert_eq!(time.notes().last(), Some((20, 39)));
        time.start_notes();
        assert_eq!(time.notes().count(), 0);
    }

    /// Writes down where each note that it hears of starts.
    struct Follower(Arc<Mutex<Vec<(usize, u8)>>>, usize, bool);

    impl Device for Follower {
        fn descriptor(&self) -> Arc<DeviceDescriptor> {
            Recorder(Arc::default()).descriptor()
        }

        fn prepare(&mut self, _: &ProcessConfig) {}

        fn process(&mut self, context: ProcessContext<'_>) {
            let frames = context.output.left.len();
            context.output.both(|output| output.fill(0.0));
            for event in context.events {
                if let DeviceEvent::NoteOn { pitch, .. } = event.event {
                    let mut log = self.0.lock().unwrap();
                    log.push((self.1 + event.frame, pitch));
                }
            }
            self.1 += frames;
        }

        fn reset(&mut self) {}

        fn latency_samples(&self) -> u32 {
            0
        }

        fn tail(&self) -> Tail {
            Tail::Samples(0)
        }

        fn follows_notes(&self) -> bool {
            self.2
        }
    }

    #[test]
    fn an_effect_that_follows_notes_hears_each_one_on_its_sample() {
        let notes = [(0, 60), (500, 64), (900, 67)].map(|(start, pitch)| PatternNote {
            start,
            length: 100,
            pitch,
            velocity: 100,
        });
        for (block, follows) in [(1, true), (64, true), (1_000, true), (64, false)] {
            let (mut engine, mut controller) = Engine::new(block);
            let log = Arc::new(Mutex::new(Vec::new()));
            let silent = Box::new(Follower(Arc::default(), 0, false));
            let (player, mut controls) = Player::new(RATE, block, silent);
            let device = Box::new(Follower(Arc::clone(&log), 0, follows));
            let time = player.song_time();
            let effect = EffectNode::new(RATE, block, device, time, EffectState::On).0;
            let spec = GraphSpec {
                nodes: vec![(NodeId(0), vec![]), (NodeId(1), vec![NodeId(0)])],
                output: NodeId(1),
            };
            let nodes = vec![
                (NodeId(0), Box::new(player) as Box<_>),
                (NodeId(1), Box::new(effect) as Box<_>),
            ];
            controller
                .submit(compile(&spec, block).unwrap(), nodes)
                .unwrap();
            let pattern = Pattern::new(&notes, 2_000, None, 1.0, 2_500).unwrap();
            controls.set_pattern(pattern).unwrap();
            controls.play_from(0, Sounding::default()).unwrap();
            let (mut left, mut right) = (vec![0.0; 2_000], vec![0.0; 2_000]);
            engine.render(&mut left, &mut right);
            let heard = std::mem::take(&mut *log.lock().unwrap());
            if follows {
                assert_eq!(heard, [(0, 60), (500, 64), (900, 67)], "{block}");
            } else {
                assert_eq!(heard, []);
            }
        }
    }

    #[test]
    fn effects_are_told_the_same_time_as_the_instrument() {
        // It lasts 1,000.4 samples, so that it never ends with a block.
        let song = |repeat, samples_per_tick| {
            Pattern::new(&[], 10_004, repeat, samples_per_tick, 2_500).unwrap()
        };
        let pattern = |samples_per_tick| song(Some(0..10_004), samples_per_tick);
        // Miri is slow, so it leaves out blocks of one sample. They need 16,500 blocks for the
        // same sound, and `scripts/check.sh` still plays them.
        let blocks: &[usize] = if cfg!(miri) {
            &[64, 256, 1_000]
        } else {
            &[1, 64, 256, 1_000]
        };
        for (block, workers) in blocks.iter().flat_map(|b| [(*b, 0), (*b, 3)]) {
            let (sender, handles) = mpsc::channel();
            for _ in 0..workers {
                let sender = sender.clone();
                // It stops when the engine is dropped.
                thread::spawn(move || {
                    let (handle, mut worker) = WorkerHandle::for_this_thread();
                    sender.send(handle).unwrap();
                    worker.run();
                });
            }
            let handles = handles.iter().take(workers).collect();
            let (mut engine, mut controller) = Engine::with_workers(block, handles);
            let logs: [Arc<Mutex<Vec<_>>>; 3] = Default::default();
            let recorder = |log: usize| Box::new(Recorder(Arc::clone(&logs[log])));
            let (player, mut controls) = Player::new(RATE, block, recorder(0));
            let effect = |log, state| {
                let node = EffectNode::new(RATE, block, recorder(log), player.song_time(), state).0;
                (NodeId(log as u32), Box::new(node) as Box<_>)
            };
            // Heard or not, it needs the time.
            let effects = [effect(1, EffectState::On), effect(2, EffectState::Aside)];
            let spec = GraphSpec {
                nodes: vec![
                    (NodeId(0), vec![]),
                    (NodeId(1), vec![NodeId(0)]),
                    (NodeId(2), vec![NodeId(1)]),
                ],
                output: NodeId(2),
            };
            let mut nodes = vec![(NodeId(0), Box::new(player) as Box<_>)];
            nodes.extend(effects);
            let plan = compile(&spec, block).unwrap();
            controller.submit(plan, nodes).unwrap();
            let (mut left, mut right) = (vec![0.0; 3_300], vec![0.0; 3_300]);
            let mut play = || engine.render(&mut left, &mut right);
            play();
            controls.set_pattern(pattern(0.1)).unwrap();
            controls.play_from(0, Sounding::default()).unwrap();
            play();
            controls.set_pattern(pattern(0.173)).unwrap();
            play();
            controls.stop().unwrap();
            play();
            controls.play_from(0, Sounding::default()).unwrap();
            play();
            // A loop that starts later, and then the end of the song.
            controls.set_pattern(song(Some(3_000..8_120), 0.1)).unwrap();
            play();
            controls.set_pattern(song(None, 0.1)).unwrap();
            play();
            // From here, both the loop and the song end exactly with a block.
            controls.set_pattern(song(Some(2_560..5_120), 0.1)).unwrap();
            controls.play_from(0, Sounding::default()).unwrap();
            play();
            let even = Pattern::new(&[], 10_240, None, 0.1, 2_500);
            controls.set_pattern(even.unwrap()).unwrap();
            controls.play_from(0, Sounding::default()).unwrap();
            play();
            assert_eq!(controls.position(), None);
            let [instrument, effects @ ..] =
                logs.map(|log| std::mem::take(&mut *log.lock().unwrap()));
            assert_eq!(instrument.len(), 9 * 3_300);
            let mut loops = 0;
            for effect in effects {
                assert_eq!(effect.len(), instrument.len());
                for (i, (told, right)) in effect.iter().zip(&instrument).enumerate() {
                    assert_eq!((told.playing, told.bpm), (right.playing, right.bpm));
                    let apart = (told.position - right.position).abs();
                    assert!(
                        apart < 1e-9,
                        "sample {i} of blocks of {block}: {told:?} {right:?}"
                    );
                }
                loops += (effect.windows(2))
                    .filter(|two| two[1].position < two[0].position)
                    .count();
            }
            // The test means nothing if the loop never starts again.
            assert!(loops > 10, "{loops}");
        }
    }
}
