//! Follows the sound of the devices in sight, and shows it on their pictures and dials.
//!
//! A device only sends its sound while someone watches, so this watches exactly those that
//! have something to show in sight. See [`Scope`].

use std::sync::Arc;
use std::time::{Duration, Instant};

use fq_devices::{controls::CUTOFF, synth::NoteNow};
use fq_dsp::live_spectrum::LiveSpectrum;
use fq_engine::{
    device::ParameterId,
    scope::{KEPT, Scope},
};
use fq_model::DeviceId;
use fq_ui::{
    dial::Dial,
    graph::{Graph, Live},
    tree::{Motion, Tree, WidgetId},
};

use crate::{
    pictures::{Picture, Values},
    synth_panels::WAVE_CONTROLS,
    wave_now::{Follower, WaveNow},
};

/// How many places from left to right are worked out. A quarter of a half-step apart or so.
const PLACES: usize = 384;
/// How many samples one picture looks at: 85 ms of them at 48 kHz.
const SAMPLES: usize = 4_096;
/// At this rate and above, it takes twice as many, for the same detail in the lows.
const FAST_RATE: f32 = 64_000.0;
/// What the picture's top and bottom stand for, in dB below a steady sine at full level.
const TOP_DB: f32 = -6.0;
const BOTTOM_DB: f32 = -66.0;
/// Most music is quieter the higher it goes, and would look empty there. So each octave gets
/// this many dB more than the one below it. At this frequency, nothing changes.
const LIFT_DB: f32 = 4.0;
const LEVEL_AT: f32 = 1_000.0;
/// How many places on each side soften a height.
const SOFTER: usize = 3;
/// How long a shape takes to rise. Longer than one frame, so that it never flashes.
const RISE: f32 = 0.04;
/// Three of these are as good as all the way.
const PARTS: f32 = 3.0;
/// The time of a fall, and how much of the picture it loses in a second besides. Without that,
/// the end would take for ever. Together they bring down the highest shape in 0.3 s.
const FALL: f32 = 0.1;
const SINK: f32 = 0.5;
/// How long the mark takes to get along the part where a note is held.
const GLIDE: f32 = 0.15;
/// Once a device has sent nothing for this long, it is not running.
const STOPPED: Duration = Duration::from_millis(100);
/// Two updates can come right after each other. The second has nothing new to show.
const SOONEST: Duration = Duration::from_millis(4);
/// After a longer pause, things move as if it had been this long, in seconds.
const LONGEST: f32 = 0.1;

/// What the sound moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Picture(Picture),
    /// A dial of the synth, which gets a second hand.
    Dial(Moved),
    /// The wave that the synth makes now, as a line.
    Wave,
}

/// A control of the synth that something moves during a note. Waves count from 0.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Moved {
    Cutoff,
    /// In semitones, by the pitch wheel and by the line of the note.
    Tuning(usize),
    /// In cents, by vibrato.
    Fine(usize),
}

impl Moved {
    pub fn control(self) -> ParameterId {
        match self {
            Self::Cutoff => CUTOFF,
            Self::Tuning(wave) => WAVE_CONTROLS[wave][1],
            Self::Fine(wave) => WAVE_CONTROLS[wave][2],
        }
    }

    /// The value that the synth uses now, where the dial is at `set`.
    fn now(self, set: f32, note: NoteNow) -> f32 {
        match self {
            Self::Cutoff => note.cutoff_hertz,
            Self::Tuning(_) => set + note.bend,
            Self::Fine(wave) => set + 100.0 * note.vibrato[wave],
        }
    }
}

/// A picture or a dial that can be seen now.
pub struct InSight<'a> {
    /// `None` is the track's instrument.
    pub device: Option<DeviceId>,
    pub widget: WidgetId,
    pub part: Part,
    /// Whether the filter or the wave does anything.
    pub is_on: bool,
    /// The controls as the widgets show them.
    pub value: Values<'a>,
}

