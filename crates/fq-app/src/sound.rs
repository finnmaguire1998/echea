//! Keeps the audio engine playing what is in the song.
//!
//! The song and the wish to play belong to the interface. This sends them to the
//! engine, and sends them again if the engine could not take them the first time.

use crate::studio::Only;
use std::collections::{BTreeSet, VecDeque};
use std::ops::RangeInclusive;
use std::sync::Arc;
use std::sync::PoisonError;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use fq_compiler::{
    Band, Fault, FilePlay, FileStart, Playback, Sounds, TrackError, TrackPedals,
    playback_with_workers,
};
use fq_devices::{presets::PresetId, silent::Silent};
use fq_engine::{
    device::{Device, DeviceKind},
    live::LiveKeeper,
    meter::{Peak, Piece, Reading},
    phrase::Phrase,
    player::{LiveAction, LiveKey, LiveNote, Place, Played},
    sample::free_unused,
    scope::Scope,
    workers::Alone,
};
use fq_model::{Command, ControlId, DeviceId, Effect, PadId, Song, Track, TrackId};
use fq_platform::audio::{AudioError, AudioEvent, RateChange, StreamConfig, StreamStats};
use fq_platform::audio_group::AudioGroup;
use fq_platform::clock::now_nanos;
use fq_platform::control::{ControlEvent, MakeRender, OutputControl};
use fq_platform::midi::MidiSourceId;
use fq_platform::outputs::OutputId;
use fq_time::{TICKS_PER_QUARTER, Tempo, bar_start};

use crate::{
    click_file::Clicks,
    crew::Crew,
    effect_row::plays,
    midi::MIDI_KEYS,
    routing::{self, Router, Rule, Shared, Table},
    steadiness::{self, Gaps},
};

/// The sample rate to ask for.
const SAMPLE_RATE: u32 = 48_000;
/// A gap counts only if something was played this lately, or it could not be heard.
const HEARD_LATELY: Duration = Duration::from_secs(2);
/// How long to keep the sound device open when nothing is played. Opening it
/// again can delay the next note.
const KEEP_OPEN: Duration = Duration::from_secs(30);
/// The same, while someone may play at any moment. An open sound device can keep a Mac from
/// going to sleep.
const KEEP_READY: Duration = Duration::from_secs(10 * 60);
/// How long to show something that needs no action.
const NOTICE_TIME: Duration = Duration::from_secs(10);
/// How long opening the device may take before the user is told, so that it does not flash.
const OPENING_TIME: Duration = Duration::from_millis(300);
const DEVICE_LOST: &str = "The sound device was disconnected. Sound returns when you connect one.";
const FAULT: &str = "The sound stopped because of a fault. Press Play to try again.";
/// The part of each block that the audio thread works alone, before it calls other threads to
/// help. It keeps them asleep in a small song, which saves energy.
const ALONE: f64 = 0.2;
/// How loud a file that is heard before it is used plays, until someone changes it.
pub const FILE_VOLUME_DB: f32 = -6.0;
/// How long after its end a file is taken out of the engine.
const AFTER_FILE: Duration = Duration::from_millis(100);

/// An instrument of this type, or `None` if this version has none.
pub fn known_instrument(kind: &str) -> Option<Box<dyn Device>> {
    fq_devices::create(kind).filter(|device| device.descriptor().kind == DeviceKind::Instrument)
}

#[cfg(not(test))]
const NEW_INSTRUMENT: fn(TrackId, &Track) -> Box<dyn Device> = instrument;
#[cfg(test)]
const NEW_INSTRUMENT: fn(TrackId, &Track) -> Box<dyn Device> = fragile::instrument;

/// What plays a track. It is silent if this version does not have its instrument.
pub fn instrument(_: TrackId, track: &Track) -> Box<dyn Device> {
    known_instrument(track.kind()).unwrap_or_else(|| Box::new(Silent::new()))
}

/// Instruments that a test can break.
#[cfg(test)]
pub mod fragile {
    use std::cell::Cell;
    use std::sync::Arc;

    use fq_engine::device::{Device, DeviceDescriptor, ProcessConfig, ProcessContext, Tail};
    use fq_engine::sample::{Recordings, Runs, Sample};
    use fq_engine::scope::Scope;
    use fq_model::{Track, TrackId};

    thread_local! {
        /// The instrument of this track panics while this is set. The pretend outputs play on
        /// the thread of their test, so no other test sees it.
        pub static BROKEN: Cell<Option<TrackId>> = const { Cell::new(None) };
    }

    struct Fragile(TrackId, Box<dyn Device>);

    impl Device for Fragile {
        fn descriptor(&self) -> Arc<DeviceDescriptor> {
            self.1.descriptor()
        }

        fn prepare(&mut self, config: &ProcessConfig) {
            self.1.prepare(config);
        }

        fn process(&mut self, context: ProcessContext<'_>) {
            assert_ne!(BROKEN.get(), Some(self.0), "a deliberate fault");
            self.1.process(context);
        }

        fn reset(&mut self) {
            self.1.reset();
        }

        fn latency_samples(&self) -> u32 {
            self.1.latency_samples()
        }

        fn tail(&self) -> Tail {
            self.1.tail()
        }

        fn set_sample(&mut self, sample: Option<Sample>) {
            self.1.set_sample(sample);
        }

        fn set_recordings(&mut self, recordings: Option<Recordings>) {
            self.1.set_recordings(recordings);
        }

        fn set_runs(&mut self, runs: Option<Runs>) {
            self.1.set_runs(runs);
        }

        fn scope(&self) -> Option<Arc<Scope>> {
            self.1.scope()
        }
    }

    pub fn instrument(id: TrackId, track: &Track) -> Box<dyn Device> {
        Box::new(Fragile(id, super::instrument(id, track)))
    }
}

/// What opens and closes the sound device. Nothing here waits for it, except
/// `shutdown`. See [`OutputControl`].
pub trait Output {
    fn start(&mut self, config: StreamConfig, render: MakeRender);
    fn stop(&mut self);
    fn choose(&mut self, output: Option<OutputId>);
    fn next_event(&mut self) -> Option<ControlEvent>;
    fn stats(&self) -> StreamStats;
    fn shutdown(&mut self);
    /// Where the threads belong that share the work of a large song. By default there are
    /// none.
    fn group(&self) -> Option<&AudioGroup> {
        None
    }
}

impl Output for OutputControl {
    fn group(&self) -> Option<&AudioGroup> {
        Some(OutputControl::group(self))
    }

    fn start(&mut self, config: StreamConfig, render: MakeRender) {
        OutputControl::start(self, config, render);
    }

    fn stop(&mut self) {
        OutputControl::stop(self);
    }

    fn choose(&mut self, output: Option<OutputId>) {
        OutputControl::choose(self, output);
    }

    fn next_event(&mut self) -> Option<ControlEvent> {
        OutputControl::next_event(self)
    }

    fn stats(&self) -> StreamStats {
        OutputControl::stats(self)
    }

    fn shutdown(&mut self) {
        OutputControl::shutdown(self);
    }
}

/// What became of live notes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LiveNews {
    /// On this track.
    Played(TrackId, Played),
    /// The engine was replaced or closed, or a fault silenced the track, so no live note is
    /// held any more. In a new engine, the next one counts its time from the beginning.
    Restarted,
}

/// Something of an effect that is only for the ear, such as a compressor's Listen. Songs never
/// store it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Listen {
    pub effect: DeviceId,
    pub control: ControlId,
    pub value: f32,
}

pub struct Sound<O> {
    output: O,
    /// Missing if the audio thread does all the work.
    crew: Option<Crew>,
    /// Present while the sound device is open.
    link: Option<Link>,
    /// Present while the sound device is being opened.
    opening: Option<Opening>,
    /// The app is closing, so nothing may open the device again.
    quitting: bool,
    /// The recorded sounds that are ready to play.
    sounds: Sounds,
    /// Whether the song should be playing.
    playing: bool,
    /// Where this song was when it last stopped.
    stopped_at: Option<i64>,
    metronome: bool,
    /// How it clicks, and for how long before a recording.
    clicks: Clicks,
    /// How many ticks to count before the song starts, or 0 once that is over. See
    /// [`count_left`](Self::count_left).
    count: i64,
    /// The song starts with the first live note, which may have come since. See
    /// [`is_waiting`](Self::is_waiting).
    waits: bool,
    /// The share of its tempo that the song plays at, in percent.
    speed: u8,
    /// A speed that takes over on the next beat, and where the song was when it was chosen.
    next_speed: Option<(u8, i64)>,
    /// The track whose instrument and effects are measured.
    watched: Option<TrackId>,
    /// What is listened to, and its track. It is no part of the song.
    listen: Option<(TrackId, Listen)>,
    /// The effect of which only the change is heard, and its track. It is no part of the song.
    change_of: Option<(TrackId, DeviceId)>,
    /// The song plays on past its end.
    open_ended: bool,
    /// Live notes rub out. And whether the engine has still to hear of a change to that.
    rubbing: bool,
    rubbing_unsent: bool,
    /// The tracks to hear instead of all.
    solo: BTreeSet<TrackId>,
    /// Where the volume and expression pedals of each track were left, when the device last
    /// closed.
    pedals: TrackPedals,
    /// Keep the device open, because someone may play at any moment.
    ready: bool,
    /// It closed all the same, because nobody has done anything for a long time.
    dozing: bool,
    /// The track that is on screen, which live notes and previews play on.
    chosen: Option<TrackId>,
    /// The track that live notes play on. While one is down, this stays the same, unless
    /// that track goes.
    live_track: Option<TrackId>,
    /// The live notes that are down, and where.
    live: Vec<(LiveKey, TrackId)>,
    /// Live notes that the engine could not take yet, in order: any that were played while
    /// the device was opening, and otherwise only ends.
    unsent_notes: VecDeque<(TrackId, LiveNote)>,
    /// The same for MIDI notes: the slot, which keys to end, and when that was asked for.
    unsent_midi_ends: VecDeque<(usize, RangeInclusive<u64>, u64)>,
    /// The queues that MIDI notes arrive in. Each is lent to one track.
    midi: Vec<Slot>,
    /// The other end of them, until the MIDI thread takes it.
    router: Option<Router>,
    /// The table as the MIDI thread has it, and where it reads it.
    table: Table,
    shared_table: Shared,
    /// The tracks that have chosen a keyboard.
    routes: Vec<Route>,
    /// News from engines that are gone.
    live_news: VecDeque<LiveNews>,
    /// The pads that are soloed, which is not part of the song.
    solo_pads: BTreeSet<PadId>,
    /// The last short note that was asked for while the device was opening: its track,
    /// pitch and velocity.
    unsent_preview: Option<(TrackId, u8, u8)>,
    /// While set, only these notes are heard.
    only: Option<Only>,
    /// A sound to try once the device is open, on no track of the song.
    unsent_audition: Option<(TrackId, Track, u8, u8)>,
    /// What shows how a sound is, while it plays or is paused.
    phrase: Option<HeardPhrase>,
    /// The file that is being heard, which is in no track.
    file: Option<HeardFile>,
    file_volume: f32,
    /// When a sound was last asked for.
    last_use: Option<Instant>,
    /// Something the user should know.
    problem: Option<String>,
    /// What a fault has silenced, and how to bring it back.
    fault: Option<String>,
    /// Why the engine still plays an older song.
    unplayable: Option<String>,
    /// Something worth knowing, and when to stop showing it.
    notice: Option<(String, Instant)>,
    /// A chosen output that the stream could not use, until someone takes this.
    missing: Option<OutputId>,
    /// The size of block to ask for, in samples.
    frames: u32,
    /// The size that the device really uses for it, once that is known.
    used_frames: Option<u32>,
    /// The sample rate of the latest stream, or the one to ask for.
    rate: u32,
    gaps: Gaps,
}

/// A queue of MIDI notes, and the track that it is for.
struct Slot {
    keeper: LiveKeeper,
    track: Option<TrackId>,
}

/// A track that plays a keyboard, whichever track is chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Route {
    pub track: TrackId,
    pub source: MidiSourceId,
    /// One bit for each channel.
    pub channels: u16,
}

/// What plays a phrase.
pub enum PhraseOn {
    /// The sound of this track, with its effects.
    Track(TrackId),
    /// The instrument and sound of a track that is not in the song.
    Sound(Box<Track>),
}

/// A phrase that is being heard, waits for the device to open, or is paused.
struct HeardPhrase {
    /// The sound that it was asked for.
    of: PresetId,
    phrase: Phrase,
    /// The first note that has not started, as far as anyone knows.
    next: usize,
    state: PhraseState,
}

enum PhraseState {
    /// Until the engine has it.
    Waiting(PhraseOn),
    /// With the track of the song that it plays on, if any.
    Playing(Option<TrackId>),
    Paused,
}

/// A file that is being heard, or waits for the device to open.
struct HeardFile {
    /// Until the engine has it.
    waiting: Option<FilePlay>,
    /// How long it lasts, or `None` if it repeats.
    length: Option<Duration>,
    in_time: bool,
    /// The track that it goes through.
    through: Option<TrackId>,
    /// `None` until it has started.
    ends: Option<Instant>,
}

/// A sound device that is being opened in the background.
struct Opening {
    since: Instant,
    /// What controls the engine, sent each time that one is made. Only the last is used.
    bands: Receiver<Band>,
    /// Where the song starts, in ticks, if it should be playing by then.
    from: i64,
    sample_rate: u32,
}

/// The tick that is heard when the engine has got to `place` and the sound comes out `late`
/// samples after it.
fn heard(place: i64, late: u32, sample_rate: u32, tempo: Tempo) -> i64 {
    let seconds = f64::from(late) / f64::from(sample_rate.max(1));
    (place - tempo.ticks(seconds)).max(0)
}

/// The connection to a running engine.
struct Link {
    band: Band,
    /// Who has each queue of MIDI notes, in the order of the slots.
    midi: Vec<Lent>,
    /// Where the song last started, in ticks. It has no other position before the first block.
    from: i64,
    sample_rate: u32,
    /// Where it was when it was last told to start or jump. It still says so until it has.
    left: Option<i64>,
    /// The engine does not have everything from the latest song yet.
    unsent: bool,
    /// The engine has not had any song yet, so it cannot take notes.
    fresh: bool,
    /// The latest song is another one, and the engine does not know that yet.
    another_song: bool,
    /// What the band was told last about the effect of which only the change is heard.
    change_of: Option<DeviceId>,
}

/// Who has one queue of MIDI notes.
#[derive(Clone, Default)]
struct Lent {
    /// The track that has it.
    track: Option<TrackId>,
    /// The track that was asked to give it back.
    old: Option<TrackId>,
    /// The instrument of whichever of those there is, as [`Track::kind`].
    kind: String,
}

impl Link {
    /// Whether the song still has this track, which MIDI notes of this slot play on, with
    /// the same instrument.
    fn has_midi_track(&self, song: &Song, slot: usize, id: TrackId) -> bool {
        let track = song.track(id).filter(|_| !self.another_song);
        track.is_some_and(|track| track.kind() == self.midi[slot].kind)
    }
}

