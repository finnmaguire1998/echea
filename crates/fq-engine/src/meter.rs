//! How loud a sound is, for the screen to show.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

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

/// Holds the highest number until someone takes it. One thread notes, another takes.
#[derive(Default)]
struct Highest {
    /// The bits of an `f32`, which is never below 0.
    bits: AtomicU32,
}

impl Highest {
    /// Real-time safe.
    fn note(&self, number: f32) {
        // The bits of a number that is negative or not a number would beat every other.
        if number > 0.0 {
            // Relaxed: this value stands alone.
            self.bits.fetch_max(number.to_bits(), Ordering::Relaxed);
        }
    }

    /// The highest since the last call, and starts again from 0.
    fn take(&self) -> f32 {
        // Relaxed: this value stands alone.
        f32::from_bits(self.bits.swap(0, Ordering::Relaxed))
    }
}

/// Holds the highest level until someone takes it. One thread notes, another takes.
#[derive(Default)]
pub(crate) struct Meter {
    left: Highest,
    right: Highest,
}

impl Meter {
    /// Real-time safe.
    pub(crate) fn note(&self, peak: Peak) {
        self.left.note(peak.left);
        self.right.note(peak.right);
    }

    /// The highest since the last call, and starts again from 0.
    pub(crate) fn take(&self) -> Peak {
        Peak {
            left: self.left.take(),
            right: self.right.take(),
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

/// What an effect heard and did since the last time it was asked.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reading {
    /// The highest level that set it off, where 1 is full level.
    pub level: f32,
    /// The furthest that it turned the sound down, in dB, from 0 up.
    pub down_db: f32,
    /// Every sample multiplied by itself, added up over both sides: of the sound that
    /// came in, and of the sound after Blend but before Level.
    pub energy_in: f64,
    pub energy_out: f64,
}

impl Reading {
    /// What two effects heard and did, as one.
    #[must_use]
    pub fn and(self, other: Self) -> Self {
        Self {
            level: self.level.max(other.level),
            down_db: self.down_db.max(other.down_db),
            energy_in: self.energy_in + other.energy_in,
            energy_out: self.energy_out + other.energy_out,
        }
    }
}

/// A short piece of a sound that an effect has started to play again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    /// How long before now the sound that it starts with was heard, in seconds.
    pub back: f32,
    /// How long it plays, in seconds.
    pub length: f32,
    /// How many octaves higher it plays. Below 0, it is lower.
    pub octave: i8,
    pub backwards: bool,
    /// From -1 for the left to 1 for the right.
    pub pan: f32,
}

impl Piece {
    /// How many parts of a second times are counted in.
    const PARTS: f32 = 10_000.0;
    /// How finely the place between the speakers is counted.
    const PAN: f32 = 100.0;

    /// As one number that is never 0. Limits what does not fit.
    fn pack(self) -> u64 {
        // `as` limits these to what fits, and makes 0 of what is not a number.
        let [b0, b1] = ((self.back * Self::PARTS) as u16).to_le_bytes();
        let [l0, l1] = ((self.length * Self::PARTS) as u16).to_le_bytes();
        let [pan] = ((self.pan * Self::PAN).round() as i8).to_le_bytes();
        let [octave] = self.octave.to_le_bytes();
        u64::from_le_bytes([b0, b1, l0, l1, pan, octave, self.backwards.into(), 1])
    }

    /// `None` for 0, which stands for no piece.
    fn unpack(packed: u64) -> Option<Self> {
        let [b0, b1, l0, l1, pan, octave, backwards, is_there] = packed.to_le_bytes();
        (is_there != 0).then(|| Self {
            back: f32::from(u16::from_le_bytes([b0, b1])) / Self::PARTS,
            length: f32::from(u16::from_le_bytes([l0, l1])) / Self::PARTS,
            octave: i8::from_le_bytes([octave]),
            backwards: backwards != 0,
            pan: f32::from(i8::from_le_bytes([pan])) / Self::PAN,
        })
    }
}

/// How many pieces are kept until someone takes them. The oldest are replaced first.
const PIECES: usize = 32;

/// Adds up numbers until someone takes the sum. One thread adds, another takes.
#[derive(Default)]
struct Total {
    /// The bits of an `f64`. Only the thread that adds changes it, so nothing is lost.
    sum: AtomicU64,
    /// The sum when it was last taken. Only the thread that takes uses it.
    taken: AtomicU64,
}

impl Total {
    /// The most that one call adds. It is far more than any real block has: 1,000 samples on
    /// each side that are all 47 dB above full level. After a bigger number, such as from a
    /// damaged file, the sum would be too coarse for ordinary ones.
    const MOST: f64 = 1e8;

