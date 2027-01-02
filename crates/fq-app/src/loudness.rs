//! How loud each track has been: the shapes behind the notes of its clips, and how the line
//! beside it falls.

use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, Instant},
};

use fq_model::{
    Clip, ClipId, ClipTimes, DeviceId, Effect, MoveKind, Note, NoteId, NoteMoves, PadId, PadInfo,
    Song, Sound, Timing, Track, TrackId, Zone,
};
use fq_time::{TICKS_PER_QUARTER, TICKS_PER_SIXTEENTH, Tempo};

/// The stretch of a clip that one level of its shape covers.
pub const STEP: i64 = TICKS_PER_SIXTEENTH / 2;
/// The bottom of the scale. Anything quieter is nothing. The same as on a card's meter.
const QUIETEST_DB: f32 = -48.0;
/// A line sinks from full to nothing in this long.
const FALL: Duration = Duration::from_millis(300);
/// A line turns from whole to showing a level, and back, in this long.
const TURN: Duration = Duration::from_millis(250);
/// A shape that no longer fits is gone in this long.
const FADE: Duration = Duration::from_millis(160);
/// A level that is read after longer than this belongs to no place in particular.
const LONGEST_GAP: Duration = Duration::from_millis(250);
/// After a longer wait between two frames, things move as if it had been this long.
const LONGEST_MOVE: Duration = Duration::from_millis(100);
/// A playhead that moves on further than this between two readings has jumped.
const JUMP: i64 = TICKS_PER_QUARTER;

/// How high a level reaches, from 0 to 1.
pub fn height(level: f32) -> f32 {
    ((20.0 * level.log10() - QUIETEST_DB) / -QUIETEST_DB).clamp(0.0, 1.0)
}

/// How loud a clip was, for each 32nd note from where it starts. 0 is silent or not yet played.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shape {
    levels: Vec<u8>,
}

impl Shape {
    /// Keeps `level` for this stretch of the clip, in ticks from its start. A place that this
    /// pass enters is first emptied. After that, the highest counts.
    pub fn hear(&mut self, from: i64, to: i64, level: f32) {
        let from = from.max(0);
        // Rounded to the nearest of the 256 heights that a byte holds.
        let level = (height(level) * 255.0).round() as u8;
        let places = from / STEP..=(to.max(from + 1) - 1) / STEP;
        for place in places {
            let enters = place * STEP >= from;
            let place = place as usize;
            if place >= self.levels.len() {
                self.levels.resize(place + 1, 0);
            }
            let kept = if enters { 0 } else { self.levels[place] };
            self.levels[place] = kept.max(level);
        }
    }

    pub fn levels(&self) -> &[u8] {
        &self.levels
    }
}

/// What a clip was like when its shape was heard, apart from where it is.
#[derive(PartialEq)]
struct Content {
    times: ClipTimes,
    notes: Vec<(NoteId, Note)>,
    moves: [Vec<(i64, i16)>; MoveKind::ALL.len()],
    note_moves: Vec<(NoteId, Arc<NoteMoves>)>,
    timing: Option<Timing>,
}

impl Content {
    fn of(clip: &Clip) -> Self {
        Self {
            times: ClipTimes {
                start: 0,
                ..clip.times()
            },
            notes: clip.notes().collect(),
            moves: MoveKind::ALL.map(|kind| clip.moves(kind).collect()),
            note_moves: clip
                .moving_notes()
                .map(|(id, moves)| (id, Arc::clone(moves)))
                .collect(),
            timing: clip.timing(),
        }
    }
}

/// A pad, apart from its name and colour.
#[derive(PartialEq)]
struct PadSound {
    id: PadId,
    info: PadInfo,
    kind: String,
    sound: Sound,
    zone: Option<Zone>,
    effects: Vec<(DeviceId, Effect)>,
}

/// What shapes the sound of a track, and how fast the song goes. Not its name, colour or
/// mute.
#[derive(PartialEq)]
struct Voice {
    track: TrackId,
    tempo: Tempo,
    volume_db: f32,
    pan: f32,
    kind: String,
    sound: Sound,
    zone: Option<Zone>,
    effects: Vec<(DeviceId, Effect)>,
    pads: Vec<PadSound>,
}

impl Voice {
    fn of(song: &Song, id: TrackId, track: &Track) -> Self {
        let pads = track.pads().map(|(id, pad)| PadSound {
            id,
            info: PadInfo {
                name: String::new(),
                color: 0,
                ..pad.info().clone()
            },
            kind: pad.kind().to_owned(),
            sound: pad.instrument().1.clone(),
            zone: pad.zone().cloned(),
            effects: pad.effects().map(|(id, e)| (id, e.clone())).collect(),
        });
        Self {
            track: id,
            tempo: song.tempo(),
            volume_db: track.info().volume_db,
            pan: track.info().pan,
            kind: track.kind().to_owned(),
            sound: track.instrument().1.clone(),
            zone: track.zone().cloned(),
            effects: track.effects().map(|(id, e)| (id, e.clone())).collect(),
            pads: pads.collect(),
        }
    }
}

