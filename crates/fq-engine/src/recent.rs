//! The last two minutes of the main output, so that something good is not lost because
//! nothing was recording.
//!
//! [`Recent`] is a ring of samples, made before playback starts. The main output writes
//! every block into it on the audio thread. Another thread [freezes](Recent::freeze) it to
//! look at it, to [play](Recent::play) part of it again and to copy that part out, and
//! [resumes](Recent::resume) it afterwards. Everything is an atomic number, so neither side
//! ever waits for the other.
//!
//! The ring stands still while nothing sounds, so that silence does not push out music.
//! It also notes where the bar lines of the song fell.
//!
//! A sound device that opens again is first asked for one sample rate, and only then says
//! what it runs at. So a ring is only started afresh once something sounds at another rate.

use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use crate::nodes::check_sample_rate;
use crate::plan::{Node, Stereo, StereoMut};

/// How much is kept.
const SECONDS: u64 = 120;
/// Room beyond that, which the audio thread may be writing into while the rest is read.
const SPARE: u64 = 16_384;
/// How long the ring carries on after the last sound, so that a rest stays as long as it was.
const QUIET_SECONDS: u64 = 2;
/// Below this, about -80 dB, nothing is heard.
const SILENCE: f32 = 0.000_1;
/// The most bar lines that are noted. Two minutes of the fastest tempo has fewer.
const BARS: usize = 1024;
/// Marks a bar line that is a whole bar after the one noted before it.
const WHOLE: u64 = 1 << 63;
/// How long the fade at each end of what is played again takes.
const FADE_SECONDS: f64 = 0.003;

/// The last two minutes of sound. See the [module](self).
///
/// Places in it are counted in frames, which are one sample for each side, from the first
/// that was ever written.
pub struct Recent {
    /// The rate of what is kept now.
    sample_rate: AtomicU32,
    /// The left and right of each frame, as the bits of an `f32`.
    ring: Box<[AtomicU32]>,
    /// How many frames were written in all.
    written: AtomicU64,
    frozen: AtomicBool,
    /// Whether the song is playing in this block.
    playing: AtomicBool,
    /// How many frames of silence came last.
    quiet: AtomicU64,
    /// Where bar lines fell, as places.
    bars: [AtomicU64; BARS],
    bar_count: AtomicUsize,
    /// Where the buffer of the metronome's sound is, in this block, or 0.
    guide: AtomicUsize,
    /// The part to play again, and a number that goes up with each request.
    play_from: AtomicU64,
    play_to: AtomicU64,
    play_request: AtomicU64,
    /// The last request that was played to its end, so that a main output made later does
    /// not play it again.
    play_done: AtomicU64,
    /// The next frame that will be played again, or `u64::MAX` if none will.
    play_at: AtomicU64,
}

impl Recent {
    /// Takes about 46 MB at 48 kHz. Not for the audio thread.
    ///
    /// # Panics
    ///
    /// Panics if the sample rate is 0.
    pub fn new(sample_rate: u32) -> Arc<Recent> {
        check_sample_rate(sample_rate.into());
        let frames = frames_for(sample_rate);
        let ring: Box<[AtomicU32]> = (0..frames * 2).map(|_| AtomicU32::new(0)).collect();
        // The system only finds the memory when it is first written to, which can be slow.
        // So write to it here, and not on the audio thread.
        for sample in &ring {
            sample.store(1, Ordering::Relaxed);
            sample.store(0, Ordering::Relaxed);
        }
        Arc::new(Recent {
            sample_rate: AtomicU32::new(sample_rate),
            ring,
            written: AtomicU64::new(0),
            frozen: AtomicBool::new(false),
            playing: AtomicBool::new(false),
            // Nothing has sounded yet.
            quiet: AtomicU64::new(u64::MAX),
            bars: std::array::from_fn(|_| AtomicU64::new(0)),
            bar_count: AtomicUsize::new(0),
            guide: AtomicUsize::new(0),
            play_from: AtomicU64::new(0),
            play_to: AtomicU64::new(0),
            play_request: AtomicU64::new(0),
            play_done: AtomicU64::new(0),
            play_at: AtomicU64::new(u64::MAX),
        })
    }

