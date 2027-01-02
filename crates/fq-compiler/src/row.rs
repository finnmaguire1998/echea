//! Keeps the effects after one track's instrument as they are in the song.
//!
//! An effect only leaves the row, or changes places, while the sound goes past it. So nobody
//! hears it go. If it delays the sound, the sound also has to go past it with no delay.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use fq_devices::compressor;
use fq_engine::align::{Align, AlignControls};
use fq_engine::device::{Device, ParameterDescriptor, ParameterId};
use fq_engine::effect::{EffectControls, EffectNode, EffectState};
use fq_engine::meter::{Peak, Reading};
use fq_engine::plan::{Node, NodeId};
use fq_engine::song_time::SongTime;
use fq_model::{Chain, ControlId, DeviceId, Effect, Sound, Track};

use crate::align::Stop;

/// Makes an effect of this type, or `None` if this version has none.
pub(crate) type MakeEffect = Box<dyn FnMut(&str) -> Option<Box<dyn Device>> + Send>;

/// The plan that comes next, which has no number yet.
const NEXT_PLAN: u64 = u64::MAX;

/// Every control of a device, and the value that it has.
pub(crate) type Controls = Vec<(ParameterDescriptor, f32)>;

/// A new device has every default.
pub(crate) fn new_controls(parameters: &[ParameterDescriptor]) -> Controls {
    let controls = parameters.iter();
    let controls = controls.map(|control| (control.clone(), control.default_value()));
    controls.collect()
}

/// Sends the values that differ. Returns whether there was room for all of them. If not, the
/// rest differ next time too.
pub(crate) fn send_controls(
    controls: &mut Controls,
    sound: &Sound,
    mut send: impl FnMut(ParameterId, f32) -> bool,
) -> bool {
    for (control, sent) in controls {
        let value = sound.control(ControlId(control.id.0));
        let value = value.and_then(|value| control.limit(value));
        let value = value.unwrap_or(control.default_value());
        if *sent != value {
            if !send(control.id, value) {
                return false;
            }
            *sent = value;
        }
    }
    true
}

/// What a row needs from the band.
pub(crate) struct Tools<'a> {
    pub sample_rate: f64,
    pub max_frames: usize,
    pub make_effect: &'a mut MakeEffect,
    pub next_node: &'a mut u32,
    /// The number of a plan that the engine is certainly playing. Or a later one.
    pub playing_plan: u64,
    /// The song's [`silent_effects`](fq_model::Song::silent_effects). None of them is made.
    pub silent: &'a BTreeSet<DeviceId>,
    /// The song's [`links`](fq_model::Song::links).
    pub links: &'a BTreeMap<DeviceId, Chain>,
}

/// For an effect that can listen to another track or pad, which is a compressor. The sound
/// that it hears and its own sound each wait for the other, so that both left the start at the
/// same time. The nodes are there from the start, also with nothing to listen to. So they
/// hold the sound that they need when a link is made or dropped, and the wait can fade.
///
/// ```text
/// effect before ─ main wait ─┐
///                            ├─ effect
/// other track ─── side wait ─┘
/// ```
struct Key {
    /// `None` is its own track.
    from: Option<Chain>,
    main: Waiting,
    side: Waiting,
}

/// A node that holds sound back.
struct Waiting {
    id: NodeId,
    /// Until a plan has taken it.
    node: Option<Box<dyn Node>>,
    align: AlignControls,
    /// The wait that it was last given.
    wait: u32,
}

impl Waiting {
    fn new(tools: &mut Tools<'_>) -> Self {
        let (node, align) = Align::new(tools.sample_rate, 0);
        // Never used again, because the engine keeps the old nodes of a track for a while.
        let id = NodeId(*tools.next_node);
        *tools.next_node += 1;
        Self {
            id,
            node: Some(Box::new(node)),
            align,
            wait: 0,
        }
    }

    fn set_wait(&mut self, waits: &HashMap<NodeId, u32>) {
        self.wait = waits.get(&self.id).copied().unwrap_or(0);
        self.align.set_wait(self.wait);
    }

    /// As [`set_wait`](Self::set_wait), with no fade, if no plan has taken it yet.
    fn set_first_wait(&mut self, waits: &HashMap<NodeId, u32>, sample_rate: f64) {
        let wait = waits.get(&self.id).copied().unwrap_or(0);
        if self.node.is_some() && self.wait != wait {
            let (node, align) = Align::new(sample_rate, wait);
            self.node = Some(Box::new(node));
            (self.align, self.wait) = (align, wait);
        }
    }
}

/// An effect in the graph that listens to another track or pad, which the graph does not have
/// yet. The effect's stop reads `main`, and `side` reads nothing that matters.
pub(crate) struct Link {
    pub effect: NodeId,
    pub main: NodeId,
    pub side: NodeId,
    pub from: Chain,
}

/// What an update did.
pub(crate) struct Updated {
    /// Every effect has its controls.
    pub controlled: bool,
    /// The effects or their order changed, so the engine needs a new plan.
    pub changed: bool,
    /// Nothing is left to do, apart from sending that plan.
    pub done: bool,
}

pub(crate) struct Row {
    time: Arc<SongTime>,
    /// In the order that the engine has, or will have with the next plan.
    places: Vec<Place>,
    /// New effects, until the others have made room.
    arriving: Vec<Place>,
    /// Effects that this version cannot play.
    unknown: Vec<(DeviceId, String)>,
}

