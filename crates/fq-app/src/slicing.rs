//! Cutting a loop into pieces for the pads of a drum rack, with the notes that play it back
//! as it was. Nothing here changes the song: [`rack`] returns the edits, which are made as
//! one undo step.
//!
//! Each piece plays a little way into the next one and fades out there, while the next one
//! fades in. The two fades add up to the sound as it was, so that the pieces in their own
//! places are the loop again, and a piece that is moved does not click.

use std::ops::Range;

use fq_devices::sampler;
use fq_model::{
    Chain, Clip, ClipTimes, Command, ControlId, EditError, Effect, Note, Pad, PadInfo, Song, Sound,
    SoundFile, Track, TrackId, Zone,
};
use fq_time::{TICKS_PER_SIXTEENTH, bar_start};

use crate::{loop_name::loop_tempo, sound_panel::OWN_PITCH, studio::tracks};

/// A loop gives one piece to each pad, at most.
pub const MOST: usize = Track::MOST_PADS;
/// The note of the first piece, which is the first pad that shows.
const FIRST_NOTE: u8 = 36;
/// How long two pieces next to each other overlap. The sampler fades over this long.
const OVERLAP_SECONDS: f64 = 0.002;
/// No piece is shorter than this, so that each can be heard.
pub const SHORTEST_SECONDS: f64 = 0.02;
/// The sampler's Volume, Tune, Fade in, Fade out and Fine tune.
const VOLUME: ControlId = ControlId(1);
const TUNE: ControlId = ControlId(2);
const FADE_IN: ControlId = ControlId(3);
const FADE_OUT: ControlId = ControlId(4);
const FINE_TUNE: ControlId = ControlId(5);

/// Where to cut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Method {
    /// Where something is struck.
    Hits,
    Beat,
    HalfBeat,
    QuarterBeat,
    /// Into this many pieces of the same length.
    Equal(u8),
}

impl Method {
    pub const ALL: [Self; 7] = [
        Self::Hits,
        Self::Beat,
        Self::HalfBeat,
        Self::QuarterBeat,
        Self::Equal(4),
        Self::Equal(8),
        Self::Equal(16),
    ];

    pub fn name(self) -> String {
        match self {
            Self::Hits => "At the hits".into(),
            Self::Beat => "Every beat".into(),
            Self::HalfBeat => "Every half beat".into(),
            Self::QuarterBeat => "Every quarter beat".into(),
            Self::Equal(count) => format!("{count} equal parts"),
        }
    }
}

/// The loop that is cut.
#[derive(Clone, Debug, PartialEq)]
pub struct Loop {
    pub sound: SoundFile,
    /// The samples of the file that are the loop.
    pub region: Range<u64>,
}

impl Loop {
    pub fn frames(&self) -> u64 {
        self.region.end.saturating_sub(self.region.start)
    }

    pub fn seconds(&self) -> f64 {
        self.frames() as f64 / f64::from(self.sound.sample_rate.max(1))
    }

    /// How many samples one beat of the loop lasts. Its name may say its tempo. If not, it is
    /// taken to be a whole number of bars, at the tempo that is nearest the song's.
    pub fn beat_frames(&self, song_bpm: f64) -> f64 {
        let seconds = self.seconds();
        let bpm = loop_tempo(&self.sound.name, seconds).map_or_else(
            || {
                let bars = [0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0];
                let tempos = bars.map(|bars| bars * 4.0 * 60.0 / seconds.max(1e-9));
                // The nearest as a ratio, because half as fast is as far off as twice.
                let away = |bpm: &f64| (bpm / song_bpm).ln().abs();
                let nearest = tempos
                    .into_iter()
                    .min_by(|a, b| away(a).total_cmp(&away(b)));
                nearest.unwrap_or(song_bpm)
            },
            |(bpm, _)| bpm,
        );
        f64::from(self.sound.sample_rate) * 60.0 / bpm
    }

