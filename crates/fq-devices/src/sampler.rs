//! Plays a recorded sound at any pitch.
//!
//! Each note reads the sound at its own speed. Nothing may jump, because that would click,
//! so every sudden change is a short fade: at the edges of the part that plays, at the end
//! of a loop, and when either changes while a note sounds. Then the note goes along its
//! old route and its new one at once for 5 ms, and moves over from one to the other. It does
//! the same when the pitch wheel bends it so far that it needs another copy of the sound.
//!
//! The speed follows the pitch wheel in steps of 16 samples, as in the synth. They count from
//! `prepare` or `reset`, so that the sound does not depend on the size of a block. How a note
//! bends and swells by itself is followed at every sample. It has no brightness.

use std::sync::Arc;

use fq_dsp::resample::{Reader, Stretch, halve, level};
use fq_dsp::smoother::Smoother;
use fq_engine::device::{
    Curve, Device, DeviceDescriptor, DeviceEvent, DeviceKind, NoteControl, NoteKey,
    ParameterDescriptor, ParameterId, ParameterKind, ProcessConfig, ProcessContext, Tail,
    TimedEvent,
};
use fq_engine::sample::{Level, Sample, SoundData};

use crate::controls::BEND_RANGE_HELP;
use crate::level::{SILENT_DB, amplitude};
use crate::lines::{self, Line, Lines, towards};
use crate::synth::{STEP, WHEEL_SECONDS};
use crate::voices::{Change, PLACES, Voices};

/// Permanent. Saved songs will use it.
pub const ID: &str = "freequency.sampler";

/// The lowest and highest that Tune goes, in semitones.
pub(crate) const TUNE: (f32, f32) = (-24.0, 24.0);
/// How many smaller copies `prepare` makes at most.
const COPIES: usize = 6;
/// Larger samples than this are damage. They could add up to infinity.
const LOUDEST: f32 = 1e30;

/// Makes the smaller copies. Takes a while, so call it in the background. `None` if the
/// sound is empty, the rate is 0, or the sides are not equally long. Samples that are not
/// finite become silent.
pub fn prepare(sample_rate: u32, left: Vec<f32>, right: Option<Vec<f32>>) -> Option<SoundData> {
    if right
        .as_ref()
        .is_some_and(|right| right.len() != left.len())
    {
        return None;
    }
    let clean = |mut side: Vec<f32>| {
        for sample in &mut side {
            if sample.is_nan() || sample.abs() > LOUDEST {
                *sample = 0.0;
            }
        }
        side.into_boxed_slice()
    };
    let mut levels = vec![Level {
        left: clean(left),
        right: right.map(clean),
    }];
    for _ in 0..COPIES {
        let Some(last) = levels.last().filter(|last| last.left.len() > 1) else {
            break;
        };
        let next = Level {
            left: halve(&last.left).into_boxed_slice(),
            right: (last.right.as_ref()).map(|right| halve(right).into_boxed_slice()),
        };
        levels.push(next);
    }
    SoundData::new(sample_rate, levels)
}

/// For moving to another place, a new volume, and a sound that goes away.
const FADE_SECONDS: f64 = 0.005;
/// To fade a voice that is needed for another note.
const CUT_SECONDS: f64 = 0.003;
/// Where the part that plays begins or ends inside the file.
const EDGE_SECONDS: f64 = 0.002;
/// How much of the end of a loop blends into what comes before its start.
const BLEND_SECONDS: f64 = 0.01;
/// The shortest loop, in samples. Shorter ones count as off.
const SHORTEST_LOOP: usize = 64;
/// How long a hit goes on after its key came up, and how much of that is a fade.
const HIT_SECONDS: f64 = 10.0;
const HIT_FADE_SECONDS: f64 = 1.0;

/// What each control is set to.
#[derive(Clone, Copy)]
struct Values {
    volume: f32,
    tune: f32,
    fade_in: f32,
    fade_out: f32,
    fine_tune: f32,
    own_pitch: f32,
    play: f32,
    repeat: f32,
    bend_range: f32,
}

impl Values {
    /// Ids are permanent.
    fn place(&mut self, ParameterId(id): ParameterId) -> Option<&mut f32> {
        Some(match id {
            1 => &mut self.volume,
            2 => &mut self.tune,
            3 => &mut self.fade_in,
            4 => &mut self.fade_out,
            5 => &mut self.fine_tune,
            6 => &mut self.own_pitch,
            7 => &mut self.play,
            8 => &mut self.repeat,
            9 => &mut self.bend_range,
            _ => return None,
        })
    }

    fn is_hit(&self) -> bool {
        self.play < 0.5
    }