    /// The sample rate of what is kept.
    pub fn sample_rate(&self) -> u32 {
        // Relaxed: it does not change while the ring is frozen.
        self.sample_rate.load(Ordering::Relaxed)
    }

    /// Whether there is room for two minutes at this rate.
    pub fn holds(&self, sample_rate: u32) -> bool {
        self.ring.len() as u64 / 2 >= frames_for(sample_rate)
    }

    /// Forgets what is kept, to keep sound of this rate, if there is room. Real-time safe.
    fn restart(&self, sample_rate: u32) -> bool {
        // Relaxed: only the audio thread writes these while the ring is not frozen.
        if self.frozen.load(Ordering::Relaxed) || !self.holds(sample_rate) {
            return false;
        }
        self.sample_rate.store(sample_rate, Ordering::Relaxed);
        self.written.store(0, Ordering::Relaxed);
        self.bar_count.store(0, Ordering::Relaxed);
        self.quiet.store(u64::MAX, Ordering::Relaxed);
        true
    }

    /// How many bytes of sound it holds.
    pub fn bytes(&self) -> usize {
        std::mem::size_of_val(&*self.ring)
    }

    /// How many frames are in use, which the ring has at least.
    fn capacity(&self) -> u64 {
        frames_for(self.sample_rate())
    }

    /// Stops the ring from changing, and says which places it holds.
    pub fn freeze(&self) -> Range<u64> {
        // Relaxed: a block that is being written meanwhile goes into the spare room.
        self.frozen.store(true, Ordering::Relaxed);
        // Acquire pairs with the release in `write`, so the samples before here are there.
        let end = self.written.load(Ordering::Acquire);
        end.saturating_sub(self.capacity() - SPARE)..end
    }

    /// Goes back to keeping what sounds, and stops playing any part again.
    pub fn resume(&self) {
        self.stop();
        // Relaxed: this value stands alone.
        self.frozen.store(false, Ordering::Relaxed);
    }

    /// Where the two samples of a place are.
    fn slot(&self, place: u64) -> usize {
        // Below the length of the ring, which fits in a `usize`.
        (place % self.capacity()) as usize * 2
    }

    /// The left and right samples at this place.
    pub fn frame(&self, place: u64) -> [f32; 2] {
        let at = self.slot(place);
        let read = |at: usize| {
            let sample = self.ring.get(at);
            // Relaxed: `freeze` and `write` make the order.
            f32::from_bits(sample.map_or(0, |sample| sample.load(Ordering::Relaxed)))
        };
        [read(at), read(at + 1)]
    }

    /// Where bar lines fell within these places, in order, and for each whether it is a
    /// whole bar after the one before. It is not after the song stopped or jumped.
    pub fn bars(&self, within: Range<u64>) -> Vec<(u64, bool)> {
        let count = self.bar_count.load(Ordering::Acquire);
        let kept = count.min(BARS);
        let mut bars: Vec<(u64, bool)> = (count - kept..count)
            .map(|at| self.bars[at % BARS].load(Ordering::Relaxed))
            .map(|mark| (mark & !WHOLE, mark & WHOLE != 0))
            .filter(|(place, _)| within.contains(place))
            .collect();
        // Stable, so a line that was noted twice keeps what was said first.
        bars.sort_by_key(|(place, _)| *place);
        bars.dedup_by_key(|(place, _)| *place);
        bars
    }

    /// Plays these places again through the main output, once. It only sounds while the
    /// ring is frozen.
    pub fn play(&self, part: Range<u64>) {
        // Relaxed: the request below publishes them.
        self.play_from.store(part.start, Ordering::Relaxed);
        self.play_to.store(part.end, Ordering::Relaxed);
        let at = if part.is_empty() {
            u64::MAX
        } else {
            part.start
        };
        self.play_at.store(at, Ordering::Relaxed);
        self.play_request.fetch_add(1, Ordering::Release);
    }