/// One picture or dial, and the device that it shows.
struct Followed {
    device: Option<DeviceId>,
    widget: WidgetId,
    scope: Option<Arc<Scope>>,
    /// How many samples it had sent, and when that last changed.
    written: u64,
    came: Instant,
    /// The time of the last frame.
    then: Instant,
    heights: [Vec<f32>; 2],
    shown: f32,
    strength: f32,
    /// The newest note, which stays while its marks fade.
    note: Option<NoteNow>,
    /// Where the mark is, from left to right.
    at: Option<f32>,
    /// Only for a wave.
    wave: Option<Box<Follower>>,
}

pub struct LiveSound {
    followed: Vec<Followed>,
    /// Those that must send their sound now. Several parts can show the same one.
    watched: Vec<Arc<Scope>>,
    spectrum: LiveSpectrum,
    samples: [Vec<f32>; 2],
    /// The new heights, which the shapes move towards.
    targets: [Vec<f32>; 2],
}

impl Default for LiveSound {
    fn default() -> Self {
        Self {
            followed: Vec::new(),
            watched: Vec::new(),
            spectrum: LiveSpectrum::new(SAMPLES),
            samples: [vec![0.0; SAMPLES], vec![0.0; SAMPLES]],
            targets: [vec![0.0; PLACES], vec![0.0; PLACES]],
        }
    }
}

impl LiveSound {
    /// Moves everything on to `now`. `rate` is that of the sound, and `scope` gives what a
    /// device sends. Returns whether anything changed.
    pub fn follow(
        &mut self,
        tree: &mut Tree,
        now: Instant,
        rate: f32,
        in_sight: &[InSight],
        mut scope: impl FnMut(Option<DeviceId>) -> Option<Arc<Scope>>,
    ) -> bool {
        let mut changed = false;
        self.followed.retain(|followed| {
            let stays = in_sight.iter().any(|seen| seen.is(followed));
            if !stays {
                changed |= clear(tree, followed.widget);
            }
            stays
        });
        let scopes = in_sight
            .iter()
            .map(|seen| seen.is_on.then(|| scope(seen.device)).flatten());
        let scopes: Vec<_> = scopes.collect();
        self.watch(scopes.iter().flatten());
        for (seen, scope) in in_sight.iter().zip(scopes) {
            let found = self.followed.iter().position(|other| seen.is(other));
            let place = found.unwrap_or_else(|| {
                self.followed.push(Followed::new(seen, now));
                self.followed.len() - 1
            });
            self.followed[place].listen(scope, now);
            changed |= self.step(tree, place, seen, now, rate);
        }
        changed
    }

    /// Stops listening, for when no picture can be seen. Returns whether anything changed.
    pub fn rest(&mut self, tree: &mut Tree) -> bool {
        self.watch(std::iter::empty());
        self.followed.drain(..).fold(false, |changed, followed| {
            changed | clear(tree, followed.widget)
        })
    }

