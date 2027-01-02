//! Keeps several players in time with each other.
//!
//! Each player has its own queue of messages. If "play" were sent to two of them while a
//! block is being made, one could start a block later than the other. So messages to a
//! player with a conductor wait until [`ConductorControls::commit`]. The [`Conductor`] runs
//! before every player, and decides once for all of them which commits count in this block
//! and how far the song has got.
//!
//! The way through a song has jumps, because a part of it can repeat. A [`Course`] follows
//! that way. The conductor and every player each have one, and they do the same sums, so
//! that all of them jump and stop on the same sample.

use std::ops::Range;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering, fence};
use std::sync::{Arc, OnceLock};

use crate::live::Starts;
use crate::nodes::check_sample_rate;
use crate::plan::{Node, Stereo, StereoMut};
use crate::player::{BlockClock, Place, PlayerBusy};
use crate::spsc::{Consumer, Producer, channel};

const MESSAGE_QUEUE: usize = 64;
/// The published position while stopped.
const STOPPED: i64 = -1;

/// The part of a song that is played, in ticks from the start of the song.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Span {
    /// Playing stops here.
    end: i64,
    repeat: Option<Repeat>,
}

/// Whoever reaches the end of this goes back to its start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Repeat {
    pub(crate) start: i64,
    pub(crate) end: i64,
}

impl Repeat {
    /// Above 0, because [`Span::new`] checks it.
    pub(crate) fn length(&self) -> i64 {
        self.end.saturating_sub(self.start)
    }
}

impl Default for Span {
    /// It never ends.
    fn default() -> Self {
        Self {
            end: i64::MAX,
            repeat: None,
        }
    }
}

impl Span {
    /// `None` if this makes no sense.
    pub(crate) fn new(end: i64, repeat: Option<Range<i64>>) -> Option<Self> {
        let repeat = repeat.map(|Range { start, end }| Repeat { start, end });
        let fits = repeat.is_none_or(|r| r.start >= 0 && r.start < r.end && r.end <= end);
        (end > 0 && fits).then_some(Self { end, repeat })
    }

    pub(crate) fn end(&self) -> i64 {
        self.end
    }

    pub(crate) fn repeat(&self) -> Option<Repeat> {
        self.repeat
    }

    /// Where someone who starts here jumps back or stops.
    pub(crate) fn edge_after(&self, tick: i64) -> i64 {
        let repeat = self.repeat.filter(|repeat| tick < repeat.end);
        repeat.map_or(self.end, |repeat| repeat.end)
    }
}

/// Turns ticks into samples, from a fixed starting point so that rounding never
/// adds up. Everything happens on the sample nearest to its exact time.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Timing {
    /// The place in ticks when this timing began.
    start: f64,
    /// Samples played since then.
    elapsed: i64,
    samples_per_tick: f64,
}

impl Timing {
    /// The sample on which something happens, counted like `elapsed`.
    fn sample(&self, ticks: f64) -> i64 {
        ((ticks - self.start) * self.samples_per_tick).round() as i64
    }

    fn now(&self) -> f64 {
        self.start + self.elapsed as f64 / self.samples_per_tick
    }
}

/// The way through a song since Play. Real-time safe.
///
/// It measures along a line without jumps: at first this is the place in the song, and
/// each time that the song jumps back, `back` grows by as much.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Course {
    /// Which Play this belongs to.
    play: u64,
    timing: Timing,
    /// The timing before the last change of tempo. Until more samples are played, only
    /// this knows which events are done, because the new one could round differently.
    before: Option<Timing>,
    /// Where Play began.
    from: i64,
    /// How far it has jumped back in all.
    back: i64,
    /// How often it has jumped back.
    pass: i64,
    /// The same, since the part that repeats last changed.
    turns: i64,
    /// Whether it jumps back at the end of the part that repeats. It does not if it began
    /// after that, or if that end was moved to before this place.
    looping: bool,
}

impl Course {
    /// Playing starts at `from`, after a count of this many ticks.
    pub(crate) fn new(
        play: u64,
        from: i64,
        count: i64,
        samples_per_tick: f64,
        span: &Span,
    ) -> Self {
        Self {
            play,
            timing: Timing {
                start: from as f64 - count as f64,
                elapsed: 0,
                samples_per_tick,
            },
            before: None,
            from,
            back: 0,
            pass: 0,
            turns: 0,
            looping: span.repeat.is_some_and(|repeat| from < repeat.end),
        }
    }

    pub(crate) fn play(&self) -> u64 {
        self.play
    }

    pub(crate) fn from(&self) -> i64 {
        self.from
    }

    /// How many samples of the count before the song are left. 0 once the song plays.
    pub(crate) fn count_left(&self) -> usize {
        // On the line without jumps, only the start itself is here.
        let sample = self.timing.sample(self.from as f64);
        let left = sample.saturating_sub(self.timing.elapsed);
        usize::try_from(left.max(0)).unwrap_or(usize::MAX)
    }

    /// The first of the places that are this many ticks apart, counted from the start of the
    /// song, that is not over yet. One counts if it was at most `late` samples ago.
    pub(crate) fn next_of(&self, every: i64, late: i64) -> i64 {
        let mut tick = (self.timing.now() / every as f64).floor() as i64;
        tick = tick.saturating_mul(every);
        let elapsed = self.timing.elapsed.saturating_sub(late);
        // What was before the count began never counts.
        while (tick as f64) < self.timing.start || self.timing.sample(tick as f64) < elapsed {
            tick = tick.saturating_add(every);
        }
        tick
    }

    /// Changes the tempo and the part that is played, but not the place.
    pub(crate) fn change(&mut self, old: &Span, new: &Span, samples_per_tick: f64) {
        if self.timing.samples_per_tick != samples_per_tick {
            self.before = Some(self.judge());
            self.timing = Timing {
                start: self.timing.now(),
                elapsed: 0,
                samples_per_tick,
            };
        }
        let old_end = old.repeat.filter(|_| self.looping).map(|r| r.end);
        self.looping = new.repeat.is_some_and(|repeat| {
            // It may be about to jump on this very sample.
            old_end == Some(repeat.end) || {
                let judge = self.judge();
                let end = self.on_line(repeat.end);
                // During a count, the place is still before the start.
                end > self.from as f64 && judge.sample(end) > judge.elapsed
            }
        });
        if old.repeat != new.repeat {
            self.turns = 0;
        }
    }

    /// The timing that decided what was played until now.
    fn judge(&self) -> Timing {
        match self.before {
            Some(before) if self.timing.elapsed == 0 => before,
            _ => self.timing,
        }
    }

    /// A place in the song, on the line without jumps.
    fn on_line(&self, tick: i64) -> f64 {
        // Decimals this large stay exact for thousands of years of playing.
        self.back.saturating_add(tick) as f64
    }

    /// Whether something here in the song is over, or was left out because Play began
    /// after it.
    pub(crate) fn is_past(&self, tick: i64) -> bool {
        let judge = self.judge();
        self.back.saturating_add(tick) < self.from
            || judge.sample(self.on_line(tick)) < judge.elapsed
    }

    /// How many samples away a place in the song is. It is 0 if that is in the past.
    pub(crate) fn wait(&self, tick: i64) -> usize {
        let sample = self.timing.sample(self.on_line(tick));
        let wait = sample.saturating_sub(self.timing.elapsed);
        usize::try_from(wait.max(0)).unwrap_or(usize::MAX)
    }

    /// The same for a place on the line without jumps.
    pub(crate) fn wait_on_line(&self, at: i64) -> usize {
        self.wait(at.saturating_sub(self.back))
    }

    /// How far it has jumped back in all.
    pub(crate) fn back(&self) -> i64 {
        self.back
    }

    /// The next place that is a multiple of `step`, or here if this is one. The start of the
    /// part that repeats counts too. On the line without jumps.
    pub(crate) fn next_line(&self, span: &Span, step: i64) -> i64 {
        let step = step.max(1);
        // Nothing in a count counts, also where rounding puts it just short of a bar line.
        let now = (self.timing.now() - self.back as f64).floor() as i64;
        let now = now.max(self.from.saturating_sub(self.back));
        let before = now.div_euclid(step).saturating_mul(step);
        let after = before.saturating_add(step);
        let repeat = span.repeat.filter(|_| self.looping);
        let (start, end) = repeat.map_or((after, after), |repeat| (repeat.start, repeat.end));
        let coming = [before, start, end].into_iter();
        let coming = coming.filter(|tick| !self.is_past(*tick));
        self.back.saturating_add(coming.fold(after, i64::min))
    }

