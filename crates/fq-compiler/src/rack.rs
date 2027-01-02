//! Keeps the pads of one drum rack as they are in the song.
//!
//! ```text
//! player ┬→ pad → effects → channel → wait ┐
//!        ├→ pad → effects → channel → wait ┼→ all pads
//!        └→ pad → effects → channel → wait ┘
//! ```
//!
//! The track's own effects and channel come after that. Its player has a
//! [`Dealer`](fq_engine::dealer::Dealer) for an instrument, which gives each pad its notes.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use fq_devices::{kit_dials, silent::Silent};
use fq_engine::align::{Align, AlignControls};
use fq_engine::channel::{Channel, ChannelControls};
use fq_engine::dealer::{DealerControls, PadControls, PadLine};
use fq_engine::device::{Device, DeviceDescriptor, ProcessConfig, ProcessContext, Tail};
use fq_engine::engine::Controller;
use fq_engine::meter::{Peak, Piece, Reading};
use fq_engine::nodes::Mix;
use fq_engine::plan::{Node, NodeId, StereoMut};
use fq_engine::sample::Sample;
use fq_engine::scope::Scope;
use fq_engine::song_time::SongTime;
use fq_engine::spsc::{Consumer, Producer, channel};
use fq_model::{ControlId, DeviceId, KitDials, Pad, PadId, Sound, Track, Zone};

use crate::align::Stop;
use crate::band::volume;
use crate::row::{Controls, Row, Tools, Updated, new_controls, send_controls};
use crate::sounds::{self, Sounds};

/// Makes the instrument of a pad by its type, or `None` if this version has none.
pub(crate) type MakeInstrument = Box<dyn FnMut(&str) -> Option<Box<dyn Device>> + Send>;

pub(crate) struct Rack {
    dealer: DealerControls,
    time: Arc<SongTime>,
    /// Adds the pads together.
    mix_id: NodeId,
    /// Until a plan has taken it.
    mix: Option<Box<dyn Node>>,
    /// By pad, so that the sum never depends on their notes.
    places: Vec<Place>,
    /// What a fault has silenced, and its instrument.
    failed: Vec<(PadId, String)>,
    /// What the dealer has.
    lines: Vec<Line>,
}

/// What one pad needs in the engine.
struct Place {
    pad: PadId,
    /// The instrument that it was made for, as [`Pad::kind`].
    kind: String,
    pad_id: NodeId,
    channel_id: NodeId,
    align_id: NodeId,
    /// Until a plan has taken them.
    nodes: Vec<(NodeId, Box<dyn Node>)>,
    instrument: PadControls,
    /// Those of the instrument.
    controls: Controls,
    /// Of the instrument, as the last update had it.
    device: DeviceId,
    level: Arc<Level>,
    /// Where the instrument sends its sound for a picture, if it does.
    scope: Option<Arc<Scope>>,
    /// Takes new sounds to the instrument.
    samples: Producer<Option<Sample>>,
    /// The sound that the instrument has.
    sample: Option<Sample>,
    row: Row,
    channel: ChannelControls,
    align: AlignControls,
    /// The wait that `align` was last given.
    wait: u32,
    /// It is not in the rack any more, or has another instrument now. It fades out.
    leaving: bool,
}

/// How many new sounds can wait for the instrument of a pad.
const MOST_WAITING: usize = 8;

/// The highest level of an instrument since it was last asked, while someone watches.
#[derive(Default)]
struct Level {
    watched: AtomicBool,
    /// The bits of numbers that are never below 0, so both have the same order.
    sides: [AtomicU32; 2],
}

impl Level {
    /// Starts or stops watching. What was heard before is forgotten.
    fn watch(&self, on: bool) {
        // Relaxed: this value stands alone, as do those below.
        if self.watched.swap(on, Ordering::Relaxed) != on {
            self.take();
        }
    }

    /// Real-time safe.
    fn note(&self, output: &StereoMut<'_>) {
        if !self.watched.load(Ordering::Relaxed) {
            return;
        }
        for (side, samples) in self.sides.iter().zip([&*output.left, &*output.right]) {
            // This ignores samples that are not numbers.
            let highest = samples.iter().fold(0.0_f32, |high, s| high.max(s.abs()));
            side.fetch_max(highest.to_bits(), Ordering::Relaxed);
        }
    }

    fn take(&self) -> Peak {
        let [left, right] = &self.sides;
        let take = |side: &AtomicU32| f32::from_bits(side.swap(0, Ordering::Relaxed));
        Peak {
            left: take(left),
            right: take(right),
        }
    }
}

/// The instrument of a pad, which can be given another sound while it plays.
struct WithSound {
    instrument: Box<dyn Device>,
    level: Arc<Level>,
    samples: Consumer<Option<Sample>>,
}

impl Device for WithSound {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        self.instrument.descriptor()
    }

    fn prepare(&mut self, config: &ProcessConfig) {
        self.instrument.prepare(config);
    }

    fn process(&mut self, context: ProcessContext<'_>) {
        // It cannot be more than there is room for, so this ends. Letting go of a sample here
        // never frees its memory.
        for _ in 0..MOST_WAITING {
            let Some(sample) = self.samples.pop() else {
                break;
            };
            self.instrument.set_sample(sample);
        }
        let mut output = context.output;
        self.instrument.process(ProcessContext {
            output: output.reborrow(),
            ..context
        });
        self.level.note(&output);
    }

    fn reset(&mut self) {
        self.instrument.reset();
    }

    fn latency_samples(&self) -> u32 {
        self.instrument.latency_samples()
    }

    fn tail(&self) -> Tail {
        self.instrument.tail()
    }
}

/// What a [`PadLine`] is made of, for finding out whether it has changed.
#[derive(PartialEq)]
struct Line {
    pad_id: NodeId,
    note: Option<u8>,
    cut_by: Vec<usize>,
}

impl Place {
    fn is(&self, id: PadId, pad: &Pad) -> bool {
        self.pad == id && self.kind == pad.kind()
    }

    fn is_in_engine(&self) -> bool {
        self.nodes.is_empty()
    }

    fn has_failed(&self, controller: &Controller) -> bool {
        let nodes = [self.pad_id, self.channel_id, self.align_id].into_iter();
        let mut nodes = nodes.chain(self.row.node_ids());
        nodes.any(|id| controller.has_failed(id))
    }

    /// Gives the instrument its sound, if that is another one now. Returns whether it has it.
    fn send_sound(&mut self, zone: Option<&Zone>, sounds: &Sounds) -> bool {
        let sample = sounds::sample(zone, sounds);
        if sounds::is_same(sample.as_ref(), self.sample.as_ref()) {
            return true;
        }
        let sent = self.samples.push(sample.clone()).is_ok();
        if sent {
            self.sample = sample;
        }
        sent
    }

    /// How late its sound is.
    fn latency(&self) -> u32 {
        let effects = self.row.latencies();
        effects.fold(self.instrument.latency_samples(), u32::saturating_add)
    }
}

/// What a pad's instrument is set to and plays, with the dials of the whole kit. The song is
/// not changed.
fn turned(dials: KitDials, pad: &Pad) -> (Cow<'_, Sound>, Option<Cow<'_, Zone>>) {
    let (sound, zone) = (pad.instrument().1, pad.zone());
    if dials.is_middle() {
        return (Cow::Borrowed(sound), zone.map(Cow::Borrowed));
    }
    let mut turned = sound.clone();
    let own = |id| sound.control(ControlId(id));
    let moved = (dials.pitch, dials.length, dials.punch);
    for (id, value) in kit_dials::turned(pad.kind(), own, moved) {
        // A sound has room for every control that an instrument has.
        let set = turned.set_control(ControlId(id), Some(value));
        debug_assert!(set.is_ok(), "a dial's value is a good one");
    }
    let zone = zone.map(|zone| {
        let mut zone = zone.clone();
        let (frames, least) = (zone.sound.frames, Zone::SHORTEST);
        zone.end = kit_dials::turned_end(zone.start, zone.end, frames, dials.length, least);
        Cow::Owned(zone)
    });
    (Cow::Owned(turned), zone)
}

/// How loud a pad is, where 1 leaves the sound as it is. A solo wins over mute.
fn gain(solo: &BTreeSet<PadId>, track: &Track, id: PadId, pad: &Pad) -> f32 {
    let heard = if track.pads().any(|(id, _)| solo.contains(&id)) {
        solo.contains(&id)
    } else {
        !pad.info().muted
    };
    if heard {
        volume(pad.info().volume_db)
    } else {
        0.0
    }
}

impl Rack {
    /// A rack without pads. The dealer and the time are those of its player, and the node is
    /// one that nobody has used.
    pub fn new(dealer: DealerControls, time: Arc<SongTime>, mix_id: NodeId) -> Self {
        Self {
            dealer,
            time,
            mix_id,
            mix: Some(Box::new(Mix::new(1.0))),
            places: Vec::new(),
            failed: Vec::new(),
            lines: Vec::new(),
        }
    }

    /// The node that has the sound of all pads.
    pub fn output(&self) -> NodeId {
        self.mix_id
    }

    /// Its nodes, up to the one that adds the pads together. With `all`, this includes pads
    /// that no plan has taken yet.
    pub fn stops(&self, player: NodeId, all: bool) -> Vec<Stop> {
        let stop = |id, latency, input| Stop {
            id,
            latency,
            inputs: vec![input],
        };
        let mut stops = Vec::new();
        let mut ends = Vec::new();
        for place in &self.places {
            if !all && !place.is_in_engine() {
                continue;
            }
            stops.push(stop(
                place.pad_id,
                place.instrument.latency_samples(),
                player,
            ));
            let mut last = place.pad_id;
            for (effect, latency) in place.row.node_ids().zip(place.row.latencies()) {
                stops.push(stop(effect, latency, last));
                last = effect;
            }
            stops.push(stop(place.channel_id, 0, last));
            stops.push(stop(place.align_id, 0, place.channel_id));
            ends.push(place.align_id);
        }
        stops.push(Stop {
            id: self.mix_id,
            latency: 0,
            inputs: ends,
        });
        stops
    }

    /// How late the sound of all pads is.
    pub fn latency(&self) -> u32 {
        let places = self.places.iter().filter(|place| place.is_in_engine());
        places.map(Place::latency).max().unwrap_or(0)
    }

    /// Whether the node that every pad needs has failed.
    pub fn has_failed(&self, controller: &Controller) -> bool {
        controller.has_failed(self.mix_id)
    }

    /// Whether a fault has silenced any pad.
    pub fn has_failed_pad(&self, controller: &Controller) -> bool {
        let mut places = self.places.iter().filter(|place| !place.leaving);
        !self.failed.is_empty() || places.any(|place| place.has_failed(controller))
    }