struct Heard {
    shape: Shape,
    content: Content,
    voice: Arc<Voice>,
}

/// How the line beside a track looks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    /// From 0, whole and in its normal colour, to 1, faint with the level over it.
    pub turned: f32,
    /// How high the level reaches, from 0 to 1.
    pub level: f32,
}

/// Where the playhead was when a level was last read.
#[derive(Clone, Copy)]
struct Place {
    at: i64,
    when: Instant,
    /// The stretch from here is the first of a pass.
    fresh: bool,
}

pub struct Loudness {
    clips: BTreeMap<ClipId, Heard>,
    /// Shapes that no longer fit, with how much of them is left.
    fading: BTreeMap<ClipId, (Shape, f32)>,
    levels: BTreeMap<TrackId, f32>,
    turned: f32,
    place: Option<Place>,
    last: Option<Instant>,
    moving: bool,
    /// Changes happen at once.
    at_once: bool,
}

impl Default for Loudness {
    fn default() -> Self {
        Self {
            clips: BTreeMap::new(),
            fading: BTreeMap::new(),
            levels: BTreeMap::new(),
            turned: 0.0,
            place: None,
            last: None,
            moving: false,
            // Until the window says what may move.
            at_once: true,
        }
    }
}

impl Loudness {
    pub fn set_at_once(&mut self, at_once: bool) {
        self.at_once = at_once;
    }

    /// Takes in the level of each track since the last call, where `heard` says whether it
    /// can be heard and `position` is the playhead. Returns whether anything changed.
    pub fn follow(
        &mut self,
        song: &Song,
        levels: &[(TrackId, f32)],
        heard: impl Fn(TrackId) -> bool,
        position: Option<i64>,
        now: Instant,
    ) -> bool {
        let mut changed = self.follow_lines(levels, &heard, position.is_some(), now);
        let last = self.place.take();
        let Some(at) = position else {
            return changed;
        };
        let jumped = last.is_some_and(|last| !(0..=JUMP).contains(&(at - last.at)));
        self.place = Some(Place {
            at,
            when: now,
            fresh: last.is_none() || jumped,
        });
        let Some(last) = last else {
            return changed;
        };
        if now.saturating_duration_since(last.when) > LONGEST_GAP {
            return changed;
        }
        // At a jump, what was heard belongs to the old place.
        let stretch = if jumped {
            last.at..last.at + 1
        } else {
            last.at..at.max(last.at + 1)
        };
        for &(id, level) in levels {
            let Some(track) = song.track(id).filter(|_| heard(id)) else {
                continue;
            };
            let mut voice = None;
            for (clip_id, clip) in track.clips() {
                let times = clip.times();
                if stretch.end <= times.start || stretch.start >= times.end() {
                    continue;
                }
                let mut from = (stretch.start - times.start).max(0);
                if last.fresh {
                    from -= from % STEP;
                }
                let to = (stretch.end.min(times.end())) - times.start;
                let kept = self.clips.entry(clip_id).or_insert_with(|| {
                    let voice = voice.get_or_insert_with(|| Arc::new(Voice::of(song, id, track)));
                    Heard {
                        shape: Shape::default(),
                        content: Content::of(clip),
                        voice: Arc::clone(voice),
                    }
                });
                let before = level_at(&kept.shape, from);
                kept.shape.hear(from, to, level);
                changed |= before != level_at(&kept.shape, from) || to / STEP != from / STEP;
            }
        }
        changed
    }