    /// The last such place that is not after this one, which must be here.
    pub(crate) fn line_before(&self, span: &Span, step: i64, at: i64) -> i64 {
        let step = step.max(1);
        let tick = at.saturating_sub(self.back);
        let line = tick.div_euclid(step).saturating_mul(step);
        let repeat = span.repeat.filter(|_| self.looping);
        let start = repeat.map(|repeat| repeat.start);
        let start = start.filter(|start| (line..=tick).contains(start));
        self.back.saturating_add(start.unwrap_or(line))
    }

    /// The place where it next jumps back or stops.
    pub(crate) fn edge(&self, span: &Span) -> i64 {
        let repeat = span.repeat.filter(|_| self.looping);
        repeat.map_or(span.end, |repeat| repeat.end)
    }

    /// Call this at the [`edge`](Self::edge). Returns whether the song goes on.
    pub(crate) fn pass_edge(&mut self, span: &Span) -> bool {
        let Some(repeat) = span.repeat.filter(|_| self.looping) else {
            return false;
        };
        self.back = self.back.saturating_add(repeat.length());
        self.pass = self.pass.saturating_add(1);
        self.turns = self.turns.saturating_add(1);
        true
    }

    /// Moves on. There must be no [`edge`](Self::edge) before that.
    pub(crate) fn advance(&mut self, frames: usize) {
        self.timing.elapsed = self.timing.elapsed.saturating_add_unsigned(frames as u64);
    }

    /// Moves on through every edge, as a player does. Returns whether the song goes on.
    fn advance_through(&mut self, frames: usize, span: &Span) -> bool {
        // Nothing repeats or ends during the count.
        let count = self.count_left().min(frames);
        self.advance(count);
        let mut left = frames.saturating_sub(count);
        if left == 0 {
            return true;
        }
        // The part that repeats lasts at least one sample, so this limit is only reached if
        // the players refused it.
        for _ in 0..=frames {
            let wait = self.wait(self.edge(span));
            if wait >= left {
                break;
            }
            self.advance(wait);
            left = left.saturating_sub(wait);
            if !self.pass_edge(span) {
                return false;
            }
        }
        self.advance(left);
        true
    }

    /// Ticks since the song started, through every jump. Below 0 during the count.
    pub(crate) fn total(&self) -> f64 {
        self.timing.now() - self.from as f64
    }

    /// The place in the song now, without rounding. It may be just before something that
    /// happens on this sample.
    pub(crate) fn tick(&self) -> f64 {
        self.timing.now() - self.back as f64
    }

    /// The same for this many samples ago. Just after a jump, it can be a little before the
    /// start of the part that repeats, because the song jumps on a whole sample.
    pub(crate) fn tick_ago(&self, ago: usize) -> f64 {
        let elapsed = self.timing.elapsed.saturating_sub_unsigned(ago as u64);
        let timing = Timing {
            elapsed,
            ..self.timing
        };
        timing.now() - self.back as f64
    }

    pub(crate) fn samples_per_tick(&self) -> f64 {
        self.timing.samples_per_tick
    }

    /// The place at this many ticks since Play. That may be a little before or after now.
    pub(crate) fn place(&self, total: f64, span: &Span) -> Place {
        if total < 0.0 {
            // The song waits at its start during the count.
            return Place {
                tick: self.from.clamp(0, span.end),
                total: total.round() as i64,
                pass: 0,
            };
        }
        let tick = total + self.from as f64 - self.back as f64;
        let place = |tick: f64, pass| Place {
            tick: (tick.round() as i64).clamp(0, span.end),
            total: total.round() as i64,
            pass,
        };
        let Some(repeat) = span.repeat.filter(|_| self.looping) else {
            return place(tick, self.pass);
        };
        let length = repeat.length() as f64;
        // It came from before the part that repeats if it has not jumped more often.
        let turns = ((tick - repeat.start as f64) / length).floor();
        let turns = turns.max(-(self.turns as f64));
        let pass = self.pass.saturating_add(turns as i64);
        let place = place(tick - turns * length, pass);
        if place.tick < repeat.end {
            return place;
        }
        // Rounding can reach the end, which is the start.
        Place {
            tick: repeat.start,
            pass: pass.saturating_add(1),
            ..place
        }
    }

    /// Where the song is now.
    pub(crate) fn position(&self, span: &Span) -> i64 {
        self.place(self.total(), span).tick
    }

    /// Where the song was this many samples ago, for a device, or `None` if it had ended.
    /// Unlike a [`place`](Self::place), this jumps on the sample where the song does. There
    /// must have been no edge since.
    pub(crate) fn heard(&self, ago: usize, span: &Span) -> Option<f64> {
        let elapsed = self.timing.elapsed.saturating_sub_unsigned(ago as u64);
        let timing = Timing {
            elapsed,
            ..self.timing
        };
        let repeat = span.repeat.filter(|_| self.looping);
        if timing.sample(self.on_line(self.edge(span))) <= elapsed {
            return repeat.map(|repeat| repeat.start as f64);
        }
        // It can jump on a sample just before the exact time.
        let first = repeat.filter(|_| self.turns > 0).map_or(0, |r| r.start);
        Some((timing.now() - self.back as f64).max(first as f64))
    }
}

/// A [`Course`] that one node writes and others read later in the same block.
#[derive(Default)]
struct SharedCourse([AtomicU64; 12]);

impl SharedCourse {
    fn set(&self, course: Option<&Course>) {
        let words = course.map_or([0; 12], |course| {
            let before = course.before.unwrap_or(Timing {
                // Never the speed of a real one.
                samples_per_tick: 0.0,
                ..course.timing
            });
            [
                1 | u64::from(course.looping) << 1,
                course.play,
                course.timing.start.to_bits(),
                course.timing.elapsed as u64,
                course.timing.samples_per_tick.to_bits(),
                before.start.to_bits(),
                before.elapsed as u64,
                before.samples_per_tick.to_bits(),
                course.from as u64,
                course.back as u64,
                course.pass as u64,
                course.turns as u64,
            ]
        });
        for (shared, word) in self.0.iter().zip(words) {
            // Relaxed: the graph makes sure that the nodes that read these run later.
            shared.store(word, Ordering::Relaxed);
        }
    }

    /// `None` while stopped.
    fn get(&self) -> Option<Course> {
        // Relaxed: as in `set`.
        let words = self.0.each_ref().map(|word| word.load(Ordering::Relaxed));
        let [
            flags,
            play,
            start,
            elapsed,
            speed,
            old_start,
            old_elapsed,
            old_speed,
            from,
            back,
            pass,
            turns,
        ] = words;
        let timing = |start, elapsed, speed| Timing {
            start: f64::from_bits(start),
            elapsed: elapsed as i64,
            samples_per_tick: f64::from_bits(speed),
        };
        let before = timing(old_start, old_elapsed, old_speed);
        (flags & 1 != 0).then_some(Course {
            play,
            timing: timing(start, elapsed, speed),
            before: (before.samples_per_tick != 0.0).then_some(before),
            from: from as i64,
            back: back as i64,
            pass: pass as i64,
            turns: turns as i64,
            looping: flags & 2 != 0,
        })
    }
}

/// A [`Place`] that the conductor writes at any time, and that another thread can read whole.
#[derive(Default)]
struct SharedPlace {
    /// Odd while the rest is being written. It goes up by 2 each time.
    version: AtomicU64,
    /// 0 while stopped.
    playing: AtomicU64,
    tick: AtomicI64,
    total: AtomicI64,
    pass: AtomicI64,
}

impl SharedPlace {
    /// Never waits. Only one thread may call this. Real-time safe.
    fn set(&self, place: Option<Place>) {
        // Relaxed: only this thread writes it.
        let version = self.version.load(Ordering::Relaxed);
        self.version
            .store(version.wrapping_add(1), Ordering::Relaxed);
        // With this fence, whoever reads any of what follows also finds that the version
        // changed.
        fence(Ordering::Release);
        self.playing
            .store(u64::from(place.is_some()), Ordering::Relaxed);
        if let Some(Place { tick, total, pass }) = place {
            self.tick.store(tick, Ordering::Relaxed);
            self.total.store(total, Ordering::Relaxed);
            self.pass.store(pass, Ordering::Relaxed);
        }
        // Release: whoever finds this version sees all of the above.
        self.version
            .store(version.wrapping_add(2), Ordering::Release);
    }

