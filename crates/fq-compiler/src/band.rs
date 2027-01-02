//! Plays every track of a song together.
//!
//! ```text
//! conductor → player → effects → channel → wait ┐
//!           → player → effects → channel → wait ┼→ main output
//!           → player → effects → channel → wait ┘
//! ```
//!
//! A drum rack has its pads between its player and its effects. See [`rack`](crate::rack).
//!
//! Some effects delay the sound. Every other track then waits, so that all stay in time.
//!
//! The metronome is one more player and channel, while it is on or counts in. A file that is
//! being heard before it is used has some nodes of its own. See [`file`](crate::file).

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fmt;
use std::ops::{Range, RangeInclusive};
use std::sync::Arc;

use fq_devices::arpeggiator::{self, Arpeggiator};
use fq_devices::click::{self, Click, Kind};
use fq_engine::align::{Align, AlignControls};
use fq_engine::channel::{Channel, ChannelControls, MainControls, MainOutput};
use fq_engine::conductor::{Conductor, ConductorControls};
use fq_engine::dealer::Dealer;
use fq_engine::device::{Device, DeviceKind};
use fq_engine::engine::{Controller, Engine, SubmitErrorReason};
use fq_engine::live::LiveReceiver;
use fq_engine::live::Starts;
use fq_engine::meter::{Peak, Piece, Reading};
use fq_engine::phrase::{Phrase, PhrasePlace};
use fq_engine::plan::{GraphSpec, Node, NodeId, compile};
use fq_engine::player::{
    BlockClock, Clicks, LiveAction, LiveNote, Pattern, PatternError, PatternMove, PatternNote,
    PatternSlide, Place, Played, Player, PlayerBusy, PlayerControls, Sounding,
};
use fq_engine::sample::{Recordings, Run, Runs, Sample};
use fq_engine::scope::Scope;
use fq_engine::swell::Pedals;
use fq_engine::workers::WorkerHandle;
use fq_model::{DeviceId, Effect, PadId, Song, Track, TrackId, TrackInfo};
use fq_time::{TICKS_PER_QUARTER, TICKS_PER_SIXTEENTH, bar_at, bar_start};

use crate::align::{Stop, waits};
use crate::file::{self, FilePlay, HeardFile};
use crate::moves::{held_notes, track_moves, uses_pedal};
use crate::note_moves::{Heard, add_slides};
use crate::rack::{MakeInstrument, Rack};
use crate::row::{Controls, MakeEffect, Row, Tools, new_controls, send_controls};
use crate::runs::runs;
use crate::sounds::{self, Sounds};

const CONDUCTOR: NodeId = NodeId(0);
const MAIN: NodeId = NodeId(1);
/// The most messages that one update sends to the conductor: the tempo, the part of the song
/// that is played, and then Play or Stop. A player gets fewer.
const MESSAGES: usize = 3;
/// Every bar is 4/4 for now.
const BEATS_PER_BAR: i64 = 4;
/// How long the fade takes that ends all sound.
const SILENCE_SECONDS: f64 = 0.01;

/// What the metronome and a count-in click.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClickPattern {
    /// How many equal parts each beat is divided into, from 1 to 4.
    pub parts: u8,
    /// [`Kind::Strong`], [`Kind::Ordinary`] or [`Kind::Silent`], for each beat of a bar.
    pub beats: [Kind; BEATS_PER_BAR as usize],
}

impl Default for ClickPattern {
    fn default() -> Self {
        let mut beats = [Kind::Ordinary; BEATS_PER_BAR as usize];
        beats[0] = Kind::Strong;
        Self { parts: 1, beats }
    }
}

impl ClickPattern {
    fn parts(self) -> i64 {
        i64::from(self.parts.clamp(1, click::MOST_PARTS))
    }

    /// How many ticks lie between one click and the next.
    fn step(self) -> i64 {
        TICKS_PER_QUARTER / self.parts()
    }

    /// The pitch of the click this many steps after the start of the song.
    fn pitch(self, nth: i64) -> u8 {
        let parts = self.parts();
        let kind = if nth % parts == 0 {
            self.beats[(nth / parts % BEATS_PER_BAR) as usize]
        } else {
            Kind::Between
        };
        click::pitch(kind, parts as u8)
    }

    /// As [`pitch`](Self::pitch), for a count-in, where every beat is heard.
    fn counted(mut self) -> Clicks {
        for beat in &mut self.beats {
            if *beat == Kind::Silent {
                *beat = Kind::Ordinary;
            }
        }
        let length = (BEATS_PER_BAR * self.parts()) as usize;
        let mut pitches = [0; Clicks::MOST];
        for (nth, pitch) in pitches.iter_mut().take(length).enumerate() {
            *pitch = self.pitch(nth as i64);
        }
        Clicks {
            every: self.step(),
            pitches,
            length,
        }
    }
}

/// Makes the instrument for a track, unless that is a drum rack.
type MakeDevice = Box<dyn FnMut(TrackId, &Track) -> Box<dyn Device> + Send>;

/// A track that cannot be played as it is now. It carries on with its last notes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrackError {
    pub track: TrackId,
    pub error: PatternError,
}

impl fmt::Display for TrackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.error.fmt(f)
    }
}

impl std::error::Error for TrackError {}

/// What a fault has silenced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// Something that every track needs.
    Everything,
    Track(TrackId),
    Metronome,
}

/// An engine that plays a song, with everything needed to control it.
pub struct Playback {
    pub engine: Engine,
    pub band: Band,
    /// Set this before the engine renders each block, or live notes are placed where
    /// the engine has got to and not where the loop was heard.
    pub clock: BlockClock,
}

/// Prepares an engine to play a song. It is silent until [`Band::update`] gives it one. The
/// effects are the built-in ones.
///
/// # Panics
///
/// Panics if the sample rate or `max_frames` is 0.
pub fn playback(
    sample_rate: u32,
    max_frames: usize,
    make_device: impl FnMut(TrackId, &Track) -> Box<dyn Device> + Send + 'static,
) -> Playback {
    playback_with_workers(sample_rate, max_frames, make_device, Vec::new())
}

/// As [`playback`], with threads that share the work. The sound is the same.
pub fn playback_with_workers(
    sample_rate: u32,
    max_frames: usize,
    make_device: impl FnMut(TrackId, &Track) -> Box<dyn Device> + Send + 'static,
    workers: Vec<WorkerHandle>,
) -> Playback {
    // A damaged song could have an instrument here.
    let make_effect = |kind: &str| create(kind, DeviceKind::Effect);
    let make_effect = Box::new(make_effect);
    build(sample_rate, max_frames, make_device, make_effect, workers)
}

/// A built-in device of this type, if it is of this kind.
fn create(id: &str, kind: DeviceKind) -> Option<Box<dyn Device>> {
    fq_devices::create(id).filter(|device| device.descriptor().kind == kind)
}

/// As [`playback`], with any effects.
#[cfg(test)]
pub(crate) fn playback_with(
    sample_rate: u32,
    max_frames: usize,
    make_device: impl FnMut(TrackId, &Track) -> Box<dyn Device> + Send + 'static,
    make_effect: MakeEffect,
) -> Playback {
    build(sample_rate, max_frames, make_device, make_effect, vec![])
}

fn build(
    sample_rate: u32,
    max_frames: usize,
    make_device: impl FnMut(TrackId, &Track) -> Box<dyn Device> + Send + 'static,
    make_effect: MakeEffect,
    workers: Vec<WorkerHandle>,
) -> Playback {
    let (engine, controller) = Engine::with_workers(max_frames, workers);
    let (node, conductor) = Conductor::new(sample_rate.into());
    let clock = conductor.block_clock();
    let (main_node, main) = MainOutput::new(sample_rate.into(), 1.0);
    let band = Band {
        sample_rate,
        max_frames,
        make_device: Box::new(make_device),
        make_effect,
        make_pad: Box::new(|kind| create(kind, DeviceKind::Instrument)),
        controller,
        conductor,
        fixed: vec![(CONDUCTOR, Box::new(node)), (MAIN, Box::new(main_node))],
        main,
        main_gain: 1.0,
        solo: BTreeSet::new(),
        solo_pads: BTreeSet::new(),
        change_of: None,
        plan_unsent: true,
        sent_nodes: Vec::new(),
        sent_plans: 0,
        waiting_plans: VecDeque::new(),
        members: Vec::new(),
        next_node: MAIN.0 + 1,
        playing: None,
        count: 0,
        metronome: false,
        click_pattern: ClickPattern::default(),
        click_before: None,
        click_gain: 1.0,
        speed: 1.0,
        waits: false,
        audition: None,
        phrase: None,
        files: Vec::new(),
        file_gain: 1.0,
        file_failed: false,
        // Before the first Play, nobody needs to be told to stop.
        wish: 0,
        conductor_wish: 0,
        samples_per_tick: None,
        part: None,
        silence_again: false,
        open_ended: false,
        rubbing: false,
        least_end: 0,
        old_news: VecDeque::new(),
        failed: Vec::new(),
        watched: None,
        pedals: TrackPedals::new(),
    };
    Playback {
        engine,
        band,
        clock,
    }
}

/// Keeps an engine playing what is in a song. Not for the audio thread.
pub struct Band {
    sample_rate: u32,
    max_frames: usize,
    make_device: MakeDevice,
    make_effect: MakeEffect,
    /// Makes the instruments of pads.
    make_pad: MakeInstrument,
    controller: Controller,
    conductor: ConductorControls,
    /// The nodes that every plan has, until the first plan is sent.
    fixed: Vec<(NodeId, Box<dyn Node>)>,
    main: MainControls,
    /// The volume that `main` was last given.
    main_gain: f32,
    /// The tracks to hear instead of all, if any of them is in the song.
    solo: BTreeSet<TrackId>,
    /// The pads to hear in each rack that has any of them, instead of all its pads.
    solo_pads: BTreeSet<PadId>,
    /// The effect of which only what it changes is heard.
    change_of: Option<DeviceId>,
    /// The engine does not have the latest list of nodes yet.
    plan_unsent: bool,
    /// The nodes in the last plan that was sent, in order of their numbers.
    sent_nodes: Vec<NodeId>,
    /// How many plans were sent. So the first is number 1.
    sent_plans: u64,
    /// For each plan that may not be playing yet, except the first: how much the engine gives
    /// back once it plays, as [`Controller::collect_garbage`] counts it.
    waiting_plans: VecDeque<usize>,
    /// The metronome is first. The rest are by track, so that the sum never depends on the
    /// order in the song.
    members: Vec<Member>,
    next_node: u32,
    /// Where someone last pressed Play, or `None` after Stop.
    playing: Option<i64>,
    /// How many ticks to count before that. 0 once the song has started, or if it stopped.
    count: i64,
    metronome: bool,
    click_pattern: ClickPattern,
    /// The last choice with other parts of a beat, whose beat may still be going on.
    click_before: Option<ClickPattern>,
    /// How loud its clicks are, where 1 is as they were made.
    click_gain: f32,
    /// How fast the song plays, where 1 is at its tempo.
    speed: f64,
    /// Playing starts with the first live note. It may have started since.
    waits: bool,
    /// The sound that was tried last. Its instrument stays in the engine.
    audition: Option<Audition>,
    /// The player that has the last phrase.
    phrase: Option<NodeId>,
    /// The file that is being heard before it is used, and those that still fade out.
    files: Vec<HeardFile>,
    /// How loud such a file plays.
    file_gain: f32,
    /// A fault silenced one, and nobody was told yet.
    file_failed: bool,
    /// Goes up each time someone presses Play or Stop.
    wish: u64,
    /// The last one that the conductor was told of.
    conductor_wish: u64,
    /// The tempo that the conductor has.
    samples_per_tick: Option<f64>,
    /// The part of the song that the conductor has.
    part: Option<Part>,
    /// The engine has to end all sound once more, when it has the latest list of nodes.
    silence_again: bool,
    /// See [`set_open_ended`](Self::set_open_ended).
    open_ended: bool,
    /// See [`set_rubbing`](Self::set_rubbing).
    rubbing: bool,
    /// The song does not end before this, so that it can stop at a bar line after being
    /// open-ended.
    least_end: i64,
    /// News from tracks that are gone.
    old_news: VecDeque<(TrackId, Played)>,
    /// What a fault has silenced, and its instrument, as in [`Member`].
    failed: Vec<(Option<TrackId>, String)>,
    /// The track whose instrument and effects are measured.
    watched: Option<TrackId>,
    /// Where the volume and expression pedals of each track were left.
    pedals: TrackPedals,
}

/// Where the volume and expression pedals of each track were left. A new band can carry on from
/// those of the last one.
pub type TrackPedals = BTreeMap<TrackId, Arc<Pedals>>;

/// A sound that is being tried, and what still has to be played.
struct Audition {
    id: TrackId,
    track: Track,
    play: Option<Play>,
}

/// What shows how a sound is.
#[derive(Clone, Copy)]
enum Play {
    /// A pitch and a velocity.
    Note(u8, u8),
    /// From this note on.
    Phrase(Phrase, usize),
}

/// What one track, the metronome or a tried sound needs in the engine.
struct Member {
    /// `None` for the metronome, and for a sound that is being tried.
    track: Option<TrackId>,
    /// It plays a sound that is being tried.
    audition: bool,
    /// The instrument that it was made for, as [`Track::kind`]. Empty for the metronome.
    kind: String,
    player_id: NodeId,
    channel_id: NodeId,
    align_id: NodeId,
    /// Until a plan has taken them.
    nodes: Vec<(NodeId, Box<dyn Node>)>,
    player: PlayerControls,
    /// The player still has to be told to stop its phrase.
    stops_phrase: bool,
    channel: ChannelControls,
    align: AlignControls,
    /// The wait that `align` was last given.
    wait: u32,
    /// Those of the instrument.
    controls: Controls,
    /// The part of a sound that the instrument has.
    sample: Option<Sample>,
    /// The recordings that the instrument has, if it is made of them.
    recordings: Option<Recordings>,
    /// Only for a drum rack.
    rack: Option<Rack>,
    row: Row,
    /// Those of the arpeggiator, which every track has but a drum rack. It is before the
    /// instrument, and switched off unless the song has one.
    note_controls: Controls,
    /// Whether it was last told to play.
    note_on: bool,
    /// What the player plays.
    notes: Option<Notes>,
    /// The last wish that the player was told of.
    wish: u64,
    /// It is not in the song any more, or its track has another instrument now. It fades out.
    leaving: bool,
    /// It belongs to a song that is not open any more, so it never comes back.
    replaced: bool,
}

/// Whether this is an effect on notes, which goes before the instrument.
fn is_arpeggiator(effect: &Effect) -> bool {
    effect.kind() == arpeggiator::ID
}

/// The part of a song that is played.
#[derive(Clone, Debug, PartialEq)]
struct Part {
    /// Playing stops here, unless the loop comes first.
    end: i64,
    repeat: Option<Range<i64>>,
}

impl Part {
    /// Up to the first bar line after every clip, and at least one bar.
    fn of(song: &Song) -> Self {
        let loop_range = song.loop_range();
        let repeat = loop_range.start..loop_range.start.saturating_add(loop_range.length);
        let repeat = loop_range.on.then_some(repeat);
        // The bar of the last tick, and one more.
        let end = bar_start(bar_at(song.end().max(1) - 1) + 1);
        Self {
            end: end.max(repeat.as_ref().map_or(0, |repeat| repeat.end)),
            repeat,
        }
    }
}

/// What a [`Pattern`] is made of, for finding out whether it has changed.
#[derive(Clone, PartialEq)]
struct Notes {
    notes: Vec<PatternNote>,
    /// How single notes move.
    slides: Vec<PatternSlide>,
    /// Of both wheels.
    moves: Vec<PatternMove>,
    /// The pedal may have made some of the notes longer.
    has_pedal: bool,
    /// What a track of sound has instead of all that.
    runs: Vec<Run>,
    part: Part,
    samples_per_tick: f64,
}

/// What one track plays, with every repeat written out. Times are from the start of the song.
/// The notes are where the timing of their clip puts them.
///
/// A note is cut where its clip or a repeat ends. One that began before the clip or the repeat
/// is heard from there, if at least a sixteenth of it is left. This is about the notes as the
/// pedal makes them. Each that ends while it is down is held until it comes up, or until the
/// next note of the same pitch.
///
/// Last of all, the [`Swing`](fq_model::Swing) of the song moves both ends of each.
pub fn track_notes(song: &Song, track: TrackId) -> Vec<PatternNote> {
    heard_notes(song, track).0
}

/// As [`track_notes`], and how these notes move by themselves.
pub(crate) fn heard_notes(song: &Song, track: TrackId) -> (Vec<PatternNote>, Vec<PatternSlide>) {
    let (mut heard, mut slides) = (Vec::new(), Vec::new());
    let swing = song.swing();
    let Some(track) = song.track(track) else {
        return (heard, slides);
    };
    for (_, clip) in track.clips() {
        // Before the clip cuts any, so that its edges do not change where the others go.
        let timed = clip.heard_notes();
        let notes = held_notes(track, clip, &timed);
        for pass in clip.times().passes() {
            for (note, (id, own)) in notes.iter().zip(&timed) {
                let start = note.start.max(pass.content.start);
                let length = note.end().min(pass.content.end) - start;
                let shortest = if note.start < start {
                    TICKS_PER_SIXTEENTH
                } else {
                    1
                };
                let at = pass.at + (start - pass.content.start);
                let swung = swing.heard(at)..swing.heard(at + length.max(0));
                // Swing may leave nothing of a very short one.
                if length >= shortest && !swung.is_empty() {
                    heard.push(PatternNote {
                        pitch: note.pitch,
                        velocity: note.velocity,
                        start: swung.start,
                        length: swung.end - swung.start,
                    });
                    if let Some(moves) = clip.note_moves(*id) {
                        let heard = Heard {
                            pitch: note.pitch,
                            at,
                            part: start - note.start..start - note.start + length,
                            length: own.length,
                        };
                        let first = slides.len();
                        add_slides(&heard, moves, &mut slides);
                        for slide in &mut slides[first..] {
                            slide.tick = swing.heard(slide.tick);
                            slide.until = swing.heard(slide.until);
                            slide.note_end = swung.end;
                        }
                    }
                }
            }
        }
    }
    (heard, slides)
}

impl Notes {
    fn new(
        track: TrackId,
        song: &Song,
        part: &Part,
        samples_per_tick: f64,
        runs: Vec<Run>,
    ) -> Self {
        let (notes, slides) = heard_notes(song, track);
        Self {
            notes,
            slides,
            moves: track_moves(song, track),
            has_pedal: song.track(track).is_some_and(uses_pedal),
            runs,
            part: part.clone(),
            samples_per_tick,
        }
    }

    /// The clicks of the whole song, or none if it is not `on`. The clicks of a count are not
    /// in here.
    ///
    /// `before` is the choice of parts that this one took over from, if any. Its clicks between
    /// beats are in here too, so that a beat which has begun is finished as it was.
    fn metronome(
        on: bool,
        clicks: ClickPattern,
        before: Option<ClickPattern>,
        part: &Part,
        samples_per_tick: f64,
    ) -> Self {
        let end = if on { part.end } else { 0 };
        let note = |pitch, start| PatternNote {
            pitch,
            velocity: 127,
            start,
            // The click takes no notice of this.
            length: TICKS_PER_SIXTEENTH.min(end - start),
        };
        let steps = (0..end).step_by(clicks.step() as usize).enumerate();
        let mut notes: Vec<_> = steps
            .map(|(nth, start)| note(clicks.pitch(nth as i64), start))
            .collect();
        if let Some(before) = before.filter(|before| before.parts() != clicks.parts()) {
            let parts = before.parts() as u8;
            let steps = (0..end).step_by(before.step() as usize).enumerate();
            let between = steps.filter(|(nth, _)| *nth as i64 % before.parts() != 0);
            notes.extend(between.map(|(_, start)| note(click::spare(parts), start)));
            notes.sort_by_key(|note| note.start);
        }
        Self {
            notes,
            slides: Vec::new(),
            moves: Vec::new(),
            has_pedal: false,
            runs: Vec::new(),
            part: part.clone(),
            samples_per_tick,
        }
    }

    /// The same notes and movements in another part of the song and at another tempo, as far as
    /// they fit.
    fn moved(&self, part: &Part, samples_per_tick: f64) -> Self {
        let fits = |note: &&PatternNote| note.start + note.length <= part.end;
        Self {
            notes: self.notes.iter().filter(fits).copied().collect(),
            slides: (self.slides.iter())
                .filter(|slide| slide.note_end <= part.end)
                .copied()
                .collect(),
            moves: (self.moves.iter())
                .filter(|new| new.tick <= part.end)
                .copied()
                .collect(),
            has_pedal: self.has_pedal,
            // A track with any has no notes, so nothing ever goes wrong with it.
            runs: self.runs.clone(),
            part: part.clone(),
            samples_per_tick,
        }
    }

    fn pattern(&self) -> Result<Pattern, PatternError> {
        let pattern = Pattern::new(
            &self.notes,
            self.part.end,
            self.part.repeat.clone(),
            self.samples_per_tick,
            TICKS_PER_QUARTER,
        )?;
        let pattern = pattern.with_moves(&self.moves)?;
        let mut pattern = pattern.with_slides(&self.slides)?;
        if !self.runs.is_empty() {
            let runs = Runs::new(self.runs.clone()).ok_or(PatternError::BadTiming)?;
            pattern = pattern.with_runs(runs);
        }
        Ok(if self.has_pedal {
            pattern.ending_oldest_first()
        } else {
            pattern
        })
    }

    /// What is under way here, and where the wheels are. The engine has the pattern, so this makes it again.
    fn sounding_at(&self, tick: i64) -> Sounding {
        let pattern = self.pattern();
        pattern.map_or_else(|_| Sounding::default(), |pattern| pattern.sounding_at(tick))
    }
}

impl Member {
    /// Makes the arpeggiator agree with the track's, if it has one. Returns whether there was
    /// room for all of it.
    fn show_arpeggiator(&mut self, effect: Option<&Effect>) -> bool {
        let player = &mut self.player;
        // The controls go first, so that its first note is right.
        if let Some(effect) = effect {
            let send = |id, value| player.set_note_parameter(id, value).is_ok();
            if !send_controls(&mut self.note_controls, effect.sound(), send) {
                return false;
            }
        }
        let on = effect.is_some_and(Effect::is_on);
        if on != self.note_on {
            if player.switch_notes(on).is_err() {
                return false;
            }
            self.note_on = on;
        }
        true
    }

    /// Whether a fault has silenced it. A failed effect lets nothing through, so it counts too.
    fn has_failed(&self, controller: &Controller) -> bool {
        let nodes = [self.player_id, self.channel_id, self.align_id].into_iter();
        let mut nodes = nodes.chain(self.row.node_ids());
        let rack = self.rack.as_ref();
        nodes.any(|id| controller.has_failed(id))
            || rack.is_some_and(|rack| rack.has_failed(controller))
    }

    /// Whether a fault has silenced a part of it.
    fn has_failed_pad(&self, controller: &Controller) -> bool {
        let rack = self.rack.as_ref();
        rack.is_some_and(|rack| rack.has_failed_pad(controller))
    }

    /// What was played, for when this is gone.
    fn last_news(&mut self) -> impl Iterator<Item = (TrackId, Played)> + '_ {
        let news = std::iter::from_fn(|| self.player.next_played());
        news.filter_map(|played| Some((self.track?, played)))
    }

    /// Its nodes in the engine, up to the one that waits. These files may go through it. With
    /// `all`, this includes pads that no plan has taken yet.
    fn stops(&self, files: &[HeardFile], all: bool) -> Vec<Stop> {
        let stop = |id, latency, input| Stop {
            id,
            latency,
            inputs: vec![input],
        };
        let mut stops = vec![stop(
            self.player_id,
            self.player.latency_samples(),
            CONDUCTOR,
        )];
        let mut last = self.player_id;
        if let Some(rack) = &self.rack {
            stops.extend(rack.stops(last, all));
            last = rack.output();
        }
        for file in files {
            file.join(self.player_id, &mut last, &mut stops);
        }
        for (effect, latency) in self.row.node_ids().zip(self.row.latencies()) {
            stops.push(stop(effect, latency, last));
            last = effect;
        }
        stops.push(stop(self.channel_id, 0, last));
        stops.push(stop(self.align_id, 0, self.channel_id));
        stops
    }

    /// How late its sound is.
    fn latency(&self) -> u32 {
        let pads = self.rack.as_ref().map_or(0, Rack::latency);
        let instrument = self.player.latency_samples().saturating_add(pads);
        self.row.latencies().fold(instrument, u32::saturating_add)
    }

    /// What it plays during a count, if it is the metronome.
    fn clicks(&self, pattern: ClickPattern) -> Option<Clicks> {
        (self.track.is_none() && !self.audition).then(|| pattern.counted())
    }

    fn is_in_engine(&self) -> bool {
        self.nodes.is_empty()
    }
}

/// The whole graph with these members and files. The main output is last, and reads them in
/// order. The files come after the members, so that the sum of those stays exactly the same.
/// With `all`, this includes pads that no plan has taken yet.
fn graph<'a>(
    members: impl Iterator<Item = &'a Member> + Clone,
    files: &[HeardFile],
    all: bool,
) -> Vec<Stop> {
    let mut stops = vec![Stop {
        id: CONDUCTOR,
        latency: 0,
        inputs: vec![],
    }];
    stops.extend(members.clone().flat_map(|member| member.stops(files, all)));
    stops.extend(files.iter().flat_map(|file| file.stops(CONDUCTOR)));
    let inputs = members.map(|member| member.align_id);
    stops.push(Stop {
        id: MAIN,
        latency: 0,
        inputs: inputs
            .chain(files.iter().flat_map(HeardFile::main_inputs))
            .collect(),
    });
    stops
}

/// How long the sound of each node must wait before the node that reads it. Only counts for
/// nodes that a single other one reads.
fn waits_after(graph: &[Stop]) -> HashMap<NodeId, u32> {
    let inputs = graph.iter().zip(waits(graph));
    let inputs = inputs.flat_map(|(stop, waits)| stop.inputs.iter().copied().zip(waits));
    inputs.collect()
}

impl Band {
    /// Gives pads other instruments than the built-in ones.
    #[cfg(test)]
    pub(crate) fn set_pad_maker(&mut self, make: MakeInstrument) {
        self.make_pad = make;
    }