    fn gain(&self) -> f32 {
        amplitude(self.volume)
    }

    /// How many times faster than its own pitch a key plays the sound, without a bend.
    fn speed(&self, pitch: u8) -> f64 {
        let own = f64::from(self.own_pitch.round());
        let semitones = f64::from(pitch) - own + f64::from(self.tune);
        ((semitones + f64::from(self.fine_tune) / 100.0) / 12.0).exp2()
    }
}

/// Plays a recorded sound at any pitch, up to 16 notes at once.
pub struct Sampler {
    descriptor: Arc<DeviceDescriptor>,
    values: Values,
    /// Where the pitch wheel is, from -1 to 1.
    bend: f32,
    voices: Voices,
    part: Option<Part>,
    /// Made by `prepare`.
    playing: Option<Box<Playing>>,
}

impl Default for Sampler {
    fn default() -> Self {
        Self::new()
    }
}

impl Sampler {
    /// Every control starts at its default. There is no sound yet.
    pub fn new() -> Self {
        let descriptor = descriptor();
        let mut values = Values {
            volume: 0.0,
            tune: 0.0,
            fade_in: 0.0,
            fade_out: 0.0,
            fine_tune: 0.0,
            own_pitch: 0.0,
            play: 0.0,
            repeat: 0.0,
            bend_range: 0.0,
        };
        for parameter in &descriptor.parameters {
            if let Some(place) = values.place(parameter.id) {
                *place = parameter.default_value();
            }
        }
        Self {
            descriptor: Arc::new(descriptor),
            values,
            bend: 0.0,
            voices: Voices::new(),
            part: None,
            playing: None,
        }
    }

    fn set(&mut self, id: ParameterId, value: f32) {
        let mut parameters = self.descriptor.parameters.iter();
        let parameter = parameters.find(|parameter| parameter.id == id);
        let value = parameter.and_then(|parameter| parameter.limit(value));
        let (Some(place), Some(value)) = (self.values.place(id), value) else {
            return;
        };
        *place = value;
        if let Some(playing) = &mut self.playing {
            playing.set_volume(self.values.gain());
            playing.follow(self.part.as_ref(), &self.values);
        }
        self.follow_wheel();
    }

    /// How far notes are bent, in semitones.
    fn semitones(&self) -> f32 {
        self.bend * self.values.bend_range.round()
    }

    /// Starts gliding to where the pitch wheel is now.
    fn follow_wheel(&mut self) {
        let semitones = self.semitones();
        if let Some(playing) = &mut self.playing {
            playing.set_bend(semitones);
        }
    }

    fn handle(&mut self, event: DeviceEvent) {
        match event {
            DeviceEvent::SetParameter { id, value } => self.set(id, value),
            DeviceEvent::Bend { amount } if amount.is_finite() => {
                self.bend = amount.clamp(-1.0, 1.0);
                self.follow_wheel();
            }
            // There is no vibrato for the modulation wheel to add to, nor for pressure.
            DeviceEvent::Bend { .. }
            | DeviceEvent::Wheel { .. }
            | DeviceEvent::Pressure { .. }
            | DeviceEvent::Join { .. }
            | DeviceEvent::LetGoKept => {}
            DeviceEvent::MoveNote {
                key,
                control,
                from,
                to,
                samples,
            } => {
                // As above.
                if control != NoteControl::Pressure
                    && let Some(playing) = &mut self.playing
                    && self.voices.is_down(key)
                    && let Some(line) = Line::new(control, from, to, samples, playing.clock)
                {
                    playing.move_note(key, control, line);
                }
            }
            DeviceEvent::NoteOn {
                key,
                pitch,
                velocity,
            } => self.start(key, pitch, velocity),
            DeviceEvent::NoteOff { key } => {
                let (playing, values) = (&mut self.playing, &self.values);
                self.voices.note_off(key, |change| {
                    if let (Change::Release { place }, Some(playing)) = (change, playing.as_mut()) {
                        playing.release(place, values);
                    }
                });
            }
            DeviceEvent::Cut => {
                if let Some(playing) = &mut self.playing {
                    playing.free_silent(&mut self.voices);
                    // It only asks for cuts.
                    self.voices.cut_all(|change| match change {
                        Change::Cut { place } => playing.cut(place),
                        _ => false,
                    });
                }
            }
        }
    }