    /// `None` while stopped, or if it was being written each time that this looked. Not for the
    /// audio thread.
    fn get(&self) -> Option<Place> {
        for _ in 0..1_000 {
            // Acquire pairs with the last store in `set`.
            let version = self.version.load(Ordering::Acquire);
            let playing = self.playing.load(Ordering::Relaxed) != 0;
            let place = Place {
                tick: self.tick.load(Ordering::Relaxed),
                total: self.total.load(Ordering::Relaxed),
                pass: self.pass.load(Ordering::Relaxed),
            };
            // Acquire pairs with the fence in `set`, so that the next load finds any change.
            fence(Ordering::Acquire);
            if version % 2 == 0 && self.version.load(Ordering::Relaxed) == version {
                return playing.then_some(place);
            }
            std::hint::spin_loop();
        }
        None
    }
}

/// What the conductor and its players share.
pub(crate) struct Beat {
    /// How many times `commit` was called.
    committed: AtomicU64,
    /// How many of those count in this block.
    counted: AtomicU64,
    /// Where the song is at the start of this block.
    course: SharedCourse,
    /// Where the song is at the end of the last block, for the interface.
    position: AtomicI64,
    /// The same, with how it got there.
    place: SharedPlace,
    /// The last Play that reached the end of the song. The first is number 1.
    ended: AtomicU64,
    /// The last Play whose count is over.
    started: AtomicU64,
    /// Live notes that have started since the beginning, sent through the players' controls.
    notes: Starts,
    /// The same for the queue that some player listens to.
    heard: OnceLock<Starts>,
    /// See [`BlockClock`].
    nanos: Arc<AtomicU64>,
}

impl Beat {
    /// The commit that messages sent now belong to.
    pub(crate) fn next_commit(&self) -> u64 {
        // Relaxed: only the thread that sends messages changes this.
        self.committed.load(Ordering::Relaxed).saturating_add(1)
    }

    /// Messages of this commit and those before it count. Only for nodes that run after the
    /// conductor.
    pub(crate) fn counted(&self) -> u64 {
        // Relaxed: the graph makes sure that a node sees what the ones it reads wrote.
        self.counted.load(Ordering::Relaxed)
    }

    /// Where the song is at the start of this block, or `None` while stopped. Only for nodes
    /// that run after the conductor.
    pub(crate) fn course(&self) -> Option<Course> {
        self.course.get()
    }

    pub(crate) fn nanos(&self) -> &Arc<AtomicU64> {
        &self.nanos
    }

    /// For the controls of a player, which has sent a live note that starts.
    pub(crate) fn note_started(&self) {
        self.notes.add();
    }

    /// How many live notes have started so far.
    fn notes_started(&self) -> u64 {
        let heard = self.heard.get().map_or(0, Starts::count);
        self.notes.count().wrapping_add(heard)
    }
}

enum Message {
    Play {
        from: i64,
        /// How many ticks to wait before that.
        count: i64,
        /// Counted from 1.
        play: u64,
    },
    /// Waits for a live note, and then plays.
    Wait {
        from: i64,
        play: u64,
    },
    Stop,
    /// In samples for each tick.
    Tempo(f64),
    Range(Span),
}

/// Controls a [`Conductor`] from another thread. Use it on the thread that also controls the
/// players.
pub struct ConductorControls {
    /// Each with the commit it belongs to.
    messages: Producer<(u64, Message)>,
    beat: Arc<Beat>,
    /// How many times Play was sent.
    plays: u64,
}

impl ConductorControls {
    /// Everything sent to the players and the conductor since the last call takes effect
    /// together, in the next block.
    pub fn commit(&mut self) {
        // Release: whoever sees this commit also sees every message sent before it.
        self.beat.committed.fetch_add(1, Ordering::Release);
    }

    /// Starts here, in ticks from the start of the song. Players start with
    /// [`play_from`](crate::player::PlayerControls::play_from).
    pub fn play_from(&mut self, tick: i64) -> Result<(), PlayerBusy> {
        self.count_in(tick, 0)
    }

    /// The same, after waiting for as long as `count` ticks last. Players start with
    /// [`count_in`](crate::player::PlayerControls::count_in).
    pub fn count_in(&mut self, tick: i64, count: i64) -> Result<(), PlayerBusy> {
        let play = self.plays.saturating_add(1);
        let (from, count) = (tick.max(0), count.max(0));
        self.send(Message::Play { from, count, play })?;
        self.plays = play;
        Ok(())
    }

    /// Stops, and starts here at the first block after a live note has started. That is a
    /// note from [`PlayerControls::play_live`](crate::player::PlayerControls::play_live) of
    /// any player, or one from the queue that [`hear`](Self::hear) was told of. Notes that
    /// started before this takes effect do not count. Players wait with
    /// [`wait_from`](crate::player::PlayerControls::wait_from).
    pub fn start_on_note(&mut self, tick: i64) -> Result<(), PlayerBusy> {
        let play = self.plays.saturating_add(1);
        let from = tick.max(0);
        self.send(Message::Wait { from, play })?;
        self.plays = play;
        Ok(())
    }

    /// Lets the notes of this queue end a wait too. Only the first call counts.
    pub fn hear(&mut self, starts: Starts) {
        let _ = self.beat.heard.set(starts);
    }

    pub fn stop(&mut self) -> Result<(), PlayerBusy> {
        self.send(Message::Stop)
    }

    /// Changes the tempo. The place in the song stays the same. Every player's pattern
    /// must change to the same tempo in the same commit. Ignores anything but a positive
    /// number.
    pub fn set_tempo(&mut self, samples_per_tick: f64) -> Result<(), PlayerBusy> {
        if samples_per_tick > 0.0 && samples_per_tick.is_finite() {
            self.send(Message::Tempo(samples_per_tick))
        } else {
            Ok(())
        }
    }

    /// The same `end` and `repeat` as in every player's pattern, which must change in the
    /// same commit. The place in the song stays the same. Ignores a range that no pattern
    /// can have. Until there is one, the song does not end.
    pub fn set_range(&mut self, end: i64, repeat: Option<Range<i64>>) -> Result<(), PlayerBusy> {
        match Span::new(end, repeat) {
            Some(span) => self.send(Message::Range(span)),
            None => Ok(()),
        }
    }

    /// Whether this many more messages can be sent now.
    pub fn has_room(&self, messages: usize) -> bool {
        self.messages.has_room(messages)
    }

    /// Where the song is, in ticks from its start, or `None` while stopped.
    pub fn position(&self) -> Option<i64> {
        // Relaxed: this value stands alone.
        let position = self.beat.position.load(Ordering::Relaxed);
        (position != STOPPED).then_some(position)
    }

    /// The same, with how the song got there. `None` also if the conductor changes it each time
    /// that this looks, which should never happen.
    pub fn place(&self) -> Option<Place> {
        self.beat.place.get()
    }

    /// Whether the song has started since the last Play, because the count before it is over.
    pub fn has_started(&self) -> bool {
        // Relaxed: this value stands alone.
        self.plays > 0 && self.beat.started.load(Ordering::Relaxed) == self.plays
    }

    /// Whether the song has reached its end since the last [`play_from`](Self::play_from).
    pub fn has_ended(&self) -> bool {
        // Relaxed: this value stands alone.
        self.plays > 0 && self.beat.ended.load(Ordering::Relaxed) == self.plays
    }

    /// For telling every player at once when each block will be heard.
    pub fn block_clock(&self) -> BlockClock {
        BlockClock::new(Arc::clone(&self.beat.nanos))
    }

    pub(crate) fn beat(&self) -> &Arc<Beat> {
        &self.beat
    }

    fn send(&mut self, message: Message) -> Result<(), PlayerBusy> {
        let message = (self.beat.next_commit(), message);
        self.messages.push(message).map_err(|_| PlayerBusy)
    }
}

/// A silent node that every player reads from, so that it always runs first. At the start of
/// a block it decides, once for all of them, which messages count and what time it is.
///
/// **Never drop this on the audio thread**, because that frees memory.
pub struct Conductor {
    messages: Consumer<(u64, Message)>,
    /// A message that belongs to a later commit.
    waiting: Option<(u64, Message)>,
    beat: Arc<Beat>,
    /// `None` while stopped.
    course: Option<Course>,
    /// While waiting for a note: where to start, which Play this is, and how many notes had
    /// started when the wait began.
    waits: Option<(i64, u64, u64)>,
    span: Span,
    /// Time stands still until this is known.
    samples_per_tick: Option<f64>,
}