    /// Real-time safe.
    fn add(&self, number: f64) {
        // One that is not a number would stay in the sum for ever. Infinity is no sound.
        if number > 0.0 && number.is_finite() {
            // Relaxed: only this thread changes it, and it stands alone.
            let sum = f64::from_bits(self.sum.load(Ordering::Relaxed)) + number.min(Self::MOST);
            self.sum.store(sum.to_bits(), Ordering::Relaxed);
        }
    }

    /// What was added since the last call.
    fn take(&self) -> f64 {
        // Relaxed: the sum stands alone, and only this thread uses the other.
        let sum = self.sum.load(Ordering::Relaxed);
        let taken = self.taken.swap(sum, Ordering::Relaxed);
        f64::from_bits(sum) - f64::from_bits(taken)
    }
}

/// Where an effect reports what it does to the sound. It only costs anything while someone
/// watches. The device and its [`EffectControls`](crate::effect::EffectControls) share one:
/// the audio thread notes, and one other thread watches and takes.
#[derive(Default)]
pub struct Readings {
    watched: AtomicBool,
    level: Highest,
    down_db: Highest,
    energy_in: Total,
    energy_out: Total,
    /// Each is a [`Piece`] as one number, or 0.
    pieces: [AtomicU64; PIECES],
    /// Where the next piece goes. Only the thread that notes uses it.
    next_piece: AtomicUsize,
}

impl Readings {
    /// Whether anyone wants to know. Real-time safe.
    pub fn is_watched(&self) -> bool {
        // Relaxed: this value stands alone.
        self.watched.load(Ordering::Relaxed)
    }

    /// Adds what the effect did, if anyone watches. Call it once for each call to
    /// [`process`](crate::device::Device::process). Real-time safe.
    pub fn note(&self, reading: Reading) {
        if self.is_watched() {
            self.level.note(reading.level);
            self.down_db.note(reading.down_db);
            self.energy_in.add(reading.energy_in);
            self.energy_out.add(reading.energy_out);
        }
    }

    /// Adds a piece that starts now, if anyone watches. Real-time safe.
    pub fn note_piece(&self, piece: Piece) {
        if self.is_watched() {
            // Relaxed: only this thread uses it, and each piece stands alone.
            let next = self.next_piece.load(Ordering::Relaxed) % PIECES;
            self.next_piece.store(next + 1, Ordering::Relaxed);
            if let Some(place) = self.pieces.get(next) {
                place.store(piece.pack(), Ordering::Relaxed);
            }
        }
    }

    /// The pieces that started since the last call, in no particular order. Not for the audio
    /// thread.
    pub fn take_pieces(&self) -> Vec<Piece> {
        // Relaxed: each piece stands alone.
        let pieces = self.pieces.iter();
        let pieces = pieces.map(|piece| piece.swap(0, Ordering::Relaxed));
        pieces.filter_map(Piece::unpack).collect()
    }

    /// Starts or stops watching. What was noted before is forgotten.
    pub fn watch(&self, on: bool) {
        // Relaxed: this value stands alone.
        if self.watched.swap(on, Ordering::Relaxed) != on {
            self.take();
            self.take_pieces();
        }
    }