    fn start(&mut self, key: NoteKey, pitch: u8, velocity: u8) {
        let bend = self.semitones();
        let (Some(playing), Some(part)) = (&mut self.playing, &self.part) else {
            return;
        };
        if part.start >= part.end {
            return;
        }
        playing.free_silent(&mut self.voices);
        let values = &self.values;
        if values.is_hit() {
            playing.fade_hits(pitch, &mut self.voices);
        }
        let loudness = playing.loudness();
        let note = Note::new(key, pitch, velocity, part, values, playing.rate);
        self.voices
            .note_on(key, pitch, velocity, &loudness, |change| match change {
                Change::Start { place, .. } => {
                    playing.start(place, &part.data, note.clone(), values, bend);
                    false
                }
                Change::Cut { place } => playing.cut(place),
                // There is no gliding between notes, and only `note_off` releases them.
                Change::Move { .. } | Change::Release { .. } => false,
            });
    }
}

impl Device for Sampler {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        Arc::clone(&self.descriptor)
    }

    fn prepare(&mut self, config: &ProcessConfig) {
        self.voices.reset();
        self.playing = Some(Box::new(Playing::new(
            config.sample_rate,
            self.values.gain(),
            self.semitones(),
        )));
    }

    fn process(&mut self, context: ProcessContext<'_>) {
        let (left, right) = (context.output.left, context.output.right);
        left.fill(0.0);
        right.fill(0.0);
        let frames = left.len().min(right.len());
        let mut done = 0;
        for TimedEvent { frame, event } in context.events {
            let frame = (*frame).clamp(done, frames);
            if let Some(playing) = &mut self.playing {
                playing.render(&mut left[done..frame], &mut right[done..frame]);
            }
            done = frame;
            self.handle(*event);
        }
        if let Some(playing) = &mut self.playing {
            playing.render(&mut left[done..frames], &mut right[done..frames]);
            playing.free_silent(&mut self.voices);
        }
    }

    fn reset(&mut self) {
        self.voices.reset();
        if let Some(playing) = &mut self.playing {
            playing.reset();
        }
    }

    fn latency_samples(&self) -> u32 {
        0
    }

    fn tail(&self) -> Tail {
        let playing = self.playing.as_ref();
        Tail::Samples(playing.map_or(0, |playing| playing.tail(&self.values)))
    }

    fn set_sample(&mut self, sample: Option<Sample>) {
        // This may drop the device's hold on the old sound. That frees nothing, because
        // the list in `fq_engine::sample` holds it too.
        self.part = sample.map(Part::new);
        if let Some(playing) = &mut self.playing {
            playing.follow(self.part.as_ref(), &self.values);
        }
    }
}

/// The part of a sound that plays, with every place inside the sound.
struct Part {
    data: SoundData,
    start: usize,
    end: usize,
    /// Whether the end is the sound's own, which needs no fade.
    own_end: bool,
    /// `None` if the loop is too short.
    repeat: Option<Repeat>,
}

impl Part {
    fn new(sample: Sample) -> Self {
        let frames = sample.data.frames();
        let end = sample.end.min(frames);
        let start = sample.start.min(end);
        let loop_end = sample.loop_end.min(end).max(start);
        let loop_start = sample.loop_start.min(loop_end).max(start);
        let length = loop_end - loop_start;
        let blend = (BLEND_SECONDS * f64::from(sample.data.sample_rate())).round();
        Self {
            start,
            end,
            own_end: end == frames,
            repeat: (length >= SHORTEST_LOOP).then(|| Repeat {
                start: loop_start as f64,
                end: loop_end as f64,
                blend: blend.min((length / 2) as f64).max(1.0),
            }),
            data: sample.data,
        }
    }

    fn route(&self, repeats: bool) -> Route {
        Route {
            end: self.end as f64,
            own_end: self.own_end,
            repeat: self.repeat.filter(|_| repeats),
        }
    }
}

/// Places are samples of the sound itself.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Repeat {
    start: f64,
    /// From here it goes on from `start`.
    end: f64,
    /// How many samples before `end` blend into those before `start`.
    blend: f64,
}

/// Which way a note goes through the sound.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Route {
    end: f64,
    own_end: bool,
    repeat: Option<Repeat>,
}

/// A place on a route.
#[derive(Clone, Copy, Debug)]
struct Walk {
    place: f64,
    route: Route,
}

impl Walk {
    /// Brings the place back into the loop.
    fn wrap(&mut self) {
        if let Some(repeat) = self.route.repeat
            && self.place >= repeat.end
        {
            // `Part::new` checked that the loop is not empty.
            let length = repeat.end - repeat.start;
            self.place = repeat.start + (self.place - repeat.start) % length;
        }
    }
}

/// How a note reads its sound. Only the pitch wheel changes it during the note.
#[derive(Clone, Copy)]
struct Reading {
    /// How many samples of the sound go by in each sample that is played.
    step: f64,
    /// Which copy of the sound it reads, and how large that is.
    level: usize,
    scale: f64,
    stretch: Stretch,
    /// How long the fade before the end is, in samples of the sound.
    edge: f64,
    /// The filter still gives a little sound for this long after the last sample.
    after: f64,
}