impl<O: Output> Sound<O> {
    pub fn new(output: O) -> Self {
        let (router, keepers, shared_table) = routing::queues();
        let slot = |keeper| Slot {
            keeper,
            track: None,
        };
        Self {
            crew: output.group().map(Crew::new),
            output,
            link: None,
            opening: None,
            quitting: false,
            sounds: Sounds::default(),
            playing: false,
            stopped_at: None,
            metronome: false,
            clicks: Clicks::default(),
            count: 0,
            waits: false,
            speed: 100,
            next_speed: None,
            watched: None,
            listen: None,
            change_of: None,
            open_ended: false,
            rubbing: false,
            rubbing_unsent: false,
            solo: BTreeSet::new(),
            pedals: TrackPedals::new(),
            ready: false,
            dozing: false,
            chosen: None,
            live_track: None,
            live: Vec::new(),
            unsent_notes: VecDeque::new(),
            unsent_midi_ends: VecDeque::new(),
            midi: keepers.into_iter().map(slot).collect(),
            router: Some(router),
            table: Table::default(),
            shared_table,
            routes: Vec::new(),
            live_news: VecDeque::new(),
            unsent_preview: None,
            only: None,
            solo_pads: BTreeSet::new(),
            unsent_audition: None,
            phrase: None,
            file: None,
            file_volume: FILE_VOLUME_DB,
            last_use: None,
            problem: None,
            fault: None,
            unplayable: None,
            notice: None,
            missing: None,
            frames: steadiness::USUAL,
            used_frames: None,
            rate: SAMPLE_RATE,
            gaps: Gaps::default(),
        }
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    /// Whether the sound device is open, so that [`update`](Self::update) is
    /// needed now and then.
    pub fn is_open(&self) -> bool {
        self.link.is_some()
    }

    /// Whether the sound device is being opened. What is asked for until then happens once
    /// it is open, or never if it cannot be opened.
    pub fn is_opening(&self) -> bool {
        self.opening.is_some()
    }

    /// When [`message`](Self::message) will say that the device is being opened, if it is
    /// and that was not said yet.
    pub fn opening_shows_in(&self) -> Option<Duration> {
        let time = OPENING_TIME.checked_sub(self.opening.as_ref()?.since.elapsed())?;
        (!time.is_zero()).then_some(time)
    }

    /// Something the user should know, such as a missing device.
    #[cfg(test)]
    pub fn message(&self) -> Option<&str> {
        self.message_with(None, None)
    }

    /// The same, with what there is to say about the outputs. That comes after whatever
    /// stops the sound. `cannot_use` takes the place of the news that the device is lost.
    pub fn message_with<'a>(
        &'a self,
        output: Option<&'a str>,
        cannot_use: Option<&'a str>,
    ) -> Option<&'a str> {
        if self.is_opening() && self.opening_shows_in().is_none() {
            return Some("Opening the sound device…");
        }
        let notice = self.notice.as_ref().map(|(text, _)| text.as_str());
        let lost = cannot_use.filter(|_| self.is_lost());
        // News of the sound device comes first.
        let problem = lost.or(self.problem.as_deref()).or(self.fault.as_deref());
        let news = problem.or(output).or(notice);
        news.or(self.unplayable.as_deref())
    }

    /// Whether the device went away and there is nothing to play on.
    pub fn is_lost(&self) -> bool {
        self.problem.as_deref() == Some(DEVICE_LOST)
    }

    /// The size of block that was chosen, in samples.
    pub fn frames(&self) -> u32 {
        self.frames
    }

    /// The size that the device really uses, if it has been asked for this one.
    pub fn used_frames(&self) -> Option<u32> {
        self.used_frames
    }

    pub fn sample_rate(&self) -> u32 {
        self.rate
    }

    /// Asks for blocks of this size from now on. An open device is opened again, and the
    /// song carries on from the same place.
    pub fn set_frames(&mut self, frames: u32, song: &Song) {
        if frames == self.frames {
            return;
        }
        self.frames = frames;
        self.used_frames = None;
        if self.link.is_some() || self.is_opening() {
            self.restart(self.rate, song);
        }
    }

    #[cfg(test)]
    pub fn gaps(&mut self) -> &mut Gaps {
        &mut self.gaps
    }

    /// Says so if the sound keeps breaking up, and something steadier can be chosen.
    fn watch_gaps(&mut self) {
        if !self.is_open() {
            return;
        }
        let audible = self
            .last_use
            .is_some_and(|time| time.elapsed() < HEARD_LATELY);
        let stats = self.output.stats();
        let steadiest = steadiness::SIZES.iter().map(|(_, size)| *size).max();
        let size = self.used_frames.unwrap_or(self.frames).max(self.frames);
        // With nothing steadier to choose, gaps are not counted, so the message is kept
        // for when it can help.
        let counts = audible && Some(size) < steadiest;
        if self.gaps.look(stats, counts, Instant::now()) {
            self.notice = Some((steadiness::BROKE_UP.into(), Instant::now() + NOTICE_TIME));
        }
    }

    /// Whether something stops the sound, which [`message`](Self::message) explains.
    pub fn has_problem(&self) -> bool {
        self.problem.is_some()
    }

    /// Plays on this output from now on, or on the Mac's for `None`. Also clears a problem
    /// that another output may solve.
    pub fn choose(&mut self, output: Option<OutputId>) {
        // Another device may use another size. An open one says which when it moves.
        if self.link.is_none() && !self.is_opening() {
            self.used_frames = None;
        }
        self.output.choose(output);
        self.problem.take_if(|problem| problem != FAULT);
    }

    /// A chosen output that the stream could not use, since this was last asked.
    pub fn take_missing(&mut self) -> Option<OutputId> {
        self.missing.take()
    }

    /// Where the song is, in ticks from its start, while it plays.
    pub fn position(&self) -> Option<i64> {
        self.link.as_ref().filter(|_| self.playing)?.band.position()
    }

    /// Where the song that is heard has got to. This is behind [`position`](Self::position)
    /// while an effect holds the sound back.
    pub fn heard_position(&self, tempo: Tempo) -> Option<i64> {
        let link = self.link.as_ref().filter(|_| self.playing)?;
        let place = link.band.position()?;
        let late = link.band.latency_samples();
        Some(heard(place, late, link.sample_rate, tempo))
    }

    pub fn stats(&self) -> StreamStats {
        self.output.stats()
    }

    /// Where this song was when it last stopped, if it has played.
    pub fn stopped_at(&self) -> Option<i64> {
        self.stopped_at
    }

    /// Where the song has reached. Just after it was sent to another place, that place.
    fn reached(&self) -> Option<i64> {
        let link = self.link.as_ref().filter(|_| self.playing)?;
        let place = link.band.position().filter(|at| Some(*at) != link.left);
        Some(place.unwrap_or(link.from))
    }

    /// Plays the song from this tick, or stops it. While playing, this moves to another
    /// place. If the device is closed, the song starts once it is open. That can fail, which
    /// [`message`](Self::message) then explains.
    ///
    /// If this moves the song during a count-in, that starts again.
    pub fn set_playing(&mut self, from: Option<i64>, song: &Song) {
        let count = self.count_left().map_or(0, |_| self.count);
        let waits = self.is_waiting();
        self.play(from, count, waits, song);
    }

    /// Plays the song from this tick after the count-in, if there is to be one. The song must
    /// be stopped.
    pub fn count_in(&mut self, from: i64, song: &Song) {
        let count = bar_start(self.clicks.count_in.into());
        self.play(Some(from), count, false, song);
    }

    /// Plays the song from this tick as soon as a live note starts. The song must be stopped.
    pub fn wait_for_note(&mut self, from: i64, song: &Song) {
        self.play(Some(from), 0, true, song);
    }

    /// Whether the song is to play, but still waits for its first note.
    pub fn is_waiting(&self) -> bool {
        let engine_waits = |link: &Link| link.band.is_waiting();
        self.playing && self.waits && self.link.as_ref().is_none_or(engine_waits)
    }

    /// The speed that was chosen, in percent.
    pub fn speed(&self) -> u8 {
        self.next_speed.map_or(self.speed, |(speed, _)| speed)
    }

    /// The speed that the song has now, which follows [`speed`](Self::speed) on the next beat.
    pub fn applied_speed(&self) -> u8 {
        self.speed
    }

    /// Plays the song at this share of its tempo, in percent. While it plays, this takes over
    /// on the next beat.
    pub fn set_speed(&mut self, percent: u8, song: &Song) {
        let at = self.position().filter(|_| self.count_left().is_none());
        match at {
            Some(at) if percent != self.speed => self.next_speed = Some((percent, at)),
            _ => self.take_speed(percent, song),
        }
    }

    /// Takes over a chosen speed once the song has reached another beat.
    fn follow_speed(&mut self, song: &Song) {
        let Some((percent, from)) = self.next_speed else {
            return;
        };
        let beat = |tick: i64| tick.div_euclid(TICKS_PER_QUARTER);
        let passed = |at| at < from || beat(at) != beat(from);
        if self.position().is_none_or(passed) {
            self.take_speed(percent, song);
        }
    }

    fn take_speed(&mut self, percent: u8, song: &Song) {
        self.next_speed = None;
        if std::mem::replace(&mut self.speed, percent) == percent {
            return;
        }
        if let Some(link) = &mut self.link {
            link.band.set_speed(f64::from(percent) / 100.0);
            link.unsent = true;
        }
        self.send(song);
        self.explain_fault(self.fault(), song);
    }

    /// How many ticks of the count-in are left, or `None` if there is none now.
    pub fn count_left(&self) -> Option<i64> {
        if !self.playing || self.count == 0 {
            return None;
        }
        match &self.link {
            Some(link) => link.band.count_left(),
            None => Some(self.count),
        }
    }

    fn play(&mut self, from: Option<i64>, count: i64, waits: bool, song: &Song) {
        if from.is_some() && !self.playing {
            self.close_after_fault();
        }
        if from.is_some() != self.playing {
            self.forget_phrase();
        }
        // The song has not moved if it stops during the count-in.
        if from.is_none() && self.count_left().is_none() && !self.is_waiting() {
            self.stopped_at = self.reached().or(self.stopped_at);
        }
        if from.is_none() && self.playing {
            self.stop_file_with_song(song);
        }
        self.playing = from.is_some() && !self.quitting;
        self.count = if self.playing { count } else { 0 };
        self.waits = self.playing && waits;
        if let Some(link) = &mut self.link {
            if let Some(from) = from.filter(|_| self.playing) {
                link.left = link.band.position();
                if self.waits {
                    link.band.start_on_note(from);
                } else {
                    link.band.count_in(from, count);
                }
                link.from = from;
            } else {
                link.band.stop();
            }
            link.unsent = true;
        }
        if let Some(from) = from {
            if let Some(opening) = &mut self.opening {
                opening.from = from;
            }
            self.open_at(from, song);
        } else if self.is_opening() && !self.is_awaited() {
            self.close();
        }
        self.send(song);
        self.explain_fault(self.fault(), song);
    }

    /// Ends everything that can be heard, at once. The song must have been stopped. Nothing of it
    /// is heard later, even if the device is still opening, and a key that is down is silent
    /// until it is pressed again.
    pub fn stop_all(&mut self, song: &Song) {
        self.forget_phrase();
        self.file = None;
        // The engine ends its own, so the ends that waited are no use either.
        self.forget_waiting();
        if let Some(link) = &mut self.link {
            link.band.silence();
            link.unsent = true;
        }
        self.send(song);
        if self.is_opening() && !self.is_awaited() {
            self.close();
        }
    }

    /// Forgets the live notes that are down, and everything that no engine could take yet.
    fn forget_waiting(&mut self) {
        self.discard_midi();
        self.live.clear();
        self.unsent_notes.clear();
        self.unsent_midi_ends.clear();
        self.unsent_preview = None;
        self.unsent_audition = None;
    }

    /// The song stops, and so does a loop in time with it, or a file that waits for its bar.
    fn stop_file_with_song(&mut self, song: &Song) {
        let file = self.file.as_ref().filter(|file| file.in_time);
        if file.is_some_and(|file| file.length.is_none()) || self.file_waits() {
            self.stop_file(song);
        }
    }

    /// Closes the sound if a fault has silenced any of it, so that Play starts afresh with
    /// new instruments. Otherwise it stays open.
    fn close_after_fault(&mut self) {
        if self.fault().is_some() {
            self.close();
        }
    }

    fn fault(&self) -> Option<Fault> {
        let link = self.link.as_ref()?;
        // Until the engine knows of another song, its tracks are still those of the old one.
        let old = |fault: &Fault| link.another_song && matches!(fault, Fault::Track(_));
        link.band.fault().filter(|fault| !old(fault))
    }

    /// Takes whatever a fault has silenced out of the engine, and ends the live notes there.
    fn remove_failed(&mut self) {
        let Some(link) = &mut self.link else { return };
        if link.band.remove_failed() {
            link.unsent = true;
            let band = &link.band;
            // The queue comes back once the engine lets go of the track.
            for lent in &mut link.midi {
                lent.track.take_if(|track| band.has_failed(*track));
                lent.old.take_if(|track| band.has_failed(*track));
            }
            self.live.retain(|(_, track)| !band.has_failed(*track));
            self.unsent_notes
                .retain(|(track, _)| !band.has_failed(*track));
            if let Some(track) = self.live_track.filter(|track| band.has_failed(*track)) {
                let place = band.place();
                self.live_news
                    .extend(played_news(&mut link.band, Some(track)));
                // Whoever records can then keep what was held, up to here.
                if let Some(place) = place {
                    let stopped = Played::Stopped { place };
                    self.live_news.push_back(LiveNews::Played(track, stopped));
                }
                self.live_news.push_back(LiveNews::Restarted);
            }
        }
        // Nobody wants to hear these later, on another track.
        for place in 0..self.midi.len() {
            let slot = &mut self.midi[place];
            let link = self.link.as_ref();
            let failed = link
                .zip(slot.track)
                .is_some_and(|(link, track)| link.band.has_failed(track));
            if failed && slot.keeper.has_queue() {
                slot.keeper.discard();
                self.unsent_midi_ends.retain(|(other, ..)| *other != place);
            }
        }
    }

    /// Says what a fault has silenced, and how to bring it back.
    fn explain_fault(&mut self, fault: Option<Fault>, song: &Song) {
        self.fault = match fault {
            None => None,
            Some(Fault::Everything) => {
                self.stop_after_fault();
                None
            }
            Some(Fault::Track(track)) => {
                let name = song.track(track).map_or("", |track| &track.info().name);
                let cure = if self.playing {
                    "To bring it back, press Stop, then Play."
                } else {
                    "Press Play to bring it back."
                };
                Some(format!("{name} stopped because of a fault. {cure}"))
            }
            Some(Fault::Metronome) => Some(
                "The metronome stopped because of a fault. To bring it back, turn it off and \
                 on again."
                    .into(),
            ),
        };
    }

    /// Nothing can be heard any more.
    fn stop_after_fault(&mut self) {
        self.close();
        self.playing = false;
        self.problem = Some(FAULT.into());
    }

    /// Whether the device that is being opened is still needed, apart from the loop.
    fn is_awaited(&self) -> bool {
        self.ready
            || !self.live.is_empty()
            || !self.unsent_notes.is_empty()
            || self.unsent_preview.is_some()
            || self.unsent_audition.is_some()
            || self.plays_phrase()
            || self.file.is_some()
    }

    /// Plays previews and live notes on this track from now on. A live note that is down
    /// stays where it is.
    pub fn choose_track(&mut self, track: TrackId, song: &Song) {
        self.chosen = Some(track);
        self.choose_live_track(song);
        let ends_listen = self.listen.is_some_and(|(of, _)| of != track);
        if self.follow_change(song) || ends_listen {
            self.send(song);
        }
    }

    /// The first track, if none that is still there was chosen.
    fn chosen_track(&self, song: &Song) -> Option<TrackId> {
        let chosen = self.chosen.filter(|id| song.track(*id).is_some());
        chosen.or_else(|| song.tracks().next().map(|(id, _)| id))
    }

    pub fn has_metronome(&self) -> bool {
        self.metronome
    }

    /// Turns the metronome on or off. It is only heard while the song plays, so this never
    /// opens the sound device.
    pub fn set_metronome(&mut self, on: bool, song: &Song) {
        self.metronome = on;
        self.send_clicks(song);
    }

    /// How the metronome clicks.
    pub fn clicks(&self) -> Clicks {
        self.clicks
    }

    /// A new count-in is for the next recording. The rest is heard at once.
    pub fn set_clicks(&mut self, clicks: Clicks, song: &Song) {
        self.clicks = clicks;
        self.send_clicks(song);
    }

    /// Whether the metronome is heard while the song plays.
    fn clicks_with_song(&self) -> bool {
        // The song plays past its end exactly while something records.
        self.metronome && (self.open_ended || !self.clicks.only_recording)
    }

    fn send_clicks(&mut self, song: &Song) {
        let on = self.clicks_with_song();
        if let Some(link) = &mut self.link {
            link.band.set_metronome(on);
            link.band.set_click_gain(self.clicks.level);
            link.band.set_click_pattern(self.clicks.pattern);
            link.unsent = true;
        }
        self.send(song);
        self.explain_fault(self.fault(), song);
    }

    /// Only these tracks are heard from now on, or all that are not muted if there are none.
    pub fn set_solo(&mut self, solo: &BTreeSet<TrackId>, song: &Song) {
        if self.solo == *solo {
            return;
        }
        self.solo.clone_from(solo);
        if let Some(link) = &mut self.link {
            link.band.set_solo(solo.clone());
            link.unsent = true;
        }
        self.send(song);
    }

    /// Plays only what this effect of the chosen track, or of one of its pads, does to the
    /// sound. `None` plays everything again. So does another track or song, and turning the
    /// effect off or removing it.
    pub fn hear_change(&mut self, of: Option<DeviceId>, song: &Song) {
        self.change_of = self.chosen_track(song).zip(of);
        // One thing at a time is only for the ear.
        let ends_listen = of.is_some() && self.listen.take().is_some();
        if ends_listen && let Some(link) = &mut self.link {
            link.unsent = true;
        }
        if self.follow_change(song) || ends_listen {
            self.send(song);
        }
    }

    /// The effect of which only the change is heard.
    pub fn change_of(&self, song: &Song) -> Option<DeviceId> {
        let (track, effect) = self.change_of?;
        let is_there = self.chosen_track(song) == Some(track) && plays(song, effect);
        is_there.then_some(effect)
    }

    /// Hears everything again if the effect no longer plays. Returns whether the engine has to
    /// hear of a change, with the next [`send`](Self::send).
    fn follow_change(&mut self, song: &Song) -> bool {
        let of = self.change_of(song);
        self.change_of = self.change_of.filter(|_| of.is_some());
        let Some(link) = self.link.as_mut().filter(|link| link.change_of != of) else {
            return false;
        };
        link.change_of = of;
        link.band.hear_change(of);
        link.unsent = true;
        true
    }

    /// The highest level of this track since the last call, after its volume and pan.
    pub fn take_track_peak(&mut self, track: TrackId) -> Peak {
        let link = self.link.as_mut();
        link.map_or_else(Peak::default, |link| link.band.take_peak(track))
    }

    /// The same for the whole song.
    pub fn take_main_peak(&mut self) -> Peak {
        let link = self.link.as_mut();
        link.map_or_else(Peak::default, |link| link.band.take_main_peak())
    }

    /// Measures the sound after each device of this track, or of none.
    pub fn watch_levels(&mut self, track: Option<TrackId>) {
        self.watched = track;
        if let Some(link) = &mut self.link {
            link.band.watch_levels(track);
        }
    }

    /// The highest level of a device of the watched track since the last call. See
    /// [`Band::take_device_peak`].
    pub fn take_device_peak(&mut self, device: Option<DeviceId>) -> Peak {
        let link = self.link.as_mut();
        link.map_or_else(Peak::default, |link| link.band.take_device_peak(device))
    }

    /// Only these notes are heard from now on, or all of them again. It is only for
    /// listening, and no part of the song.
    pub fn set_only(&mut self, only: Option<Only>) {
        self.only = only;
        if let Some(link) = &mut self.link {
            link.unsent = true;
        }
    }

    /// What this effect of the watched track heard and did since the last call. See
    /// [`Band::take_device_reading`].
    pub fn take_device_reading(&mut self, device: DeviceId) -> Option<Reading> {
        self.link.as_mut()?.band.take_device_reading(device)
    }

    /// The pieces that this effect of the watched track has started since the last call. See
    /// [`Band::take_device_pieces`].
    pub fn take_device_pieces(&mut self, device: DeviceId) -> Vec<Piece> {
        let link = self.link.as_mut();
        link.map_or_else(Vec::new, |link| link.band.take_device_pieces(device))
    }

    /// What is listened to, of an effect of the chosen track.
    pub fn listening(&self) -> Option<Listen> {
        self.listen.map(|(_, listen)| listen)
    }

    /// Hears this of an effect of the chosen track, or all as it is again for `None`. Another
    /// track, turning the effect off or removing it, and another song end it too.
    pub fn listen_to(&mut self, listen: Option<Listen>, song: &Song) {
        let track = self.chosen_track(song);
        self.listen = track.zip(listen);
        if self.listen.is_some() {
            self.change_of = None;
            self.follow_change(song);
        }
        if let Some(link) = &mut self.link {
            link.unsent = true;
        }
        self.send(song);
    }

    /// Ends Listen if what it is for has gone.
    fn forget_listen(&mut self, song: &Song) {
        let chosen = self.chosen_track(song);
        let keeps = |(track, listen): (TrackId, Listen)| {
            chosen == Some(track) && song.effect(listen.effect).is_some_and(Effect::is_on)
        };
        if self.listen.is_some_and(|listen| !keeps(listen)) {
            self.listen = None;
            if let Some(link) = &mut self.link {
                link.unsent = true;
            }
        }
    }

    /// The song as the engine is to hear it, if Listen makes that another one.
    fn heard_instead(&self, song: &Song) -> Option<Song> {
        let Listen {
            effect,
            control,
            value,
        } = self.listening()?;
        let mut heard = song.clone();
        // A song with no room for another value plays as it is.
        let _ = heard.apply(Command::SetControl(effect, control, Some(value)));
        Some(heard)
    }

    /// Where a device of the watched track sends its sound for a picture. See [`Band::scope`].
    pub fn scope(&self, device: Option<DeviceId>) -> Option<Arc<Scope>> {
        self.link.as_ref()?.band.scope(device)
    }

    /// How many samples of it there are in a second.
    pub fn rate(&self) -> f32 {
        self.rate as f32
    }

    /// Plays one short note.
    pub fn preview(&mut self, pitch: u8, velocity: u8, song: &Song) {
        let Some(track) = self.chosen_track(song) else {
            return;
        };
        self.open(song);
        if let Some(link) = &mut self.link {
            // A preview that cannot be heard now is not worth hearing later.
            let _ = link.band.preview(track, pitch, velocity);
        } else if self.is_opening() {
            // Several at once would be loud, and only the last still matters.
            self.unsent_preview = Some((track, pitch, velocity));
            self.unsent_audition = None;
        }
    }

    /// Plays one short note with the instrument and sound of `track`, which is not in the
    /// song, so that nothing in the song changes.
    pub fn audition(&mut self, track: Track, pitch: u8, velocity: u8, song: &Song) {
        let id = song.new_track_id();
        self.open(song);
        if let Some(link) = &mut self.link {
            link.band.audition(id, track, pitch, velocity);
            link.unsent = true;
            self.send(song);
        } else if self.is_opening() {
            self.unsent_audition = Some((id, track, pitch, velocity));
            self.unsent_preview = None;
        }
    }

    /// Plays a phrase that shows how a sound is, from its start, or from where it was paused.
    /// It takes the place of any other. The song does not change.
    pub fn play_phrase(&mut self, of: PresetId, phrase: Phrase, on: PhraseOn, song: &Song) {
        self.follow_phrase();
        let paused = self.phrase.take().filter(|old| old.of == of);
        let next = paused.map_or(0, |old| old.next);
        // Paused after its last note, there is nothing left to carry on with.
        let next = if next < phrase.notes().len() { next } else { 0 };
        self.unsent_preview = None;
        self.unsent_audition = None;
        self.phrase = Some(HeardPhrase {
            of,
            phrase,
            next,
            state: PhraseState::Waiting(on),
        });
        self.open(song);
        self.start_phrase(song);
        self.send(song);
        if self.link.is_none() && !self.is_opening() {
            self.phrase = None;
        }
    }

    /// Ends the notes of the phrase, and remembers the next one.
    pub fn pause_phrase(&mut self, song: &Song) {
        self.follow_phrase();
        let Some(phrase) = &mut self.phrase else {
            return;
        };
        phrase.state = PhraseState::Paused;
        self.silence_phrase(song);
    }

    /// Stops the phrase, even if it is paused. It does not carry on from there.
    pub fn stop_phrase(&mut self, song: &Song) {
        if self.phrase.take().is_some() {
            self.silence_phrase(song);
        }
    }

    /// The sound whose phrase is heard or paused, and whether it is heard.
    pub fn phrase(&self) -> Option<(PresetId, bool)> {
        let phrase = self.phrase.as_ref()?;
        Some((phrase.of, self.plays_phrase()))
    }

    /// The track of the song that a phrase is heard on.
    pub fn phrase_track(&self) -> Option<TrackId> {
        match self.phrase.as_ref()?.state {
            PhraseState::Waiting(PhraseOn::Track(track)) => Some(track),
            PhraseState::Playing(track) => track,
            _ => None,
        }
    }

    /// Whether a phrase is heard, or will be once the device is open.
    fn plays_phrase(&self) -> bool {
        let phrase = self.phrase.as_ref();
        phrase.is_some_and(|phrase| !matches!(phrase.state, PhraseState::Paused))
    }

    /// Stops the phrase with whatever is sent next.
    fn forget_phrase(&mut self) {
        if self.phrase.take().is_some()
            && let Some(link) = &mut self.link
        {
            link.band.stop_phrase();
            link.unsent = true;
        }
    }

    /// Lets the phrase fade, and the device go if it was only opening for that.
    fn silence_phrase(&mut self, song: &Song) {
        if let Some(link) = &mut self.link {
            link.band.stop_phrase();
            link.unsent = true;
        }
        self.send(song);
        if self.is_opening() && !self.playing && !self.is_awaited() {
            self.close();
        }
    }

    /// Gives the engine a phrase that waits for one. That must have a song by now.
    fn start_phrase(&mut self, song: &Song) {
        let Some(link) = self.link.as_mut().filter(|link| !link.fresh) else {
            return;
        };
        let Some(heard) = &mut self.phrase else {
            return;
        };
        let state = std::mem::replace(&mut heard.state, PhraseState::Paused);
        let PhraseState::Waiting(on) = state else {
            heard.state = state;
            return;
        };
        let (phrase, next) = (heard.phrase, heard.next);
        let track = match on {
            PhraseOn::Track(track) => {
                if link.band.play_phrase(track, phrase, next).is_err() {
                    // As with one note, it is not worth hearing later.
                    self.phrase = None;
                    return;
                }
                Some(track)
            }
            PhraseOn::Sound(track) => {
                let id = song.new_track_id();
                link.band.audition_phrase(id, *track, phrase, next);
                None
            }
        };
        heard.state = PhraseState::Playing(track);
        link.unsent = true;
    }

    /// Finds out how far the phrase has got, and forgets it once it has ended.
    fn follow_phrase(&mut self) {
        let (Some(link), Some(phrase)) = (&self.link, &mut self.phrase) else {
            return;
        };
        match (link.band.phrase_place(), &phrase.state) {
            (_, PhraseState::Waiting(_)) => {}
            (Some(place), _) if !place.ended => phrase.next = place.next,
            // The device was closed since.
            (None, PhraseState::Paused) => {}
            // It is over, or what it played on is gone.
            _ => self.phrase = None,
        }
    }

    /// Plays a sound that is in no track. It takes the place of any other such sound.
    pub fn play_file(&mut self, file: FilePlay, song: &Song) {
        let seconds = file.sound.frames() as f64 / f64::from(file.sound.sample_rate());
        let repeats = matches!(
            file.start,
            FileStart::InTime {
                repeats: Some(_),
                ..
            }
        );
        self.file = Some(HeardFile {
            length: (!repeats).then(|| Duration::from_secs_f64(seconds)),
            in_time: file.start != FileStart::Now,
            through: file.through,
            waiting: Some(file),
            ends: None,
        });
        self.open(song);
        self.start_file();
        self.send(song);
    }

    /// Plays the file that is being heard through this track, or straight to the main output.
    /// It stops instead if the track that it went through is gone.
    pub fn set_file_track(&mut self, through: Option<TrackId>, song: &Song) {
        let Some(file) = &mut self.file else { return };
        if file.through == through {
            return;
        }
        if file
            .through
            .is_some_and(|track| song.track(track).is_none())
        {
            self.stop_file(song);
            return;
        }
        file.through = through;
        if let Some(waiting) = &mut file.waiting {
            waiting.through = through;
        }
        if let Some(link) = &mut self.link {
            link.band.set_file_track(through);
            link.unsent = true;
        }
        self.send(song);
    }

    /// Fades out the file that is being heard, if any.
    pub fn stop_file(&mut self, song: &Song) {
        if self.file.take().is_none() {
            return;
        }
        if let Some(link) = &mut self.link {
            link.band.stop_file();
            link.unsent = true;
        }
        self.send(song);
        if self.is_opening() && !self.playing && !self.is_awaited() {
            self.close();
        }
    }

    /// Whether a file is being heard, or will be once the device is open.
    pub fn is_playing_file(&self) -> bool {
        self.file.is_some()
    }

    /// Whether such a file waits for the next bar of the song.
    pub fn file_waits(&self) -> bool {
        let file = self.file.as_ref().filter(|file| file.in_time);
        let started = |link: &Link| link.band.file_started();
        self.playing
            && file.is_some_and(|file| file.ends.is_none())
            && !self.link.as_ref().is_some_and(started)
    }

    /// Where the song is while it plays, with how it got there.
    pub fn place(&self) -> Option<Place> {
        self.link.as_ref().filter(|_| self.playing)?.band.place()
    }

    /// How loud such a file is, in dB.
    pub fn file_volume(&self) -> f32 {
        self.file_volume
    }

    pub fn set_file_volume(&mut self, db: f32) {
        self.file_volume = db;
        if let Some(link) = &mut self.link {
            link.band.set_file_volume(db);
        }
    }

    /// Gives the engine a file that waits for one.
    fn start_file(&mut self) {
        let (Some(link), Some(file)) = (&mut self.link, &mut self.file) else {
            return;
        };
        if let Some(play) = file.waiting.take() {
            link.band.play_file(play);
            link.unsent = true;
        }
    }

    /// Takes out a file that has ended, and frees the sounds that nobody uses any more.
    fn follow_file(&mut self) {
        if let (Some(link), Some(file)) = (&self.link, &mut self.file) {
            if file.waiting.is_none() && !link.band.has_file() {
                // The track that it went through is gone.
                self.file = None;
            } else if let Some(length) = file.length
                && file.ends.is_none()
                && link.band.file_started()
            {
                file.ends = Some(Instant::now() + length + AFTER_FILE);
            }
        }
        let ended = self.file.as_ref().and_then(|file| file.ends);
        if ended.is_some_and(|ends| Instant::now() >= ends) {
            self.file = None;
            if let Some(link) = &mut self.link {
                link.band.stop_file();
                link.unsent = true;
            }
        }
        if let Some(link) = &mut self.link
            && link.band.take_file_fault()
        {
            self.file = None;
            let text = "The preview stopped because of a fault. The song plays on.";
            self.notice = Some((text.into(), Instant::now() + NOTICE_TIME));
        }
        free_unused();
    }

    /// Whether someone may play a live note at any moment. The device then stays open,
    /// because opening it takes long enough to spoil the first note. After
    /// [`KEEP_READY`] without any use it closes, until the next one.
    pub fn set_ready(&mut self, ready: bool, song: &Song) {
        if ready && !self.ready {
            self.open(song);
        } else if self.ready && !ready {
            self.last_use = Some(Instant::now());
            self.dozing = false;
        }
        self.ready = ready;
    }

    /// Someone clicked, pressed a key or connected a keyboard, so they may play soon.
    pub fn stay_ready(&mut self, song: &Song) {
        if self.dozing {
            self.open(song);
        } else if self.ready {
            self.last_use = Some(Instant::now());
        }
    }

    /// A note from a MIDI keyboard was heard, or is held.
    pub fn midi_used(&mut self) {
        self.last_use = Some(Instant::now());
    }

    /// Where MIDI notes go. `None` after the first time.
    pub fn take_midi_sender(&mut self) -> Option<Router> {
        self.router.take()
    }

    /// Which tracks play which keyboards, whichever track is chosen. A keyboard that none
    /// of them names plays the chosen one. This counts from the next
    /// [`update`](Self::update) or change of the song: notes that are held on a track that
    /// no longer hears them then end there.
    pub fn set_routes(&mut self, routes: Vec<Route>) {
        self.routes = routes;
    }

    /// Ends every MIDI note with one of these keys that was sent before now, even if the
    /// engine cannot take this yet. With the device closed, there is none.
    pub fn end_midi(&mut self, keys: RangeInclusive<u64>, time_nanos: u64) {
        if self.link.is_none() && !self.is_opening() {
            return;
        }
        for place in 0..self.midi.len() {
            if self.midi[place].track.is_some() {
                self.owe_midi_end(place, keys.clone(), time_nanos);
            }
        }
        self.send_notes();
    }

    /// One that is still waiting ends everything that is sent before it goes.
    fn owe_midi_end(&mut self, place: usize, keys: RangeInclusive<u64>, time_nanos: u64) {
        let mut waiting = self.unsent_midi_ends.iter();
        if !waiting.any(|(other, others, _)| (*other, others) == (place, &keys)) {
            self.unsent_midi_ends.push_back((place, keys, time_nanos));
        }
    }

    /// Starts or ends a live note. Returns whether it was taken. The end of a note is
    /// never lost, unless its note already ended with the engine. What is played while the
    /// device opens is heard once it is open.
    pub fn play_live(&mut self, note: LiveNote, song: &Song) -> bool {
        let starts = matches!(note.action, LiveAction::Start { .. });
        if starts {
            self.open(song);
        }
        self.choose_live_track(song);
        let held = self.live.iter().find(|(key, _)| *key == note.key);
        let track = match held {
            // A note ends where it started.
            Some((_, track)) => Some(*track),
            None if starts => self.live_track,
            None => None,
        };
        let Some(track) = track else {
            return false;
        };
        // Whatever came before goes first.
        let sent = self.send_notes()
            && self
                .link
                .as_mut()
                .is_some_and(|link| link.band.play_live(track, note).is_ok());
        match note.action {
            LiveAction::Start { .. } => {
                let waits = !sent && self.is_waiting_for_engine();
                if waits {
                    self.unsent_notes.push_back((track, note));
                }
                let taken = sent || waits;
                if taken && !self.live.contains(&(note.key, track)) {
                    self.live.push((note.key, track));
                }
                taken
            }
            LiveAction::End => {
                self.live.retain(|(key, _)| *key != note.key);
                if !sent {
                    self.unsent_notes.push_back((track, note));
                }
                true
            }
            // Only MIDI keyboards have pedals, wheels and pressure, and those have their own queue.
            LiveAction::Press(_) | LiveAction::Move(_) => sent,
        }
    }

    fn choose_live_track(&mut self, song: &Song) {
        // One whose track is gone holds nothing up.
        let mut held = self.live.iter().rev().map(|(_, track)| *track);
        let held = held.find(|track| song.track(*track).is_some());
        self.live_track = held.or_else(|| self.chosen_track(song));
    }

    /// Whether an engine is on its way that will take notes.
    fn is_waiting_for_engine(&self) -> bool {
        self.is_opening() || self.link.as_ref().is_some_and(|link| link.fresh)
    }

    /// Sends the notes that the engine could not take before. Returns whether none are
    /// left.
    fn send_notes(&mut self) -> bool {
        if self.is_waiting_for_engine() {
            return false;
        }
        while let (Some((track, note)), Some(link)) = (self.unsent_notes.front(), &mut self.link) {
            if link.band.play_live(*track, *note).is_err() {
                return false;
            }
            self.unsent_notes.pop_front();
        }
        let mut next = 0;
        while let (Some((place, keys, time_nanos)), Some(link)) =
            (self.unsent_midi_ends.get(next), &mut self.link)
        {
            // While no track has the queue, notes may wait in it for the next one, so this
            // waits as well. It must not hold up the rest, which may bring that track.
            if link.midi[*place].track.is_none() {
                next += 1;
                continue;
            }
            if link
                .band
                .end_live_everywhere(keys.clone(), *time_nanos)
                .is_err()
            {
                return false;
            }
            self.unsent_midi_ends.remove(next);
        }
        true
    }

    /// The song that comes next is another one, and not a change to the last. So nothing of
    /// the old one is heard in it, even if their tracks have the same ids.
    pub fn start_another_song(&mut self) {
        self.stopped_at = None;
        self.listen = None;
        self.change_of = None;
        self.pedals.clear();
        self.forget_phrase();
        self.file = None;
        if let Some(link) = &mut self.link {
            link.band.stop_file();
        }
        if self.is_waiting_for_engine() {
            self.forget_waiting();
        }
        if let Some(link) = &mut self.link {
            link.another_song = true;
        }
    }

    /// Gives every track that a keyboard can play a queue of its own, and tells the MIDI
    /// thread which keyboards go to which. Notes that a track holds and no longer hears end
    /// there.
    fn route(&mut self, song: &Song) {
        for (place, slot) in self.midi.iter_mut().enumerate() {
            let gone = slot.track.is_some_and(|id| song.track(id).is_none());
            if gone && slot.keeper.has_queue() {
                // Nothing of it must be heard on the next track that gets this queue.
                slot.keeper.discard();
                slot.track = None;
                self.unsent_midi_ends.retain(|(other, ..)| *other != place);
            }
        }
        let chosen = self.midi_target(song);
        let routes = self.routes.iter().map(|route| route.track);
        let wanted: Vec<TrackId> = chosen.into_iter().chain(routes).collect();
        for track in wanted.into_iter().filter(|id| song.track(*id).is_some()) {
            if self.slot_of(track).is_none()
                && let Some(slot) = self.midi.iter_mut().find(|slot| slot.track.is_none())
            {
                slot.track = Some(track);
            }
        }
        let bit = |place: usize| 1_u64 << place;
        let chosen = chosen.and_then(|id| self.slot_of(id)).map(bit);
        let used = self.midi.iter().enumerate();
        let used = used.filter(|(_, slot)| slot.track.is_some());
        let used = used.fold(0, |used, (place, _)| used | bit(place));
        let rules = self.routes.iter().filter_map(|route| {
            let track = song.track(route.track).map(|_| route.track)?;
            Some(Rule {
                source: route.source,
                channels: route.channels,
                slot: bit(self.slot_of(track)?),
            })
        });
        // With no chosen track yet, the first slot waits for one.
        let own_notes = self.midi.iter().enumerate().filter(|(_, slot)| {
            let track = slot.track.and_then(|id| song.track(id));
            track.is_some_and(|track| {
                [fq_devices::drum_kit::ID, Track::RACK].contains(&track.kind())
            })
        });
        let own_notes = own_notes.fold(0, |slots, (place, _)| slots | bit(place));
        let table = Table::new(chosen.unwrap_or(1), used, rules).with_plain(own_notes);
        if table == self.table {
            return;
        }
        let old = std::mem::replace(&mut self.table, table);
        // Only the window writes it, and the MIDI thread does not wait for it.
        *self
            .shared_table
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = table;
        let now = now_nanos();
        for place in 0..self.midi.len() {
            let lent = self.link.as_ref();
            let lent = lent.is_some_and(|link| link.midi[place].track.is_some());
            let deaf = table.deaf_to(bit(place));
            if lent && deaf != old.deaf_to(bit(place)) {
                for keys in deaf {
                    self.owe_midi_end(place, keys, now);
                }
            }
        }
    }

    fn slot_of(&self, track: TrackId) -> Option<usize> {
        self.midi.iter().position(|slot| slot.track == Some(track))
    }

    /// Throws away what arrived while no track had the queues. Returns whether any note
    /// started.
    fn discard_midi(&mut self) -> bool {
        let keepers = self.midi.iter_mut().map(|slot| &mut slot.keeper);
        keepers.fold(false, |started, keeper| keeper.discard() | started)
    }

    /// Takes a queue of MIDI notes from its track, if the track has to end them because it
    /// is not in the song any more, has another instrument now, or belongs to a song that
    /// is not open any more.
    fn release_midi(&mut self, song: &Song) {
        let Some(link) = &mut self.link else { return };
        for place in 0..self.midi.len() {
            if let Some(old) = link.midi[place].track
                && !link.has_midi_track(song, place, old)
                && link
                    .band
                    .stop_listening(old, MIDI_KEYS, now_nanos())
                    .is_ok()
            {
                link.midi[place].old = link.midi[place].track.take();
            }
        }
    }

    /// Whether a track still has to end its MIDI notes, as
    /// [`release_midi`](Self::release_midi) says. The track gives the queue back after
    /// that. If its instrument left the engine first, nobody would hear that they ended.
    fn is_ending_midi(&self, song: &Song) -> bool {
        let Some(link) = &self.link else { return false };
        self.midi.iter().enumerate().any(|(place, slot)| {
            let gone = |track: Option<TrackId>| {
                track.is_some_and(|id| !link.has_midi_track(song, place, id))
            };
            let lent = &link.midi[place];
            gone(lent.track) || gone(lent.old) && !slot.keeper.has_queue()
        })
    }

    /// Lends each queue of MIDI notes to its track, once the last one has given it back.
    fn lend_midi(&mut self, song: &Song) {
        let Some(link) = &mut self.link else { return };
        for (place, slot) in self.midi.iter_mut().enumerate() {
            let Some(track) = slot.track else { continue };
            let Some(kind) = song.track(track).map(Track::kind) else {
                continue;
            };
            if link.midi[place].track.is_none()
                && !link.band.has_failed(track)
                && let Some(notes) = slot.keeper.lend()
                && link.band.listen(track, notes).is_ok()
            {
                link.midi[place] = Lent {
                    track: Some(track),
                    old: None,
                    kind: kind.into(),
                };
            }
        }
    }

    /// The same track as for letters, so that whoever records hears the news in order.
    fn midi_target(&self, song: &Song) -> Option<TrackId> {
        let live = self.live_track.filter(|track| song.track(*track).is_some());
        live.or_else(|| self.chosen_track(song))
    }

    /// Whether the end of a live note is still to be sent, or a track still waits for its
    /// MIDI notes. If so, call [`update`](Self::update) soon.
    pub fn owes_an_end(&self) -> bool {
        let moving = self.link.as_ref().is_some_and(|link| {
            self.midi.iter().zip(&link.midi).any(|(slot, lent)| {
                // A track with a fault never gets them.
                let track = slot.track.filter(|track| !link.band.has_failed(*track));
                track.is_some() && lent.track.is_none()
            })
        });
        moving || !self.unsent_notes.is_empty() || !self.unsent_midi_ends.is_empty()
    }

    /// What became of live notes since the last call, in order.
    pub fn next_live_news(&mut self) -> Option<LiveNews> {
        if self.live_news.is_empty() {
            let band = &mut self.link.as_mut()?.band;
            self.live_news.extend(played_news(band, self.live_track));
        }
        self.live_news.pop_front()
    }

    /// Hears only these pads of their racks, or every pad with none.
    pub fn set_solo_pads(&mut self, pads: &BTreeSet<PadId>) {
        if self.solo_pads == *pads {
            return;
        }
        self.solo_pads.clone_from(pads);
        if let Some(link) = &mut self.link {
            link.band.set_solo_pads(pads.clone());
        }
    }

    /// While true, live notes make no sound and rub the song out. See [`Band::set_rubbing`].
    pub fn set_rubbing(&mut self, on: bool) {
        self.rubbing = on;
        self.rubbing_unsent = true;
        self.send_rubbing();
    }

    fn send_rubbing(&mut self) {
        if let Some(link) = &mut self.link
            && self.rubbing_unsent
        {
            self.rubbing_unsent = link.band.set_rubbing(self.rubbing).is_err();
        }
    }

    /// While true, the song plays on past its end. See [`Band::set_open_ended`].
    pub fn set_open_ended(&mut self, open: bool, song: &Song) {
        if std::mem::replace(&mut self.open_ended, open) == open {
            return;
        }
        if let Some(link) = &mut self.link {
            link.band.set_open_ended(open);
        }
        self.send_clicks(song);
    }

    /// Plays the changed song from now on.
    pub fn song_changed(&mut self, song: &Song) {
        if let Some(link) = &mut self.link {
            link.unsent = true;
        }
        self.follow_change(song);
        self.send(song);
        self.explain_fault(self.fault(), song);
    }

    /// More or fewer recorded sounds are ready. Tracks without theirs are silent.
    pub fn set_sounds(&mut self, sounds: Sounds, song: &Song) {
        self.sounds = sounds;
        self.song_changed(song);
    }

    /// Sends the engine what it does not have yet, if the sound device is open.
    fn send(&mut self, song: &Song) {
        self.choose_live_track(song);
        self.route(song);
        self.forget_listen(song);
        // One whose track has gone since can never start.
        self.unsent_notes
            .retain(|(track, note)| note.action == LiveAction::End || song.track(*track).is_some());
        // A new engine needs the song before it can play notes on its tracks.
        let fresh = self.link.as_ref().is_some_and(|link| link.fresh);
        if !fresh && !self.send_notes() {
            return;
        }
        self.release_midi(song);
        if self.is_ending_midi(song) {
            return;
        }
        if self.link.as_ref().is_some_and(|link| link.unsent) {
            let heard = self.heard_instead(song);
            if let Some(link) = &mut self.link {
                if std::mem::take(&mut link.another_song) {
                    link.band.start_another_song();
                }
                let heard = heard.as_ref().unwrap_or(song);
                let some = self.only.as_ref().map(|only| only.of(heard));
                let result = link
                    .band
                    .update(some.as_ref().unwrap_or(heard), &self.sounds);
                self.updated(result, song);
            }
        }
        if fresh && !self.send_first_notes(song) {
            return;
        }
        self.lend_midi(song);
    }

    /// Sends what was played while the device opened, once the engine has the song. Returns
    /// whether that is done.
    fn send_first_notes(&mut self, song: &Song) -> bool {
        match &mut self.link {
            Some(link) if !link.unsent => link.fresh = false,
            _ => return false,
        }
        let sent = self.send_notes();
        if let (Some(link), Some((track, pitch, velocity))) =
            (&mut self.link, self.unsent_preview.take())
        {
            let _ = link.band.preview(track, pitch, velocity);
        }
        self.start_phrase(song);
        sent
    }

    /// Remembers whether the engine has the whole song, and says so if a track cannot be
    /// played. That is not tried again, and the engine keeps the track's last notes.
    fn updated(&mut self, result: Result<bool, TrackError>, song: &Song) {
        if let Some(link) = &mut self.link {
            link.unsent = result == Ok(false);
        }
        match result {
            Ok(true) => self.unplayable = None,
            Ok(false) => {}
            Err(TrackError { track, error }) => {
                let name = song.track(track).map_or("", |track| &track.info().name);
                let text = format!("This change to {name} could not be played: {error}.");
                self.unplayable = Some(text);
            }
        }
    }

    /// Deals with news from the sound device. Call this regularly while the
    /// device is open.
    pub fn update(&mut self, song: &Song) {
        self.follow_speed(song);
        self.send_rubbing();
        self.stop_at_end(song);
        self.follow_output(song);
        let keepers = self.midi.iter_mut().map(|slot| &mut slot.keeper);
        if keepers.fold(false, |lost, keeper| keeper.lost_an_end() | lost) {
            // Nobody knows which, so this ends them all.
            self.end_midi(MIDI_KEYS, now_nanos());
        }
        if self.link.is_none() && !self.is_opening() && self.discard_midi() {
            // These notes are lost, but the next one is not.
            self.open(song);
        }
        let keep = if self.ready { KEEP_READY } else { KEEP_OPEN };
        self.follow_phrase();
        let previews = self.file.is_some() || self.plays_phrase();
        if self.playing || !self.live.is_empty() || previews {
            self.last_use = Some(Instant::now());
        } else if self.is_open() && self.last_use.is_none_or(|time| time.elapsed() > keep) {
            self.close();
            self.dozing = self.ready;
            // Nothing would clear it later, and the next sound starts afresh.
            self.problem = None;
        }
        if matches!(self.notice, Some((_, until)) if Instant::now() >= until) {
            self.notice = None;
        }
        if let Some(link) = &mut self.link {
            link.band.collect_garbage();
            link.unsent |= link.band.end_count();
            // Once it has begun, a new engine plays on, and does not wait again.
            self.waits &= !self.playing || link.band.is_waiting();
        }
        self.watch_gaps();
        self.remove_failed();
        self.follow_file();
        self.send(song);
        self.explain_fault(self.fault(), song);
    }

    fn follow_output(&mut self, song: &Song) {
        while let Some(event) = self.output.next_event() {
            match event {
                ControlEvent::Opening => {}
                ControlEvent::Ready(config) => {
                    self.runs_as(config);
                    self.opened(song);
                }
                ControlEvent::Failed(error) => self.failed(&error),
                ControlEvent::Stream(event) => self.follow_stream(event, song),
            }
        }
    }

    fn follow_stream(&mut self, event: AudioEvent, song: &Song) {
        match event {
            AudioEvent::DeviceChanged {
                config,
                rate_change,
            } => {
                self.runs_as(config);
                self.problem = None;
                if let Some(change) = rate_change {
                    self.explain_rate(change);
                }
            }
            AudioEvent::DeviceRateSet(change) => self.explain_rate(change),
            AudioEvent::DeviceLost => self.problem = Some(DEVICE_LOST.into()),
            AudioEvent::Stalled => {
                self.problem = Some("The sound device stopped responding. Trying again.".into());
            }
            AudioEvent::SampleRateChanged(sample_rate) => {
                self.restart(sample_rate, song);
            }
            AudioEvent::RenderPanicked => self.stop_after_fault(),
            AudioEvent::OutputMissing(output) => self.missing = Some(output),
        }
    }

    /// The stream has opened, or moved to another device.
    fn runs_as(&mut self, config: StreamConfig) {
        self.used_frames = Some(config.buffer_frames);
        self.rate = config.sample_rate;
        self.gaps.settle(Instant::now());
    }

    /// Once the song has reached its end, this does what Stop does.
    fn stop_at_end(&mut self, song: &Song) {
        let ended = self.link.as_ref().is_some_and(|link| link.band.has_ended());
        if self.playing && ended {
            self.set_playing(None, song);
        }
    }

    /// Makes the engine again, at this sample rate and with the chosen size of block. It
    /// carries on where the song was. A count-in starts again.
    fn restart(&mut self, sample_rate: u32, song: &Song) {
        // The old stream is over, so this is the last word on whether the song has ended.
        self.stop_at_end(song);
        // While the device is still opening, the place is the one it was asked to start from.
        let waiting = self.opening.as_ref().map(|opening| opening.from);
        let place = waiting.or_else(|| self.reached()).unwrap_or(0);
        self.count = self.count_left().map_or(0, |_| self.count);
        self.close();
        self.start(sample_rate, place, song);
    }

    /// Tells the user that the device was switched to another sample rate.
    fn explain_rate(&mut self, change: RateChange) {
        self.notice = Some((rate_message(change), Instant::now() + NOTICE_TIME));
    }

    /// Opens the sound device if needed, which can take a few seconds.
    fn open(&mut self, song: &Song) {
        self.open_at(0, song);
    }

    /// If the device is closed and the song should be playing, it starts from this tick.
    fn open_at(&mut self, from: i64, song: &Song) {
        self.last_use = Some(Instant::now());
        self.dozing = false;
        if self.link.is_none() && self.opening.is_none() && !self.quitting {
            self.start(SAMPLE_RATE, from, song);
        }
    }

    /// Asks for the sound device to be opened. News of it comes to [`update`](Self::update).
    /// If the song should be playing then, it carries on from `place`.
    fn start(&mut self, sample_rate: u32, place: i64, song: &Song) {
        // What was played while nobody listened must not be heard late.
        self.discard_midi();
        self.rate = sample_rate;
        // So that a note which ends before the device is open still has somewhere to go.
        self.route(song);
        let (sender, bands) = channel();
        self.opening = Some(Opening {
            since: Instant::now(),
            bands,
            from: place,
            sample_rate,
        });
        self.rate = sample_rate;
        let config = StreamConfig {
            sample_rate,
            buffer_frames: self.frames,
        };
        self.output
            .start(config, make_render(sender, self.crew.clone()));
        // An output that has nothing to wait for is ready now.
        self.follow_output(song);
    }

    /// The sound device is open.
    fn opened(&mut self, song: &Song) {
        // Earlier ones were for a sample rate that the device refused.
        let Some(opening) = self.opening.take() else {
            return;
        };
        let Some(mut band) = opening.bands.try_iter().last() else {
            return;
        };
        self.problem = None;
        band.set_metronome(self.clicks_with_song());
        band.set_click_gain(self.clicks.level);
        band.set_click_pattern(self.clicks.pattern);
        band.set_speed(f64::from(self.speed) / 100.0);
        band.hear(self.midi[0].keeper.starts());
        band.set_solo_pads(self.solo_pads.clone());
        band.watch_levels(self.watched);
        band.set_file_volume(self.file_volume);
        band.set_open_ended(self.open_ended);
        // A new engine has no players yet, so there is nothing to refuse it.
        let _ = band.set_rubbing(self.rubbing);
        band.set_solo(self.solo.clone());
        band.set_pedals(self.pedals.clone());
        if let Some((id, track, pitch, velocity)) = self.unsent_audition.take() {
            band.audition(id, track, pitch, velocity);
        }
        if self.playing && self.waits {
            band.start_on_note(opening.from);
        } else if self.playing {
            band.count_in(opening.from, self.count);
        }
        self.link = Some(Link {
            band,
            midi: vec![Lent::default(); routing::SLOTS],
            from: opening.from,
            sample_rate: opening.sample_rate,
            left: None,
            unsent: true,
            fresh: true,
            another_song: false,
            change_of: None,
        });
        self.follow_change(song);
        self.start_file();
        self.send(song);
    }

    /// The sound device could not be opened.
    fn failed(&mut self, error: &AudioError) {
        self.playing = false;
        self.forget_engine();
        // Otherwise it would try again at once.
        self.discard_midi();
        self.problem = Some(format!("No sound: {error}."));
    }

    /// Stops the sound and gives the device back, which can take a few seconds. Nothing
    /// opens it again. Calling this twice does nothing more.
    pub fn shutdown(&mut self) {
        self.quitting = true;
        self.playing = false;
        self.close();
        self.output.shutdown();
    }

    /// Gives the device back, or stops opening it. That happens in the background, and
    /// there is no more news of it.
    fn close(&mut self) {
        if self.link.is_none() && !self.is_opening() {
            return;
        }
        self.output.stop();
        self.follow_phrase();
        // The last few blocks may still be playing. Nothing is being recorded then, unless
        // the sound has already ended or the app is closing, so this misses nothing.
        if let Some(mut link) = self.link.take() {
            self.keep_pedals(&link);
            self.live_news
                .extend(played_news(&mut link.band, self.live_track));
        }
        self.forget_engine();
        // The device has its own sample rate back.
        self.notice = None;
        // The song is tried again when the device next opens.
        self.unplayable = None;
    }

    /// The next engine starts where the pedals were left in this one, unless it has another song.
    fn keep_pedals(&mut self, link: &Link) {
        if !link.another_song {
            self.pedals.clone_from(link.band.pedals());
        }
    }

    /// There is no engine now, so nothing is held or waiting any more.
    fn forget_engine(&mut self) {
        if let Some(link) = self.link.take() {
            self.keep_pedals(&link);
        }
        self.opening = None;
        self.live_news.push_back(LiveNews::Restarted);
        self.live.clear();
        self.unsent_notes.clear();
        self.unsent_midi_ends.clear();
        self.unsent_preview = None;
        self.unsent_audition = None;
        // One that is paused can still carry on in the next engine.
        self.phrase
            .take_if(|phrase| !matches!(phrase.state, PhraseState::Paused));
        self.file = None;
        self.fault = None;
    }

    /// Acts as if nothing has been played for a minute.
    #[cfg(test)]
    pub fn forget_last_use(&mut self) {
        self.pretend_unused_for(Duration::from_secs(60));
    }

    #[cfg(test)]
    pub fn pretend_unused_for(&mut self, time: Duration) {
        self.last_use = Instant::now().checked_sub(time);
    }

    /// Acts as if the device has been opening for this long.
    #[cfg(test)]
    pub fn pretend_opening_for(&mut self, time: Duration) {
        let opening = self.opening.as_mut().expect("it is opening");
        opening.since = Instant::now().checked_sub(time).unwrap();
    }

    #[cfg(test)]
    pub fn output_mut(&mut self) -> &mut O {
        &mut self.output
    }

    /// Acts as if the notice has been shown for long enough.
    #[cfg(test)]
    pub fn finish_notice(&mut self) {
        if let Some((_, until)) = &mut self.notice {
            *until = Instant::now();
        }
    }
}