    /// Makes these send their sound, and no others.
    fn watch<'a>(&mut self, scopes: impl Iterator<Item = &'a Arc<Scope>>) {
        let before = std::mem::take(&mut self.watched);
        for scope in scopes {
            if !self.watched.iter().any(|other| Arc::ptr_eq(other, scope)) {
                scope.watch(true);
                self.watched.push(Arc::clone(scope));
            }
        }
        for scope in before {
            if !self.watched.iter().any(|other| Arc::ptr_eq(other, &scope)) {
                scope.watch(false);
            }
        }
    }

    /// Whether anything still moves, or will if nothing else happens.
    pub fn is_moving(&self) -> bool {
        self.followed.iter().any(Followed::is_up)
    }

    fn step(
        &mut self,
        tree: &mut Tree,
        place: usize,
        seen: &InSight,
        now: Instant,
        rate: f32,
    ) -> bool {
        let moves = tree.motion() == Motion::Full;
        let followed = &mut self.followed[place];
        let gone = now.saturating_duration_since(followed.then);
        if gone < SOONEST {
            return false;
        }
        followed.then = now;
        let gone = gone.as_secs_f32().min(LONGEST);

        let size = if rate < FAST_RATE { 1 } else { 2 } * SAMPLES;
        if self.spectrum.size() != size {
            self.spectrum = LiveSpectrum::new(size);
            self.samples = [vec![0.0; size], vec![0.0; size]];
        }
        let shows = seen.part.shows_sound();
        let size = if shows { size } else { 0 };
        let [before, after] = self.samples.each_mut().map(|samples| &mut samples[..size]);
        let is_heard = followed.read(before, after, now);
        let is_sound = |sound: &[f32]| sound.iter().any(|sample| *sample != 0.0);
        let has_shape = shows && is_heard && (is_sound(before) || is_sound(after));
        if has_shape {
            self.spectrum.measure([before, after]);
            heights(&self.spectrum, rate, &mut self.targets);
        } else {
            self.targets.iter_mut().for_each(|part| part.fill(0.0));
        }
        let was_up = followed.is_up();
        let mut highest = 0.0_f32;
        for (heights, targets) in followed.heights.iter_mut().zip(&self.targets) {
            for (height, target) in heights.iter_mut().zip(targets) {
                *height = towards(*height, *target, gone);
                highest = highest.max(*target);
            }
        }
        followed.shown = towards(followed.shown, f32::from(highest > 0.0), gone);

        let note = followed.scope.as_ref().filter(|_| is_heard);
        let note = note.and_then(|scope| NoteNow::read(scope));
        followed.note = note.or(followed.note);
        if let Some(wave) = &mut followed.wave {
            let drawn = tree.get_mut::<WaveNow>(seen.widget);
            let drawn = drawn.expect("this widget is a wave");
            let scope = followed.scope.as_ref().filter(|_| is_heard);
            let is_sound = scope.zip(followed.note).is_some_and(|(scope, note)| {
                let from = (rate, KEPT);
                wave.follow((note.hertz, note.note), from, gone, |whole| {
                    scope.read_whole(whole)
                })
            });
            // It is the sound itself, so it also shows with Reduce motion.
            followed.strength = towards(followed.strength, f32::from(is_sound), gone);
            if followed.strength == 0.0 {
                wave.forget();
            }
            if followed.strength == 0.0 && !was_up {
                return false;
            }
            return drawn.show(wave.line(), followed.strength);
        }
        let strength = f32::from(note.is_some() && moves);
        followed.strength = match moves {
            true => towards(followed.strength, strength, gone),
            false => 0.0,
        };
        if followed.strength == 0.0 {
            (followed.note, followed.at) = (None, None);
        }
        if !followed.is_up() && !was_up {
            return false;
        }
        match seen.part {
            Part::Picture(picture) => {
                let graph = tree.get_mut::<Graph>(seen.widget);
                let graph = graph.expect("this widget is a picture");
                let live = followed.live(picture, seen.value, graph, gone);
                graph.show_live(live)
            }
            Part::Dial(moved) => {
                let dial = tree.get_mut::<Dial>(seen.widget);
                let dial = dial.expect("this widget is a dial");
                let strength = followed.strength;
                let now = followed.note.map(|note| {
                    let now = moved.now((seen.value)(moved.control()), note);
                    (f64::from(now), strength)
                });
                dial.show_now(now)
            }
            Part::Wave => unreachable!("it was drawn above"),
        }
    }
}

impl InSight<'_> {
    fn is(&self, followed: &Followed) -> bool {
        (self.device, self.widget) == (followed.device, followed.widget)
    }
}

impl Part {
    fn shows_sound(self) -> bool {
        matches!(self, Self::Picture(picture) if picture.shows_sound())
    }
}

impl Followed {
    fn new(seen: &InSight, now: Instant) -> Self {
        let places = if seen.part.shows_sound() { PLACES } else { 0 };
        Self {
            device: seen.device,
            widget: seen.widget,
            scope: None,
            written: 0,
            came: now,
            then: now,
            heights: [vec![0.0; places], vec![0.0; places]],
            shown: 0.0,
            strength: 0.0,
            note: None,
            at: None,
            wave: (seen.part == Part::Wave).then(Box::default),
        }
    }