/// The two sides of the copy of a sound that a note reads.
#[derive(Clone, Copy)]
struct Sides<'a> {
    reader: &'a Reader,
    left: &'a [f32],
    right: Option<&'a [f32]>,
}

impl Reading {
    fn new(speed: f64, data: &SoundData, rate: f64) -> Self {
        let step = speed * f64::from(data.sample_rate()) / rate;
        Self::of_level(step, level(step, data.levels().len()), rate)
    }

    fn of_level(step: f64, level: usize, rate: f64) -> Self {
        // There are at most a few levels.
        let scale = 0.5_f64.powi(level as i32);
        Self {
            step,
            level,
            scale,
            stretch: Reader::stretch(step * scale),
            edge: EDGE_SECONDS * rate * step,
            // Copied samples need no filter.
            after: if step == 1.0 { 0.0 } else { 32.0 / scale },
        }
    }

    /// Goes on at another speed, from this place on its way through the same copy.
    fn change_speed(&mut self, step: f64, walk: &Walk, rate: f64) {
        let new = Self::of_level(step, self.level, rate);
        // In the middle of the fade before the end, another length would make it jump.
        let is_fading = walk.route.end - walk.place < self.edge.max(new.edge);
        *self = Self {
            edge: if is_fading { self.edge } else { new.edge },
            // It may lie between two samples now, and then the filter is needed at any speed.
            after: 32.0 / self.scale,
            ..new
        };
    }

    fn read(&self, sides: Sides<'_>, place: f64) -> [f32; 2] {
        let place = place * self.scale;
        let (left, right) = sides
            .reader
            .read(self.stretch, sides.left, sides.right, place);
        [left, right]
    }

    fn is_over(&self, walk: &Walk) -> bool {
        let after = if walk.route.own_end { self.after } else { 0.0 };
        walk.route.repeat.is_none() && walk.place >= walk.route.end + after
    }

    /// The sound at this place, and then moves on to the next one.
    fn next(&self, sides: Sides<'_>, walk: &mut Walk) -> [f32; 2] {
        if self.is_over(walk) {
            return [0.0; 2];
        }
        let place = walk.place;
        let mut sound = self.read(sides, place);
        if let Some(repeat) = walk.route.repeat {
            let blended = place - (repeat.end - repeat.blend);
            if blended > 0.0 {
                let earlier = place - (repeat.end - repeat.start);
                let share = (blended / repeat.blend) as f32;
                sound = mix(sound, self.read(sides, earlier), share);
            }
        } else if !walk.route.own_end {
            let left = walk.route.end - place;
            if left < self.edge {
                let gain = (left / self.edge) as f32;
                sound = sound.map(|sample| sample * gain);
            }
        }
        walk.place += self.step;
        walk.wrap();
        sound
    }
}

/// Goes from the first sound to the second as `share` goes from 0 to 1.
fn mix(from: [f32; 2], to: [f32; 2], share: f32) -> [f32; 2] {
    let [left, right] = from;
    [
        left + (to[0] - left) * share,
        right + (to[1] - right) * share,
    ]
}

/// The end of a note whose key came up.
#[derive(Clone, Copy)]
struct Release {
    /// Samples until it is silent.
    left: u64,
    /// How many of the last ones fade.
    fade: u64,
}

/// Everything about a note, except its sound.
#[derive(Clone)]
struct Note {
    key: NoteKey,
    pitch: u8,
    hit: bool,
    /// How many samples of the sound go by in each sample that is played, without a bend.
    step: f64,
    /// How far it is bent, in semitones.
    bend: f32,
    reading: Reading,
    walk: Walk,
    /// Where it should go from now on. Differs from the route of `walk` until the last
    /// change is done.
    route: Route,
    /// Its old way through the sound, or through another copy of it, and how many samples it
    /// can still be heard.
    before: Option<(Walk, Reading, u32)>,
    /// How long it takes to move to another route or copy.
    moving: u32,
    /// From the velocity.
    gain: f32,
    /// How many samples it has played, until the fade at the start is over.
    age: u64,
    fade_in: u64,
    release: Option<Release>,
    /// How it moves by itself.
    lines: Lines,
    /// Whether it ever did.
    has_moved: bool,
    /// How far the wheel bends it, in semitones.
    wheel: f32,
    /// How loud it is by itself, as in `NoteControl`.
    loudness: f32,
    /// How far that may go in one sample.
    most_move: f32,
    /// Nothing of it was heard yet.
    is_new: bool,
    /// Falls from 1 to 0 when something else needs this note to go.
    fade: f32,
    /// How much it falls with each sample, or 0.
    fade_step: f32,
}