    /// Where the cuts are, apart from the start and the end of the loop. `Method::Hits` has
    /// none here: they are found by listening.
    pub fn cuts(&self, method: Method, song_bpm: f64) -> Vec<u64> {
        let step = match method {
            Method::Hits => return Vec::new(),
            Method::Beat => self.beat_frames(song_bpm),
            Method::HalfBeat => self.beat_frames(song_bpm) / 2.0,
            Method::QuarterBeat => self.beat_frames(song_bpm) / 4.0,
            Method::Equal(count) => self.frames() as f64 / f64::from(count.max(1)),
        };
        // One more than fit shows that there are too many.
        let places = (1..=MOST).map(|i| (i as f64 * step).round() as u64);
        let places = places.map(|offset| self.region.start.saturating_add(offset));
        self.tidy(places)
    }

    /// These places in order, each moved to where a piece can start, without those that would
    /// leave a piece too short to hear.
    ///
    /// A piece starts a whole number of three-hundredths of a second after the loop does.
    /// Then it starts on a whole sample at 44.1 and 48 kHz, whatever the file's rate is.
    pub fn tidy(&self, places: impl IntoIterator<Item = u64>) -> Vec<u64> {
        let grain = u64::from(grain(self.sound.sample_rate));
        let shortest = (SHORTEST_SECONDS * f64::from(self.sound.sample_rate)).ceil() as u64;
        let shortest = shortest.max(Zone::SHORTEST);
        let start = self.region.start;
        let mut places: Vec<u64> = places
            .into_iter()
            .filter(|place| *place > start)
            .map(|place| start + (place - start + grain / 2) / grain * grain)
            .collect();
        places.sort_unstable();
        let mut last = start;
        places.retain(|&place| {
            let keep = place >= last + shortest && place + shortest <= self.region.end;
            if keep {
                last = place;
            }
            keep
        });
        places
    }

    /// The part of the file that each piece has, without the overlap.
    pub fn pieces(&self, cuts: &[u64]) -> Vec<Range<u64>> {
        let starts = std::iter::once(self.region.start).chain(cuts.iter().copied());
        let ends = cuts.iter().copied().chain([self.region.end]);
        starts.zip(ends).map(|(start, end)| start..end).collect()
    }

    /// What each pad plays. With `play_on`, each carries on through the rest of the sound.
    /// `speed` is how many times faster than recorded the pads play.
    pub fn zones(&self, cuts: &[u64], play_on: bool, speed: f64) -> Vec<Zone> {
        // The sampler fades over the same time however fast it plays.
        let overlap = OVERLAP_SECONDS * speed * f64::from(self.sound.sample_rate);
        let overlap = overlap.round() as u64;
        let zone = |piece: Range<u64>| {
            let own_end = piece.end.saturating_add(overlap).min(self.region.end);
            Zone {
                sound: self.sound.clone(),
                start: piece.start,
                end: if play_on { self.sound.frames } else { own_end },
                // A piece is played once, so this keeps where it stops by itself.
                loop_start: piece.start,
                loop_end: own_end,
            }
        };
        self.pieces(cuts).into_iter().map(zone).collect()
    }
}

/// How many samples apart two places are that a piece can start at.
pub fn grain(sample_rate: u32) -> u32 {
    let (mut a, mut b) = (sample_rate.max(1), 300);
    while b != 0 {
        (a, b) = (b, a % b);
    }
    sample_rate.max(1) / a
}

/// The usual rates of a speaker, the most usual first.
const RATES: [f64; 4] = [48_000.0, 44_100.0, 96_000.0, 88_200.0];

/// The tick on which a note starts this long after one at `at`. The engine starts a note on
/// the sample nearest to its tick, so this is chosen to give the very sample that is that
/// long after, at as many of the usual rates as one tick can.
fn tick_after(tick_seconds: f64, at: i64, seconds: f64) -> i64 {
    let ideal = at as f64 + seconds / tick_seconds;
    let (mut low, mut high) = (f64::MIN, f64::MAX);
    for rate in RATES {
        let per_tick = tick_seconds * rate;
        let sample = (at as f64 * per_tick).round() + (seconds * rate).round();
        // The ticks that round to that sample, a hair inside, for the rounding of these sums.
        let from = low.max((sample - 0.499) / per_tick);
        let to = high.min((sample + 0.499) / per_tick);
        if from.ceil() <= to.floor() {
            (low, high) = (from, to);
        }
    }
    let low = low.ceil();
    ideal.round().clamp(low, high.floor().max(low)) as i64
}