    /// Everything since the last call, and starts again from 0.
    pub fn take(&self) -> Reading {
        Reading {
            level: self.level.take(),
            down_db: self.down_db.take(),
            energy_in: self.energy_in.take(),
            energy_out: self.energy_out.take(),
        }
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

    fn reading(level: f32, down_db: f32, energy_in: f64, energy_out: f64) -> Reading {
        Reading {
            level,
            down_db,
            energy_in,
            energy_out,
        }
    }

    #[test]
    fn readings_keep_the_highest_and_add_up_the_energies() {
        let readings = Readings::default();
        readings.watch(true);
        let calls = heap_calls(|| {
            assert!(readings.is_watched());
            readings.note(reading(0.5, 3.0, 1.0, 0.25));
            readings.note(reading(0.25, 6.0, 2.0, 0.5));
        });
        assert_eq!(calls, 0);
        assert_eq!(readings.take(), reading(0.5, 6.0, 3.0, 0.75));
        assert_eq!(readings.take(), Reading::default());
        // What was taken before does not come back.
        for _ in 0..1_000 {
            readings.note(reading(0.1, 0.5, 0.25, 0.125));
        }
        assert_eq!(readings.take(), reading(0.1, 0.5, 250.0, 125.0));
        // None of these is a level or an energy.
        for odd in [f32::NAN, -f32::NAN, -1.0, -0.0] {
            readings.note(reading(odd, odd, odd.into(), odd.into()));
        }
        readings.note(reading(0.0, 0.0, f64::INFINITY, f64::INFINITY));
        assert_eq!(readings.take(), Reading::default());
        readings.note(reading(1.0, 1.0, 1.0, 1.0));
        assert_eq!(readings.take(), reading(1.0, 1.0, 1.0, 1.0));
    }

    #[test]
    fn a_damaged_sound_does_not_spoil_the_readings_after_it() {
        let readings = Readings::default();
        readings.watch(true);
        for huge in [1e40, 1e80, f64::MAX] {
            readings.note(reading(1.0, 1.0, huge, huge));
            assert!(readings.take().energy_in > 1e6);
            // A quiet block, at about -60 dB.
            readings.note(reading(0.001, 0.0, 0.000_5, 0.000_25));
            let after = readings.take();
            let off = |found: f64, noted: f64| (found / noted - 1.0).abs();
            assert!(off(after.energy_in, 0.000_5) < 0.001, "{after:?}");
            assert!(off(after.energy_out, 0.000_25) < 0.001, "{after:?}");
        }
    }

    #[test]
    fn pieces_come_back_as_they_were_and_only_once() {
        let piece = |i: usize| Piece {
            back: i as f32 / 20.0,
            length: 0.18,
            octave: i as i8 % 3 - 1,
            backwards: i % 2 == 1,
            pan: i as f32 / 40.0 - 0.5,
        };
        let is_near = |a: &Piece, b: Piece| {
            (a.back - b.back).abs() < 2e-4
                && (a.length - b.length).abs() < 2e-4
                && (a.pan - b.pan).abs() < 0.01
                && (a.octave, a.backwards) == (b.octave, b.backwards)
        };
        let readings = Readings::default();
        readings.note_piece(piece(1));
        assert!(readings.take_pieces().is_empty(), "nobody watches");
        readings.watch(true);
        // Enough to go round, and the first ones are replaced.
        (0..PIECES + 5).for_each(|i| readings.note_piece(piece(i)));
        let taken = readings.take_pieces();
        assert_eq!(taken.len(), PIECES);
        for i in 5..PIECES + 5 {
            assert!(taken.iter().any(|it| is_near(it, piece(i))), "{i}");
        }
        assert!(readings.take_pieces().is_empty());
        readings.note_piece(piece(2));
        readings.watch(false);
        readings.watch(true);
        assert!(
            readings.take_pieces().is_empty(),
            "the old one is forgotten"
        );
        // What does not fit is limited.
        for odd in [f32::NAN, f32::INFINITY, -1.0] {
            readings.note_piece(Piece {
                back: odd,
                length: odd,
                pan: odd,
                ..piece(0)
            });
            let taken = readings.take_pieces();
            assert!((0.0..=7.0).contains(&taken[0].back), "{odd}");
            assert!((-1.3..=1.3).contains(&taken[0].pan), "{odd}");
        }
    }

    #[test]
    fn readings_note_only_while_they_are_watched() {
        let readings = Readings::default();
        let some = reading(0.5, 3.0, 1.0, 0.25);
        readings.note(some);
        assert!(!readings.is_watched());
        assert_eq!(readings.take(), Reading::default());
        readings.watch(true);
        assert_eq!(readings.take(), Reading::default());
        // Watching again does not forget, but stopping does.
        readings.note(some);
        readings.watch(true);
        assert_eq!(readings.take(), some);
        readings.note(some);
        readings.watch(false);
        readings.note(some);
        assert_eq!(readings.take(), Reading::default());
    }

    #[test]
    fn two_readings_together_have_the_highest_and_the_sum() {
        let both = reading(0.5, 1.0, 2.0, 1.0).and(reading(0.25, 3.0, 4.0, 0.5));
        assert_eq!(both, reading(0.5, 3.0, 6.0, 1.5));
    }

    #[test]
    fn no_reading_is_lost_or_made_up_between_two_threads() {
        // Fewer under Miri, which is very slow.
        let count = if cfg!(miri) { 200 } else { 1_000_000 };
        let readings = Readings::default();
        readings.watch(true);
        let mut taken = Vec::new();
        thread::scope(|scope| {
            let noting = scope.spawn(|| {
                for number in 1..=count {
                    // Whole numbers up to here are exact, and so are their sums.
                    let level = number as f32;
                    readings.note(reading(level, level * 2.0, 1.0, 2.0));
                }
            });
            while !noting.is_finished() {
                taken.push(readings.take());
            }
        });
        taken.push(readings.take());
        let sum = |energy: fn(&Reading) -> f64| taken.iter().map(energy).sum::<f64>();
        assert_eq!(sum(|reading| reading.energy_in), f64::from(count));
        assert_eq!(sum(|reading| reading.energy_out), f64::from(count) * 2.0);
        assert!(
            taken
                .iter()
                .all(|r| r.energy_in >= 0.0 && r.energy_out >= 0.0)
        );
        for highest in [|r: &Reading| r.level, |r: &Reading| r.down_db / 2.0] {
            // Every number is taken at most once, and in order.
            let numbers = taken.iter().map(highest).filter(|number| *number > 0.0);
            let numbers: Vec<_> = numbers.collect();
            assert!(numbers.windows(2).all(|pair| pair[0] < pair[1]));
            assert!(numbers.iter().all(|number| number.fract() == 0.0));
            assert_eq!(numbers.last(), Some(&(count as f32)));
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