    /// Moves the lines and the fading shapes on. Returns whether anything changed.
    fn follow_lines(
        &mut self,
        levels: &[(TrackId, f32)],
        heard: &impl Fn(TrackId) -> bool,
        plays: bool,
        now: Instant,
    ) -> bool {
        // After a rest, everything starts from where it is.
        let passed = match self.last {
            Some(last) if self.moving || plays => {
                now.saturating_duration_since(last).min(LONGEST_MOVE)
            }
            _ => Duration::ZERO,
        };
        self.last = Some(now);
        let at_once = self.at_once;
        let part = |of: Duration| passed.as_secs_f32() / of.as_secs_f32();
        let mut changed = false;
        let fall = part(FALL);
        let old = std::mem::take(&mut self.levels);
        let (mut sounds, mut falling) = (plays, false);
        for &(id, level) in levels {
            let level = if heard(id) { height(level) } else { 0.0 };
            sounds |= level > 0.0;
            let before = old.get(&id).copied().unwrap_or(0.0);
            // Up at once, and down in its own time.
            let mut shown = level.max(before - fall);
            if !heard(id) || shown < 0.001 {
                shown = 0.0;
            }
            changed |= shown != before;
            falling |= shown > level;
            if shown > 0.0 {
                self.levels.insert(id, shown);
            }
        }
        // The line turns whole as soon as there is nothing to hear, while what is left of a
        // level still sinks.
        // Where nothing may move, the line waits for what is left of a level to go.
        sounds |= at_once && !self.levels.is_empty();
        let target = if sounds { 1.0 } else { 0.0 };
        let turn = if at_once { 1.0 } else { part(TURN) };
        let turned = if sounds {
            (self.turned + turn).min(target)
        } else {
            (self.turned - turn).max(target)
        };
        changed |= turned != self.turned;
        self.turned = turned;
        let fade = if at_once { 1.0 } else { part(FADE) };
        changed |= !self.fading.is_empty();
        self.fading.retain(|_, (_, left)| {
            *left -= fade;
            *left > 0.001
        });
        if turned == 0.0 && !sounds {
            self.levels.clear();
            falling = false;
        }
        // A level that holds still asks for no frames.
        self.moving = !at_once && (falling || turned != target || !self.fading.is_empty());
        changed
    }

    /// Keeps the shape of a clip that recording has just changed, because what was added is
    /// what was just heard. Call it before the next [`show`](Self::show).
    pub fn recorded(&mut self, song: &Song, clip: ClipId) {
        if let (Some(kept), Some(now)) = (self.clips.get_mut(&clip), song.clip(clip)) {
            kept.content = Content::of(now);
        }
    }

    /// Lets go of every shape that no longer fits the song.
    pub fn show(&mut self, song: &Song) {
        let mut voices = BTreeMap::new();
        for (id, track) in song.tracks() {
            if track
                .clips()
                .any(|(clip, _)| self.clips.contains_key(&clip))
            {
                voices.insert(id, Voice::of(song, id, track));
            }
        }
        let fading = &mut self.fading;
        let moving = &mut self.moving;
        let at_once = self.at_once;
        self.clips.retain(|id, kept| {
            let track = song.track(kept.voice.track);
            let fits = track.and_then(|track| {
                let (_, clip) = track.clips().find(|(other, _)| other == id)?;
                let voice = voices.get(&kept.voice.track)?;
                Some(*kept.voice == *voice && kept.content == Content::of(clip))
            });
            if fits == Some(true) {
                return true;
            }
            if !at_once {
                fading.insert(*id, (std::mem::take(&mut kept.shape), 1.0));
                *moving = true;
            }
            false
        });
    }

    /// Forgets everything, as for another song.
    pub fn clear(&mut self) {
        *self = Self {
            at_once: self.at_once,
            ..Self::default()
        };
    }

    pub fn line(&self, track: TrackId) -> Line {
        Line {
            turned: self.turned,
            level: self.levels.get(&track).copied().unwrap_or(0.0),
        }
    }

    /// The shape of a clip, and how much of it is left, from 1 down to 0.
    pub fn shape(&self, clip: ClipId) -> Option<(&Shape, f32)> {
        let heard = self.clips.get(&clip).map(|heard| (&heard.shape, 1.0));
        heard.or_else(|| self.fading.get(&clip).map(|(shape, left)| (shape, *left)))
    }

    /// The shape of a clip, if it has one that still fits.
    #[cfg(test)]
    pub fn fits(&self, clip: ClipId) -> Option<&Shape> {
        self.clips.get(&clip).map(|heard| &heard.shape)
    }

    /// Whether something still falls or fades, so that another frame must follow.
    pub fn is_moving(&self) -> bool {
        self.moving
    }
}