impl Conductor {
    /// # Panics
    ///
    /// Panics unless the sample rate is a positive number.
    // A conductor without controls could never start.
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64) -> (Conductor, ConductorControls) {
        check_sample_rate(sample_rate);
        let (messages_in, messages_out) = channel(MESSAGE_QUEUE);
        let beat = Arc::new(Beat {
            committed: AtomicU64::new(0),
            counted: AtomicU64::new(0),
            course: SharedCourse::default(),
            position: AtomicI64::new(STOPPED),
            place: SharedPlace::default(),
            ended: AtomicU64::new(0),
            started: AtomicU64::new(0),
            notes: Starts::default(),
            heard: OnceLock::new(),
            nanos: Arc::default(),
        });
        let conductor = Conductor {
            messages: messages_out,
            waiting: None,
            beat: Arc::clone(&beat),
            course: None,
            waits: None,
            span: Span::default(),
            samples_per_tick: None,
        };
        let controls = ConductorControls {
            messages: messages_in,
            beat,
            plays: 0,
        };
        (conductor, controls)
    }

    fn read_messages(&mut self, counted: u64) {
        // The limit stops a busy sender from holding up the sound. One may be waiting.
        for _ in 0..=MESSAGE_QUEUE {
            let Some((commit, message)) = self.waiting.take().or_else(|| self.messages.pop())
            else {
                return;
            };
            if commit > counted {
                self.waiting = Some((commit, message));
                return;
            }
            match message {
                Message::Play { from, count, play } => {
                    self.waits = None;
                    let speed = self.samples_per_tick.unwrap_or(1.0);
                    self.course = Some(Course::new(play, from, count, speed, &self.span));
                }
                Message::Wait { from, play } => {
                    self.course = None;
                    self.waits = Some((from, play, self.beat.notes_started()));
                }
                Message::Stop => (self.course, self.waits) = (None, None),
                Message::Tempo(speed) => {
                    match (&mut self.course, self.samples_per_tick) {
                        (Some(course), Some(_)) => course.change(&self.span, &self.span, speed),
                        // Time stood still until now.
                        (Some(course), None) => {
                            let count = -course.total() as i64;
                            *course =
                                Course::new(course.play, course.from, count, speed, &self.span);
                        }
                        (None, _) => {}
                    }
                    self.samples_per_tick = Some(speed);
                }
                Message::Range(span) => {
                    if let Some(course) = &mut self.course {
                        course.change(&self.span, &span, course.samples_per_tick());
                    }
                    self.span = span;
                }
            }
        }
    }
}