/// Builds an engine for whatever sample rate the device has. This runs on the thread
/// that owns the output, which also frees the engine. The band goes to the window.
fn make_render(bands: Sender<Band>, crew: Option<Crew>) -> MakeRender {
    Box::new(move |config| {
        let Playback {
            mut engine,
            band,
            clock,
        } = playback_with_workers(
            config.sample_rate,
            config.buffer_frames as usize,
            NEW_INSTRUMENT,
            crew.as_ref().map(Crew::hire).unwrap_or_default(),
        );
        engine.set_alone(Alone {
            clock: now_nanos,
            nanos_per_frame: ALONE * 1e9 / f64::from(config.sample_rate),
        });
        // Nobody wants it if the device is not needed any more.
        let _ = bands.send(band);
        Box::new(move |left, right, time| {
            clock.set(time);
            engine.render(left, right);
        })
    })
}

/// The next news for whoever records live notes on this track. Every track says when it
/// stopped, but only this one's news is in order with its notes.
/// What the band says was played since the last call. Only the live track says that it
/// stopped, because whoever records ends every held note then.
fn played_news(band: &mut Band, live_track: Option<TrackId>) -> impl Iterator<Item = LiveNews> {
    let news = std::iter::from_fn(|| band.next_played()).filter(|(track, played)| {
        !matches!(played, Played::Stopped { .. }) || Some(*track) == live_track
    });
    in_order(news.collect())
        .into_iter()
        .map(|(track, played)| LiveNews::Played(track, played))
}