/// One effect in the engine.
struct Place {
    id: DeviceId,
    kind: String,
    node_id: NodeId,
    /// Until a plan has taken it.
    node: Option<Box<dyn Node>>,
    effect: EffectControls,
    controls: Controls,
    /// The last one asked for.
    state: EffectState,
    /// The effect must not be heard before the engine plays this plan, because it is
    /// somewhere else in the plans before.
    from_plan: u64,
    /// It is late and has a new place, so the sound that waits inside is not whole yet.
    starts_afresh: bool,
    /// What it listens to, if not its own track.
    key: Option<Box<Key>>,
}

impl Place {
    fn is(&self, id: DeviceId, effect: &Effect) -> bool {
        self.id == id && self.kind == effect.kind()
    }

    fn set_state(&mut self, state: EffectState) {
        self.effect.set_state(state);
        self.state = state;
    }

    /// Whether the effect delays the sound, also while it is not heard.
    fn is_late(&self) -> bool {
        self.effect.latency_samples() > 0
    }

    /// Whether a late effect can leave `Straight`. `plays` says whether the engine has it in
    /// its place.
    fn is_ready(&mut self, plays: bool) -> bool {
        if plays && self.starts_afresh {
            self.effect.start_afresh();
            self.starts_afresh = false;
        }
        plays && (self.state != EffectState::Straight || self.effect.is_settled())
    }

    /// Stops listening, before the effect leaves the row. Returns whether the graph changed,
    /// and whether the sound no longer waits for what it listened to, so that the waiting
    /// node can go without a jump.
    fn let_go(&mut self) -> (bool, bool) {
        let Some(key) = &mut self.key else {
            return (false, true);
        };
        let changed = key.from.take().is_some();
        let main = &key.main;
        // One that no plan has taken was never heard.
        let done = main.node.is_some() || (main.wait == 0 && main.align.is_settled());
        (changed, done)
    }

    /// Takes the effect out of the sound. Returns whether the sound now goes past it, with no
    /// delay.
    fn step_aside(&mut self) -> bool {
        if self.node.is_some() {
            // Nobody has heard it.
            return true;
        }
        if self.state == EffectState::On {
            self.set_state(EffectState::Aside);
        }
        if self.is_late() && self.state != EffectState::Straight && self.effect.is_settled() {
            self.set_state(EffectState::Straight);
        }
        self.effect.is_settled()
    }
}

impl Row {
    /// An empty row. The track's player writes this time.
    pub fn new(time: Arc<SongTime>) -> Self {
        Self {
            time,
            places: Vec::new(),
            arriving: Vec::new(),
            unknown: Vec::new(),
        }
    }

    /// The time that every effect here is told.
    pub fn time(&self) -> Arc<SongTime> {
        Arc::clone(&self.time)
    }

    /// Whether to measure the sound after each effect, and what each does to it.
    pub fn watch(&self, on: bool) {
        let places = self.places.iter().chain(&self.arriving);
        places.for_each(|place| place.effect.watch(on));
    }

    /// The highest level after this effect since the last call, while watched.
    pub fn take_peak(&self, id: DeviceId) -> Peak {
        let places = self.places.iter().filter(|place| place.id == id);
        places.fold(Peak::default(), |highest, place| {
            highest.max(place.effect.take_peak())
        })
    }

    /// What this effect heard and did since the last call, while watched. `None` if it never
    /// says, or is not here.
    pub fn take_reading(&self, id: DeviceId) -> Option<Reading> {
        let places = self.places.iter().filter(|place| place.id == id);
        let readings = places.filter_map(|place| place.effect.take_reading());
        readings.reduce(Reading::and)
    }