    /// Stops playing any part again, with a short fade.
    pub fn stop(&self) {
        self.play(0..0);
    }

    /// The place that is played next, while a part is played again.
    pub fn playing_at(&self) -> Option<u64> {
        // Relaxed: this value stands alone.
        let at = self.play_at.load(Ordering::Relaxed);
        (at != u64::MAX).then_some(at)
    }

    /// For the conductor: whether the song plays in this block. Real-time safe.
    pub(crate) fn set_playing(&self, sample_rate: u32, playing: bool) {
        if playing && sample_rate != self.sample_rate() {
            self.restart(sample_rate);
        }
        // Relaxed: the graph makes sure that the main output sees this.
        self.playing.store(playing, Ordering::Relaxed);
    }

    /// For the conductor: a bar line falls this many frames from the start of the block that
    /// is being made, and a bar lasts `length` frames. Real-time safe.
    pub(crate) fn bar_line(&self, sample_rate: u32, frames: u64, length: f64) {
        if self.frozen.load(Ordering::Relaxed) || sample_rate != self.sample_rate() {
            return;
        }
        // Relaxed: only the audio thread writes these. The release publishes the place.
        let count = self.bar_count.load(Ordering::Relaxed);
        let mut place = self.written.load(Ordering::Relaxed) + frames;
        if count > 0 {
            let before = self.bars[(count - 1) % BARS].load(Ordering::Relaxed) & !WHOLE;
            // Rounding puts a line a sample or two out.
            let apart = place.saturating_sub(before) as f64;
            if (apart - length).abs() <= (length / 1_000.0).max(2.0) {
                place |= WHOLE;
            }
        }
        self.bars[count % BARS].store(place, Ordering::Relaxed);
        self.bar_count
            .store(count.wrapping_add(1), Ordering::Release);
    }

    /// Writes a block of the main output. Real-time safe.
    pub(crate) fn write(&self, sample_rate: u32, frames: impl Iterator<Item = [f32; 2]> + Clone) {
        // Relaxed: this value stands alone.
        if self.frozen.load(Ordering::Relaxed) {
            return;
        }
        if sample_rate != self.sample_rate()
            && !(frames.clone().any(sounds_at_all) && self.restart(sample_rate))
        {
            return;
        }
        // Relaxed: only this thread changes these.
        let written = self.written.load(Ordering::Relaxed);
        let mut place = written;
        let mut sounds = false;
        for [left, right] in frames {
            sounds |= sounds_at_all([left, right]);
            let at = self.slot(place);
            if let Some([to_left, to_right]) = self.ring.get(at..at + 2) {
                to_left.store(left.to_bits(), Ordering::Relaxed);
                to_right.store(right.to_bits(), Ordering::Relaxed);
            }
            place += 1;
        }
        let quiet = if sounds {
            0
        } else {
            let before = self.quiet.load(Ordering::Relaxed);
            before.saturating_add(place - written)
        };
        self.quiet.store(quiet, Ordering::Relaxed);
        let rests = quiet <= u64::from(sample_rate) * QUIET_SECONDS;
        // While nothing sounds, what was just written is left in the spare room.
        if rests || self.playing.load(Ordering::Relaxed) {
            self.written.store(place, Ordering::Release);
        }
    }

    /// Where the metronome's buffer is in this block, which is then forgotten.
    pub(crate) fn take_guide(&self) -> usize {
        // Relaxed: the graph makes sure that the main output runs after the metronome.
        self.guide.swap(0, Ordering::Relaxed)
    }
}

/// How many frames two minutes at this rate takes, with the spare room.
fn frames_for(sample_rate: u32) -> u64 {
    u64::from(sample_rate) * SECONDS + SPARE
}

fn sounds_at_all([left, right]: [f32; 2]) -> bool {
    left.abs() > SILENCE || right.abs() > SILENCE
}

/// How far the main output has got with a part that is played again.
#[derive(Default)]
pub(crate) struct Again {
    /// The last request that was seen.
    request: u64,
    from: u64,
    at: u64,
    to: u64,
}