    /// Takes out every pad that a fault has silenced. Returns whether there was any.
    pub fn remove_failed(&mut self, controller: &Controller) -> bool {
        let before = self.places.len();
        let failed = &mut self.failed;
        self.places.retain(|place| {
            let stays = !place.has_failed(controller);
            if !stays && !place.leaving {
                failed.push((place.pad, place.kind.clone()));
            }
            stays
        });
        self.places.len() != before
    }

    /// Effects that this version cannot play, so the sound goes past them.
    pub fn unknown(&self) -> impl Iterator<Item = DeviceId> + '_ {
        let places = self.places.iter().filter(|place| !place.leaving);
        places.flat_map(|place| place.row.unknown())
    }

    /// Whether to measure the sound after each instrument and each effect.
    pub fn watch(&self, on: bool) {
        for place in &self.places {
            place.level.watch(on);
            place.row.watch(on);
        }
    }

    /// The highest level after this instrument or effect of a pad since the last call, while
    /// watched.
    pub fn take_peak(&self, id: DeviceId) -> Peak {
        let peaks = self.places.iter().map(|place| {
            if place.device == id {
                place.level.take()
            } else {
                place.row.take_peak(id)
            }
        });
        peaks.fold(Peak::default(), Peak::max)
    }

    /// What this effect of a pad heard and did since the last call, while watched. `None` if
    /// it never says, or is not here.
    pub fn take_reading(&self, id: DeviceId) -> Option<Reading> {
        let places = self.places.iter();
        let readings = places.filter_map(|place| place.row.take_reading(id));
        readings.reduce(Reading::and)
    }

    /// Where this instrument or effect of a pad sends its sound for a picture. `None` if it
    /// never does, or is not here.
    pub fn scope(&self, id: DeviceId) -> Option<&Arc<Scope>> {
        let places = self.places.iter().filter(|place| !place.leaving);
        let scopes = places.map(|place| match place.device == id {
            true => place.scope.as_ref(),
            false => place.row.scope(id),
        });
        scopes.flatten().next()
    }

    /// The pieces that this effect of a pad started since the last call, while watched.
    pub fn take_pieces(&self, id: DeviceId) -> impl Iterator<Item = Piece> + '_ {
        let places = self.places.iter();
        places.flat_map(move |place| place.row.take_pieces(id))
    }

    /// Frees what the engine no longer uses.
    pub fn collect_garbage(&mut self) {
        self.dealer.collect_garbage();
    }

    /// The nodes that no plan has taken yet.
    pub fn take_nodes(&mut self) -> Vec<(NodeId, Box<dyn Node>)> {
        let mix = self.mix.take().map(|mix| (self.mix_id, mix));
        let mut nodes: Vec<_> = mix.into_iter().collect();
        for place in &mut self.places {
            nodes.append(&mut place.nodes);
            nodes.extend(place.row.take_nodes());
        }
        nodes
    }

    /// Keeps a node for the next plan, if it is from this rack. Otherwise it comes back.
    pub fn give_back(&mut self, id: NodeId, node: Box<dyn Node>) -> Option<Box<dyn Node>> {
        if id == self.mix_id {
            self.mix = Some(node);
            return None;
        }
        let mut places = self.places.iter_mut();
        places.try_fold(node, |node, place| {
            if [place.pad_id, place.channel_id, place.align_id].contains(&id) {
                place.nodes.push((id, node));
                return None;
            }
            place.row.give_back(id, node)
        })
    }

    /// The engine will play this rack with the plan that has this number.
    pub fn sent(&mut self, plan: u64) {
        for place in &mut self.places {
            place.row.sent(plan);
        }
    }

    /// Tells every pad in the engine how long to wait now.
    pub fn set_waits(&mut self, waits: &HashMap<NodeId, u32>) {
        for place in &mut self.places {
            if let Some(wait) = waits.get(&place.align_id) {
                place.align.set_wait(*wait);
                place.wait = *wait;
            }
        }
    }

    /// Gives each new pad the right wait from the start, so that it needs no fade.
    pub fn set_first_waits(&mut self, waits: &HashMap<NodeId, u32>, sample_rate: f64) {
        for place in &mut self.places {
            let id = place.align_id;
            let node = place.nodes.iter_mut().find(|(other, _)| *other == id);
            if let (Some((_, node)), Some(wait)) = (node, waits.get(&id))
                && place.wait != *wait
            {
                let (align, controls) = Align::new(sample_rate, *wait);
                (*node, place.align, place.wait) = (Box::new(align), controls, *wait);
            }
        }
    }

    /// Does the next step towards the track's pads. One whose sound is not ready is silent. Only the soloed pads are heard, if the
    /// rack has any of them.
    pub fn update(
        &mut self,
        track: &Track,
        sounds: &Sounds,
        solo: &BTreeSet<PadId>,
        tools: &mut Tools<'_>,
        make_instrument: &mut MakeInstrument,
    ) -> Updated {
        let mut changed = self.find_places(track, solo, tools, make_instrument);
        let mut updated = Updated {
            controlled: true,
            changed: false,
            done: true,
        };
        for place in &mut self.places {
            let pad = track.pads().find(|(id, _)| *id == place.pad);
            let Some((id, pad)) = pad.filter(|_| !place.leaving) else {
                updated.done = false;
                continue;
            };
            place.channel.set_gain(gain(solo, track, id, pad));
            place.channel.set_pan(pad.info().pan);
            place.device = pad.instrument().0;
            let instrument = &mut place.instrument;
            let send = |id, value| instrument.set_parameter(id, value).is_ok();
            let (sound, zone) = turned(track.kit(), pad);
            updated.controlled &= send_controls(&mut place.controls, &sound, send);
            updated.controlled &= place.send_sound(zone.as_deref(), sounds);
            let is_new = !place.nodes.is_empty();
            let effects: Vec<_> = pad.effects().collect();
            let row = place.row.update(&effects, tools, is_new);
            updated.controlled &= row.controlled;
            updated.done &= row.done;
            changed |= row.changed;
        }
        // Notes must never go to a pad that is not ready.
        updated.controlled &= self.send_lines(track);
        updated.changed = changed;
        updated
    }

    /// Adds a place for each new pad, and lets the others fade out. Returns whether the
    /// engine needs a new plan.
    fn find_places(
        &mut self,
        track: &Track,
        solo: &BTreeSet<PadId>,
        tools: &mut Tools<'_>,
        make_instrument: &mut MakeInstrument,
    ) -> bool {
        for place in &mut self.places {
            place.leaving = !track.pads().any(|(id, pad)| place.is(id, pad));
            if place.leaving {
                place.channel.set_gain(0.0);
            }
        }
        let before = self.places.len();
        self.places.retain(|place| {
            // One that no plan has taken was never heard.
            let silent = place.channel.is_silent() && place.align.is_silent();
            !(place.leaving && (silent || !place.is_in_engine()))
        });
        let mut changed = self.places.len() != before;
        // A new instrument could have the same fault, so a failed one is not replaced until
        // someone removes it.
        self.failed.retain(|(failed, kind)| {
            let mut pads = track.pads();
            pads.any(|(id, pad)| id == *failed && pad.kind() == kind)
        });
        for (id, pad) in track.pads() {
            let has_place = self.places.iter().any(|place| place.is(id, pad));
            if has_place || self.failed.iter().any(|(failed, _)| *failed == id) {
                continue;
            }
            let device = make_instrument(pad.kind()).unwrap_or_else(|| Box::new(Silent::new()));
            let mix = (gain(solo, track, id, pad), pad.info().pan);
            let place = self.new_place((id, pad), device, mix, tools);
            let at = self.places.partition_point(|place| place.pad <= id);
            self.places.insert(at, place);
            changed = true;
        }
        changed
    }

    /// `mix` is the volume and the pan.
    fn new_place(
        &mut self,
        (id, pad): (PadId, &Pad),
        device: Box<dyn Device>,
        (gain, pan): (f32, f32),
        tools: &mut Tools<'_>,
    ) -> Place {
        let rate = tools.sample_rate;
        let time = Arc::clone(&self.time);
        let level = Arc::<Level>::default();
        let scope = device.scope();
        let (samples, waiting) = channel(MOST_WAITING);
        let device = Box::new(WithSound {
            instrument: device,
            level: Arc::clone(&level),
            samples: waiting,
        });
        let (node, instrument) = self.dealer.new_pad(rate, tools.max_frames, device, time);
        let (channel, channel_controls) = Channel::new(rate, gain, pan);
        let (align, align_controls) = Align::new(rate, 0);
        // Never used again, because the engine keeps old nodes for a while.
        let [pad_id, channel_id, align_id] = [0, 1, 2].map(|i| NodeId(*tools.next_node + i));
        *tools.next_node += 3;
        Place {
            pad: id,
            kind: pad.kind().into(),
            pad_id,
            channel_id,
            align_id,
            nodes: vec![
                (pad_id, Box::new(node)),
                (channel_id, Box::new(channel)),
                (align_id, Box::new(align)),
            ],
            controls: new_controls(&instrument.descriptor().parameters),
            instrument,
            device: pad.instrument().0,
            level,
            scope,
            samples,
            sample: None,
            row: Row::new(Arc::clone(&self.time)),
            channel: channel_controls,
            align: align_controls,
            wait: 0,
            leaving: false,
        }
    }

    /// Tells the dealer which note plays which pad, if that has changed. Returns whether it
    /// knows.
    fn send_lines(&mut self, track: &Track) -> bool {
        let lines = self.places.iter().map(|place| {
            let pad = track.pads().find(|(id, _)| *id == place.pad);
            // One that leaves gets no new notes, but is told of the end of its own.
            let info = pad.filter(|_| !place.leaving).map(|(_, pad)| pad.info());
            let cuts = |other: &Place| info.is_some_and(|info| info.cut_by.contains(&other.pad));
            let others = self.places.iter().enumerate();
            Line {
                pad_id: place.pad_id,
                note: info.map(|info| info.note),
                cut_by: others
                    .filter_map(|(i, other)| cuts(other).then_some(i))
                    .collect(),
            }
        });
        let lines: Vec<_> = lines.collect();
        if lines == self.lines {
            return true;
        }
        let pads = lines.iter().zip(&self.places);
        let pads: Vec<_> = pads
            .map(|(line, place)| PadLine {
                pad: &place.instrument,
                note: line.note,
                cut_by: line.cut_by.clone(),
            })
            .collect();
        let sent = self.dealer.set_pads(&pads).is_ok();
        if sent {
            self.lines = lines;
        }
        sent
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::ops::Range;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};

    use fq_devices::drum::DrumKind;
    use fq_devices::{compressor, drum_kit, echo, filter, one_drum, reverb, sampler, synth};
    use fq_engine::device::{DeviceEvent, DeviceKind, NoteKey};
    use fq_engine::live::live_queue;
    use fq_engine::player::{LiveAction, LiveKey, LiveNote, Played};
    use fq_model::{
        Chain, Clip, ClipTimes, Command, Effect, Note, PadInfo, Song, SoundFile, TrackId, TrackInfo,
    };
    use fq_time::{TICKS_PER_SIXTEENTH, Tempo, bar_start};

    use super::*;
    use crate::band::{Playback, playback, playback_with};
    use crate::{Fault, FilePlay, FileStart, Sides, Sounds, render_offline, render_to_end};

    const RATE: u32 = 48_000;
    /// How long a fade takes.
    const FADE: usize = 480;

    // Songs.

    fn info(note: u8) -> PadInfo {
        PadInfo {
            note,
            name: format!("Pad {note}"),
            color: 1,
            volume_db: 0.0,
            pan: 0.0,
            muted: false,
            cut_by: BTreeSet::new(),
        }
    }

    /// A song with one track of this kind, which has a clip of two bars.
    fn song(kind: &str) -> (Song, TrackId) {
        let mut song = Song::default();
        let old = song.tracks().next().unwrap().0;
        let id = add_track(&mut song, kind);
        song.apply(Command::RemoveTrack(old)).unwrap();
        (song, id)
    }

    fn add_track(song: &mut Song, kind: &str) -> TrackId {
        let id = song.new_track_id();
        let clip = Clip::new(ClipTimes::new(0, bar_start(2)));
        let track = Track::new(song.new_track_info(), song.new_device_id());
        let track = track.with_kind(kind).with_clip(song.new_clip_id(), clip);
        song.apply(Command::AddTrack(id, usize::MAX, Box::new(track)))
            .unwrap();
        id
    }

    fn add_pad(song: &mut Song, track: TrackId, note: u8, kind: &str) -> PadId {
        let id = song.new_pad_id();
        let pad = Pad::new(info(note), song.new_device_id()).with_kind(kind);
        song.apply(Command::AddPad(track, id, Box::new(pad)))
            .unwrap();
        id
    }

    fn change(song: &mut Song, pad: PadId, change: impl FnOnce(&mut PadInfo)) {
        let mut info = song.pad(pad).unwrap().info().clone();
        change(&mut info);
        song.apply(Command::ChangePad(pad, info)).unwrap();
    }

    #[test]
    fn only_the_first_echoes_and_reverbs_of_a_song_are_made() {
        const MOST: usize = Song::MOST_ECHOES_AND_REVERBS;
        let made = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&made);
        let make_effect = Box::new(move |kind: &str| {
            log.lock().unwrap().push(kind.to_string());
            fq_devices::create(kind)
        });
        let device = |_, _: &Track| fq_devices::create(synth::ID).unwrap();
        let mut playback = playback_with(RATE, 256, device, make_effect);
        let (mut song, rack) = song(Track::RACK);
        let mut first = None;
        // Echoes and reverbs count together, and an effect that keeps no sound does not.
        for note in 0..19 {
            let pad = add_pad(&mut song, rack, note, synth::ID);
            for i in 0..7 {
                let kind = if i % 2 == 0 { echo::ID } else { reverb::ID };
                let id = add_effect(&mut song, Chain::Pad(pad), kind);
                first.get_or_insert(id);
            }
        }
        add_effect(&mut song, Chain::Track(rack), filter::ID);
        let kept = |made: &Arc<Mutex<Vec<String>>>| {
            let made = made.lock().unwrap();
            made.iter().filter(|kind| *kind != filter::ID).count()
        };
        playback.band.update(&song, &Sounds::default()).unwrap();
        assert_eq!(kept(&made), MOST);
        assert_eq!(made.lock().unwrap().len(), MOST + 1);

        // Room that comes free goes to the next one.
        song.apply(Command::RemoveEffect(first.unwrap())).unwrap();
        playback.band.update(&song, &Sounds::default()).unwrap();
        assert_eq!(kept(&made), MOST + 1);
    }

    fn add_effect(song: &mut Song, chain: Chain, kind: &str) -> DeviceId {
        let id = song.new_device_id();
        let effect = Box::new(Effect::new(kind));
        song.apply(Command::AddEffect(chain, id, usize::MAX, effect))
            .unwrap();
        id
    }

    /// The start is in sixteenths.
    fn add_note(song: &mut Song, track: TrackId, pitch: u8, start: i64, velocity: u8) {
        let clip = song.track(track).unwrap().clips().next().unwrap().0;
        let note = Note {
            pitch,
            velocity,
            start: start * TICKS_PER_SIXTEENTH,
            length: TICKS_PER_SIXTEENTH,
        };
        song.apply(Command::AddNote(clip, song.new_note_id(), note))
            .unwrap();
    }

    /// The six pads of the drum kit, with its one link.
    fn add_kit(song: &mut Song, track: TrackId) -> Vec<PadId> {
        let pads = drum_kit::PLACES.iter().map(|place| {
            let (_, id) = one_drum::IDS
                .iter()
                .find(|(kind, _)| *kind == place.kind)
                .unwrap();
            add_pad(song, track, place.pitch, id)
        });
        let pads: Vec<_> = pads.collect();
        let at = |kind| {
            let mut places = drum_kit::PLACES.iter();
            pads[places.position(|place| place.kind == kind).unwrap()]
        };
        let closed = at(DrumKind::ClosedHat);
        change(song, at(DrumKind::OpenHat), |info| {
            info.cut_by = [closed].into();
        });
        pads
    }

    /// Two bars in which no drum is hit while it still rings, and both hats alternate.
    const BEAT: [(u8, i64, u8); 14] = [
        (36, 0, 120),
        (42, 2, 70),
        (46, 4, 100),
        (38, 4, 110),
        (42, 5, 127),
        (45, 7, 90),
        (36, 8, 100),
        (46, 10, 80),
        (42, 12, 60),
        (39, 12, 127),
        (45, 18, 90),
        (36, 20, 127),
        (38, 22, 40),
        (46, 28, 127),
    ];

    fn add_beat(song: &mut Song, track: TrackId) {
        for (pitch, start, velocity) in BEAT {
            add_note(song, track, pitch, start, velocity);
        }
    }

    fn kit_song() -> (Song, TrackId, Vec<PadId>) {
        let (mut song, track) = song(Track::RACK);
        let pads = add_kit(&mut song, track);
        add_beat(&mut song, track);
        (song, track, pads)
    }

    // Playing.

    fn built_in(_: TrackId, track: &Track) -> Box<dyn Device> {
        assert_ne!(track.kind(), Track::RACK, "the band makes its instrument");
        fq_devices::create(track.kind()).unwrap()
    }

    /// Two bars and a bit more.
    const FRAMES: usize = 200_000;

    fn render_at(song: &Song, block: usize) -> Sides {
        render_offline(song, &Sounds::default(), 0, built_in, RATE, block, FRAMES).unwrap()
    }

    fn render(song: &Song) -> Vec<f32> {
        let (left, right) = render_at(song, 256);
        assert!(left == right);
        left
    }

    fn peak(sound: &[f32]) -> f32 {
        sound.iter().fold(0.0, |peak, s| peak.max(s.abs()))
    }

    /// The largest difference between any two samples.
    fn apart(a: &[f32], b: &[f32]) -> f32 {
        assert_eq!(a.len(), b.len());
        let pairs = a.iter().zip(b);
        pairs.fold(0.0, |most, (a, b)| most.max((a - b).abs()))
    }

    fn sum(sounds: &[Vec<f32>]) -> Vec<f32> {
        let frames = 0..sounds[0].len();
        frames
            .map(|i| sounds.iter().map(|sound| sound[i]).sum())
            .collect()
    }

    fn hear(playback: &mut Playback, frames: usize) -> Vec<f32> {
        let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
        playback.engine.render(&mut left, &mut right);
        left
    }

    fn update(playback: &mut Playback, song: &Song) -> bool {
        playback.band.update(song, &Sounds::default()).unwrap()
    }

    fn settle(playback: &mut Playback, song: &Song) {
        for _ in 0..200 {
            if update(playback, song) {
                return;
            }
            hear(playback, 256);
            playback.band.collect_garbage();
        }
        panic!("it never settles");
    }

    // Instruments and effects for tests.

    #[derive(Default)]
    struct Log {
        samples: usize,
        hits: Vec<(usize, u8)>,
        cuts: Vec<usize>,
        down: HashSet<NoteKey>,
    }

    /// One log for each kind of pad.
    type Logs = Arc<Mutex<HashMap<String, Arc<Mutex<Log>>>>>;

    #[derive(Clone, Copy, PartialEq)]
    enum Does {
        /// Rises to one level in 10 ms, so that its start is no click, and stays there.
        Drone,
        /// Plays one sample for each hit.
        Click,
    }

    struct Test {
        does: Does,
        late: Late,
        log: Arc<Mutex<Log>>,
        broken: Arc<AtomicBool>,
    }

    /// Holds sound back.
    struct Late(Vec<f32>, usize);

    impl Late {
        fn next(&mut self, sample: f32) -> f32 {
            let most = self.0.len();
            let Some(kept) = self.0.get_mut(self.1) else {
                return sample;
            };
            self.1 = (self.1 + 1) % most;
            std::mem::replace(kept, sample)
        }
    }

    fn descriptor(kind: DeviceKind) -> Arc<DeviceDescriptor> {
        Arc::new(DeviceDescriptor {
            id: "test".into(),
            name: "Test".into(),
            kind,
            parameters: Vec::new(),
        })
    }

    const LEVEL: f32 = 0.01;

    impl Device for Test {
        fn descriptor(&self) -> Arc<DeviceDescriptor> {
            descriptor(DeviceKind::Instrument)
        }

        fn prepare(&mut self, _: &ProcessConfig) {}

        fn process(&mut self, context: ProcessContext<'_>) {
            assert!(!self.broken.load(Ordering::Relaxed), "a deliberate fault");
            let mut log = self.log.lock().unwrap();
            let mut starts = Vec::new();
            for event in context.events {
                let at = log.samples + event.frame;
                match event.event {
                    DeviceEvent::NoteOn { key, pitch, .. } => {
                        log.hits.push((at, pitch));
                        assert!(log.down.insert(key));
                        starts.push(event.frame);
                    }
                    DeviceEvent::NoteOff { key } => {
                        log.down.remove(&key);
                    }
                    DeviceEvent::Cut => log.cuts.push(at),
                    DeviceEvent::SetParameter { .. }
                    | DeviceEvent::Join { .. }
                    | DeviceEvent::LetGoKept
                    | DeviceEvent::Bend { .. }
                    | DeviceEvent::Wheel { .. }
                    | DeviceEvent::Pressure { .. }
                    | DeviceEvent::MoveNote { .. } => {}
                }
            }
            let begin = log.samples;
            log.samples += context.output.left.len();
            for (i, left) in context.output.left.iter_mut().enumerate() {
                let sound = match self.does {
                    Does::Drone => LEVEL * ((begin + i) as f32 / FADE as f32).min(1.0),
                    Does::Click => LEVEL * f32::from(starts.contains(&i)),
                };
                *left = self.late.next(sound);
            }
            context.output.right.copy_from_slice(context.output.left);
        }

        fn reset(&mut self) {}

        fn latency_samples(&self) -> u32 {
            self.late.0.len() as u32
        }

        fn tail(&self) -> Tail {
            Tail::Infinite
        }
    }

    /// Changes the sound by a factor, late.
    struct LateEffect(f32, Late);

    impl Device for LateEffect {
        fn descriptor(&self) -> Arc<DeviceDescriptor> {
            descriptor(DeviceKind::Effect)
        }

        fn prepare(&mut self, _: &ProcessConfig) {}

        fn process(&mut self, context: ProcessContext<'_>) {
            assert!(self.0.is_finite(), "a deliberate fault");
            for (left, input) in context.output.left.iter_mut().zip(context.inputs[0].left) {
                *left = self.1.next(input * self.0);
            }
            context.output.right.copy_from_slice(context.output.left);
        }

        fn reset(&mut self) {
            self.1.0.fill(0.0);
        }

        fn latency_samples(&self) -> u32 {
            self.1.0.len() as u32
        }

        fn tail(&self) -> Tail {
            Tail::Samples(self.1.0.len() as u64)
        }
    }

    /// Makes instruments of types such as `"click 72 a"`, which is 72 samples late, and
    /// effects such as `"-0.5 72"`. Those whose type ends with `bad` break when told to.
    fn testing(does_for_tracks: Does, block: usize) -> (Playback, Logs, Arc<AtomicBool>) {
        let logs = Logs::default();
        let broken = Arc::<AtomicBool>::default();
        let make = {
            let (logs, broken) = (Arc::clone(&logs), Arc::clone(&broken));
            move |does, late, kind: &str| {
                let log = Arc::<Mutex<Log>>::default();
                logs.lock().unwrap().insert(kind.into(), Arc::clone(&log));
                let bad = kind.ends_with("bad");
                Box::new(Test {
                    does,
                    late: Late(vec![0.0; late], 0),
                    log,
                    broken: if bad {
                        Arc::clone(&broken)
                    } else {
                        Arc::default()
                    },
                }) as Box<dyn Device>
            }
        };
        let make_pad = {
            let make = make.clone();
            move |kind: &str| {
                let mut words = kind.split(' ');
                let does = match words.next()? {
                    "click" => Does::Click,
                    "drone" => Does::Drone,
                    _ => return None,
                };
                let late = words.next()?.parse().ok()?;
                Some(make(does, late, kind))
            }
        };
        let make_effect = |kind: &str| {
            let (factor, late) = kind.split_once(' ')?;
            let late = Late(vec![0.0; late.parse().unwrap()], 0);
            Some(Box::new(LateEffect(factor.parse().unwrap(), late)) as Box<dyn Device>)
        };
        let make_track = move |_, track: &Track| make(does_for_tracks, 0, track.kind());
        let mut playback = playback_with(RATE, block, make_track, Box::new(make_effect));
        playback.band.set_pad_maker(Box::new(make_pad));
        (playback, logs, broken)
    }

    fn log_of(logs: &Logs, kind: &str) -> Arc<Mutex<Log>> {
        Arc::clone(&logs.lock().unwrap()[kind])
    }

    fn live(key: u64, action: LiveAction) -> LiveNote {
        LiveNote {
            key: LiveKey(key),
            time_nanos: 0,
            action,
        }
    }

    fn press(pitch: u8) -> LiveAction {
        LiveAction::Start {
            pitch,
            velocity: 100,
        }
    }

    // The tests.

    #[test]
    fn six_pads_give_the_same_samples_as_the_drum_kit() {
        let (rack, ..) = kit_song();
        let (mut kit, track) = song(drum_kit::ID);
        add_beat(&mut kit, track);
        let expected = render(&kit);
        assert!(peak(&expected) > 0.1);
        assert!(render(&rack) == expected);
        for block in [1, 7, 64, 1_000] {
            let (left, right) = render_at(&rack, block);
            assert!(left == expected && right == expected, "blocks of {block}");
        }
    }

    /// The kit has a Level for each drum, and the pad has its volume. A drum that is hit while
    /// it rings adds its two sounds first, so the last bit can differ there too.
    #[test]
    fn with_changed_levels_the_difference_is_below_100_db() {
        let (mut rack, track, pads) = kit_song();
        let (mut kit, kit_track) = song(drum_kit::ID);
        add_beat(&mut kit, kit_track);
        for step in 0..32 {
            for (song, track) in [(&mut rack, track), (&mut kit, kit_track)] {
                let taken = BEAT.iter().any(|note| (note.0, note.1) == (36, step));
                if !taken {
                    add_note(song, track, 36, step, 90);
                }
            }
        }
        let equal = apart(&render(&rack), &render(&kit));
        let device = kit.track(kit_track).unwrap().instrument().0;
        for (i, pad) in pads.iter().enumerate() {
            let level = [3.5, -7.25, -12.0, 1.0, -60.0, -0.1][i];
            change(&mut rack, *pad, |info| info.volume_db = level);
            let control = ControlId(10 * (i as u32 + 1));
            kit.apply(Command::SetControl(device, control, Some(level)))
                .unwrap();
        }
        let changed = apart(&render(&rack), &render(&kit));
        println!("the usual levels: {equal:e}, changed levels: {changed:e}");
        // −140 and −100 dB.
        assert!(equal < 1e-7 && changed < 1e-5, "{equal} {changed}");
    }

    #[test]
    fn the_pads_together_are_each_alone_added() {
        let (mut song, track, pads) = kit_song();
        for (pad, volume_db) in pads.iter().zip([0.0, -3.0, -6.0, 2.0, 0.0, -1.0]) {
            change(&mut song, *pad, |info| info.volume_db = volume_db);
        }
        let without = |song: &Song, out: &dyn Fn(PadId) -> bool| {
            let mut song = song.clone();
            for pad in pads.iter().filter(|pad| out(**pad)) {
                change(&mut song, *pad, |info| info.muted = true);
            }
            render(&song)
        };
        let alone = |song: &Song, pad: PadId| without(song, &|other| other != pad);
        let each: Vec<_> = pads.iter().map(|pad| alone(&song, *pad)).collect();
        assert!(each.iter().all(|sound| peak(sound) > 0.01));
        let dry = render(&song);
        assert!(apart(&dry, &sum(&each)) < 1e-6);

        // An echo on the snare changes only the snare.
        let snare = 1;
        add_effect(&mut song, Chain::Pad(pads[snare]), echo::ID);
        let mut echoed = each.clone();
        echoed[snare] = alone(&song, pads[snare]);
        assert!(apart(&echoed[snare], &each[snare]) > 0.01);
        assert!(apart(&render(&song), &sum(&echoed)) < 1e-6);
        assert!(
            without(&song, &|pad| pad == pads[snare])
                == without(&dry_of(&song), &|pad| pad == pads[snare])
        );

        // One on the track comes after all of them.
        let mut whole = dry_of(&song);
        add_effect(&mut whole, Chain::Track(track), echo::ID);
        assert!(apart(&render(&whole), &dry) > 0.01);
    }

    /// The song without any effects on its pads.
    fn dry_of(song: &Song) -> Song {
        let mut song = song.clone();
        let pads = song.tracks().flat_map(|(_, track)| track.pads());
        let effects = pads.flat_map(|(_, pad)| pad.effects().map(|(id, _)| id));
        let effects: Vec<_> = effects.collect();
        for effect in effects {
            song.apply(Command::RemoveEffect(effect)).unwrap();
        }
        song
    }

    #[test]
    fn the_pan_and_the_controls_of_a_pad_are_its_own() {
        let (mut song, _, pads) = kit_song();
        let (before, _) = render_at(&song, 256);
        change(&mut song, pads[0], |info| info.pan = -1.0);
        let kick_end = 11_000;
        let (left, right) = render_at(&song, 256);
        assert!(peak(&left[..kick_end]) > 0.05 && peak(&right[..kick_end]) == 0.0);
        change(&mut song, pads[0], |info| info.pan = 0.0);
        let snare = song.pad(pads[1]).unwrap().instrument().0;
        song.apply(Command::SetControl(snare, ControlId(1), Some(7.0)))
            .unwrap();
        let (left, _) = render_at(&song, 256);
        // The snare comes with the second beat.
        assert!(left[..23_900] == before[..23_900]);
        assert!(apart(&left[24_000..30_000], &before[24_000..30_000]) > 0.01);
    }

    /// Where the open hat of [`kit_song`] first sounds and is first cut.
    fn first_open_hat(song: &Song) -> Range<usize> {
        let samples = |step: i64| {
            let ticks = (step * TICKS_PER_SIXTEENTH) as f64;
            (ticks * song.tempo().samples_per_tick(RATE.into())).round() as usize
        };
        samples(4)..samples(5)
    }

    #[test]
    fn a_muted_pad_still_cuts_the_others() {
        let (mut song, _, pads) = kit_song();
        for (pad, place) in pads.iter().zip(drum_kit::PLACES) {
            if place.kind != DrumKind::OpenHat {
                change(&mut song, *pad, |info| info.muted = true);
            }
        }
        let cut = render(&song);
        let hat = first_open_hat(&song);
        change(&mut song, pads[4], |info| info.cut_by.clear());
        let whole = render(&song);
        // Up to this very sample they are the same, and the first that differs is the next.
        assert!(cut[..=hat.end] == whole[..=hat.end]);
        assert!(peak(&whole[hat.end..][..240]) > 0.002);
        let differs = (hat.end..).find(|i| cut[*i] != whole[*i]).unwrap();
        assert!(differs <= hat.end + 2, "{differs} {}", hat.end);
        assert_eq!(peak(&cut[hat.end + 240..][..5_000]), 0.0);
        assert!(peak(&whole[hat.end + 240..][..5_000]) > 0.001);
    }

    #[test]
    fn a_solo_inside_a_rack_affects_only_that_rack() {
        let (mut song, _, pads) = kit_song();
        let other = add_track(&mut song, Track::RACK);
        let tom = add_pad(&mut song, other, 45, "freequency.tom");
        add_note(&mut song, other, 45, 3, 100);
        // Solo wins over mute.
        change(&mut song, pads[1], |info| info.muted = true);
        let play = |song: &Song, solo: &[PadId]| {
            let mut playback = playback(RATE, 256, built_in);
            playback.band.set_solo_pads(solo.iter().copied().collect());
            playback.band.play_from(0);
            settle(&mut playback, song);
            hear(&mut playback, 100_000)
        };
        let soloed = play(&song, &[pads[1]]);
        let mut expected = song.clone();
        for pad in &pads {
            let muted = *pad != pads[1];
            change(&mut expected, *pad, |info| info.muted = muted);
        }
        assert!(soloed == play(&expected, &[]));
        assert_ne!(soloed, play(&song, &[]));
        // One that is not in any rack does nothing.
        assert!(play(&song, &[song.new_pad_id()]) == play(&song, &[]));
        // Here nothing else could be silenced.
        assert!(play(&song, &[tom]) == play(&song, &[]));
    }

    #[test]
    fn what_an_effect_of_a_pad_changes_is_heard_in_place_of_that_pad() {
        use fq_devices::utility;

        let (mut song, _, pads) = kit_song();
        let effect = song.new_device_id();
        let new = Box::new(Effect::new(utility::ID));
        song.apply(Command::AddEffect(Chain::Pad(pads[0]), effect, 0, new))
            .unwrap();
        let play = |song: &Song, of| {
            let mut playback = playback(RATE, 256, built_in);
            playback.band.hear_change(of);
            // The fade is over before the song starts.
            settle(&mut playback, song);
            hear(&mut playback, 1_024);
            playback.band.play_from(0);
            settle(&mut playback, song);
            hear(&mut playback, 100_000)
        };
        // It changes nothing, so its pad is silent and the others play on.
        let mut without = song.clone();
        change(&mut without, pads[0], |info| info.muted = true);
        assert_ne!(play(&song, None), play(&without, None));
        assert!(apart(&play(&song, Some(effect)), &play(&without, None)) < 1e-6);
        // Silence in place of the pad's own sound leaves that sound as the change.
        let level = ControlId(utility::LEVEL.0);
        let mut silenced = song.clone();
        let silence = Command::SetControl(effect, level, Some(-60.0));
        silenced.apply(silence).unwrap();
        assert!(apart(&play(&silenced, Some(effect)), &play(&song, None)) < 1e-6);
    }

    #[test]
    fn pads_and_tracks_with_late_effects_stay_in_line() {
        let (mut song, rack) = song(Track::RACK);
        let mut plain = Vec::new();
        for (note, kind) in [(40, "click 0 a"), (41, "click 0 b"), (42, "click 30 c")] {
            plain.push(add_pad(&mut song, rack, note, kind));
            add_note(&mut song, rack, note, 0, 100);
            add_note(&mut song, rack, note, 3, 100);
        }
        let other = add_track(&mut song, "click");
        add_note(&mut song, other, 60, 0, 100);
        add_note(&mut song, other, 60, 3, 100);
        let clicks = |song: &Song| {
            let (mut playback, ..) = testing(Does::Click, 256);
            playback.band.play_from(0);
            settle(&mut playback, song);
            let late = playback.band.latency_samples() as usize;
            let sound = hear(&mut playback, 20_000);
            let clicks = sound.iter().enumerate().filter(|(_, s)| **s != 0.0);
            let clicks: Vec<_> = clicks.map(|(at, s)| (at - late, *s)).collect();
            (late, clicks)
        };
        let (late, expected) = clicks(&song);
        assert_eq!((late, expected.len()), (30, 2));
        assert_eq!(expected[0].0, 0);
        assert!((expected[0].1 - 4.0 * LEVEL).abs() < 1e-6);
        // On one pad, another, the rack itself, and the other track.
        for (chain, effect, late) in [
            (Chain::Pad(plain[0]), "1 72", 72),
            (Chain::Pad(plain[2]), "1 500", 530),
            (Chain::Track(rack), "1 100", 630),
            (Chain::Pad(plain[1]), "1 0", 630),
            (Chain::Track(other), "1 900", 900),
        ] {
            add_effect(&mut song, chain, effect);
            assert_eq!(clicks(&song), (late, expected.clone()), "{effect}");
        }
    }

    #[test]
    fn a_late_effect_added_while_the_song_plays_keeps_the_pads_in_line() {
        let (mut song, rack) = song(Track::RACK);
        let mut pads = Vec::new();
        for (note, kind) in [(40, "click 0 a"), (41, "click 0 b")] {
            pads.push(add_pad(&mut song, rack, note, kind));
            add_note(&mut song, rack, note, 0, 100);
            add_note(&mut song, rack, note, 12, 100);
        }
        let other = add_track(&mut song, "click");
        add_note(&mut song, other, 60, 0, 100);
        add_note(&mut song, other, 60, 12, 100);
        let (mut playback, ..) = testing(Does::Click, 256);
        playback.band.play_from(0);
        settle(&mut playback, &song);
        hear(&mut playback, 10_000);
        for effect in ["1 72", "1 500"] {
            add_effect(&mut song, Chain::Pad(pads[0]), effect);
            settle(&mut playback, &song);
        }
        assert_eq!(playback.band.latency_samples(), 572);
        // The new waits fade in.
        hear(&mut playback, 10_000);
        let sound = hear(&mut playback, 60_000);
        let clicks: Vec<_> = sound.into_iter().filter(|s| *s != 0.0).collect();
        assert_eq!(clicks.len(), 1, "{clicks:?}");
        assert!((clicks[0] - 3.0 * LEVEL).abs() < 1e-6, "{clicks:?}");
    }

    struct Random(u64);

    impl Random {
        fn below(&mut self, limit: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % limit as u64) as usize
        }

        fn one_of<T: Copy>(&mut self, all: &[T]) -> Option<T> {
            (!all.is_empty()).then(|| all[self.below(all.len())])
        }
    }

    /// The most pads, and the most effects on each, while a song is edited.
    const MOST_PADS: usize = 4;
    const MOST_EFFECTS: usize = 2;
    const NOTES: Range<usize> = 40..46;

    /// An edit that a person could make. Pads are of this type, with some latency.
    fn random_edit(song: &mut Song, random: &mut Random, does: &str) -> Vec<Command> {
        let rack = song.tracks().find(|(_, track)| track.kind() == Track::RACK);
        let Some((rack, track)) = rack else {
            return Vec::new();
        };
        let pads: Vec<_> = track.pads().map(|(id, _)| id).collect();
        let note = (NOTES.start + random.below(NOTES.len())) as u8;
        let pad = random.one_of(&pads);
        let effects = pad.and_then(|pad| song.pad(pad)).map(Pad::effects);
        let effects: Vec<_> = effects.into_iter().flatten().map(|(id, _)| id).collect();
        let effect = random.one_of(&effects);
        let mut undo = Vec::new();
        let mut apply = |song: &mut Song, command| undo.extend(song.apply(command).ok());
        // Every pad has a log of its own.
        let id = song.new_device_id();
        let kind = format!("{does} {} {}", [0, 0, 70][random.below(3)], id.number());
        match (random.below(24), pad, effect) {
            (0..=3, ..) if pads.len() < MOST_PADS => {
                let new = Box::new(Pad::new(info(note), id).with_kind(kind));
                apply(song, Command::AddPad(rack, song.new_pad_id(), new));
            }
            (4..=5, Some(pad), _) => apply(song, Command::RemovePad(pad)),
            // Another instrument.
            (6..=7, Some(pad), _) => {
                let info = song.pad(pad).unwrap().info().clone();
                let new = Box::new(Pad::new(info, id).with_kind(kind));
                apply(song, Command::RemovePad(pad));
                apply(song, Command::AddPad(rack, pad, new));
            }
            (8..=12, Some(pad), _) => {
                let mut info = song.pad(pad).unwrap().info().clone();
                match random.below(4) {
                    0 => info.note = note,
                    1 => info.muted = !info.muted,
                    2 => info.volume_db = -(random.below(10) as f32),
                    _ => {
                        let others = pads.iter().filter(|other| **other != pad);
                        info.cut_by = others.filter(|_| random.below(2) == 0).copied().collect();
                    }
                }
                apply(song, Command::ChangePad(pad, info));
            }
            (13..=15, Some(pad), _) if effects.len() < MOST_EFFECTS => {
                let new = ["1 0", "1 72", "-1 0", "0.5 300"][random.below(4)];
                let new = Box::new(Effect::new(new).with_on(random.below(4) > 0));
                apply(song, Command::AddEffect(Chain::Pad(pad), id, 0, new));
            }
            (16..=17, _, Some(effect)) => apply(song, Command::RemoveEffect(effect)),
            (18..=19, _, Some(effect)) => {
                let on = !song.effect(effect).unwrap().is_on();
                apply(song, Command::SwitchEffect(effect, on));
            }
            (20, _, Some(effect)) => apply(song, Command::MoveEffect(effect, 2)),
            (21, ..) => {
                let tempo = Tempo::new(60.0 + random.below(200) as f64).unwrap();
                apply(song, Command::SetTempo(tempo));
            }
            (22, ..) => apply(song, Command::RemoveTrack(rack)),
            _ => {
                let muted = random.below(2) == 0;
                let info = song.track(rack).unwrap().info().clone();
                apply(
                    song,
                    Command::ChangeTrack(rack, TrackInfo { muted, ..info }),
                );
            }
        }
        undo.reverse();
        undo
    }

    /// A rack with notes on every pitch that a pad can have, beside another track.
    fn edited_song() -> Song {
        let (mut song, other) = song("click");
        add_note(&mut song, other, 60, 0, 100);
        let rack = add_track(&mut song, Track::RACK);
        for step in 0..32 {
            for note in NOTES.filter(|note| (step + note).is_multiple_of(3)) {
                add_note(&mut song, rack, note as u8, step as i64, 100);
            }
        }
        song
    }

    /// Edits the song and plays at once. Returns how often the engine had more to do.
    fn edit_and_play(
        song: &mut Song,
        playback: &mut Playback,
        does: &str,
        rounds: usize,
        mut listen: impl FnMut(&[f32]),
    ) -> usize {
        let mut random = Random(0x9E37_79B9_7F4A_7C15);
        let mut undo: Vec<Vec<Command>> = Vec::new();
        let (mut asleep, mut unfinished) = (0, 0);
        for round in 0..rounds {
            let gone = song.tracks().count() == 1;
            if gone || random.below(3) == 0 {
                for command in undo.pop().unwrap_or_default() {
                    song.apply(command).unwrap();
                }
            } else {
                undo.push(random_edit(song, &mut random, does));
            }
            match random.below(20) {
                0 => playback.band.stop(),
                1 | 2 => playback.band.play_from(random.below(20_000) as i64),
                _ => {}
            }
            unfinished += usize::from(!update(playback, song));
            while playback.band.next_played().is_some() {}
            // Sometimes the engine is slow, and many edits come together.
            if round % 300 == 0 {
                asleep = 100;
            }
            asleep -= asleep.min(1);
            if asleep > 0 || random.below(3) == 0 {
                continue;
            }
            // Sometimes there is time for everything to finish.
            let blocks = if random.below(20) == 0 { 30 } else { 1 };
            for _ in 0..blocks {
                listen(&hear(playback, 1 + random.below(512)));
                update(playback, song);
                playback.band.collect_garbage();
            }
        }
        while let Some(commands) = undo.pop_if(|_| song.tracks().count() == 1) {
            for command in commands {
                song.apply(command).unwrap();
            }
        }
        unfinished
    }

    #[test]
    fn no_edit_to_a_rack_clicks() {
        let (mut playback, ..) = testing(Does::Click, 512);
        let mut song = edited_song();
        playback.band.play_from(0);
        let (mut largest, mut last, mut loudest) = (0.0_f32, 0.0_f32, 0.0_f32);
        // The other track only clicks once in each loop, so it is silenced.
        let other = song.tracks().next().unwrap().0;
        let info = song.track(other).unwrap().info().clone();
        let info = TrackInfo {
            muted: true,
            ..info
        };
        song.apply(Command::ChangeTrack(other, info)).unwrap();
        let unfinished = edit_and_play(&mut song, &mut playback, "drone", 6_000, |sound| {
            for sample in sound {
                largest = largest.max((sample - last).abs());
                loudest = loudest.max(sample.abs());
                last = *sample;
            }
        });
        assert!(unfinished > 1_000, "{unfinished}");
        assert!(loudest > 2.0 * LEVEL, "{loudest}");
        // One fade moves by 0.00002 for each sample, so this is about 24 of them at once. One
        // pad that came or went at once would make a step of 0.0035 at its quietest.
        assert!(largest < 0.0005, "{largest}");
    }

    #[test]
    fn every_pad_plays_the_right_notes_after_any_edits() {
        let (mut playback, logs, _) = testing(Does::Click, 512);
        let mut song = edited_song();
        playback.band.play_from(0);
        edit_and_play(&mut song, &mut playback, "click", 6_000, |_| {});
        let rack = |song: &Song| {
            let mut tracks = song.tracks();
            tracks
                .find(|(_, track)| track.kind() == Track::RACK)
                .unwrap()
                .0
        };
        // Something is there to hear.
        for note in NOTES {
            let kind = format!("click 0 new {note}");
            let pad = Pad::new(info(note as u8), song.new_device_id()).with_kind(kind);
            let add = Command::AddPad(rack(&song), song.new_pad_id(), Box::new(pad));
            let _ = song.apply(add);
        }
        let pads = |song: &Song| {
            let track = song.track(rack(song)).unwrap();
            let pads = track.pads();
            let pads = pads.map(|(id, pad)| (id, pad.info().clone(), pad.kind().to_string()));
            pads.collect::<Vec<_>>()
        };
        let all = pads(&song);
        assert_eq!(all.len(), NOTES.len());
        // Each is cut by the one after it, besides what the edits left.
        for (i, (pad, ..)) in all.iter().enumerate() {
            let next = all[(i + 1) % all.len()].0;
            change(&mut song, *pad, |info| {
                info.cut_by.insert(next);
            });
        }
        playback.band.stop();
        settle(&mut playback, &song);
        for _ in 0..60 {
            hear(&mut playback, 512);
        }
        for (.., kind) in pads(&song) {
            let log = log_of(&logs, &kind);
            let log = log.lock().unwrap();
            assert!(log.down.is_empty(), "a note of {kind} sticks");
        }
        playback.band.play_from(0);
        settle(&mut playback, &song);
        let begin = |kind: &str| log_of(&logs, kind).lock().unwrap().samples;
        let begins: Vec<_> = pads(&song).iter().map(|(.., kind)| begin(kind)).collect();
        for _ in 0..200 {
            hear(&mut playback, 500);
        }
        let spt = song.tempo().samples_per_tick(RATE.into());
        // It starts again at the end of the loop, so only one pass is compared.
        let end = ((song.loop_length() as f64 * spt) as usize).min(100_000) - 10;
        let track = song.track(rack(&song)).unwrap();
        let notes = track.clips().flat_map(|(_, clip)| clip.notes());
        let notes: Vec<_> = notes
            .map(|(_, note)| ((note.start as f64 * spt).round() as usize, note.pitch))
            .filter(|(at, _)| *at < end)
            .collect();
        let of = |pitch: u8| {
            let own = notes.iter().filter(|note| note.1 == pitch);
            let mut own: Vec<_> = own.map(|(at, _)| *at).collect();
            own.sort_unstable();
            own
        };
        let mut cut_in_time = 0;
        for ((_, info, kind), begin) in pads(&song).iter().zip(begins) {
            let log = log_of(&logs, kind);
            let log = log.lock().unwrap();
            let hits = log.hits.iter().filter(|(at, _)| *at >= begin);
            let hits: Vec<_> = hits
                .map(|(at, _)| at - begin)
                .filter(|at| *at < end)
                .collect();
            assert_eq!(hits, of(info.note), "{kind}");
            assert!(!hits.is_empty());
            // It is cut by the others, unless nothing sounded since the last time.
            let cutting: BTreeSet<_> = pads(&song)
                .iter()
                .filter(|(id, ..)| info.cut_by.contains(id))
                .flat_map(|(_, info, _)| of(info.note))
                .collect();
            let cuts = log.cuts.iter().filter(|at| **at >= begin);
            let cuts: BTreeSet<_> = cuts.map(|at| at - begin).filter(|at| *at < end).collect();
            assert!(cuts.is_subset(&cutting), "{kind}");
            let mut sounds = false;
            for at in hits
                .iter()
                .copied()
                .chain(cutting.iter().copied())
                .collect::<BTreeSet<_>>()
            {
                assert!(
                    cuts.contains(&at) || !sounds || !cutting.contains(&at),
                    "{kind}"
                );
                sounds = hits.contains(&at) || (sounds && !cuts.contains(&at));
                cut_in_time += usize::from(cuts.contains(&at));
            }
        }
        assert!(cut_in_time > 5, "{cut_in_time}");
    }

    #[test]
    fn letters_and_midi_play_cut_and_record_as_on_any_track() {
        for midi in [false, true] {
            let (mut song, rack) = song(Track::RACK);
            let closed = add_pad(&mut song, rack, 42, "click 0 closed");
            let open = add_pad(&mut song, rack, 46, "click 0 open");
            change(&mut song, open, |info| info.cut_by = [closed].into());
            let (mut playback, logs, _) = testing(Does::Click, 256);
            playback.band.play_from(0);
            settle(&mut playback, &song);
            let (mut sender, mut keeper) = live_queue();
            if midi {
                let queue = keeper.lend().unwrap();
                playback.band.listen(rack, queue).unwrap();
            }
            let mut play = |playback: &mut Playback, note| {
                if midi {
                    sender.send(note);
                } else {
                    playback.band.play_live(rack, note).unwrap();
                }
            };
            let from = log_of(&logs, "click 0 open").lock().unwrap().samples;
            hear(&mut playback, 100);
            play(&mut playback, live(1, press(46)));
            hear(&mut playback, 256);
            // No pad has this one, but it can still be recorded.
            play(&mut playback, live(2, press(47)));
            play(&mut playback, live(3, press(42)));
            play(&mut playback, live(1, LiveAction::End));
            hear(&mut playback, 256);
            {
                let (open, closed) = (
                    log_of(&logs, "click 0 open"),
                    log_of(&logs, "click 0 closed"),
                );
                let (open, closed) = (open.lock().unwrap(), closed.lock().unwrap());
                assert_eq!(open.hits, [(from + 100, 46)]);
                assert_eq!(open.cuts, [from + 356]);
                assert!(open.down.is_empty());
                assert_eq!(closed.hits, [(from + 356, 42)]);
                assert_eq!(closed.down.len(), 1);
            }
            if midi {
                playback.band.stop_listening(rack, 0..=9, 0).unwrap();
            } else {
                playback.band.end_live(rack, 0..=9, 0).unwrap();
            }
            hear(&mut playback, 256);
            let closed = log_of(&logs, "click 0 closed");
            assert!(closed.lock().unwrap().down.is_empty());
            // The recorder hears of everything, as on any other track.
            let news = std::iter::from_fn(|| playback.band.next_played());
            let news = news.map(|(track, played)| match played {
                Played::Note { note, place } => {
                    assert!(track == rack && place.is_some());
                    (note.key.0, note.action)
                }
                Played::Stopped { .. } => panic!("it is still playing"),
            });
            let expected = [
                (1, press(46)),
                (2, press(47)),
                (3, press(42)),
                (1, LiveAction::End),
                (2, LiveAction::End),
                (3, LiveAction::End),
            ];
            assert_eq!(news.collect::<Vec<_>>(), expected);
        }
    }

    #[test]
    fn a_pad_with_a_fault_is_silent_and_the_others_play() {
        for in_effect in [false, true] {
            let (mut song, rack) = song(Track::RACK);
            let kinds = ["drone 0 good", "drone 0 bad"];
            let [_, bad] = [(40, kinds[0]), (41, kinds[1])]
                .map(|(note, kind)| add_pad(&mut song, rack, note, kind));
            let (mut playback, _, broken) = testing(Does::Drone, 256);
            settle(&mut playback, &song);
            hear(&mut playback, 512);
            let level = |playback: &mut Playback| *hear(playback, 256).last().unwrap();
            assert!((level(&mut playback) - 2.0 * LEVEL).abs() < 1e-6);
            assert_eq!(playback.band.fault(), None);
            if in_effect {
                add_effect(&mut song, Chain::Pad(bad), "NaN 0");
                update(&mut playback, &song);
            } else {
                broken.store(true, Ordering::Relaxed);
            }
            assert!((level(&mut playback) - LEVEL).abs() < 1e-6);
            // The track is named, but it still plays.
            assert_eq!(playback.band.fault(), Some(Fault::Track(rack)));
            assert!(playback.band.remove_failed() && !playback.band.remove_failed());
            assert_eq!(playback.band.fault(), Some(Fault::Track(rack)));
            assert!(!playback.band.has_failed(rack));
            settle(&mut playback, &song);
            assert!((level(&mut playback) - LEVEL).abs() < 1e-6);
            // It comes back if it is removed and that is undone.
            broken.store(false, Ordering::Relaxed);
            if in_effect {
                let effect = song.pad(bad).unwrap().effects().next().unwrap().0;
                song.apply(Command::RemoveEffect(effect)).unwrap();
            }
            let undo = song.apply(Command::RemovePad(bad)).unwrap();
            settle(&mut playback, &song);
            assert_eq!(playback.band.fault(), None);
            song.apply(undo).unwrap();
            settle(&mut playback, &song);
            hear(&mut playback, 512);
            assert!((level(&mut playback) - 2.0 * LEVEL).abs() < 1e-6);
        }
    }

    #[test]
    fn a_pad_that_this_version_cannot_play_is_silent() {
        let (mut song, rack) = song(Track::RACK);
        let odd = add_pad(&mut song, rack, 36, "org.example.gong");
        // An effect is no instrument.
        add_pad(&mut song, rack, 37, echo::ID);
        add_pad(&mut song, rack, 38, "freequency.snare");
        let effect = add_effect(&mut song, Chain::Pad(odd), "org.example.shimmer");
        for note in [36, 37] {
            add_note(&mut song, rack, note, 0, 127);
        }
        add_note(&mut song, rack, 38, 4, 127);
        let mut playback = playback(RATE, 256, built_in);
        playback.band.play_from(0);
        settle(&mut playback, &song);
        assert!(playback.band.unknown_effects().eq([(rack, effect)]));
        assert_eq!(peak(&hear(&mut playback, 23_000)), 0.0);
        assert!(peak(&hear(&mut playback, 5_000)) > 0.05);
    }

    #[test]
    fn a_file_goes_through_the_track_of_a_rack_beside_its_pads() {
        let (song, track, _) = kit_song();
        // How loud the file is where it is on and off the track in turn.
        let listen = |db: f32| {
            let mut playback = playback(RATE, 256, built_in);
            settle(&mut playback, &song);
            playback.band.set_file_volume(db);
            playback.band.play_from(0);
            let level = fq_devices::sampler::prepare(RATE, vec![0.25; 480_000], None);
            playback.band.play_file(FilePlay {
                sound: level.unwrap(),
                start: FileStart::Now,
                through: Some(track),
                tune: 0.0,
            });
            let mut heard = Vec::new();
            for block in 0..600 {
                playback
                    .band
                    .set_file_track((block / 50 % 2 == 0).then_some(track));
                update(&mut playback, &song);
                heard.extend(hear(&mut playback, 256));
                playback.band.collect_garbage();
            }
            heard
        };
        let (with, without) = (listen(0.0), listen(-60.0));
        let alone = without.iter().take(100_000);
        assert!(
            alone.fold(0.0_f32, |peak, s| peak.max(s.abs())) > 0.05,
            "the pads play"
        );
        // After the first fade of a new sound.
        for (i, (with, without)) in with.iter().zip(&without).enumerate().skip(1_024) {
            assert!(
                (with - without - 0.25).abs() < 2e-3,
                "{i}: {with} {without}"
            );
        }
    }

    #[test]
    fn a_rack_without_pads_is_silent_and_costs_one_node() {
        let (mut song, rack) = song(Track::RACK);
        add_note(&mut song, rack, 36, 0, 127);
        let mut playback = playback(RATE, 256, built_in);
        playback.band.play_from(0);
        settle(&mut playback, &song);
        assert_eq!(peak(&hear(&mut playback, 5_000)), 0.0);
        let (dealer, controls) = fq_engine::dealer::Dealer::new();
        drop(dealer);
        let empty = Rack::new(controls, Arc::default(), NodeId(7));
        assert_eq!(empty.stops(NodeId(3), true).len(), 1);
        assert_eq!(empty.latency(), 0);
    }

    #[test]
    fn an_export_waits_for_the_echo_of_a_pad() {
        let export = |song: &Song| {
            let sounds = Sounds::default();
            let sound = render_to_end(song, &sounds, built_in, RATE, &mut |_| true);
            sound.unwrap().unwrap().0
        };
        let (mut song, rack) = song(Track::RACK);
        let hat = add_pad(&mut song, rack, 42, "freequency.closed-hat");
        add_note(&mut song, rack, 42, 31, 127);
        let dry = export(&song);
        let echo = add_effect(&mut song, Chain::Pad(hat), echo::ID);
        // The longest time leaves a second of silence before the first echo.
        let descriptor = fq_devices::create(echo::ID).unwrap().descriptor();
        for control in &descriptor.parameters {
            if control.name == "Time"
                && let fq_engine::device::ParameterKind::Choice { names, .. } = &control.kind
            {
                let last = Some((names.len() - 1) as f32);
                song.apply(Command::SetControl(echo, ControlId(control.id.0), last))
                    .unwrap();
            }
        }
        let wet = export(&song);
        let later = peak(&wet[dry.len()..]);
        assert!(wet.len() > dry.len() + 24_000 && later > 0.001, "{later}");
    }

    #[test]
    fn a_rack_beside_other_tracks_changes_nothing_in_them() {
        let (mut plain, track) = song(Track::SYNTH);
        for (pitch, start) in [(48, 0), (60, 2), (64, 7), (67, 16)] {
            add_note(&mut plain, track, pitch, start, 90);
        }
        let expected = render(&plain);
        let mut both = plain.clone();
        let rack = add_track(&mut both, Track::RACK);
        let synth = add_pad(&mut both, rack, 36, synth::ID);
        assert!(render(&both) == expected);
        // The synth is slightly late, on a pad as on a track.
        add_note(&mut both, rack, 36, 0, 90);
        assert!(render(&both) != expected);
        change(&mut both, synth, |info| {
            info.volume_db = TrackInfo::SILENT_DB
        });
        assert!(render(&both) == expected);
    }

    #[test]
    fn another_song_and_a_removed_rack_fade_out() {
        let (mut song, rack) = song(Track::RACK);
        add_track(&mut song, "drone");
        add_pad(&mut song, rack, 40, "drone 0 a");
        let (mut playback, logs, _) = testing(Does::Drone, 256);
        settle(&mut playback, &song);
        hear(&mut playback, 512);
        let old = log_of(&logs, "drone 0 a");
        let mut last = 2.0 * LEVEL;
        let mut follow = |playback: &mut Playback, song: &Song| {
            for _ in 0..80 {
                update(playback, song);
                for sample in hear(playback, 256) {
                    assert!((sample - last).abs() < 1.1 * 4.0 * LEVEL / FADE as f32);
                    last = sample;
                }
                playback.band.collect_garbage();
            }
            last
        };
        let undo = song.apply(Command::RemoveTrack(rack)).unwrap();
        assert!((follow(&mut playback, &song) - LEVEL).abs() < 1e-6);
        // Nobody holds it any more, apart from this test and its list.
        song.apply(undo).unwrap();
        follow(&mut playback, &song);
        assert!(!Arc::ptr_eq(&old, &log_of(&logs, "drone 0 a")));
        let old = log_of(&logs, "drone 0 a");
        playback.band.start_another_song();
        follow(&mut playback, &song);
        assert!(!Arc::ptr_eq(&old, &log_of(&logs, "drone 0 a")));
        assert_eq!(Arc::strong_count(&old), 1);
    }

    // Pads with a sound of their own.

    const OWN_PITCH: ControlId = ControlId(6);

    /// Never silent, and different for each seed.
    fn recording(seed: u32, frames: u32) -> Vec<f32> {
        let level = |i| ((i * (seed + 3)) % 97) as f32 / 97.0 * 0.4 + 0.05;
        (0..frames).map(level).collect()
    }

    fn zone(file: &str, frames: usize) -> Zone {
        Zone::whole(SoundFile {
            file: file.into(),
            name: "Snare 02.wav".into(),
            sample_rate: RATE,
            frames: frames as u64,
        })
    }

    /// A pad that plays this file as it was recorded.
    fn add_sound(song: &mut Song, track: TrackId, note: u8, zone: Option<Zone>) -> PadId {
        let id = add_pad(song, track, note, sampler::ID);
        let device = song.pad(id).unwrap().instrument().0;
        let own = Command::SetControl(device, OWN_PITCH, Some(note.into()));
        song.apply(own).unwrap();
        song.apply(Command::SetZone(device, zone.map(Box::new)))
            .unwrap();
        id
    }

    const SNARE: &str = "0000000000000001.wav";
    const CLAP: &str = "0000000000000002.wav";

    fn sounds() -> Sounds {
        let mut sounds = Sounds::default();
        for (seed, file) in [SNARE, CLAP].into_iter().enumerate() {
            let sound = recording(seed as u32, 9_000);
            sounds.insert(file.into(), sampler::prepare(RATE, sound, None).unwrap());
        }
        sounds
    }

    #[test]
    fn each_pad_plays_its_own_sound_sample_for_sample() {
        let (mut song, track) = song(Track::RACK);
        add_sound(&mut song, track, 38, Some(zone(SNARE, 9_000)));
        add_sound(&mut song, track, 39, Some(zone(CLAP, 9_000)));
        // One waits for its file, and one never had any.
        add_sound(
            &mut song,
            track,
            40,
            Some(zone("0000000000000003.wav", 9_000)),
        );
        add_sound(&mut song, track, 41, None);
        // Each note is shorter than its sound, which still plays to its end.
        for (step, pitch) in [(0, 38), (4, 39), (6, 40), (7, 41)] {
            add_note(&mut song, track, pitch, step, 127);
        }
        let mut expected = vec![0.0; 60_000];
        for (seed, start) in [(0, 0), (1, 24_000)] {
            expected[start..start + 9_000].copy_from_slice(&recording(seed, 9_000));
        }
        for block in [1, 64, 256, 1_000] {
            let (left, right) =
                render_offline(&song, &sounds(), 0, built_in, RATE, block, 60_000).unwrap();
            assert!(left == expected && right == expected, "blocks of {block}");
        }
    }

    #[test]
    fn a_pad_gets_another_sound_while_the_song_plays() {
        let (mut song, track) = song(Track::RACK);
        let pad = add_sound(&mut song, track, 38, Some(zone(SNARE, 9_000)));
        for step in 0..32 {
            add_note(&mut song, track, 38, step, 127);
        }
        let device = song.pad(pad).unwrap().instrument().0;
        let mut ready = Sounds::default();
        let Playback {
            mut engine,
            mut band,
            ..
        } = playback(RATE, 256, built_in);
        // The song starts again every two bars, and each of them is 96,000 samples.
        let mut next_beat = |band: &mut crate::Band, song: &Song, ready: &Sounds| {
            let mut heard = Vec::new();
            for _ in 0..125 {
                band.update(song, ready).unwrap();
                let (mut left, mut right) = ([0.0; 96], [0.0; 96]);
                engine.render(&mut left, &mut right);
                heard.extend(left);
            }
            heard.split_off(6_000)
        };
        band.play_from(0);
        assert_eq!(peak(&next_beat(&mut band, &song, &ready)), 0.0);
        // Its file is ready only now.
        ready = sounds();
        next_beat(&mut band, &song, &ready);
        let expected = |seed| recording(seed, 6_000);
        let same = |heard: &[f32], seed| apart(&heard[500..], &expected(seed)[500..]) < 1e-6;
        assert!(same(&next_beat(&mut band, &song, &ready), 0));
        song.apply(Command::SetZone(device, Some(Box::new(zone(CLAP, 9_000)))))
            .unwrap();
        next_beat(&mut band, &song, &ready);
        assert!(same(&next_beat(&mut band, &song, &ready), 1));
        song.apply(Command::SetZone(device, None)).unwrap();
        next_beat(&mut band, &song, &ready);
        assert_eq!(peak(&next_beat(&mut band, &song, &ready)), 0.0);
        assert_eq!(band.fault(), None);
    }

    #[test]
    fn the_level_of_each_pad_is_after_its_instrument_and_its_effects() {
        let (mut song, track) = song(Track::RACK);
        let snare = add_sound(&mut song, track, 38, Some(zone(SNARE, 9_000)));
        let clap = add_sound(&mut song, track, 39, Some(zone(CLAP, 9_000)));
        add_note(&mut song, track, 38, 0, 127);
        change(&mut song, snare, |info| info.volume_db = -60.0);
        let effect = add_effect(&mut song, Chain::Pad(snare), "0.5 0");
        let (mut playback, ..) = testing(Does::Drone, 256);
        playback.band.set_pad_maker(Box::new(fq_devices::create));
        let [snare, clap] = [snare, clap].map(|pad| song.pad(pad).unwrap().instrument().0);
        for watched in [None, Some(track)] {
            playback.band.watch_levels(watched);
            playback.band.play_from(0);
            for _ in 0..20 {
                playback.band.update(&song, &sounds()).unwrap();
                hear(&mut playback, 256);
            }
            let mut take = |id| playback.band.take_device_peak(Some(id)).left;
            let expected = watched.map_or(0.0, |_| peak(&recording(0, 5_000)));
            assert_eq!(take(snare), expected);
            assert_eq!(take(effect), expected / 2.0);
            assert_eq!((take(clap), take(snare)), (0.0, 0.0));
        }
    }

    #[test]
    fn a_compressor_on_a_pad_says_what_it_did() {
        let (mut song, track) = song(Track::RACK);
        let snare = add_sound(&mut song, track, 38, Some(zone(SNARE, 9_000)));
        add_note(&mut song, track, 38, 0, 127);
        let effect = add_effect(&mut song, Chain::Pad(snare), compressor::ID);
        // The same one on the whole track has readings of its own.
        let whole = add_effect(&mut song, Chain::Track(track), compressor::ID);
        let quieter = Command::SetControl(whole, ControlId(compressor::STRENGTH.0), Some(1.0));
        song.apply(quieter).unwrap();
        let sounds = sounds();
        // All of the sound, and a bit more, which is silent.
        let played = recording(0, 9_000);
        let energy: f64 = played.iter().map(|s| 2.0 * f64::from(*s).powi(2)).sum();
        for watched in [None, Some(track)] {
            let mut playback = playback(RATE, 256, built_in);
            playback.band.watch_levels(watched);
            playback.band.play_from(0);
            let mut heard = Vec::new();
            for _ in 0..40 {
                playback.band.update(&song, &sounds).unwrap();
                heard.extend(hear(&mut playback, 256));
            }
            let readings = [effect, whole].map(|id| playback.band.take_device_reading(id));
            if watched.is_none() {
                assert_eq!(readings, [None, None]);
                continue;
            }
            let [pad, whole] = readings.map(Option::unwrap);
            assert_eq!(pad.level, peak(&played));
            assert!(pad.down_db > 1.0, "{pad:?}");
            let same = |a: f64, b: f64| (10.0 * (a / b).log10()).abs() < 0.01;
            assert!(same(pad.energy_in, energy), "{pad:?}, {energy}");
            let energy: f64 = heard.iter().map(|s| 2.0 * f64::from(*s).powi(2)).sum();
            assert!(same(pad.energy_out, energy), "{pad:?}, {energy}");
            assert!(same(whole.energy_in, energy), "{whole:?}, {energy}");
            assert_eq!((whole.level, whole.down_db), (peak(&heard), 0.0));
        }
    }

    #[test]
    fn more_new_sounds_than_a_pad_takes_at_once_end_with_the_last() {
        let (mut song, track) = song(Track::RACK);
        let pad = add_sound(&mut song, track, 38, Some(zone(CLAP, 9_000)));
        add_note(&mut song, track, 38, 0, 127);
        let device = song.pad(pad).unwrap().instrument().0;
        let mut playback = playback(RATE, 256, built_in);
        let sounds = sounds();
        while !playback.band.update(&song, &sounds).unwrap() {
            hear(&mut playback, 256);
        }
        let mut was_full = false;
        for number in 0..100 {
            let mut zone = zone(if number == 99 { SNARE } else { CLAP }, 9_000);
            zone.end -= if number == 99 { 0 } else { number };
            song.apply(Command::SetZone(device, Some(Box::new(zone))))
                .unwrap();
            was_full |= !playback.band.update(&song, &sounds).unwrap();
        }
        assert!(was_full);
        playback.band.play_from(0);
        while !playback.band.update(&song, &sounds).unwrap() {
            assert_eq!(peak(&hear(&mut playback, 256)), 0.0);
        }
        assert!(hear(&mut playback, 256) == recording(0, 256));
    }

    // The dials of the whole kit.

    const TURNED: KitDials = KitDials {
        pitch: -3.0,
        length: 0.5,
        punch: 0.75,
    };

    fn turn(song: &mut Song, track: TrackId, dials: KitDials) {
        song.apply(Command::SetKitDials(track, dials)).unwrap();
    }

    fn set(song: &mut Song, pad: PadId, control: u32, value: f32) {
        let device = song.pad(pad).unwrap().instrument().0;
        let command = Command::SetControl(device, ControlId(control), Some(value));
        song.apply(command).unwrap();
    }

    #[test]
    fn kit_dials_sound_as_if_each_drum_had_been_turned() {
        let (mut song, track, pads) = kit_song();
        // The kick has a pitch and a length of its own, which the dials start from.
        set(&mut song, pads[0], 1, 2.0);
        set(&mut song, pads[0], 2, 150.0);
        let plain = render(&song);

        let mut by_hand = song.clone();
        for pad in &pads {
            let (pitch, length) = if *pad == pads[0] {
                (-1.0, 75.0)
            } else {
                (-3.0, 50.0)
            };
            set(&mut by_hand, *pad, 1, pitch);
            set(&mut by_hand, *pad, 2, length);
            set(&mut by_hand, *pad, 3, 75.0);
        }
        let mut turned = song.clone();
        turn(&mut turned, track, TURNED);
        assert!(render(&turned) == render(&by_hand));
        assert!(apart(&render(&turned), &plain) > 0.05);
        // The pads' own settings are as they were.
        assert_eq!(
            turned.sound(turned.pad(pads[0]).unwrap().instrument().0),
            song.sound(song.pad(pads[0]).unwrap().instrument().0)
        );

        // Back in the middle, every sample is as before.
        turn(&mut turned, track, KitDials::default());
        assert!(render(&turned) == plain);
    }

    #[test]
    fn kit_dials_come_back_to_the_middle_while_playing_without_a_trace() {
        let (mut song, track, _) = kit_song();
        let heard = |turns: bool, song: &mut Song| {
            let mut playback = playback(RATE, 256, built_in);
            settle(&mut playback, song);
            if turns {
                turn(song, track, TURNED);
                settle(&mut playback, song);
                turn(song, track, KitDials::default());
                settle(&mut playback, song);
            }
            playback.band.play_from(0);
            let mut sound = Vec::new();
            for _ in 0..400 {
                update(&mut playback, song);
                sound.extend(hear(&mut playback, 256));
            }
            sound
        };
        let plain = heard(false, &mut song);
        assert!(peak(&plain) > 0.05);
        assert!(heard(true, &mut song) == plain);
    }

    #[test]
    fn kit_dials_tune_and_shorten_sound_files() {
        let (mut song, track) = song(Track::RACK);
        let pad = add_sound(&mut song, track, 38, Some(zone(SNARE, 9_000)));
        add_note(&mut song, track, 38, 0, 127);
        let render = |song: &Song| {
            render_offline(song, &sounds(), 0, built_in, RATE, 256, 30_000)
                .unwrap()
                .0
        };
        let plain = render(&song);
        let mut by_hand = song.clone();
        set(&mut by_hand, pad, 2, -3.0);
        let mut shorter = zone(SNARE, 9_000);
        shorter.end = 4_500;
        let device = by_hand.pad(pad).unwrap().instrument().0;
        by_hand
            .apply(Command::SetZone(device, Some(Box::new(shorter))))
            .unwrap();
        turn(&mut song, track, TURNED);
        assert!(render(&song) == render(&by_hand));
        assert!(apart(&render(&song), &plain) > 0.05);
        turn(&mut song, track, KitDials::default());
        assert!(render(&song) == plain);
    }

    #[test]
    fn turning_a_kit_dial_does_not_restart_a_hit() {
        let (mut song, track) = song(Track::RACK);
        add_sound(&mut song, track, 38, Some(zone(SNARE, 9_000)));
        add_note(&mut song, track, 38, 0, 127);
        let mut playback = playback(RATE, 96, built_in);
        let ready = sounds();
        for _ in 0..200 {
            if playback.band.update(&song, &ready).unwrap() {
                break;
            }
            hear(&mut playback, 96);
        }
        playback.band.play_from(0);
        let mut heard = Vec::new();
        for block in 0..80 {
            if block == 20 {
                turn(
                    &mut song,
                    track,
                    KitDials {
                        pitch: 7.0,
                        length: 0.5,
                        punch: 1.0,
                    },
                );
            }
            playback.band.update(&song, &ready).unwrap();
            heard.extend(hear(&mut playback, 96));
        }
        // It goes on as recorded, up to the new end.
        let recorded = recording(0, 9_000);
        assert!(apart(&heard[100..4_000], &recorded[100..4_000]) < 1e-6);
        assert_eq!(peak(&heard[4_900..]), 0.0);
    }
}