    /// Follows this one from now on. It is another one after the instrument was changed or the
    /// sound device was opened again.
    fn listen(&mut self, scope: Option<Arc<Scope>>, now: Instant) {
        let is_same = match (&self.scope, &scope) {
            (Some(old), Some(new)) => Arc::ptr_eq(old, new),
            (None, None) => true,
            _ => false,
        };
        if is_same {
            return;
        }
        self.scope = scope;
        self.came = now;
    }

    /// Gets the newest samples. Returns whether the device is running.
    fn read(&mut self, before: &mut [f32], after: &mut [f32], now: Instant) -> bool {
        let Some(scope) = &self.scope else {
            return false;
        };
        let written = scope.read(before, after);
        if std::mem::replace(&mut self.written, written) != written {
            self.came = now;
        }
        now.saturating_duration_since(self.came) < STOPPED
    }

    fn is_up(&self) -> bool {
        let shapes = self.heights.iter().flatten().any(|height| *height > 0.0);
        shapes || self.shown > 0.0 || self.strength > 0.0
    }

    /// What its picture shows now.
    fn live(&mut self, picture: Picture, value: Values, graph: &Graph, gone: f32) -> Live {
        let mut live = Live::default();
        if picture.shows_sound() {
            [live.before, live.after] = self.heights.clone();
            live.shown = self.shown;
        }
        let Some(note) = self.note else {
            return live;
        };
        live.strength = self.strength;
        live.now = picture.now(value, note);
        if let Some(place) = picture.place_of(value, note) {
            let at = match self.at {
                // Only a new note or a new turn goes back, and starts at once.
                Some(at) if picture != Picture::Sweep && at < place => {
                    at + (place - at) * part_done(gone, GLIDE)
                }
                _ => place,
            };
            self.at = Some(at);
            let height = picture.height_of(value, note, at, graph.drawing());
            live.mark = Some([at, height]);
        }
        live
    }
}

/// Takes what moves off a picture or a dial. Returns whether there was any.
fn clear(tree: &mut Tree, widget: WidgetId) -> bool {
    if let Some(graph) = tree.get_mut::<Graph>(widget) {
        return graph.show_live(Live::default());
    }
    if let Some(wave) = tree.get_mut::<WaveNow>(widget) {
        return wave.show(Vec::new(), 0.0);
    }
    let dial = tree.get_mut::<Dial>(widget);
    dial.is_some_and(|dial| dial.show_now(None))
}

/// How much of the way is done after this time, for a movement that takes `time` in all. Starts
/// fast and slows down.
fn part_done(gone: f32, time: f32) -> f32 {
    1.0 - (-gone * PARTS / time).exp()
}

/// The height after this many seconds more.
fn towards(height: f32, target: f32, gone: f32) -> f32 {
    if target >= height {
        let next = height + (target - height) * part_done(gone, RISE);
        // Otherwise it would never quite arrive, and the picture never rest.
        if target - next < 1e-3 { target } else { next }
    } else {
        let next = height + (target - height) * (1.0 - (-gone / FALL).exp());
        (next - SINK * gone).max(target)
    }
}

/// How high both shapes are at each place.
fn heights(spectrum: &LiveSpectrum, rate: f32, targets: &mut [Vec<f32>; 2]) {
    let hertz = |place: f32| {
        let x = place / (PLACES - 1) as f32;
        Picture::Filter.hertz(x).unwrap_or(LEVEL_AT)
    };
    let mut low = hertz(-0.5);
    for i in 0..PLACES {
        let high = hertz(i as f32 + 0.5);
        let lift = LIFT_DB * (hertz(i as f32) / LEVEL_AT).log2();
        let levels = spectrum.between(low, high, rate);
        for (target, level) in targets.iter_mut().zip(levels) {
            let height = (level + lift - BOTTOM_DB) / (TOP_DB - BOTTOM_DB);
            target[i] = height.clamp(0.0, 1.0);
        }
        low = high;
    }
    targets.iter_mut().for_each(|target| soften(target));
}