    /// Sends whatever the engine does not have yet: tracks, sounds, notes, tempo and volumes.
    /// Returns whether it now has everything. If not, call again later.
    ///
    /// A track or pad whose sound file is not in `sounds` is silent. Once the sound is ready, call this
    /// again, and it plays from the next note on.
    ///
    /// The error names a track that cannot be played, once the engine has everything else.
    pub fn update(&mut self, song: &Song, sounds: &Sounds) -> Result<bool, TrackError> {
        let tempo = song.tempo().samples_per_tick(self.sample_rate.into());
        let samples_per_tick = tempo / self.speed;
        let mut part = Part::of(song);
        part.end = if self.open_ended {
            Song::LONGEST
        } else {
            part.end.max(self.least_end)
        };
        self.collect_plans();
        self.set_main_gain(volume(song.main_volume_db()));
        self.find_members(song);
        self.find_files();
        let silencing = self.is_silencing();
        let playing_plan = self.sent_plans - self.waiting_plans.len() as u64;
        let mut rows_done = true;
        let mut changes = Vec::new();
        let mut problem = None;
        let mut controlled = true;
        let silent = song.silent_effects();
        let samples_per_step = samples_per_tick * TICKS_PER_SIXTEENTH as f64;
        let tracks = self.members.iter_mut();
        for member in tracks.filter(|member| !member.leaving) {
            let player = &mut member.player;
            controlled &= player.set_phrase_speed(samples_per_step).is_ok();
            member.stops_phrase = member.stops_phrase && player.stop_phrase().is_err();
            controlled &= !member.stops_phrase;
            let mut notes = if let Some(id) = member.track {
                let Some(track) = song.track(id) else {
                    continue;
                };
                member.channel.set_gain(gain(&self.solo, song, id, track));
                member.channel.set_pan(track.info().pan);
                let player = &mut member.player;
                let send = |id, value| player.set_parameter(id, value).is_ok();
                controlled &= send_controls(&mut member.controls, track.instrument().1, send);
                let sample = sounds::sample(track.zone(), sounds);
                if !sounds::is_same(sample.as_ref(), member.sample.as_ref()) {
                    let sent = member.player.set_sample(sample.clone()).is_ok();
                    controlled &= sent;
                    if sent {
                        member.sample = sample;
                    }
                }
                let recordings = sounds::recordings(track.recorded().map(|r| &**r), sounds);
                let old = member.recordings.as_ref();
                if !old.map_or(recordings.is_empty(), |old| old.are(&recordings)) {
                    let new = (!recordings.is_empty()).then(|| Recordings::new(recordings));
                    let sent = member.player.set_recordings(new.clone()).is_ok();
                    controlled &= sent;
                    if sent {
                        member.recordings = new;
                    }
                }
                let mut tools = Tools {
                    sample_rate: self.sample_rate.into(),
                    max_frames: self.max_frames,
                    make_effect: &mut self.make_effect,
                    next_node: &mut self.next_node,
                    playing_plan,
                    silent: &silent,
                    change_of: self.change_of,
                };
                if let Some(rack) = &mut member.rack {
                    let (solo, make) = (&self.solo_pads, &mut self.make_pad);
                    let pads = rack.update(track, sounds, solo, &mut tools, make);
                    controlled &= pads.controlled;
                    rows_done &= pads.done;
                    self.plan_unsent |= pads.changed;
                }
                let is_new = !member.nodes.is_empty();
                let (arpeggiators, effects): (Vec<_>, Vec<_>) = track
                    .effects()
                    .partition(|(_, effect)| member.rack.is_none() && is_arpeggiator(effect));
                let arpeggiator = arpeggiators.first().map(|(_, effect)| *effect);
                controlled &= member.show_arpeggiator(arpeggiator);
                let row = member.row.update(&effects, &mut tools, is_new);
                controlled &= row.controlled;
                rows_done &= row.done;
                self.plan_unsent |= row.changed;
                let runs = runs(track, song.tempo(), sounds, self.sample_rate);
                Notes::new(id, song, &part, samples_per_tick, runs)
            } else if member.audition {
                let Some(audition) = &mut self.audition else {
                    continue;
                };
                member.channel.set_gain(1.0);
                let player = &mut member.player;
                let send = |id, value| player.set_parameter(id, value).is_ok();
                let sound = audition.track.instrument().1;
                let mut sent = send_controls(&mut member.controls, sound, send);
                if silencing && audition.play.is_some() {
                    sent = false;
                } else if sent && let Some(play) = audition.play {
                    let player = &mut member.player;
                    sent = match play {
                        Play::Note(pitch, velocity) => player.preview(pitch, velocity),
                        Play::Phrase(phrase, from) => {
                            player.play_phrase(phrase, from, samples_per_step)
                        }
                    }
                    .is_ok();
                    if sent {
                        audition.play = None;
                        if matches!(play, Play::Phrase(..)) {
                            self.phrase = Some(member.player_id);
                        }
                    }
                }
                controlled &= sent;
                continue;
            } else if self.metronome || self.count > 0 {
                member.channel.set_gain(self.click_gain);
                let (on, now) = (self.metronome, self.click_pattern);
                Notes::metronome(on, now, self.click_before, &part, samples_per_tick)
            } else {
                continue;
            };
            if member.notes.as_ref() == Some(&notes) {
                continue;
            }
            let mut pattern = notes.pattern();
            if let Err(error) = pattern {
                // Whatever stops the metronome stops the tracks too, and they say so.
                if let Some(track) = member.track {
                    problem.get_or_insert(TrackError { track, error });
                }
                // It still has to follow the tempo, the loop and the end.
                let Some(old) = &member.notes else { continue };
                notes = old.moved(&part, samples_per_tick);
                if member.notes.as_ref() == Some(&notes) {
                    continue;
                }
                pattern = notes.pattern();
            }
            if let Ok(pattern) = pattern {
                changes.push((member.track, notes, pattern));
            }
        }
        // New instruments and effects are watched too.
        self.watch_levels(self.watched);
        if (self.count > 0 || self.waits) && self.conductor_wish != self.wish {
            // The metronome may be new, and its first click comes at once.
            self.send_plan();
        }
        // Playing starts with the right sound, so the controls and the samples go first.
        // All sound may have to end first, or it would end this too.
        let sent = controlled && !silencing && self.send(samples_per_tick, part, changes);
        // They start in time with what was just sent.
        let mut cued = sent;
        for file in self.files.iter_mut().filter(|_| sent) {
            cued &= file.send_cue();
        }
        let planned = self.send_plan();
        if planned && std::mem::take(&mut self.silence_again) {
            self.end_sound();
        }
        self.files.iter().for_each(HeardFile::fade_old);
        // The effects were told just now, so all of it happens together.
        self.set_waits();
        let settled = self.members.iter().all(|member| !member.leaving)
            && self.files.iter().all(HeardFile::is_settled);
        let done = sent && cued && planned && rows_done && settled;
        match problem {
            Some(problem) if done => Err(problem),
            _ => Ok(done),
        }
    }

    /// Takes whatever a fault has silenced out of the engine, so that nothing waits for it.
    /// Returns whether there was anything new. Call this before [`update`](Self::update).
    ///
    /// It stays silent until a new engine is made. A track also comes back if it is deleted
    /// and that is undone. If only a pad of a drum rack has a fault, the others play on.
    pub fn remove_failed(&mut self) -> bool {
        let (controller, failed) = (&self.controller, &mut self.failed);
        let old_news = &mut self.old_news;
        let before = self.members.len();
        let mut any = false;
        let audition = &mut self.audition;
        self.members.retain_mut(|member| {
            if !member.has_failed(controller) {
                let rack = member.rack.as_mut();
                any |= rack.is_some_and(|rack| rack.remove_failed(controller));
                return true;
            }
            old_news.extend(member.last_news());
            if member.audition {
                // Trying it again makes a new one, and nothing else is lost.
                *audition = None;
            } else if !member.leaving && !member.replaced {
                failed.push((member.track, member.kind.clone()));
            }
            // It is silent already, so nobody hears it go.
            false
        });
        let files = self.files.len();
        self.files.retain(|file| !file.has_failed(controller));
        self.file_failed |= self.files.len() != files;
        any |= self.members.len() != before || self.files.len() != files;
        self.plan_unsent |= any;
        any
    }

    /// What a fault has silenced, if anything. The worst comes first.
    pub fn fault(&self) -> Option<Fault> {
        if [CONDUCTOR, MAIN]
            .iter()
            .any(|id| self.controller.has_failed(*id))
        {
            return Some(Fault::Everything);
        }
        let new = self.members.iter();
        let new = new.filter(|member| !member.leaving && !member.replaced && !member.audition);
        let pads = new.clone();
        let new = new.filter(|member| member.has_failed(&self.controller));
        let pads = pads.filter(|member| member.has_failed_pad(&self.controller));
        let old = self.failed.iter().map(|(track, _)| *track);
        let first = old
            .chain(new.chain(pads).map(|member| member.track))
            .next()?;
        Some(first.map_or(Fault::Metronome, Fault::Track))
    }

    /// Whether [`remove_failed`](Self::remove_failed) took out this track.
    pub fn has_failed(&self, track: TrackId) -> bool {
        self.failed.iter().any(|(failed, _)| *failed == Some(track))
    }

    /// Plays from here, in ticks from the start of the song. While playing, this moves to
    /// another place. The next [`update`](Self::update) sends it.
    pub fn play_from(&mut self, tick: i64) {
        self.count_in(tick, 0);
    }

    /// The same, after clicks for as long as `count` ticks. They fall on the beats of the song
    /// as if it had already begun, and are heard even if the metronome is off.
    pub fn count_in(&mut self, tick: i64, count: i64) {
        self.least_end = 0;
        self.playing = Some(tick.max(0));
        self.count = count.max(0);
        self.waits = false;
        self.wish += 1;
    }

    /// Stops, and plays from here as soon as a live note starts, which is then on this tick.
    /// See [`ConductorControls::start_on_note`]. The next [`update`](Self::update) sends it.
    pub fn start_on_note(&mut self, tick: i64) {
        self.count_in(tick, 0);
        self.waits = true;
    }

    /// Whether the song still waits for its first note.
    pub fn is_waiting(&self) -> bool {
        self.waits && !self.has_started()
    }

    /// Lets notes in the queue that a track [listens](Self::listen) to end a wait.
    pub fn hear(&mut self, starts: Starts) {
        self.conductor.hear(starts);
    }

    /// How many ticks of the count are left, or `None` if there is no count now.
    pub fn count_left(&self) -> Option<i64> {
        if self.count == 0 || self.has_started() {
            return None;
        }
        // Until the engine has heard of this count, all of it is left.
        let place = self.place().filter(|_| self.conductor_wish == self.wish);
        let left = place.map(|place| place.total.saturating_neg());
        let left = left.filter(|left| (1..=self.count).contains(left));
        Some(left.unwrap_or(self.count))
    }

    /// Whether the engine has got past the last count.
    fn has_started(&self) -> bool {
        self.conductor_wish == self.wish && self.conductor.has_started()
    }

    /// Lets the metronome go after a count, if it is off. Returns whether
    /// [`update`](Self::update) has something to send for that. Call this regularly.
    pub fn end_count(&mut self) -> bool {
        let ends = self.count > 0 && self.has_started();
        if ends {
            self.count = 0;
        }
        ends && !self.metronome
    }

    /// Stops. The next [`update`](Self::update) sends it.
    pub fn stop(&mut self) {
        self.least_end = 0;
        self.playing = None;
        self.count = 0;
        self.waits = false;
        self.wish += 1;
    }

    /// Stops the song and everything else that can be heard, within 50 ms and without a click:
    /// every note, echo and reverb, the click, and sounds that are being tried. Nothing of it is
    /// heard later. It changes no setting, so a solo stays. This needs no
    /// [`update`](Self::update), but what starts after it does. A key that is down is silent
    /// until it is pressed again.
    pub fn silence(&mut self) {
        self.stop();
        self.stop_phrase();
        self.phrase = None;
        if let Some(audition) = &mut self.audition {
            audition.play = None;
        }
        self.stop_file();
        // Notes may already wait in a track that the engine does not have yet.
        self.silence_again = self.plan_unsent;
        self.end_sound();
    }

    fn end_sound(&mut self) {
        // The cast is safe, because no rate is that high.
        let fade = (f64::from(self.sample_rate) * SILENCE_SECONDS) as u32;
        self.controller.silence(fade);
    }

    /// Whether what starts now could still be ended by [`silence`](Self::silence).
    fn is_silencing(&self) -> bool {
        self.silence_again || self.controller.is_silencing()
    }

    /// While true, the song plays on past its end, up to [`Song::LONGEST`], such as while
    /// recording. When it is false again and the song is past its end, it stops at the next
    /// bar line. The next [`update`](Self::update) sends it.
    pub fn set_open_ended(&mut self, open: bool) {
        if self.open_ended == open {
            return;
        }
        self.open_ended = open;
        let at = self.position().filter(|_| !open && self.playing.is_some());
        self.least_end = at.map_or(0, |at| bar_start(bar_at(at) + 1).min(Song::LONGEST));
    }

    /// The next song that [`update`](Self::update) gets is another one, and not a change to the
    /// last. Its tracks may have the same ids, but they get new instruments and effects, so
    /// nothing of the old song rings on in them. The old tracks fade out.
    pub fn start_another_song(&mut self) {
        // The metronome belongs to no song.
        let tracks = self.members.iter_mut().filter(|m| m.track.is_some());
        tracks.for_each(|member| member.replaced = true);
        // Each song starts at full level.
        self.pedals.clear();
        // The new tracks have nothing to do with a fault in the old ones.
        self.failed.retain(|(track, _)| track.is_none());
    }

    /// Where the pedals of each track were left.
    pub fn pedals(&self) -> &TrackPedals {
        &self.pedals
    }

    /// Carries on from there. Only for a new band, before its first update.
    pub fn set_pedals(&mut self, pedals: TrackPedals) {
        self.pedals = pedals;
    }

    /// Turns the metronome on or off. The next [`update`](Self::update) sends it. It is no
    /// part of the song, so it starts off.
    pub fn set_metronome(&mut self, on: bool) {
        self.metronome = on;
        if !on {
            // The next one is new, even if it is wanted before the next update.
            self.failed.retain(|(track, _)| track.is_some());
        }
    }

    /// What the metronome and a count-in click. The next [`update`](Self::update) sends it.
    pub fn set_click_pattern(&mut self, pattern: ClickPattern) {
        if pattern.parts() != self.click_pattern.parts() {
            self.click_before = Some(self.click_pattern);
        }
        self.click_pattern = pattern;
    }

    /// Plays the song at this share of its tempo, such as 0.5 for half speed. The next
    /// [`update`](Self::update) sends it. It is no part of the song. Anything but a positive
    /// number is ignored.
    pub fn set_speed(&mut self, speed: f64) {
        if speed > 0.0 && speed.is_finite() {
            self.speed = speed;
        }
    }

    /// How loud the clicks are, where 1 is as they were made. The next
    /// [`update`](Self::update) sends it. It starts at 1, and is no part of the song either.
    pub fn set_click_gain(&mut self, gain: f32) {
        self.click_gain = gain;
    }

    /// Only these tracks are heard, even if they are muted. If none of them is in the song,
    /// all that are not muted are heard. The next [`update`](Self::update) sends it. It is
    /// only for listening, and no part of the song.
    pub fn set_solo(&mut self, tracks: BTreeSet<TrackId>) {
        self.solo = tracks;
    }

    /// The same for the pads of drum racks. This affects only racks that have any of them.
    pub fn set_solo_pads(&mut self, pads: BTreeSet<PadId>) {
        self.solo_pads = pads;
    }

    /// Only what this effect of a track or a pad changes is heard in its place, or everything
    /// again for `None`. It counts from the next [`update`](Self::update) on, and only while the
    /// effect is on. Like [`set_solo`](Self::set_solo), it is only for listening, and no part of
    /// the song.
    pub fn hear_change(&mut self, of: Option<DeviceId>) {
        self.change_of = of;
    }

    /// The highest level of this track since the last call, after its volume and pan. 1 is
    /// full level, and a track may pass it without harm. 0 if it is not playing.
    pub fn take_peak(&mut self, track: TrackId) -> Peak {
        let members = self.members.iter();
        // While it changes to another instrument, it has two members and both are heard.
        let members = members.filter(|member| member.track == Some(track) && !member.replaced);
        let peaks = members.map(|member| member.channel.take_peak());
        peaks.fold(Peak::default(), Peak::max)
    }

    /// Measures the sound after the instrument and after each effect of this track, and what
    /// each effect does to it, and of no other track. It costs nothing for the rest. The sound stays exactly the same.
    pub fn watch_levels(&mut self, track: Option<TrackId>) {
        self.watched = track;
        for member in &self.members {
            let on = track.is_some() && member.track == track;
            member.player.watch(on);
            member.row.watch(on);
            if let Some(rack) = &member.rack {
                rack.watch(on);
            }
        }
    }

    /// The highest level of this device of the watched track since the last call, before
    /// the track's volume and pan, or those of its pad. `None` is the track's instrument. 0 if
    /// it is not playing.
    pub fn take_device_peak(&mut self, device: Option<DeviceId>) -> Peak {
        let peaks = self.watched_members().map(|member| match device {
            None => member.player.take_peak(),
            Some(id) => {
                let pads = member.rack.as_ref().map(|rack| rack.take_peak(id));
                member.row.take_peak(id).max(pads.unwrap_or_default())
            }
        });
        peaks.fold(Peak::default(), Peak::max)
    }

    /// What this effect of the watched track, or of one of its pads, heard and did since the
    /// last call. Nothing while it is off. `None` if it never says, or is not playing.
    pub fn take_device_reading(&mut self, device: DeviceId) -> Option<Reading> {
        let readings = self.watched_members().filter_map(|member| {
            let pads = member.rack.as_ref();
            let pads = pads.and_then(|rack| rack.take_reading(device));
            member
                .row
                .take_reading(device)
                .into_iter()
                .chain(pads)
                .reduce(Reading::and)
        });
        readings.reduce(Reading::and)
    }

    /// Where this device of the watched track, or of one of its pads, sends its sound for a
    /// picture. `None` for the device is the track's instrument. Ask again before each use,
    /// because another instrument has another. `None` if it never does, or is not playing.
    pub fn scope(&self, device: Option<DeviceId>) -> Option<Arc<Scope>> {
        let scopes = self.watched_members().filter_map(|member| match device {
            None => member.player.scope(),
            Some(id) => {
                let pads = || member.rack.as_ref()?.scope(id);
                member.row.scope(id).or_else(pads)
            }
        });
        scopes.last().cloned()
    }

    /// The pieces that this effect of the watched track, or of one of its pads, started since
    /// the last call. Most effects never play any.
    pub fn take_device_pieces(&mut self, device: DeviceId) -> Vec<Piece> {
        let pieces = self.watched_members().flat_map(|member| {
            let pads = member.rack.iter();
            let pads = pads.flat_map(move |rack| rack.take_pieces(device));
            member.row.take_pieces(device).chain(pads)
        });
        pieces.collect()
    }

    /// The members that play the track that someone watches.
    fn watched_members(&self) -> impl Iterator<Item = &Member> {
        self.members.iter().filter(|member| {
            self.watched.is_some() && member.track == self.watched && !member.replaced
        })
    }

    /// As [`take_peak`](Self::take_peak), for the final sound before the safety net. Above 1
    /// is too loud.
    pub fn take_main_peak(&mut self) -> Peak {
        self.main.take_peak()
    }

    fn set_main_gain(&mut self, gain: f32) {
        if gain == self.main_gain {
            return;
        }
        self.main_gain = gain;
        self.main.set_gain(gain);
        if self.sent_plans == 0 {
            // Nothing was heard yet, so the song starts at its volume and does not glide there.
            let (node, controls) = MainOutput::new(self.sample_rate.into(), gain);
            if let Some((_, main)) = self.fixed.iter_mut().find(|(id, _)| *id == MAIN) {
                (*main, self.main) = (Box::new(node), controls);
            }
        }
    }

    /// Plays one short note on the instrument and sound of `track`, which is no part of the
    /// song, so that it can be heard before it is chosen. `id` is one that no track of the
    /// song has. The next [`update`](Self::update) sends it.
    pub fn audition(&mut self, id: TrackId, track: Track, pitch: u8, velocity: u8) {
        let play = Some(Play::Note(pitch, velocity));
        self.audition = Some(Audition { id, track, play });
    }

    /// As [`audition`](Self::audition), with a phrase at the song's tempo, from this note on.
    /// It takes the place of any other phrase.
    pub fn audition_phrase(&mut self, id: TrackId, track: Track, phrase: Phrase, from: usize) {
        self.stop_phrase();
        self.phrase = None;
        let play = Some(Play::Phrase(phrase, from));
        self.audition = Some(Audition { id, track, play });
    }

    /// Plays a phrase on this track, at the song's tempo and from this note on. It takes the
    /// place of any other phrase.
    pub fn play_phrase(
        &mut self,
        track: TrackId,
        phrase: Phrase,
        from: usize,
    ) -> Result<(), PlayerBusy> {
        self.stop_phrase();
        self.phrase = None;
        if self.is_silencing() {
            return Err(PlayerBusy);
        }
        // Without a tempo, there was no song yet.
        let samples_per_tick = self.samples_per_tick.ok_or(PlayerBusy)?;
        let member = self.member(track).filter(|member| !member.leaving);
        let member = member.ok_or(PlayerBusy)?;
        let samples_per_step = samples_per_tick * TICKS_PER_SIXTEENTH as f64;
        let player = &mut member.player;
        player.play_phrase(phrase, from, samples_per_step)?;
        member.stops_phrase = false;
        self.phrase = Some(member.player_id);
        Ok(())
    }

    /// Stops the phrase, and ends its notes as if they were let go. If a player is busy, the
    /// next [`update`](Self::update) does it.
    pub fn stop_phrase(&mut self) {
        if let Some(audition) = &mut self.audition {
            audition
                .play
                .take_if(|play| matches!(play, Play::Phrase(..)));
        }
        for member in &mut self.members {
            member.stops_phrase = member.player.stop_phrase().is_err();
        }
    }

    /// How far the last phrase has got, or `None` if there is none, or if its player is gone.
    pub fn phrase_place(&self) -> Option<PhrasePlace> {
        let waiting = self.audition.as_ref().and_then(|audition| audition.play);
        if let Some(Play::Phrase(_, next)) = waiting {
            return Some(PhrasePlace { next, ended: false });
        }
        let mut members = self.members.iter().filter(|member| !member.leaving);
        let member = members.find(|member| Some(member.player_id) == self.phrase)?;
        member.player.phrase_place()
    }

    /// Plays a sound that is in no track, from its start. Another one replaces it, and the old
    /// one fades out. The next [`update`](Self::update) sends it.
    pub fn play_file(&mut self, file: FilePlay) {
        self.stop_file();
        let new = HeardFile::new(file, &mut self.file_tools());
        self.files.push(new);
        self.plan_unsent = true;
    }

    /// Fades out the file that is being heard. The next [`update`](Self::update) sends it.
    pub fn stop_file(&mut self) {
        self.files.iter_mut().for_each(HeardFile::leave);
    }

    /// Whether a file is being heard, or waits for its time. It is not once
    /// [`stop_file`](Self::stop_file) was called, or once the track that it went through is
    /// gone. It still is after the end of the sound.
    pub fn has_file(&self) -> bool {
        self.files.iter().any(|file| !file.is_leaving())
    }

    /// Whether the file has begun, and does not wait for its time any more.
    pub fn file_started(&self) -> bool {
        let mut files = self.files.iter().filter(|file| !file.is_leaving());
        files.any(|file| file.player.cue_started())
    }

    /// Plays such a file through this track from now on, or straight to the main output. The
    /// next [`update`](Self::update) sends it.
    pub fn set_file_track(&mut self, through: Option<TrackId>) {
        for file in &mut self.files {
            file.through = through;
        }
    }

    /// How loud such a file plays, in dB. Silent at -60.
    pub fn set_file_volume(&mut self, db: f32) {
        self.file_gain = volume(db);
        for file in &self.files {
            file.set_gain(self.file_gain);
        }
    }

    /// Whether a fault silenced a file that was being heard, since the last call.
    pub fn take_file_fault(&mut self) -> bool {
        std::mem::take(&mut self.file_failed)
    }

    /// Plays one short note on this track. This is busy until [`silence`](Self::silence) is over.
    pub fn preview(&mut self, track: TrackId, pitch: u8, velocity: u8) -> Result<(), PlayerBusy> {
        if self.is_silencing() {
            return Err(PlayerBusy);
        }
        let member = self.member(track).filter(|member| !member.leaving);
        member.ok_or(PlayerBusy)?.player.preview(pitch, velocity)
    }

    /// Starts or ends a live note on this track. The end of a note must go to the track that
    /// it started on. If that is gone, the note has ended already.
    pub fn play_live(&mut self, track: TrackId, note: LiveNote) -> Result<(), PlayerBusy> {
        let starts = matches!(note.action, LiveAction::Start { .. });
        match self.member(track) {
            Some(member) if !(starts && member.leaving) => member.player.play_live(note),
            _ if starts => Err(PlayerBusy),
            _ => {
                // Nobody else will say so.
                let place = None;
                self.old_news
                    .push_back((track, Played::Note { note, place }));
                Ok(())
            }
        }
    }

    /// While this is on, live notes make no sound and rub the pattern out instead, on every
    /// track, also one added later. See [`PlayerControls::set_rubbing`].
    pub fn set_rubbing(&mut self, on: bool) -> Result<(), PlayerBusy> {
        for member in &mut self.members {
            member.player.set_rubbing(on)?;
        }
        self.rubbing = on;
        Ok(())
    }

    /// Also plays the live notes from this queue on this track. If this fails, the queue goes
    /// back to its keeper. It also goes back once the engine lets go of the track.
    pub fn listen(&mut self, track: TrackId, notes: LiveReceiver) -> Result<(), PlayerBusy> {
        let member = self.member(track).filter(|member| !member.leaving);
        member.ok_or(PlayerBusy)?.player.listen(notes)
    }

    /// Ends every live note with one of these keys on this track, if it is still there.
    pub fn end_live(
        &mut self,
        track: TrackId,
        keys: RangeInclusive<u64>,
        time_nanos: u64,
    ) -> Result<(), PlayerBusy> {
        let member = self.member(track);
        member.map_or(Ok(()), |member| member.player.end_live(keys, time_nanos))
    }

    /// As [`end_live`](Self::end_live) on every track, for a keyboard that has gone. It may
    /// have left an arpeggio going on a track that it played before.
    pub fn end_live_everywhere(
        &mut self,
        keys: RangeInclusive<u64>,
        time_nanos: u64,
    ) -> Result<(), PlayerBusy> {
        let mut members = self.members.iter_mut();
        members.try_for_each(|member| member.player.end_live(keys.clone(), time_nanos))
    }

    /// Does the same, and then gives the queue back to its keeper, for another track.
    pub fn stop_listening(
        &mut self,
        track: TrackId,
        keys: RangeInclusive<u64>,
        time_nanos: u64,
    ) -> Result<(), PlayerBusy> {
        let member = self.member(track);
        member.map_or(Ok(()), |member| {
            member.player.stop_listening(keys, time_nanos)
        })
    }

    /// What was played since the last call. It is in order for each track. Every track says
    /// when it stopped.
    pub fn next_played(&mut self) -> Option<(TrackId, Played)> {
        self.old_news.pop_front().or_else(|| {
            let mut members = self.members.iter_mut();
            members.find_map(|member| {
                let mut news = std::iter::from_fn(|| member.player.next_played());
                match member.track {
                    Some(track) => Some((track, news.next()?)),
                    // Nobody needs to know when the metronome stopped.
                    None => {
                        news.for_each(drop);
                        None
                    }
                }
            })
        })
    }

    /// Where the song is, in ticks from its start, or `None` while stopped.
    pub fn position(&self) -> Option<i64> {
        self.conductor.position()
    }

    /// How late the song comes out of the engine, in samples.
    pub fn latency_samples(&self) -> u32 {
        let members = self.members.iter();
        let members = members.filter(|member| member.is_in_engine() && !member.replaced);
        members.map(Member::latency).max().unwrap_or(0)
    }

    /// The same, with how the song got there. `None` also if that cannot be read now.
    pub fn place(&self) -> Option<Place> {
        self.conductor.place()
    }

    /// Whether the song reached its end since the last [`play_from`](Self::play_from).
    pub fn has_ended(&self) -> bool {
        let play_waits = self.playing.is_some() && self.conductor_wish != self.wish;
        !play_waits && self.conductor.has_ended()
    }

