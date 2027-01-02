//! Plays a file that someone wants to hear before it is used, straight to the main output or
//! through a track.
//!
//! ```text
//! file → wait ┬→ channel ─────────────────────→ main output
//!             └→ channel ─┐
//!        a track's player ┴→ mix → effects → channel → …
//! ```
//!
//! It only has both channels while it moves from one way out to the other. Each fades, so
//! nobody hears a jump. The track's own nodes stay as they are.

use fq_devices::sampler::Sampler;
use fq_engine::align::{Align, AlignControls};
use fq_engine::channel::{Channel, ChannelControls};
use fq_engine::conductor::ConductorControls;
use fq_engine::cue::{Cue, CueLoop, CueStart};
use fq_engine::device::ParameterId;
use fq_engine::engine::Controller;
use fq_engine::nodes::Mix;
use fq_engine::plan::{Node, NodeId};
use fq_engine::player::{Place, Player, PlayerControls};
use fq_engine::sample::{Sample, SoundData};
use fq_model::TrackId;
use fq_time::{TICKS_PER_QUARTER, Tempo};

use crate::align::Stop;

/// The sampler's key that plays a sound as it was recorded, unless someone changes it.
const OWN_PITCH: u8 = 48;
/// The sampler's controls, and the setting that holds a note until its key comes up.
const TUNE: ParameterId = ParameterId(2);
const PLAY: ParameterId = ParameterId(7);
const HOLD: f32 = 1.0;

/// A sound that is in no track, and how to play it.
pub struct FilePlay {
    pub sound: SoundData,
    pub start: FileStart,
    /// Through the effects and the channel of this track. `None` is the main output.
    pub through: Option<TrackId>,
    /// Semitones above how it was recorded. A loop that follows the tempo takes its pitch
    /// from that instead.
    pub tune: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FileStart {
    /// At once and at its own speed, whatever the song does.
    Now,
    /// At the next bar line of the song, or at once if that is stopped.
    InTime {
        /// Where the song was when someone asked for the file, as [`Band::place`] said. If a
        /// bar line has gone by since, it starts at the next beat.
        ///
        /// [`Band::place`]: crate::Band::place
        asked: Option<Place>,
        /// It follows the song's tempo, and repeats until the song stops.
        repeats: Option<FileLoop>,
    },
}

/// A sound that lasts a whole number of bars.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FileLoop {
    pub tempo: Tempo,
    pub beats: u32,
}

/// What a new file needs from the band.
pub(crate) struct Tools<'a> {
    pub sample_rate: f64,
    pub max_frames: usize,
    pub conductor: &'a ConductorControls,
    pub next_node: &'a mut u32,
}

impl Tools<'_> {
    /// Never used again, because the engine keeps old nodes for a while.
    fn node_id(&mut self) -> NodeId {
        let id = NodeId(*self.next_node);
        *self.next_node += 1;
        id
    }
}

/// A file in the engine.
pub(crate) struct HeardFile {
    player_id: NodeId,
    align_id: NodeId,
    /// Until a plan has taken them.
    pub nodes: Vec<(NodeId, Box<dyn Node>)>,
    pub player: PlayerControls,
    align: AlignControls,
    /// The wait that `align` was last given.
    wait: u32,
    /// Until the player has it. The song's tempo and place go first.
    cue: Option<Cue>,
    /// The track that it should go through.
    pub through: Option<TrackId>,
    /// Without this, it does not wait for the tracks.
    in_time: bool,
    outlets: Vec<Outlet>,
    /// The last wish that the player was told of. `None` until it knows the tempo.
    pub wish: Option<u64>,
    /// It fades out.
    leaving: bool,
}

/// One way out for a file.
struct Outlet {
    /// The player of the track that it goes to. `None` is the main output.
    to: Option<NodeId>,
    channel_id: NodeId,
    /// Adds the file to the sound of that track.
    mix_id: NodeId,
    nodes: Vec<(NodeId, Box<dyn Node>)>,
    channel: ChannelControls,
    leaving: bool,
}