/// Rounds off the corners, so that it is a calm shape and not a comb. A peak stays in its place.
/// It is a mean of means, which weighs the nearest the most.
fn soften(heights: &mut [f32]) {
    for _ in 0..2 {
        let mut near = [heights.first().copied().unwrap_or(0.0); 2 * SOFTER + 1];
        let last = heights.last().copied().unwrap_or(0.0);
        let first = heights.iter().take(SOFTER);
        near[SOFTER + 1..]
            .iter_mut()
            .zip(first)
            .for_each(|(near, height)| *near = *height);
        for i in 0..heights.len() {
            near.rotate_left(1);
            near[2 * SOFTER] = heights.get(i + SOFTER).copied().unwrap_or(last);
            heights[i] = near.iter().sum::<f32>() / near.len() as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;
    use std::hint::black_box;

    use super::*;

    fn tone(hertz: f32, rate: f32, size: usize) -> Vec<f32> {
        let turn = f64::from(hertz / rate) * std::f64::consts::TAU;
        let tone = (0..size).map(|i| 0.1 * (i as f64 * turn).sin() as f32);
        tone.collect()
    }

    #[test]
    fn a_steady_tone_has_its_peak_at_its_own_place() {
        let mut spectrum = LiveSpectrum::new(SAMPLES);
        let mut targets = [vec![0.0; PLACES], vec![0.0; PLACES]];
        let mut worst = 0.0_f32;
        for step in 0..60 {
            let hertz = 200.0 * (step as f32 * 0.1).exp2();
            let sound = tone(hertz, 48_000.0, SAMPLES);
            spectrum.measure([&sound, &[]]);
            heights(&spectrum, 48_000.0, &mut targets);
            let highest = targets[0].iter().copied().fold(0.0, f32::max);
            let places = targets[0].iter().enumerate();
            let peak: Vec<_> = places.filter(|(_, height)| **height == highest).collect();
            let place = peak[peak.len() / 2].0 as f32 / (PLACES - 1) as f32;
            let found = Picture::Kept.hertz(place).unwrap();
            worst = worst.max((12.0 * (found / hertz).log2()).abs());
            assert_eq!(targets[1].iter().copied().fold(0.0, f32::max), 0.0);
        }
        println!("the peak is at most {worst:.3} half-steps away");
        assert!(worst <= 0.25, "{worst}");
    }

    #[test]
    fn a_shape_rises_softly_and_is_gone_in_time() {
        for frame in [1.0 / 120.0, 1.0 / 60.0, 1.0 / 30.0] {
            let after = |from: f32, to: f32, seconds: f32| {
                let frames = (seconds / frame).round() as usize;
                (0..frames).fold(from, |height, _| towards(height, to, frame))
            };
            assert!(after(0.0, 1.0, 1.0 / 30.0) < 0.95);
            assert!(after(0.0, 1.0, 0.07) > 0.9);
            assert!(after(1.0, 0.0, 0.1) > 0.25);
            assert_eq!(after(1.0, 0.0, 0.4), 0.0);
            assert_eq!(after(1.0, 0.5, 1.0), 0.5);
        }
    }

    #[test]
    #[ignore = "a measurement, which needs a release build"]
    fn how_long_both_shapes_take() {
        let mut spectrum = LiveSpectrum::new(SAMPLES);
        let scope = Scope::default();
        scope.watch(true);
        let sound: Vec<_> = (0..SAMPLES)
            .map(|i| (i as f32 * i as f32 * 0.01 % TAU).sin())
            .collect();
        scope.write(&sound, &sound, &sound);
        let mut samples = [vec![0.0; SAMPLES], vec![0.0; SAMPLES]];
        let mut targets = [vec![0.0; PLACES], vec![0.0; PLACES]];
        let mut times: Vec<_> = (0..2_000)
            .map(|_| {
                let start = Instant::now();
                let [before, after] = &mut samples;
                scope.read(before, after);
                spectrum.measure([before, after]);
                heights(&spectrum, 48_000.0, &mut targets);
                black_box(&targets);
                start.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        times.sort_by(f64::total_cmp);
        println!(
            "median {:.3} ms, worst {:.3} ms",
            times[1_000], times[1_999]
        );
    }
}