impl Again {
    /// Adds the part that is asked for to a block, and keeps it within full level.
    /// Real-time safe.
    pub(crate) fn add(
        &mut self,
        recent: &Recent,
        sample_rate: u32,
        left: &mut [f32],
        right: &mut [f32],
    ) {
        // At another rate it would sound wrong. The request waits for an output that fits.
        if sample_rate != recent.sample_rate() {
            recent.play_at.store(u64::MAX, Ordering::Relaxed);
            return;
        }
        // Acquire pairs with the release in `play`.
        let request = recent.play_request.load(Ordering::Acquire);
        let fade = ((FADE_SECONDS * f64::from(sample_rate)) as u64).max(1);
        // Relaxed: only the audio thread uses `play_done`.
        let new = request != self.request;
        self.request = request;
        if new && request != recent.play_done.load(Ordering::Relaxed) {
            let from = recent.play_from.load(Ordering::Relaxed);
            let to = recent.play_to.load(Ordering::Relaxed);
            if from < to {
                (self.from, self.at, self.to) = (from, from, to);
            } else {
                // Stop, with a fade from here.
                self.to = self.to.min(self.at + fade);
            }
        }
        if self.at >= self.to {
            recent.play_done.store(self.request, Ordering::Relaxed);
            return;
        }
        // Resumed: fade out from here. Doing this again in the next block changes nothing.
        if !recent.frozen.load(Ordering::Relaxed) {
            self.to = self.to.min(self.at + fade);
        }
        for (left, right) in left.iter_mut().zip(right.iter_mut()) {
            if self.at >= self.to {
                break;
            }
            let near = (self.at - self.from + 1).min(self.to - self.at);
            let gain = if near >= fade {
                1.0
            } else {
                near as f32 / fade as f32
            };
            let [from_left, from_right] = recent.frame(self.at);
            *left = (*left + from_left * gain).clamp(-1.0, 1.0);
            *right = (*right + from_right * gain).clamp(-1.0, 1.0);
            self.at += 1;
        }
        let at = if self.at < self.to { self.at } else { u64::MAX };
        // A new request may have come meanwhile, and its place must stay.
        if recent.play_request.load(Ordering::Relaxed) == self.request {
            recent.play_at.store(at, Ordering::Relaxed);
        }
    }
}

/// Marks a node's sound as the metronome's, which the main output leaves out of what it
/// keeps. The node must be the one that the main output reads.
///
/// **Never drop this on the audio thread**, because that frees memory.
pub struct Guide {
    node: Box<dyn Node>,
    recent: Arc<Recent>,
}

impl Guide {
    pub fn new(node: Box<dyn Node>, recent: Arc<Recent>) -> Self {
        Self { node, recent }
    }
}