impl HeardFile {
    pub fn new(file: FilePlay, tools: &mut Tools<'_>) -> Self {
        let rate = tools.sample_rate;
        let device = Box::new(Sampler::new());
        let (player, mut controls) =
            Player::with_conductor(rate, tools.max_frames, device, tools.conductor);
        let (align, align_controls) = Align::new(rate, 0);
        let (player_id, align_id) = (tools.node_id(), tools.node_id());
        // Its key never comes up, so it plays to the end of the sound.
        let set = controls.set_parameter(PLAY, HOLD);
        set.expect("a new player has room");
        if file.tune != 0.0 {
            let set = controls.set_parameter(TUNE, file.tune);
            set.expect("a new player has room");
        }
        let end = file.sound.frames();
        let start = match file.start {
            FileStart::Now => CueStart::Now,
            FileStart::InTime { asked, repeats } => CueStart::InTime {
                asked,
                repeats: repeats.map(|repeats| CueLoop {
                    ticks: i64::from(repeats.beats) * TICKS_PER_QUARTER,
                    samples_per_tick: repeats.tempo.samples_per_tick(rate),
                    tune: TUNE,
                }),
            },
        };
        Self {
            player_id,
            align_id,
            nodes: vec![(player_id, Box::new(player)), (align_id, Box::new(align))],
            player: controls,
            align: align_controls,
            wait: 0,
            cue: Some(Cue {
                sample: Sample {
                    data: file.sound,
                    start: 0,
                    end,
                    loop_start: 0,
                    loop_end: end,
                },
                pitch: OWN_PITCH,
                start,
            }),
            through: file.through,
            in_time: file.start != FileStart::Now,
            outlets: Vec::new(),
            wish: None,
            leaving: false,
        }
    }

    pub fn is_leaving(&self) -> bool {
        self.leaving
    }

    /// Whether nothing is left to send or to take out.
    pub fn is_settled(&self) -> bool {
        self.cue.is_none() && !self.leaving && self.outlets.iter().all(|outlet| !outlet.leaving)
    }

    /// Fades it out.
    pub fn leave(&mut self) {
        self.leaving = true;
        for outlet in &mut self.outlets {
            outlet.leave();
        }
    }

    pub fn set_gain(&self, gain: f32) {
        for outlet in self.outlets.iter().filter(|outlet| !outlet.leaving) {
            outlet.channel.set_gain(gain);
        }
    }

    /// Sends it to the track with this player, or to the main output. Another way out fades.
    /// Returns whether the engine needs a new plan.
    pub fn go_to(&mut self, to: Option<NodeId>, gain: f32, tools: &mut Tools<'_>) -> bool {
        let mut found = false;
        for outlet in &mut self.outlets {
            if outlet.to != to {
                outlet.leaving = true;
                continue;
            }
            found = true;
            // It may have been about to go.
            if std::mem::take(&mut outlet.leaving) {
                outlet.channel.set_gain(gain);
            }
        }
        if !found {
            // The first starts as the file does, and a later one fades in.
            let first = if self.outlets.is_empty() { gain } else { 0.0 };
            let outlet = Outlet::new(to, first, tools);
            outlet.channel.set_gain(gain);
            self.outlets.push(outlet);
        }
        !found
    }

    /// Fades the ways out that it has left, once the engine has the new one. Any sooner, it
    /// would get quieter for a moment. Call this right after a plan is sent.
    pub fn fade_old(&self) {
        let mut new = self.outlets.iter().filter(|outlet| !outlet.leaving);
        if new.all(|outlet| outlet.nodes.is_empty()) {
            for outlet in self.outlets.iter().filter(|outlet| outlet.leaving) {
                outlet.channel.set_gain(0.0);
            }
        }
    }

    /// Lets go of the ways out that have faded, and of those to a track that is gone. Returns
    /// whether there were any.
    pub fn drop_silent(&mut self, exists: impl Fn(NodeId) -> bool) -> bool {
        let before = self.outlets.len();
        self.outlets.retain(|outlet| {
            // One that no plan has taken was never heard.
            let silent = outlet.channel.is_silent() || !outlet.nodes.is_empty();
            let gone = outlet.leaving && silent;
            !gone && outlet.to.is_none_or(&exists)
        });
        self.outlets.len() != before
    }

    /// Whether it has faded out.
    pub fn is_gone(&self) -> bool {
        self.leaving && self.outlets.is_empty()
    }

    /// Tells the player what to play, once it knows the time. Returns whether it has.
    pub fn send_cue(&mut self) -> bool {
        if !self.player.has_room(1) {
            return self.cue.is_none();
        }
        let sent = self.cue.take().map(|cue| self.player.cue(cue));
        sent.is_none_or(|sent| sent.is_ok())
    }

    pub fn has_failed(&self, controller: &Controller) -> bool {
        let outlets = self.outlets.iter();
        let outlets = outlets.flat_map(|outlet| [outlet.channel_id, outlet.mix_id]);
        let mut nodes = [self.player_id, self.align_id].into_iter().chain(outlets);
        nodes.any(|id| controller.has_failed(id))
    }