/// The band tells one track's news after another's. This puts them in the order of the song,
/// so that a stop does not come before what another track played until then. Each track's
/// own news keeps its order.
fn in_order(news: Vec<(TrackId, Played)>) -> Vec<(TrackId, Played)> {
    let mut tracks: Vec<(TrackId, VecDeque<Played>)> = Vec::new();
    for (track, played) in news {
        match tracks.iter_mut().find(|(other, _)| *other == track) {
            Some((_, own)) => own.push_back(played),
            None => tracks.push((track, VecDeque::from([played]))),
        }
    }
    // Ticks since Play. A stop comes after what was played in the same tick, and what has no
    // place can go at once.
    let when = |played: &Played| match played {
        Played::Note { place, .. } => place.map_or((i64::MIN, false), |place| (place.total, false)),
        Played::Stopped { place } => (place.total, true),
    };
    let mut ordered = Vec::new();
    loop {
        let heads = tracks.iter_mut().filter(|(_, own)| !own.is_empty());
        let first = heads.min_by_key(|(_, own)| own.front().map(when));
        let Some((track, own)) = first else {
            return ordered;
        };
        ordered.extend(own.pop_front().map(|played| (*track, played)));
    }
}

/// Short enough for the smallest window.
pub fn rate_message(RateChange { from, to }: RateChange) -> String {
    let khz = |rate| f64::from(rate) / 1000.0;
    format!(
        "Your sound device now runs at {} kHz, not {} kHz. This affects other apps too.",
        khz(to),
        khz(from)
    )
}