fn level_at(shape: &Shape, tick: i64) -> Option<u8> {
    shape.levels.get((tick / STEP) as usize).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The level of this many decibels, where 1 is full.
    fn db(db: f32) -> f32 {
        10f32.powf(db / 20.0)
    }

    #[test]
    fn the_scale_runs_from_minus_48_to_0_decibels() {
        assert_eq!(height(0.0), 0.0);
        for (level, expected) in [
            (-60.0, 0.0),
            (-48.0, 0.0),
            (-24.0, 0.5),
            (0.0, 1.0),
            (6.0, 1.0),
        ] {
            let height = height(db(level));
            assert!((height - expected).abs() < 1e-4, "{level}: {height}");
        }
    }

    #[test]
    fn a_place_keeps_the_highest_of_a_pass_and_the_next_pass_replaces_it() {
        let mut shape = Shape::default();
        shape.hear(0, STEP / 4, db(-24.0));
        shape.hear(STEP / 4, STEP / 2, db(0.0));
        shape.hear(STEP / 2, STEP, db(-36.0));
        assert_eq!(shape.levels(), [255]);
        shape.hear(0, STEP / 2, db(-24.0));
        assert_eq!(shape.levels(), [128]);
        // Nothing before where it was heard.
        shape.hear(3 * STEP, 4 * STEP + 1, db(0.0));
        assert_eq!(shape.levels(), [128, 0, 0, 255, 255]);
    }

    #[test]
    fn a_place_outside_the_clip_is_left_alone() {
        let mut shape = Shape::default();
        shape.hear(-STEP, 0, db(0.0));
        assert_eq!(shape.levels(), [255]);
    }

    /// A song with one clip of one bar, and what follows it.
    struct Fake {
        loudness: Loudness,
        song: Song,
        track: TrackId,
        clip: ClipId,
        start: Instant,
        ms: u64,
    }

    impl Fake {
        fn new() -> Self {
            let song = Song::default();
            let (track, first) = song.tracks().next().unwrap();
            let clip = first.clips().next().unwrap().0;
            let mut loudness = Loudness::default();
            loudness.set_at_once(false);
            Self {
                loudness,
                track,
                clip,
                song,
                start: Instant::now(),
                ms: 0,
            }
        }

        /// Reads this level, `ms` after the last, with the playhead here.
        fn read(&mut self, ms: u64, level: f32, position: Option<i64>) -> bool {
            self.ms += ms;
            let now = self.start + Duration::from_millis(self.ms);
            let levels = [(self.track, level)];
            self.loudness
                .follow(&self.song, &levels, |_| true, position, now)
        }

        fn levels(&self) -> &[u8] {
            let shape = self.loudness.shape(self.clip);
            shape.map_or(&[], |(shape, _)| shape.levels())
        }
    }

    #[test]
    fn when_the_playhead_jumps_the_level_belongs_to_the_old_place() {
        let mut fake = Fake::new();
        fake.read(10, 0.0, Some(0));
        fake.read(10, db(-24.0), Some(STEP));
        assert_eq!(fake.levels(), [128]);
        fake.read(10, db(0.0), Some(20 * STEP));
        assert_eq!(fake.levels(), [128, 255], "not what was passed");
        // The first stretch after it takes the whole of the place where it lands.
        fake.read(10, db(-36.0), Some(20 * STEP + STEP / 2));
        assert_eq!(fake.levels()[20], 64);
        // The loop goes round.
        fake.read(10, db(-36.0), Some(STEP / 2));
        fake.read(10, db(-36.0), Some(STEP));
        assert_eq!(fake.levels()[0], 64, "the new pass replaces the old");
    }

    #[test]
    fn after_a_long_gap_the_shape_is_left_as_it_was() {
        let mut fake = Fake::new();
        fake.read(10, 0.0, Some(0));
        fake.read(10, db(-24.0), Some(STEP));
        fake.read(260, db(0.0), Some(2 * STEP));
        assert_eq!(fake.levels(), [128]);
        fake.read(10, db(0.0), Some(3 * STEP));
        assert_eq!(fake.levels(), [128, 0, 255]);
    }

    #[test]
    fn the_line_rises_at_once_and_is_down_in_0_3_s() {
        let mut fake = Fake::new();
        assert!(!fake.read(0, 0.0, None));
        assert!(!fake.loudness.is_moving());
        fake.read(500, 1.0, None);
        assert_eq!(fake.loudness.line(fake.track).level, 1.0);
        // Turning to show the level, over 0.25 s.
        for _ in 0..30 {
            fake.read(10, 1.0, None);
        }
        assert_eq!(fake.loudness.line(fake.track).turned, 1.0);
        assert!(!fake.loudness.is_moving(), "a level that holds");
        // Playing on, so that it does not turn back.
        for _ in 0..15 {
            fake.read(10, 0.0, Some(0));
        }
        let halfway = fake.loudness.line(fake.track).level;
        assert!((0.4..0.65).contains(&halfway), "{halfway}");
        for _ in 0..16 {
            fake.read(10, 0.0, Some(0));
        }
        assert_eq!(fake.loudness.line(fake.track).level, 0.0);
        assert_eq!(fake.loudness.line(fake.track).turned, 1.0);
        // Stopped and silent, it turns whole again over 0.25 s.
        for _ in 0..30 {
            fake.read(10, 0.0, None);
        }
        assert_eq!(fake.loudness.line(fake.track).turned, 0.0);
        assert!(!fake.loudness.is_moving());
        assert!(!fake.read(500, 0.0, None), "nothing to draw");
    }
}