    /// Its nodes in the engine, up to its channels.
    pub fn stops(&self, conductor: NodeId) -> impl Iterator<Item = Stop> + '_ {
        let stop = |id, input| Stop {
            id,
            latency: 0,
            inputs: vec![input],
        };
        let own = [
            stop(self.player_id, conductor),
            stop(self.align_id, self.player_id),
        ];
        let outlets = self.outlets.iter();
        own.into_iter()
            .chain(outlets.map(move |outlet| stop(outlet.channel_id, self.align_id)))
    }

    /// The channels that the main output reads.
    pub fn main_inputs(&self) -> impl Iterator<Item = NodeId> + '_ {
        let outlets = self.outlets.iter().filter(|outlet| outlet.to.is_none());
        outlets.map(|outlet| outlet.channel_id)
    }

    /// Adds this file to the sound of the track with this player. `last` is the node that has
    /// that sound, and then the one that has both.
    pub fn join(&self, player: NodeId, last: &mut NodeId, stops: &mut Vec<Stop>) {
        for outlet in self.outlets.iter().filter(|o| o.to == Some(player)) {
            stops.push(Stop {
                id: outlet.mix_id,
                latency: 0,
                inputs: vec![*last, outlet.channel_id],
            });
            *last = outlet.mix_id;
        }
    }

    /// How long it must wait to be in time where it goes. `waits` has this for each channel.
    fn wanted_wait(&self, waits: impl Fn(NodeId) -> u32) -> u32 {
        let outlet = self.outlets.iter().find(|outlet| !outlet.leaving);
        // On its way out, it stays as it is.
        outlet.map_or(self.wait, |outlet| {
            if self.in_time || outlet.to.is_some() {
                waits(outlet.channel_id)
            } else {
                0
            }
        })
    }

    pub fn set_wait(&mut self, waits: impl Fn(NodeId) -> u32) {
        // Until the engine has the new way out, it is still heard through the old one.
        let mut new = self.outlets.iter().filter(|outlet| !outlet.leaving);
        if self.nodes.is_empty() && new.all(|outlet| outlet.nodes.is_empty()) {
            self.wait = self.wanted_wait(waits);
            self.align.set_wait(self.wait);
        }
    }

    /// Gives a new file the right wait from the start, so that it needs no fade.
    pub fn set_first_wait(&mut self, waits: impl Fn(NodeId) -> u32, rate: f64) {
        let wait = self.wanted_wait(waits);
        let id = self.align_id;
        let node = self.nodes.iter_mut().find(|(other, _)| *other == id);
        if let Some((_, node)) = node
            && wait != self.wait
        {
            let (align, controls) = Align::new(rate, wait);
            (*node, self.align, self.wait) = (Box::new(align), controls, wait);
        }
    }

    /// The nodes that no plan has taken yet.
    pub fn take_nodes(&mut self) -> Vec<(NodeId, Box<dyn Node>)> {
        let mut nodes = std::mem::take(&mut self.nodes);
        for outlet in &mut self.outlets {
            nodes.append(&mut outlet.nodes);
        }
        nodes
    }

    /// Keeps a node for the next plan, if it is from this file. Otherwise it comes back.
    pub fn give_back(&mut self, id: NodeId, node: Box<dyn Node>) -> Option<Box<dyn Node>> {
        if [self.player_id, self.align_id].contains(&id) {
            self.nodes.push((id, node));
            return None;
        }
        let mut outlets = self.outlets.iter_mut();
        match outlets.find(|outlet| [outlet.channel_id, outlet.mix_id].contains(&id)) {
            Some(outlet) => {
                outlet.nodes.push((id, node));
                None
            }
            None => Some(node),
        }
    }

    pub fn collect_garbage(&mut self) {
        self.player.collect_garbage();
        // Nobody needs to know when it heard the song stop.
        while self.player.next_played().is_some() {}
    }
}

impl Outlet {
    fn new(to: Option<NodeId>, gain: f32, tools: &mut Tools<'_>) -> Self {
        let (channel, controls) = Channel::new(tools.sample_rate, gain, 0.0);
        let (channel_id, mix_id) = (tools.node_id(), tools.node_id());
        let mut nodes: Vec<(NodeId, Box<dyn Node>)> = vec![(channel_id, Box::new(channel))];
        if to.is_some() {
            nodes.push((mix_id, Box::new(Mix::new(1.0))));
        }
        Self {
            to,
            channel_id,
            mix_id,
            nodes,
            channel: controls,
            leaving: false,
        }
    }

    fn leave(&mut self) {
        self.leaving = true;
        self.channel.set_gain(0.0);
    }
}