impl Note {
    fn new(key: NoteKey, pitch: u8, velocity: u8, part: &Part, values: &Values, rate: f64) -> Self {
        let hit = values.is_hit();
        let route = part.route(!hit && values.repeat > 0.5);
        let mut fade_in = samples(f64::from(values.fade_in) / 1_000.0, rate);
        if part.start > 0 {
            fade_in = fade_in.max(samples(EDGE_SECONDS, rate));
        }
        let loudness = f32::from(velocity.min(127)) / 127.0;
        let reading = Reading::new(values.speed(pitch), &part.data, rate);
        Self {
            key,
            pitch,
            hit,
            step: reading.step,
            bend: 0.0,
            reading,
            walk: Walk {
                place: part.start as f64,
                route,
            },
            route,
            before: None,
            moving: samples(FADE_SECONDS, rate).max(1) as u32,
            gain: loudness * loudness,
            age: 0,
            fade_in,
            release: None,
            lines: Lines::default(),
            has_moved: false,
            wheel: 0.0,
            loudness: 0.0,
            most_move: 1.0 / (lines::LEAST_SECONDS * rate as f32),
            is_new: true,
            fade: 1.0,
            fade_step: 0.0,
        }
    }

    /// Fades out over this many samples, or sooner if it already was.
    fn fade_out(&mut self, samples: u64) {
        self.fade_step = self.fade_step.max(1.0 / samples.max(1) as f32);
    }

    /// How loud it is, without the fade at its start.
    fn level(&self) -> f32 {
        let release = self.release.map_or(1.0, |release| release.gain());
        self.gain * release * self.fade * lines::gain(self.loudness)
    }

    fn is_over(&self) -> bool {
        self.fade <= 0.0
            || self.release.is_some_and(|release| release.left == 0)
            || (self.before.is_none() && self.reading.is_over(&self.walk))
    }

    /// Bends it this far before its first sample.
    fn start_bent(&mut self, semitones: f32, data: &SoundData, rate: f64) {
        if self.bend != semitones {
            self.bend = semitones;
            let step = self.bent_step();
            let level = level(step, data.levels().len());
            self.reading = Reading::of_level(step, level, rate);
        }
    }

    fn bent_step(&self) -> f64 {
        self.step * (f64::from(self.bend) / 12.0).exp2()
    }

    /// Bends it this far from now on.
    fn bend_to(&mut self, semitones: f32, rate: f64) {
        // Along a line, the speed changes with every sample.
        if self.bend != semitones || self.has_moved {
            self.bend = semitones;
            let step = self.bent_step();
            self.reading.change_speed(step, &self.walk, rate);
            if let Some((walk, reading, _)) = &mut self.before {
                reading.change_speed(step, walk, rate);
            }
        }
    }

    /// How far it is bent now, in semitones.
    fn semitones(&self, now: u64) -> f32 {
        if self.has_moved {
            self.wheel + self.lines.pitch.at(now)
        } else {
            self.wheel
        }
    }

    /// Bends it as far as it should be now. Call this once for each step, and when it is told
    /// to move in another way.
    fn follow_bend(&mut self, now: u64, data: &SoundData, rate: f64) {
        self.bend_to(self.semitones(now), rate);
        // As with a new route, the last change is finished first.
        let level = level(self.reading.step, data.levels().len());
        if self.before.is_none() && self.reading.level != level {
            self.change_route();
            let old = self.reading;
            self.reading = Reading {
                edge: old.edge,
                ..Reading::of_level(old.step, level, rate)
            };
            self.reading.after = 32.0 / self.reading.scale;
        }
    }

    /// Moves along a line from now on.
    fn move_along(
        &mut self,
        control: NoteControl,
        line: Line,
        now: u64,
        data: &SoundData,
        rate: f64,
    ) {
        self.lines.set(control, line);
        self.has_moved = true;
        if self.is_new {
            self.loudness = self.lines.loudness.at(now);
            self.start_bent(self.semitones(now), data, rate);
        } else {
            self.follow_bend(now, data, rate);
        }
    }

    /// Stops moving by itself.
    fn stay(&mut self, now: u64, rate: f64) {
        if self.has_moved {
            self.lines.stop(now);
            self.bend_to(self.semitones(now), rate);
        }
    }

    /// Reads this much faster from the next sample on.
    fn speed_up(&mut self, ratio: f64) {
        self.reading.step *= ratio;
        if let Some((_, reading, _)) = &mut self.before {
            reading.step *= ratio;
        }
    }