    /// The effects that this version cannot play, as of the last update. The sound goes past
    /// them.
    pub fn unknown_effects(&self) -> impl Iterator<Item = (TrackId, DeviceId)> + '_ {
        let members = self.members.iter().filter(|member| !member.leaving);
        // The metronome has no track, and no effects.
        let tracks = members.filter_map(|member| Some((member.track?, member)));
        tracks.flat_map(|(track, member)| {
            let pads = member.rack.iter().flat_map(Rack::unknown);
            let effects = pads.chain(member.row.unknown());
            effects.map(move |id| (track, id))
        })
    }

    /// Frees what the engine no longer uses. Call this regularly.
    pub fn collect_garbage(&mut self) {
        self.collect_plans();
        for member in &mut self.members {
            member.player.collect_garbage();
            if let Some(rack) = &mut member.rack {
                rack.collect_garbage();
            }
        }
        self.files.iter_mut().for_each(HeardFile::collect_garbage);
    }

    /// Frees old plans, and works out which one the engine plays now. A plan comes back once
    /// the next one plays.
    fn collect_plans(&mut self) {
        let mut freed = self.controller.collect_garbage();
        while freed > 0
            && let Some(cost) = self.waiting_plans.pop_front()
        {
            debug_assert!(cost <= freed, "a plan always comes back whole");
            freed = freed.saturating_sub(cost);
        }
        debug_assert_eq!(freed, 0, "every plan that comes back was sent");
    }

    fn member(&mut self, track: TrackId) -> Option<&mut Member> {
        self.member_for(Some(track))
    }

    /// The metronome's member is the one for `None`. While a track changes to another
    /// instrument it has two members, and this is the one that stays.
    fn member_for(&mut self, track: Option<TrackId>) -> Option<&mut Member> {
        let members = self.members.iter_mut();
        let members = members.filter(|member| member.track == track && !member.audition);
        members.min_by_key(|member| member.leaving)
    }

    /// Adds a member for each new track, and lets the others fade out.
    fn find_members(&mut self, song: &Song) {
        let tried = self.audition.as_ref();
        let clicks = self.metronome || self.count > 0;
        for member in &mut self.members {
            let stays = if member.audition {
                tried.is_some_and(|tried| tried.track.kind() == member.kind)
            } else {
                member.track.map_or(clicks, |id| {
                    // A track can come back with the same id and another instrument.
                    song.track(id).is_some_and(|t| t.kind() == member.kind)
                })
            };
            let stays = stays && !member.replaced;
            let left = std::mem::replace(&mut member.leaving, !stays);
            // Undo may bring a track back before it is gone. It may have missed changes of
            // tempo meanwhile, even if the tempo is the same again, so it joins the others.
            if left && !member.leaving {
                member.wish = 0;
            }
            if member.leaving {
                member.channel.set_gain(0.0);
            }
        }
        // A new instrument could have the same fault, so a failed one is not replaced until
        // someone removes it.
        self.failed.retain(|(track, kind)| match track {
            Some(id) => song.track(*id).is_some_and(|track| track.kind() == kind),
            None => true,
        });
        for (id, track) in song.tracks() {
            if !self.has_failed(id) && self.member(id).is_none_or(|member| member.leaving) {
                let mix = (gain(&self.solo, song, id, track), track.info().pan);
                if track.kind() == Track::RACK {
                    let (dealer, controls) = Dealer::new();
                    let mut member = self.new_member(Some(id), track.kind(), Box::new(dealer), mix);
                    let mix_id = NodeId(self.next_node);
                    self.next_node += 1;
                    member.rack = Some(Rack::new(controls, member.row.time(), mix_id));
                    self.add_member(member);
                } else {
                    let device = (self.make_device)(id, track);
                    let member = self.new_member(Some(id), track.kind(), device, mix);
                    self.add_member(member);
                }
            }
        }
        let metronome_failed = self.failed.iter().any(|(track, _)| track.is_none());
        if clicks && !metronome_failed && self.member_for(None).is_none() {
            // Nothing sounds before its next beat, so it needs no glide.
            let member = self.new_member(None, "", Box::new(Click::new()), (self.click_gain, 0.0));
            self.add_member(member);
        }
        let wanted = self.audition.as_ref().filter(|tried| {
            let mut members = self.members.iter();
            let kind = tried.track.kind();
            !members.any(|member| member.audition && !member.leaving && member.kind == kind)
        });
        if let Some(tried) = wanted {
            let kind = tried.track.kind().to_owned();
            let device = (self.make_device)(tried.id, &tried.track);
            let mut member = self.new_member(None, &kind, device, (1.0, 0.0));
            member.audition = true;
            self.add_member(member);
        }
        let old_news = &mut self.old_news;
        let before = self.members.len();
        self.members.retain_mut(|member| {
            // One that no plan has taken was never heard.
            let silent = member.channel.is_silent() && member.align.is_silent();
            let gone = member.leaving && (silent || !member.is_in_engine());
            if gone {
                old_news.extend(member.last_news());
            }
            !gone
        });
        self.plan_unsent |= self.members.len() != before;
    }

    /// Sends each file where it should go, and lets go of those that have faded out.
    fn find_files(&mut self) {
        let mut files = std::mem::take(&mut self.files);
        let before = files.len();
        for file in files.iter_mut().filter(|file| !file.is_leaving()) {
            let to = match file.through {
                None => Some(None),
                Some(track) => {
                    let member = self.member(track).filter(|member| !member.leaving);
                    member.map(|member| Some(member.player_id))
                }
            };
            match to {
                Some(to) => {
                    let gain = self.file_gain;
                    let changed = file.go_to(to, gain, &mut self.file_tools());
                    self.plan_unsent |= changed;
                }
                // The track is gone, and the file goes with it.
                None => file.leave(),
            }
        }
        let exists = |id| self.members.iter().any(|member| member.player_id == id);
        for file in &mut files {
            self.plan_unsent |= file.drop_silent(exists);
        }
        files.retain(|file| !file.is_gone());
        self.plan_unsent |= files.len() != before;
        self.files = files;
    }

    fn file_tools(&mut self) -> file::Tools<'_> {
        file::Tools {
            sample_rate: self.sample_rate.into(),
            max_frames: self.max_frames,
            conductor: &self.conductor,
            next_node: &mut self.next_node,
        }
    }

    fn add_member(&mut self, member: Member) {
        let place = self.members.partition_point(|m| m.track < member.track);
        self.members.insert(place, member);
        self.plan_unsent = true;
    }

    /// `mix` is the volume and the pan.
    fn new_member(
        &mut self,
        track: Option<TrackId>,
        kind: &str,
        device: Box<dyn Device>,
        (gain, pan): (f32, f32),
    ) -> Member {
        let rate = self.sample_rate.into();
        let (most, conductor) = (self.max_frames, &self.conductor);
        let (mut player, mut player_controls) = if track.is_some() && kind != Track::RACK {
            let notes = Box::new(Arpeggiator::new());
            Player::with_note_device(rate, most, device, notes, conductor)
        } else {
            Player::with_conductor(rate, most, device, conductor)
        };
        if self.rubbing {
            // Its queue is new, so there is room.
            let _ = player_controls.set_rubbing(true);
        }
        if let Some(track) = track {
            player.follow_pedals(Arc::clone(self.pedals.entry(track).or_default()));
        }
        let note_device = player_controls.note_descriptor();
        let note_controls = note_device.map(|device| new_controls(&device.parameters));
        let time = player.song_time();
        let (channel, channel_controls) = Channel::new(rate, gain, pan);
        // Never used again, because the engine keeps the old nodes of a track for a while.
        let [player_id, channel_id, align_id] = [0, 1, 2].map(|i| NodeId(self.next_node + i));
        self.next_node += 3;
        let (align, align_controls) = Align::new(rate, 0);
        Member {
            track,
            audition: false,
            kind: kind.into(),
            player_id,
            channel_id,
            align_id,
            nodes: vec![
                (player_id, Box::new(player)),
                (channel_id, Box::new(channel)),
                (align_id, Box::new(align)),
            ],
            controls: new_controls(&player_controls.descriptor().parameters),
            sample: None,
            recordings: None,
            rack: None,
            row: Row::new(time),
            note_controls: note_controls.unwrap_or_default(),
            note_on: false,
            player: player_controls,
            stops_phrase: false,
            channel: channel_controls,
            align: align_controls,
            wait: 0,
            notes: None,
            wish: 0,
            leaving: false,
            replaced: false,
        }
    }

    /// Sends notes, the tempo, the loop, and Play or Stop, so that they all take effect
    /// together. If someone has no room, it sends nothing. Returns whether everything was sent.
    fn send(
        &mut self,
        samples_per_tick: f64,
        part: Part,
        changes: Vec<(Option<TrackId>, Notes, Pattern)>,
    ) -> bool {
        let staying = self.members.iter();
        let mut staying = staying.filter(|member| !member.leaving);
        // One that fades out stays as it is.
        let files = self.files.iter().filter(|file| !file.is_leaving());
        let new_tempo = self.samples_per_tick != Some(samples_per_tick);
        let new_time = new_tempo || self.part.as_ref() != Some(&part);
        let nothing = changes.is_empty()
            && !new_time
            && files.clone().all(|file| file.wish == Some(self.wish))
            && self.conductor_wish == self.wish
            && staying.clone().all(|member| member.wish == self.wish);
        if nothing {
            return true;
        }
        if !self.conductor.has_room(MESSAGES)
            || !staying.all(|member| member.player.has_room(MESSAGES))
            || !files.clone().all(|file| file.player.has_room(MESSAGES))
        {
            return false;
        }
        const ROOM: &str = "there was room for every message";
        if new_tempo {
            self.conductor.set_tempo(samples_per_tick).expect(ROOM);
            self.samples_per_tick = Some(samples_per_tick);
        }
        if self.part.as_ref() != Some(&part) {
            let sent = self.conductor.set_range(part.end, part.repeat.clone());
            sent.expect(ROOM);
            self.part = Some(part.clone());
        }
        // Someone pressed Play, so everyone starts here. Otherwise a new track joins the rest.
        let start = self.playing.filter(|_| self.conductor_wish != self.wish);
        if self.conductor_wish != self.wish {
            let sent = match start {
                Some(tick) if self.waits => self.conductor.start_on_note(tick),
                Some(tick) => self.conductor.count_in(tick, self.count),
                None => self.conductor.stop(),
            };
            sent.expect(ROOM);
            self.conductor_wish = self.wish;
        }
        let (wish, count) = (self.wish, self.count);
        // Whoever joins before the first note waits with the rest.
        let waits = self.is_waiting();
        let wait_at = self.playing.filter(|_| waits);
        let click_pattern = self.click_pattern;
        // A file has no notes. It only follows the song.
        for file in self.files.iter_mut().filter(|file| !file.is_leaving()) {
            if new_time || file.wish.is_none() {
                let nothing = Notes {
                    notes: Vec::new(),
                    moves: Vec::new(),
                    slides: Vec::new(),
                    has_pedal: false,
                    runs: Vec::new(),
                    part: part.clone(),
                    samples_per_tick,
                };
                // If this fails, so do the tracks, which say why.
                if let Ok(pattern) = nothing.pattern() {
                    file.player.set_pattern(pattern).expect(ROOM);
                }
            }
            if file.wish == Some(wish) {
                continue;
            }
            let sent = if waits {
                file.player.wait_from(Sounding::default())
            } else if let Some(tick) = start {
                file.player.count_in(tick, Sounding::default(), count, None)
            } else if self.playing.is_some() {
                file.player.join()
            } else {
                file.player.stop()
            };
            sent.expect(ROOM);
            file.wish = Some(wish);
        }
        // The notes go first, so that playing starts with the right ones.
        for (track, notes, pattern) in changes {
            if let Some(member) = self.member_for(track) {
                let sounding = start.map(|tick| (tick, pattern.sounding_at(tick)));
                member.player.set_pattern(pattern).expect(ROOM);
                member.notes = Some(notes);
                if let Some((tick, sounding)) = sounding {
                    let sent = if waits {
                        member.player.wait_from(sounding)
                    } else {
                        let clicks = member.clicks(click_pattern);
                        member.player.count_in(tick, sounding, count, clicks)
                    };
                    sent.expect(ROOM);
                    member.wish = wish;
                }
            }
        }
        let tracks = self.members.iter_mut();
        for member in tracks.filter(|member| !member.leaving) {
            if member.wish == wish {
                continue;
            }
            let sent = if let Some(tick) = start.or(wait_at) {
                let notes = member.notes.as_ref();
                let sounding = notes.map(|notes| notes.sounding_at(tick));
                let sounding = sounding.unwrap_or_default();
                if waits {
                    member.player.wait_from(sounding)
                } else {
                    let clicks = member.clicks(click_pattern);
                    member.player.count_in(tick, sounding, count, clicks)
                }
            } else if self.playing.is_some() {
                member.player.join()
            } else {
                member.player.stop()
            };
            sent.expect(ROOM);
            member.wish = wish;
        }
        self.conductor.commit();
        true
    }

    /// Tells every track in the engine how long to wait now.
    fn set_waits(&mut self) {
        // The next song starts with its own waits, and not with those of the last.
        let counts = |member: &Member| member.is_in_engine() && !member.replaced;
        let members = self.members.iter().filter(|member| counts(member));
        let waits = waits_after(&graph(members, &self.files, false));
        for member in self.members.iter_mut().filter(|member| counts(member)) {
            let wait = waits.get(&member.align_id).copied().unwrap_or(0);
            member.align.set_wait(wait);
            member.wait = wait;
            if let Some(rack) = &mut member.rack {
                rack.set_waits(&waits);
            }
        }
        for file in &mut self.files {
            file.set_wait(|id| waits.get(&id).copied().unwrap_or(0));
        }
    }

    /// Gives each new track the right wait from the start, so that it needs no fade.
    fn set_first_waits(&mut self) {
        let rate = self.sample_rate.into();
        let members = self.members.iter().filter(|member| !member.replaced);
        let waits = waits_after(&graph(members, &self.files, true));
        for member in self.members.iter_mut().filter(|member| !member.replaced) {
            if let Some(rack) = &mut member.rack {
                rack.set_first_waits(&waits, rate);
            }
            let id = member.align_id;
            let wait = waits.get(&id).copied().unwrap_or(0);
            let node = member.nodes.iter_mut().find(|(other, _)| *other == id);
            if let Some((_, node)) = node
                && member.wait != wait
            {
                let (align, controls) = Align::new(rate, wait);
                (*node, member.align, member.wait) = (Box::new(align), controls, wait);
            }
        }
        for file in &mut self.files {
            file.set_first_wait(|id| waits.get(&id).copied().unwrap_or(0), rate);
        }
    }

    /// Sends the list of nodes, if it has changed. Returns whether the engine has it.
    fn send_plan(&mut self) -> bool {
        if !self.plan_unsent {
            return true;
        }
        self.collect_plans();
        self.set_first_waits();
        let stops = graph(self.members.iter(), &self.files, true).into_iter();
        let nodes: Vec<_> = stops.map(|stop| (stop.id, stop.inputs)).collect();
        let mut ids: Vec<_> = nodes.iter().map(|(id, _)| *id).collect();
        ids.sort_unstable_by_key(|id| id.0);
        let spec = GraphSpec {
            nodes,
            output: MAIN,
        };
        let plan = compile(&spec, self.max_frames).expect("this graph has no cycles");
        let mut added = std::mem::take(&mut self.fixed);
        for member in &mut self.members {
            added.append(&mut member.nodes);
            added.extend(member.row.take_nodes());
            if let Some(rack) = &mut member.rack {
                added.append(&mut rack.take_nodes());
            }
        }
        for file in &mut self.files {
            added.append(&mut file.take_nodes());
        }
        let Err(refused) = self.controller.submit(plan, added) else {
            self.plan_unsent = false;
            let stays = |id: &NodeId| ids.binary_search_by_key(&id.0, |id| id.0).is_ok();
            let dropped = self.sent_nodes.iter().filter(|id| !stays(id)).count();
            if self.sent_plans > 0 {
                self.waiting_plans.push_back(1 + dropped);
            }
            self.sent_plans += 1;
            self.sent_nodes = ids;
            for member in &mut self.members {
                member.row.sent(self.sent_plans);
                if let Some(rack) = &mut member.rack {
                    rack.sent(self.sent_plans);
                }
            }
            return true;
        };
        assert_eq!(refused.reason, SubmitErrorReason::QueueFull);
        // Give the nodes back to their owners, for the next time.
        for (id, node) in refused.added {
            let mut members = self.members.iter_mut();
            let node = members.try_fold(node, |node, member| {
                let node = member.row.give_back(id, node)?;
                match &mut member.rack {
                    Some(rack) => rack.give_back(id, node),
                    None => Some(node),
                }
            });
            let Some(node) = node else { continue };
            let mut files = self.files.iter_mut();
            let Some(node) = files.try_fold(node, |node, file| file.give_back(id, node)) else {
                continue;
            };
            let owner = (self.members.iter_mut()).find(|member| {
                [member.player_id, member.channel_id, member.align_id].contains(&id)
            });
            let nodes = owner.map_or(&mut self.fixed, |member| &mut member.nodes);
            nodes.push((id, node));
        }
        false
    }
}

/// Whether this track of the song is heard. A solo wins over mute.
fn heard(solo: &BTreeSet<TrackId>, song: &Song, id: TrackId, track: &Track) -> bool {
    if solo.iter().any(|id| song.track(*id).is_some()) {
        solo.contains(&id)
    } else {
        !track.info().muted
    }
}

/// How loud a track is, where 1 leaves the sound as it is.
fn gain(solo: &BTreeSet<TrackId>, song: &Song, id: TrackId, track: &Track) -> f32 {
    if heard(solo, song, id, track) {
        volume(track.info().volume_db)
    } else {
        0.0
    }
}

/// A volume in decibels as a factor.
pub(crate) fn volume(volume_db: f32) -> f32 {
    if volume_db <= TrackInfo::SILENT_DB {
        0.0
    } else {
        10_f32.powf(volume_db / 20.0)
    }
}

/// Whether every track can be played.
#[cfg(test)]
pub(crate) fn check(song: &Song, sample_rate: u32) -> Result<(), PatternError> {
    let samples_per_tick = song.tempo().samples_per_tick(sample_rate.into());
    let part = Part::of(song);
    song.tracks().try_for_each(|(id, _)| {
        Notes::new(id, song, &part, samples_per_tick, Vec::new())
            .pattern()
            .map(drop)
    })
}

#[cfg(test)]
mod silence_tests;

#[cfg(test)]
mod tests {
    use fq_engine::live::live_queue;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use fq_engine::device::{
        DeviceDescriptor, DeviceEvent, DeviceKind, NoteKey, ProcessConfig, ProcessContext, Tail,
    };
    use fq_engine::nodes::Synth;
    use fq_engine::plan::{Stereo, StereoMut};
    use fq_engine::player::{LiveKey, Movement};
    use fq_model::{
        Chain, Clip, ClipId, ClipTimes, Command, ControlId, Effect, LoopRange, MoveKind, Note,
        NoteId, NoteMoveKind, NoteMoves, Swing, Timing,
    };
    use fq_time::{TICKS_PER_SIXTEENTH, Tempo, bar_start, grid::GridSize};

    use fq_engine::sample::SoundData;

    use super::*;
    use crate::file::{FileLoop, FileStart};
    use crate::render_offline;
    use fq_engine::phrase::PhraseNote;

    const RATE: u32 = 48_000;

    fn synth(_: TrackId, _: &Track) -> Box<dyn Device> {
        Box::new(Synth::new(RATE.into()).0)
    }

    struct Random(u64);

    impl Random {
        fn below(&mut self, limit: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % limit
        }
    }

    fn first(song: &Song) -> TrackId {
        song.tracks().next().unwrap().0
    }

    /// A track with one empty clip of two bars.
    fn new_track(song: &Song) -> Track {
        let clip = Clip::new(ClipTimes::new(0, bar_start(2)));
        let track = Track::new(song.new_track_info(), song.new_device_id());
        track.with_clip(song.new_clip_id(), clip)
    }

    /// Adds a track with one empty clip at the end.
    fn add_track(song: &mut Song) -> TrackId {
        let id = song.new_track_id();
        let track = new_track(song);
        song.apply(Command::AddTrack(id, usize::MAX, Box::new(track)))
            .unwrap();
        id
    }

    fn clip(song: &Song, track: TrackId) -> ClipId {
        song.track(track).unwrap().clips().next().unwrap().0
    }

    /// Adds a note. Times are in sixteenths.
    fn add_note(song: &mut Song, track: TrackId, pitch: u8, start: i64, length: i64) -> NoteId {
        let note = Note {
            pitch,
            velocity: 100,
            start: start * TICKS_PER_SIXTEENTH,
            length: length * TICKS_PER_SIXTEENTH,
        };
        let id = song.new_note_id();
        song.apply(Command::AddNote(clip(song, track), id, note))
            .unwrap();
        id
    }

    fn change(song: &mut Song, track: TrackId, change: impl FnOnce(&mut TrackInfo)) {
        let mut info = song.track(track).unwrap().info().clone();
        change(&mut info);
        song.apply(Command::ChangeTrack(track, info)).unwrap();
    }

    /// A bass line and a melody, at a tempo that does not fall on whole samples.
    fn two_tracks() -> (Song, TrackId, TrackId) {
        let mut song = Song::default();
        let tempo = Tempo::new(173.0).unwrap();
        song.apply(Command::SetTempo(tempo)).unwrap();
        let bass = first(&song);
        let melody = add_track(&mut song);
        for (pitch, start, length) in [(36, 0, 4), (36, 4, 3), (43, 8, 8), (41, 24, 8)] {
            add_note(&mut song, bass, pitch, start, length);
        }
        for (pitch, start, length) in [(72, 0, 2), (76, 3, 2), (79, 6, 9), (74, 30, 2)] {
            add_note(&mut song, melody, pitch, start, length);
        }
        (song, bass, melody)
    }

    fn render(song: &Song, block: usize) -> (Vec<f32>, Vec<f32>) {
        // Just over one loop.
        render_offline(song, &Sounds::default(), 0, synth, RATE, block, 140_000).unwrap()
    }

    /// Drive is late, so the other track has to wait for it.
    #[test]
    fn a_track_with_drive_stays_in_time_with_the_others() {
        let (mut song, _, melody) = two_tracks();
        let without = render(&song, 256);
        let drive = add_effect(&mut song, melody, fq_devices::drive::ID);
        let mix = ControlId(fq_devices::drive::MIX.0);
        song.apply(Command::SetControl(drive, mix, Some(0.0)))
            .unwrap();
        assert!(render(&song, 256) == without);
        song.apply(Command::SetControl(drive, mix, None)).unwrap();
        assert!(render(&song, 256) != without, "it is heard");
    }

    #[test]
    fn two_tracks_sound_like_each_alone_added_together() {
        let (song, bass, melody) = two_tracks();
        let together = render(&song, 256);
        let alone = |other| {
            let mut song = song.clone();
            song.apply(Command::RemoveTrack(other)).unwrap();
            render(&song, 256).0
        };
        let (bass, melody) = (alone(melody), alone(bass));
        assert!(together.0 == together.1);
        for (i, sound) in together.0.iter().enumerate() {
            let sum = bass[i] + melody[i];
            assert!(sum.abs() < 0.8);
            assert_eq!(*sound, sum, "sample {i}");
        }
        // The order in the song makes no difference.
        let mut swapped = song.clone();
        swapped.apply(Command::MoveTrack(first(&song), 1)).unwrap();
        assert!(render(&swapped, 256) == together);
        for block in [1, 64, 1_000] {
            assert!(render(&song, block) == together, "blocks of {block}");
        }
    }

    #[test]
    fn volume_and_mute_change_only_their_own_track() {
        let (mut song, bass, melody) = two_tracks();
        let level = |song: &Song| {
            let sound = render(song, 256).0;
            sound
                .iter()
                .fold(0.0_f32, |peak, sample| peak.max(sample.abs()))
        };
        change(&mut song, bass, |info| info.muted = true);
        let loud = level(&song);
        change(&mut song, melody, |info| info.volume_db = -20.0);
        assert!((level(&song) / loud - 0.1).abs() < 1e-4);
        change(&mut song, melody, |info| info.volume_db = -60.0);
        assert_eq!(level(&song), 0.0);
    }

    #[test]
    fn pan_and_the_main_volume_count_from_the_first_sample() {
        let (mut song, bass, melody) = two_tracks();
        let before = render(&song, 256);
        song.apply(Command::SetMainVolume(-20.0)).unwrap();
        change(&mut song, bass, |info| info.pan = -1.0);
        change(&mut song, melody, |info| info.pan = -1.0);
        let (left, right) = render(&song, 256);
        assert!(right.iter().all(|sample| *sample == 0.0));
        assert!(before.0[..480].iter().any(|sample| sample.abs() > 0.01));
        for (i, (sample, before)) in left.iter().zip(before.0).enumerate() {
            let expected = before * 0.1 * 2_f32.sqrt();
            assert!((sample - expected).abs() < 1e-6, "sample {i}");
        }
        song.apply(Command::SetMainVolume(TrackInfo::SILENT_DB))
            .unwrap();
        assert!(render(&song, 256).0.iter().all(|sample| *sample == 0.0));
    }

    #[test]
    fn a_solo_sounds_like_the_song_without_its_other_tracks() {
        let (mut song, bass, melody) = two_tracks();
        let mut alone = song.clone();
        alone.apply(Command::RemoveTrack(melody)).unwrap();
        let alone = render(&alone, 256);
        let together = render(&song, 256);
        let solo = |song: &Song, tracks: &[TrackId]| {
            let mut playback = playback(RATE, 256, synth);
            playback.band.set_solo(tracks.iter().copied().collect());
            playback.band.play_from(0);
            assert_eq!(playback.band.update(song, &Sounds::default()), Ok(true));
            let (mut left, mut right) = (vec![0.0; 140_000], vec![0.0; 140_000]);
            for (left, right) in left.chunks_mut(256).zip(right.chunks_mut(256)) {
                playback.engine.render(left, right);
            }
            (left, right)
        };
        assert!(solo(&song, &[bass]) == alone);
        assert!(solo(&song, &[bass, melody]) == together);
        // A track that is not in the song silences nobody.
        assert!(solo(&song, &[TrackId::new(99)]) == together);
        // Solo wins over mute, and is only for listening.
        change(&mut song, bass, |info| info.muted = true);
        assert!(solo(&song, &[bass]) == alone);
        assert!(render(&song, 256) != alone);
    }

    #[test]
    fn removing_the_only_soloed_track_ends_the_solo() {
        let (mut song, bass, _) = two_tracks();
        let mut alone = song.clone();
        alone.apply(Command::RemoveTrack(bass)).unwrap();
        let mut expected = playback(RATE, 256, synth);
        let mut soloed = playback(RATE, 256, synth);
        soloed.band.set_solo(BTreeSet::from([bass]));
        for playback in [&mut expected, &mut soloed] {
            playback.band.play_from(0);
        }
        let mut play = |song: &Song, blocks: usize| {
            let mut last = Vec::new();
            for _ in 0..blocks {
                expected.band.update(&alone, &Sounds::default()).unwrap();
                soloed.band.update(song, &Sounds::default()).unwrap();
                last = vec![block(&mut expected, 256), block(&mut soloed, 256)];
                for playback in [&mut expected, &mut soloed] {
                    playback.band.collect_garbage();
                }
            }
            last
        };
        let before = play(&song, 40);
        assert!(before[0] != before[1]);
        song.apply(Command::RemoveTrack(bass)).unwrap();
        let after = play(&song, 40);
        assert!(after[0].iter().any(|sample| *sample != 0.0));
        assert!(after[0] == after[1]);
    }

    /// As loud as each side of a [`Steady`] gets.
    const STEADY_PEAK: f32 = 0.05;
    /// Slow, so that the sound itself hardly moves in one sample, and a step shows.
    const STEADY_HZ: f32 = 5.0;

    /// Plays a sine that never stops, with another place in it on each side. It counts the
    /// samples from when it was made.
    struct Steady(u64);

    impl Device for Steady {
        fn descriptor(&self) -> Arc<DeviceDescriptor> {
            Arc::new(DeviceDescriptor {
                id: "test".into(),
                name: "Steady".into(),
                kind: DeviceKind::Instrument,
                parameters: Vec::new(),
            })
        }

        fn prepare(&mut self, _: &ProcessConfig) {}

        fn process(&mut self, context: ProcessContext<'_>) {
            let output = context.output;
            for (left, right) in output.left.iter_mut().zip(output.right) {
                let turns = self.0 as f64 * f64::from(STEADY_HZ) / f64::from(RATE);
                let sine = |turns: f64| (turns.fract() as f32 * std::f32::consts::TAU).sin();
                *left = STEADY_PEAK * sine(turns);
                *right = STEADY_PEAK * sine(turns + 0.2);
                self.0 += 1;
            }
        }

        fn reset(&mut self) {}

        fn latency_samples(&self) -> u32 {
            0
        }

        fn tail(&self) -> Tail {
            Tail::Infinite
        }
    }

    #[test]
    fn no_change_to_the_mix_ever_clicks() {
        const TRACKS: usize = 3;
        const CHANGES: usize = 10_000;
        // The largest step between two samples, if every change glides for 10 ms, which is
        // 480 samples.
        //
        // One track: at most 1.995 (6 dB) of its own side comes through, and 1.995 / √2 of
        // the other side. So the sound itself moves by its own largest step, times both. A
        // glide adds at most both amounts in 480 samples, times the peak.
        let loudest = 10_f32.powf(TrackInfo::LOUDEST_DB / 20.0);
        let most = loudest * (1.0 + 0.5_f32.sqrt());
        let sine = STEADY_PEAK * std::f32::consts::TAU * STEADY_HZ / RATE as f32;
        let track = most * sine + most / 480.0 * STEADY_PEAK;
        // The main volume makes that up to 1.995 times larger. Its own glide adds at most
        // 1.995 in 480 samples, times all of the tracks at their loudest. The safety net only
        // makes steps smaller. A little is added for rounding.
        let tracks = TRACKS as f32;
        let limit = loudest * tracks * track + loudest / 480.0 * tracks * most * STEADY_PEAK;
        let limit = limit + 1e-5;
        // One muted track that did not glide would jump much further than that.
        assert!(limit < 0.1 * STEADY_PEAK * loudest * loudest, "{limit}");

        let mut song = Song::default();
        for _ in 1..TRACKS {
            add_track(&mut song);
        }
        let ids: Vec<_> = song.tracks().map(|(id, _)| id).collect();
        let steady = |_: TrackId, _: &Track| Box::new(Steady(0)) as Box<dyn Device>;
        let mut playback = playback(RATE, 256, steady);
        let mut random = Random(0x2545_F491_4F6C_DD1D);
        let mut solo = BTreeSet::new();
        let (mut frames, mut last, mut largest) = (0, None, 0.0_f32);
        let (mut left, mut right) = ([0.0; 256], [0.0; 256]);
        let mut play = |playback: &mut Playback, song: &Song, count: usize| {
            playback.band.update(song, &Sounds::default()).unwrap();
            let (left, right) = (&mut left[..count], &mut right[..count]);
            playback.engine.render(left, right);
            playback.band.collect_garbage();
            frames += count;
            for now in left.iter().copied().zip(right.iter().copied()) {
                let (l, r) = last.replace(now).unwrap_or(now);
                largest = largest.max((now.0 - l).abs()).max((now.1 - r).abs());
            }
            (frames, largest, left.to_vec(), right.to_vec())
        };
        for i in 0..CHANGES {
            let id = ids[random.below(TRACKS as u64) as usize];
            // From the least to the most, and often one of those.
            let mut part = || (random.below(140) as f32 / 100.0 - 0.2).clamp(0.0, 1.0);
            let (volume_db, pan) = (part() * 66.0 - 60.0, part() * 2.0 - 1.0);
            match random.below(5) {
                0 => change(&mut song, id, |info| info.volume_db = volume_db),
                1 => change(&mut song, id, |info| info.pan = pan),
                2 => change(&mut song, id, |info| info.muted = !info.muted),
                3 => {
                    if !solo.remove(&id) {
                        solo.insert(id);
                    }
                    playback.band.set_solo(solo.clone());
                }
                _ => drop(song.apply(Command::SetMainVolume(volume_db)).unwrap()),
            }
            let count = 1 + random.below(256) as usize;
            let (_, largest, ..) = play(&mut playback, &song, count);
            assert!(largest <= limit, "change {i}: {largest} is over {limit}");
        }
        // Without a solo, what is left is the song.
        playback.band.set_solo(BTreeSet::new());
        song.apply(Command::SetMainVolume(-1.0)).unwrap();
        change(&mut song, ids[0], |info| {
            (info.volume_db, info.muted) = (0.0, false);
        });
        play(&mut playback, &song, 256);
        play(&mut playback, &song, 256);
        let (frames, largest, left, right) = play(&mut playback, &song, 256);
        assert!(
            largest > limit / 20.0,
            "{largest} is too quiet to show anything"
        );
        let whole =
            render_offline(&song, &Sounds::default(), 0, steady, RATE, 256, frames).unwrap();
        assert!(whole.0[frames - 256..] == left && whole.1[frames - 256..] == right);
        assert!(left.iter().any(|sample| *sample != 0.0));
    }