/// Controls a pretend device without a thread, so that tests know when things happen.
#[cfg(test)]
pub mod by_hand {
    use std::ops::{Deref, DerefMut};

    use fq_platform::control::{self, Worker};

    use super::*;

    pub struct ByHand<O> {
        control: OutputControl,
        worker: Worker<O>,
        /// While set, the device takes its time over whatever it is asked.
        pub slow: bool,
    }

    impl<O: control::Output> ByHand<O> {
        pub fn new(output: O) -> Self {
            let (control, worker) = OutputControl::by_hand(output);
            Self {
                control,
                worker,
                slow: false,
            }
        }

        /// The control thread does what it was asked and passes news on, unless it is slow.
        pub fn catch_up(&mut self) {
            if !self.slow {
                self.worker.catch_up();
            }
        }
    }

    impl<O: control::Output> Output for ByHand<O> {
        fn start(&mut self, config: StreamConfig, render: MakeRender) {
            self.control.start(config, render);
            self.catch_up();
        }

        fn stop(&mut self) {
            self.control.stop();
            self.catch_up();
        }

        fn choose(&mut self, output: Option<OutputId>) {
            self.control.choose(output);
            self.catch_up();
        }

        fn next_event(&mut self) -> Option<ControlEvent> {
            self.catch_up();
            self.control.next_event()
        }

        fn stats(&self) -> StreamStats {
            self.control.stats()
        }

        /// This waits for a slow device.
        fn shutdown(&mut self) {
            self.control.stop();
            self.worker.catch_up();
        }
    }

    /// The pretend device.
    impl<O: control::Output> Deref for ByHand<O> {
        type Target = O;

        fn deref(&self) -> &O {
            self.worker.output()
        }
    }