    /// Starts to move over to the route that it should take.
    fn change_route(&mut self) {
        self.before = Some((self.walk, self.reading, self.moving));
        self.walk.route = self.route;
        self.walk.wrap();
    }

    /// `older` is the copy that `before` reads.
    fn next(&mut self, sides: Sides<'_>, older: Sides<'_>, now: u64) -> [f32; 2] {
        if self.has_moved {
            let to = self.lines.loudness.at(now);
            self.loudness = towards(self.loudness, to, self.most_move);
        }
        if self.before.is_none() && self.walk.route != self.route {
            self.change_route();
        }
        let mut sound = self.reading.next(sides, &mut self.walk);
        if let Some((walk, reading, left)) = &mut self.before {
            let before = reading.next(older, walk);
            sound = mix(sound, before, *left as f32 / self.moving as f32);
            *left -= 1;
            if *left == 0 {
                self.before = None;
            }
        }
        let mut gain = self.level();
        if self.age < self.fade_in {
            gain *= self.age as f32 / self.fade_in as f32;
            self.age += 1;
        }
        if let Some(release) = &mut self.release {
            release.left = release.left.saturating_sub(1);
        }
        self.fade -= self.fade_step;
        sound.map(|sample| sample * gain)
    }
}

impl Release {
    fn gain(&self) -> f32 {
        // `fade` is never 0.
        (self.left as f32 / self.fade as f32).min(1.0)
    }
}

/// A length of time as a whole number of samples.
fn samples(seconds: f64, rate: f64) -> u64 {
    // The cast cannot overflow: it stops at the largest `u64`.
    (seconds * rate).round() as u64
}

/// One place in `Voices`.
#[derive(Clone, Default)]
struct Voice {
    /// The voice keeps its own copy of the sound, because the device may be given another.
    playing: Option<(SoundData, Note)>,
    /// The note that ended here, until `Voices` knows.
    ended: Option<NoteKey>,
}

/// Everything that `prepare` makes.
struct Playing {
    rate: f64,
    reader: &'static Reader,
    volume: Smoother,
    /// How far notes are bent, in semitones. Moves on once for each step.
    bend: Smoother,
    /// Where that is now.
    bend_now: f32,
    /// The sample within the current step.
    sample: usize,
    /// How many samples there have been, for `Line`.
    clock: u64,
    /// One for each place in `Voices`.
    voices: Vec<Voice>,
}

impl Playing {
    fn new(rate: f64, gain: f32, bend: f32) -> Self {
        let step_rate = rate as f32 / STEP as f32;
        Self {
            rate,
            reader: Reader::shared(),
            volume: Smoother::new(rate as f32, FADE_SECONDS as f32, gain),
            bend: Smoother::new(step_rate, WHEEL_SECONDS, bend),
            bend_now: bend,
            sample: 0,
            clock: 0,
            voices: vec![Voice::default(); PLACES],
        }
    }

    fn reset(&mut self) {
        self.sample = 0;
        for voice in &mut self.voices {
            *voice = Voice::default();
        }
    }

    fn notes(&mut self) -> impl Iterator<Item = &mut (SoundData, Note)> {
        self.voices
            .iter_mut()
            .filter_map(|voice| voice.playing.as_mut())
    }

    fn is_quiet(&self) -> bool {
        self.voices.iter().all(|voice| voice.playing.is_none())
    }

    fn set_volume(&mut self, gain: f32) {
        if self.is_quiet() {
            self.volume.jump(gain);
        } else {
            self.volume.set_target(gain);
        }
    }

    fn set_bend(&mut self, semitones: f32) {
        // The next note goes there at once.
        if !self.is_quiet() {
            self.bend.set_target(semitones);
        }
    }

    /// Tells the notes that sound which way to go now.
    fn follow(&mut self, part: Option<&Part>, values: &Values) {
        let fade = samples(FADE_SECONDS, self.rate);
        for (data, note) in self.notes() {
            match part.filter(|part| part.data.is_same(data)) {
                Some(part) => note.route = part.route(!note.hit && values.repeat > 0.5),
                None => note.fade_out(fade),
            }
        }
    }

    /// `bend` is where the wheel is, in semitones.
    fn start(
        &mut self,
        place: usize,
        data: &SoundData,
        mut note: Note,
        values: &Values,
        bend: f32,
    ) {
        if let Some(voice) = self.voices.get_mut(place) {
            // Something quiet may still have been fading here.
            *voice = Voice::default();
        }
        if self.is_quiet() {
            self.volume.jump(values.gain());
            self.bend.jump(bend);
            self.bend_now = bend;
        }
        note.wheel = self.bend_now;
        note.start_bent(note.wheel, data, self.rate);
        if let Some(voice) = self.voices.get_mut(place) {
            voice.playing = Some((data.clone(), note));
        }
    }