impl Node for Guide {
    fn process(&mut self, inputs: &[Stereo<'_>], mut output: StereoMut<'_>) {
        self.node.process(inputs, output.reborrow());
        let buffer = output.left.as_ptr() as usize;
        // Relaxed: see `Recent::take_guide`.
        self.recent.guide.store(buffer, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channel::{MainControls, MainOutput};
    use crate::conductor::{Conductor, ConductorControls};
    use crate::engine::tests::heap_calls;
    use crate::engine::{Controller, Engine};
    use crate::plan::{GraphSpec, NodeId, compile};

    const RATE: u32 = 48_000;
    const BLOCK: usize = 128;

    /// Plays noise, louder than full level now and then, or silence while `off`.
    struct Noise {
        state: u32,
        level: Arc<AtomicU32>,
    }

    impl Node for Noise {
        fn process(&mut self, _: &[Stereo<'_>], output: StereoMut<'_>) {
            let level = f32::from_bits(self.level.load(Ordering::Relaxed));
            for (left, right) in output.left.iter_mut().zip(output.right) {
                for sample in [left, right] {
                    self.state ^= self.state << 13;
                    self.state ^= self.state >> 17;
                    self.state ^= self.state << 5;
                    *sample = (self.state as f32 / u32::MAX as f32 * 2.0 - 1.0) * level;
                }
            }
        }
    }

    fn noise(seed: u32, level: f32) -> (Box<dyn Node>, Arc<AtomicU32>) {
        let level = Arc::new(AtomicU32::new(level.to_bits()));
        let node = Noise {
            state: seed,
            level: Arc::clone(&level),
        };
        (Box::new(node), level)
    }

    struct Rig {
        engine: Engine,
        _controller: Controller,
        recent: Arc<Recent>,
        main: MainControls,
        /// Everything that went to the sound device.
        sent: Vec<[f32; 2]>,
    }

    impl Rig {
        /// The main output reads these, in order.
        fn new(rate: u32, sources: Vec<Box<dyn Node>>, recent: Arc<Recent>) -> Self {
            let (mut engine, mut controller) = Engine::new(BLOCK);
            let (node, main) = MainOutput::new(rate.into(), 1.0);
            main.keep(Arc::clone(&recent));
            let ids: Vec<_> = (1..=sources.len() as u32).map(NodeId).collect();
            let mut nodes: Vec<_> = ids.iter().map(|id| (*id, Vec::new())).collect();
            nodes.push((NodeId(0), ids.clone()));
            let spec = GraphSpec {
                nodes,
                output: NodeId(0),
            };
            let plan = compile(&spec, BLOCK).unwrap();
            let mut added: Vec<(NodeId, Box<dyn Node>)> = ids.into_iter().zip(sources).collect();
            added.push((NodeId(0), Box::new(node)));
            controller.submit(plan, added).unwrap();
            engine.render(&mut [], &mut []);
            Self {
                engine,
                _controller: controller,
                recent,
                main,
                sent: Vec::new(),
            }
        }

        fn run(&mut self, frames: usize) {
            let mut done = 0;
            while done < frames {
                let length = BLOCK.min(frames - done);
                let (mut left, mut right) = ([9.0; BLOCK], [9.0; BLOCK]);
                let (left, right) = (&mut left[..length], &mut right[..length]);
                assert_eq!(heap_calls(|| self.engine.render(left, right)), 0);
                self.sent
                    .extend(left.iter().zip(right.iter()).map(|(l, r)| [*l, *r]));
                done += length;
            }
        }

        /// What is kept, as bits.
        fn kept(&self) -> Vec<[u32; 2]> {
            let span = self.recent.freeze();
            span.map(|place| self.recent.frame(place).map(f32::to_bits))
                .collect()
        }
    }

    fn bits(frames: &[[f32; 2]]) -> Vec<[u32; 2]> {
        frames.iter().map(|frame| frame.map(f32::to_bits)).collect()
    }

    #[test]
    fn what_is_kept_is_what_was_sent_sample_for_sample() {
        let recent = Recent::new(RATE);
        let mut rig = Rig::new(
            RATE,
            vec![noise(1, 0.7).0, noise(2, 0.7).0],
            Arc::clone(&recent),
        );
        rig.run(1_000);
        // Also while the volume glides, and while the safety net bends the peaks.
        rig.main.set_gain(1.6);
        rig.run(2_000);
        assert!(rig.sent.iter().flatten().any(|sample| sample.abs() > 0.9));
        assert!(rig.kept() == bits(&rig.sent));
    }

    #[test]
    fn the_metronome_is_heard_but_not_kept() {
        let recent = Recent::new(RATE);
        let click = Guide::new(noise(9, 0.5).0, Arc::clone(&recent));
        let (music, level) = noise(1, 0.4);
        let mut with = Rig::new(RATE, vec![Box::new(click), music], Arc::clone(&recent));
        with.run(1_000);
        let mut without = Rig::new(RATE, vec![noise(1, 0.4).0], Recent::new(RATE));
        without.run(1_000);
        assert!(bits(&with.sent) != bits(&without.sent));
        assert!(with.kept() == bits(&without.sent));
        drop(level);
    }

    #[test]
    fn the_ring_stands_still_in_silence_but_keeps_a_rest() {
        let recent = Recent::new(RATE);
        let (music, level) = noise(1, 0.5);
        let mut rig = Rig::new(RATE, vec![music], Arc::clone(&recent));
        let rate = RATE as usize;
        let set = |to: f32| level.store(to.to_bits(), Ordering::Relaxed);
        // Nothing is kept before anything has sounded.
        set(0.0);
        rig.run(rate);
        assert!(rig.kept().is_empty());
        recent.resume();
        rig.sent.clear();
        set(0.5);
        rig.run(1_280);
        // A rest of a second stays as long as it was.
        set(0.0);
        rig.run(375 * BLOCK);
        set(0.5);
        rig.run(1_280);
        assert!(rig.kept() == bits(&rig.sent));
        recent.resume();
        // A minute of silence adds two seconds at most.
        let before = rig.sent.len();
        set(0.0);
        rig.run(60 * rate);
        let added = rig.kept().len() - before;
        assert!((2 * rate - BLOCK..=2 * rate).contains(&added), "{added}");
    }

    #[test]
    fn a_frozen_ring_does_not_change_and_carries_on_afterwards() {
        let recent = Recent::new(RATE);
        let mut rig = Rig::new(RATE, vec![noise(1, 0.5).0], Arc::clone(&recent));
        rig.run(640);
        let before = rig.kept();
        rig.run(640);
        assert!(rig.kept() == before);
        recent.resume();
        rig.run(640);
        assert_eq!(rig.kept().len(), 1_280);
    }

    #[test]
    fn it_holds_the_last_two_minutes_in_under_50_mb() {
        assert!(Recent::new(RATE).bytes() <= 50_000_000);
        // A low rate, so that going round the ring is quick.
        let recent = Recent::new(1_000);
        let mut rig = Rig::new(1_000, vec![noise(1, 0.5).0], Arc::clone(&recent));
        rig.run(200_000);
        let kept = rig.kept();
        assert_eq!(kept.len(), 120_000);
        assert!(kept == bits(&rig.sent[80_000..]));
    }

    #[test]
    fn a_part_plays_again_once_and_exactly() {
        let recent = Recent::new(RATE);
        let (music, level) = noise(1, 0.5);
        let mut rig = Rig::new(RATE, vec![music], Arc::clone(&recent));
        rig.run(4_096);
        let first = rig.sent.clone();
        recent.freeze();
        level.store(0.0_f32.to_bits(), Ordering::Relaxed);
        rig.sent.clear();
        recent.play(1_000..2_000);
        rig.run(1_280);
        // It fades over 3 ms at each end, which is 144 samples.
        assert!(bits(&rig.sent[143..857]) == bits(&first[1_143..1_857]));
        assert!(rig.sent[0][0].abs() < first[1_000][0].abs() / 100.0 + 0.000_1);
        assert!(rig.sent[1_000..].iter().all(|frame| *frame == [0.0; 2]));
        assert_eq!(recent.playing_at(), None);
        // A stop fades out, and does not cut.
        rig.sent.clear();
        recent.play(0..4_000);
        rig.run(512);
        assert_eq!(recent.playing_at(), Some(512));
        recent.stop();
        rig.run(512);
        assert!(rig.sent[512..655].iter().any(|frame| *frame != [0.0; 2]));
        assert!(rig.sent[656..].iter().all(|frame| *frame == [0.0; 2]));
        assert_eq!(recent.playing_at(), None);
        // Resuming stops it too.
        recent.play(0..4_000);
        recent.resume();
        rig.sent.clear();
        rig.run(512);
        assert!(rig.sent.iter().all(|frame| *frame == [0.0; 2]));
    }

    /// A device that closes and opens again gets a new main output, with the same ring.
    #[test]
    fn a_part_that_was_played_does_not_play_again_by_itself() {
        let recent = Recent::new(RATE);
        let mut rig = Rig::new(RATE, vec![noise(1, 0.5).0], Arc::clone(&recent));
        rig.run(2_048);
        recent.freeze();
        // One that was asked for while nothing ran is played.
        recent.play(0..1_000);
        let mut next = Rig::new(RATE, vec![noise(1, 0.0).0], Arc::clone(&recent));
        next.run(1_280);
        assert!(next.sent.iter().any(|frame| *frame != [0.0; 2]));
        let mut after = Rig::new(RATE, vec![noise(1, 0.0).0], Arc::clone(&recent));
        after.run(1_280);
        assert!(after.sent.iter().all(|frame| *frame == [0.0; 2]));
        assert_eq!(recent.playing_at(), None);
    }

    #[test]
    fn resuming_while_a_part_plays_fades_it_out() {
        let recent = Recent::new(RATE);
        let (music, level) = noise(1, 0.5);
        let mut rig = Rig::new(RATE, vec![music], Arc::clone(&recent));
        rig.run(4_096);
        recent.freeze();
        level.store(0.0_f32.to_bits(), Ordering::Relaxed);
        recent.play(0..4_000);
        rig.run(512);
        recent.resume();
        rig.sent.clear();
        rig.run(512);
        // The fade is 144 samples, which is more than one block.
        assert!(rig.sent[BLOCK..143].iter().any(|frame| *frame != [0.0; 2]));
        assert!(rig.sent[144..].iter().all(|frame| *frame == [0.0; 2]));
    }

    #[test]
    fn a_device_that_opens_again_at_another_rate_does_not_wipe_it() {
        let recent = Recent::new(48_000);
        let run = |rate: u32, seed: u32, level: f32| {
            let mut rig = Rig::new(rate, vec![noise(seed, level).0], Arc::clone(&recent));
            rig.run(1_280);
            rig.sent
        };
        let mut heard = run(44_100, 1, 0.5);
        assert_eq!(recent.sample_rate(), 44_100);
        // A device is first asked for 48 kHz, and only then says what it runs at.
        run(48_000, 2, 0.0);
        heard.extend(run(44_100, 3, 0.5));
        let kept = |recent: &Recent| {
            let span = recent.freeze();
            let kept: Vec<_> = span.map(|place| recent.frame(place)).collect();
            recent.resume();
            bits(&kept)
        };
        assert!(kept(&recent) == bits(&heard));
        assert_eq!(recent.sample_rate(), 44_100);
        // Sound at another rate starts afresh.
        let other = run(48_000, 4, 0.5);
        assert!(kept(&recent) == bits(&other));
        assert_eq!(recent.sample_rate(), 48_000);
    }

    /// A conductor is the only node before the main output, which notes bar lines.
    fn conducted(bar: i64) -> (Rig, ConductorControls) {
        let recent = Recent::new(RATE);
        let (conductor, controls) = Conductor::new(RATE.into());
        controls.keep_bar_lines(Arc::clone(&recent), bar);
        // The conductor is silent, so the noise makes the ring move even while stopped.
        let rig = Rig::new(RATE, vec![Box::new(conductor), noise(1, 0.5).0], recent);
        (rig, controls)
    }

    #[test]
    fn bar_lines_of_the_song_are_noted() {
        // A bar of 1,000 ticks at 10 samples a tick.
        let (mut rig, mut controls) = conducted(1_000);
        rig.run(1_280);
        assert!(rig.recent.bars(0..u64::MAX).is_empty());
        controls.set_tempo(10.0).unwrap();
        controls.set_range(1 << 40, None).unwrap();
        controls.play_from(0).unwrap();
        controls.commit();
        rig.run(25_600);
        let bars = rig.recent.bars(0..u64::MAX);
        assert_eq!(bars, [(1_280, false), (11_280, true), (21_280, true)]);
        // The line after a stop is not a whole bar after the one before.
        controls.stop().unwrap();
        controls.commit();
        rig.run(2_560);
        controls.play_from(0).unwrap();
        controls.commit();
        rig.run(12_800);
        let after = rig.recent.bars(21_281..u64::MAX);
        assert_eq!(
            after.iter().map(|bar| bar.1).collect::<Vec<_>>(),
            [false, true]
        );
    }
}