    impl<O: control::Output> DerefMut for ByHand<O> {
        fn deref_mut(&mut self) -> &mut O {
            self.worker.output_mut()
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn what_is_heard_is_behind_by_what_effects_hold_back() {
        let tempo = super::Tempo::new(120.0).unwrap();
        let bar = super::bar_start(1);
        assert_eq!(super::heard(bar, 0, 48_000, tempo), bar);
        // Half a second is a beat.
        assert_eq!(super::heard(bar, 24_000, 48_000, tempo), bar / 4 * 3);
        assert_eq!(super::heard(0, 24_000, 48_000, tempo), 0);
    }

    use fq_devices::synth::Synth;
    use std::{
        cell::RefCell,
        rc::Rc,
        sync::{Arc, Mutex},
        thread,
    };

    use super::fragile::BROKEN;
    use fq_engine::player::PatternError;
    use fq_model::{ClipTimes, Command, ControlId, LoopRange, Note, Track};
    use fq_platform::audio::{AudioOutput, RenderFn};
    use fq_platform::{control, outputs::OutputId};
    use fq_time::bar_start;

    use super::{by_hand::ByHand, *};

    /// An output that takes anything, and only plays when a test says so. It counts how
    /// often it was stopped.
    #[derive(Default)]
    struct Deaf(Vec<AudioEvent>, Option<RenderFn>, usize);

    impl Deaf {
        /// Plays one block.
        fn play(&mut self) {
            let (mut left, mut right) = ([0.0; 64], [0.0; 64]);
            self.1.as_mut().unwrap()(&mut left, &mut right, 0);
        }
    }

    impl AudioOutput for Deaf {
        fn start(
            &mut self,
            config: StreamConfig,
            render: RenderFn,
        ) -> Result<StreamConfig, AudioError> {
            self.1 = Some(render);
            Ok(config)
        }

        fn stop(&mut self) {
            self.1 = None;
            self.2 += 1;
        }

        fn stats(&self) -> StreamStats {
            StreamStats::default()
        }

        fn choose(&mut self, _: Option<OutputId>) {}
    }

    impl control::Output for Deaf {
        fn next_event(&mut self) -> Option<AudioEvent> {
            self.0.pop()
        }
    }

    /// An output whose sound can be recorded.
    #[derive(Clone, Default)]
    struct Recorder(Rc<RefCell<Option<RenderFn>>>);

    impl AudioOutput for Recorder {
        fn start(&mut self, c: StreamConfig, render: RenderFn) -> Result<StreamConfig, AudioError> {
            *self.0.borrow_mut() = Some(render);
            Ok(c)
        }

        fn stop(&mut self) {}

        fn stats(&self) -> StreamStats {
            StreamStats::default()
        }

        fn choose(&mut self, _: Option<OutputId>) {}
    }

    impl control::Output for Recorder {
        fn next_event(&mut self) -> Option<AudioEvent> {
            None
        }
    }

    impl Recorder {
        fn record(&self, blocks: usize) -> (Vec<f32>, Vec<f32>) {
            let (mut left, mut right) = (vec![0.0; blocks * 256], vec![0.0; blocks * 256]);
            let mut render = self.0.borrow_mut();
            for (left, right) in left.chunks_mut(256).zip(right.chunks_mut(256)) {
                render.as_mut().unwrap()(left, right, 0);
            }
            (left, right)
        }
    }

    fn set(song: &mut Song, id: u32, value: Option<f32>) {
        let synth = song.tracks().next().unwrap().1.instrument().0;
        let set = Command::SetControl(synth, ControlId(id), value);
        song.apply(set).unwrap();
    }

    /// A song with one long note and the sound of a preset.
    fn song(preset: usize) -> Song {
        let mut song = Song::default();
        let note = Note {
            pitch: 60,
            start: 0,
            length: song.loop_length(),
            velocity: 100,
        };
        let clip = song.tracks().next().unwrap().1.clips().next().unwrap().0;
        let add = Command::AddNote(clip, song.new_note_id(), note);
        song.apply(add).unwrap();
        for (id, value) in fq_devices::presets::PRESETS[preset].values {
            set(&mut song, id.0, Some(*value));
        }
        song
    }

    #[test]
    fn playing_sounds_the_same_as_a_file_would() {
        for preset in 0..3 {
            let song = song(preset);
            let output = Recorder::default();
            let mut sound = Sound::new(ByHand::new(output.clone()));
            sound.set_playing(Some(0), &song);
            let synth = |_, _: &Track| Box::new(Synth::new()) as _;
            let expected = fq_compiler::render_offline(
                &song,
                &Sounds::default(),
                0,
                synth,
                48_000,
                256,
                25_600,
            );
            assert!(output.record(100) == expected.unwrap(), "preset {preset}");
        }
    }

    /// As `ByHand`, with threads to share the work.
    struct Helped(ByHand<Recorder>, AudioGroup);

    impl Output for Helped {
        fn start(&mut self, config: StreamConfig, render: MakeRender) {
            self.0.start(config, render);
            self.1.open(config);
        }

        fn stop(&mut self) {
            self.1.close();
            self.0.stop();
        }

        fn choose(&mut self, output: Option<OutputId>) {
            self.0.choose(output);
        }

        fn next_event(&mut self) -> Option<ControlEvent> {
            self.0.next_event()
        }

        fn stats(&self) -> StreamStats {
            self.0.stats()
        }

        fn shutdown(&mut self) {
            self.0.shutdown();
        }

        fn group(&self) -> Option<&AudioGroup> {
            Some(&self.1)
        }
    }

    #[test]
    fn each_engine_has_threads_to_help_it_and_sounds_the_same() {
        let song = song(1);
        let alone = Recorder::default();
        let mut sound = Sound::new(ByHand::new(alone.clone()));
        sound.set_playing(Some(0), &song);
        let expected = alone.record(100);

        let output = Recorder::default();
        let helped = Helped(ByHand::new(output.clone()), AudioGroup::default());
        let mut sound = Sound::new(helped);
        let crew = sound.crew.clone().unwrap();
        assert_eq!(crew.running(), 0);
        for _ in 0..2 {
            sound.set_playing(Some(0), &song);
            assert_eq!(crew.running(), fq_platform::audio_group::most_helpers());
            assert!(output.record(100) == expected);
            sound.close();
            // The real output frees the engine when it stops, and this one keeps it.
            *output.0.borrow_mut() = None;
            let start = Instant::now();
            while crew.running() > 0 {
                assert!(start.elapsed() < Duration::from_secs(60));
                thread::yield_now();
            }
        }
    }

    /// The real sound device, which gets silence instead of the song.
    struct Hushed(OutputControl, bool);

    impl Output for Hushed {
        fn start(&mut self, config: StreamConfig, mut render: MakeRender) {
            let hushed = move |config| {
                let mut render = render(config);
                Box::new(move |left: &mut [f32], right: &mut [f32], time| {
                    render(left, right, time);
                    left.fill(0.0);
                    right.fill(0.0);
                }) as RenderFn
            };
            self.0.start(config, Box::new(hushed));
        }

        fn stop(&mut self) {
            self.0.stop();
        }

        fn choose(&mut self, output: Option<OutputId>) {
            self.0.choose(output);
        }

        fn next_event(&mut self) -> Option<ControlEvent> {
            self.0.next_event()
        }

        fn stats(&self) -> StreamStats {
            self.0.stats()
        }

        fn shutdown(&mut self) {
            self.0.shutdown();
        }

        fn group(&self) -> Option<&AudioGroup> {
            self.1.then(|| self.0.group())
        }
    }

    /// Plays a song on the sound device for a minute, without a window or a sound. Run it on
    /// its own, on a Mac that does nothing else, and compare what the process used:
    ///
    /// ```bash
    /// cargo test --release -p fq-app --no-run
    /// FQ_SONG=small FQ_WORKERS=yes /usr/bin/time -l <the test program> \
    ///     a_minute_of_sound --ignored --nocapture
    /// ```
    ///
    /// `FQ_SONG` is `small` (the starter song), `large` (as many tracks as a song can have,
    /// each with a compressor and an equaliser) or `stopped` (the same, stopped at once).
    /// `FQ_WORKERS=no` is how the app was before it had workers. `FQ_SECONDS` is 60 unless
    /// given.
    #[test]
    #[ignore = "a measurement, which needs a sound device"]
    fn a_minute_of_sound() {
        let setting = |name| std::env::var(name).unwrap_or_default();
        let kind = setting("FQ_SONG");
        let song = match kind.as_str() {
            "small" => crate::starter::song(),
            "large" | "stopped" => full_song(),
            _ => panic!("FQ_SONG must be small, large or stopped"),
        };
        let workers = setting("FQ_WORKERS") != "no";
        let seconds = setting("FQ_SECONDS").parse().unwrap_or(60);
        let control = OutputControl::new(fq_platform::audio::SystemOutput::new());
        let mut sound = Sound::new(Hushed(control, workers));
        sound.set_playing(Some(0), &song);
        let start = Instant::now();
        while !sound.is_open() {
            assert!(start.elapsed() < Duration::from_secs(20), "no sound device");
            thread::sleep(Duration::from_millis(10));
            sound.update(&song);
        }
        if kind == "stopped" {
            sound.set_playing(None, &song);
            // So that it stays open.
            sound.set_ready(true, &song);
        }
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(seconds) {
            thread::sleep(Duration::from_millis(100));
            sound.update(&song);
        }
        assert!(sound.is_open());
        assert_eq!(sound.is_playing(), kind != "stopped");
        println!("{kind}, workers {workers}: {:?}", sound.output.stats());
        sound.shutdown();
    }

    /// Each track holds a chord of four notes.
    fn full_song() -> Song {
        let mut song = Song::default();
        while song.tracks().count() < Song::MOST_TRACKS {
            let (id, clip) = (song.new_track_id(), song.new_clip_id());
            let times = ClipTimes::new(0, song.loop_length());
            let track = Track::new(song.new_track_info(), song.new_device_id())
                .with_clip(clip, fq_model::Clip::new(times));
            song.apply(Command::AddTrack(id, usize::MAX, Box::new(track)))
                .unwrap();
            for pitch in [0, 4, 7, 12] {
                let note = Note {
                    pitch: 40 + pitch,
                    velocity: 100,
                    start: 0,
                    length: song.loop_length(),
                };
                let add = Command::AddNote(clip, song.new_note_id(), note);
                song.apply(add).unwrap();
            }
            for kind in [fq_devices::compressor::ID, fq_devices::equaliser::ID] {
                let effect = Box::new(Effect::new(kind));
                let chain = fq_model::Chain::Track(id);
                let add = Command::AddEffect(chain, song.new_device_id(), 0, effect);
                song.apply(add).unwrap();
            }
        }
        let loop_range = LoopRange {
            on: true,
            ..song.loop_range()
        };
        song.apply(Command::SetLoop(loop_range)).unwrap();
        song
    }

    #[test]
    fn a_new_device_gets_the_metronome() {
        let song = Song::default();
        let output = Recorder::default();
        let mut sound = Sound::new(ByHand::new(output.clone()));
        sound.set_metronome(true, &song);
        assert!(!sound.is_open());
        sound.set_playing(Some(0), &song);
        let first = output.record(100);
        assert!(first.0.iter().any(|sample| *sample > 0.2));
        sound.close();
        sound.set_playing(Some(0), &song);
        assert!(output.record(100) == first);
        sound.set_metronome(false, &song);
        sound.close();
        sound.set_playing(Some(0), &song);
        assert!(output.record(100).0.iter().all(|sample| *sample == 0.0));
    }

    #[test]
    fn every_change_arrives_in_the_end_even_if_the_player_is_busy() {
        let output = Recorder::default();
        let mut sound = Sound::new(ByHand::new(output.clone()));
        let mut song = song(1);
        sound.set_playing(Some(0), &song);
        output.record(1);
        // Far more than fits in one block.
        for i in 0..500 {
            set(&mut song, 1 + i % 6, Some((i % 50) as f32 + 1.0));
            sound.song_changed(&song);
        }
        assert!(sound.link.as_ref().unwrap().unsent);
        output.record(1);
        sound.update(&song);
        assert!(!sound.link.as_ref().unwrap().unsent);
        assert!(sound.is_playing());
    }

    #[test]
    fn a_new_device_gets_the_whole_sound() {
        let song = song(2);
        let output = Recorder::default();
        let mut sound = Sound::new(ByHand::new(output.clone()));
        sound.set_playing(Some(0), &song);
        let first = output.record(100);
        sound.close();
        sound.set_playing(Some(0), &song);
        assert!(output.record(100) == first);
    }

    fn live(key: u64, action: LiveAction) -> LiveNote {
        LiveNote {
            key: LiveKey(key),
            time_nanos: 0,
            action,
        }
    }

    const START: LiveAction = LiveAction::Start {
        pitch: 60,
        velocity: 100,
    };

    /// The actions that were played, and `None` for each new engine.
    fn news(sound: &mut Sound<ByHand<Deaf>>) -> Vec<Option<(u64, LiveAction)>> {
        std::iter::from_fn(|| sound.next_live_news())
            .map(|news| match news {
                LiveNews::Played(_, Played::Note { note, .. }) => Some((note.key.0, note.action)),
                LiveNews::Played(_, played) => panic!("{played:?}"),
                LiveNews::Restarted => None,
            })
            .collect()
    }

    #[test]
    fn the_end_of_a_live_note_survives_a_full_queue() {
        let song = Song::default();
        let mut sound = Sound::new(ByHand::new(Deaf::default()));
        assert!(sound.play_live(live(1, START), &song));
        assert!(sound.play_live(live(2, START), &song));
        sound.output.play();
        // Nothing is rendered, so the queue fills up.
        let track = sound.chosen_track(&song).unwrap();
        let band = &mut sound.link.as_mut().unwrap().band;
        while band.preview(track, 60, 1).is_ok() {}
        for key in [2, 1] {
            assert!(sound.play_live(live(key, LiveAction::End), &song));
        }
        assert!(!sound.play_live(live(3, START), &song), "there is no room");
        sound.output.play();
        sound.update(&song);
        assert!(sound.play_live(live(4, START), &song));
        sound.output.play();
        let end = LiveAction::End;
        let expected = [(1, START), (2, START), (2, end), (1, end), (4, START)];
        assert_eq!(news(&mut sound), expected.map(Some));
        // This one never started, so there is nothing to end.
        assert!(!sound.play_live(live(3, end), &song));
    }

    #[test]
    fn a_new_engine_forgets_held_notes_after_the_last_news() {
        let song = Song::default();
        for event in [
            AudioEvent::SampleRateChanged(44_100),
            AudioEvent::RenderPanicked,
        ] {
            let mut sound = Sound::new(ByHand::new(Deaf::default()));
            sound.play_live(live(1, START), &song);
            sound.output.play();
            sound.output.0.push(event);
            sound.update(&song);
            assert!(!sound.play_live(live(1, LiveAction::End), &song));
            assert!(sound.play_live(live(2, START), &song));
            sound.output.play();
            let expected = [Some((1, START)), None, Some((2, START))];
            assert_eq!(news(&mut sound), expected);
        }
    }

    /// An output whose device reports impossible settings until it is mended.
    #[derive(Default)]
    struct Broken {
        mended: bool,
        starts: usize,
    }

    impl AudioOutput for Broken {
        fn start(&mut self, c: StreamConfig, _: RenderFn) -> Result<StreamConfig, AudioError> {
            self.starts += 1;
            self.mended
                .then_some(c)
                .ok_or(AudioError::ImplausibleDevice)
        }

        fn stop(&mut self) {}

        fn stats(&self) -> StreamStats {
            StreamStats::default()
        }

        fn choose(&mut self, _: Option<OutputId>) {}
    }

    impl control::Output for Broken {
        fn next_event(&mut self) -> Option<AudioEvent> {
            None
        }
    }

    #[test]
    fn a_device_with_impossible_settings_is_explained_and_tried_again() {
        let song = Song::default();
        let mut sound = Sound::new(ByHand::new(Broken::default()));
        for starts in 1..=2 {
            sound.set_playing(Some(0), &song);
            sound.update(&song);
            let explained = "No sound: the sound device reports settings that Echea cannot use.";
            assert_eq!(sound.message(), Some(explained));
            assert!(!sound.is_playing());
            assert_eq!(sound.output.starts, starts);
        }
        sound.output.mended = true;
        sound.set_playing(Some(0), &song);
        assert_eq!(sound.message(), None);
        assert!(sound.is_playing());
    }

    #[test]
    fn shutting_down_stops_the_output() {
        let song = Song::default();
        let mut sound = Sound::new(ByHand::new(Deaf::default()));
        sound.set_playing(Some(0), &song);
        for _ in 0..2 {
            sound.shutdown();
            assert_eq!(sound.output.2, 1);
            assert!(sound.output.1.is_none());
            assert!(!sound.is_playing() && !sound.is_open());
        }
    }

    #[test]
    fn the_device_stays_open_while_someone_may_play() {
        let song = Song::default();
        let mut sound = Sound::new(ByHand::new(Deaf::default()));
        let wait = |sound: &mut Sound<ByHand<Deaf>>| {
            sound.forget_last_use();
            sound.update(&song);
            sound.is_open()
        };
        sound.set_ready(true, &song);
        assert!(wait(&mut sound));
        sound.play_live(live(1, START), &song);
        sound.set_ready(false, &song);
        assert!(wait(&mut sound), "a note is held");
        sound.play_live(live(1, LiveAction::End), &song);
        assert!(!wait(&mut sound));
    }

    #[test]
    fn a_change_that_cannot_be_played_is_explained_until_one_can() {
        let song = Song::default();
        let (track, _) = song.tracks().next().unwrap();
        let mut sound = Sound::new(ByHand::new(Deaf::default()));
        sound.set_playing(Some(0), &song);
        assert_eq!(sound.message(), None);
        // No song that commands can make is refused, so this pretends that one was.
        let refuse = |sound: &mut Sound<ByHand<Deaf>>| {
            let error = PatternError::BadTiming;
            sound.updated(Err(TrackError { track, error }), &song);
        };
        refuse(&mut sound);
        let refused = "This change to Track 1 could not be played: the loop is too short, or \
                       its timing makes no sense.";
        assert_eq!(sound.message(), Some(refused));
        // It is not tried again, and the loop goes on.
        assert!(!sound.link.as_ref().unwrap().unsent);
        assert!(sound.is_playing());
        sound.update(&song);
        assert_eq!(sound.message(), Some(refused));

        // It hides nothing about the sound device, and clears nothing either.
        sound.output.0.push(AudioEvent::DeviceLost);
        sound.update(&song);
        let lost = sound.message().unwrap().to_owned();
        assert!(lost.contains("disconnected"), "{lost}");
        refuse(&mut sound);
        assert_eq!(sound.message(), Some(&*lost));
        sound.song_changed(&song);
        assert_eq!(sound.message(), Some(&*lost));
        sound.problem = None;
        assert_eq!(sound.message(), None);

        // The next change that can be played clears it.
        refuse(&mut sound);
        assert_eq!(sound.message(), Some(refused));
        sound.song_changed(&song);
        assert_eq!(sound.message(), None);
    }

    /// Adds a track before the others, which makes it the chosen one.
    fn add_track(song: &mut Song) -> TrackId {
        let id = song.new_track_id();
        let info = song.new_track_info();
        let track = Track::new(info, song.new_device_id());
        let add = Command::AddTrack(id, 0, Box::new(track));
        song.apply(add).unwrap();
        id
    }

    #[test]
    fn a_held_note_ends_on_its_own_track_when_another_is_chosen() {
        let mut song = Song::default();
        let mut sound = Sound::new(ByHand::new(Deaf::default()));
        assert!(sound.play_live(live(1, START), &song));
        let old = sound.live_track;
        let new = add_track(&mut song);
        sound.song_changed(&song);
        sound.output.play();
        // Until every key is up, the old one keeps them.
        assert!(sound.play_live(live(2, START), &song));
        assert_eq!(sound.live_track, old);
        for key in [1, 2] {
            assert!(sound.play_live(live(key, LiveAction::End), &song));
        }
        assert!(sound.play_live(live(3, START), &song));
        assert_eq!(sound.live_track, Some(new));
        sound.output.play();
        let end = LiveAction::End;
        let mut heard = news(&mut sound);
        heard.sort_by_key(|news| news.map(|(key, action)| (key, action == end)));
        let expected = [(1, START), (1, end), (2, START), (2, end), (3, START)];
        assert_eq!(heard, expected.map(Some));
    }

    /// The track that has the queue of the chosen track.
    fn midi_track<O: Output>(sound: &Sound<O>) -> Option<TrackId> {
        let chosen = sound.live_track.or(sound.chosen)?;
        let place = sound.slot_of(chosen)?;
        sound.link.as_ref()?.midi[place].track
    }

    fn midi(key: u64, action: LiveAction) -> LiveNote {
        live(MIDI_KEYS.start() + key, action)
    }

    /// Plays and updates until everything has arrived.
    fn settle(sound: &mut Sound<ByHand<Deaf>>, song: &Song) {
        for _ in 0..200 {
            sound.output.play();
            sound.update(song);
        }
    }

    #[test]
    fn midi_notes_move_to_the_chosen_track_and_end_on_the_old_one() {
        let end = LiveAction::End;
        let key = |key| MIDI_KEYS.start() + key;
        // The old track may stay in the song, or go.
        for remove in [false, true] {
            let mut song = Song::default();
            let mut sound = Sound::new(ByHand::new(Deaf::default()));
            let mut sender = sound.take_midi_sender().unwrap();
            sound.open(&song);
            assert!(sound.is_open());
            let old = midi_track(&sound).unwrap();
            sender.send(midi(1, START));
            sound.output.play();
            let new = add_track(&mut song);
            if remove {
                song.apply(Command::RemoveTrack(old)).unwrap();
            }
            sound.song_changed(&song);
            // This arrives as the keyboard moves.
            sender.send(midi(2, START));
            settle(&mut sound, &song);
            assert_eq!(midi_track(&sound), Some(new));
            sender.send(midi(1, end));
            sender.send(midi(2, end));
            sender.send(midi(3, START));
            settle(&mut sound, &song);
            let heard = news(&mut sound);
            let count = |note| heard.iter().filter(|news| **news == Some(note)).count();
            for note in [
                (key(1), START),
                (key(1), end),
                (key(2), START),
                (key(2), end),
            ] {
                assert_eq!(count(note), 1, "{note:?} {heard:?}");
            }
            assert_eq!(count((key(3), START)), 1);
            assert_eq!(heard.len(), 5);
        }
    }

    #[test]
    fn a_waiting_midi_note_does_not_open_the_device_after_quitting() {
        let song = Song::default();
        let mut sound = Sound::new(ByHand::new(Deaf::default()));
        let mut sender = sound.take_midi_sender().unwrap();
        sound.open(&song);
        assert!(sound.is_open());
        sender.send(midi(1, START));
        sound.shutdown();
        sound.update(&song);
        assert!(!sound.is_open());
    }

    fn first(song: &Song) -> TrackId {
        song.tracks().next().unwrap().0
    }

    /// A silent track leaves the engine at once, without fading.
    #[test]
    fn midi_notes_on_a_muted_track_end_when_it_is_removed() {
        let mut song = Song::default();
        let old = first(&song);
        let mut info = song.track(old).unwrap().info().clone();
        info.muted = true;
        song.apply(Command::ChangeTrack(old, info)).unwrap();
        let mut sound = Sound::new(ByHand::new(Deaf::default()));
        let mut sender = sound.take_midi_sender().unwrap();
        sound.open(&song);
        assert!(sound.is_open());
        settle(&mut sound, &song);
        sender.send(midi(1, START));
        settle(&mut sound, &song);
        add_track(&mut song);
        song.apply(Command::RemoveTrack(old)).unwrap();
        sound.song_changed(&song);
        settle(&mut sound, &song);
        let key = MIDI_KEYS.start() + 1;
        let expected = [(key, START), (key, LiveAction::End)];
        assert_eq!(news(&mut sound), expected.map(Some));
    }

    /// Another song can have the same track id with another instrument.
    #[test]
    fn midi_notes_move_to_the_new_instrument_of_a_track() {
        let song = Song::default();
        let id = first(&song);
        let kit = fq_devices::drum_kit::ID;
        let cases = [(kit, false), (kit, true), (Track::SYNTH, true)];
        let cases = cases.into_iter().flat_map(|(kind, opens)| {
            // It has the same instrument only if it is another song.
            [false, true].map(|muted| (kind, opens, muted))
        });
        for (new_kind, opens, muted) in cases {
            let song_with = |kind: &str| {
                let track = song.track(id).unwrap().clone().with_kind(kind);
                let mut song = Song::with_track(id, track).unwrap();
                let mut info = song.track(id).unwrap().info().clone();
                info.muted = muted;
                song.apply(Command::ChangeTrack(id, info)).unwrap();
                song
            };
            let (old, new) = (song_with(Track::SYNTH), song_with(new_kind));
            let mut sound = Sound::new(ByHand::new(Deaf::default()));
            let mut sender = sound.take_midi_sender().unwrap();
            sound.open(&old);
            assert!(sound.is_open());
            settle(&mut sound, &old);
            sender.send(midi(1, START));
            settle(&mut sound, &old);
            if opens {
                sound.start_another_song();
            }
            sound.song_changed(&new);
            // This arrives during the move.
            sender.send(midi(2, START));
            settle(&mut sound, &new);
            for key in [1, 2] {
                sender.send(midi(key, LiveAction::End));
            }
            sender.send(midi(3, START));
            settle(&mut sound, &new);
            assert!(!sound.owes_an_end());
            let (key, end) = (|key| MIDI_KEYS.start() + key, LiveAction::End);
            let heard = news(&mut sound);
            for (k, action) in [(1, START), (1, end), (2, START), (2, end), (3, START)] {
                let note = Some((key(k), action));
                let count = heard.iter().filter(|news| **news == note).count();
                assert_eq!(count, 1, "{note:?} {heard:?}, muted: {muted}");
            }
            assert_eq!((heard.len(), heard[4]), (5, Some((key(3), START))));
        }
    }

    #[test]
    fn a_new_engine_does_not_end_notes_for_the_old_one() {
        let song = Song::default();
        let mut sound = Sound::new(ByHand::new(Deaf::default()));
        sound.open(&song);
        assert!(sound.is_open());
        let band = &mut sound.link.as_mut().unwrap().band;
        while band.preview(first(&song), 60, 1).is_ok() {}
        sound.end_midi(MIDI_KEYS, 0);
        assert!(sound.owes_an_end());
        sound.close();
        sound.open(&song);
        assert!(sound.is_open());
        assert!(!sound.owes_an_end());
    }

    #[test]
    fn midi_notes_stay_with_letters_until_those_are_up() {
        let mut song = Song::default();
        let mut sound = Sound::new(ByHand::new(Deaf::default()));
        sound.play_live(live(1, START), &song);
        let old = sound.live_track;
        let new = add_track(&mut song);
        sound.song_changed(&song);
        settle(&mut sound, &song);
        assert_eq!(midi_track(&sound), old);
        sound.play_live(live(1, LiveAction::End), &song);
        settle(&mut sound, &song);
        assert_eq!(midi_track(&sound), Some(new));
    }

    #[test]
    fn a_stop_comes_after_what_other_tracks_played_before_it() {
        let place = |total| Place {
            tick: total,
            total,
            pass: 0,
        };
        let note = |total| Played::Note {
            note: live(1, START),
            place: Some(place(total)),
        };
        let stopped = Played::Stopped { place: place(30) };
        let [a, b] = [TrackId::new(0), TrackId::new(1)];
        let told = vec![(a, note(10)), (a, stopped), (b, note(20)), (b, note(40))];
        let expected = vec![(a, note(10)), (b, note(20)), (a, stopped), (b, note(40))];
        assert_eq!(in_order(told), expected);
    }

    /// Whoever records would file late notes in the wrong place if another track's news
    /// came first.
    #[test]
    fn only_the_live_track_says_that_it_stopped() {
        let mut song = Song::default();
        add_track(&mut song);
        let mut sound = Sound::new(ByHand::new(Deaf::default()));
        sound.set_playing(Some(0), &song);
        sound.output.play();
        sound.play_live(live(1, START), &song);
        sound.output.play();
        sound.play_live(live(1, LiveAction::End), &song);
        sound.set_playing(None, &song);
        sound.output.play();
        let news: Vec<_> = std::iter::from_fn(|| sound.next_live_news()).collect();
        assert_eq!(news.len(), 3, "{news:?}");
        assert!(matches!(
            news[2],
            LiveNews::Played(_, Played::Stopped { .. })
        ));
    }

    #[test]
    fn every_track_is_heard_and_counts_from_the_same_play() {
        let mut song = song(1);
        let output = Recorder::default();
        let mut sound = Sound::new(ByHand::new(output.clone()));
        assert_eq!(sound.position(), None);
        sound.set_playing(Some(0), &song);
        output.record(400);
        // A track that is added joins the others.
        add_track(&mut song);
        sound.song_changed(&song);
        output.record(500);
        sound.update(&song);
        // 230,400 samples are 9.6 quarter notes, and a loop has 8.
        let total = fq_time::TICKS_PER_QUARTER * 96 / 10;
        assert_eq!(sound.position(), Some(total - song.loop_length()));
        sound.play_live(live(1, START), &song);
        output.record(1);
        match sound.next_live_news() {
            Some(LiveNews::Played(_, Played::Note { place, .. })) => {
                assert_eq!(place.unwrap().total, total);
            }
            other => panic!("{other:?}"),
        }
    }

    /// With a device that takes its time until `slow` is unset.
    fn slow_sound() -> Sound<ByHand<Deaf>> {
        let mut sound = Sound::new(ByHand::new(Deaf::default()));
        sound.output.slow = true;
        sound
    }

    #[test]
    fn what_is_played_while_the_device_opens_is_heard_in_order() {
        let song = Song::default();
        let mut sound = slow_sound();
        let mut sender = sound.take_midi_sender().unwrap();
        assert!(sound.play_live(live(1, START), &song));
        assert!(sound.is_opening() && !sound.is_open());
        sender.send(midi(1, START));
        sound.set_playing(Some(0), &song);
        assert!(sound.play_live(live(1, LiveAction::End), &song));
        assert!(sound.play_live(live(2, START), &song));
        sound.set_playing(None, &song);
        sound.set_playing(Some(0), &song);
        // Nothing is lost by looking in the meantime.
        sound.update(&song);
        assert!(sound.is_playing() && !sound.is_open());
        assert_eq!(news(&mut sound), []);

        sound.output.slow = false;
        sound.update(&song);
        assert!(sound.is_open() && !sound.is_opening());
        settle(&mut sound, &song);
        let end = LiveAction::End;
        let (midi_key, heard) = (MIDI_KEYS.start() + 1, news(&mut sound));
        let letters: Vec<_> = heard.iter().flatten().filter(|n| n.0 < 10).collect();
        assert_eq!(letters, [&(1, START), &(1, end), &(2, START)]);
        assert!(heard.contains(&Some((midi_key, START))), "{heard:?}");
        assert_eq!(heard.len(), 4);
        assert!(sound.position().is_some());
        // They are held as usual.
        assert!(sound.play_live(live(2, end), &song));
        sender.send(midi(1, end));
        settle(&mut sound, &song);
        assert_eq!(news(&mut sound).len(), 2);
    }

    #[test]
    fn notes_wait_until_a_new_engine_has_the_song() {
        let song = Song::default();
        let mut sound = Sound::new(ByHand::new(Deaf::default()));
        sound.open(&song);
        // As if it had no room for the whole song at first.
        let link = sound.link.as_mut().unwrap();
        (link.fresh, link.unsent) = (true, true);
        assert!(sound.play_live(live(1, START), &song));
        sound.output.play();
        assert_eq!(news(&mut sound), []);
        assert!(sound.owes_an_end(), "it needs another update soon");
        settle(&mut sound, &song);
        assert_eq!(news(&mut sound), [Some((1, START))]);
    }

    /// The key that comes up may be lost, or its keyboard may be unplugged.
    #[test]
    fn midi_notes_can_be_ended_while_the_device_opens() {
        let song = Song::default();
        let mut sound = slow_sound();
        let mut sender = sound.take_midi_sender().unwrap();
        sound.set_ready(true, &song);
        sender.send(midi(1, START));
        sound.end_midi(MIDI_KEYS, now_nanos());
        sound.output.slow = false;
        sound.update(&song);
        settle(&mut sound, &song);
        let key = MIDI_KEYS.start() + 1;
        let expected = [(key, START), (key, LiveAction::End)];
        assert_eq!(news(&mut sound), expected.map(Some));
    }

    #[test]
    fn only_the_last_preview_waits_for_the_device() {
        let song = song(0);
        let peak = |previews: usize| {
            let output = Recorder::default();
            let mut sound = Sound::new(ByHand::new(output.clone()));
            sound.output.slow = true;
            for _ in 0..previews {
                sound.preview(60, 100, &song);
            }
            sound.output.slow = false;
            sound.update(&song);
            let (left, _) = output.record(20);
            left.into_iter().fold(0.0, |peak: f32, s| peak.max(s.abs()))
        };
        assert!(peak(1) > 0.01);
        assert_eq!(peak(20), peak(1));
    }

    #[test]
    fn stopping_before_the_device_opens_leaves_it_closed() {
        let song = Song::default();
        let mut sound = slow_sound();
        for _ in 0..5 {
            sound.set_playing(Some(0), &song);
            sound.set_playing(None, &song);
        }
        assert!(!sound.is_opening());
        sound.output.slow = false;
        sound.update(&song);
        assert!(!sound.is_open() && sound.output.1.is_none());

        // Unless someone may play at any moment.
        sound.output.slow = true;
        sound.set_ready(true, &song);
        sound.set_playing(Some(0), &song);
        sound.set_playing(None, &song);
        sound.output.slow = false;
        sound.update(&song);
        assert!(sound.is_open() && !sound.is_playing());
    }

    #[test]
    fn a_failure_forgets_what_was_waiting_and_the_next_note_tries_again() {
        let song = Song::default();
        let mut sound = Sound::new(ByHand::new(Broken::default()));
        let mut sender = sound.take_midi_sender().unwrap();
        sound.output.slow = true;
        sound.set_playing(Some(0), &song);
        assert!(sound.play_live(live(1, START), &song));
        sender.send(midi(1, START));
        sound.output.slow = false;
        for _ in 0..3 {
            sound.update(&song);
        }
        assert_eq!(sound.output.starts, 1, "only a new note tries again");
        assert!(!sound.is_playing() && !sound.is_opening());
        assert!(sound.message().unwrap().starts_with("No sound: "));
        assert_eq!(sound.next_live_news(), Some(LiveNews::Restarted));
        assert!(!sound.play_live(live(1, LiveAction::End), &song));
        assert!(!sound.owes_an_end());
        sender.send(midi(2, START));
        sound.update(&song);
        assert_eq!(sound.output.starts, 2);
    }

    #[test]
    fn a_note_on_a_track_that_goes_while_the_device_opens_holds_nothing_up() {
        let mut song = Song::default();
        let old = first(&song);
        let mut sound = slow_sound();
        sound.play_live(live(1, START), &song);
        add_track(&mut song);
        song.apply(Command::RemoveTrack(old)).unwrap();
        sound.song_changed(&song);
        sound.output.slow = false;
        sound.update(&song);
        settle(&mut sound, &song);
        assert!(!sound.owes_an_end());
        assert!(sound.play_live(live(2, START), &song));
        settle(&mut sound, &song);
        assert_eq!(news(&mut sound), [Some((2, START))]);
    }

    #[test]
    fn nothing_opens_the_device_after_quitting() {
        let song = Song::default();
        for opening in [false, true] {
            let mut sound = slow_sound();
            sound.set_ready(true, &song);
            sound.output.slow = opening;
            sound.update(&song);
            assert_eq!(sound.is_opening(), opening);
            sound.shutdown();
            sound.output.slow = false;
            sound.set_playing(Some(0), &song);
            sound.play_live(live(1, START), &song);
            sound.stay_ready(&song);
            sound.update(&song);
            assert!(!sound.is_open() && !sound.is_opening() && !sound.is_playing());
            assert!(sound.output.1.is_none());
        }
    }

    /// A device on the real control thread that takes two seconds to open or close.
    struct TwoSeconds(Arc<Mutex<Vec<&'static str>>>);

    impl AudioOutput for TwoSeconds {
        fn start(&mut self, c: StreamConfig, _: RenderFn) -> Result<StreamConfig, AudioError> {
            thread::sleep(Duration::from_secs(2));
            self.0.lock().unwrap().push("open");
            Ok(c)
        }

        fn stop(&mut self) {
            thread::sleep(Duration::from_secs(2));
            self.0.lock().unwrap().push("closed");
        }

        fn stats(&self) -> StreamStats {
            StreamStats::default()
        }

        fn choose(&mut self, _: Option<OutputId>) {}
    }

    impl control::Output for TwoSeconds {
        fn next_event(&mut self) -> Option<AudioEvent> {
            None
        }
    }

    #[test]
    fn a_slow_device_holds_up_nothing_but_quitting() {
        type Call = fn(&mut Sound<OutputControl>, &Song);
        let calls: [Call; 7] = [
            |sound, song| sound.set_playing(Some(0), song),
            |sound, song| _ = sound.play_live(live(1, START), song),
            |sound, song| _ = sound.play_live(live(1, LiveAction::End), song),
            |sound, song| sound.preview(60, 1, song),
            |sound, song| sound.song_changed(song),
            |sound, song| sound.update(song),
            |sound, song| sound.set_playing(None, song),
        ];
        let song = Song::default();
        let done = Arc::default();
        let mut sound = Sound::new(OutputControl::new(TwoSeconds(Arc::clone(&done))));
        // The fastest of a few rounds, because a busy computer can pause this thread at any
        // moment. A call that waited for the device would be slow every time.
        let mut fastest = [Duration::MAX; 7];
        for _ in 0..5 {
            for (call, fastest) in calls.iter().zip(&mut fastest) {
                let start = Instant::now();
                call(&mut sound, &song);
                *fastest = start.elapsed().min(*fastest);
            }
            thread::sleep(Duration::from_millis(20));
        }
        println!("each call at its fastest: {fastest:?}");
        let limit = Duration::from_millis(1);
        assert!(fastest.iter().all(|time| *time < limit), "{fastest:?}");
        assert!(done.lock().unwrap().is_empty(), "it was opening all along");
        sound.set_playing(Some(0), &song);
        sound.shutdown();
        assert_eq!(*done.lock().unwrap(), ["open", "closed"]);
    }

    #[test]
    fn a_sound_device_that_gives_up_is_a_failure_even_after_it_opened() {
        /// Works until it is asked for news.
        struct Faulty;
        impl AudioOutput for Faulty {
            fn start(&mut self, c: StreamConfig, _: RenderFn) -> Result<StreamConfig, AudioError> {
                Ok(c)
            }

            fn stop(&mut self) {}

            fn stats(&self) -> StreamStats {
                StreamStats::default()
            }

            fn choose(&mut self, _: Option<OutputId>) {}
        }
        impl control::Output for Faulty {
            fn next_event(&mut self) -> Option<AudioEvent> {
                panic!("on purpose")
            }
        }

        let song = Song::default();
        let mut sound = Sound::new(OutputControl::new(Faulty));
        sound.set_playing(Some(0), &song);
        let end = Instant::now() + Duration::from_secs(20);
        while sound.is_playing() && Instant::now() < end {
            sound.update(&song);
            thread::sleep(Duration::from_millis(1));
        }
        assert!(!sound.is_playing() && !sound.is_open());
        assert!(sound.message().unwrap().starts_with("No sound: "));
    }

    /// A song of eight bars, which loops bars 3 to 5 if `on`.
    fn long_song(on: bool) -> Song {
        let mut song = Song::default();
        let (track, _) = song.tracks().next().unwrap();
        let clip = song.first_clip(track).unwrap().0;
        let times = ClipTimes::new(0, bar_start(8));
        let range = LoopRange {
            start: bar_start(2),
            length: bar_start(3),
            on,
        };
        for command in [
            Command::ChangeClip(clip, track, times),
            Command::SetLoop(range),
        ] {
            song.apply(command).unwrap();
        }
        song
    }

    #[test]
    fn a_new_sample_rate_carries_on_from_the_same_place() {
        // A bar lasts 96,000 samples at 48 kHz, and a block here has 64.
        let blocks = |bars: f64| (bars * 1_500.0) as usize;
        for (on, bars, place) in [(false, 6.5, 6.5), (true, 1.5, 1.5), (true, 9.25, 3.25)] {
            let song = long_song(on);
            let mut sound = Sound::new(ByHand::new(Deaf::default()));
            sound.set_playing(Some(0), &song);
            for _ in 0..blocks(bars) {
                sound.output.play();
            }
            let place = (place * bar_start(1) as f64) as i64;
            assert_eq!(sound.position(), Some(place));
            sound.output.0.push(AudioEvent::SampleRateChanged(24_000));
            sound.update(&song);
            assert!(sound.is_playing());
            // Half a bar later, at half the rate.
            for _ in 0..blocks(0.25) {
                sound.output.play();
            }
            let now = sound.position().unwrap();
            let expected = place + bar_start(1) / 2;
            assert!((now - expected).abs() <= 5, "{now} {expected}");
        }
    }

    #[test]
    fn play_starts_from_the_beginning_even_while_a_new_rate_is_awaited() {
        let song = long_song(false);
        // Someone may play at any moment, or not.
        for ready in [false, true] {
            let mut sound = Sound::new(ByHand::new(Deaf::default()));
            sound.set_ready(ready, &song);
            sound.set_playing(Some(0), &song);
            for _ in 0..6 * 1_500 {
                sound.output.play();
            }
            sound.output.0.push(AudioEvent::SampleRateChanged(24_000));
            sound.output.catch_up();
            sound.output.slow = true;
            sound.update(&song);
            assert!(sound.is_opening() && sound.is_playing());
            sound.set_playing(None, &song);
            sound.set_playing(Some(0), &song);
            sound.output.slow = false;
            sound.update(&song);
            sound.output.play();
            let now = sound.position().unwrap();
            assert!(now <= bar_start(1) / 100, "{now}");
        }
    }

    #[test]
    fn a_jump_while_the_device_opens_is_where_the_song_starts() {
        let song = long_song(false);
        for ready in [false, true] {
            let mut sound = slow_sound();
            sound.set_ready(ready, &song);
            for bar in [1, 6, 3] {
                sound.set_playing(Some(bar_start(bar)), &song);
            }
            // This one lands where the song is by then.
            assert!(sound.play_live(live(1, START), &song));
            assert_eq!(sound.position(), None);
            sound.output.slow = false;
            sound.update(&song);
            settle(&mut sound, &song);
            let bar = bar_start(3)..bar_start(4);
            assert!(bar.contains(&sound.position().unwrap()));
            match sound.next_live_news() {
                Some(LiveNews::Played(_, Played::Note { place, .. })) => {
                    assert!(bar.contains(&place.unwrap().tick), "{place:?}");
                }
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn a_new_sample_rate_does_not_lose_a_jump() {
        let song = long_song(false);
        // Just before the rate changes, while the device opens again, or both.
        for (before, during) in [(Some(5), None), (None, Some(5)), (Some(2), Some(5))] {
            let mut sound = Sound::new(ByHand::new(Deaf::default()));
            sound.set_playing(Some(bar_start(1)), &song);
            settle(&mut sound, &song);
            if let Some(bar) = before {
                sound.set_playing(Some(bar_start(bar)), &song);
            }
            sound.output.0.push(AudioEvent::SampleRateChanged(24_000));
            sound.output.catch_up();
            sound.output.slow = true;
            sound.update(&song);
            assert!(sound.is_opening() && sound.is_playing());
            if let Some(bar) = during {
                sound.set_playing(Some(bar_start(bar)), &song);
            }
            sound.output.slow = false;
            sound.update(&song);
            settle(&mut sound, &song);
            let now = sound.position().unwrap();
            let bar = bar_start(5)..bar_start(6);
            assert!(bar.contains(&now), "{before:?} {during:?}: {now}");
        }
    }

    #[test]
    fn a_place_in_the_old_song_is_not_where_the_next_one_starts() {
        let song = long_song(false);
        let mut sound = slow_sound();
        sound.set_ready(true, &song);
        sound.set_playing(Some(bar_start(6)), &song);
        sound.set_playing(None, &song);
        sound.start_another_song();
        let new = Song::default();
        sound.song_changed(&new);
        sound.output.slow = false;
        sound.update(&new);
        settle(&mut sound, &new);
        assert!(!sound.is_playing() && sound.position().is_none());
        sound.set_playing(Some(0), &new);
        settle(&mut sound, &new);
        assert!(sound.position().unwrap() < bar_start(1));
    }

    #[test]
    fn a_rate_that_changes_twice_does_not_restart_the_song() {
        let song = long_song(false);
        let mut sound = Sound::new(ByHand::new(Deaf::default()));
        sound.set_playing(Some(0), &song);
        for _ in 0..6 * 1_500 {
            sound.output.play();
        }
        // The new device changes again before it has asked for any sound.
        for rate in [24_000, 48_000] {
            sound.output.0.push(AudioEvent::SampleRateChanged(rate));
            sound.update(&song);
            assert!(sound.is_playing());
        }
        sound.output.play();
        let now = sound.position().unwrap();
        assert!((now - bar_start(6)).abs() <= bar_start(1) / 100, "{now}");
    }

    #[test]
    fn a_song_that_ends_just_before_a_new_rate_does_not_start_again() {
        let song = long_song(false);
        let mut sound = Sound::new(ByHand::new(Deaf::default()));
        sound.set_playing(Some(0), &song);
        for _ in 0..8 * 1_500 + 1 {
            sound.output.play();
        }
        // As if it ended after `update` had looked.
        sound.restart(24_000, &song);
        assert!(!sound.is_playing());
        sound.output.play();
        assert_eq!(sound.position(), None);
    }

    #[test]
    fn the_song_stops_by_itself_at_its_end() {
        let song = long_song(false);
        let mut sound = Sound::new(ByHand::new(Deaf::default()));
        sound.set_playing(Some(0), &song);
        for _ in 0..8 * 1_500 - 1 {
            sound.output.play();
        }
        sound.update(&song);
        assert!(sound.is_playing());
        for _ in 0..2 {
            sound.output.play();
        }
        // The same moment may bring another sample rate.
        sound.output.0.push(AudioEvent::SampleRateChanged(44_100));
        sound.update(&song);
        assert!(!sound.is_playing() && sound.is_open());
        assert_eq!(sound.position(), None);
        sound.output.play();
        assert_eq!(sound.position(), None);
        // Play starts it again.
        sound.set_playing(Some(0), &song);
        sound.output.play();
        sound.update(&song);
        assert!(sound.is_playing() && sound.position().is_some());
    }

    const STOPPED: &str = "stopped because of a fault.";

    #[test]
    fn an_ordinary_play_never_opens_the_device_again() {
        let mut song = song(0);
        add_track(&mut song);
        let mut sound = Sound::new(ByHand::new(Deaf::default()));
        for _ in 0..5 {
            for playing in [true, true, false] {
                sound.set_playing(playing.then_some(0), &song);
                settle(&mut sound, &song);
                assert_eq!(sound.message(), None);
            }
        }
        // Each time that it opens, an older one is stopped first.
        assert_eq!(sound.output.2, 0);
    }

    #[test]
    fn play_brings_a_failed_track_back() {
        let mut song = song(0);
        let bad = first(&song);
        let good = add_track(&mut song);
        let name = song.track(bad).unwrap().info().name.clone();
        let mut sound = Sound::new(ByHand::new(Deaf::default()));
        sound.set_playing(Some(0), &song);
        settle(&mut sound, &song);
        BROKEN.set(Some(bad));
        settle(&mut sound, &song);
        let playing = format!("{name} {STOPPED} To bring it back, press Stop, then Play.");
        assert_eq!(sound.message(), Some(&*playing));
        // The rest of the song goes on.
        assert!(sound.is_playing() && sound.position().is_some());
        for _ in 0..40 {
            sound.set_metronome(true, &song);
            sound.set_metronome(false, &song);
            settle(&mut sound, &song);
        }
        sound.choose_track(good, &song);
        assert!(sound.play_live(live(1, START), &song));
        assert!(sound.play_live(live(1, LiveAction::End), &song));
        settle(&mut sound, &song);
        assert!(!sound.owes_an_end());
        assert_eq!(sound.output.2, 0);

        BROKEN.set(None);
        sound.set_playing(None, &song);
        settle(&mut sound, &song);
        let stopped = format!("{name} {STOPPED} Press Play to bring it back.");
        assert_eq!(sound.message(), Some(&*stopped));
        assert_eq!(sound.output.2, 0, "Stop does not open it again");
        sound.set_playing(Some(0), &song);
        assert_eq!(sound.output.2, 1);
        settle(&mut sound, &song);
        assert_eq!((sound.message(), sound.is_playing()), (None, true));
        assert!(!sound.link.as_ref().unwrap().band.has_failed(bad));
        // Once is enough.
        sound.set_playing(None, &song);
        sound.set_playing(Some(0), &song);
        assert_eq!(sound.output.2, 1);

        // One that is still broken says so again.
        BROKEN.set(Some(bad));
        settle(&mut sound, &song);
        assert_eq!(sound.message(), Some(&*playing));
        // Removing it is another cure.
        song.apply(Command::RemoveTrack(bad)).unwrap();
        sound.song_changed(&song);
        settle(&mut sound, &song);
        assert_eq!(sound.message(), None);
        BROKEN.set(None);
    }

    #[test]
    fn a_failed_track_gives_the_midi_keyboard_back() {
        // The user may choose another track, or remove the one that failed.
        for remove in [false, true] {
            let mut song = Song::default();
            let bad = first(&song);
            let good = add_track(&mut song);
            let mut sound = Sound::new(ByHand::new(Deaf::default()));
            sound.choose_track(bad, &song);
            let mut sender = sound.take_midi_sender().unwrap();
            sound.open(&song);
            assert!(sound.is_open());
            settle(&mut sound, &song);
            sender.send(midi(1, START));
            settle(&mut sound, &song);
            assert_eq!(midi_track(&sound), Some(bad));
            BROKEN.set(Some(bad));
            settle(&mut sound, &song);
            let key = MIDI_KEYS.start() + 1;
            // Whoever records hears that the note is over.
            assert_eq!(news(&mut sound), [Some((key, START)), None]);
            // More than the queue holds. Nobody wants to hear these later.
            for _ in 0..300 {
                sender.send(midi(2, START));
                sender.send(midi(2, LiveAction::End));
                sound.update(&song);
            }
            settle(&mut sound, &song);
            assert!(!sound.owes_an_end(), "it would keep the app awake");
            if remove {
                song.apply(Command::RemoveTrack(bad)).unwrap();
                sound.song_changed(&song);
            } else {
                sound.choose_track(good, &song);
            }
            settle(&mut sound, &song);
            assert_eq!(midi_track(&sound), Some(good));
            assert_eq!(news(&mut sound), []);
            sender.send(midi(3, START));
            settle(&mut sound, &song);
            assert_eq!(news(&mut sound), [Some((MIDI_KEYS.start() + 3, START))]);
            BROKEN.set(None);
        }
    }

    /// The fault may come just as someone moves the keyboard to another track.
    #[test]
    fn a_track_that_fails_while_it_gives_the_midi_keyboard_back_holds_nobody_up() {
        let mut song = Song::default();
        let bad = first(&song);
        let good = add_track(&mut song);
        let mut sound = Sound::new(ByHand::new(Deaf::default()));
        sound.choose_track(bad, &song);
        let mut sender = sound.take_midi_sender().unwrap();
        sound.open(&song);
        assert!(sound.is_open());
        settle(&mut sound, &song);
        BROKEN.set(Some(bad));
        // Nobody has noticed yet.
        sound.output.play();
        song.apply(Command::RemoveTrack(bad)).unwrap();
        sound.song_changed(&song);
        settle(&mut sound, &song);
        assert_eq!(sound.message(), None);
        assert_eq!(midi_track(&sound), Some(good));
        sender.send(midi(1, START));
        settle(&mut sound, &song);
        assert_eq!(
            news(&mut sound).last(),
            Some(&Some((MIDI_KEYS.start() + 1, START)))
        );
        BROKEN.set(None);
    }

    /// The fault itself is a pretend one. The band's own tests use a real one.
    #[test]
    fn turning_the_metronome_off_and_on_clears_its_message() {
        let song = Song::default();
        let output = Recorder::default();
        let mut sound = Sound::new(ByHand::new(output.clone()));
        sound.set_metronome(true, &song);
        sound.set_playing(Some(0), &song);
        sound.explain_fault(Some(Fault::Metronome), &song);
        assert!(sound.message().is_some());
        sound.set_metronome(false, &song);
        assert_eq!(sound.message(), None);
        sound.set_metronome(true, &song);
        assert_eq!(sound.message(), None);
        let heard = output.record(100).0.iter().any(|sample| *sample > 0.2);
        assert!(heard && sound.is_playing());
    }

    #[test]
    fn a_fault_in_the_metronome_or_in_everything_says_what_to_do() {
        let song = song(0);
        let mut sound = Sound::new(ByHand::new(Deaf::default()));
        sound.set_playing(Some(0), &song);
        sound.explain_fault(Some(Fault::Metronome), &song);
        let text = "The metronome stopped because of a fault. To bring it back, turn it off \
                    and on again.";
        assert_eq!(sound.message(), Some(text));
        sound.explain_fault(None, &song);
        assert_eq!(sound.message(), None);
        sound.explain_fault(Some(Fault::Everything), &song);
        let text = "The sound stopped because of a fault. Press Play to try again.";
        assert_eq!(sound.message(), Some(text));
        assert!(!sound.is_playing() && !sound.is_open());
        sound.set_playing(Some(0), &song);
        assert_eq!((sound.message(), sound.is_playing()), (None, true));
    }

    /// Both songs give their tracks the same ids, as new songs do.
    #[test]
    fn opening_another_song_leaves_a_fault_behind() {
        for noticed in [false, true] {
            let (old, mut new) = (song(0), song(1));
            let bad = first(&old);
            assert_eq!(bad, first(&new));
            add_track(&mut new);
            let mut sound = Sound::new(ByHand::new(Deaf::default()));
            let mut sender = sound.take_midi_sender().unwrap();
            sound.set_playing(Some(0), &old);
            settle(&mut sound, &old);
            BROKEN.set(Some(bad));
            sound.output.play();
            if noticed {
                settle(&mut sound, &old);
                assert!(sound.message().unwrap().contains(STOPPED));
            }
            BROKEN.set(None);
            sound.set_playing(None, &old);
            sound.start_another_song();
            sound.choose_track(bad, &new);
            sound.song_changed(&new);
            assert_eq!(sound.message(), None, "noticed: {noticed}");
            settle(&mut sound, &new);
            assert_eq!(sound.message(), None);
            assert!(!sound.link.as_ref().unwrap().band.has_failed(bad));
            // The track can be played at once, without Play.
            while sound.next_live_news().is_some() {}
            sender.send(midi(5, START));
            settle(&mut sound, &new);
            assert_eq!(news(&mut sound), [Some((MIDI_KEYS.start() + 5, START))]);
            // Nothing was wrong with the device.
            assert_eq!(sound.output.2, 0);
        }
    }

    /// Both songs give their tracks the same ids.
    #[test]
    fn nothing_waits_for_the_device_from_a_song_that_was_closed() {
        let song = Song::default();
        let mut sound = slow_sound();
        let mut sender = sound.take_midi_sender().unwrap();
        sound.set_ready(true, &song);
        sound.play_live(live(1, START), &song);
        sound.preview(60, 100, &song);
        sender.send(midi(1, START));
        sound.end_midi(MIDI_KEYS, now_nanos());
        sound.start_another_song();
        sound.song_changed(&song);
        assert!(!sound.owes_an_end() && sound.unsent_preview.is_none());
        // This one is for the new song.
        sound.play_live(live(2, START), &song);
        sound.output.slow = false;
        sound.update(&song);
        settle(&mut sound, &song);
        assert_eq!(news(&mut sound), [Some((2, START))]);
    }

    #[test]
    fn play_after_a_fault_does_not_wait_for_a_slow_device() {
        let song = song(0);
        let mut sound = Sound::new(ByHand::new(Deaf::default()));
        sound.set_playing(Some(0), &song);
        BROKEN.set(Some(first(&song)));
        settle(&mut sound, &song);
        BROKEN.set(None);
        sound.set_playing(None, &song);
        assert!(sound.message().unwrap().contains(STOPPED));
        sound.output.slow = true;
        sound.set_playing(Some(0), &song);
        assert!(sound.is_playing() && sound.is_opening());
        assert_eq!(sound.message(), None);
        sound.update(&song);
        assert!(sound.is_opening(), "the old engine has no say");
        sound.output.slow = false;
        sound.update(&song);
        settle(&mut sound, &song);
        assert_eq!((sound.message(), sound.is_playing()), (None, true));
        assert!(sound.position().is_some());
        assert_eq!(sound.output.2, 1);
    }
}
