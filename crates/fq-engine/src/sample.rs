//! Sounds that a device can play, and how they reach the audio thread.
//!
//! The audio thread must never free memory, so it must never be the last to let go of a
//! sound. One rule makes sure of that: [`SoundData::new`] puts a second copy of each
//! handle in a private list, and only [`free_unused`] takes it out, once it is the last
//! one. So a device can copy a [`SoundData`] and drop it whenever it likes. That only
//! changes a count.
//!
//! A [`SmallSound`], [`Recordings`], a [`LongSound`] and [`Runs`] follow the same rule, each with
//! a list of its own.

use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Every sound that has not been freed.
static SOUNDS: Mutex<Vec<SoundData>> = Mutex::new(Vec::new());

static SMALL_SOUNDS: Mutex<Vec<SmallSound>> = Mutex::new(Vec::new());
static RECORDINGS: Mutex<Vec<Recordings>> = Mutex::new(Vec::new());
static LONG_SOUNDS: Mutex<Vec<LongSound>> = Mutex::new(Vec::new());
static RUNS: Mutex<Vec<Runs>> = Mutex::new(Vec::new());

fn sounds() -> MutexGuard<'static, Vec<SoundData>> {
    lock(&SOUNDS)
}

fn lock<T>(list: &'static Mutex<Vec<T>>) -> MutexGuard<'static, Vec<T>> {
    // A panic elsewhere cannot leave the list half changed in a way that matters.
    list.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A sound that is ready to play and never changes. Copies share it.
///
/// Copying and dropping one is real-time safe.
#[derive(Clone)]
pub struct SoundData(Arc<Sound>);

struct Sound {
    sample_rate: u32,
    levels: Vec<Level>,
}

/// The sound, or a copy with half as many samples as the level before it, rounded up.
pub struct Level {
    pub left: Box<[f32]>,
    /// `None` if the sound is mono. Otherwise as long as `left`.
    pub right: Option<Box<[f32]>>,
}

impl SoundData {
    /// The first level is the sound itself. `None` if there are no levels or samples, the
    /// rate is 0, or the lengths do not fit together. Not for the audio thread.
    pub fn new(sample_rate: u32, levels: Vec<Level>) -> Option<Self> {
        let first = levels.first()?;
        if sample_rate == 0 || first.left.is_empty() {
            return None;
        }
        let stereo = first.right.is_some();
        let sides_fit = levels.iter().all(|level| match &level.right {
            Some(right) => stereo && right.len() == level.left.len(),
            None => !stereo,
        });
        let halves =
            (levels.windows(2)).all(|pair| pair[1].left.len() == pair[0].left.len().div_ceil(2));
        if !sides_fit || !halves {
            return None;
        }
        let data = Self(Arc::new(Sound {
            sample_rate,
            levels,
        }));
        sounds().push(data.clone());
        Some(data)
    }

    pub fn sample_rate(&self) -> u32 {
        self.0.sample_rate
    }

    /// How many samples the sound itself has. Never 0.
    pub fn frames(&self) -> usize {
        self.0.levels.first().map_or(0, |level| level.left.len())
    }

    /// Never empty.
    pub fn levels(&self) -> &[Level] {
        &self.0.levels
    }

    /// Whether both share the same memory.
    pub fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// Frees every sound that nobody uses any more. They are gone when it returns. Not for
/// the audio thread.
pub fn free_unused() {
    // A count of 1 is the list's own copy. New copies are only made from others, so the
    // count cannot rise again. Dropping the last copy waits for what others did with
    // theirs, as `Arc` promises.
    sounds().retain(|data| Arc::strong_count(&data.0) > 1);
    // These go first, because they hold the small sounds.
    lock(&RECORDINGS).retain(|all| Arc::strong_count(&all.0) > 1);
    lock(&SMALL_SOUNDS).retain(|sound| Arc::strong_count(&sound.0) > 1);
    // So do these.
    lock(&RUNS).retain(|runs| Arc::strong_count(&runs.0) > 1);
    lock(&LONG_SOUNDS).retain(|sound| Arc::strong_count(&sound.0) > 1);
}

/// Which part of a sound to play. Places are samples of the sound itself.
#[derive(Clone)]
pub struct Sample {
    pub data: SoundData,
    pub start: usize,
    /// The first sample that is not played.
    pub end: usize,
    pub loop_start: usize,
    pub loop_end: usize,
}

/// A sound that takes a quarter of the memory of a [`SoundData`] or so, for instruments that
/// need many at once. It never changes, and copies share it.
///
/// Copying and dropping one is real-time safe.
#[derive(Clone)]
pub struct SmallSound(Arc<Small>);

struct Small {
    sample_rate: u32,
    levels: Vec<SmallLevel>,
    loudness: f32,
}

/// The sound in 16 bits, or a copy with half as many samples.
pub struct SmallLevel {
    pub left: Box<[i16]>,
    /// `None` if the sound is mono. Otherwise as long as `left`.
    pub right: Option<Box<[i16]>>,
    /// What to multiply each sample by.
    pub scale: f32,
    /// A note that comes to the end goes on from this sample. Otherwise the sound ends there.
    pub repeat_from: Option<usize>,
}

impl SmallSound {
    /// More copies than this would take too much memory.
    pub const MOST_LEVELS: usize = 2;

    /// The first level is the sound itself. `None` if there are no levels or samples, or too
    /// many levels, if the rate is 0, or if the levels do not fit together. Not for the audio
    /// thread.
    pub fn new(sample_rate: u32, levels: Vec<SmallLevel>) -> Option<Self> {
        let first = levels.first()?;
        let (stereo, repeats) = (first.right.is_some(), first.repeat_from.is_some());
        let is_good = |level: &SmallLevel| {
            let frames = level.left.len();
            frames > 0
                && level.right.is_some() == stereo
                && level
                    .right
                    .as_ref()
                    .is_none_or(|right| right.len() == frames)
                && level.repeat_from.is_some() == repeats
                && level.repeat_from.is_none_or(|from| from < frames)
                && level.scale.is_finite()
        };
        if sample_rate == 0 || levels.len() > Self::MOST_LEVELS || !levels.iter().all(is_good) {
            return None;
        }
        let loudness = first_second(first, sample_rate);
        let sound = Self(Arc::new(Small {
            sample_rate,
            levels,
            loudness,
        }));
        lock(&SMALL_SOUNDS).push(sound.clone());
        Some(sound)
    }

    pub fn sample_rate(&self) -> u32 {
        self.0.sample_rate
    }

    /// How many samples the sound itself has. Never 0.
    pub fn frames(&self) -> usize {
        self.0.levels.first().map_or(0, |level| level.left.len())
    }

    /// Never empty.
    pub fn levels(&self) -> &[SmallLevel] {
        &self.0.levels
    }

    /// How loud its first second is, from 0 to about 1, to compare two recordings.
    pub fn loudness(&self) -> f32 {
        self.0.loudness
    }

    /// Whether both share the same memory.
    pub fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// How much memory the samples take.
    pub fn bytes(&self) -> usize {
        let sides = |level: &SmallLevel| 1 + usize::from(level.right.is_some());
        let samples = self.levels().iter().map(|l| l.left.len() * sides(l));
        samples.sum::<usize>() * size_of::<i16>()
    }
}

/// How loud the first second is: halfway between its average level and that of its loudest
/// quarter, because a plucked string and a bow differ most in one or the other. A sound that
/// ends sooner is silent for the rest of the second.
fn first_second(level: &SmallLevel, sample_rate: u32) -> f32 {
    let quarter = (sample_rate as usize).div_ceil(4);
    let right = level.right.as_deref().unwrap_or(&level.left);
    let mut quarters = [0.0_f64; 4];
    let sides = [&*level.left, right];
    for side in sides {
        for (total, part) in quarters.iter_mut().zip(side.chunks(quarter)) {
            *total += part.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>();
        }
    }
    // A loop goes on for longer than it is.
    let heard = match level.repeat_from {
        Some(_) => level.left.len().min(quarter * 4),
        None => quarter * 4,
    };
    let average = quarters.iter().sum::<f64>() / (heard * sides.len()) as f64;
    let first = heard.min(quarter);
    let loudest = quarters.iter().fold(0.0, |a: f64, b| a.max(*b)) / (first * sides.len()) as f64;
    // The square root of power is level, and another finds the middle of the two.
    ((average * loudest).sqrt().sqrt() * f64::from(level.scale)) as f32
}

/// One recording of an instrument, and when to play it.
#[derive(Clone)]
pub struct Recording {
    pub sound: SmallSound,
    /// The key that was played.
    pub key: u8,
    /// The lowest and the highest key that may use it.
    pub keys: (u8, u8),
    /// It was played softly.
    pub soft: bool,
    /// How much higher than its key it sounds, in hundredths of a semitone.
    pub cents: f32,
    /// What to multiply it by.
    pub gain: f32,
    /// It plays to its end, even if the key comes up before.
    pub plays_on: bool,
}

impl Recording {
    /// Whether both sound the same.
    fn is_same(&self, other: &Self) -> bool {
        let rest = |r: &Self| (r.key, r.keys, r.soft, r.cents, r.gain, r.plays_on);
        self.sound.is_same(&other.sound) && rest(self) == rest(other)
    }
}

/// Every recording of an instrument. It never changes, and copies share it.
///
/// Copying and dropping one is real-time safe.
#[derive(Clone)]
pub struct Recordings(Arc<Vec<Recording>>);

impl Recordings {
    /// Not for the audio thread.
    pub fn new(all: Vec<Recording>) -> Self {
        let all = Self(Arc::new(all));
        lock(&RECORDINGS).push(all.clone());
        all
    }

    pub fn all(&self) -> &[Recording] {
        &self.0
    }

    /// Whether these would sound the same.
    pub fn are(&self, others: &[Recording]) -> bool {
        self.0.len() == others.len() && self.0.iter().zip(others).all(|(a, b)| a.is_same(b))
    }
}

/// A sound that can last minutes, for the timeline. It never changes, and copies share it.
///
/// Copying and dropping one is real-time safe.
#[derive(Clone)]
pub struct LongSound(Arc<Long>);

struct Long {
    sample_rate: u32,
    levels: Vec<LongLevel>,
}

/// The sound, or a copy with half as many samples as the level before it, rounded up.
pub struct LongLevel {
    pub left: Side,
    /// `None` if the sound is mono. Otherwise as long as `left`.
    pub right: Option<Side>,
}

/// One side of a [`LongSound`], with its samples as its file has them.
pub enum Side {
    /// 32,768 is full level. This takes half as much memory.
    Whole(Box<[i16]>),
    /// 1 is full level.
    Decimal(Box<[f32]>),
}

impl Side {
    pub fn len(&self) -> usize {
        match self {
            Self::Whole(samples) => samples.len(),
            Self::Decimal(samples) => samples.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Fills `samples` with what the side has from this place on, where 1 is full level. There
    /// is silence before and after the sound. Real-time safe.
    pub fn read(&self, from: i64, samples: &mut [f32]) {
        // How much of `samples` lies before the sound.
        let before = usize::try_from(from.saturating_neg().max(0)).unwrap_or(usize::MAX);
        let (silence, rest) = samples.split_at_mut(before.min(samples.len()));
        silence.fill(0.0);
        let start = usize::try_from(from.max(0)).unwrap_or(usize::MAX);
        let start = start.min(self.len());
        let count = rest.len().min(self.len().saturating_sub(start));
        let (inside, after) = rest.split_at_mut(count);
        after.fill(0.0);
        match self {
            Self::Whole(sound) => {
                for (sample, whole) in inside.iter_mut().zip(sound.iter().skip(start)) {
                    // Dividing by a power of two loses nothing.
                    *sample = f32::from(*whole) / 32_768.0;
                }
            }
            Self::Decimal(sound) => {
                for (sample, decimal) in inside.iter_mut().zip(sound.iter().skip(start)) {
                    *sample = *decimal;
                }
            }
        }
    }
}

impl LongSound {
    /// The first level is the sound itself. `None` if there are no levels or samples, the
    /// rate is 0, or the lengths do not fit together. Not for the audio thread.
    pub fn new(sample_rate: u32, levels: Vec<LongLevel>) -> Option<Self> {
        let first = levels.first()?;
        let stereo = first.right.is_some();
        let sides_fit = levels.iter().all(|level| match &level.right {
            Some(right) => stereo && right.len() == level.left.len(),
            None => !stereo,
        });
        let halves =
            (levels.windows(2)).all(|pair| pair[1].left.len() == pair[0].left.len().div_ceil(2));
        if sample_rate == 0 || first.left.is_empty() || !sides_fit || !halves {
            return None;
        }
        let sound = Self(Arc::new(Long {
            sample_rate,
            levels,
        }));
        lock(&LONG_SOUNDS).push(sound.clone());
        Some(sound)
    }

    pub fn sample_rate(&self) -> u32 {
        self.0.sample_rate
    }

    /// How many samples the sound itself has. Never 0.
    pub fn frames(&self) -> usize {
        self.0.levels.first().map_or(0, |level| level.left.len())
    }

    /// Never empty.
    pub fn levels(&self) -> &[LongLevel] {
        &self.0.levels
    }

    /// Whether both share the same memory.
    pub fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// How much memory the samples take.
    pub fn bytes(&self) -> usize {
        let side = |side: &Side| match side {
            Side::Whole(samples) => size_of_val(&**samples),
            Side::Decimal(samples) => size_of_val(&**samples),
        };
        let levels = self.levels().iter();
        let levels = levels.map(|level| side(&level.left) + level.right.as_ref().map_or(0, side));
        levels.sum()
    }
}

/// What happens at one end of a [`Run`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Edge {
    /// The sound itself begins or ends there.
    Open,
    /// The sound is cut there, so it fades for a moment.
    Cut,
    /// It fades for so many samples, while another run on the other layer takes over from it or
    /// gives way to it.
    Crossed {
        samples: u32,
        /// Both play the same sound at the same place, so their levels add up and not their
        /// powers.
        same: bool,
    },
}

/// Where a stretch of a sound plays in a song. It starts and ends on whole samples.
#[derive(Clone)]
pub struct Run {
    pub sound: LongSound,
    /// Counted from the start of the song, at the rate of the speakers and the song's tempo.
    pub start: i64,
    /// The first sample that is not played.
    pub end: i64,
    /// The first sample of the sound itself to play.
    pub from: u64,
    /// What to multiply it by.
    pub gain: f32,
    pub first: Edge,
    pub last: Edge,
}

impl PartialEq for Run {
    fn eq(&self, other: &Self) -> bool {
        let rest = |r: &Self| (r.start, r.end, r.from, r.gain, r.first, r.last);
        self.sound.is_same(&other.sound) && rest(self) == rest(other)
    }
}

/// How many [`Runs`] can play at once on a track.
pub const LAYERS: usize = 2;

/// Everything that a track of sound plays. Within each layer, the runs are in order, and one
/// never starts before the one before it ends. It never changes, and copies share it.
///
/// Copying and dropping one is real-time safe.
#[derive(Clone)]
pub struct Runs(Arc<[Vec<Run>; LAYERS]>);

impl Runs {
    /// `None` if one of them is empty, or starts before the one before it ends. Not for the
    /// audio thread.
    pub fn new(all: [Vec<Run>; LAYERS]) -> Option<Self> {
        let in_order = |layer: &Vec<Run>| layer.windows(2).all(|pair| pair[0].end <= pair[1].start);
        let good = |run: &Run| run.start < run.end && run.gain.is_finite();
        if !all.iter().all(in_order) || !all.iter().flatten().all(good) {
            return None;
        }
        let all = Self(Arc::new(all));
        lock(&RUNS).push(all.clone());
        Some(all)
    }

    pub fn layers(&self) -> &[Vec<Run>; LAYERS] {
        &self.0
    }

    /// The run of this layer that plays on this sample of the song, or the first one after it.
    /// Real-time safe.
    pub fn at(&self, layer: usize, sample: i64) -> Option<&Run> {
        let layer = self.0.get(layer)?;
        layer.get(layer.partition_point(|run| run.end <= sample))
    }
}

impl fmt::Debug for Runs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} runs", self.0.iter().map(Vec::len).sum::<usize>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Weak;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;

    use crate::device::{
        Device, DeviceDescriptor, DeviceEvent, DeviceKind, ProcessConfig, ProcessContext, Tail,
    };
    use crate::engine::tests::heap_calls;
    use crate::plan::{Node, StereoMut};
    use crate::player::{Player, PlayerControls};

    fn level(left: usize, right: Option<usize>) -> Level {
        let silence = |samples| vec![0.0; samples].into_boxed_slice();
        Level {
            left: silence(left),
            right: right.map(silence),
        }
    }

    fn sound(frames: usize) -> SoundData {
        SoundData::new(48_000, vec![level(frames, None)]).unwrap()
    }

    fn whole(data: SoundData) -> Sample {
        let end = data.frames();
        Sample {
            data,
            start: 0,
            end,
            loop_start: 0,
            loop_end: end,
        }
    }

    #[test]
    fn a_sound_needs_levels_that_fit_together() {
        let stereo = |frames| level(frames, Some(frames));
        let good = SoundData::new(44_100, vec![stereo(5), stereo(3), stereo(2)]).unwrap();
        assert_eq!((good.sample_rate(), good.frames()), (44_100, 5));
        assert_eq!(good.levels().len(), 3);
        for (rate, levels) in [
            (0, vec![stereo(5)]),
            (48_000, vec![]),
            (48_000, vec![level(0, None)]),
            (48_000, vec![level(5, Some(4))]),
            (48_000, vec![stereo(5), stereo(2)]),
            (48_000, vec![stereo(5), level(3, None)]),
            (48_000, vec![level(5, None), stereo(3)]),
        ] {
            assert!(SoundData::new(rate, levels).is_none());
        }
    }

    #[test]
    fn copies_share_their_memory() {
        let data = sound(10);
        assert!(data.is_same(&data.clone()));
        assert!(!data.is_same(&sound(10)));
    }

    #[test]
    fn only_free_unused_frees_a_sound() {
        let data = sound(10);
        let memory = Arc::downgrade(&data.0);
        free_unused();
        assert_eq!(memory.strong_count(), 2);
        assert_eq!(heap_calls(|| drop(data)), 0);
        free_unused();
        assert_eq!(memory.strong_count(), 0);
    }

    fn small(frames: usize, stereo: bool) -> SmallLevel {
        let silence = || vec![0; frames].into_boxed_slice();
        SmallLevel {
            left: silence(),
            right: stereo.then(silence),
            scale: 1.0,
            repeat_from: None,
        }
    }

    #[test]
    fn a_small_sound_needs_levels_that_fit_together() {
        let good = SmallSound::new(44_100, vec![small(5, true), small(3, true)]).unwrap();
        assert_eq!((good.sample_rate(), good.frames()), (44_100, 5));
        assert_eq!(good.bytes(), 2 * 2 * (5 + 3));
        let repeat = |frames, from| SmallLevel {
            repeat_from: Some(from),
            ..small(frames, false)
        };
        assert!(SmallSound::new(1, vec![repeat(5, 4), repeat(3, 0)]).is_some());
        let uneven = SmallLevel {
            right: small(4, false).left.into(),
            ..small(5, false)
        };
        let endless = SmallLevel {
            scale: f32::INFINITY,
            ..small(5, false)
        };
        for (rate, levels) in [
            (0, vec![small(5, false)]),
            (1, vec![]),
            (1, vec![small(0, false)]),
            (1, vec![uneven]),
            (1, vec![endless]),
            (1, vec![small(5, true), small(3, false)]),
            (1, vec![repeat(5, 5)]),
            (1, vec![repeat(5, 0), small(3, false)]),
            (1, vec![small(5, false), small(3, false), small(2, false)]),
        ] {
            assert!(SmallSound::new(rate, levels).is_none());
        }
    }

    fn recording(sound: &SmallSound) -> Recording {
        Recording {
            sound: sound.clone(),
            key: 60,
            keys: (0, 127),
            soft: false,
            cents: 0.0,
            gain: 1.0,
            plays_on: false,
        }
    }

    #[test]
    fn a_small_sound_knows_how_loud_its_first_second_is() {
        let sound = |left: Vec<i16>, right: Option<Vec<i16>>, repeat_from| {
            let level = SmallLevel {
                left: left.into(),
                right: right.map(Into::into),
                scale: 0.001,
                repeat_from,
            };
            SmallSound::new(100, vec![level]).unwrap().loudness()
        };
        let is = |found: f32, expected: f32| assert!((found - expected).abs() < 1e-6, "{found}");
        // What comes after the first second does not count.
        is(
            sound([vec![500; 100], vec![9; 900]].concat(), None, None),
            0.5,
        );
        // A quarter at half level: 0.25 on average, and 0.5 at its loudest.
        is(sound(vec![500; 25], None, None), 0.125_f32.sqrt());
        is(sound(vec![500; 25], None, Some(0)), 0.5);
        is(
            sound(vec![500; 100], Some(vec![0; 100]), None),
            0.5_f32.sqrt() * 0.5,
        );
        is(sound(vec![0; 5], None, None), 0.0);
    }

    #[test]
    fn only_free_unused_frees_recordings_and_their_sounds() {
        let sound = SmallSound::new(1, vec![small(5, false)]).unwrap();
        let all = Recordings::new(vec![recording(&sound)]);
        let (small, list) = (Arc::downgrade(&sound.0), Arc::downgrade(&all.0));
        assert_eq!(heap_calls(|| drop(sound)), 0);
        free_unused();
        assert_eq!(small.strong_count(), 2);
        let note = all.clone();
        assert_eq!(heap_calls(|| drop(all)), 0);
        free_unused();
        assert_eq!(list.strong_count(), 2);
        assert_eq!(heap_calls(|| drop(note)), 0);
        // Both go at once.
        free_unused();
        assert_eq!((small.strong_count(), list.strong_count()), (0, 0));
    }

    #[test]
    fn recordings_are_the_same_if_they_share_their_sounds() {
        let [a, b] = [(); 2].map(|()| SmallSound::new(1, vec![small(5, false)]).unwrap());
        let all = Recordings::new(vec![recording(&a)]);
        assert!(all.are(&[recording(&a)]));
        assert!(!all.are(&[recording(&b)]));
        assert!(!all.are(&[]));
        let other = Recording {
            key: 61,
            ..recording(&a)
        };
        assert!(!all.are(&[other]));
    }

    fn long(frames: usize, stereo: bool) -> LongLevel {
        let silence = || Side::Whole(vec![0; frames].into());
        LongLevel {
            left: silence(),
            right: stereo.then(silence),
        }
    }

    #[test]
    fn a_long_sound_needs_levels_that_fit_together() {
        let half = LongLevel {
            left: Side::Decimal(vec![0.0; 3].into()),
            right: Some(Side::Decimal(vec![0.0; 3].into())),
        };
        let good = LongSound::new(96_000, vec![long(5, true), half]).unwrap();
        assert_eq!((good.sample_rate(), good.frames()), (96_000, 5));
        assert_eq!(good.bytes(), 2 * (5 * 2 + 3 * 4));
        let uneven = LongLevel {
            right: Some(long(4, false).left),
            ..long(5, false)
        };
        for (rate, levels) in [
            (0, vec![long(5, false)]),
            (1, vec![]),
            (1, vec![long(0, false)]),
            (1, vec![uneven]),
            (1, vec![long(5, true), long(3, false)]),
            (1, vec![long(5, false), long(2, false)]),
        ] {
            assert!(LongSound::new(rate, levels).is_none());
        }
    }

    #[test]
    fn there_is_silence_around_a_side() {
        let sides = [
            Side::Whole([8_192, -32_768].into()),
            Side::Decimal([0.25, -1.0].into()),
        ];
        for side in sides {
            for (from, expected) in [
                (-1, [0.0, 0.25, -1.0, 0.0]),
                (1, [-1.0, 0.0, 0.0, 0.0]),
                (2, [0.0; 4]),
                (-4, [0.0; 4]),
                (i64::MIN, [0.0; 4]),
                (i64::MAX, [0.0; 4]),
            ] {
                let mut read = [9.0; 4];
                side.read(from, &mut read);
                assert_eq!(read, expected, "from {from}");
            }
        }
    }

    fn run(sound: &LongSound, start: i64, end: i64) -> Run {
        Run {
            sound: sound.clone(),
            start,
            end,
            from: 0,
            gain: 1.0,
            first: Edge::Open,
            last: Edge::Open,
        }
    }

    #[test]
    fn runs_come_one_after_another() {
        let sound = LongSound::new(1, vec![long(5, false)]).unwrap();
        let of = |places: &[(i64, i64)]| {
            let all = places.iter().map(|(a, b)| run(&sound, *a, *b));
            Runs::new([all.collect(), vec![run(&sound, 4, 6)]])
        };
        let runs = of(&[(0, 5), (5, 8), (10, 12)]).unwrap();
        let at = |sample| runs.at(0, sample).map(|run| run.start);
        assert_eq!([at(0), at(4), at(5)], [Some(0), Some(0), Some(5)]);
        assert_eq!([at(8), at(11), at(12)], [Some(10), Some(10), None]);
        // The other layer knows nothing of these.
        assert_eq!(runs.at(1, 5).map(|run| run.start), Some(4));
        assert!(runs.at(1, 6).is_none() && runs.at(2, 0).is_none());
        for bad in [&[(0, 5), (4, 8)][..], &[(3, 3)], &[(5, 4)]] {
            assert!(of(bad).is_none(), "{bad:?}");
        }
        let other = LongSound::new(1, vec![long(5, false)]).unwrap();
        assert!(run(&sound, 0, 5) == run(&sound, 0, 5));
        assert!(run(&sound, 0, 5) != run(&other, 0, 5));
        assert!(run(&sound, 0, 5) != run(&sound, 0, 4));
    }

    #[test]
    fn only_free_unused_frees_runs_and_their_sounds() {
        let sound = LongSound::new(1, vec![long(5, false)]).unwrap();
        let runs = Runs::new([vec![run(&sound, 0, 5)], Vec::new()]).unwrap();
        let (data, list) = (Arc::downgrade(&sound.0), Arc::downgrade(&runs.0));
        let voice = runs.layers()[0][0].clone();
        assert_eq!(heap_calls(|| drop((sound, runs))), 0);
        // What still plays keeps its sound.
        free_unused();
        assert_eq!((list.strong_count(), data.strong_count()), (0, 2));
        assert_eq!(heap_calls(|| drop(voice)), 0);
        free_unused();
        assert_eq!(data.strong_count(), 0);
    }

    /// Keeps the latest sound, and a copy for each of its last 8 notes.
    #[derive(Default)]
    struct Holder {
        sample: Option<Sample>,
        notes: [Option<SoundData>; 8],
        next: usize,
        /// The length of the sound that each note got.
        started: Option<std::sync::mpsc::Sender<usize>>,
    }

    impl Device for Holder {
        fn descriptor(&self) -> Arc<DeviceDescriptor> {
            Arc::new(DeviceDescriptor {
                id: "test.holder".into(),
                name: "Holder".into(),
                kind: DeviceKind::Instrument,
                parameters: Vec::new(),
            })
        }
        fn prepare(&mut self, _config: &ProcessConfig) {}
        fn process(&mut self, context: ProcessContext<'_>) {
            for event in context.events {
                if let DeviceEvent::NoteOn { .. } = event.event {
                    let data = self.sample.as_ref().map(|sample| sample.data.clone());
                    if let Some(started) = &self.started {
                        let frames = data.as_ref().map_or(0, SoundData::frames);
                        started.send(frames).unwrap();
                    }
                    self.notes[self.next % 8] = data;
                    self.next += 1;
                }
            }
        }
        fn reset(&mut self) {}
        fn latency_samples(&self) -> u32 {
            0
        }
        fn tail(&self) -> Tail {
            Tail::Samples(0)
        }
        fn set_sample(&mut self, sample: Option<Sample>) {
            self.sample = sample;
        }
    }

    fn player(device: Holder) -> (Player, PlayerControls) {
        Player::new(48_000.0, 64, Box::new(device))
    }

    fn render(player: &mut Player) {
        let (mut left, mut right) = ([0.0; 64], [0.0; 64]);
        player.process(
            &[],
            StereoMut {
                left: &mut left,
                right: &mut right,
            },
        );
    }

    #[test]
    fn a_sound_takes_its_turn_among_the_other_messages() {
        let (started, notes) = std::sync::mpsc::channel();
        let (mut player, mut controls) = player(Holder {
            started: Some(started),
            ..Holder::default()
        });
        controls.preview(60, 100).unwrap();
        controls.set_sample(Some(whole(sound(7)))).unwrap();
        controls.preview(60, 100).unwrap();
        controls.set_sample(Some(whole(sound(9)))).unwrap();
        controls.preview(60, 100).unwrap();
        controls.set_sample(None).unwrap();
        controls.preview(60, 100).unwrap();
        render(&mut player);
        assert_eq!(notes.try_iter().collect::<Vec<_>>(), [0, 7, 9, 0]);
    }

    /// Replaces the sound many times while another thread plays.
    fn replace_while_playing(with_notes: bool) -> (Player, PlayerControls, Vec<Weak<Sound>>) {
        let (mut player, mut controls) = player(Holder::default());
        let mut memory = Vec::new();
        let mut next = || {
            let data = sound(100);
            memory.push(Arc::downgrade(&data.0));
            whole(data)
        };
        // Nothing reads the queue yet, so it fills up.
        while controls.set_sample(Some(next())).is_ok() {}
        let done = AtomicBool::new(false);
        thread::scope(|scope| {
            let audio = scope.spawn(|| {
                heap_calls(|| {
                    while !done.load(Ordering::Acquire) {
                        render(&mut player);
                    }
                })
            });
            // Miri is slow, so it makes fewer changes. They are still three times what the queue
            // holds, so the audio thread has to make room at least three times.
            // `scripts/check.sh` makes all 10,000.
            let changes = if cfg!(miri) { 200 } else { 10_000 };
            for i in 0..changes {
                let mut sample = Some(next());
                if i % 100 == 99 {
                    sample = None;
                }
                while controls.set_sample(sample.clone()).is_err() {
                    thread::yield_now();
                }
                if with_notes && i % 3 == 0 {
                    let _ = controls.preview(60, 100);
                }
                if i % 7 == 0 {
                    controls.collect_garbage();
                }
            }
            done.store(true, Ordering::Release);
            assert_eq!(audio.join().unwrap(), 0, "the audio thread used the heap");
        });
        // Leave some in the queue too.
        while controls.set_sample(Some(next())).is_ok() {}
        (player, controls, memory)
    }

    #[test]
    fn replacing_sounds_never_frees_on_the_audio_thread() {
        for with_notes in [false, true] {
            for order in 0..3 {
                let (player, mut controls, memory) = replace_while_playing(with_notes);
                match order {
                    0 => {
                        drop(player);
                        drop(controls);
                    }
                    1 => {
                        drop(controls);
                        drop(player);
                    }
                    _ => {
                        // The player's messages outlive it while the controls do.
                        drop(player);
                        controls.collect_garbage();
                        drop(controls);
                    }
                }
                free_unused();
                assert!(memory.iter().all(|sound| sound.strong_count() == 0));
            }
        }
    }
}