    /// Moves the note of a key that is down.
    fn move_note(&mut self, key: NoteKey, control: NoteControl, line: Line) {
        let (now, rate) = (self.clock, self.rate);
        let of_key = |(_, note): &&mut (SoundData, Note)| note.key == key;
        if let Some((data, note)) = self.notes().find(of_key) {
            note.move_along(control, line, now, data, rate);
        }
    }

    fn release(&mut self, place: usize, values: &Values) {
        let (rate, now) = (self.rate, self.clock);
        let voice = self.voices.get_mut(place);
        if let Some((_, note)) = voice.and_then(|voice| voice.playing.as_mut()) {
            note.stay(now, rate);
            note.release = Some(if note.hit {
                Release {
                    left: samples(HIT_SECONDS, rate).max(1),
                    fade: samples(HIT_FADE_SECONDS, rate).max(1),
                }
            } else {
                let fade = samples(f64::from(values.fade_out) / 1_000.0, rate).max(1);
                Release { left: fade, fade }
            });
        }
    }

    /// Makes way for another note. Returns whether the voice is already silent.
    fn cut(&mut self, place: usize) -> bool {
        let fade = samples(CUT_SECONDS, self.rate);
        let Some(voice) = self.voices.get_mut(place) else {
            return true;
        };
        match &mut voice.playing {
            Some((_, note)) => {
                note.fade_out(fade);
                false
            }
            None => true,
        }
    }

    /// Fades the hits on this key, because a new one replaces them.
    fn fade_hits(&mut self, pitch: u8, voices: &mut Voices) {
        let fade = samples(FADE_SECONDS, self.rate);
        for (_, note) in self.notes() {
            if note.hit && note.pitch == pitch {
                note.fade_out(fade);
                // The key may still be down, but it no longer needs the voice.
                voices.note_off(note.key, |_| {});
            }
        }
    }

    /// Tells `Voices` which places are free.
    fn free_silent(&mut self, voices: &mut Voices) {
        for (place, voice) in self.voices.iter_mut().enumerate() {
            if let Some(key) = voice.ended.take() {
                // A sound can end while its key is still down.
                voices.note_off(key, |_| {});
            }
            if voice.playing.is_none() {
                voices.finished(place);
            }
        }
    }

    /// How loud each place is. A note that is still fading in counts at its full level.
    fn loudness(&self) -> [f32; PLACES] {
        let mut loudness = [0.0; PLACES];
        for (loudness, voice) in loudness.iter_mut().zip(&self.voices) {
            if let Some((_, note)) = &voice.playing {
                // One that is on its way out goes before any other.
                let going = if note.fade_step > 0.0 { 0.001 } else { 1.0 };
                *loudness = note.level() * going;
            }
        }
        loudness
    }

    /// Adds the sound to two blocks of the same length, which must be silent.
    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let mut rest = (left, right);
        while !rest.0.is_empty() {
            if self.is_quiet() {
                self.sample = (self.sample + rest.0.len()) % STEP;
                self.clock += rest.0.len() as u64;
                return;
            }
            if self.sample == 0 {
                self.next_step();
            }
            let frames = rest.0.len().min(STEP - self.sample);
            let (left, right) = rest;
            let (left, more_left) = left.split_at_mut(frames);
            let (right, more_right) = right.split_at_mut(frames);
            self.render_within_step(left, right);
            rest = (more_left, more_right);
            self.sample = (self.sample + frames) % STEP;
            self.clock += frames as u64;
        }
    }

    /// Bends every note as far as it should be in the next 16 samples.
    fn next_step(&mut self) {
        self.bend_now = self.bend.next_sample();
        let (bend, rate, now) = (self.bend_now, self.rate, self.clock);
        for (data, note) in self.notes() {
            note.wheel = bend;
            note.follow_bend(now, data, rate);
        }
    }

    fn render_within_step(&mut self, left: &mut [f32], right: &mut [f32]) {
        for voice in &mut self.voices {
            voice.render(self.reader, left, right, self.clock, self.rate);
        }
        for (left, right) in left.iter_mut().zip(right) {
            let volume = self.volume.next_sample();
            *left *= volume;
            *right *= volume;
        }
    }

    /// How many samples until everything is silent, once every key is up.
    fn tail(&self, values: &Values) -> u64 {
        let released = |hit| match hit {
            true => samples(HIT_SECONDS, self.rate),
            false => samples(f64::from(values.fade_out) / 1_000.0, self.rate),
        };
        let notes = (self.voices.iter()).filter_map(|voice| voice.playing.as_ref());
        let left = notes.map(|(_, note)| match note.release {
            Some(release) => release.left,
            None => released(note.hit),
        });
        // A note that starts later lasts this long.
        left.fold(released(values.is_hit()), u64::max)
    }
}