/// A cut and a hit this near each other are the same one.
const SAME_SECONDS: f64 = 0.03;

/// What someone has done to the cuts by hand. The others are worked out again whenever the
/// way of cutting or the sensitivity changes, and these stay.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Marks {
    added: Vec<u64>,
    removed: Vec<u64>,
}

impl Marks {
    /// The cuts, from those that were worked out.
    pub fn cuts(&self, source: &Loop, worked_out: &[u64]) -> Vec<u64> {
        let same = (SAME_SECONDS * f64::from(source.sound.sample_rate)) as u64;
        let near = |places: &[u64], at: u64| places.iter().any(|p| p.abs_diff(at) < same);
        let added = source.tidy(self.added.iter().copied());
        let others = source.tidy(worked_out.iter().copied());
        let others = others
            .into_iter()
            .filter(|&at| !near(&self.removed, at) && !near(&added, at));
        // Those by hand are kept where two would be too near each other.
        source.tidy(added.iter().copied().chain(others))
    }

    /// A place too near an end of the loop adds nothing.
    pub fn add(&mut self, source: &Loop, at: u64) {
        self.added.extend(source.tidy([at]));
    }

    /// Takes away the cut that is here. One that was worked out stays away.
    pub fn remove(&mut self, cut: u64) {
        let before = self.added.len();
        self.added.retain(|&at| at != cut);
        if self.added.len() == before {
            self.removed.push(cut);
        }
    }

    /// Moves the cut that is here. It is then one that was placed by hand.
    pub fn shift(&mut self, source: &Loop, cut: u64, to: u64) {
        if !source.tidy([to]).is_empty() {
            self.remove(cut);
            self.add(source, to);
        }
    }

    /// Forgets which worked-out cuts were taken away, because they are worked out anew.
    pub fn forget_removed(&mut self) {
        self.removed.clear();
    }
}

/// What a pad made from a piece of a loop stops at, if it is changed: at its own end or at
/// the sound's. `None` if this is not such a piece.
pub fn other_end(zone: &Zone) -> Option<u64> {
    let frames = zone.sound.frames;
    if zone.loop_start != zone.start || zone.loop_end >= frames {
        return None;
    }
    if zone.end == zone.loop_end {
        Some(frames)
    } else {
        (zone.end == frames).then_some(zone.loop_end)
    }
}

/// What the new rack takes from the track that had the loop, so that it sounds the same.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Levels {
    pub volume_db: f32,
    pub pan: f32,
    /// The controls of the sampler that played it, or 0.
    pub sampler_db: f32,
    pub tune: f32,
    pub fine_tune: f32,
    pub fade_in: f32,
    pub fade_out: f32,
    pub effects: Vec<Effect>,
}

impl Levels {
    /// How many times faster than recorded the sound plays.
    pub fn speed(&self) -> f64 {
        ((f64::from(self.tune) + f64::from(self.fine_tune) / 100.0) / 12.0).exp2()
    }
}