impl Node for Conductor {
    fn process(&mut self, _inputs: &[Stereo<'_>], output: StereoMut<'_>) {
        let frames = output.left.len().min(output.right.len());
        output.left.fill(0.0);
        output.right.fill(0.0);
        // Acquire pairs with the release in `commit`. A player runs after this node, so it
        // also sees every message that was sent before the commit.
        let counted = self.beat.committed.load(Ordering::Acquire);
        self.read_messages(counted);
        if let Some((from, play, before)) = self.waits
            && self.beat.notes_started() != before
        {
            let speed = self.samples_per_tick.unwrap_or(1.0);
            self.course = Some(Course::new(play, from, 0, speed, &self.span));
            self.waits = None;
        }
        // Relaxed: the graph makes sure that the players see this.
        self.beat.counted.store(counted, Ordering::Relaxed);
        self.beat.course.set(self.course.as_ref());
        if let Some(course) = &mut self.course
            && self.samples_per_tick.is_some()
            && !course.advance_through(frames, &self.span)
        {
            // Relaxed: this value stands alone.
            self.beat.ended.store(course.play, Ordering::Relaxed);
            self.course = None;
        }
        if let Some(course) = &self.course
            && course.count_left() == 0
        {
            // Relaxed: this value stands alone.
            self.beat.started.store(course.play, Ordering::Relaxed);
        }
        let place = (self.course.as_ref()).map(|course| course.place(course.total(), &self.span));
        let position = place.map_or(STOPPED, |place| place.tick);
        // Relaxed: this value stands alone.
        self.beat.position.store(position, Ordering::Relaxed);
        self.beat.place.set(place);
    }

    /// Stops the song, but this is not its end.
    fn silence(&mut self) {
        self.course = None;
        self.beat.course.set(None);
        // Relaxed: this value stands alone.
        self.beat.position.store(STOPPED, Ordering::Relaxed);
        self.beat.place.set(None);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::device::{
        Device, DeviceDescriptor, DeviceEvent, DeviceKind, ParameterDescriptor, ParameterId,
        ParameterKind, ProcessConfig, ProcessContext, Tail,
    };
    use crate::engine::tests::heap_calls;
    use crate::nodes::Synth;
    use crate::player::{
        Clicks, LiveAction, LiveKey, LiveNote, Pattern, PatternNote, Place, Played, Player,
        PlayerControls, Sounding,
    };

    const RATE: f64 = 48_000.0;
    const MAX_FRAMES: usize = 4_096;
    const TICKS_PER_QUARTER: i64 = 960;
    const LOOP: i64 = 8 * TICKS_PER_QUARTER;

    /// What a player's device was asked to do.
    #[derive(Default)]
    struct Log {
        samples: usize,
        /// The pitch of each note, and the sample on which it started.
        starts: Vec<(usize, u8)>,
        ends: usize,
        changes: usize,
        /// The sample at which each call began, the tempo and the place.
        times: Vec<(usize, f64, f64, bool)>,
    }

    struct Recorder(Arc<Mutex<Log>>);

    impl Device for Recorder {
        fn descriptor(&self) -> Arc<DeviceDescriptor> {
            Arc::new(DeviceDescriptor {
                id: "test".into(),
                name: "Recorder".into(),
                kind: DeviceKind::Instrument,
                parameters: vec![ParameterDescriptor {
                    id: ParameterId(1),
                    name: "Switch".into(),
                    group: "Controls".into(),
                    main: false,
                    help: None,
                    kind: ParameterKind::Switch { default: false },
                }],
            })
        }

        fn prepare(&mut self, _: &ProcessConfig) {}

        fn process(&mut self, context: ProcessContext<'_>) {
            let mut log = self.0.lock().unwrap();
            let start = log.samples;
            for event in context.events {
                match event.event {
                    DeviceEvent::NoteOn { pitch, .. } => {
                        log.starts.push((start + event.frame, pitch));
                    }
                    DeviceEvent::NoteOff { .. } => log.ends += 1,
                    DeviceEvent::SetParameter { .. } => log.changes += 1,
                    DeviceEvent::Bend { .. }
                    | DeviceEvent::Wheel { .. }
                    | DeviceEvent::Pressure { .. }
                    | DeviceEvent::Join { .. }
                    | DeviceEvent::LetGoKept
                    | DeviceEvent::MoveNote { .. }
                    | DeviceEvent::Cut => {}
                }
            }
            let time = context.transport;
            log.times
                .push((start, time.bpm, time.position, time.playing));
            log.samples += context.output.left.len();
            context.output.left.fill(0.0);
            context.output.right.fill(0.0);
        }

        fn reset(&mut self) {}

        fn latency_samples(&self) -> u32 {
            0
        }

        fn tail(&self) -> Tail {
            Tail::Samples(0)
        }
    }

    struct Member {
        player: Player,
        controls: PlayerControls,
        log: Arc<Mutex<Log>>,
    }

    /// A conductor and its players, run in the order that a graph would.
    struct Group {
        conductor: Conductor,
        controls: ConductorControls,
        members: Vec<Member>,
    }

    impl Group {
        fn new(players: usize) -> Self {
            let (conductor, controls) = Conductor::new(RATE);
            let mut group = Self {
                conductor,
                controls,
                members: Vec::new(),
            };
            for _ in 0..players {
                group.add();
            }
            group
        }

        fn add(&mut self) {
            let log = Arc::<Mutex<Log>>::default();
            let device = Box::new(Recorder(Arc::clone(&log)));
            let (player, controls) =
                Player::with_conductor(RATE, MAX_FRAMES, device, &self.controls);
            self.members.push(Member {
                player,
                controls,
                log,
            });
        }

        fn block(&mut self, frames: usize) {
            let (mut left, mut right) = (vec![9.0; frames], vec![9.0; frames]);
            let mut run = |node: &mut dyn Node| {
                let (left, right) = (&mut left[..], &mut right[..]);
                node.process(&[], StereoMut { left, right });
            };
            run(&mut self.conductor);
            for member in &mut self.members {
                run(&mut member.player);
            }
            assert!(left.iter().chain(&right).all(|sample| *sample == 0.0));
        }

        /// Gives every player its notes, and plays.
        fn play(&mut self, notes: &[PatternNote], bpm: f64) {
            self.controls.set_tempo(speed(bpm)).unwrap();
            self.controls.set_range(LOOP, Some(0..LOOP)).unwrap();
            self.controls.play_from(0).unwrap();
            for member in &mut self.members {
                member.controls.set_pattern(pattern(notes, bpm)).unwrap();
                member.controls.play_from(0, Sounding::default()).unwrap();
            }
            self.controls.commit();
        }
    }

    fn speed(bpm: f64) -> f64 {
        RATE * 60.0 / bpm / TICKS_PER_QUARTER as f64
    }

    fn pattern(notes: &[PatternNote], bpm: f64) -> Pattern {
        Pattern::new(notes, LOOP, Some(0..LOOP), speed(bpm), TICKS_PER_QUARTER).unwrap()
    }

    fn note(pitch: u8, start: i64, length: i64) -> PatternNote {
        PatternNote {
            pitch,
            velocity: 100,
            start,
            length,
        }
    }

    struct Random(u64);

    impl Random {
        fn below(&mut self, limit: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % limit
        }

        fn bpm(&mut self) -> f64 {
            20.0 + self.below(280_000) as f64 / 1_000.0
        }
    }

    /// Every order of the numbers below `count`.
    fn orders(count: usize) -> Vec<Vec<usize>> {
        let mut all = vec![Vec::new()];
        for _ in 0..count {
            all = (all.iter())
                .flat_map(|order| {
                    let left = (0..count).filter(|i| !order.contains(i));
                    left.map(|i| [&order[..], &[i]].concat())
                })
                .collect();
        }
        all
    }

    /// Sends these messages in every order, with a block made at every point between them.
    /// Then nothing may have happened before the commit, and everything on the first sample
    /// after it.
    fn in_every_order(play: bool) {
        type Send = fn(&mut Group);
        let mut messages: Vec<Send> = vec![
            |group| group.controls.set_tempo(speed(90.0)).unwrap(),
            |group| {
                let new = pattern(&[note(72, 0, 100)], 90.0);
                group.members[0].controls.set_pattern(new).unwrap();
            },
            |group| {
                let new = pattern(&[note(84, 0, 50), note(86, 2_000, 50)], 90.0);
                group.members[1].controls.set_pattern(new).unwrap();
            },
        ];
        if play {
            messages.push(|group| group.controls.play_from(0).unwrap());
            messages.push(|group| {
                group.members[0]
                    .controls
                    .play_from(0, Sounding::default())
                    .unwrap()
            });
            messages.push(|group| {
                group.members[1]
                    .controls
                    .play_from(0, Sounding::default())
                    .unwrap()
            });
        }
        // Miri is slow, so it tries one in 41 of the 5,040 ways to send Play. As 41 shares no
        // factor with 5,040, these have every pause, and every message in every place.
        // `scripts/check.sh` tries them all.
        let step = if cfg!(miri) && play { 41 } else { 1 };
        let mut way = 0;
        for order in orders(messages.len()) {
            for pause in 0..=order.len() {
                way += 1;
                if way % step != 0 {
                    continue;
                }
                let mut group = Group::new(2);
                group.play(&[note(60, 0, 100)], 120.0);
                group.block(100);
                for (i, message) in order.iter().enumerate() {
                    if i == pause {
                        group.block(64);
                    }
                    messages[*message](&mut group);
                }
                if pause == order.len() {
                    group.block(64);
                }
                group.controls.commit();
                group.block(32);
                let logs = [0, 1].map(|i| group.members[i].log.lock().unwrap());
                let place = if play {
                    0.0
                } else {
                    164.0 / speed(120.0) / TICKS_PER_QUARTER as f64
                };
                for log in &logs {
                    assert_eq!(log.times.len(), 3, "{order:?} {pause}");
                    let (_, bpm, before, _) = log.times[1];
                    assert!((bpm - 120.0).abs() < 1e-9, "{order:?} {pause}");
                    assert!(before > 0.0);
                    let (at, bpm, position, playing) = log.times[2];
                    assert!(playing && at == 164);
                    assert!((bpm - 90.0).abs() < 1e-9, "{order:?} {pause}");
                    assert!((position - place).abs() < 1e-9, "{order:?} {pause}");
                }
                assert_eq!(logs[0].times[2], logs[1].times[2]);
                if play {
                    assert_eq!(logs[0].starts, [(0, 60), (164, 72)]);
                    assert_eq!(logs[1].starts, [(0, 60), (164, 84)]);
                }
            }
        }
    }

    #[test]
    fn play_takes_effect_together_however_it_is_sent() {
        in_every_order(true);
    }

    #[test]
    fn a_new_tempo_takes_effect_together_however_it_is_sent() {
        in_every_order(false);
    }

    /// Where the song is, as a live note finds it.
    fn place(member: &mut Member) -> Place {
        let last = std::iter::from_fn(|| member.controls.next_played()).last();
        match last {
            Some(Played::Note { place, .. }) => place.unwrap(),
            other => panic!("{other:?}"),
        }
    }

    fn live(key: u64, action: LiveAction) -> LiveNote {
        LiveNote {
            key: LiveKey(key),
            time_nanos: 0,
            action,
        }
    }

    const START: LiveAction = LiveAction::Start {
        pitch: 1,
        velocity: 1,
    };

    #[test]
    fn a_player_that_joins_is_in_time_with_the_rest() {
        let mut random = Random(0x9E37_79B9_7F4A_7C15);
        let rounds = if cfg!(miri) { 5 } else { 1_000 };
        // Miri is slow, so each round is also shorter: fewer samples before the join, and
        // fewer blocks on both sides of it. Some rounds still reach each change of tempo.
        // `scripts/check.sh` plays the full length.
        let (longest, most) = if cfg!(miri) {
            (60_000, 100)
        } else {
            (300_000, 500)
        };
        let mut heard = 0;
        for round in 0..rounds {
            // Notes all over the loop, some of them where it starts and ends.
            let mut notes = vec![note(1, 0, 10), note(2, LOOP - 10, 10)];
            for pitch in 10..40 {
                let start = random.below(LOOP as u64 - 200) as i64;
                notes.push(note(pitch, start, 1 + random.below(200) as i64));
            }
            let mut group = Group::new(1);
            let blocks = [1, 64, 256, 1_000, 4_096];
            let block = if cfg!(miri) {
                // So few rounds would miss some of them by chance.
                blocks[round % 5]
            } else {
                blocks[random.below(5) as usize]
            };
            group.play(&notes, random.bpm());
            let before = 1 + random.below(longest / block as u64);
            // A block of one sample makes this slow, so look at less of the song.
            let before = before.min(most);
            for i in 0..before {
                if i % 97 == 50 {
                    // The tempo may have changed before.
                    let bpm = random.bpm();
                    group.controls.set_tempo(speed(bpm)).unwrap();
                    let new = pattern(&notes, bpm);
                    group.members[0].controls.set_pattern(new).unwrap();
                    group.controls.commit();
                }
                group.block(block);
            }
            let bpm = random.bpm();
            group.controls.set_tempo(speed(bpm)).unwrap();
            let same = pattern(&notes, bpm);
            group.members[0].controls.set_pattern(same).unwrap();
            group.add();
            let new = &mut group.members[1].controls;
            new.set_pattern(pattern(&notes, bpm)).unwrap();
            new.join().unwrap();
            group.controls.commit();
            for i in 0..(60_000 / block).min(most as usize) {
                if i == 20 {
                    // Both carry on together through another tempo.
                    let bpm = random.bpm();
                    group.controls.set_tempo(speed(bpm)).unwrap();
                    for member in &mut group.members {
                        member.controls.set_pattern(pattern(&notes, bpm)).unwrap();
                    }
                    group.controls.commit();
                }
                group.block(block);
            }
            // The place counts from Play, and not from the join.
            for member in &mut group.members {
                member.controls.play_live(live(1, START)).unwrap();
            }
            let expected = group.controls.position().unwrap();
            group.block(block);
            let [first, second] = &mut group.members[..] else {
                unreachable!()
            };
            let (one, two) = (place(first), place(second));
            assert_eq!((one, one.tick), (two, expected), "round {round}");
            assert!(one.total >= one.pass * LOOP, "round {round}");

            let joined = before as usize * block;
            let starts = |member: &Member, from: usize| -> Vec<_> {
                let log = member.log.lock().unwrap();
                let starts = log.starts.iter().filter(|(at, _)| *at >= from);
                starts.map(|(at, pitch)| (at - from, *pitch)).collect()
            };
            let (old, new) = (starts(first, joined), starts(second, 0));
            assert_eq!(old, new, "round {round}");
            heard += new.len();
        }
        assert!(cfg!(miri) || heard > 5_000, "{heard}");
    }

    /// A player whose plan arrives late must not start from the beginning.
    #[test]
    fn a_player_that_missed_the_start_joins_the_rest() {
        let mut group = Group::new(2);
        let late = group.members.pop().unwrap();
        group.members.push(late);
        let notes = [note(60, 0, 100), note(62, 960, 100)];
        group.play(&notes, 120.0);
        let late = group.members.pop().unwrap();
        for _ in 0..100 {
            group.block(100);
        }
        group.members.push(late);
        for _ in 0..200 {
            group.block(100);
        }
        // A quarter note lasts 24,000 samples, and 10,000 were missed.
        let starts = group.members[1].log.lock().unwrap().starts.clone();
        assert_eq!(starts, [(14_000, 62)]);
        assert_eq!(group.members[0].log.lock().unwrap().starts[1].0, 24_000);
    }

    #[test]
    fn stopping_and_the_position() {
        let mut group = Group::new(2);
        assert_eq!(group.controls.position(), None);
        group.play(&[note(60, 0, 5_000)], 120.0);
        // One tick lasts 25 samples.
        group.block(2_500);
        assert_eq!(group.controls.position(), Some(100));
        group.controls.stop().unwrap();
        for member in &mut group.members {
            member.controls.stop().unwrap();
        }
        group.block(250);
        assert_eq!(group.controls.position(), Some(110));
        group.controls.commit();
        group.block(250);
        assert_eq!(group.controls.position(), None);
        for member in &group.members {
            let log = member.log.lock().unwrap();
            assert_eq!((log.starts.len(), log.ends), (1, 1));
            assert!(!log.times.last().unwrap().3);
        }
    }

    /// Live notes need no commit, but never overtake what was sent before them.
    #[test]
    fn live_notes_play_at_once_and_in_order() {
        let mut group = Group::new(2);
        let one = &mut group.members[0].controls;
        one.play_live(live(1, START)).unwrap();
        group.block(64);
        assert_eq!(group.members[0].log.lock().unwrap().starts, [(0, 1)]);

        let one = &mut group.members[0].controls;
        one.set_pattern(pattern(&[], 120.0)).unwrap();
        one.play_live(live(1, LiveAction::End)).unwrap();
        one.play_live(live(2, START)).unwrap();
        group.block(64);
        assert_eq!(group.members[0].log.lock().unwrap().ends, 0);
        group.controls.commit();
        group.block(64);
        let log = group.members[0].log.lock().unwrap();
        assert_eq!((log.ends, &log.starts[..]), (1, &[(0, 1), (128, 1)][..]));
    }

    /// An instrument may have more controls than the queue holds, so they cannot wait for
    /// one commit.
    #[test]
    fn controls_need_no_commit() {
        let mut group = Group::new(1);
        let controls = &mut group.members[0].controls;
        for _ in 0..64 {
            controls.set_parameter(ParameterId(1), 1.0).unwrap();
        }
        group.block(64);
        assert!(group.members[0].controls.has_room(64));
        assert_eq!(group.members[0].log.lock().unwrap().changes, 64);
    }

    #[test]
    fn a_full_queue_says_so() {
        let mut group = Group::new(1);
        let controls = &mut group.members[0].controls;
        assert!(controls.has_room(64) && !controls.has_room(65));
        for left in (0..64).rev() {
            controls.play_from(0, Sounding::default()).unwrap();
            assert!(controls.has_room(left) && !controls.has_room(left + 1));
            group.controls.stop().unwrap();
            assert!(group.controls.has_room(left) && !group.controls.has_room(left + 1));
        }
        assert_eq!(controls.play_from(0, Sounding::default()), Err(PlayerBusy));
        assert_eq!(group.controls.stop(), Err(PlayerBusy));
        // Everything is read in one block after the commit.
        group.controls.commit();
        group.block(64);
        assert!(group.members[0].controls.has_room(64) && group.controls.has_room(64));
    }

    #[test]
    fn it_tells_how_the_song_got_where_it_is() {
        let mut group = Group::new(0);
        assert_eq!(group.controls.place(), None);
        group.controls.set_tempo(1.0).unwrap();
        group.controls.set_range(1_000, Some(200..300)).unwrap();
        group.controls.play_from(50).unwrap();
        group.controls.commit();
        for (total, tick, pass) in [(100, 150, 0), (200, 250, 0), (300, 250, 1), (400, 250, 2)] {
            group.block(100);
            assert_eq!(group.controls.place(), Some(Place { tick, total, pass }));
            assert_eq!(group.controls.position(), Some(tick));
        }
        group.controls.stop().unwrap();
        group.controls.commit();
        group.block(100);
        assert_eq!(group.controls.place(), None);
    }

    #[test]
    fn a_place_is_never_read_half_written() {
        let shared = SharedPlace::default();
        let done = std::sync::atomic::AtomicBool::new(false);
        let rounds = if cfg!(miri) { 200 } else { 200_000 };
        std::thread::scope(|scope| {
            scope.spawn(|| {
                for i in 0..rounds {
                    let (total, pass) = (2 * i, 3 * i);
                    shared.set((i % 7 != 0).then_some(Place {
                        tick: i,
                        total,
                        pass,
                    }));
                }
                done.store(true, Ordering::Relaxed);
            });
            while !done.load(Ordering::Relaxed) {
                if let Some(Place { tick, total, pass }) = shared.get() {
                    assert_eq!((total, pass), (2 * tick, 3 * tick));
                }
            }
        });
        let last = rounds - 1;
        assert_eq!(
            shared.get().map(|place| place.tick),
            (last % 7 != 0).then_some(last)
        );
    }

    #[test]
    fn it_never_uses_the_heap() {
        let (mut conductor, mut controls) = Conductor::new(RATE);
        let device = Box::new(Synth::new(RATE).0);
        let (mut player, mut player_controls) = Player::with_conductor(RATE, 64, device, &controls);
        for round in 0..200 {
            let bpm = 100.0 + f64::from(round);
            controls.set_tempo(speed(bpm)).unwrap();
            controls.play_from(0).unwrap();
            let new = pattern(&[note(60, 0, 100)], bpm);
            player_controls.set_pattern(new).unwrap();
            player_controls.join().unwrap();
            let calls = heap_calls(|| {
                for block in 0..4 {
                    if block == 2 {
                        controls.commit();
                    }
                    let (mut left, mut right) = ([0.0; 64], [0.0; 64]);
                    for node in [&mut conductor as &mut dyn Node, &mut player] {
                        let (left, right) = (&mut left[..], &mut right[..]);
                        node.process(&[], StereoMut { left, right });
                    }
                }
            });
            assert_eq!(calls, 0);
        }
    }

    /// What a song is made of, for changing all of it together.
    #[derive(Clone)]
    struct Song {
        notes: Vec<PatternNote>,
        end: i64,
        repeat: Option<Range<i64>>,
        bpm: f64,
    }

    impl Song {
        fn pattern(&self) -> Pattern {
            let repeat = self.repeat.clone();
            Pattern::new(
                &self.notes,
                self.end,
                repeat,
                speed(self.bpm),
                TICKS_PER_QUARTER,
            )
            .unwrap()
        }

        fn random(random: &mut Random, notes: &[PatternNote]) -> Self {
            // Not on whole beats, so that the edges fall between samples.
            let end = LOOP + random.below(500) as i64;
            let start = random.below(LOOP as u64 - 300) as i64;
            let length = 240 + random.below((end - start - 240) as u64) as i64;
            Self {
                notes: notes.to_vec(),
                end,
                repeat: (random.below(4) > 0).then_some(start..start + length),
                bpm: random.bpm(),
            }
        }
    }

    const CLICKS: Clicks = Clicks {
        every: TICKS_PER_QUARTER,
        pitches: [99, 98, 98, 98, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        length: 4,
    };

    impl Group {
        fn send(&mut self, song: &Song, from: Option<i64>) {
            self.send_with_count(song, from, 0);
        }

        /// The last player has the clicks.
        fn send_with_count(&mut self, song: &Song, from: Option<i64>, count: i64) {
            self.controls.set_tempo(speed(song.bpm)).unwrap();
            let repeat = song.repeat.clone();
            self.controls.set_range(song.end, repeat).unwrap();
            if let Some(from) = from {
                self.controls.count_in(from, count).unwrap();
            }
            let last = self.members.len() - 1;
            for (index, member) in self.members.iter_mut().enumerate() {
                let pattern = song.pattern();
                let sounding = from.map(|from| pattern.sounding_at(from));
                member.controls.set_pattern(pattern).unwrap();
                if let Some((from, sounding)) = from.zip(sounding) {
                    let clicks = (index == last).then_some(CLICKS);
                    let controls = &mut member.controls;
                    controls.count_in(from, sounding, count, clicks).unwrap();
                }
            }
            self.controls.commit();
        }
    }

    #[test]
    fn looping_and_ending_never_use_the_heap() {
        const FRAMES: usize = 1_024;
        let (mut conductor, mut controls) = Conductor::new(RATE);
        let device = Box::new(Synth::new(RATE).0);
        let (mut player, mut player_controls) =
            Player::with_conductor(RATE, FRAMES, device, &controls);
        // Returns the loudest sample.
        let mut run = |blocks: usize| {
            let mut loudest = 0.0_f32;
            let calls = heap_calls(|| {
                for _ in 0..blocks {
                    let (mut left, mut right) = ([0.0; FRAMES], [0.0; FRAMES]);
                    for node in [&mut conductor as &mut dyn Node, &mut player] {
                        let (left, right) = (&mut left[..], &mut right[..]);
                        node.process(&[], StereoMut { left, right });
                    }
                    loudest = left.iter().fold(loudest, |most, x| most.max(x.abs()));
                }
            });
            assert_eq!(calls, 0);
            loudest
        };
        let mut song = Song {
            // It is under way where the song starts, and where it jumps back to.
            notes: vec![note(60, 100, 800)],
            end: LOOP,
            repeat: None,
            bpm: 120.0,
        };
        controls.set_tempo(speed(song.bpm)).unwrap();
        for _ in 0..20 {
            song.repeat = Some(240..480);
            let pattern = song.pattern();
            let sounding = pattern.sounding_at(300);
            controls.set_range(LOOP, song.repeat.clone()).unwrap();
            controls.play_from(300).unwrap();
            player_controls.set_pattern(pattern).unwrap();
            player_controls.play_from(300, sounding).unwrap();
            controls.commit();
            assert!(run(20) > 0.0);
            assert!(controls.place().unwrap().pass > 0);
            // Without the part that repeats, the song reaches its end.
            song.repeat = None;
            controls.set_range(LOOP, None).unwrap();
            player_controls.set_pattern(song.pattern()).unwrap();
            controls.commit();
            run((speed(song.bpm) * LOOP as f64) as usize / FRAMES + 1);
            assert!(controls.has_ended());
        }
    }

    /// Whatever is changed, and whenever, every player and the conductor jump and stop on the
    /// same sample.
    #[test]
    fn everyone_loops_and_ends_together() {
        loop_and_end_together(0);
    }

    #[test]
    fn everyone_starts_together_after_a_count() {
        loop_and_end_together(3 * TICKS_PER_QUARTER as u64);
    }

    /// Every Play has a count that is shorter than this, unless it is 0.
    fn loop_and_end_together(longest: u64) {
        let mut random = Random(0x2545_F491_4F6C_DD1D);
        let mut waits = 0;
        let count = move |random: &mut Random| match longest {
            0 => 0,
            _ => random.below(longest) as i64,
        };
        let (mut ends, mut jumps, mut joins) = (0, 0, 0);
        for round in 0..if cfg!(miri) { 3 } else { 400 } {
            let notes: Vec<_> = (0..30)
                .map(|i| note(i, random.below(LOOP as u64 - 700) as i64, 700))
                .collect();
            let block = [1, 64, 256, 1_000, 4_096][random.below(5) as usize];
            let mut group = Group::new(2);
            let mut song = Song::random(&mut random, &notes);
            let mut from = random.below(LOOP as u64) as i64;
            group.send_with_count(&song, Some(from), count(&mut random));
            for i in 0..300 {
                // A block of one sample gets nowhere, so change more often.
                match random.below(if i == 0 { 1_000 } else { 60 }) {
                    0 => {
                        from = random.below(LOOP as u64) as i64;
                        group.send_with_count(&song, Some(from), count(&mut random));
                    }
                    1 | 2 => {
                        song = Song::random(&mut random, &notes);
                        group.send(&song, None);
                    }
                    // Only one player gets new notes, which are the same.
                    3 => {
                        let one = &mut group.members[0].controls;
                        one.set_pattern(song.pattern()).unwrap();
                        group.controls.commit();
                    }
                    4 if group.members.len() < 5 => {
                        group.add();
                        let new = &mut group.members.last_mut().unwrap().controls;
                        new.set_pattern(song.pattern()).unwrap();
                        new.join().unwrap();
                        group.controls.commit();
                        joins += 1;
                    }
                    _ => {}
                }
                let before = group.controls.position();
                group.block(block);
                let after = group.controls.position();
                jumps += usize::from(after < before && after.is_some());
                if !group.controls.has_started() {
                    waits += 1;
                    assert_eq!(after, Some(from), "round {round}, {i}");
                }
                for member in &group.members {
                    assert_eq!(member.controls.position(), after, "round {round}, {i}");
                }
                assert_eq!(group.controls.has_ended(), after.is_none(), "round {round}");
                if after.is_none() {
                    ends += 1;
                    break;
                }
            }
            let [one, two, ..] = &group.members[..] else {
                unreachable!()
            };
            let (one, two) = (one.log.lock().unwrap(), two.log.lock().unwrap());
            // Until others joined, the second had the clicks.
            let notes = |log: &Log| -> Vec<_> {
                let notes = log
                    .starts
                    .iter()
                    .filter(|(_, pitch)| *pitch < CLICKS.pitches[1]);
                notes.copied().collect()
            };
            assert_eq!(notes(&one), notes(&two), "round {round}");
            let playing = |log: &Log| -> Vec<_> {
                let times = log.times.iter().filter(|(.., playing)| *playing);
                times.copied().collect()
            };
            assert_eq!(playing(&one).last(), playing(&two).last(), "round {round}");
            if longest == 0 {
                assert_eq!(one.times, two.times, "round {round}");
            }
            drop((one, two));
            if group.controls.has_ended() {
                for member in &group.members {
                    let log = member.log.lock().unwrap();
                    assert_eq!(log.starts.len(), log.ends, "round {round}");
                }
            }
        }
        assert!(
            cfg!(miri) || ends > 50 && jumps > 100 && joins > 100,
            "{ends} {jumps} {joins}"
        );
        assert_eq!(waits > 0, longest > 0, "{waits}");
    }

    #[test]
    fn the_end_is_known_until_the_next_play() {
        let mut group = Group::new(1);
        assert!(!group.controls.has_ended());
        let song = Song {
            notes: vec![note(60, 0, 960)],
            end: 960,
            repeat: None,
            bpm: 120.0,
        };
        group.send(&song, Some(900));
        // One tick lasts 25 samples.
        group.block(1_500);
        assert!(!group.controls.has_ended());
        group.block(1);
        assert!(group.controls.has_ended());
        assert_eq!(group.controls.position(), None);
        // This is true from now on, and not only once the engine knows.
        group.send(&song, Some(0));
        assert!(!group.controls.has_ended());
        group.block(64);
        assert_eq!(group.controls.position(), Some(3));
        // From the end or after it, there is nothing to play.
        for from in [960, 2_000] {
            group.send(&song, Some(from));
            group.block(64);
            assert!(group.controls.has_ended(), "{from}");
        }
    }

    /// A track that is brought back may have missed a change, but the song goes on.
    #[test]
    fn joining_again_is_no_news() {
        let mut group = Group::new(1);
        group.play(&[note(60, 0, 5_000)], 120.0);
        group.block(2_500);
        let member = &mut group.members[0].controls;
        member.join().unwrap();
        member.play_live(live(1, START)).unwrap();
        group.controls.commit();
        group.block(64);
        let member = &mut group.members[0];
        let news: Vec<_> = std::iter::from_fn(|| member.controls.next_played()).collect();
        assert!(matches!(news[..], [Played::Note { .. }]), "{news:?}");
        // After another Play, it is.
        group.controls.play_from(0).unwrap();
        group.members[0].controls.join().unwrap();
        group.controls.commit();
        group.block(64);
        let news = group.members[0].controls.next_played();
        assert!(matches!(news, Some(Played::Stopped { place }) if place.tick == 103));
    }

    #[test]
    fn a_range_that_makes_no_sense_is_ignored() {
        let mut group = Group::new(0);
        group.controls.set_tempo(speed(120.0)).unwrap();
        group.controls.play_from(0).unwrap();
        for (end, repeat) in [
            (0, None),
            (-5, None),
            (100, Some(50..50)),
            (100, Some(-1..50)),
            (100, Some(50..101)),
        ] {
            group.controls.set_range(end, repeat).unwrap();
        }
        // One tick is too short for the engine here, but must not hold it up for ever.
        group.controls.set_tempo(0.001).unwrap();
        group.controls.set_range(100, Some(5..6)).unwrap();
        group.controls.commit();
        group.block(4_096);
        assert!(!group.controls.has_ended());
    }

    /// One tick lasts 25 samples.
    fn song(notes: &[PatternNote], repeat: Option<Range<i64>>) -> Song {
        Song {
            notes: notes.to_vec(),
            end: LOOP,
            repeat,
            bpm: 120.0,
        }
    }

    const BAR: i64 = 4 * TICKS_PER_QUARTER;

    #[test]
    fn a_count_has_its_clicks_and_then_the_song_starts() {
        // From the start, from bar 2, and from half a beat after that.
        for (from, clicks) in [
            (0, [(0, 99), (24_000, 98), (48_000, 98), (72_000, 98)]),
            (BAR, [(0, 99), (24_000, 98), (48_000, 98), (72_000, 98)]),
            (
                BAR + 480,
                [(12_000, 98), (36_000, 98), (60_000, 98), (84_000, 99)],
            ),
        ] {
            for block in [64, 256, 1_000, 4_096] {
                let notes = [note(60, from, 10), note(62, from + 100, 10)];
                let mut group = Group::new(2);
                group.send_with_count(&song(&notes, None), Some(from), BAR);
                for _ in 0..110_000 / block {
                    group.block(block);
                    let samples = group.members[0].log.lock().unwrap().samples;
                    let started = samples >= 96_000;
                    assert_eq!(group.controls.has_started(), started, "{samples}");
                    let position = group.controls.position().unwrap();
                    assert_eq!(position > from, samples > 96_012, "{samples}");
                    let total = group.controls.place().unwrap().total;
                    let expected = (samples as f64 / 25.0).round() as i64 - BAR;
                    assert!((total - expected).abs() <= 1, "{total} {expected}");
                }
                let [track, metronome] = [0, 1].map(|i| {
                    let log = group.members[i].log.lock().unwrap();
                    assert_eq!(log.starts.len(), log.ends);
                    (log.starts.clone(), log.times.clone())
                });
                let notes = [(96_000, 60), (98_500, 62)];
                assert_eq!(track.0, notes, "{from} {block}");
                assert_eq!(metronome.0, [&clicks[..], &notes].concat());
                // Effects and instruments see a song that stands still, and then starts.
                let (waits, plays): (Vec<_>, Vec<_>) = track.1.iter().partition(|time| !time.3);
                assert!(
                    waits
                        .iter()
                        .all(|(at, _, place, _)| *at < 96_000 && *place == 0.0)
                );
                let start = from as f64 / TICKS_PER_QUARTER as f64;
                assert_eq!(plays[0], (96_000, 120.0, start, true));
            }
        }
    }

    #[test]
    fn a_loop_that_ends_before_the_start_does_not_catch_a_count() {
        // The count goes through the end of the loop, and the song starts after it.
        for from in [BAR, BAR + 100] {
            let mut group = Group::new(2);
            let repeat = Some(480..BAR);
            group.send_with_count(&song(&[], None), Some(from), BAR);
            group.block(4_096);
            // The loop is turned on during the count.
            group.send(&song(&[note(60, from, 10)], repeat), None);
            for _ in 0..30 {
                group.block(4_096);
            }
            let log = group.members[0].log.lock().unwrap();
            assert_eq!(log.starts, [(96_000, 60)], "{from}");
            assert_eq!(group.controls.place().unwrap().pass, 0);
        }
        // From inside the loop, it goes round as usual.
        let mut group = Group::new(1);
        let notes = [note(60, 0, 10), note(61, 1_000, 10)];
        group.send_with_count(&song(&notes, Some(0..1_920)), Some(960), 1_920);
        for _ in 0..40 {
            group.block(4_096);
        }
        let log = group.members[0].log.lock().unwrap();
        let clicks = log.starts.iter().filter(|(_, pitch)| *pitch < 98);
        let expected = [
            (49_000, 61),
            (72_000, 60),
            (97_000, 61),
            (120_000, 60),
            (145_000, 61),
        ];
        assert_eq!(clicks.copied().collect::<Vec<_>>(), expected);
    }

    #[test]
    fn a_new_tempo_during_a_count_changes_what_is_left_of_it() {
        let mut group = Group::new(2);
        let mut song = song(&[note(60, 0, 10)], None);
        group.send_with_count(&song, Some(0), BAR);
        // Half of it, and then the rest at half the speed.
        group.block(4_000);
        for _ in 0..11 {
            group.block(4_000);
        }
        song.bpm = 60.0;
        group.send(&song, None);
        for _ in 0..30 {
            group.block(4_000);
        }
        let log = group.members[1].log.lock().unwrap();
        let expected = [
            (0, 99),
            (24_000, 98),
            (48_000, 98),
            (96_000, 98),
            (144_000, 60),
        ];
        assert_eq!(log.starts, expected);
    }

    #[test]
    fn stopping_during_a_count_starts_nothing() {
        let mut group = Group::new(2);
        group.send_with_count(&song(&[note(60, 0, 10)], None), Some(0), BAR);
        group.block(4_000);
        group.members[0].controls.play_live(live(1, START)).unwrap();
        group.block(4_000);
        // The place is that of the block, and counts down to the start.
        let expected = Place {
            tick: 0,
            total: 160 - BAR,
            pass: 0,
        };
        assert_eq!(place(&mut group.members[0]), expected);
        group.controls.stop().unwrap();
        for member in &mut group.members {
            member.controls.stop().unwrap();
        }
        group.controls.commit();
        for _ in 0..40 {
            group.block(4_000);
        }
        assert_eq!(group.controls.position(), None);
        assert!(!group.controls.has_started() && !group.controls.has_ended());
        let stopped = group.members[0].controls.next_played();
        let place = Place {
            total: 320 - BAR,
            ..expected
        };
        assert_eq!(stopped, Some(Played::Stopped { place }));
        assert_eq!(group.members[0].log.lock().unwrap().starts, [(4_000, 1)]);
        assert_eq!(group.members[1].log.lock().unwrap().starts, [(0, 99)]);
    }

    /// The plan with the metronome can arrive just after the count began.
    #[test]
    fn a_click_that_is_a_little_late_is_still_played() {
        for (late, first) in [(900, 0), (1_000, 23_000)] {
            let mut group = Group::new(2);
            group.send_with_count(&song(&[], None), Some(0), BAR);
            let metronome = group.members.pop().unwrap();
            group.block(late);
            group.members.push(metronome);
            for _ in 0..24 {
                group.block(1_000);
            }
            let log = group.members[1].log.lock().unwrap();
            assert_eq!(log.starts[0].0, first, "{late}");
        }
    }

    #[test]
    fn a_count_never_uses_the_heap() {
        let (mut conductor, mut controls) = Conductor::new(RATE);
        let device = Box::new(Synth::new(RATE).0);
        let (mut player, mut player_controls) =
            Player::with_conductor(RATE, 1_024, device, &controls);
        let pattern = pattern(&[note(60, 0, 100)], 280.0);
        let sounding = pattern.sounding_at(50);
        controls.set_tempo(speed(280.0)).unwrap();
        controls.count_in(50, TICKS_PER_QUARTER).unwrap();
        player_controls.set_pattern(pattern).unwrap();
        let sent = player_controls.count_in(50, sounding, TICKS_PER_QUARTER, Some(CLICKS));
        sent.unwrap();
        controls.commit();
        let mut started = 0;
        let calls = heap_calls(|| {
            for _ in 0..20 {
                let (mut left, mut right) = ([0.0; 1_024], [0.0; 1_024]);
                for node in [&mut conductor as &mut dyn Node, &mut player] {
                    let (left, right) = (&mut left[..], &mut right[..]);
                    node.process(&[], StereoMut { left, right });
                }
                started += usize::from(controls.has_started());
            }
        });
        assert_eq!(calls, 0);
        assert!((5..15).contains(&started), "{started}");
    }
}