impl Voice {
    fn render(
        &mut self,
        reader: &Reader,
        left: &mut [f32],
        right: &mut [f32],
        now: u64,
        rate: f64,
    ) {
        let Some((data, note)) = &mut self.playing else {
            return;
        };
        let sides = |reading: &Reading| {
            data.levels().get(reading.level).map(|level| Sides {
                reader,
                left: &level.left,
                right: level.right.as_deref(),
            })
        };
        note.is_new = false;
        // How many samples the note still slides for. The same step in pitch is the same ratio
        // in speed.
        let mut sliding = note.lines.pitch.left(now);
        let ratio = (f64::from(note.lines.pitch.slope()) / 12.0).exp2();
        // A move to another copy only begins with a step, or where the note is told to move in
        // another way, so the first stays the same here.
        let older = note
            .before
            .as_ref()
            .map_or(&note.reading, |(_, old, _)| old);
        if let (Some(sides), Some(mut older)) = (sides(&note.reading), sides(older)) {
            for (now, (left, right)) in (now..).zip(left.iter_mut().zip(right)) {
                if note.is_over() {
                    break;
                }
                let [l, r] = note.next(sides, older, now);
                if sliding > 0 {
                    sliding -= 1;
                    note.speed_up(ratio);
                    if sliding == 0 {
                        // Exactly where the line ends.
                        note.bend_to(note.semitones(now + 1), rate);
                    }
                }
                if note.before.is_none() {
                    // From here on, only its route can change.
                    older = sides;
                }
                *left += l;
                *right += r;
            }
        }
        if note.is_over() {
            self.ended = Some(note.key);
            // This frees nothing. See `fq_engine::sample`.
            self.playing = None;
        }
    }
}

fn descriptor() -> DeviceDescriptor {
    let mut id = 0;
    let mut describe = |group: &'static str, name: &'static str, help: &'static str, kind| {
        id += 1;
        ParameterDescriptor {
            id: ParameterId(id),
            name: name.into(),
            group: group.into(),
            main: id <= 4,
            help: Some(help.into()),
            kind,
        }
    };
    let number =
        |unit: &'static str, (min, max), default, curve, smoothing_ms| ParameterKind::Number {
            unit: unit.into(),
            min,
            max,
            default,
            curve,
            smoothing_ms,
        };
    use Curve::{Exponential, Linear};
    DeviceDescriptor {
        id: ID.into(),
        name: "Sampler".into(),
        kind: DeviceKind::Instrument,
        // In the order of their ids.
        parameters: vec![
            describe(
                "Sound",
                "Volume",
                "How loud the sound is. The lowest setting is silent.",
                number("dB", (SILENT_DB, 6.0), 0.0, Linear, 5.0),
            ),
            describe(
                "Sound",
                "Tune",
                "Plays the next notes higher or lower.",
                number("semitones", TUNE, 0.0, Linear, 0.0),
            ),
            describe(
                "Sound",
                "Fade in",
                "How long each note takes to reach its full loudness.",
                number("ms", (0.0, 2_000.0), 0.0, Linear, 0.0),
            ),
            describe(
                "Sound",
                "Fade out",
                "With Hold, how long a note takes to fade after you let go of the key.",
                number("ms", (2.0, 5_000.0), 5.0, Exponential, 0.0),
            ),
            describe(
                "Pitch",
                "Fine tune",
                "Plays the next notes very slightly higher or lower.",
                number("cents", (-100.0, 100.0), 0.0, Linear, 0.0),
            ),
            describe(
                "Pitch",
                "Own pitch",
                "The key that plays the sound exactly as it was recorded.",
                number("", (0.0, 127.0), 48.0, Linear, 0.0),
            ),
            describe(
                "Playing",
                "Play",
                "Hit plays the sound to its end. Hold plays it while the key is down.",
                ParameterKind::Choice {
                    names: vec!["Hit".into(), "Hold".into()],
                    default: 0,
                },
            ),
            describe(
                "Playing",
                "Loop",
                "With Hold, repeats part of the sound for as long as the key is down.",
                ParameterKind::Switch { default: false },
            ),
            describe(
                "Playing",
                "Bend range",
                BEND_RANGE_HELP,
                number("semitones", (0.0, 24.0), 2.0, Linear, 10.0),
            ),
        ],
    }
}