/// The edits that make a drum rack with a pad for each piece, and a clip whose notes play the
/// loop as it was, from `at` on. Returns the new track too.
pub fn rack(
    song: &Song,
    (source, cuts, play_on): (&Loop, &[u64], bool),
    at: i64,
    levels: &Levels,
) -> Result<(Vec<Command>, TrackId, fq_model::ClipId), EditError> {
    let speed = levels.speed();
    let zones = source.zones(cuts, play_on, speed);
    if zones.len() > MOST {
        return Err(EditError::TooManyPads);
    }
    let tempo = song.tempo();
    let rate = f64::from(source.sound.sample_rate.max(1));
    let tick_of = |place: u64| {
        let seconds = (place - source.region.start) as f64 / rate / speed;
        tick_after(tempo.seconds(1), at, seconds)
    };
    let starts: Vec<i64> = zones.iter().map(|zone| tick_of(zone.start)).collect();
    let end = tick_of(source.region.end);
    // Whole bars, unless it is only a hair longer than some.
    let length = end - at - TICKS_PER_SIXTEENTH / 4;
    let bars = (length.max(1) + bar_start(1) - 1) / bar_start(1);
    let length = bar_start(bars).min(Song::LONGEST - at);
    let stem = crate::drop::track_name(std::path::Path::new(&source.sound.name));

    let mut song = song.clone();
    let mut edits = Vec::new();
    let mut add = |song: &mut Song, command: Command| {
        song.apply(command.clone())?;
        edits.push(command);
        Ok::<_, EditError>(())
    };
    let (id, clip_id) = (song.new_track_id(), song.new_clip_id());
    let mut info = song.new_track_info();
    info.name = tracks::free_name(&song, &stem);
    (info.volume_db, info.pan) = (levels.volume_db, levels.pan);
    let color = info.color;
    let track = Track::new(info, song.new_device_id())
        .with_kind(Track::RACK)
        .with_clip(clip_id, Clip::new(ClipTimes::new(at, length)));
    add(
        &mut song,
        Command::AddTrack(id, usize::MAX, Box::new(track)),
    )?;
    for effect in &levels.effects {
        let effect = Box::new(effect.clone());
        let device = song.new_device_id();
        let chain = Chain::Track(id);
        add(
            &mut song,
            Command::AddEffect(chain, device, usize::MAX, effect),
        )?;
    }
    let last = zones.len().saturating_sub(1);
    let mut pads = Vec::new();
    for (i, zone) in zones.into_iter().enumerate() {
        let note = FIRST_NOTE + i as u8;
        let mut sound = Sound::default();
        sound.set_control(OWN_PITCH, Some(note.into()))?;
        // The loop's own fades are at its two ends.
        let fade_in = if i == 0 { levels.fade_in } else { 0.0 };
        let fade_out = if i == last { levels.fade_out } else { 0.0 };
        for (control, value) in [
            (VOLUME, levels.sampler_db),
            (TUNE, levels.tune),
            (FINE_TUNE, levels.fine_tune),
            (FADE_IN, fade_in),
            (FADE_OUT, fade_out),
        ] {
            if value != 0.0 {
                sound.set_control(control, Some(value))?;
            }
        }
        let info = PadInfo {
            note,
            name: tracks::numbered(&stem, i as u64 + 1),
            color,
            volume_db: 0.0,
            pan: 0.0,
            muted: false,
            cut_by: Default::default(),
        };
        let pad = Pad::new(info.clone(), song.new_device_id())
            .with_kind(sampler::ID)
            .with_sound(sound)
            .with_zone(Some(zone));
        let pad_id = song.new_pad_id();
        add(&mut song, Command::AddPad(id, pad_id, Box::new(pad)))?;
        pads.push((pad_id, info));
        let next = starts.get(i + 1).copied().unwrap_or(end);
        let played = Note {
            pitch: note,
            start: starts[i] - at,
            length: (next - starts[i]).max(1),
            // Full strength plays a sound as loud as it is.
            velocity: fq_model::MIDI_MAX,
        };
        let note_id = song.new_note_id();
        add(&mut song, Command::AddNote(clip_id, note_id, played))?;
    }
    // A piece that plays on stops where another begins, so that the loop is not heard on top
    // of itself.
    if play_on {
        for (pad, info) in &pads {
            let mut info = info.clone();
            let others = pads.iter().map(|(other, _)| *other);
            info.cut_by = others.filter(|other| other != pad).collect();
            add(&mut song, Command::ChangePad(*pad, info))?;
        }
    }
    Ok((edits, id, clip_id))
}

#[cfg(test)]
#[path = "slicing_tests.rs"]
mod tests;