    /// What one device was asked to do.
    #[derive(Default)]
    struct Log {
        samples: usize,
        down: HashMap<NoteKey, u8>,
        /// The pitch of each note, and the sample on which it started.
        starts: Vec<(usize, u8)>,
        /// The place in the song in quarter notes, for each block.
        places: Vec<Option<f64>>,
        /// The first sample after the song, once that has played and stopped.
        stopped: Option<usize>,
    }

    struct Recorder(Arc<Mutex<Log>>);

    impl Device for Recorder {
        fn descriptor(&self) -> Arc<DeviceDescriptor> {
            Arc::new(DeviceDescriptor {
                id: "test".into(),
                name: "Recorder".into(),
                kind: DeviceKind::Instrument,
                parameters: Vec::new(),
            })
        }

        fn prepare(&mut self, _: &ProcessConfig) {}

        fn process(&mut self, context: ProcessContext<'_>) {
            let mut log = self.0.lock().unwrap();
            for event in context.events {
                match event.event {
                    DeviceEvent::NoteOn { key, pitch, .. } => {
                        let at = log.samples + event.frame;
                        log.starts.push((at, pitch));
                        assert_eq!(log.down.insert(key, pitch), None);
                    }
                    DeviceEvent::NoteOff { key } => {
                        assert!(log.down.remove(&key).is_some());
                    }
                    DeviceEvent::SetParameter { .. }
                    | DeviceEvent::Join { .. }
                    | DeviceEvent::LetGoKept
                    | DeviceEvent::Bend { .. }
                    | DeviceEvent::Wheel { .. }
                    | DeviceEvent::Pressure { .. }
                    | DeviceEvent::MoveNote { .. }
                    | DeviceEvent::Cut => {}
                }
            }
            let time = context.transport;
            if !time.playing && log.places.last().is_some_and(Option::is_some) {
                log.stopped = Some(log.samples);
            }
            log.places.push(time.playing.then_some(time.position));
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

    type Logs = Arc<Mutex<HashMap<TrackId, Arc<Mutex<Log>>>>>;

    /// Plays on recorders. The logs hold the latest one of each track.
    fn recording(block: usize) -> (Playback, Logs) {
        recording_at(RATE, block)
    }

    fn recording_at(rate: u32, block: usize) -> (Playback, Logs) {
        let logs = Logs::default();
        let new = Arc::clone(&logs);
        let playback = playback(rate, block, move |id, _| {
            let log = Arc::<Mutex<Log>>::default();
            new.lock().unwrap().insert(id, Arc::clone(&log));
            Box::new(Recorder(log)) as Box<dyn Device>
        });
        (playback, logs)
    }

    fn block(playback: &mut Playback, frames: usize) -> Vec<f32> {
        let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
        playback.engine.render(&mut left, &mut right);
        assert_eq!(left, right);
        left
    }

    /// Updates and plays until the engine has everything.
    fn settle(playback: &mut Playback, song: &Song) {
        for _ in 0..100 {
            let done = playback.band.update(song, &Sounds::default()).unwrap();
            playback.band.collect_garbage();
            if done {
                return;
            }
            block(playback, 256);
        }
        panic!("the engine never had everything");
    }

    #[test]
    fn clips_can_change_while_they_play() {
        let (mut song, bass, melody) = two_tracks();
        let (mut playback, logs) = recording(256);
        playback.band.play_from(0);
        settle(&mut playback, &song);
        // The pitches that start on each track in the next loop and a little more.
        let heard = |playback: &mut Playback, song: &Song| {
            settle(playback, song);
            let logs = [bass, melody].map(|id| Arc::clone(&logs.lock().unwrap()[&id]));
            let from = logs.each_ref().map(|log| log.lock().unwrap().starts.len());
            for _ in 0..140_000 / 256 {
                block(playback, 256);
            }
            [0, 1].map(|i| {
                let log = logs[i].lock().unwrap();
                let pitches = log.starts[from[i]..].iter().map(|(_, pitch)| *pitch);
                Vec::from_iter(pitches.collect::<BTreeSet<_>>())
            })
        };
        const HIGH: [u8; 4] = [72, 74, 76, 79];
        // A long note goes past the loop, and is cut there.
        add_note(&mut song, bass, 50, 20, 40);
        add_note(&mut song, bass, 45, 20, 2);
        let low = vec![36, 41, 43, 45, 50];
        assert_eq!(heard(&mut playback, &song), [low.clone(), HIGH.into()]);

        // Then the bass loses its clip, and the melody plays on.
        let old = clip(&song, bass);
        let undo = song.apply(Command::RemoveClip(old)).unwrap();
        assert_eq!(heard(&mut playback, &song), [vec![], HIGH.into()]);
        let log = Arc::clone(&logs.lock().unwrap()[&bass]);
        assert!(log.lock().unwrap().down.is_empty(), "no note is left on");

        // It comes back, and moves to after the loop. Then another clip takes its place.
        song.apply(undo).unwrap();
        assert_eq!(heard(&mut playback, &song), [low.clone(), HIGH.into()]);
        let times = ClipTimes::new(bar_start(4), bar_start(1));
        song.apply(Command::ChangeClip(old, bass, times)).unwrap();
        assert_eq!(heard(&mut playback, &song), [vec![], HIGH.into()]);
        let note = Note {
            pitch: 99,
            velocity: 100,
            start: 0,
            length: TICKS_PER_SIXTEENTH,
        };
        let new = Clip::new(ClipTimes::new(0, bar_start(1)));
        let new = new.with_notes([(song.new_note_id(), note)]);
        let add = Command::AddClip(bass, song.new_clip_id(), Box::new(new));
        song.apply(add).unwrap();
        assert_eq!(heard(&mut playback, &song), [vec![99], HIGH.into()]);
    }

    /// Pitch, start, end and the start and end with a timing of 50% to the sixteenths.
    type Moved = (u8, i64, i64, i64, i64);

    /// One bar of content that starts half way and repeats, with a pedal and a slide.
    fn loosely_played() -> (Song, Vec<Moved>) {
        const S: i64 = TICKS_PER_SIXTEENTH;
        let notes = vec![
            (60, S + 1_000, 2 * S, S + 500, 2 * S - 500),
            // It is played before the clip starts, and heard after that.
            (62, 8 * S - 801, 9 * S, 8 * S - 401, 9 * S + 400),
            // The second moves onto the end of the first.
            (64, 10 * S, 11 * S + 600, 10 * S, 11 * S + 400),
            (64, 11 * S + 800, 13 * S, 11 * S + 400, 13 * S - 400),
            // It would go past the end of the content.
            (65, 15 * S - 600, 16 * S, 15 * S - 300, 16 * S),
            // Too close to the end to move.
            (67, 16 * S - 90, 16 * S, 16 * S - 90, 16 * S),
            // Hidden.
            (69, 17 * S + 100, 18 * S, 17 * S + 100, 18 * S),
        ];
        let mut song = Song::default();
        let track = first(&song);
        let old = clip(&song, track);
        song.apply(Command::RemoveClip(old)).unwrap();
        let times = ClipTimes {
            offset: 8 * S,
            length: 40 * S,
            ..ClipTimes::new(0, 16 * S)
        };
        let slide = NoteMoves::default().with(NoteMoveKind::Pitch, vec![(0, 0), (S, 300)]);
        let of = |&(pitch, start, end, ..): &Moved| note_from(pitch, start, end);
        let new = Clip::new(times)
            .with_notes((0..).map(NoteId::new).zip(notes.iter().map(of)))
            .with_moves(MoveKind::Pedal, [(12 * S, 1), (14 * S, 0)])
            .with_note_moves(NoteId::new(2), slide);
        let add = Command::AddClip(track, song.new_clip_id(), Box::new(new));
        song.apply(add).unwrap();
        (song, notes)
    }

    fn note_from(pitch: u8, start: i64, end: i64) -> Note {
        Note {
            pitch,
            velocity: 100,
            start,
            length: end - start,
        }
    }

    #[test]
    fn timing_sounds_like_moving_the_notes_by_hand() {
        let (song, notes) = loosely_played();
        let id = clip(&song, first(&song));
        let timed = |strength| {
            let mut song = song.clone();
            let grid = GridSize::Sixteenth;
            let set = Command::SetTiming(id, Some(Timing { grid, strength }));
            song.apply(set).unwrap();
            song
        };
        let played = render(&song, 256);
        for block in [64, 256] {
            let mut half = song.clone();
            // Those that move later first, and the shorter ones before what they make room for.
            for (i, (pitch, .., start, end)) in notes.iter().enumerate() {
                let moved = note_from(*pitch, *start, *end);
                half.apply(Command::ChangeNote(NoteId::new(i as u64), moved))
                    .unwrap();
            }
            let expected = render(&half, block);
            assert!(expected != played);
            assert!(render(&timed(50), block) == expected, "blocks of {block}");
        }
        // All the way is what Quantise does.
        let mut quantised = song.clone();
        let inside: Vec<_> = (song.notes())
            .filter(|(_, note)| note.start < 16 * TICKS_PER_SIXTEENTH)
            .collect();
        let end = 16 * TICKS_PER_SIXTEENTH;
        for (id, note) in fq_model::quantised(&inside, GridSize::Sixteenth, end) {
            quantised.apply(Command::ChangeNote(id, note)).unwrap();
        }
        assert!(render(&timed(100), 256) == render(&quantised, 256));
        // And back to how it was played.
        let mut back = timed(100);
        back.apply(Command::SetTiming(id, None)).unwrap();
        assert!(render(&back, 256) == played);
    }

    #[test]
    fn splitting_a_clip_does_not_change_its_timing() {
        let (mut song, _) = loosely_played();
        let track = first(&song);
        let id = clip(&song, track);
        let timing = Timing {
            grid: GridSize::EighthTriplet,
            strength: 75,
        };
        song.apply(Command::SetTiming(id, Some(timing))).unwrap();
        let whole = track_notes(&song, track);
        // Between notes, so that none is cut.
        let at = 24 * TICKS_PER_SIXTEENTH;
        let clip = song.clip(id).unwrap().clone();
        let times = clip.times();
        let left = times.with_edges(0, at).unwrap();
        let right = times.with_edges(at, times.end()).unwrap();
        song.apply(Command::ChangeClip(id, track, left)).unwrap();
        let placed = fq_model::Placed {
            track,
            times: right,
            what: fq_model::What::Copy(Box::new(clip)),
        };
        for command in song.place(&[placed]).unwrap() {
            song.apply(command).unwrap();
        }
        assert!(whole.len() > 12);
        assert_eq!(track_notes(&song, track), whole);
    }

    #[test]
    fn no_note_sticks_while_timing_changes_10_000_times() {
        let (mut song, bass, melody) = two_tracks();
        for (pitch, start) in [(50, 1), (52, 2), (55, 5), (57, 11), (59, 13)] {
            let away = i64::from(pitch) * 97 - 5_000;
            let start = start * TICKS_PER_SIXTEENTH + away;
            let new = note_from(pitch, start, start + 30_000);
            for track in [bass, melody] {
                let add = Command::AddNote(clip(&song, track), song.new_note_id(), new);
                song.apply(add).unwrap();
            }
        }
        let mut random = Random(0x2545_F491_4F6C_DD1D);
        let (mut playback, logs) = recording(64);
        playback.band.play_from(0);
        settle(&mut playback, &song);
        let mut down = 0;
        for _ in 0..10_000 {
            let track = [bass, melody][random.below(2) as usize];
            let timing = (random.below(4) > 0).then(|| Timing {
                grid: GridSize::ALL[random.below(GridSize::ALL.len() as u64) as usize],
                strength: 1 + random.below(100) as u8,
            });
            song.apply(Command::SetTiming(clip(&song, track), timing))
                .unwrap();
            playback.band.update(&song, &Sounds::default()).unwrap();
            playback.band.collect_garbage();
            block(&mut playback, 64);
            assert_eq!(playback.band.fault(), None);
            down += logs.lock().unwrap()[&track].lock().unwrap().down.len();
        }
        assert!(down > 1_000, "{down}");
        settle(&mut playback, &song);
        playback.band.stop();
        for _ in 0..60 {
            settle(&mut playback, &song);
            block(&mut playback, 512);
        }
        for track in [bass, melody] {
            assert!(logs.lock().unwrap()[&track].lock().unwrap().down.is_empty());
        }
    }

    fn swung(song: &Song, grid: GridSize, late: i64) -> Song {
        let mut song = song.clone();
        song.apply(Command::SetSwing(Swing { grid, late })).unwrap();
        song
    }

    #[test]
    fn swing_plays_every_second_step_late() {
        const S: i64 = TICKS_PER_SIXTEENTH;
        let mut song = Song::default();
        let track = first(&song);
        for start in 0..8 {
            add_note(&mut song, track, 42, start, 1);
        }
        let heard = |song: &Song| -> Vec<_> {
            let notes = track_notes(song, track).into_iter();
            let mut notes: Vec<_> = notes.map(|n| (n.start, n.start + n.length)).collect();
            notes.sort_unstable();
            notes
        };
        let sixteenths = heard(&swung(&song, GridSize::Sixteenth, 6_720));
        for (pair, notes) in (0..).zip(sixteenths.chunks(2)) {
            let (start, middle, end) = (2 * pair * S, (2 * pair + 1) * S + 6_720, 2 * (pair + 1));
            assert_eq!(notes, [(start, middle), (middle, end * S)]);
        }
        let eighths = heard(&swung(&song, GridSize::Eighth, 13_440));
        // Two thirds of a beat, then one.
        let first_beat = [0, 26_880, 53_760, 67_200, 80_640];
        let expected: Vec<_> = first_beat.windows(2).map(|w| (w[0], w[1])).collect();
        assert_eq!(eighths[..4], expected);
        // The notes that someone wrote are where they were.
        let written = |song: &Song| song.notes().collect::<Vec<_>>();
        let swung = swung(&song, GridSize::Eighth, 13_440);
        assert_eq!(written(&swung), written(&song));
    }

    /// The song of [`loosely_played`] from a sixteenth on, so that its clip starts in the middle
    /// of a pair, with a timing and movements of the wheels. Then the same with everything that
    /// is heard written out in one clip, where `place` puts it.
    fn by_hand(place: impl Fn(i64) -> i64) -> (Song, Song) {
        const S: i64 = TICKS_PER_SIXTEENTH;
        let (mut song, _) = loosely_played();
        let track = first(&song);
        let id = clip(&song, track);
        let times = song.clip(id).unwrap().times();
        let times = ClipTimes { start: S, ..times };
        let bend = vec![(9 * S + 50, 1_000), (10 * S + 7, -2_000), (12 * S, 0)];
        let timing = Timing {
            grid: GridSize::Sixteenth,
            strength: 50,
        };
        for command in [
            Command::SetTempo(Tempo::new(173.0).unwrap()),
            Command::ChangeClip(id, track, times),
            Command::SetMoves(id, MoveKind::Bend, 0..16 * S, bend),
            Command::SetMoves(id, MoveKind::Wheel, 0..16 * S, vec![(11 * S + 3, 90)]),
            Command::SetTiming(id, Some(timing)),
        ] {
            song.apply(command).unwrap();
        }
        let notes = track_notes(&song, track);
        let moves = track_moves(&song, track);
        assert!(notes.len() > 12 && moves.len() > 12);
        let mut written = song.clone();
        written.apply(Command::RemoveClip(id)).unwrap();
        let mut new = Clip::new(ClipTimes::new(0, bar_start(4)));
        // It holds nothing, but notes that end together then do so in the same order.
        new = new.with_moves(MoveKind::Pedal, [(bar_start(4) - 1, 1)]);
        let kinds = [MoveKind::Bend, MoveKind::Wheel];
        for kind in kinds {
            let points = moves.iter().filter_map(|m| match (kind, m.movement) {
                (MoveKind::Bend, Movement::Bend(value)) => Some((place(m.tick), value)),
                (MoveKind::Wheel, Movement::Wheel(value)) => Some((place(m.tick), value.into())),
                _ => None,
            });
            new = new.with_moves(kind, points.collect::<Vec<_>>());
        }
        let mut slides = Vec::new();
        let placed = (0..).map(NoteId::new).zip(&notes).map(|(id, note)| {
            let (start, end) = (place(note.start), place(note.start + note.length));
            if note.pitch == 64 && note.length > S {
                let moves = vec![(0, 0), (place(note.start + S) - start, 300)];
                slides.push((id, NoteMoves::default().with(NoteMoveKind::Pitch, moves)));
            }
            (id, note_from(note.pitch, start, end))
        });
        new = new.with_notes(placed.collect::<Vec<_>>());
        // The first of its two notes, each time round.
        slides.retain(|(id, _)| {
            let note = &notes[id.number() as usize];
            let next = |other: &PatternNote| other.start == note.start + note.length;
            notes.iter().any(|other| other.pitch == 64 && next(other))
        });
        assert!(slides.len() > 1);
        for (id, moves) in slides {
            new = new.with_note_moves(id, moves);
        }
        let add = Command::AddClip(track, written.new_clip_id(), Box::new(new));
        written.apply(add).unwrap();
        (song, written)
    }

    #[test]
    fn swing_sounds_like_moving_everything_by_hand() {
        let (straight, same) = by_hand(|tick| tick);
        let before = render(&straight, 256);
        assert!(render(&same, 256) == before);
        for grid in [GridSize::Sixteenth, GridSize::Eighth] {
            assert!(render(&swung(&straight, grid, 0), 256) == before);
            for late in [3_226, grid.ticks() / 3] {
                let (song, written) = by_hand(|tick| Swing { grid, late }.heard(tick));
                let swung_song = swung(&song, grid, late);
                let track = first(&song);
                let sorted = |song: &Song| {
                    let (mut notes, slides) = heard_notes(song, track);
                    notes.sort_by_key(|note| (note.start, note.pitch));
                    (notes, slides, track_moves(song, track))
                };
                assert_eq!(sorted(&swung_song), sorted(&written));
                for block in [64, 256] {
                    let expected = render(&written, block);
                    assert!(expected != before);
                    let context = format!("{grid:?} {late} in blocks of {block}");
                    assert!(render(&swung_song, block) == expected, "{context}");
                }
            }
        }
    }

    #[test]
    fn swing_never_makes_notes_overlap_or_leaves_one_without_a_length() {
        let mut random = Random(0x1234_5678_9ABC_DEF1);
        let mut left_out = 0;
        for turn in 0..300 {
            let mut song = Song::default();
            let track = first(&song);
            let id = clip(&song, track);
            let (mut at, mut written) = (0, 0);
            loop {
                // Some are so short that swing leaves nothing of them.
                at += random.below(3) as i64 * random.below(20_000) as i64;
                let length = 1 + [0, random.below(20_000) as i64][random.below(2) as usize];
                if at + length > song.loop_length() {
                    break;
                }
                let add = Command::AddNote(id, song.new_note_id(), note_from(60, at, at + length));
                song.apply(add).unwrap();
                let bend = Command::SetNoteMoves(
                    NoteId::new(written),
                    NoteMoveKind::Pitch,
                    vec![(0, 50), (1, 100), (length / 2 + 2, 0)],
                );
                song.apply(bend).unwrap();
                at += length;
                written += 1;
            }
            let grid = [GridSize::Eighth, GridSize::Sixteenth][turn % 2];
            let late = random.below(grid.ticks() as u64 / 2 + 1) as i64;
            let song = swung(&song, grid, late);
            let mut notes = track_notes(&song, track);
            notes.sort_by_key(|note| note.start);
            assert!(notes.iter().all(|note| note.length > 0));
            let fits = |pair: &[PatternNote]| pair[0].start + pair[0].length <= pair[1].start;
            assert!(notes.windows(2).all(fits));
            left_out += written as usize - notes.len();
            let notes = Notes::new(track, &song, &Part::of(&song), 0.3, Vec::new());
            assert!(notes.pattern().is_ok(), "turn {turn}");
        }
        assert!(left_out > 100, "{left_out}");
    }

    #[test]
    fn no_note_sticks_while_swing_changes_10_000_times() {
        let (mut song, bass, melody) = two_tracks();
        for (pitch, start) in [(50, 1), (52, 2), (55, 5), (57, 11), (59, 31)] {
            let start = start * TICKS_PER_SIXTEENTH + 97;
            // The last goes on to the end of the loop.
            let end = (start + 30_000).min(song.loop_length());
            for track in [bass, melody] {
                let new = note_from(pitch, start, end);
                let add = Command::AddNote(clip(&song, track), song.new_note_id(), new);
                song.apply(add).unwrap();
            }
        }
        let mut random = Random(0x2545_F491_4F6C_DD1D);
        let (mut playback, logs) = recording(64);
        playback.band.play_from(0);
        settle(&mut playback, &song);
        let (mut down, mut turns, mut last) = (0, 0, 0);
        for _ in 0..10_000 {
            let grid = [GridSize::Eighth, GridSize::Sixteenth][random.below(2) as usize];
            let late = random.below(grid.ticks() as u64 / 2 + 1) as i64;
            song = swung(&song, grid, late);
            playback.band.update(&song, &Sounds::default()).unwrap();
            playback.band.collect_garbage();
            block(&mut playback, 64);
            assert_eq!(playback.band.fault(), None);
            down += logs.lock().unwrap()[&bass].lock().unwrap().down.len();
            let now = playback.band.position().unwrap_or(0);
            turns += usize::from(now < last);
            last = now;
        }
        assert!(down > 1_000 && turns >= 3, "{down} {turns}");
        settle(&mut playback, &song);
        playback.band.stop();
        for _ in 0..60 {
            settle(&mut playback, &song);
            block(&mut playback, 512);
        }
        for track in [bass, melody] {
            assert!(logs.lock().unwrap()[&track].lock().unwrap().down.is_empty());
        }
    }

    /// Every track starts, loops and changes tempo on the same sample, and a block's size
    /// makes no difference to which sample that is.
    #[test]
    fn tracks_start_loop_and_change_tempo_on_the_same_sample() {
        for rate in [44_100, 48_000] {
            let mut song = Song::default();
            let tempo = |bpm| Command::SetTempo(Tempo::new(bpm).unwrap());
            song.apply(tempo(173.0)).unwrap();
            let tracks = [first(&song), add_track(&mut song), add_track(&mut song)];
            for track in tracks {
                for start in 0..32 {
                    add_note(&mut song, track, 60, start, 1);
                }
            }
            let loop_samples = |song: &Song| {
                let samples_per_tick = song.tempo().samples_per_tick(rate.into());
                song.loop_length() as f64 * samples_per_tick
            };
            let mut before = None;
            for frames in [1, 64, 256, 1_000] {
                let mut song = song.clone();
                let (mut playback, logs) = recording_at(rate, frames);
                playback.band.play_from(0);
                assert!(playback.band.update(&song, &Sounds::default()).unwrap());
                // A place that every block size reaches, in the second loop.
                let change = (loop_samples(&song) * 1.5) as usize / 32_000 * 32_000;
                for _ in 0..change / frames {
                    block(&mut playback, frames);
                }
                song.apply(tempo(97.3)).unwrap();
                assert!(playback.band.update(&song, &Sounds::default()).unwrap());
                let rest = loop_samples(&song) as usize / 32_000 * 32_000;
                for _ in 0..rest / frames {
                    block(&mut playback, frames);
                }
                let logs = logs.lock().unwrap();
                let starts = tracks.map(|id| logs[&id].lock().unwrap().starts.clone());
                assert!(starts[0].len() > 70);
                assert_eq!(starts[0][0].0, 0);
                assert_eq!(
                    starts[0][32].0,
                    loop_samples(&empty(173.0)).round() as usize
                );
                assert!(starts[0] == starts[1] && starts[0] == starts[2]);
                let same = before.get_or_insert_with(|| starts[0].clone());
                assert!(*same == starts[0], "{rate} Hz in blocks of {frames}");
            }
        }
    }

    fn empty(bpm: f64) -> Song {
        let mut song = Song::default();
        song.apply(Command::SetTempo(Tempo::new(bpm).unwrap()))
            .unwrap();
        song
    }

    /// An edit that a person could make.
    fn random_edit(song: &mut Song, random: &mut Random) -> Option<Command> {
        let tracks: Vec<_> = song.tracks().map(|(id, _)| id).collect();
        let track = tracks[random.below(tracks.len() as u64) as usize];
        let notes: Vec<_> = song.notes().map(|(id, _)| id).collect();
        let command = match random.below(12) {
            0 | 1 => {
                let new = new_track(song);
                Command::AddTrack(song.new_track_id(), 0, Box::new(new))
            }
            2 => Command::RemoveTrack(track),
            3 => Command::MoveTrack(track, random.below(8) as usize),
            4 | 5 => {
                let mut info = song.track(track).unwrap().info().clone();
                info.muted = random.below(3) == 0;
                info.volume_db = random.below(66) as f32 - 60.0;
                Command::ChangeTrack(track, info)
            }
            6 => {
                let bpm = 20.0 + random.below(2_800) as f64 / 10.0;
                Command::SetTempo(Tempo::new(bpm).unwrap())
            }
            7 if !notes.is_empty() => {
                Command::RemoveNote(notes[random.below(notes.len() as u64) as usize])
            }
            _ => {
                let start = random.below(31) as i64;
                let note = Note {
                    pitch: 30 + random.below(60) as u8,
                    velocity: 100,
                    start: start * TICKS_PER_SIXTEENTH,
                    length: (1 + random.below(32 - start as u64) as i64) * TICKS_PER_SIXTEENTH,
                };
                Command::AddNote(clip(song, track), song.new_note_id(), note)
            }
        };
        // Some are refused, such as removing the last track.
        song.apply(command).ok()
    }

    #[test]
    fn every_track_stays_in_time_through_any_edits() {
        let mut random = Random(0x9E37_79B9_7F4A_7C15);
        let (mut playback, logs) = recording(512);
        let mut song = Song::default();
        let mut undo: Vec<Command> = Vec::new();
        let (mut full, mut compared) = (0, 0);
        playback.band.play_from(0);
        let mut playing = true;
        for round in 0..10_000 {
            match random.below(10) {
                0..=6 => undo.extend(random_edit(&mut song, &mut random)),
                7 | 8 => {
                    if let Some(command) = undo.pop() {
                        song.apply(command).unwrap();
                    }
                }
                _ => {
                    playing = random.below(4) > 0;
                    if playing {
                        playback.band.play_from(0);
                    } else {
                        playback.band.stop();
                    }
                }
            }
            if random.below(20) == 0 {
                // Someone keeps the queues full.
                let track = first(&song);
                while playback.band.preview(track, 60, 100).is_ok() {}
                full += 1;
            }
            let done = playback.band.update(&song, &Sounds::default()).unwrap();
            // Sometimes the engine is slow, and many edits come together.
            if random.below(3) == 0 {
                continue;
            }
            let frames = 1 + random.below(512) as usize;
            block(&mut playback, frames);
            playback.band.collect_garbage();
            if !done {
                continue;
            }
            let logs = logs.lock().unwrap();
            let places: Vec<_> = song
                .tracks()
                .map(|(id, _)| logs[&id].lock().unwrap().places.last().copied().unwrap())
                .collect();
            for place in &places {
                assert_eq!(place.is_some(), playing, "round {round}");
                let (Some(place), Some(first)) = (place, places[0]) else {
                    continue;
                };
                // Around the loop, which lasts 8 quarter notes. One sample at the fastest
                // tempo is 0.0001.
                let apart = (place - first).abs();
                let apart = apart.min(8.0 - apart);
                assert!(apart < 0.000_11, "round {round}: {places:?}");
                compared += 1;
            }
        }
        assert!(full > 300 && compared > 10_000, "{full} {compared}");

        // No note sticks, and a new start plays exactly what is in the song.
        playback.band.stop();
        settle(&mut playback, &song);
        for _ in 0..60 {
            block(&mut playback, 512);
        }
        for (id, _) in song.tracks() {
            assert!(logs.lock().unwrap()[&id].lock().unwrap().down.is_empty());
        }
        playback.band.play_from(0);
        settle(&mut playback, &song);
        let spt = song.tempo().samples_per_tick(RATE.into());
        let loop_samples = (song.loop_length() as f64 * spt) as usize;
        let begin = logs.lock().unwrap()[&first(&song)].lock().unwrap().samples;
        let mut left = loop_samples - 1;
        while left > 0 {
            let frames = left.min(512);
            block(&mut playback, frames);
            left -= frames;
        }
        for (id, track) in song.tracks() {
            let logs = logs.lock().unwrap();
            let log = logs[&id].lock().unwrap();
            let from = log.samples - (loop_samples - 1);
            let mut heard: Vec<_> = (log.starts.iter())
                .filter(|(at, _)| *at >= from)
                .map(|(at, pitch)| (at - from, *pitch))
                .collect();
            let notes = track.clips().flat_map(|(_, clip)| clip.notes());
            let mut expected: Vec<_> = notes
                .map(|(_, note)| ((note.start as f64 * spt).round() as usize, note.pitch))
                .collect();
            heard.sort_unstable();
            expected.sort_unstable();
            assert_eq!(heard, expected);
        }
        assert!(begin > 0);
    }

    /// Holds one level while it exists.
    struct Drone;

    impl Device for Drone {
        fn descriptor(&self) -> Arc<DeviceDescriptor> {
            Recorder(Arc::default()).descriptor()
        }

        fn prepare(&mut self, _: &ProcessConfig) {}

        fn process(&mut self, context: ProcessContext<'_>) {
            context.output.left.fill(0.1);
            context.output.right.fill(0.1);
        }

        fn reset(&mut self) {}

        fn latency_samples(&self) -> u32 {
            0
        }

        fn tail(&self) -> Tail {
            Tail::Infinite
        }
    }

    #[test]
    fn muting_a_volume_and_removing_a_track_do_not_click() {
        let mut song = Song::default();
        let one = first(&song);
        let two = add_track(&mut song);
        let mut playback = playback(RATE, 256, |_, _| Box::new(Drone));
        settle(&mut playback, &song);
        let mut sound = Vec::new();
        let mut play = |playback: &mut Playback, song: &Song| {
            for _ in 0..20 {
                playback.band.update(song, &Sounds::default()).unwrap();
                sound.extend(block(playback, 256));
                playback.band.collect_garbage();
            }
        };
        play(&mut playback, &song);
        change(&mut song, one, |info| info.volume_db = 6.0);
        play(&mut playback, &song);
        change(&mut song, one, |info| info.muted = true);
        play(&mut playback, &song);
        let undo = song.apply(Command::RemoveTrack(two)).unwrap();
        // It stays until nothing is left in it, which takes about 180 ms.
        play(&mut playback, &song);
        play(&mut playback, &song);
        assert!(playback.band.update(&song, &Sounds::default()).unwrap());
        assert_eq!(playback.band.members.len(), 1);
        assert_eq!(sound.last(), Some(&0.0));
        // Each lasts 480 samples. The largest is from 2 to 0.
        let most = 0.2 / 480.0 * 1.01;
        let step = sound.windows(2).map(|pair| (pair[1] - pair[0]).abs());
        let step = step.fold(0.0, f32::max);
        assert!(step <= most, "{step} is over {most}");
        song.apply(undo).unwrap();
        settle(&mut playback, &song);
    }

    /// A track that comes back at once keeps its place, even if it missed a change of tempo,
    /// or one that was undone again.
    #[test]
    fn undoing_a_removal_at_once_stays_in_time() {
        for tempo_comes_back in [false, true] {
            let (mut song, bass, melody) = two_tracks();
            let (mut playback, logs) = recording(256);
            playback.band.play_from(0);
            settle(&mut playback, &song);
            for _ in 0..50 {
                block(&mut playback, 256);
            }
            let player = Arc::clone(&logs.lock().unwrap()[&melody]);
            let bring_back = song.apply(Command::RemoveTrack(melody)).unwrap();
            let slower = Command::SetTempo(Tempo::new(40.0).unwrap());
            let old_tempo = song.apply(slower).unwrap();
            let old_tempo = tempo_comes_back.then_some(old_tempo);
            // All of this is over before the track has faded out.
            for undo in old_tempo.into_iter().chain([bring_back]) {
                assert!(!playback.band.update(&song, &Sounds::default()).unwrap());
                for _ in 0..3 {
                    block(&mut playback, 256);
                }
                song.apply(undo).unwrap();
            }
            settle(&mut playback, &song);
            block(&mut playback, 256);
            let logs = logs.lock().unwrap();
            assert!(Arc::ptr_eq(&player, &logs[&melody]), "it had faded out");
            let [bass, melody] = [bass, melody].map(|id| {
                let log = logs[&id].lock().unwrap();
                log.places.last().copied().unwrap().unwrap()
            });
            assert!(
                (bass - melody).abs() < 1e-6,
                "{bass} {melody} {tempo_comes_back}"
            );
        }
    }

    /// A player waits while nobody takes its old notes back, and would miss a new tempo. So
    /// sending new ones takes the old ones back.
    #[test]
    fn many_edits_without_a_clean_up_stay_in_time() {
        let (mut song, bass, melody) = two_tracks();
        let (mut playback, logs) = recording(256);
        playback.band.play_from(0);
        settle(&mut playback, &song);
        // More than the player's queue of old patterns holds, but it still has room for
        // messages.
        for _ in 0..40 {
            // Only one track changes.
            let note = add_note(&mut song, bass, 90, 0, 1);
            playback.band.update(&song, &Sounds::default()).unwrap();
            block(&mut playback, 256);
            song.apply(Command::RemoveNote(note)).unwrap();
            playback.band.update(&song, &Sounds::default()).unwrap();
            block(&mut playback, 256);
        }
        let slower = Command::SetTempo(Tempo::new(40.0).unwrap());
        song.apply(slower).unwrap();
        for _ in 0..10 {
            playback.band.update(&song, &Sounds::default()).unwrap();
            block(&mut playback, 256);
        }
        let logs = logs.lock().unwrap();
        let [bass, melody] = [bass, melody].map(|id| {
            let log = logs[&id].lock().unwrap();
            log.places.last().copied().unwrap().unwrap()
        });
        assert!((bass - melody).abs() < 1e-6, "{bass} {melody}");
    }

    fn live(key: u64, action: LiveAction) -> LiveNote {
        LiveNote {
            key: LiveKey(key),
            time_nanos: 0,
            action,
        }
    }

    #[test]
    fn a_live_note_ends_on_the_track_where_it_started() {
        const START: LiveAction = LiveAction::Start {
            pitch: 60,
            velocity: 100,
        };
        let (mut song, bass, melody) = two_tracks();
        let (mut playback, logs) = recording(256);
        settle(&mut playback, &song);
        let band = &mut playback.band;
        // The other track is busy, so the change waits. The live note does not.
        while band.preview(bass, 60, 100).is_ok() {}
        add_note(&mut song, melody, 90, 0, 1);
        assert!(!band.update(&song, &Sounds::default()).unwrap());
        band.play_live(melody, live(1, START)).unwrap();
        block(&mut playback, 256);
        let down = |id: TrackId| logs.lock().unwrap()[&id].lock().unwrap().down.len();
        assert_eq!(down(melody), 1);
        let news = playback.band.next_played();
        assert!(matches!(news, Some((id, Played::Note { .. })) if id == melody));

        // It is still there while the track fades out, but takes no new notes.
        song.apply(Command::RemoveTrack(melody)).unwrap();
        playback.band.update(&song, &Sounds::default()).unwrap();
        assert!(playback.band.play_live(melody, live(2, START)).is_err());
        assert!(playback.band.preview(melody, 60, 100).is_err());
        let end = live(1, LiveAction::End);
        playback.band.play_live(melody, end).unwrap();
        block(&mut playback, 256);
        assert_eq!(down(melody), 0);
        settle(&mut playback, &song);
        // The news outlives the track.
        let news = playback.band.next_played();
        assert!(matches!(news, Some((id, Played::Note { .. })) if id == melody));
        assert_eq!(playback.band.next_played(), None);
        // Now the track is gone, and so is the note.
        assert!(playback.band.play_live(melody, end).is_ok());
        let note = end;
        let news = Played::Note { note, place: None };
        assert_eq!(playback.band.next_played(), Some((melody, news)));
        assert!(playback.band.play_live(melody, live(3, START)).is_err());
    }

    fn set(song: &mut Song, track: TrackId, id: u32, value: f32) {
        let synth = song.track(track).unwrap().instrument().0;
        let set = Command::SetControl(synth, ControlId(id), Some(value));
        song.apply(set).unwrap();
    }

    #[test]
    fn each_track_has_its_own_sound() {
        let synth = |_, _: &Track| Box::new(fq_devices::synth::Synth::new()) as Box<dyn Device>;
        let render = |song: &Song| {
            render_offline(song, &Sounds::default(), 0, synth, RATE, 256, 60_000)
                .unwrap()
                .0
        };
        let (mut song, bass, melody) = two_tracks();
        for track in [bass, melody] {
            change(&mut song, track, |info| info.volume_db = -20.0);
        }
        for (track, preset) in [(bass, 1), (melody, 2)] {
            for (id, value) in fq_devices::presets::PRESETS[preset].values {
                set(&mut song, track, id.0, *value);
            }
        }
        let alone = |other| {
            let mut song = song.clone();
            song.apply(Command::RemoveTrack(other)).unwrap();
            render(&song)
        };
        let (one, two) = (alone(melody), alone(bass));
        let sum: Vec<_> = one.iter().zip(&two).map(|(a, b)| a + b).collect();
        assert!(sum.iter().all(|s| s.abs() < 0.8) && one != two);
        assert!(render(&song) == sum);
    }

    /// A player with no conductor, volume or main output is how one track was played before
    /// there could be more.
    #[test]
    fn one_track_sounds_the_same_as_a_player_alone() {
        let (mut song, _, melody) = two_tracks();
        song.apply(Command::RemoveTrack(melody)).unwrap();
        let track = first(&song);
        let frames = 60_000;
        for preset in fq_devices::presets::PRESETS {
            let mut song = song.clone();
            for (id, value) in preset.values {
                set(&mut song, track, id.0, *value);
            }
            let synth = || Box::new(fq_devices::synth::Synth::new());
            let (mut player, mut controls) = Player::new(RATE.into(), 256, synth());
            let samples_per_tick = song.tempo().samples_per_tick(RATE.into());
            let notes = Notes::new(track, &song, &Part::of(&song), samples_per_tick, Vec::new());
            controls.set_pattern(notes.pattern().unwrap()).unwrap();
            for (id, value) in preset.values {
                controls.set_parameter(*id, *value).unwrap();
            }
            controls.play_from(0, Sounding::default()).unwrap();
            let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
            for (left, right) in left.chunks_mut(256).zip(right.chunks_mut(256)) {
                player.process(&[], StereoMut { left, right });
            }
            let peak = left.iter().fold(0.0_f32, |peak, s| peak.max(s.abs()));
            assert!((0.01..0.8).contains(&peak), "{}: {peak}", preset.name);
            let band = render_offline(
                &song,
                &Sounds::default(),
                0,
                move |_, _| synth(),
                RATE,
                256,
                frames,
            )
            .unwrap();
            assert!(band == (left, right), "{}", preset.name);
        }
    }

    #[test]
    fn a_turned_dial_sends_one_message_and_a_full_queue_sends_the_rest_later() {
        let mut song = two_tracks().0;
        let track = first(&song);
        let synth = |_, _: &Track| Box::new(fq_devices::synth::Synth::new()) as Box<dyn Device>;
        let mut playback = playback(RATE, 256, synth);
        playback.band.play_from(0);
        settle(&mut playback, &song);
        block(&mut playback, 256);
        let id = playback.band.members[0].controls[0].0.id.0;
        let (low, high) = {
            let control = &playback.band.members[0].controls[0].0;
            (
                control.limit(f32::MIN).unwrap(),
                control.limit(f32::MAX).unwrap(),
            )
        };
        set(&mut song, track, id, low);
        settle(&mut playback, &song);
        set(&mut song, track, id, high);
        assert!(playback.band.update(&song, &Sounds::default()).unwrap());
        let player = &playback.band.members[0].player;
        assert!(player.has_room(62) && !player.has_room(63));
        while playback.band.preview(track, 60, 100).is_ok() {}
        set(&mut song, track, id, low);
        assert!(!playback.band.update(&song, &Sounds::default()).unwrap());
        assert_eq!(playback.band.members[0].controls[0].1, high);
        block(&mut playback, 256);
        assert!(playback.band.update(&song, &Sounds::default()).unwrap());
        assert_eq!(playback.band.members[0].controls[0].1, low);
    }

    /// Plays 0.5 on the left and nothing on the right, on the sample where a note starts.
    struct Impulse;

    impl Device for Impulse {
        fn descriptor(&self) -> Arc<DeviceDescriptor> {
            Recorder(Arc::default()).descriptor()
        }

        fn prepare(&mut self, _: &ProcessConfig) {}

        fn process(&mut self, context: ProcessContext<'_>) {
            context.output.left.fill(0.0);
            context.output.right.fill(0.0);
            for event in context.events {
                if let DeviceEvent::NoteOn { .. } = event.event {
                    context.output.left[event.frame] = 0.5;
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
    }

    /// Finds the starts of notes and clicks in the sound, which it takes in order.
    #[derive(Default)]
    struct Ears {
        heard: usize,
        /// How many samples the right side has been silent for.
        quiet: usize,
        notes: Vec<usize>,
        clicks: Vec<usize>,
    }

    impl Ears {
        fn hear(&mut self, playback: &mut Playback, frames: usize) {
            let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
            playback.engine.render(&mut left, &mut right);
            for (left, right) in left.iter().zip(&right) {
                if left - right > 0.2 {
                    self.notes.push(self.heard);
                }
                if *right == 0.0 {
                    self.quiet += 1;
                } else {
                    // A sine crosses 0, but never stays there.
                    if self.quiet > 20 || self.clicks.is_empty() {
                        self.clicks.push(self.heard);
                    }
                    self.quiet = 0;
                }
                self.heard += 1;
            }
        }
    }

    /// A note on every beat, which only [`Impulse`] and [`Recorder`] can play.
    fn note_on_every_beat() -> Song {
        let mut song = Song::default();
        let track = first(&song);
        let beats = song.loop_length() / TICKS_PER_QUARTER;
        for beat in 0..beats {
            add_note(&mut song, track, 60, beat * 4, 1);
        }
        song
    }

    fn set_tempo(song: &mut Song, bpm: f64) {
        let tempo = Command::SetTempo(Tempo::new(bpm).unwrap());
        song.apply(tempo).unwrap();
    }

    /// Whether each click is within one sample of where it should be.
    fn assert_near(clicks: &[usize], expected: &[f64]) {
        assert_eq!(clicks.len(), expected.len());
        for (click, expected) in clicks.iter().zip(expected) {
            let apart = (*click as f64 - expected).abs();
            assert!(apart <= 1.0, "{click} is not {expected}");
        }
    }

    #[test]
    fn clicks_and_notes_stay_on_the_beat_for_100_loops() {
        // Low, so that 100 loops do not take long.
        const LOW: u32 = 8_000;
        let mut random = Random(0x1234_5678_9ABC_DEF1);
        for _ in 0..6 {
            let mut song = note_on_every_beat();
            set_tempo(&mut song, 60.0 + random.below(24_000) as f64 / 100.0);
            let block = 1 + random.below(700) as usize;
            let mut playback = playback(LOW, block, |_, _| Box::new(Impulse));
            playback.band.set_metronome(true);
            playback.band.play_from(0);
            assert!(playback.band.update(&song, &Sounds::default()).unwrap());
            let beats = 100 * song.loop_length() / TICKS_PER_QUARTER;
            let beat = song.tempo().samples_per_tick(LOW.into()) * TICKS_PER_QUARTER as f64;
            // Half a beat after the last one.
            let end = ((beats as f64 - 0.5) * beat) as usize;
            let mut ears = Ears::default();
            while ears.heard < end {
                ears.hear(&mut playback, block.min(end - ears.heard));
            }
            let expected: Vec<_> = (0..beats).map(|i| i as f64 * beat).collect();
            assert_near(&ears.notes, &expected);
            assert_near(&ears.clicks, &expected);
        }
    }

    /// Where the clicks of this many beats are, with `parts` to each.
    fn every_part(song: &Song, rate: u32, parts: u8, beats: usize) -> Vec<f64> {
        let beat = song.tempo().samples_per_tick(rate.into()) * TICKS_PER_QUARTER as f64;
        let parts = usize::from(parts);
        (0..beats * parts)
            .map(|nth| nth as f64 * beat / parts as f64)
            .collect()
    }

    #[test]
    fn clicks_between_the_beats_are_on_their_sample_round_the_loop_and_after_a_new_tempo() {
        const LOW: u32 = 8_000;
        for parts in 1..=4 {
            let mut song = note_on_every_beat();
            set_tempo(&mut song, 97.3);
            let mut playback = playback(LOW, 300, |_, _| Box::new(Impulse));
            playback.band.set_metronome(true);
            playback.band.set_click_pattern(ClickPattern {
                parts,
                ..ClickPattern::default()
            });
            playback.band.play_from(0);
            assert!(playback.band.update(&song, &Sounds::default()).unwrap());
            let beats = 10 * (song.loop_length() / TICKS_PER_QUARTER) as usize;
            let expected = every_part(&song, LOW, parts, beats);
            let between = 0.5 * (expected[1] - expected[0]);
            let end = (expected[expected.len() - 1] + between) as usize;
            let mut ears = Ears::default();
            while ears.heard < end {
                ears.hear(&mut playback, 300.min(end - ears.heard));
            }
            assert_near(&ears.clicks, &expected);
            // A new tempo, on a beat.
            set_tempo(&mut song, 133.7);
            assert!(playback.band.update(&song, &Sounds::default()).unwrap());
            ears.clicks.clear();
            for _ in 0..200 {
                ears.hear(&mut playback, 300);
            }
            let step = song.tempo().samples_per_tick(LOW.into()) * TICKS_PER_QUARTER as f64;
            let step = step / f64::from(parts);
            for pair in ears.clicks.windows(2).skip(1) {
                let apart = (pair[1] - pair[0]) as f64;
                assert!(
                    (apart - step).abs() <= 1.0,
                    "{parts}: {apart} is not {step}"
                );
            }
        }
    }

    #[test]
    fn a_new_choice_between_beats_is_heard_from_the_next_beat() {
        for (before, after) in [(2, 1), (2, 3), (3, 4), (4, 2), (1, 2)] {
            let song = note_on_every_beat();
            let mut playback = playback(RATE, 256, |_, _| Box::new(Impulse));
            let parts = |parts| ClickPattern {
                parts,
                ..ClickPattern::default()
            };
            playback.band.set_click_pattern(parts(before));
            playback.band.set_metronome(true);
            playback.band.play_from(0);
            assert!(playback.band.update(&song, &Sounds::default()).unwrap());
            let mut ears = Ears::default();
            // Just after the second beat.
            let old = every_part(&song, RATE, before, 20);
            let changed = old[usize::from(before)] as usize + 256;
            while ears.heard < changed {
                ears.hear(&mut playback, 256);
            }
            playback.band.set_click_pattern(parts(after));
            assert!(playback.band.update(&song, &Sounds::default()).unwrap());
            let new = every_part(&song, RATE, after, 20);
            let third = new[2 * usize::from(after)] as usize;
            let end = new[3 * usize::from(after)] as usize + 100;
            while ears.heard < end {
                ears.hear(&mut playback, 256);
            }
            let mut expected: Vec<_> = old[..2 * usize::from(before)].to_vec();
            let rest = new.iter().copied();
            expected.extend(rest.filter(|at| *at as usize >= third && *at as usize <= end));
            assert_near(&ears.clicks, &expected);
        }
    }

    #[test]
    fn silent_beats_are_left_out_but_a_count_in_clicks_them() {
        let song = note_on_every_beat();
        let pattern = ClickPattern {
            parts: 1,
            beats: [Kind::Silent, Kind::Strong, Kind::Silent, Kind::Strong],
        };
        let beats = every_part(&song, RATE, 1, 8);
        let end = (beats[7] + 100.0) as usize;
        let mut playback = playback(RATE, 256, |_, _| Box::new(Impulse));
        playback.band.set_click_pattern(pattern);
        playback.band.set_metronome(true);
        playback.band.count_in(0, 4 * TICKS_PER_QUARTER);
        assert!(playback.band.update(&song, &Sounds::default()).unwrap());
        let mut ears = Ears::default();
        while ears.heard < end {
            ears.hear(&mut playback, 256);
        }
        // Four of the count, and then the second and fourth beat of the bar.
        let expected = [0, 1, 2, 3, 5, 7].map(|beat| beats[beat]);
        assert_near(&ears.clicks, &expected);
    }

    #[test]
    fn at_half_speed_the_notes_and_the_clicks_take_twice_as_long() {
        let mut random = Random(0x1357_9BDF_2468_ACE1);
        for speed in [1.0, 0.9, 0.75, 0.5] {
            let song = note_on_every_beat();
            let mut playback = playback(RATE, 256, |_, _| Box::new(Impulse));
            playback.band.set_speed(speed);
            playback.band.set_metronome(true);
            playback.band.play_from(0);
            assert!(playback.band.update(&song, &Sounds::default()).unwrap());
            let slowed: Vec<_> = every_part(&song, RATE, 1, 6)
                .iter()
                .map(|at| at / speed)
                .collect();
            let mut ears = Ears::default();
            while ears.heard < slowed[5] as usize + 100 {
                ears.hear(&mut playback, 1 + random.below(500) as usize);
            }
            assert_near(&ears.notes, &slowed);
            assert_near(&ears.clicks, &slowed);
        }
    }

    #[test]
    fn at_half_speed_drums_and_echo_repeats_come_twice_as_late() {
        // One hit on the second sixteenth, and when its sound is first loud.
        let first_loud = |kind: &str, echo: bool, speed: f64, from: usize| {
            let empty = Song::default();
            let track = new_track(&empty);
            let mut song = Song::with_track(first(&empty), track.with_kind(kind)).unwrap();
            let track = first(&song);
            add_note(&mut song, track, 36, 1, 1);
            if echo {
                add_effect(&mut song, track, "freequency.echo");
            }
            let mut playback = playback(RATE, 256, real);
            playback.band.set_speed(speed);
            playback.band.play_from(0);
            let sound = listen(&mut playback, &song, 200_000);
            let heard = sound.iter().enumerate().skip(from);
            let mut loud = heard.filter(|(_, sample)| sample.abs() > 0.01);
            loud.next().expect("it is heard").0
        };
        let drums = fq_devices::drum_kit::ID;
        let full = first_loud(drums, false, 1.0, 0);
        let half = first_loud(drums, false, 0.5, 0);
        assert!(half.abs_diff(2 * full) < 200, "{full} and {half}");
        // The first repeat of an echo, well after the hit itself has died.
        let repeat = |speed: f64| {
            let hit = first_loud(drums, true, speed, 0);
            first_loud(drums, true, speed, hit + (15_000.0 / speed) as usize) - hit
        };
        let (full, half) = (repeat(1.0), repeat(0.5));
        assert!(half.abs_diff(2 * full) < 400, "{full} and {half}");
    }

    #[test]
    fn a_count_in_clicks_the_parts_of_each_beat_also_at_half_speed() {
        for (parts, speed) in [(2, 1.0), (3, 0.5), (4, 0.75)] {
            let song = note_on_every_beat();
            let mut playback = playback(RATE, 256, |_, _| Box::new(Impulse));
            playback.band.set_speed(speed);
            playback.band.set_click_pattern(ClickPattern {
                parts,
                ..ClickPattern::default()
            });
            playback.band.set_metronome(true);
            playback.band.count_in(0, 4 * TICKS_PER_QUARTER);
            assert!(playback.band.update(&song, &Sounds::default()).unwrap());
            // The count of four beats, and two of the song.
            let expected: Vec<_> = every_part(&song, RATE, parts, 6)
                .iter()
                .map(|at| at / speed)
                .collect();
            let end = expected[expected.len() - 1] as usize + 100;
            let mut ears = Ears::default();
            while ears.heard < end {
                ears.hear(&mut playback, 256);
            }
            assert_near(&ears.clicks, &expected);
        }
    }

    #[test]
    fn new_strong_beats_are_heard_while_the_song_plays() {
        let all = |kind| ClickPattern {
            parts: 1,
            beats: [kind; 4],
        };
        let song = note_on_every_beat();
        let beat = every_part(&song, RATE, 1, 2)[1] as usize;
        let hear = |at_first: ClickPattern, later: ClickPattern| {
            let mut playback = playback(RATE, 256, |_, _| Box::new(Impulse));
            playback.band.set_click_pattern(at_first);
            playback.band.set_metronome(true);
            playback.band.play_from(0);
            let mut heard = listen(&mut playback, &song, beat + 512);
            playback.band.set_click_pattern(later);
            heard.extend(listen(&mut playback, &song, 2 * beat));
            heard
        };
        let changed = hear(all(Kind::Ordinary), all(Kind::Strong));
        let ordinary = hear(all(Kind::Ordinary), all(Kind::Ordinary));
        let strong = hear(all(Kind::Strong), all(Kind::Strong));
        // The third beat, after the change, against both.
        let third = 2 * beat..2 * beat + 2_000;
        assert_ne!(ordinary[third.clone()], strong[third.clone()]);
        assert_eq!(changed[third.clone()], strong[third]);
        assert_eq!(changed[..beat], ordinary[..beat]);
    }

    #[test]
    fn a_song_that_waits_starts_with_the_first_note_and_clicks_on_it() {
        for by_queue in [false, true] {
            let song = note_on_every_beat();
            let track = first(&song);
            let mut playback = playback(RATE, 256, |_, _| Box::new(Impulse));
            let (mut sender, mut keeper) = live_queue();
            playback.band.hear(keeper.starts());
            playback.band.set_metronome(true);
            playback.band.start_on_note(0);
            assert!(playback.band.update(&song, &Sounds::default()).unwrap());
            if by_queue {
                playback.band.listen(track, keeper.lend().unwrap()).unwrap();
            }
            let mut ears = Ears::default();
            for _ in 0..40 {
                ears.hear(&mut playback, 256);
                playback.band.update(&song, &Sounds::default()).unwrap();
            }
            assert!(ears.clicks.is_empty() && ears.notes.is_empty());
            assert!(playback.band.is_waiting());
            assert_eq!(playback.band.position(), None);
            let note = LiveNote {
                key: LiveKey(1),
                time_nanos: 0,
                action: LiveAction::Start {
                    pitch: 64,
                    velocity: 100,
                },
            };
            let pressed = ears.heard;
            if by_queue {
                sender.send(note);
            } else {
                playback.band.play_live(track, note).unwrap();
            }
            let beat = every_part(&song, RATE, 1, 2)[1] as usize;
            while ears.heard < pressed + beat + 100 {
                ears.hear(&mut playback, 256);
                playback.band.update(&song, &Sounds::default()).unwrap();
            }
            assert!(!playback.band.is_waiting());
            // At once, as when nothing plays, and the song with it.
            let expected = [pressed as f64, (pressed + beat) as f64];
            assert_near(&ears.clicks, &expected);
            assert_eq!(ears.notes[0], pressed);
        }
    }

    #[test]
    fn clicks_and_notes_stay_together_when_the_tempo_changes() {
        let mut random = Random(0xFEDC_BA98_7654_3211);
        let mut song = note_on_every_beat();
        let mut playback = playback(RATE, 256, |_, _| Box::new(Impulse));
        playback.band.set_metronome(true);
        playback.band.play_from(0);
        assert!(playback.band.update(&song, &Sounds::default()).unwrap());
        let mut ears = Ears::default();
        for _ in 0..60 {
            for _ in 0..1 + random.below(300) {
                ears.hear(&mut playback, 256);
            }
            set_tempo(&mut song, 40.0 + random.below(2_600) as f64 / 10.0);
            assert!(playback.band.update(&song, &Sounds::default()).unwrap());
            playback.band.collect_garbage();
        }
        // The last beat may have only just begun.
        for _ in 0..4 {
            ears.hear(&mut playback, 256);
        }
        assert!(ears.notes.len() > 60, "{}", ears.notes.len());
        let notes: Vec<_> = ears.notes.iter().map(|at| *at as f64).collect();
        assert_near(&ears.clicks, &notes);
    }

    #[test]
    fn the_first_beat_of_each_bar_is_higher() {
        let song = Song::default();
        let mut playback = playback(RATE, 256, |_, _| Box::new(Impulse));
        playback.band.set_metronome(true);
        playback.band.play_from(0);
        assert!(playback.band.update(&song, &Sounds::default()).unwrap());
        let beat = song.tempo().samples_per_tick(RATE.into()) * TICKS_PER_QUARTER as f64;
        let mut sound = Vec::new();
        while sound.len() < (12.0 * beat) as usize {
            sound.extend(block(&mut playback, 256));
        }
        for i in 0..12 {
            let from = (f64::from(i) * beat) as usize;
            let rises = sound[from..from + 1_440].windows(2);
            let waves = rises.filter(|pair| pair[0] < 0.0 && pair[1] >= 0.0).count();
            assert_eq!(waves > 37, i % 4 == 0, "beat {i} has {waves} waves");
        }
    }

    #[test]
    fn turning_the_metronome_on_and_off_does_not_click_or_change_the_song() {
        // The steepest that the loudest click ever is.
        let most = 0.2512 * std::f32::consts::TAU * 1_500.0 / RATE as f32;
        let song = Song::default();
        let beat = song.tempo().samples_per_tick(RATE.into()) * TICKS_PER_QUARTER as f64;
        // Off at places all through a click, and soon on again.
        for off in (0..1_500).step_by(50) {
            for on in [64, 300, 5_000] {
                let mut playback = playback(RATE, 256, |_, _| Box::new(Drone));
                playback.band.play_from(0);
                let mut sound = Vec::new();
                let play = |playback: &mut Playback, sound: &mut Vec<f32>, frames: usize| {
                    let end = sound.len() + frames;
                    while sound.len() < end {
                        playback.band.update(&song, &Sounds::default()).unwrap();
                        sound.extend(block(playback, 64.min(end - sound.len())));
                        playback.band.collect_garbage();
                    }
                };
                play(&mut playback, &mut sound, 1_000);
                assert!(sound.iter().all(|s| *s == 0.1), "it starts off");
                playback.band.set_metronome(true);
                play(&mut playback, &mut sound, beat as usize - 1_000 + off);
                playback.band.set_metronome(false);
                play(&mut playback, &mut sound, on);
                playback.band.set_metronome(true);
                play(&mut playback, &mut sound, 2 * beat as usize);
                playback.band.set_metronome(false);
                // It stays until nothing is left in it, which takes about 180 ms.
                play(&mut playback, &mut sound, 10_000);
                let steps = sound.windows(2).map(|pair| (pair[1] - pair[0]).abs());
                let step = steps.fold(0.0, f32::max);
                assert!(step > 0.02 && step <= most * 1.05, "{off} {on}: {step}");
                assert!(sound[sound.len() - 1_000..].iter().all(|s| *s == 0.1));
                // It leaves nothing behind, and has no news.
                assert_eq!(playback.band.members.len(), 1);
                playback.band.stop();
                play(&mut playback, &mut sound, 64);
                let news: Vec<_> = std::iter::from_fn(|| playback.band.next_played()).collect();
                assert_eq!(news.len(), 1, "{news:?}");
            }
        }
    }

    /// The next samples on the left, which is where [`Impulse`] is.
    fn left(playback: &mut Playback, frames: usize) -> Vec<f32> {
        let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
        playback.engine.render(&mut left, &mut right);
        left
    }

    /// Plays a note at bar 2 after a count of this many bars, and returns the playback and what
    /// was heard until a beat after that.
    fn count_in(bars: i64, metronome: bool, gain: f32) -> (Playback, Vec<f32>) {
        let mut song = Song::default();
        let track = first(&song);
        add_note(&mut song, track, 60, 16, 1);
        let mut playback = playback(RATE, 256, |_, _| Box::new(Impulse));
        playback.band.set_click_gain(gain);
        playback.band.set_metronome(metronome);
        playback.band.count_in(bar_start(1), bar_start(bars));
        assert!(playback.band.update(&song, &Sounds::default()).unwrap());
        let mut sound = Vec::new();
        // A beat lasts 24,000 samples.
        while sound.len() < (bars as usize * 4 + 1) * 24_000 {
            let ticks = playback.band.count_left();
            let beats = ticks.map(|left| (left as f64 / TICKS_PER_QUARTER as f64).ceil());
            let expected = bars as f64 * 4.0 - (sound.len() as f64 / 24_000.0).floor();
            assert_eq!(
                beats,
                (expected > 0.0).then_some(expected),
                "{}",
                sound.len()
            );
            sound.extend(left(&mut playback, 256));
            if playback.band.end_count() {
                assert!(!metronome);
                playback.band.update(&song, &Sounds::default()).unwrap();
            }
        }
        (playback, sound)
    }

    #[test]
    fn a_count_clicks_even_if_the_metronome_is_off() {
        for (bars, metronome) in [(1, false), (1, true), (2, false), (2, true)] {
            let (mut playback, sound) = count_in(bars, metronome, 1.0);
            let count = bars as usize * 4;
            for beat in 0..count {
                let click = &sound[beat * 24_000..][..1_440];
                assert!(click[0] != 0.0 && peak(click) > 0.2, "{beat}");
                assert_eq!(
                    peak(&sound[beat * 24_000 + 1_440..(beat + 1) * 24_000]),
                    0.0
                );
            }
            // The song starts on the exact sample, with a click of its own only if that is on.
            let song = &sound[count * 24_000..];
            assert!(song[0] > 0.45, "{}", song[0]);
            assert_eq!(peak(&song[2..1_440]) > 0.1, metronome);
            // It is gone soon after, if nobody wants it.
            for _ in 0..100 {
                block(&mut playback, 256);
                playback
                    .band
                    .update(&Song::default(), &Sounds::default())
                    .unwrap();
                playback.band.collect_garbage();
            }
            let clicks = playback.band.members.iter();
            let clicks = clicks.filter(|member| member.track.is_none()).count();
            assert_eq!(clicks, usize::from(metronome));
        }
    }

    #[test]
    fn the_level_of_the_clicks_changes_nothing_else() {
        let (_, usual) = count_in(1, true, 1.0);
        for gain in [0.0, 0.5, 2.0] {
            let (_, sound) = count_in(1, true, gain);
            let clicks = |sound: &[f32]| peak(&sound[..90_000]);
            assert!(
                (clicks(&sound) - clicks(&usual) * gain).abs() < 1e-6,
                "{gain}"
            );
            if gain == 0.0 {
                assert_eq!(peak(&sound[1..95_000]), 0.0);
                assert_eq!(sound[96_000], 0.5);
            }
        }
    }

    #[test]
    fn stopping_or_playing_ends_a_count() {
        let song = note_on_every_beat();
        let mut playback = playback(RATE, 256, |_, _| Box::new(Impulse));
        playback.band.count_in(0, bar_start(1));
        assert_eq!(playback.band.count_left(), Some(bar_start(1)));
        playback.band.update(&song, &Sounds::default()).unwrap();
        block(&mut playback, 256);
        assert!(playback.band.count_left().unwrap() < bar_start(1));
        assert_eq!(playback.band.position(), Some(0));
        playback.band.stop();
        playback.band.update(&song, &Sounds::default()).unwrap();
        assert_eq!(playback.band.count_left(), None);
        block(&mut playback, 256);
        assert_eq!(playback.band.position(), None);
        // Again, and then Play without a count. The first note is heard at once.
        playback.band.count_in(0, bar_start(1));
        playback.band.update(&song, &Sounds::default()).unwrap();
        block(&mut playback, 256);
        playback.band.play_from(0);
        playback.band.update(&song, &Sounds::default()).unwrap();
        assert_eq!(playback.band.count_left(), None);
        assert!(left(&mut playback, 256)[0] > 0.45);
    }

    /// A place in ticks. A step is a sixteenth.
    fn step(step: i64) -> i64 {
        step * TICKS_PER_SIXTEENTH
    }

    /// The bass repeats a clip of one bar for four bars. The melody comes in at bar 3, for two
    /// bars, and its clip starts in the middle of its content.
    fn arranged(bpm: f64, repeat: Option<Range<i64>>) -> (Song, TrackId, TrackId) {
        let mut song = empty(bpm);
        let bass = first(&song);
        let melody = add_track(&mut song);
        let times = ClipTimes {
            length: bar_start(4),
            loop_length: bar_start(1),
            ..ClipTimes::new(0, bar_start(1))
        };
        let change = Command::ChangeClip(clip(&song, bass), bass, times);
        song.apply(change).unwrap();
        let times = ClipTimes {
            offset: step(8),
            loop_length: bar_start(3),
            ..ClipTimes::new(bar_start(2), bar_start(2))
        };
        let change = Command::ChangeClip(clip(&song, melody), melody, times);
        song.apply(change).unwrap();
        for (pitch, start, length) in [(36, 0, 6), (38, 8, 2), (40, 14, 8)] {
            add_note(&mut song, bass, pitch, start, length);
        }
        // The first is under way where the clip starts, and the last where it ends.
        for (pitch, start, length) in [(70, 4, 10), (72, 14, 4), (74, 20, 1), (76, 38, 8)] {
            add_note(&mut song, melody, pitch, start, length);
        }
        set_loop(&mut song, repeat);
        (song, bass, melody)
    }

    fn set_loop(song: &mut Song, repeat: Option<Range<i64>>) {
        let range = match repeat {
            Some(repeat) => LoopRange {
                start: repeat.start,
                length: repeat.end - repeat.start,
                on: true,
            },
            None => LoopRange {
                on: false,
                ..song.loop_range()
            },
        };
        song.apply(Command::SetLoop(range)).unwrap();
    }

    #[test]
    fn tracks_with_different_clips_start_loop_and_stop_together() {
        // From the middle of bar 3, round bars 2 and 3 twice more, and on to the end.
        let (from, repeat) = (step(37), bar_start(1)..bar_start(3));
        // For each track, the pitch of each note and where it starts, in steps since Play.
        // Bar 3 starts at step 32, and jumps back at 48, which is after 11 steps.
        let bass = |bar: i64| [(36, bar), (38, bar + 8), (40, bar + 14)];
        let mut low = vec![(38, 3), (40, 9)];
        // A sixteenth of the first note is left, so it is heard.
        low.insert(0, (36, 0));
        let mut high = vec![(70, 0), (72, 1), (74, 7)];
        for turn in [11, 43] {
            low.extend(bass(turn).into_iter().chain(bass(turn + 16)));
            high.extend([(70, turn + 16), (72, turn + 22), (74, turn + 28)]);
        }
        // The loop is turned off in the last turn, so then comes bar 4.
        low.extend(bass(75));
        high.push((76, 75 + 14));
        let end = 75 + 16;
        for rate in [44_100, 48_000] {
            for frames in [1, 64, 256, 1_000] {
                let (mut song, bass, melody) = arranged(173.0, Some(repeat.clone()));
                let (mut playback, logs) = recording_at(rate, frames);
                playback.band.play_from(from);
                assert!(playback.band.update(&song, &Sounds::default()).unwrap());
                let spt = song.tempo().samples_per_tick(rate.into());
                let sample = |steps: i64| (step(steps) as f64 * spt).round() as usize;
                while logs.lock().unwrap()[&bass].lock().unwrap().samples < sample(60) {
                    block(&mut playback, frames);
                }
                assert!(!playback.band.has_ended());
                set_loop(&mut song, None);
                assert!(playback.band.update(&song, &Sounds::default()).unwrap());
                while !playback.band.has_ended() {
                    assert!(playback.band.position().is_some());
                    block(&mut playback, frames);
                }
                assert_eq!(playback.band.position(), None);
                let logs = logs.lock().unwrap();
                for (id, expected) in [(bass, &low), (melody, &high)] {
                    let log = logs[&id].lock().unwrap();
                    let mut expected: Vec<_> = (expected.iter())
                        .map(|(pitch, at)| (sample(*at), *pitch))
                        .collect();
                    expected.sort_unstable();
                    let mut starts = log.starts.clone();
                    starts.sort_unstable();
                    assert_eq!(starts, expected, "{rate} Hz in blocks of {frames}");
                    assert!(log.down.is_empty());
                    assert_eq!(log.stopped, Some(sample(end)));
                }
            }
        }
    }

    #[test]
    fn an_open_ended_song_plays_past_its_end_and_then_stops_at_a_bar_line() {
        let (mut song, ..) = arranged(120.0, None);
        let mut range = song.loop_range();
        range.on = false;
        song.apply(Command::SetLoop(range)).unwrap();
        let end = bar_start(bar_at(song.end() - 1) + 1);
        let (mut playback, _) = recording(256);
        playback.band.set_metronome(true);
        playback.band.set_open_ended(true);
        playback.band.play_from(end - step(1));
        settle(&mut playback, &song);
        block(&mut playback, 256);
        let mut blocks = 0;
        // Two bars at 120 beats a minute are four seconds.
        while playback
            .band
            .position()
            .is_some_and(|at| at < end + bar_start(2))
        {
            block(&mut playback, 256);
            blocks += 1;
            assert!(blocks < 2_000, "it never got there");
        }
        assert!(!playback.band.has_ended());
        let at = playback.band.position().unwrap();
        playback.band.set_open_ended(false);
        settle(&mut playback, &song);
        let line = bar_start(bar_at(at) + 1);
        let mut last = at;
        while let Some(now) = playback.band.position() {
            block(&mut playback, 256);
            settle(&mut playback, &song);
            last = now;
        }
        assert!(playback.band.has_ended());
        assert!(last < line && line - last < step(1), "{last} {line}");
    }

    #[test]
    fn playing_can_move_to_another_place() {
        let (song, bass, melody) = arranged(120.0, None);
        let (mut playback, logs) = recording(256);
        assert_eq!(playback.band.position(), None);
        playback.band.play_from(0);
        settle(&mut playback, &song);
        block(&mut playback, 256);
        assert!(playback.band.position().unwrap() < step(1));
        playback.band.play_from(step(36));
        settle(&mut playback, &song);
        block(&mut playback, 256);
        let at = playback.band.position().unwrap() - step(36);
        assert!((1..step(1)).contains(&at), "{at}");
        let logs = logs.lock().unwrap();
        // What was under way goes on from there. Two sixteenths are left of the first.
        assert_eq!(logs[&bass].lock().unwrap().starts, [(0, 36), (256, 36)]);
        assert_eq!(logs[&melody].lock().unwrap().starts, [(256, 70)]);
        drop(logs);
        // Before the start, and after the end.
        playback.band.play_from(-5);
        settle(&mut playback, &song);
        block(&mut playback, 256);
        assert!(playback.band.position().unwrap() < step(1));
        playback.band.play_from(bar_start(9));
        assert!(!playback.band.has_ended());
        settle(&mut playback, &song);
        block(&mut playback, 256);
        assert!(playback.band.has_ended());
        // Nothing starts again by itself.
        let mut longer = song.clone();
        let times = ClipTimes::new(bar_start(20), bar_start(1));
        let add = Command::AddClip(bass, longer.new_clip_id(), Box::new(Clip::new(times)));
        longer.apply(add).unwrap();
        settle(&mut playback, &longer);
        block(&mut playback, 256);
        assert!(playback.band.has_ended() && playback.band.position().is_none());
        playback.band.stop();
        settle(&mut playback, &song);
        block(&mut playback, 256);
        assert_eq!(playback.band.position(), None);
    }

    /// A track that is added while the song plays leaves out what is under way, but whoever
    /// presses Play hears it.
    #[test]
    fn a_new_track_joins_where_the_song_is() {
        let (mut song, bass, melody) = arranged(120.0, Some(bar_start(1)..bar_start(3)));
        let remove = song.apply(Command::RemoveTrack(melody)).unwrap();
        let (mut playback, logs) = recording(256);
        playback.band.play_from(bar_start(2));
        settle(&mut playback, &song);
        // One step lasts 6,000 samples, and the loop 192,000. This is after a whole one.
        for _ in 0..196_608 / 256 {
            block(&mut playback, 256);
        }
        song.apply(remove).unwrap();
        settle(&mut playback, &song);
        for _ in 0..40 {
            block(&mut playback, 256);
        }
        // The first note began at step 32, before the new track joined, and is left out. The next
        // are at steps 38 and 44.
        for _ in 0..200 {
            block(&mut playback, 256);
        }
        let logs = logs.lock().unwrap();
        let [bass, melody] = [bass, melody].map(|id| logs[&id].lock().unwrap());
        let joined = bass.samples - melody.samples;
        assert_eq!(joined, 196_608);
        let starts: Vec<_> = (melody.starts.iter())
            .map(|(at, pitch)| (at + joined, *pitch))
            .collect();
        // Play was at step 32, and one loop is 32 steps.
        assert_eq!(starts, [(38 * 6_000, 72)]);
        assert_eq!(bass.places.last(), melody.places.last());
    }

    #[test]
    fn the_metronome_clicks_from_any_place_and_through_any_loop() {
        // From the last quarter of bar 1, round bar 3 and half of bar 4.
        let (from, repeat) = (step(13), bar_start(2)..step(56));
        let (song, ..) = arranged(133.0, Some(repeat));
        let mut playback = playback(RATE, 256, |_, _| Box::new(fq_devices::synth::Synth::new()));
        playback.band.set_metronome(true);
        let mut silent = song.clone();
        let ids: Vec<_> = song.tracks().map(|(id, _)| id).collect();
        for id in ids {
            change(&mut silent, id, |info| info.muted = true);
        }
        playback.band.play_from(from);
        assert!(playback.band.update(&silent, &Sounds::default()).unwrap());
        let beat = song.tempo().samples_per_tick(RATE.into()) * TICKS_PER_QUARTER as f64;
        let mut ears = Ears::default();
        while (ears.heard as f64) < 30.0 * beat {
            ears.hear(&mut playback, 256);
        }
        // The next beat is three quarters of a beat away. The loop is a whole number of beats.
        let expected: Vec<_> = (0..30).map(|i| (f64::from(i) + 0.75) * beat).collect();
        let expected: Vec<_> = expected
            .into_iter()
            .filter(|at| *at < ears.heard as f64)
            .collect();
        assert_near(&ears.clicks, &expected);
    }

    #[test]
    fn a_song_is_whole_bars_and_never_empty() {
        let part = |clip_end: Option<i64>, repeat| {
            let mut song = Song::default();
            let track = first(&song);
            let id = clip(&song, track);
            match clip_end {
                Some(end) => song.apply(Command::ChangeClip(id, track, ClipTimes::new(0, end))),
                None => song.apply(Command::RemoveClip(id)),
            }
            .unwrap();
            set_loop(&mut song, repeat);
            Part::of(&song)
        };
        let bar = bar_start(1);
        for (clip_end, repeat, end) in [
            (None, None, bar),
            (Some(step(1)), None, bar),
            (Some(bar), None, bar),
            (Some(bar + 1), None, 2 * bar),
            (Some(2 * bar), Some(0..step(5)), 2 * bar),
            (Some(2 * bar), Some(step(5)..step(49)), step(49)),
        ] {
            let expected = Part {
                end,
                repeat: repeat.clone(),
            };
            assert_eq!(part(clip_end, repeat), expected);
        }
    }

    fn real(_: TrackId, track: &Track) -> Box<dyn Device> {
        fq_devices::create(track.kind()).unwrap()
    }

    const KINDS: [&str; 2] = [Track::SYNTH, fq_devices::drum_kit::ID];

    /// A song whose first track has this instrument. Every such track has the same id.
    fn song_with(kind: &str) -> Song {
        let empty = Song::default();
        let track = new_track(&empty);
        let mut song = Song::with_track(first(&empty), track.with_kind(kind)).unwrap();
        for (pitch, step) in [(36, 0), (45, 12), (46, 20), (38, 24)] {
            let track = first(&song);
            add_note(&mut song, track, pitch, step, 2);
        }
        song
    }

    #[test]
    fn a_sound_on_no_track_can_be_tried() {
        let song = song_with(Track::SYNTH);
        let mut playback = playback(RATE, 256, real);
        settle(&mut playback, &song);
        let heard = |playback: &mut Playback| {
            let sound: Vec<_> = (0..20).flat_map(|_| block(playback, 256)).collect();
            sound.iter().any(|sample| sample.abs() > 0.01)
        };
        assert!(!heard(&mut playback));
        let other = |kind: &str| new_track(&song).with_kind(kind);
        for playing in [false, true] {
            if playing {
                playback.band.play_from(bar_start(1));
            }
            for kind in [KINDS[1], KINDS[0], KINDS[0]] {
                let pitch = if kind == Track::SYNTH { 60 } else { 36 };
                playback
                    .band
                    .audition(song.new_track_id(), other(kind), pitch, 100);
                settle(&mut playback, &song);
                assert!(heard(&mut playback), "{kind}, playing: {playing}");
            }
        }
        // It is no track of the song, and the track keeps its instrument.
        assert!(playback.band.fault().is_none());
        let kinds = |audition| {
            let members = playback.band.members.iter();
            let members = members.filter(|member| member.audition == audition);
            members
                .map(|member| member.kind.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(kinds(false), [Track::SYNTH]);
        assert_eq!(kinds(true), [Track::SYNTH]);
    }

    /// Two notes with a rest between them, one step each.
    const PHRASE: Phrase = {
        const NOTE: PhraseNote = PhraseNote {
            pitch: 60,
            velocity: 100,
            start: 0,
            length: 1,
        };
        Phrase::new(&[NOTE, PhraseNote { start: 2, ..NOTE }], 4)
    };

    fn place(playback: &Playback) -> Option<(usize, bool)> {
        let place = playback.band.phrase_place()?;
        Some((place.next, place.ended))
    }

    #[test]
    fn a_phrase_plays_on_a_track_or_on_none_at_the_tempo_of_the_song() {
        let mut song = song_with(Track::SYNTH);
        song.apply(Command::SetTempo(Tempo::new(120.0).unwrap()))
            .unwrap();
        let track = first(&song);
        let before = song.clone();
        let step = RATE as usize / 8;
        for on_track in [true, false] {
            let mut playback = playback(RATE, 256, real);
            let early = playback.band.play_phrase(track, PHRASE, 0);
            assert!(early.is_err(), "there is no song yet");
            settle(&mut playback, &song);
            assert_eq!(place(&playback), None);
            if on_track {
                playback.band.play_phrase(track, PHRASE, 0).unwrap();
            } else {
                let sound = new_track(&song).with_kind(Track::SYNTH);
                let id = song.new_track_id();
                playback.band.audition_phrase(id, sound, PHRASE, 0);
                assert_eq!(place(&playback), Some((0, false)), "it is on its way");
                playback.band.update(&song, &Sounds::default()).unwrap();
            }
            block(&mut playback, 256);
            assert_eq!(place(&playback), Some((1, false)));
            for _ in 0..(2 * step - 512) / 256 {
                block(&mut playback, 256);
            }
            assert_eq!(place(&playback), Some((1, false)));
            for _ in 0..4 {
                block(&mut playback, 256);
            }
            assert_eq!(place(&playback), Some((2, false)));
            // At half the tempo, the last two steps take twice as long.
            let mut slow = song.clone();
            slow.apply(Command::SetTempo(Tempo::new(60.0).unwrap()))
                .unwrap();
            let _ = playback.band.update(&slow, &Sounds::default());
            for _ in 0..3 * step / 256 {
                block(&mut playback, 256);
            }
            assert_eq!(place(&playback), Some((2, false)));
            for _ in 0..step / 256 + 8 {
                block(&mut playback, 256);
            }
            assert_eq!(place(&playback), Some((2, true)));
        }
        assert_eq!(song, before);
    }

    #[test]
    fn a_phrase_stops_even_if_its_player_is_busy_and_another_takes_its_place() {
        let song = song_with(Track::SYNTH);
        let track = first(&song);
        let mut playback = playback(RATE, 256, real);
        settle(&mut playback, &song);
        playback.band.play_phrase(track, PHRASE, 0).unwrap();
        block(&mut playback, 256);
        while playback.band.preview(track, 60, 1).is_ok() {}
        playback.band.stop_phrase();
        for _ in 0..200 {
            let _ = playback.band.update(&song, &Sounds::default());
            block(&mut playback, 256);
        }
        assert_eq!(place(&playback), Some((1, false)), "it went no further");
        // One that never got to play leaves nothing behind.
        let sound = new_track(&song).with_kind(Track::SYNTH);
        let id = song.new_track_id();
        playback.band.audition_phrase(id, sound.clone(), PHRASE, 1);
        playback.band.stop_phrase();
        assert_eq!(place(&playback), None);
        // On no track, and then on the track.
        playback.band.audition_phrase(id, sound, PHRASE, 0);
        settle(&mut playback, &song);
        block(&mut playback, 256);
        assert_eq!(place(&playback), Some((1, false)));
        playback.band.play_phrase(track, PHRASE, 0).unwrap();
        for _ in 0..200 {
            block(&mut playback, 256);
        }
        assert_eq!(place(&playback), Some((2, true)));
        let tried = playback.band.members.iter().find(|member| member.audition);
        let tried = tried.unwrap().player.phrase_place().unwrap();
        assert_eq!(
            (tried.next, tried.ended),
            (1, false),
            "the first one stopped"
        );
    }

    #[test]
    fn a_phrase_goes_with_its_player() {
        let song = song_with(Track::SYNTH);
        let mut playback = playback(RATE, 256, real);
        settle(&mut playback, &song);
        let track = first(&song);
        playback.band.play_phrase(track, PHRASE, 0).unwrap();
        block(&mut playback, 256);
        assert!(place(&playback).is_some());
        settle(&mut playback, &song_with(KINDS[1]));
        assert_eq!(place(&playback), None);
    }

    #[test]
    fn a_tried_sound_has_its_own_settings_and_leaves_the_metronome_alone() {
        let song = Song::default();
        let mut playback = playback(RATE, 256, real);
        playback.band.set_metronome(true);
        let cutoff = fq_devices::controls::CUTOFF.0;
        let mut sound = fq_model::Sound::default();
        sound.set_control(ControlId(cutoff), Some(900.0)).unwrap();
        let dark = new_track(&song).with_kind(Track::SYNTH).with_sound(sound);
        playback.band.audition(song.new_track_id(), dark, 60, 100);
        settle(&mut playback, &song);
        let tried = playback.band.members.iter().find(|member| member.audition);
        let mut controls = tried.unwrap().controls.iter();
        let changed = controls.find(|(control, _)| control.id.0 == cutoff);
        assert_eq!(changed.unwrap().1, 900.0);
        // The track, the metronome and the one that is tried.
        assert_eq!(playback.band.members.len(), 3);
        playback.band.set_metronome(false);
        settle(&mut playback, &song);
        assert_eq!(playback.band.members.len(), 2);
    }

    #[test]
    fn another_song_brings_its_own_instrument() {
        for [old, new] in [KINDS, [KINDS[1], KINDS[0]]] {
            let (old, new) = (song_with(old), song_with(new));
            for playing in [true, false] {
                let [mut both, mut only] = [(); 2].map(|()| playback(RATE, 256, real));
                for playback in [&mut both, &mut only] {
                    if playing {
                        playback.band.play_from(0);
                    }
                }
                settle(&mut both, &old);
                settle(&mut only, &new);
                if !playing {
                    // Something is still ringing when the other song opens.
                    both.band.preview(first(&old), 45, 100).unwrap();
                }
                for _ in 0..20 {
                    block(&mut both, 256);
                    block(&mut only, 256);
                }
                // The old one fades before it is gone. Then nothing is left of it.
                let mut blocks = 0;
                while !both.band.update(&new, &Sounds::default()).unwrap() {
                    assert_eq!(both.band.members.len(), 2);
                    block(&mut both, 256);
                    block(&mut only, 256);
                    both.band.collect_garbage();
                    blocks += 1;
                    assert!(blocks < 100, "it fades soon");
                }
                assert!(blocks > 1, "it is not cut off");
                assert_eq!(both.band.members.len(), 1);
                if !playing {
                    for playback in [&mut both, &mut only] {
                        playback.band.play_from(0);
                        settle(playback, &new);
                    }
                }
                // The next note is at step 12. Until then, what the reference began with
                // rings on.
                let skipped = 12 * 6_000 / 256 - 30;
                for _ in 0..if playing { skipped } else { 0 } {
                    block(&mut both, 256);
                    block(&mut only, 256);
                }
                let mut peak = 0.0_f32;
                for i in 0..2_000 {
                    let sound = block(&mut both, 256);
                    assert!(
                        sound == block(&mut only, 256),
                        "block {i}, playing: {playing}"
                    );
                    peak = sound.iter().fold(peak, |peak, s| peak.max(s.abs()));
                }
                assert!(peak > 0.05);
            }
        }
    }

    #[test]
    fn notes_controls_and_previews_reach_the_new_instrument() {
        let [synth, kit] = KINDS.map(song_with);
        let track = first(&kit);
        let mut playback = playback(RATE, 256, real);
        settle(&mut playback, &synth);
        block(&mut playback, 256);
        let mut quiet = kit.clone();
        set(&mut quiet, track, 10, -20.0);
        assert!(!playback.band.update(&quiet, &Sounds::default()).unwrap());
        assert_eq!(playback.band.members.len(), 2);
        // The new one has 42 controls, of which this is the first.
        let staying = |band: &Band| {
            let mut members = band.members.iter().filter(|member| !member.leaving);
            let member = members.next().unwrap();
            assert!(members.next().is_none());
            (member.controls.len(), member.controls[0].1)
        };
        assert_eq!(staying(&playback.band), (42, -20.0));
        playback.band.preview(track, 38, 100).unwrap();
        let start = LiveNote {
            key: LiveKey(1),
            time_nanos: 0,
            action: LiveAction::Start {
                pitch: 38,
                velocity: 100,
            },
        };
        playback.band.play_live(track, start).unwrap();
        settle(&mut playback, &quiet);
        // It is a snare, and not a synth, that rings on.
        let mut sound = Vec::new();
        for _ in 0..20 {
            sound.extend(block(&mut playback, 256));
        }
        assert!(sound.iter().any(|s| s.abs() > 0.01));
        let end = LiveNote {
            action: LiveAction::End,
            ..start
        };
        playback.band.play_live(track, end).unwrap();
        block(&mut playback, 256);
        let news: Vec<_> = std::iter::from_fn(|| playback.band.next_played()).collect();
        assert_eq!(news.len(), 2, "{news:?}");
        assert!(news.iter().all(|(id, _)| *id == track));
        // Going back before the first has gone takes it up again.
        assert!(!playback.band.update(&synth, &Sounds::default()).unwrap());
        assert!(!playback.band.update(&quiet, &Sounds::default()).unwrap());
        assert_eq!(playback.band.members.len(), 2);
        settle(&mut playback, &quiet);
        assert_eq!(staying(&playback.band), (42, -20.0));
        assert_eq!(playback.band.members.len(), 1);
    }

    #[test]
    fn a_track_given_another_instrument_plays_it_without_a_click() {
        let mut song = song_with(Track::SYNTH);
        let track = first(&song);
        // One long note, which sounds when the instrument changes.
        add_note(&mut song, track, 57, 1, 24);
        let mut playback = playback(RATE, 256, real);
        playback.band.play_from(0);
        settle(&mut playback, &song);
        for _ in 0..40 {
            block(&mut playback, 256);
        }
        let steepest = |sound: &[f32]| {
            let steps = sound.windows(2).map(|pair| (pair[1] - pair[0]).abs());
            steps.fold(0.0_f32, f32::max)
        };
        let mut sound = Vec::new();
        for _ in 0..20 {
            sound.extend(block(&mut playback, 256));
        }
        let before = steepest(&sound);
        assert!(before > 0.0);

        let kit = fq_model::Instrument {
            kind: fq_devices::drum_kit::ID.into(),
            sound: Default::default(),
            zone: None,
            recorded: None,
        };
        let new = song.new_device_id();
        song.apply(Command::SetInstrument(track, new, Box::new(kit)))
            .unwrap();
        let mut sound = vec![*sound.last().unwrap()];
        let mut blocks = 0;
        while !playback.band.update(&song, &Sounds::default()).unwrap() {
            sound.extend(block(&mut playback, 256));
            playback.band.collect_garbage();
            blocks += 1;
            assert!(blocks < 100, "it fades soon");
        }
        assert!(blocks > 1, "it is not cut off");
        assert!(steepest(&sound) <= before, "{} {before}", steepest(&sound));
        assert_eq!(playback.band.members.len(), 1);

        // Its controls and notes are the new one's.
        set(&mut song, track, 10, -20.0);
        settle(&mut playback, &song);
        let controls = &playback.band.members[0].controls;
        assert_eq!((controls.len(), controls[0].1), (42, -20.0));
        playback.band.preview(track, 38, 100).unwrap();
        let heard: Vec<_> = (0..20).flat_map(|_| block(&mut playback, 256)).collect();
        assert!(heard.iter().any(|sample| sample.abs() > 0.01));
    }

    /// Plays like a [`Recorder`], until it is told to panic.
    struct Fragile(Recorder, Arc<AtomicBool>);

    impl Device for Fragile {
        fn descriptor(&self) -> Arc<DeviceDescriptor> {
            self.0.descriptor()
        }

        fn prepare(&mut self, _: &ProcessConfig) {}

        fn process(&mut self, context: ProcessContext<'_>) {
            assert!(!self.1.load(Ordering::Relaxed), "a deliberate fault");
            self.0.process(context);
        }

        fn reset(&mut self) {}

        fn latency_samples(&self) -> u32 {
            0
        }

        fn tail(&self) -> Tail {
            Tail::Infinite
        }
    }

    /// As [`recording`], but this track breaks once the flag is set. New instruments break
    /// too, for as long as it is.
    fn fragile(bad: TrackId) -> (Playback, Logs, Arc<AtomicBool>) {
        let (logs, broken) = (Logs::default(), Arc::<AtomicBool>::default());
        let (new, flag) = (Arc::clone(&logs), Arc::clone(&broken));
        let playback = playback(RATE, 256, move |id, _| {
            let log = Arc::<Mutex<Log>>::default();
            new.lock().unwrap().insert(id, Arc::clone(&log));
            let recorder = Recorder(log);
            if id == bad {
                Box::new(Fragile(recorder, Arc::clone(&flag))) as Box<dyn Device>
            } else {
                Box::new(recorder)
            }
        });
        (playback, logs, broken)
    }

    /// What the app does regularly.
    fn follow(playback: &mut Playback, song: &Song) {
        for _ in 0..30 {
            playback.band.remove_failed();
            playback.band.update(song, &Sounds::default()).unwrap();
            block(playback, 256);
            playback.band.collect_garbage();
        }
    }

    fn is_playing(logs: &Logs, track: TrackId) -> bool {
        let log = Arc::clone(&logs.lock().unwrap()[&track]);
        let log = log.lock().unwrap();
        log.places.last().unwrap().is_some()
    }

    /// Plays one level all the time, on the left only.
    struct Level(f32);

    impl Device for Level {
        fn descriptor(&self) -> Arc<DeviceDescriptor> {
            Steady(0).descriptor()
        }

        fn prepare(&mut self, _: &ProcessConfig) {}

        fn process(&mut self, context: ProcessContext<'_>) {
            context.output.left.fill(-self.0);
            context.output.right.fill(0.0);
        }

        fn reset(&mut self) {}

        fn latency_samples(&self) -> u32 {
            0
        }

        fn tail(&self) -> Tail {
            Tail::Infinite
        }
    }

    /// The left side of one block.
    fn left_block(playback: &mut Playback) -> [f32; 256] {
        let (mut left, mut right) = ([0.0; 256], [0.0; 256]);
        playback.engine.render(&mut left, &mut right);
        left
    }

    /// Plays for a third of a second, and returns the left. That is longer than any glide, and
    /// than a removed track takes to go.
    fn hear(playback: &mut Playback, song: &Song) -> Vec<f32> {
        let blocks = (0..60).map(|_| {
            playback.band.update(song, &Sounds::default()).unwrap();
            playback.band.collect_garbage();
            left_block(playback)
        });
        blocks.collect::<Vec<_>>().concat()
    }

    #[test]
    fn each_track_and_the_final_sound_have_their_own_level() {
        let (mut song, first, second) = two_tracks();
        let mut playback = playback(RATE, 256, |_, _| Box::new(Level(0.7)));
        let left = |left| Peak { left, right: 0.0 };
        assert_eq!(playback.band.take_peak(first), left(0.0));
        let heard = hear(&mut playback, &song);
        assert_eq!(playback.band.take_peak(first), left(0.7));
        assert_eq!(playback.band.take_peak(second), left(0.7));
        // The safety net hides that this is too loud.
        assert!(heard.iter().all(|sample| sample.abs() < 1.0));
        assert_eq!(playback.band.take_main_peak(), left(1.4));
        assert_eq!(playback.band.take_main_peak(), left(0.0));
        assert_eq!(playback.band.take_peak(first), left(0.0));

        // Half as loud. The first reading still has the end of the old volume.
        let half = 20.0 * 0.5_f32.log10();
        change(&mut song, first, |info| info.volume_db = half);
        hear(&mut playback, &song);
        playback.band.take_peak(first);
        hear(&mut playback, &song);
        assert!((playback.band.take_peak(first).left - 0.35).abs() < 1e-5);
        playback.band.take_main_peak();
        song.apply(Command::SetMainVolume(half)).unwrap();
        hear(&mut playback, &song);
        playback.band.take_main_peak();
        hear(&mut playback, &song);
        assert!((playback.band.take_main_peak().left - 0.525).abs() < 1e-5);

        // The glide to silence lasts 10 ms, and then there is nothing.
        change(&mut song, second, |info| info.muted = true);
        hear(&mut playback, &song);
        assert!(playback.band.take_peak(second).left > 0.6);
        hear(&mut playback, &song);
        assert_eq!(playback.band.take_peak(second), left(0.0));

        // A track that is gone has no level, even one that nobody took.
        song.apply(Command::RemoveTrack(first)).unwrap();
        hear(&mut playback, &song);
        assert_eq!(playback.band.take_peak(first), left(0.0));
    }

    #[test]
    fn a_track_that_changes_its_instrument_shows_the_louder_one() {
        let mut song = song_with("a");
        let track = first(&song);
        let make = |_, track: &Track| {
            let level = if track.kind() == "a" { 0.7 } else { 0.2 };
            Box::new(Level(level)) as Box<dyn Device>
        };
        let mut playback = playback(RATE, 256, make);
        hear(&mut playback, &song);
        playback.band.take_peak(track);
        song = song_with("b");
        playback.band.update(&song, &Sounds::default()).unwrap();
        left_block(&mut playback);
        assert!(playback.band.take_peak(track).left > 0.6);
        hear(&mut playback, &song);
        playback.band.take_peak(track);
        hear(&mut playback, &song);
        assert_eq!(playback.band.take_peak(track).left, 0.2);
        // The tracks of another song are not these, though they may have the same ids.
        playback.band.start_another_song();
        song = song_with("a");
        left_block(&mut playback);
        playback.band.update(&song, &Sounds::default()).unwrap();
        assert_eq!(playback.band.take_peak(track).left, 0.0);
    }

    #[test]
    fn a_known_tone_reads_within_half_a_decibel_after_each_device() {
        let (mut song, bass, _) = two_tracks();
        let effect = song.new_device_id();
        // It turns the sound down by 6 dB.
        let utility = Box::new(Effect::new(fq_devices::utility::ID));
        let add = Command::AddEffect(Chain::Track(bass), effect, 0, utility);
        song.apply(add).unwrap();
        let level = ControlId(fq_devices::utility::LEVEL.0);
        song.apply(Command::SetControl(effect, level, Some(-6.0)))
            .unwrap();
        let make = |_, _: &Track| Box::new(Level(0.5)) as Box<dyn Device>;
        let mut playback = playback(RATE, 256, make);
        playback.band.watch_levels(Some(bass));
        hear(&mut playback, &song);
        // Past the fades at the start.
        playback.band.take_device_peak(None);
        playback.band.take_device_peak(Some(effect));
        hear(&mut playback, &song);
        let db = |level: f32| 20.0 * level.log10();
        let before = playback.band.take_device_peak(None);
        let after = playback.band.take_device_peak(Some(effect));
        // The instrument here only plays on the left.
        assert!((db(before.left) - db(0.5)).abs() < 0.5, "{before:?}");
        assert!((db(after.left) - (db(0.5) - 6.0)).abs() < 0.5, "{after:?}");
        assert_eq!((before.right, after.right), (0.0, 0.0));

        // Switched off, it still shows the sound that goes past.
        song.apply(Command::SwitchEffect(effect, false)).unwrap();
        hear(&mut playback, &song);
        playback.band.take_device_peak(Some(effect));
        hear(&mut playback, &song);
        assert_eq!(playback.band.take_device_peak(Some(effect)).left, 0.5);

        // Nothing is measured once nobody watches.
        playback.band.watch_levels(None);
        hear(&mut playback, &song);
        assert_eq!(playback.band.take_device_peak(None), Peak::default());
        assert_eq!(
            playback.band.take_device_peak(Some(effect)),
            Peak::default()
        );
    }

    /// Every built-in effect that can leave the sound as it is, set so that it does.
    #[test]
    fn the_change_of_an_effect_at_rest_is_silent() {
        use fq_devices::{compressor, crush, drive, echo, equaliser, reverb, tone, utility};

        for (kind, control, value) in [
            (utility::ID, utility::LEVEL, 0.0),
            (tone::ID, tone::LOW, 0.0),
            (equaliser::ID, equaliser::LISTEN, 0.0),
            (compressor::ID, compressor::BLEND, 0.0),
            (crush::ID, crush::MIX, 0.0),
            (echo::ID, echo::AMOUNT, 0.0),
            (reverb::ID, reverb::AMOUNT, 0.0),
            // This one is late.
            (drive::ID, drive::MIX, 0.0),
        ] {
            let (mut song, bass, melody) = two_tracks();
            song.apply(Command::RemoveTrack(melody)).unwrap();
            let effect = add_effect(&mut song, bass, kind);
            let set = |song: &mut Song, control: fq_engine::device::ParameterId, value| {
                let control = ControlId(control.0);
                song.apply(Command::SetControl(effect, control, Some(value)))
                    .unwrap();
            };
            set(&mut song, control, value);
            let mut playback = playback(RATE, 256, synth);
            playback.band.play_from(0);
            let heard = peak(&hear(&mut playback, &song));
            assert!(heard > 0.01, "{kind}: {heard}");
            playback.band.hear_change(Some(effect));
            // Past the fades at the start.
            hear(&mut playback, &song);
            let change = peak(&hear(&mut playback, &song));
            // −120 dB.
            assert!(change < 1e-6, "{kind}: {change}");
        }
    }

    #[test]
    fn only_what_one_effect_changes_is_heard_on_its_track() {
        use fq_devices::utility;

        let (mut song, bass, melody) = two_tracks();
        let effect = add_effect(&mut song, bass, utility::ID);
        let level = ControlId(utility::LEVEL.0);
        song.apply(Command::SetControl(effect, level, Some(-6.0)))
            .unwrap();
        let make = |_, _: &Track| Box::new(Level(0.25)) as Box<dyn Device>;
        let mut playback = playback(RATE, 256, make);
        let mut heard = |song: &Song, of| {
            playback.band.hear_change(of);
            hear(&mut playback, song);
            let sound = hear(&mut playback, song);
            assert!(sound.iter().all(|sample| *sample == sound[0]));
            sound[0].abs()
        };
        let near = |a: f32, b: f32| assert!((a - b).abs() < 1e-6, "{a} and {b}");
        let quieter = 0.25 * 10.0_f32.powf(-6.0 / 20.0);
        // The other track always plays.
        near(heard(&song, None), 0.25 + quieter);
        near(heard(&song, Some(effect)), 0.25 + 0.25 - quieter);
        // It follows the dial.
        song.apply(Command::SetControl(effect, level, Some(-60.0)))
            .unwrap();
        near(heard(&song, Some(effect)), 0.25 + 0.25);
        // Everything is heard while the effect is off.
        song.apply(Command::SwitchEffect(effect, false)).unwrap();
        near(heard(&song, Some(effect)), 0.5);
        song.apply(Command::SwitchEffect(effect, true)).unwrap();
        near(heard(&song, None), 0.25);
        // One that is in no song does nothing.
        near(heard(&song, Some(song.new_device_id())), 0.25);
        // Other tracks stay as they are.
        change(&mut song, melody, |info| info.muted = true);
        near(heard(&song, Some(effect)), 0.25);
    }

    #[test]
    fn a_compressor_on_a_track_says_what_it_did() {
        use fq_devices::compressor;

        let (mut song, bass, melody) = two_tracks();
        let mut add = |chain, kind: &str| {
            let id = song.new_device_id();
            let effect = Box::new(Effect::new(kind));
            song.apply(Command::AddEffect(chain, id, usize::MAX, effect))
                .unwrap();
            id
        };
        let effect = add(Chain::Track(bass), compressor::ID);
        let other = add(Chain::Track(melody), compressor::ID);
        let silent = add(Chain::Track(bass), fq_devices::utility::ID);
        let make = |_, _: &Track| Box::new(Level(0.5)) as Box<dyn Device>;
        let mut playback = playback(RATE, 256, make);
        let mut take = |song: &Song, watched| {
            playback.band.watch_levels(watched);
            // Past the fades at the start.
            hear(&mut playback, song);
            playback.band.take_device_reading(effect);
            let frames = hear(&mut playback, song).len();
            let others = [other, silent].map(|id| playback.band.take_device_reading(id));
            assert_eq!(others, [None, None]);
            (playback.band.take_device_reading(effect), frames)
        };
        assert_eq!(take(&song, None).0, None);

        let (reading, frames) = take(&song, Some(bass));
        let reading = reading.unwrap();
        let down = compressor::turned_down(20.0 * 0.5_f32.log10(), -20.0, 3.0);
        assert_eq!(reading.level, 0.5);
        assert!((reading.down_db - down).abs() < 0.01, "{reading:?}, {down}");
        // The instrument here only plays on the left.
        assert_eq!(reading.energy_in, 0.25 * frames as f64);
        let quieter = 10.0 * (reading.energy_in / reading.energy_out).log10();
        assert!(
            (quieter - f64::from(down)).abs() < 0.01,
            "{quieter}, {down}"
        );

        // Switched off, it does nothing. Another track's effects are not watched.
        song.apply(Command::SwitchEffect(effect, false)).unwrap();
        assert_eq!(take(&song, Some(bass)).0, Some(Reading::default()));
    }

    #[test]
    fn a_picture_gets_the_sound_of_its_own_device() {
        let (mut song, bass, melody) = two_tracks();
        let effect = song.new_device_id();
        let filter = Box::new(Effect::new(fq_devices::filter::ID));
        song.apply(Command::AddEffect(Chain::Track(bass), effect, 0, filter))
            .unwrap();
        let other = song.new_device_id();
        let utility = Box::new(Effect::new(fq_devices::utility::ID));
        song.apply(Command::AddEffect(Chain::Track(bass), other, 1, utility))
            .unwrap();
        let mut playback = playback(RATE, 256, real);
        playback.band.watch_levels(Some(bass));
        playback.band.play_from(0);
        hear(&mut playback, &song);
        let after = |scope: &Scope| {
            let (mut before, mut after) = ([0.0; 64], [0.0; 64]);
            scope.read(&mut before, &mut after);
            after
        };
        let instrument = playback.band.scope(None).unwrap();
        let filter = playback.band.scope(Some(effect)).unwrap();
        assert!(playback.band.scope(Some(other)).is_none(), "it has none");
        // Only what someone watches is sent.
        filter.watch(true);
        hear(&mut playback, &song);
        assert_eq!(after(&instrument), [0.0; 64]);
        assert!(after(&filter).iter().any(|sample| *sample != 0.0));
        instrument.watch(true);
        hear(&mut playback, &song);
        assert!(after(&instrument).iter().any(|sample| *sample != 0.0));

        // Only the watched track has any.
        playback.band.watch_levels(Some(melody));
        assert!(playback.band.scope(Some(effect)).is_none());
        let instrument = playback.band.scope(None).unwrap();
        assert!(!instrument.is_watched(), "it is another synth");
        playback.band.watch_levels(None);
        assert!(playback.band.scope(None).is_none());
    }

    #[test]
    fn a_swell_acts_before_the_effects_of_its_track() {
        let loudest_after_swell = |has_echo: bool| {
            let mut song = Song::default();
            let (track, _) = song.tracks().next().unwrap();
            let (clip, _) = song.first_clip(track).unwrap();
            let note = Note {
                pitch: 60,
                start: 0,
                length: 32 * TICKS_PER_SIXTEENTH,
                velocity: 100,
            };
            let add = Command::AddNote(clip, song.new_note_id(), note);
            song.apply(add).unwrap();
            // Silent from the second sixteenth, while the note goes on.
            let down = 2 * TICKS_PER_SIXTEENTH;
            let set = Command::SetMoves(
                clip,
                fq_model::MoveKind::Swell,
                down..32 * TICKS_PER_SIXTEENTH,
                vec![(down, 0)],
            );
            song.apply(set).unwrap();
            if has_echo {
                let echo = Box::new(Effect::new(fq_devices::echo::ID));
                let id = song.new_device_id();
                let add = Command::AddEffect(Chain::Track(track), id, 0, echo);
                song.apply(add).unwrap();
            }
            let synth = |_, _: &_| Box::new(fq_devices::synth::Synth::new()) as _;
            let rate = 48_000;
            let (left, _) =
                render_offline(&song, &Sounds::default(), 0, synth, rate, 256, 48_000).unwrap();
            // A sixteenth is 6,000 samples, and it takes 20 ms to get there.
            let part = &left[13_000..];
            part.iter().fold(0.0_f32, |most, x| most.max(x.abs()))
        };
        assert_eq!(loudest_after_swell(false), 0.0);
        // What was heard before still echoes.
        assert!(loudest_after_swell(true) > 0.01);
    }

    #[test]
    fn watching_levels_never_changes_the_sound() {
        let (mut song, bass, _) = two_tracks();
        let effect = song.new_device_id();
        let echo = Box::new(Effect::new(fq_devices::echo::ID));
        let add = Command::AddEffect(Chain::Track(bass), effect, 0, echo);
        song.apply(add).unwrap();
        let play = |watch: Option<TrackId>| {
            let Playback {
                mut engine,
                mut band,
                clock: _clock,
            } = playback(RATE, 256, synth);
            band.watch_levels(watch);
            band.play_from(0);
            assert_eq!(band.update(&song, &Sounds::default()), Ok(true));
            let (mut left, mut right) = (vec![0.0; 25_600], vec![0.0; 25_600]);
            for (left, right) in left.chunks_mut(256).zip(right.chunks_mut(256)) {
                engine.render(left, right);
                band.take_device_peak(None);
                band.take_device_peak(Some(effect));
            }
            (left, right)
        };
        let unwatched = play(None);
        assert!(unwatched.0.iter().any(|sample| *sample != 0.0));
        assert!(play(Some(bass)) == unwatched);
    }

    #[test]
    fn reading_the_levels_never_changes_the_sound() {
        let (song, bass, melody) = two_tracks();
        let play = |read: bool| {
            let Playback {
                mut engine,
                mut band,
                clock: _clock,
            } = playback(RATE, 256, synth);
            band.play_from(0);
            assert_eq!(band.update(&song, &Sounds::default()), Ok(true));
            let (mut left, mut right) = (vec![0.0; 25_600], vec![0.0; 25_600]);
            for (left, right) in left.chunks_mut(256).zip(right.chunks_mut(256)) {
                engine.render(left, right);
                if read {
                    band.take_peak(bass);
                    band.take_peak(melody);
                    band.take_main_peak();
                }
            }
            (left, right)
        };
        let unread = play(false);
        assert!(unread.0.iter().any(|sample| *sample != 0.0));
        assert!(play(true) == unread);
    }

    #[test]
    fn a_failed_track_does_not_hold_up_the_others() {
        let (mut song, bad, good) = two_tracks();
        let (mut playback, logs, broken) = fragile(bad);
        follow(&mut playback, &song);
        assert_eq!(playback.band.fault(), None);
        assert!(!playback.band.remove_failed());
        broken.store(true, Ordering::Relaxed);
        block(&mut playback, 256);
        assert_eq!(playback.band.fault(), Some(Fault::Track(bad)));
        assert!(playback.band.remove_failed());
        assert!(!playback.band.remove_failed(), "it is not new any more");
        assert_eq!(playback.band.fault(), Some(Fault::Track(bad)));
        assert!(playback.band.has_failed(bad) && !playback.band.has_failed(good));
        // More of everything than fits in a queue.
        for press in 0..100 {
            let playing = press % 2 == 0;
            if playing {
                playback.band.play_from(0);
            } else {
                playback.band.stop();
            }
            change(&mut song, bad, |info| info.volume_db -= 0.1);
            assert_eq!(
                playback.band.update(&song, &Sounds::default()),
                Ok(true),
                "press {press}"
            );
            assert!(playback.band.preview(bad, 60, 100).is_err());
            block(&mut playback, 256);
            playback.band.collect_garbage();
            assert_eq!(is_playing(&logs, good), playing, "press {press}");
        }
        assert_eq!(playback.band.members.len(), 1);
    }

    #[test]
    fn a_failed_track_comes_back_when_its_removal_is_undone() {
        let (mut song, bad, _) = two_tracks();
        let (mut playback, logs, broken) = fragile(bad);
        playback.band.play_from(0);
        follow(&mut playback, &song);
        broken.store(true, Ordering::Relaxed);
        follow(&mut playback, &song);
        broken.store(false, Ordering::Relaxed);
        // It does not come back by itself.
        follow(&mut playback, &song);
        assert!(playback.band.has_failed(bad));
        let undo = song.apply(Command::RemoveTrack(bad)).unwrap();
        assert_eq!(
            playback.band.update(&song, &Sounds::default()),
            Ok(true),
            "it needs no time to fade"
        );
        assert_eq!(playback.band.fault(), None);
        song.apply(undo).unwrap();
        follow(&mut playback, &song);
        assert_eq!(playback.band.fault(), None);
        assert!(is_playing(&logs, bad));
        // If it is still broken, that is found again.
        broken.store(true, Ordering::Relaxed);
        follow(&mut playback, &song);
        assert_eq!(playback.band.fault(), Some(Fault::Track(bad)));
    }

    /// Stands in for a part of the engine with a fault.
    struct BrokenNode;

    impl Node for BrokenNode {
        fn process(&mut self, _: &[Stereo<'_>], _: StereoMut<'_>) {
            panic!("a deliberate fault");
        }
    }

    #[test]
    fn a_track_whose_channel_failed_can_be_removed() {
        // It may be removed before or after anyone notices.
        for noticed in [false, true] {
            let (mut song, bad, _) = two_tracks();
            let mut playback = playback(RATE, 256, synth);
            playback.band.find_members(&song);
            playback.band.member(bad).unwrap().nodes[1].1 = Box::new(BrokenNode);
            playback.band.update(&song, &Sounds::default()).unwrap();
            block(&mut playback, 256);
            assert_eq!(playback.band.fault(), Some(Fault::Track(bad)));
            if noticed {
                follow(&mut playback, &song);
                assert_eq!(playback.band.members.len(), 1);
            }
            song.apply(Command::RemoveTrack(bad)).unwrap();
            follow(&mut playback, &song);
            assert_eq!(playback.band.update(&song, &Sounds::default()), Ok(true));
            assert_eq!(playback.band.members.len(), 1);
            assert_eq!(playback.band.fault(), None);
        }
    }

    #[test]
    fn a_track_whose_effect_failed_is_named_and_holds_nobody_up() {
        let (mut song, bad, good) = two_tracks();
        let id = song.new_device_id();
        let effect = Box::new(Effect::new("fragile"));
        song.apply(Command::AddEffect(Chain::Track(bad), id, 0, effect))
            .unwrap();
        // Someone may remove the track, or only the effect.
        for whole in [true, false] {
            let mut song = song.clone();
            let broken = Arc::<AtomicBool>::default();
            let flag = Arc::clone(&broken);
            let make_effect = move |_: &str| {
                let recorder = Recorder(Arc::default());
                Some(Box::new(Fragile(recorder, Arc::clone(&flag))) as Box<dyn Device>)
            };
            let mut playback = playback_with(RATE, 256, synth, Box::new(make_effect));
            playback.band.play_from(0);
            follow(&mut playback, &song);
            assert_eq!(playback.band.fault(), None);
            assert_eq!(playback.band.sent_nodes.len(), 9);
            broken.store(true, Ordering::Relaxed);
            block(&mut playback, 256);
            assert_eq!(playback.band.fault(), Some(Fault::Track(bad)));
            follow(&mut playback, &song);
            assert_eq!(playback.band.fault(), Some(Fault::Track(bad)));
            assert!(playback.band.has_failed(bad) && !playback.band.has_failed(good));
            // Its player, channel and wait leave with it.
            assert_eq!(playback.band.sent_nodes.len(), 5);
            for press in 0..100 {
                if press % 2 == 0 {
                    playback.band.play_from(0);
                } else {
                    playback.band.stop();
                }
                assert_eq!(
                    playback.band.update(&song, &Sounds::default()),
                    Ok(true),
                    "press {press}"
                );
                block(&mut playback, 256);
                playback.band.collect_garbage();
            }
            let (remove, left) = if whole {
                (Command::RemoveTrack(bad), None)
            } else {
                // Only a new engine brings the track back, as for its instrument.
                (Command::RemoveEffect(id), Some(Fault::Track(bad)))
            };
            song.apply(remove).unwrap();
            follow(&mut playback, &song);
            assert_eq!(playback.band.update(&song, &Sounds::default()), Ok(true));
            assert_eq!(playback.band.fault(), left);
        }
    }

    /// A sound whose every sample differs, so that a shift or a gap shows.
    fn ramp(frames: usize) -> SoundData {
        let side: Vec<f32> = (0..frames).map(|i| (i % 997) as f32 / 2_000.0).collect();
        fq_devices::sampler::prepare(RATE, side, None).unwrap()
    }

    /// Straight to the main output, whatever the song does.
    fn now(sound: SoundData) -> FilePlay {
        FilePlay {
            sound,
            start: FileStart::Now,
            through: None,
            tune: 0.0,
        }
    }

    /// What comes out while the band is followed as the app does it.
    fn listen(playback: &mut Playback, song: &Song, frames: usize) -> Vec<f32> {
        let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
        for (left, right) in left.chunks_mut(256).zip(right.chunks_mut(256)) {
            playback.band.remove_failed();
            playback.band.update(song, &Sounds::default()).unwrap();
            playback.engine.render(left, right);
            playback.band.collect_garbage();
        }
        left
    }

    fn steepest(sound: &[f32]) -> f32 {
        sound
            .windows(2)
            .fold(0.0, |most, pair| most.max((pair[1] - pair[0]).abs()))
    }

    #[test]
    fn a_file_comes_out_sample_for_sample_until_it_ends() {
        let song = Song::default();
        let mut playback = playback(RATE, 256, synth);
        playback.band.set_file_volume(0.0);
        playback.band.play_file(now(ramp(3_000)));
        let heard = listen(&mut playback, &song, 4_096);
        let whole = &ramp(3_000).levels()[0].left.to_vec();
        assert_eq!(&heard[..3_000], &whole[..]);
        assert!(
            heard[3_000..].iter().all(|sample| *sample == 0.0),
            "it does not repeat"
        );
    }

    #[test]
    fn a_tuned_file_is_heard_higher_and_for_less_long() {
        let song = Song::default();
        let mut playback = playback(RATE, 256, synth);
        playback.band.set_file_volume(0.0);
        playback.band.play_file(FilePlay {
            tune: 12.0,
            ..now(ramp(24_000))
        });
        let heard = listen(&mut playback, &song, 24_576);
        assert!(heard[6_000] > 0.0, "it plays");
        // An octave up is twice as fast.
        assert!(heard[13_000..].iter().all(|sample| *sample == 0.0));
    }

    #[test]
    fn a_file_is_heard_beside_the_song_and_changes_nothing_in_it() {
        let (song, ..) = two_tracks();
        let start = |playback: &mut Playback| playback.band.play_from(0);
        let mut alone = playback(RATE, 256, synth);
        start(&mut alone);
        let alone = listen(&mut alone, &song, 24_576);
        let mut both = playback(RATE, 256, synth);
        start(&mut both);
        both.band.set_file_volume(0.0);
        let mut heard = listen(&mut both, &song, 8_192);
        both.band.play_file(now(ramp(4_096)));
        heard.extend(listen(&mut both, &song, 16_384));
        let whole = ramp(4_096).levels()[0].left.to_vec();
        for (i, sample) in heard.iter().enumerate() {
            let file = i.checked_sub(8_192).and_then(|i| whole.get(i));
            let expected = alone[i] + file.copied().unwrap_or(0.0);
            assert!((sample - expected).abs() < 1e-6, "sample {i}");
        }
    }

    #[test]
    fn replacing_and_stopping_a_file_do_not_click() {
        let song = Song::default();
        let mut playback = playback(RATE, 256, synth);
        let level =
            |level: f32| fq_devices::sampler::prepare(RATE, vec![level; 48_000], None).unwrap();
        playback.band.set_file_volume(0.0);
        playback.band.play_file(now(level(0.0)));
        listen(&mut playback, &song, 512);
        playback.band.play_file(now(level(0.5)));
        // It starts at once, as the file itself does.
        assert_eq!(listen(&mut playback, &song, 2_048)[0], 0.5);
        playback.band.play_file(now(level(0.0)));
        let replaced = listen(&mut playback, &song, 2_048);
        assert!(replaced[0] > 0.4 && replaced[2_047] == 0.0);
        assert!(steepest(&replaced) < 0.01);
        playback.band.play_file(now(level(0.5)));
        listen(&mut playback, &song, 2_048);
        playback.band.stop_file();
        let stopped = listen(&mut playback, &song, 2_048);
        assert!(stopped[0] > 0.4 && stopped[2_047] == 0.0);
        assert!(steepest(&stopped) < 0.01);
    }

    #[test]
    fn a_stopped_file_leaves_nothing_in_the_engine() {
        let song = Song::default();
        let mut playback = playback(RATE, 256, synth);
        for _ in 0..200 {
            playback.band.play_file(now(ramp(64)));
        }
        listen(&mut playback, &song, 512);
        playback.band.stop_file();
        listen(&mut playback, &song, 16_384);
        assert!(playback.band.files.is_empty());
        assert_eq!(playback.band.sent_nodes.len(), 5, "only the track");
    }

    #[test]
    fn the_volume_of_a_file_is_its_own() {
        let song = Song::default();
        let mut playback = playback(RATE, 256, synth);
        playback.band.set_file_volume(-20.0);
        playback.band.play_file(now(ramp(2_048)));
        let heard = listen(&mut playback, &song, 2_048);
        assert!((heard[500] - 0.025).abs() < 1e-5);
        playback.band.set_file_volume(-60.0);
        playback.band.play_file(now(ramp(2_048)));
        listen(&mut playback, &song, 2_048);
        assert!(
            listen(&mut playback, &song, 512)
                .iter()
                .all(|sample| *sample == 0.0)
        );
    }

    #[test]
    fn a_file_goes_on_when_the_song_starts_and_stops() {
        let song = Song::default();
        let mut playback = playback(RATE, 256, synth);
        playback.band.set_file_volume(0.0);
        playback.band.play_file(now(ramp(24_000)));
        let whole = ramp(24_000).levels()[0].left.to_vec();
        let mut heard = listen(&mut playback, &song, 1_024);
        playback.band.play_from(0);
        heard.extend(listen(&mut playback, &song, 1_024));
        playback.band.stop();
        heard.extend(listen(&mut playback, &song, 1_024));
        assert_eq!(heard, whole[..3_072]);
        assert_eq!(
            playback.band.next_played().map(|(track, _)| track),
            Some(first(&song))
        );
    }

    #[test]
    fn a_fault_in_a_file_stops_it_and_leaves_the_song() {
        let song = Song::default();
        let mut playback = playback(RATE, 256, synth);
        playback.band.play_file(now(ramp(2_048)));
        playback.band.files[0].nodes[0].1 = Box::new(BrokenNode);
        listen(&mut playback, &song, 1_024);
        assert_eq!(playback.band.fault(), None);
        assert!(playback.band.take_file_fault());
        assert!(!playback.band.take_file_fault());
        playback.band.play_file(now(ramp(2_048)));
        assert!(
            listen(&mut playback, &song, 1_024)
                .iter()
                .any(|sample| *sample != 0.0)
        );
    }

    /// As [`now`], in time with the song.
    fn in_time(sound: SoundData, repeats: Option<FileLoop>) -> FilePlay {
        FilePlay {
            start: FileStart::InTime {
                asked: None,
                repeats,
            },
            ..now(sound)
        }
    }

    /// The first sample that differs, if any does.
    fn differs(left: &[f32], right: &[f32]) -> Option<usize> {
        left.iter()
            .zip(right)
            .position(|(l, r)| (l - r).abs() > 1e-6)
    }

    fn tempo(song: &mut Song, bpm: f64) {
        let tempo = Tempo::new(bpm).unwrap();
        song.apply(Command::SetTempo(tempo)).unwrap();
    }

    fn turn_loop_off(song: &mut Song) {
        let range = LoopRange {
            on: false,
            ..song.loop_range()
        };
        song.apply(Command::SetLoop(range)).unwrap();
    }

    fn add_effect(song: &mut Song, track: TrackId, kind: &str) -> DeviceId {
        let id = song.new_device_id();
        let effect = Effect::new(kind);
        song.apply(Command::AddEffect(
            Chain::Track(track),
            id,
            0,
            Box::new(effect),
        ))
        .unwrap();
        id
    }

    #[test]
    fn a_file_in_time_starts_on_the_first_sample_of_a_bar() {
        // A bar is 96,000 samples.
        let mut song = Song::default();
        tempo(&mut song, 120.0);
        for through in [false, true] {
            let mut playback = playback(RATE, 256, synth);
            playback.band.set_file_volume(0.0);
            playback.band.play_from(0);
            assert_eq!(peak(&listen(&mut playback, &song, 1_024)), 0.0);
            playback.band.play_file(FilePlay {
                through: through.then_some(first(&song)),
                ..in_time(ramp(3_000), None)
            });
            assert!(playback.band.has_file() && !playback.band.file_started());
            let heard = listen(&mut playback, &song, 100_096);
            assert!(playback.band.file_started());
            let whole = ramp(3_000).levels()[0].left.to_vec();
            let start = 96_000 - 1_024;
            assert_eq!(peak(&heard[..start]), 0.0);
            assert_eq!(heard[start..start + 3_000], whole[..], "through: {through}");
            assert_eq!(peak(&heard[start + 3_000..]), 0.0);
        }
    }

    #[test]
    fn a_loop_repeats_at_the_tempo_of_the_song_with_no_click_and_no_gap_filled() {
        let mut song = Song::default();
        tempo(&mut song, 120.0);
        // Two bars at 60 a minute last 8 seconds. This one is 20 ms too long, or too short.
        let level = |frames| {
            let side = vec![0.5; frames];
            fq_devices::sampler::prepare(RATE, side, None).unwrap()
        };
        let repeats = Some(FileLoop {
            tempo: Tempo::new(60.0).unwrap(),
            beats: 8,
        });
        let long = 8 * 48_000 + 960;
        let short = 8 * 48_000 - 960;
        for (frames, playing) in [(long, true), (short, true), (long, false), (short, false)] {
            let mut playback = playback(RATE, 256, synth);
            playback.band.set_file_volume(0.0);
            if playing {
                playback.band.play_from(0);
            }
            playback.band.play_file(in_time(level(frames), repeats));
            let heard = listen(&mut playback, &song, 400_128);
            // Four seconds at twice the speed.
            for start in [0, 192_000, 384_000] {
                assert!(heard[start + 480] > 0.49, "{start}");
                if start > 0 && frames == short {
                    assert_eq!(peak(&heard[start - 300..start]), 0.0);
                }
                if start > 0 && frames == long {
                    // The old one fades under the new one.
                    assert!(heard[start - 300] > 0.49 && heard[start + 100] > 0.6);
                }
            }
            playback.band.stop_file();
            let stopped = listen(&mut playback, &song, 2_048);
            assert!(steepest(&stopped) < 0.01 && stopped[2_047] == 0.0);
        }
    }

    #[test]
    fn a_loop_ends_when_the_song_does_and_other_files_play_on() {
        let song = Song::default();
        let repeats = Some(FileLoop {
            tempo: Tempo::new(120.0).unwrap(),
            beats: 4,
        });
        for repeats in [None, repeats] {
            let mut playback = playback(RATE, 256, synth);
            playback.band.play_from(0);
            playback.band.play_file(in_time(ramp(96_000), repeats));
            assert!(peak(&listen(&mut playback, &song, 4_096)) > 0.1);
            playback.band.stop();
            listen(&mut playback, &song, 1_024);
            let after = peak(&listen(&mut playback, &song, 4_096));
            assert_eq!(after > 0.0, repeats.is_none());
        }
    }

    #[test]
    fn a_file_through_a_track_has_its_effects_and_the_track_sounds_the_same() {
        let (mut song, bass, melody) = two_tracks();
        for kind in [None, Some("freequency.echo")] {
            if let Some(kind) = kind {
                add_effect(&mut song, bass, kind);
            }
            let hear = |file: bool, track: bool| {
                let mut song = song.clone();
                if !track {
                    let mut playback = playback(RATE, 256, silent);
                    return with_file(&mut playback, &mut song, bass, file);
                }
                with_file(&mut playback(RATE, 256, synth), &mut song, bass, file)
            };
            let (alone, both, file) = (hear(false, true), hear(true, true), hear(true, false));
            let mut most = 0.0_f32;
            for (i, both) in both.iter().enumerate() {
                assert!((both - alone[i] - file[i]).abs() < 1e-5, "sample {i}");
                most = most.max(file[i].abs());
            }
            assert!(most > 0.1);
            // The file lasts 4,096 samples, and the echo goes on.
            let tail = peak(&file[4_096 + 4_096 + 2_048..]);
            assert_eq!(tail > 0.001, kind.is_some());
        }
        assert!(song.track(melody).is_some());
    }

    /// Plays a file through this track after 4,096 samples, and stops it once it is over.
    fn with_file(playback: &mut Playback, song: &mut Song, track: TrackId, file: bool) -> Vec<f32> {
        playback.band.set_file_volume(0.0);
        playback.band.play_from(0);
        let mut heard = listen(playback, song, 4_096);
        if file {
            playback.band.play_file(FilePlay {
                through: Some(track),
                ..now(ramp(4_096))
            });
        }
        heard.extend(listen(playback, song, 6_144));
        playback.band.stop_file();
        heard.extend(listen(playback, song, 49_152));
        heard
    }

    fn silent(_: TrackId, _: &Track) -> Box<dyn Device> {
        Box::new(fq_devices::silent::Silent::new())
    }

    fn peak(sound: &[f32]) -> f32 {
        sound
            .iter()
            .fold(0.0, |most, sample| most.max(sample.abs()))
    }

    #[test]
    fn mute_solo_and_volume_of_the_track_count_for_a_file_through_it() {
        let (mut song, bass, melody) = two_tracks();
        change(&mut song, bass, |info| info.volume_db = -20.0);
        let mut playback = playback(RATE, 256, silent);
        playback.band.set_file_volume(0.0);
        let level = fq_devices::sampler::prepare(RATE, vec![0.5; 480_000], None).unwrap();
        playback.band.play_file(FilePlay {
            through: Some(bass),
            ..now(level)
        });
        let mut heard = |song: &Song, solo: &[TrackId]| {
            playback.band.set_solo(solo.iter().copied().collect());
            listen(&mut playback, song, 2_048);
            peak(&listen(&mut playback, song, 512))
        };
        assert!((heard(&song, &[]) - 0.05).abs() < 1e-5);
        assert_eq!(heard(&song, &[melody]), 0.0);
        assert!(heard(&song, &[bass]) > 0.04);
        change(&mut song, bass, |info| info.muted = true);
        assert_eq!(heard(&song, &[]), 0.0);
        assert!(heard(&song, &[bass]) > 0.04);
    }

    #[test]
    fn a_file_stops_with_its_track() {
        let (mut song, bass, melody) = two_tracks();
        let mut playback = playback(RATE, 256, silent);
        let level = fq_devices::sampler::prepare(RATE, vec![0.5; 480_000], None).unwrap();
        playback.band.play_file(FilePlay {
            through: Some(bass),
            ..now(level)
        });
        listen(&mut playback, &song, 2_048);
        song.apply(Command::RemoveTrack(bass)).unwrap();
        let heard = listen(&mut playback, &song, 2_048);
        assert!(heard[0] > 0.4 && steepest(&heard) < 0.01 && heard[2_047] == 0.0);
        assert!(!playback.band.has_file());
        listen(&mut playback, &song, 32_768);
        assert_eq!(playback.band.sent_nodes.len(), 5);
        assert!(song.track(melody).is_some());
        // One that is asked for on a track that is gone is not heard.
        playback.band.play_file(FilePlay {
            through: Some(bass),
            ..now(ramp(1_000))
        });
        assert_eq!(peak(&listen(&mut playback, &song, 2_048)), 0.0);
        assert!(!playback.band.has_file() && playback.band.files.is_empty());
    }

    #[test]
    fn moving_a_file_between_tracks_and_the_main_output_changes_nothing_in_its_sound() {
        let (song, bass, melody) = two_tracks();
        let mut playback = playback(RATE, 256, silent);
        playback.band.set_file_volume(0.0);
        playback.band.play_from(0);
        let level = fq_devices::sampler::prepare(RATE, vec![0.5; 480_000], None).unwrap();
        playback.band.play_file(now(level));
        listen(&mut playback, &song, 1_024);
        for to in [Some(bass), Some(melody), None, Some(bass), None] {
            playback.band.set_file_track(to);
            let heard = listen(&mut playback, &song, 8_192);
            let wrong = heard.iter().position(|sample| (sample - 0.5).abs() > 1e-3);
            assert_eq!(wrong, None, "{to:?}");
        }
        // Before the last move is over, it may be a little quieter, but it never jumps.
        for to in [
            Some(bass),
            Some(melody),
            None,
            Some(melody),
            Some(bass),
            None,
        ] {
            playback.band.set_file_track(to);
            let heard = listen(&mut playback, &song, 256);
            assert!(steepest(&heard) < 0.01 && heard.iter().all(|sample| *sample > 0.25));
        }
        listen(&mut playback, &song, 8_192);
        // Two tracks, and the file with one way out.
        assert_eq!(playback.band.sent_nodes.len(), 2 + 6 + 3);
    }

    #[test]
    fn a_file_stays_as_loud_while_its_move_waits_for_room_in_the_engine() {
        let (mut song, bass, melody) = two_tracks();
        let mut playback = playback(RATE, 256, silent);
        playback.band.set_file_volume(0.0);
        let level = fq_devices::sampler::prepare(RATE, vec![0.5; 480_000], None).unwrap();
        playback.band.play_file(now(level));
        listen(&mut playback, &song, 1_024);
        // Each change needs a new plan, until there is no room for more.
        let sounds = Sounds::default();
        while !playback.band.plan_unsent {
            let track = Track::new(song.new_track_info(), song.new_device_id());
            let add = Command::AddTrack(song.new_track_id(), 2, Box::new(track));
            song.apply(add).unwrap();
            playback.band.update(&song, &sounds).unwrap();
        }
        for to in [Some(bass), Some(melody), None] {
            playback.band.set_file_track(to);
            playback.band.update(&song, &sounds).unwrap();
        }
        playback.band.set_file_track(Some(bass));
        playback.band.update(&song, &sounds).unwrap();
        let (mut left, mut right) = (vec![0.0; 256], vec![0.0; 256]);
        for _ in 0..8 {
            playback.engine.render(&mut left, &mut right);
            assert!(left.iter().all(|sample| (sample - 0.5).abs() < 1e-3));
        }
        let heard = listen(&mut playback, &song, 8_192);
        assert!(heard.iter().all(|sample| (sample - 0.5).abs() < 1e-3));
    }

    #[test]
    fn a_file_keeps_its_time_while_its_move_waits_for_room_in_the_engine() {
        let (mut song, bass, melody) = two_tracks();
        let hear = |song: &mut Song, moves: bool| {
            let mut playback = playback(RATE, 256, move |id, _| -> Box<dyn Device> {
                if id == bass {
                    Box::new(Late(1_000))
                } else {
                    Box::new(fq_devices::silent::Silent::new())
                }
            });
            playback.band.set_file_volume(0.0);
            playback.band.play_file(FilePlay {
                through: Some(bass),
                ..now(ramp(200_000))
            });
            listen(&mut playback, song, 1_024);
            while !playback.band.plan_unsent {
                let track = Track::new(song.new_track_info(), song.new_device_id());
                let add = Command::AddTrack(song.new_track_id(), 2, Box::new(track));
                song.apply(add).unwrap();
                playback.band.update(song, &Sounds::default()).unwrap();
            }
            if moves {
                playback.band.set_file_track(Some(melody));
                playback.band.update(song, &Sounds::default()).unwrap();
            }
            let (mut left, mut right) = (vec![0.0; 2_048], vec![0.0; 2_048]);
            for (left, right) in left.chunks_mut(256).zip(right.chunks_mut(256)) {
                playback.engine.render(left, right);
            }
            left
        };
        let mut other = song.clone();
        let stays = hear(&mut other, false);
        assert!(stays.iter().any(|sample| *sample > 0.1), "it is heard");
        assert_eq!(differs(&hear(&mut song, true), &stays), None);
    }

    #[test]
    fn turning_it_on_and_off_leaves_the_sound_of_the_track_as_it_was() {
        let (mut song, bass, _) = two_tracks();
        add_effect(&mut song, bass, "freequency.echo");
        let hear = |moves: bool| {
            let mut playback = playback(RATE, 256, synth);
            playback.band.set_file_volume(-60.0);
            playback.band.play_from(0);
            playback.band.play_file(now(ramp(200_000)));
            let mut heard = Vec::new();
            for turn in 0..16 {
                if moves {
                    let on = turn % 2 == 0;
                    playback.band.set_file_track(on.then_some(bass));
                }
                heard.extend(listen(&mut playback, &song, 5_120));
            }
            heard
        };
        assert_eq!(differs(&hear(true), &hear(false)), None);
    }

    #[test]
    fn a_file_in_time_waits_for_an_instrument_or_effect_that_is_late() {
        let mut song = Song::default();
        turn_loop_off(&mut song);
        let track = first(&song);
        let slow = song.new_track_id();
        let other = Track::new(song.new_track_info(), song.new_device_id());
        song.apply(Command::AddTrack(slow, 1, Box::new(other)))
            .unwrap();
        for through in [None, Some(slow), Some(track)] {
            for start in [in_time(ramp(3_000), None), now(ramp(3_000))] {
                let is_in_time = start.start != FileStart::Now;
                let mut playback = playback(RATE, 256, move |id, _| -> Box<dyn Device> {
                    if id == slow {
                        Box::new(Late(1_000))
                    } else {
                        Box::new(fq_devices::silent::Silent::new())
                    }
                });
                playback.band.set_file_volume(0.0);
                playback.band.play_from(0);
                playback.band.play_file(FilePlay { through, ..start });
                let heard = listen(&mut playback, &song, 6_144);
                let whole = ramp(3_000).levels()[0].left.to_vec();
                let late = if is_in_time || through.is_some() {
                    1_000
                } else {
                    0
                };
                assert_eq!(heard[late..late + 3_000], whole[..], "{through:?}");
            }
        }
    }

    /// Silent, and says that it is late.
    struct Late(u32);

    impl Device for Late {
        fn descriptor(&self) -> Arc<DeviceDescriptor> {
            fq_devices::silent::Silent::new().descriptor()
        }

        fn prepare(&mut self, _: &ProcessConfig) {}

        fn process(&mut self, context: ProcessContext<'_>) {
            context.output.left.fill(0.0);
            context.output.right.fill(0.0);
        }

        fn reset(&mut self) {}

        fn latency_samples(&self) -> u32 {
            self.0
        }

        fn tail(&self) -> Tail {
            Tail::Samples(0)
        }
    }

    #[test]
    fn the_click_is_heard_again_after_a_fault() {
        let song = Song::default();
        let mut playback = playback(RATE, 256, synth);
        // Half a second has at least one beat.
        let clicks = |playback: &mut Playback| {
            let (mut left, mut right) = (vec![0.0; 24_576], vec![0.0; 24_576]);
            for (left, right) in left.chunks_mut(256).zip(right.chunks_mut(256)) {
                playback.band.remove_failed();
                playback.band.update(&song, &Sounds::default()).unwrap();
                playback.engine.render(left, right);
                playback.band.collect_garbage();
            }
            left.iter().any(|sample| *sample > 0.2)
        };
        playback.band.set_metronome(true);
        playback.band.play_from(0);
        assert!(clicks(&mut playback));
        playback.band.set_metronome(false);
        clicks(&mut playback);
        // The next one has a fault.
        playback.band.set_metronome(true);
        playback.band.find_members(&song);
        playback.band.members[0].nodes[0].1 = Box::new(BrokenNode);
        assert!(!clicks(&mut playback));
        assert_eq!(playback.band.fault(), Some(Fault::Metronome));
        // Off and on at once is enough, even if the engine heard of neither yet.
        playback.band.set_metronome(false);
        playback.band.set_metronome(true);
        assert!(clicks(&mut playback));
        assert_eq!(playback.band.fault(), None);
    }

    #[test]
    fn a_fault_in_the_metronome_or_a_shared_part_is_named() {
        let (song, ..) = two_tracks();
        let mut one = playback(RATE, 256, synth);
        one.band.set_metronome(true);
        one.band.find_members(&song);
        one.band.members[0].nodes[0].1 = Box::new(BrokenNode);
        follow(&mut one, &song);
        assert_eq!(one.band.fault(), Some(Fault::Metronome));
        assert_eq!(one.band.members.len(), 2);
        // Turning it off and on makes a new one.
        for on in [false, true] {
            one.band.set_metronome(on);
            follow(&mut one, &song);
            assert_eq!(one.band.fault(), None);
        }
        assert_eq!(one.band.members.len(), 3);

        for shared in [0, 1] {
            let mut all = playback(RATE, 256, synth);
            all.band.fixed[shared].1 = Box::new(BrokenNode);
            all.band.update(&song, &Sounds::default()).unwrap();
            block(&mut all, 256);
            assert_eq!(all.band.fault(), Some(Fault::Everything));
        }
    }

    #[test]
    fn another_song_has_none_of_the_old_faults() {
        let (song, bad, good) = two_tracks();
        for noticed in [false, true] {
            let (mut playback, logs, broken) = fragile(bad);
            playback.band.play_from(0);
            follow(&mut playback, &song);
            broken.store(true, Ordering::Relaxed);
            block(&mut playback, 256);
            if noticed {
                follow(&mut playback, &song);
                assert!(playback.band.has_failed(bad));
            }
            broken.store(false, Ordering::Relaxed);
            // Its tracks have the same ids and instruments.
            playback.band.start_another_song();
            assert_eq!(playback.band.fault(), None, "noticed: {noticed}");
            follow(&mut playback, &song);
            assert_eq!(playback.band.fault(), None, "noticed: {noticed}");
            assert_eq!(playback.band.members.len(), 2);
            assert!(is_playing(&logs, bad) && is_playing(&logs, good));
        }
        // The metronome belongs to no song, so its fault stays.
        let mut playback = playback(RATE, 256, synth);
        playback.band.set_metronome(true);
        playback.band.find_members(&song);
        playback.band.members[0].nodes[0].1 = Box::new(BrokenNode);
        follow(&mut playback, &song);
        playback.band.start_another_song();
        follow(&mut playback, &song);
        assert_eq!(playback.band.fault(), Some(Fault::Metronome));
    }

    /// A held chord of a bar on the first track, and the same bar with the steps written out.
    fn chord_and_steps() -> (Song, Song) {
        let mut plain = Song::default();
        let tempo = Tempo::new(173.0).unwrap();
        plain.apply(Command::SetTempo(tempo)).unwrap();
        let range = LoopRange {
            start: 0,
            length: bar_start(1),
            on: true,
        };
        plain.apply(Command::SetLoop(range)).unwrap();
        let track = first(&plain);
        let (mut chord, mut steps) = (plain.clone(), plain);
        for pitch in [60, 64, 67] {
            add_note(&mut chord, track, pitch, 0, 16);
        }
        for (step, pitch) in [60, 64, 67].into_iter().cycle().take(16).enumerate() {
            add_note(&mut steps, track, pitch, step as i64, 1);
        }
        add_effect(&mut chord, track, arpeggiator::ID);
        (chord, steps)
    }

    fn log_of(logs: &Logs, track: TrackId) -> Arc<Mutex<Log>> {
        Arc::clone(&logs.lock().unwrap()[&track])
    }

    #[test]
    fn an_arpeggio_starts_on_the_same_samples_as_notes_on_the_grid() {
        let (chord, steps) = chord_and_steps();
        let starts = |song: &Song, size: usize| {
            let (mut playback, logs) = recording(1_024);
            playback.band.play_from(0);
            playback.band.update(song, &Sounds::default()).unwrap();
            // Three times round the loop.
            let mut left = 200_000;
            while left > 0 {
                let frames = size.min(left);
                block(&mut playback, frames);
                left -= frames;
            }
            let log = log_of(&logs, first(song));
            let log = log.lock().unwrap();
            log.starts.clone()
        };
        let expected = starts(&steps, 256);
        assert!(expected.len() > 40, "{}", expected.len());
        for size in [1, 37, 256, 1_024] {
            assert_eq!(starts(&chord, size), expected, "blocks of {size}");
        }
    }

    #[test]
    fn a_song_with_an_arpeggio_exports_the_same_each_time_and_ends() {
        let (mut song, _) = chord_and_steps();
        let track = first(&song);
        let effect = song.track(track).unwrap().effects().next().unwrap().0;
        let synth = |_, _: &Track| Box::new(fq_devices::synth::Synth::new()) as Box<dyn Device>;
        let export = |song: &Song| {
            let sounds = Sounds::default();
            crate::render_to_end(song, &sounds, synth, RATE, &mut |_| true)
                .unwrap()
                .unwrap()
        };
        let once = export(&song);
        assert!(export(&song) == once);
        // Keep going does not hold the end up.
        let keep = ControlId(arpeggiator::KEEP_GOING.0);
        song.apply(Command::SetControl(effect, keep, Some(1.0)))
            .unwrap();
        let kept = export(&song);
        assert!(kept.0.len() < once.0.len() + RATE as usize / 2);
        song.apply(Command::SwitchEffect(effect, false)).unwrap();
        assert!(export(&song) != once, "it is heard");
    }

    #[test]
    fn an_arpeggio_with_the_new_dials_exports_as_it_plays() {
        let (mut song, _) = chord_and_steps();
        let track = first(&song);
        let effect = song.track(track).unwrap().effects().next().unwrap().0;
        let synth = |_, _: &Track| Box::new(fq_devices::synth::Synth::new()) as Box<dyn Device>;
        let export = |song: &Song| {
            let sounds = Sounds::default();
            crate::render_to_end(song, &sounds, synth, RATE, &mut |_| true)
                .unwrap()
                .unwrap()
        };
        let plain = export(&song);
        for (dial, value) in [
            (arpeggiator::START, 1.0),
            (arpeggiator::REPEATS, 2.0),
            (arpeggiator::FADE, 40.0),
        ] {
            let set = Command::SetControl(effect, ControlId(dial.0), Some(value));
            song.apply(set).unwrap();
        }
        let file = export(&song);
        assert!(file != plain, "the dials are heard");
        let frames = file.0.len().min(RATE as usize);
        let heard = render_offline(&song, &Sounds::default(), 0, synth, RATE, 256, frames);
        let (left, right) = heard.unwrap();
        assert!(file.0[..frames] == left[..] && file.1[..frames] == right[..]);
    }

    /// Whether keys are held or in the song, and the arpeggiator keeps going or not.
    #[test]
    fn nothing_sounds_once_an_arpeggio_is_stopped_or_removed() {
        for by in ["stop", "remove", "switch off", "undo"] {
            for (playing, keep) in [(true, 0.0), (true, 1.0), (false, 0.0), (false, 1.0)] {
                let what = format!("{by}, playing: {playing}, keeps going: {keep}");
                let (mut song, _) = chord_and_steps();
                let track = first(&song);
                let id = song.track(track).unwrap().effects().next().unwrap().0;
                song.apply(Command::RemoveEffect(id)).unwrap();
                let add = Command::AddEffect(
                    Chain::Track(track),
                    id,
                    0,
                    Box::new(Effect::new(arpeggiator::ID)),
                );
                let undo = song.apply(add).unwrap();
                let set = ControlId(arpeggiator::KEEP_GOING.0);
                song.apply(Command::SetControl(id, set, Some(keep)))
                    .unwrap();
                // A note fills its step, so that one is always down.
                let length = ControlId(arpeggiator::LENGTH.0);
                song.apply(Command::SetControl(id, length, Some(100.0)))
                    .unwrap();
                let (mut playback, logs) = recording(256);
                if playing {
                    playback.band.play_from(0);
                }
                settle(&mut playback, &song);
                let start = |pitch| LiveAction::Start {
                    pitch,
                    velocity: 100,
                };
                for (key, pitch) in [(1, 72), (2, 76)] {
                    let note = live(key, start(pitch));
                    playback.band.play_live(track, note).unwrap();
                }
                for _ in 0..30 {
                    block(&mut playback, 256);
                }
                let log = log_of(&logs, track);
                assert_eq!(log.lock().unwrap().down.len(), 1, "{what}");
                match by {
                    // Playing has to have started for there to be a stop.
                    "stop" if !playing => {
                        for key in [1, 2] {
                            let end = live(key, LiveAction::End);
                            playback.band.play_live(track, end).unwrap();
                        }
                        playback.band.play_from(0);
                        settle(&mut playback, &song);
                        block(&mut playback, 256);
                        playback.band.stop();
                    }
                    "stop" => playback.band.stop(),
                    "remove" => drop(song.apply(Command::RemoveEffect(id)).unwrap()),
                    "switch off" => drop(song.apply(Command::SwitchEffect(id, false)).unwrap()),
                    _ => {
                        song.apply(undo).unwrap();
                    }
                }
                if playing && by != "stop" {
                    // The chord in the song would play on without it.
                    playback.band.stop();
                }
                settle(&mut playback, &song);
                block(&mut playback, 256);
                let count = log.lock().unwrap().starts.len();
                for _ in 0..200 {
                    block(&mut playback, 256);
                }
                let log = log.lock().unwrap();
                assert!(log.down.is_empty(), "{what}");
                assert_eq!(log.starts.len(), count, "{what}");
            }
        }
    }
}