    /// Effects that this version cannot play, so the sound goes past them.
    pub fn unknown(&self) -> impl Iterator<Item = DeviceId> + '_ {
        self.unknown.iter().map(|(id, _)| *id)
    }

    /// Adds its part of the graph, after `last`, which it moves on to its own end. `nothing`
    /// is a node that every graph has.
    pub fn stops(
        &self,
        last: &mut NodeId,
        nothing: NodeId,
        stops: &mut Vec<Stop>,
        links: &mut Vec<Link>,
    ) {
        for (place, latency) in self.places.iter().zip(self.latencies()) {
            let stop = |id, latency, input| Stop {
                id,
                latency,
                inputs: vec![input],
            };
            let mut input = *last;
            if let Some(key) = &place.key {
                stops.push(stop(key.main.id, 0, input));
                stops.push(stop(key.side.id, 0, nothing));
                input = key.main.id;
                if let Some(from) = key.from {
                    links.push(Link {
                        effect: place.node_id,
                        main: key.main.id,
                        side: key.side.id,
                        from,
                    });
                }
            }
            stops.push(stop(place.node_id, latency, input));
            *last = place.node_id;
        }
    }

    /// Tells the nodes of its links how long to wait now.
    pub fn set_waits(&mut self, waits: &HashMap<NodeId, u32>) {
        for key in self
            .places
            .iter_mut()
            .filter_map(|place| place.key.as_mut())
        {
            key.main.set_wait(waits);
            key.side.set_wait(waits);
        }
    }

    /// Gives the links of each effect the right wait from the start, so that they need no
    /// fade. Only for a row that no plan has taken yet. In one that plays, a node that begins
    /// to hold sound back has none to give yet, so it must fade there.
    pub fn set_first_waits(&mut self, waits: &HashMap<NodeId, u32>, sample_rate: f64) {
        for place in &mut self.places {
            if let (Some(_), Some(key)) = (&place.node, &mut place.key) {
                key.main.set_first_wait(waits, sample_rate);
                key.side.set_first_wait(waits, sample_rate);
            }
        }
    }

    /// In the order that the sound travels.
    pub fn node_ids(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.places.iter().map(|place| place.node_id)
    }

    /// How late each node's sound comes out, in the same order.
    pub fn latencies(&self) -> impl Iterator<Item = u32> + '_ {
        self.places.iter().map(|place| match place.state {
            EffectState::Straight => 0,
            _ => place.effect.latency_samples(),
        })
    }

    /// The nodes that no plan has taken yet.
    pub fn take_nodes(&mut self) -> impl Iterator<Item = (NodeId, Box<dyn Node>)> + '_ {
        let places = self.places.iter_mut();
        places.flat_map(|place| {
            let node = place.node.take().map(|node| (place.node_id, node));
            let key = place.key.as_deref_mut().into_iter();
            let waiting = key.flat_map(|key| [&mut key.main, &mut key.side]);
            let waiting = waiting.filter_map(|one| Some((one.id, one.node.take()?)));
            node.into_iter().chain(waiting)
        })
    }

    /// Keeps a node for the next plan, if it is from this row. Otherwise it comes back.
    pub fn give_back(&mut self, id: NodeId, node: Box<dyn Node>) -> Option<Box<dyn Node>> {
        for key in self
            .places
            .iter_mut()
            .filter_map(|place| place.key.as_mut())
        {
            if let Some(one) = [&mut key.main, &mut key.side]
                .into_iter()
                .find(|one| one.id == id)
            {
                one.node = Some(node);
                return None;
            }
        }
        match self.places.iter_mut().find(|place| place.node_id == id) {
            Some(place) => {
                place.node = Some(node);
                None
            }
            None => Some(node),
        }
    }

    /// The engine will play this row with the plan that has this number.
    pub fn sent(&mut self, plan: u64) {
        for place in &mut self.places {
            if place.from_plan == NEXT_PLAN {
                place.from_plan = plan;
            }
        }
    }

    /// Does the next step towards these effects, which are those of a track or a pad. `is_new`
    /// means that no plan has taken it yet, so nothing needs to fade.
    pub fn update(
        &mut self,
        effects: &[(DeviceId, &Effect)],
        tools: &mut Tools<'_>,
        is_new: bool,
    ) -> Updated {
        // The sound passes them by, as if they were not there.
        let effects: Vec<_> = (effects.iter().copied())
            .filter(|(id, _)| !tools.silent.contains(id))
            .collect();
        let effects = effects.as_slice();
        self.unknown.retain(|(id, kind)| {
            let mut effects = effects.iter();
            effects.any(|(other, effect)| other == id && effect.kind() == kind)
        });
        self.arriving.retain(|place| {
            let mut effects = effects.iter();
            effects.any(|(id, effect)| place.is(*id, effect))
        });
        for &(id, effect) in effects {
            let mut places = self.places.iter().chain(&self.arriving);
            if places.any(|place| place.is(id, effect)) || self.unknown().any(|other| other == id) {
                continue;
            }
            match (tools.make_effect)(effect.kind()) {
                Some(device) => {
                    let state = match (effect.is_on(), is_new) {
                        // The others may play already. For an effect with no delay, this is
                        // the same as `Aside`.
                        (_, false) => EffectState::Straight,
                        (true, true) => EffectState::On,
                        (false, true) => EffectState::Off,
                    };
                    let mut place = self.new_place(id, effect.kind(), device, state, tools);
                    // Its waiting nodes must hold some sound before they are told to wait.
                    if !is_new && tools.links.contains_key(&id) {
                        place.from_plan = NEXT_PLAN;
                    }
                    self.arriving.push(place);
                }
                None => self.unknown.push((id, effect.kind().into())),
            }
        }
        let wanted: Vec<_> = (effects.iter().copied())
            .filter(|(id, _)| self.unknown().all(|other| other != *id))
            .collect();

        let stay = self.staying(&wanted);
        let mut ready = true;
        let mut let_go = false;
        for (place, stays) in self.places.iter_mut().zip(&stay) {
            ready &= *stays || place.step_aside();
            // What waits inside holds sound from this place, which must not go with it.
            if !stays {
                let (changed, done) = place.let_go();
                let_go |= changed;
                ready &= done;
            }
        }
        let differs = !self.arriving.is_empty() || stay.contains(&false);
        let changed = differs && ready;
        if changed {
            for (place, stays) in self.places.iter_mut().zip(&stay) {
                if !stays && place.node.is_none() {
                    place.from_plan = NEXT_PLAN;
                    place.starts_afresh = place.is_late();
                }
            }
            self.places.append(&mut self.arriving);
            let to = |place: &Place| {
                let mut wanted = wanted.iter();
                wanted.position(|(id, effect)| place.is(*id, effect))
            };
            self.places.retain(|place| to(place).is_some());
            self.places.sort_by_key(to);
        }

        let mut updated = Updated {
            controlled: true,
            changed,
            done: ready,
        };
        // One that still has to move starts to listen again once it is in its new place.
        let moving: &[bool] = if changed { &[] } else { &stay };
        let (linked, all) = self.link(&wanted, moving, tools);
        updated.changed |= linked || let_go;
        updated.done &= all;
        for (at, place) in self.places.iter_mut().enumerate() {
            let effect = wanted.iter().find(|(id, effect)| place.is(*id, effect));
            let Some((_, effect)) = effect else {
                continue;
            };
            let send = |id, value| place.effect.set_parameter(id, value).is_ok();
            let controlled = send_controls(&mut place.controls, effect.sound(), send);
            updated.controlled &= controlled;
            // It has stepped aside to move, and must not come back before that.
            let moves = !changed && !stay[at] && place.node.is_none();
            let plays = place.from_plan <= tools.playing_plan;
            if place.is_late() && (moves || !place.is_ready(plays)) {
                // The other tracks only wait for it once it is ready.
                updated.done = false;
            } else if !effect.is_on() {
                place.set_state(EffectState::Off);
            } else if place.state != EffectState::On && !moves {
                if controlled && plays {
                    place.set_state(EffectState::On);
                } else {
                    place.set_state(EffectState::Aside);
                    updated.done = false;
                }
            }
        }
        updated
    }

    /// Gives each wanted effect what it listens to. Returns whether the graph changed, and
    /// whether all of them have it.
    fn link(
        &mut self,
        wanted: &[(DeviceId, &Effect)],
        stay: &[bool],
        tools: &Tools<'_>,
    ) -> (bool, bool) {
        let (mut changed, mut all) = (false, true);
        for (at, place) in self.places.iter_mut().enumerate() {
            // One that is on its way out, or somewhere else, has let go.
            let waits = stay.get(at) == Some(&false);
            if waits || !wanted.iter().any(|(id, effect)| place.is(*id, effect)) {
                continue;
            }
            let plays = place.from_plan <= tools.playing_plan;
            if let Some(key) = &mut place.key {
                let from = tools.links.get(&place.id).copied();
                // A new one in a row that plays starts to listen once the engine has it.
                if key.from.is_none() && from.is_some() && !plays {
                    all = false;
                    continue;
                }
                changed |= std::mem::replace(&mut key.from, from) != from;
            }
        }
        (changed, all)
    }

    fn new_place(
        &self,
        id: DeviceId,
        kind: &str,
        device: Box<dyn Device>,
        state: EffectState,
        tools: &mut Tools<'_>,
    ) -> Place {
        let time = Arc::clone(&self.time);
        let (rate, most) = (tools.sample_rate, tools.max_frames);
        let (node, effect) = EffectNode::new(rate, most, device, time, state);
        // Never used again, because the engine keeps the old nodes of a track for a while.
        let node_id = NodeId(*tools.next_node);
        *tools.next_node += 1;
        let mut place = Place {
            id,
            kind: kind.into(),
            node_id,
            node: Some(Box::new(node)),
            controls: new_controls(&effect.descriptor().parameters),
            effect,
            state,
            from_plan: 0,
            starts_afresh: false,
            key: (kind == compressor::ID).then(|| {
                Box::new(Key {
                    from: None,
                    main: Waiting::new(tools),
                    side: Waiting::new(tools),
                })
            }),
        };
        if place.is_late() && state == EffectState::Straight {
            // The other tracks must not wait for it before the engine plays it.
            place.from_plan = NEXT_PLAN;
            place.starts_afresh = true;
        }
        place
    }

    /// Which places can stay as they are, while the others leave or go somewhere else. As few
    /// effects as possible that are heard have to move.
    fn staying(&self, wanted: &[(DeviceId, &Effect)]) -> Vec<bool> {
        // One that is heard counts for more than all of those that are not. So the choice is
        // still the same once the others have stepped aside.
        const HEARD: usize = Track::MOST_EFFECTS + 1;
        /// The best choice of places that ends with this one.
        struct Best {
            to: usize,
            weight: usize,
            before: Option<usize>,
        }
        let mut best: Vec<Option<Best>> = Vec::new();
        for place in &self.places {
            let to = wanted.iter().position(|(id, effect)| place.is(*id, effect));
            best.push(to.map(|to| {
                let before = (best.iter().enumerate())
                    .filter_map(|(at, best)| Some((at, best.as_ref()?)))
                    .filter(|(_, best)| best.to < to)
                    .max_by_key(|(_, best)| best.weight);
                let heard = place.state == EffectState::On && place.node.is_none();
                Best {
                    to,
                    weight: before.map_or(0, |(_, best)| best.weight)
                        + if heard { HEARD } else { 1 },
                    before: before.map(|(at, _)| at),
                }
            }));
        }
        let mut stay = vec![false; best.len()];
        let ends = best.iter().enumerate();
        let mut next = ends
            .filter_map(|(at, best)| Some((at, best.as_ref()?.weight)))
            .max_by_key(|(_, weight)| *weight)
            .map(|(at, _)| at);
        while let Some(at) = next {
            stay[at] = true;
            next = best[at].as_ref().and_then(|best| best.before);
        }
        stay
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::f64::consts::TAU;
    use std::sync::Mutex;

    use fq_engine::device::{
        DeviceDescriptor, DeviceEvent, DeviceKind, ParameterKind, ProcessConfig, ProcessContext,
        Tail,
    };
    use fq_model::{Chain, Command, PresetId, Song, TrackId};

    use super::*;
    use crate::Sounds;
    use crate::band::{Playback, playback_with};

    const RATE: u32 = 48_000;
    /// How long each half of a fade takes.
    const FADE: usize = 480;
    /// The samples in one turn of the sine, which is a tone of 100 Hz.
    const TURN: usize = 480;
    const LEVEL: f64 = 0.1;

    /// Plays a steady sine, or one steady level.
    struct Tone {
        at: Option<usize>,
    }

    impl Device for Tone {
        fn descriptor(&self) -> Arc<DeviceDescriptor> {
            Arc::new(DeviceDescriptor {
                id: "tone".into(),
                name: "Tone".into(),
                kind: DeviceKind::Instrument,
                parameters: Vec::new(),
            })
        }

        fn prepare(&mut self, _: &ProcessConfig) {}

        fn process(&mut self, context: ProcessContext<'_>) {
            let output = context.output;
            for (left, right) in output.left.iter_mut().zip(output.right) {
                let level = self.at.as_mut().map_or(1.0, |at| {
                    *at = (*at + 1) % TURN;
                    (TAU * *at as f64 / TURN as f64).sin()
                });
                *left = (LEVEL * level) as f32;
                *right = *left;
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

    /// What happened to one effect.
    #[derive(Default)]
    struct Log {
        /// How many of them were made.
        made: usize,
        resets: usize,
        /// How many samples were not at full level.
        faded: usize,
        control: f32,
    }

    type Logs = Arc<Mutex<HashMap<String, Log>>>;

    /// An effect that is easy to work out. The start of its type says what it does.
    struct Test {
        kind: String,
        /// The sound that has come out lately, for the echo.
        lately: Vec<f32>,
        at: usize,
        level: f32,
        logs: Logs,
    }

    /// Types that make a difference to the sound. None makes it louder.
    const KINDS: [&str; 4] = ["flip", "half", "clip", "echo"];

    impl Test {
        fn sound(&mut self, input: f32) -> f32 {
            match &self.kind[..4] {
                "flip" => -input,
                "half" => input * 0.5,
                "clip" => input.clamp(-0.04, 0.04),
                "echo" => {
                    let output = 0.5 * input + 0.5 * self.lately[self.at];
                    self.lately[self.at] = output;
                    self.at = (self.at + 1) % self.lately.len();
                    output
                }
                "gain" => input * self.level,
                _ => input,
            }
        }
    }

    impl Device for Test {
        fn descriptor(&self) -> Arc<DeviceDescriptor> {
            let control = |id| ParameterDescriptor {
                id: ParameterId(id),
                name: "Control".into(),
                group: "Controls".into(),
                main: false,
                help: None,
                kind: ParameterKind::Switch { default: false },
            };
            Arc::new(DeviceDescriptor {
                id: "test".into(),
                name: "Test".into(),
                kind: DeviceKind::Effect,
                parameters: (0..100).map(control).collect(),
            })
        }

        fn prepare(&mut self, _: &ProcessConfig) {}

        fn process(&mut self, context: ProcessContext<'_>) {
            let mut logs = self.logs.lock().unwrap();
            let log = logs.get_mut(&self.kind).unwrap();
            for event in context.events {
                if let DeviceEvent::SetParameter { id, value } = event.event
                    && id == ParameterId(99)
                {
                    self.level = value;
                    log.control = value;
                }
            }
            let input = context.inputs[0].left;
            log.faded += input.iter().filter(|s| **s != LEVEL as f32).count();
            drop(logs);
            let output = context.output;
            for ((left, right), input) in output.left.iter_mut().zip(output.right).zip(input) {
                *left = self.sound(*input);
                *right = *left;
            }
        }

        fn reset(&mut self) {
            self.lately.fill(0.0);
            let mut logs = self.logs.lock().unwrap();
            logs.get_mut(&self.kind).unwrap().resets += 1;
        }

        fn latency_samples(&self) -> u32 {
            0
        }

        fn tail(&self) -> Tail {
            Tail::Infinite
        }
    }

    /// Plays a sine or a steady level. Every type of effect works, unless it starts with
    /// "unknown".
    fn testing(block: usize, sine: bool) -> (Playback, Logs) {
        let logs = Logs::default();
        let new = Arc::clone(&logs);
        let make_effect = move |kind: &str| {
            let mut logs = new.lock().unwrap();
            logs.entry(kind.into()).or_default().made += 1;
            let known = !kind.starts_with("unknown");
            known.then(|| {
                Box::new(Test {
                    kind: kind.into(),
                    lately: vec![0.0; 100],
                    at: 0,
                    level: 0.0,
                    logs: Arc::clone(&new),
                }) as Box<dyn Device>
            })
        };
        let tone = move |_, _: &Track| {
            let at = sine.then_some(0);
            Box::new(Tone { at }) as Box<dyn Device>
        };
        let playback = playback_with(RATE, block, tone, Box::new(make_effect));
        (playback, logs)
    }

    fn block(playback: &mut Playback, frames: usize) -> Vec<f32> {
        let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
        playback.engine.render(&mut left, &mut right);
        assert_eq!(left, right);
        left
    }

    /// Updates and plays until the engine has everything and every fade is over. Returns how
    /// many samples were played.
    fn settle(playback: &mut Playback, song: &Song) -> usize {
        for blocks in 0..100 {
            if playback.band.update(song, &Sounds::default()).unwrap() {
                block(playback, 256);
                block(playback, 256);
                block(playback, 256);
                block(playback, 256);
                return (blocks + 4) * 256;
            }
            block(playback, 256);
        }
        panic!("the engine never had everything");
    }

    fn first(song: &Song) -> TrackId {
        song.tracks().next().unwrap().0
    }

    fn row(song: &Song) -> Vec<(DeviceId, &Effect)> {
        song.tracks().next().unwrap().1.effects().collect()
    }

    /// A song whose first track has these effects.
    fn song(kinds: &[&str]) -> Song {
        let mut song = Song::default();
        for kind in kinds {
            add(&mut song, kind, usize::MAX);
        }
        song
    }

    fn add(song: &mut Song, kind: &str, place: usize) -> DeviceId {
        let id = song.new_device_id();
        let effect = Box::new(Effect::new(kind));
        song.apply(Command::AddEffect(
            Chain::Track(first(song)),
            id,
            place,
            effect,
        ))
        .unwrap();
        id
    }

    /// What a steady level becomes after the song's effects.
    fn expected(song: &Song) -> f32 {
        let effects = row(song).into_iter().filter(|(_, effect)| effect.is_on());
        effects.fold(LEVEL as f32, |level, (_, effect)| match effect.kind() {
            "flip" => -level,
            "half" => level * 0.5,
            "clip" => level.clamp(-0.04, 0.04),
            _ => level,
        })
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

    #[test]
    fn every_edit_ends_in_the_right_order() {
        let (mut playback, _) = testing(256, false);
        let mut song = song(&["half", "clip"]);
        let mut check = |song: &Song, level: f32| {
            settle(&mut playback, song);
            assert_eq!(expected(song), level);
            assert_eq!(block(&mut playback, 256), [level; 256]);
        };
        check(&song, 0.04);
        let ids: Vec<_> = row(&song).iter().map(|(id, _)| *id).collect();
        // Limited before it is halved.
        let undo = song.apply(Command::MoveEffect(ids[1], 0)).unwrap();
        check(&song, 0.02);
        song.apply(undo).unwrap();
        check(&song, 0.04);
        let undo = song.apply(Command::SwitchEffect(ids[1], false)).unwrap();
        check(&song, 0.05);
        song.apply(undo).unwrap();
        check(&song, 0.04);
        add(&mut song, "half", 2);
        check(&song, 0.02);
        add(&mut song, "flip", 0);
        check(&song, -0.02);
        let undo = song.apply(Command::RemoveEffect(ids[0])).unwrap();
        check(&song, -0.02);
        song.apply(Command::RemoveEffect(ids[1])).unwrap();
        check(&song, -0.05);
        song.apply(undo).unwrap();
        check(&song, -0.025);
    }

    #[test]
    fn only_the_effects_that_have_to_move_are_disturbed() {
        let names: Vec<_> = (0..8).map(|i| format!("wire {i}")).collect();
        let names: Vec<_> = names.iter().map(String::as_str).collect();
        let start = song(&names);
        let ids: Vec<_> = row(&start).iter().map(|(id, _)| *id).collect();
        for (from, id) in ids.into_iter().enumerate() {
            for to in 0..8 {
                for removed in [false, true] {
                    let (mut playback, logs) = testing(256, false);
                    let mut song = start.clone();
                    settle(&mut playback, &song);
                    for log in logs.lock().unwrap().values_mut() {
                        log.faded = 0;
                    }
                    song.apply(Command::MoveEffect(id, to)).unwrap();
                    if removed {
                        // A person can do more before the fade is over.
                        playback.band.update(&song, &Sounds::default()).unwrap();
                        block(&mut playback, 256);
                        song.apply(Command::RemoveEffect(id)).unwrap();
                        add(&mut song, "wire new", to);
                    }
                    settle(&mut playback, &song);
                    let logs = logs.lock().unwrap();
                    for (i, name) in names.iter().enumerate() {
                        let log = &logs[*name];
                        assert_eq!((log.made, log.resets), (1, 0));
                        // Between neighbours, either can be the one that moves.
                        let moved = if from.abs_diff(to) == 1 && !removed {
                            i == from || i == to
                        } else {
                            i == from && (from != to || removed)
                        };
                        assert!(log.faded == 0 || moved, "{i}: {from} to {to}, {removed}");
                    }
                    let disturbed = names.iter().filter(|name| logs[**name].faded > 0).count();
                    assert_eq!(disturbed, usize::from(from != to || removed));
                }
            }
        }
    }

    /// Two that are off move out of the way of the one that is heard, though moving that one
    /// would be a single move.
    #[test]
    fn effects_that_are_off_move_first() {
        let (mut playback, logs) = testing(256, false);
        let mut song = song(&["wire", "half", "flip"]);
        let ids: Vec<_> = row(&song).iter().map(|(id, _)| *id).collect();
        for id in &ids[1..] {
            song.apply(Command::SwitchEffect(*id, false)).unwrap();
        }
        settle(&mut playback, &song);
        logs.lock().unwrap().get_mut("wire").unwrap().faded = 0;
        song.apply(Command::MoveEffect(ids[0], 2)).unwrap();
        settle(&mut playback, &song);
        assert_eq!(logs.lock().unwrap()["wire"].faded, 0);
        // They did move.
        song.apply(Command::SwitchEffect(ids[1], true)).unwrap();
        settle(&mut playback, &song);
        assert!(logs.lock().unwrap()["wire"].faded > 0);
    }

    #[test]
    fn a_track_that_comes_back_has_its_effects() {
        for blocks in [1, 50] {
            let (mut playback, logs) = testing(256, false);
            let mut song = song(&["half", "clip"]);
            let track = Track::new(song.new_track_info(), song.new_device_id());
            let other = song.new_track_id();
            song.apply(Command::AddTrack(other, 1, Box::new(track)))
                .unwrap();
            settle(&mut playback, &song);
            let both = LEVEL as f32 + 0.04;
            assert_eq!(block(&mut playback, 1), [both]);
            let undo = song.apply(Command::RemoveTrack(first(&song))).unwrap();
            for _ in 0..blocks {
                playback.band.update(&song, &Sounds::default()).unwrap();
                block(&mut playback, 256);
            }
            song.apply(undo).unwrap();
            settle(&mut playback, &song);
            assert_eq!(block(&mut playback, 1), [both]);
            // A track goes once nothing is left in it, after about 180 ms. That is 34 blocks.
            let made = if blocks == 1 { 1 } else { 2 };
            assert_eq!(logs.lock().unwrap()["half"].made, made);
        }
    }

    /// Both songs give their track and their echo the same numbers, as new songs do.
    #[test]
    fn another_song_starts_with_effects_of_its_own() {
        let (mut playback, logs) = testing(256, false);
        let song = song(&["echo", "wire"]);
        settle(&mut playback, &song);
        logs.lock().unwrap().get_mut("echo").unwrap().faded = 0;
        logs.lock().unwrap().get_mut("wire").unwrap().faded = 0;
        // An ordinary update keeps them.
        settle(&mut playback, &song);
        assert_eq!(logs.lock().unwrap()["echo"].made, 1);
        playback.band.start_another_song();
        settle(&mut playback, &song);
        let logs = logs.lock().unwrap();
        for kind in ["echo", "wire"] {
            assert_eq!(logs[kind].made, 2, "{kind}");
        }
        // Whatever it hears first is at full level already.
        assert_eq!(logs["echo"].faded, 0, "it fades in");
    }

    #[test]
    fn another_song_has_none_of_the_old_echoes() {
        let old = song(&["freequency.echo"]);
        for opens in [true, false] {
            for new in [old.clone(), song(&["freequency.echo", "freequency.echo"])] {
                let synth = |_, _: &Track| Box::new(fq_devices::synth::Synth::new()) as _;
                let mut playback = crate::playback(RATE, 256, synth);
                settle(&mut playback, &old);
                playback.band.preview(first(&old), 60, 100).unwrap();
                let peak = |playback: &mut Playback, blocks| {
                    let blocks = 0..blocks;
                    let sound = blocks.flat_map(|_| {
                        let (mut left, mut right) = ([0.0; 256], [0.0; 256]);
                        playback.engine.render(&mut left, &mut right);
                        left.into_iter().chain(right)
                    });
                    sound.fold(0.0_f32, |peak, s| peak.max(s.abs()))
                };
                assert!(peak(&mut playback, 40) > 0.01, "the note is heard");
                if opens {
                    playback.band.start_another_song();
                }
                settle(&mut playback, &new);
                let after = peak(&mut playback, 600);
                assert_eq!(after == 0.0, opens, "{after}");
            }
        }
    }

    #[test]
    fn unknown_effects_are_passed_by_and_reported() {
        let (mut playback, logs) = testing(256, false);
        let mut song = song(&["unknown", "half", "unknown", "clip"]);
        settle(&mut playback, &song);
        assert_eq!(block(&mut playback, 1), [0.04]);
        let track = first(&song);
        let ids: Vec<_> = row(&song).iter().map(|(id, _)| *id).collect();
        let unknown = |playback: &Playback| playback.band.unknown_effects().collect::<Vec<_>>();
        assert_eq!(unknown(&playback), [(track, ids[0]), (track, ids[2])]);
        // Each was only asked for once.
        assert_eq!(logs.lock().unwrap()["unknown"].made, 2);
        song.apply(Command::RemoveEffect(ids[0])).unwrap();
        song.apply(Command::MoveEffect(ids[2], 2)).unwrap();
        settle(&mut playback, &song);
        assert_eq!(unknown(&playback), [(track, ids[2])]);
        assert_eq!(logs.lock().unwrap()["unknown"].made, 2);
        assert_eq!(block(&mut playback, 1), [0.04]);
    }

    /// The app gives no effects of its own, so the built-in ones must work. An instrument
    /// is not an effect.
    #[test]
    fn built_in_effects_are_there_and_instruments_are_not() {
        let mut playback = crate::playback(RATE, 256, |_, _| Box::new(Tone { at: None }));
        let song = song(&["freequency.echo", "freequency.synth", "freequency.organ"]);
        settle(&mut playback, &song);
        let unknown: Vec<_> = playback.band.unknown_effects().map(|(_, id)| id).collect();
        let ids: Vec<_> = row(&song).iter().map(|(id, _)| *id).collect();
        assert_eq!(unknown, ids[1..]);
        // The first echo is due within two seconds.
        let sound: Vec<_> = (0..400).flat_map(|_| block(&mut playback, 256)).collect();
        assert!(sound.last() > Some(&0.101));
    }

    #[test]
    fn every_control_arrives_however_many_there_are() {
        for on in [true, false] {
            let (mut playback, logs) = testing(256, false);
            let mut song = song(&["gain"]);
            let id = row(&song)[0].0;
            for control in 0..100 {
                let set = Command::SetControl(id, ControlId(control), Some(1.0));
                song.apply(set).unwrap();
            }
            song.apply(Command::SetPreset(id, Some(PresetId(1))))
                .unwrap();
            song.apply(Command::SwitchEffect(id, on)).unwrap();
            // More than the queue holds.
            assert!(!playback.band.update(&song, &Sounds::default()).unwrap());
            settle(&mut playback, &song);
            assert_eq!(logs.lock().unwrap()["gain"].control, 1.0);
            assert_eq!(block(&mut playback, 1), [0.1]);
        }
    }

    /// The engine may be slow to play a new plan. Until it does, an effect that moved is
    /// still in its old place, so it must not be heard.
    #[test]
    fn a_moved_effect_waits_for_the_engine() {
        let (mut playback, logs) = testing(256, false);
        let mut song = song(&["wire 1", "wire 2", "wire 3"]);
        settle(&mut playback, &song);
        let id = row(&song)[0].0;
        song.apply(Command::MoveEffect(id, 2)).unwrap();
        for _ in 0..4 {
            assert!(!playback.band.update(&song, &Sounds::default()).unwrap());
            block(&mut playback, 256);
        }
        // It has stepped aside, and this sends the plan. The engine does not play it yet.
        for _ in 0..10 {
            assert!(!playback.band.update(&song, &Sounds::default()).unwrap());
        }
        logs.lock().unwrap().get_mut("wire 1").unwrap().faded = 0;
        // Now the engine plays the plan, but nobody has asked for the effect yet.
        block(&mut playback, 256);
        assert_eq!(logs.lock().unwrap()["wire 1"].faded, 256);
        assert!(playback.band.update(&song, &Sounds::default()).unwrap());
        settle(&mut playback, &song);
        let mut logs = logs.lock().unwrap();
        logs.get_mut("wire 1").unwrap().faded = 0;
        drop(logs);
        block(&mut playback, 256);
    }

    /// An edit to the row that a person could make.
    fn random_edit(song: &mut Song, random: &mut Random) -> Option<Command> {
        let ids: Vec<_> = row(song).iter().map(|(id, _)| *id).collect();
        let id = ids.get(random.below(ids.len().max(1) as u64) as usize);
        let id = id.copied().unwrap_or(song.new_device_id());
        let place = random.below(9) as usize;
        let command = match random.below(12) {
            0..=2 => {
                let kind = match random.below(9) {
                    8 => "unknown",
                    kind => KINDS[kind as usize % 4],
                };
                let effect = Effect::new(kind).with_on(random.below(4) > 0);
                let id = song.new_device_id();
                Command::AddEffect(Chain::Track(first(song)), id, place, Box::new(effect))
            }
            3 | 4 => Command::RemoveEffect(id),
            5..=7 => Command::MoveEffect(id, place),
            8 | 9 => Command::SwitchEffect(id, random.below(2) == 0),
            _ => {
                let control = ControlId(random.below(100) as u32);
                Command::SetControl(id, control, Some(random.below(2) as f32))
            }
        };
        // Some are refused, such as a ninth effect.
        song.apply(command).ok()
    }

    #[test]
    fn no_edit_clicks() {
        let mut random = Random(0x9E37_79B9_7F4A_7C15);
        let (mut playback, _) = testing(512, true);
        let mut song = Song::default();
        let mut undo: Vec<Command> = Vec::new();
        // The tone starts from 0, so it is no click either.
        let mut sound = vec![0.0];
        let (mut unfinished, mut effects) = (0, 0);
        let mut asleep = 0;
        for round in 0..10_000 {
            if random.below(3) == 0 {
                if let Some(command) = undo.pop() {
                    song.apply(command).unwrap();
                }
            } else {
                undo.extend(random_edit(&mut song, &mut random));
            }
            // The metronome is silent here, because nothing plays, but it comes and goes in the
            // same plans.
            if round % 7 == 0 {
                playback.band.set_metronome(round % 2 == 0);
            }
            let done = playback.band.update(&song, &Sounds::default()).unwrap();
            unfinished += usize::from(!done);
            effects += row(&song).len();
            // Sometimes the engine is slow, and many edits come together. In that time the
            // queues for plans and controls fill up.
            if round % 500 == 0 {
                asleep = 200;
            }
            asleep -= asleep.min(1);
            if asleep > 0 || random.below(3) == 0 {
                continue;
            }
            let frames = 1 + random.below(512) as usize;
            sound.extend(block(&mut playback, frames));
        }
        assert!(
            unfinished > 2_000 && effects > 20_000,
            "{unfinished} {effects}"
        );

        // The tone never goes over LEVEL, and no effect here makes a sound louder, or makes
        // its steps larger. So the largest step of the tone itself passes through them all.
        let tone = LEVEL * TAU / TURN as f64;
        // Each effect can add to that while it fades. What goes in changes by up to LEVEL in
        // one fade. What comes out changes by up to the difference between the effect and
        // the sound that goes past it, which is twice LEVEL if the effect turns it over.
        let fades = 3.0 * LEVEL / FADE as f64;
        // The last part is for rounding. One effect that turned the sound over at once would
        // make a step of up to 0.2, which is 30 times as large.
        let most = (tone + Track::MOST_EFFECTS as f64 * fades) * 1.001;
        for (at, pair) in sound.windows(2).enumerate() {
            let step = f64::from((pair[1] - pair[0]).abs());
            assert!(step <= most, "a step of {step} at {at} is over {most}");
        }

        // Once the old echoes have died away, it sounds as if nothing had ever changed.
        let mut played = sound.len() - 1 + settle(&mut playback, &song);
        let (mut fresh, _) = testing(512, true);
        assert!(fresh.band.update(&song, &Sounds::default()).unwrap());
        let last = |playback: &mut Playback, played: &mut usize| {
            let end = played.next_multiple_of(TURN) + 100 * TURN;
            while *played < end {
                let frames = (end - *played).min(512);
                block(playback, frames);
                *played += frames;
            }
            block(playback, TURN)
        };
        let live = last(&mut playback, &mut played);
        let fresh = last(&mut fresh, &mut 0);
        assert!(!row(&song).is_empty());
        for (live, fresh) in live.iter().zip(&fresh) {
            assert!((live - fresh).abs() < 1e-6, "{live} {fresh}");
        }
    }
}
