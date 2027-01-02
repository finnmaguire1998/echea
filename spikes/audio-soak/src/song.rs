//! The project that plays, and the edits made to it.

use std::sync::Arc;

use fq_devices::{compressor, equaliser, synth};
use fq_engine::effect::{EffectControls, EffectNode, EffectState};
use fq_engine::nodes::{Mix, Synth, SynthKeys};
use fq_engine::plan::{GraphSpec, Node, NodeId};
use fq_engine::player::{Pattern, PatternNote, Player, PlayerControls, Sounding};
use fq_platform::audio::StreamConfig;

use crate::probe::{Probe, Timed};

pub const TRACKS: usize = 64;
pub const EDITS_PER_SECOND: u32 = 20;
const MASTER: NodeId = NodeId(0);
/// Tracks rarely peak together, so this keeps the sum well below full scale.
const MASTER_GAIN: f32 = 1.0 / 16.0;
/// Steps above the lowest note.
const CHORD: [u8; 4] = [0, 4, 7, 12];
const TRACK_GAIN: f32 = 0.8;
/// An extra track comes and goes over this many edits.
const CYCLE: u32 = 20;
/// Leaves 0.2 s before the extra track goes, so its notes have faded out.
const RELEASE_AT: u32 = CYCLE - 5;

/// The next graph, with the nodes that are new in it.
pub struct Edit {
    pub graph: GraphSpec,
    pub added: Vec<Added>,
}

type Added = (NodeId, Box<dyn Node>);

struct Track {
    /// What comes before the gain, in order.
    nodes: Vec<NodeId>,
    gain: NodeId,
    keys: Keys,
    lowest: u8,
}

enum Keys {
    Plain(SynthKeys),
    /// These only have to stay, because the chord never ends.
    Full {
        _player: PlayerControls,
        _effects: Box<[EffectControls; 2]>,
    },
}

impl Keys {
    fn note_on(&mut self, note: u8) {
        if let Self::Plain(keys) = self {
            // The queue holds far more notes than can arrive between edits.
            let _ = keys.note_on(note, 100);
        }
    }

    fn note_off(&mut self, note: u8) {
        if let Self::Plain(keys) = self {
            let _ = keys.note_off(note);
        }
    }
}

/// The edited document. Every edit changes the graph.
pub struct Song {
    tracks: Vec<Track>,
    extra: Option<Track>,
    next_id: u32,
    edits: u32,
    config: StreamConfig,
    full: bool,
    probe: Arc<Probe>,
}

impl Song {
    /// Starts with a four-note chord on every track.
    pub fn new(config: StreamConfig, full: bool, probe: Arc<Probe>) -> (Song, Edit) {
        let mut song = Song {
            tracks: Vec::with_capacity(TRACKS),
            extra: None,
            next_id: MASTER.0 + 1,
            edits: 0,
            config,
            full,
            probe,
        };
        let mut added = Vec::new();
        for index in 0..TRACKS {
            let track = song.new_track(36 + (index % 24) as u8, &mut added);
            song.tracks.push(track);
        }
        song.add(MASTER, Mix::new(MASTER_GAIN), &mut added);
        let graph = song.graph();
        (song, Edit { graph, added })
    }

    /// Makes one edit: replaces a track's gain node and moves its lowest note.
    /// Now and then this also adds a track, or removes it again.
    pub fn edit(&mut self) -> Edit {
        let mut added = Vec::new();
        let step = self.edits % CYCLE;
        let index = self.edits as usize % TRACKS;
        self.edits = self.edits.wrapping_add(1);

        let gain = self.new_id();
        self.add(gain, Mix::new(TRACK_GAIN), &mut added);
        if let Some(track) = self.tracks.get_mut(index) {
            track.gain = gain;
            let moved = 36 + (track.lowest - 36 + 5) % 24;
            track.keys.note_off(track.lowest);
            track.keys.note_on(moved);
            track.lowest = moved;
        }

        // A full song has no extra track, because its notes do not end.
        if step == 0 && !self.full {
            // Any earlier extra track has been silent for a while.
            self.extra = None;
            self.extra = Some(self.new_track(48, &mut added));
        } else if step == RELEASE_AT {
            if let Some(extra) = &mut self.extra {
                for note in CHORD {
                    extra.keys.note_off(extra.lowest + note);
                }
            }
        } else if step == CYCLE - 1 {
            self.extra = None;
        }
        Edit {
            graph: self.graph(),
            added,
        }
    }

    fn new_id(&mut self) -> NodeId {
        let id = NodeId(self.next_id);
        self.next_id += 1;
        id
    }

    fn add(&self, id: NodeId, node: impl Node + 'static, added: &mut Vec<Added>) {
        let timed = Timed {
            node,
            id: id.0,
            probe: Arc::clone(&self.probe),
        };
        added.push((id, Box::new(timed)));
    }

    fn new_track(&mut self, lowest: u8, added: &mut Vec<Added>) -> Track {
        let (nodes, keys) = if self.full {
            self.full_track(lowest, added)
        } else {
            let (node, keys) = Synth::new(self.config.sample_rate.into());
            let mut keys = Keys::Plain(keys);
            for note in CHORD {
                keys.note_on(lowest + note);
            }
            let id = self.new_id();
            self.add(id, node, added);
            (vec![id], keys)
        };
        let gain = self.new_id();
        self.add(gain, Mix::new(TRACK_GAIN), added);
        Track {
            nodes,
            gain,
            keys,
            lowest,
        }
    }

    /// As in the `full_song` benchmark: a chord that never ends, every point of the equaliser,
    /// and a compressor that always works.
    fn full_track(&mut self, lowest: u8, added: &mut Vec<Added>) -> (Vec<NodeId>, Keys) {
        /// About a day, in ticks.
        const LENGTH: i64 = 200_000_000;
        let rate = f64::from(self.config.sample_rate);
        let frames = self.config.buffer_frames as usize;
        let (player, mut keys) = Player::new(rate, frames, Box::new(synth::Synth::new()));
        let notes = CHORD.map(|note| PatternNote {
            pitch: lowest + note,
            velocity: 100,
            start: 0,
            length: LENGTH,
        });
        let pattern = Pattern::new(&notes, LENGTH, None, 25.0, 960);
        // The queues are new, so they have room.
        let _ = keys.set_pattern(pattern.expect("the chord is in order"));
        let _ = keys.play_from(0, Sounding::default());
        let points: Vec<_> = (0..equaliser::POINTS)
            .flat_map(|place| [(equaliser::on(place), 1.0), (equaliser::gain(place), 6.0)])
            .collect();
        let shaping = equaliser::Equaliser::with_values(&points);
        let evening = compressor::Compressor::with_values(&[(compressor::STARTS_AT, -50.0)]);
        let effect =
            |device| EffectNode::new(rate, frames, device, player.song_time(), EffectState::On);
        let (shaping, shaping_control) = effect(Box::new(shaping));
        let (evening, evening_control) = effect(Box::new(evening));
        let ids = [self.new_id(), self.new_id(), self.new_id()];
        self.add(ids[0], player, added);
        self.add(ids[1], shaping, added);
        self.add(ids[2], evening, added);
        let keys = Keys::Full {
            _player: keys,
            _effects: Box::new([shaping_control, evening_control]),
        };
        (ids.to_vec(), keys)
    }

    fn graph(&self) -> GraphSpec {
        let tracks = || self.tracks.iter().chain(&self.extra);
        let mut nodes = vec![(MASTER, tracks().map(|track| track.gain).collect())];
        for track in tracks() {
            let mut before = vec![];
            for id in track.nodes.iter().chain([&track.gain]) {
                nodes.push((*id, std::mem::replace(&mut before, vec![*id])));
            }
        }
        GraphSpec {
            nodes,
            output: MASTER,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fq_engine::engine::Engine;
    use fq_engine::plan::compile;
    use std::collections::HashSet;

    const CONFIG: StreamConfig = StreamConfig {
        sample_rate: 48_000,
        buffer_frames: 64,
    };

    #[test]
    fn every_edit_changes_the_graph_and_can_be_played() {
        let (mut engine, mut control) = Engine::new(64);
        let (mut song, first) = Song::new(CONFIG, false, Arc::default());
        let (mut out, mut right) = ([0.0; 64], [0.0; 64]);
        let mut before = HashSet::new();
        let (mut sizes, mut freed, mut peak) = (HashSet::new(), 0, 0.0_f32);
        let edits = 3 * CYCLE as usize;
        let mut next = Some(first);
        for _ in 0..=edits {
            let Edit { graph, added } = next.take().unwrap_or_else(|| song.edit());
            let ids: HashSet<_> = graph.nodes.iter().map(|(id, _)| *id).collect();
            assert_ne!(ids, before);
            before = ids;
            sizes.insert(graph.nodes.len());
            control.submit(compile(&graph, 64).unwrap(), added).unwrap();
            // About as long as there is between edits, so that notes can fade.
            for _ in 0..37 {
                engine.render(&mut out, &mut right);
                peak = out.iter().fold(peak, |peak, s| peak.max(s.abs()));
            }
            freed += control.collect_garbage();
        }
        assert_eq!(sizes, HashSet::from([TRACKS * 2 + 1, TRACKS * 2 + 3]));
        // Each edit retires a plan and a gain node. An extra track is two more.
        assert_eq!(freed, edits * 2 + 3 * 2);
        assert!((0.01..1.0).contains(&peak), "the loudest sample is {peak}");
    }

    #[test]
    fn edits_do_not_click() {
        let (mut engine, mut control) = Engine::new(64);
        let (mut song, first) = Song::new(CONFIG, false, Arc::default());
        let mut next = Some(first);
        let (mut last, mut largest) = (0.0_f32, 0.0_f32);
        for _ in 0..2 * CYCLE {
            let Edit { graph, added } = next.take().unwrap_or_else(|| song.edit());
            control.submit(compile(&graph, 64).unwrap(), added).unwrap();
            let (mut out, mut right) = ([0.0; 37 * 64], [0.0; 37 * 64]);
            engine.render(&mut out, &mut right);
            for sample in out {
                largest = largest.max((sample - last).abs());
                last = sample;
            }
            control.collect_garbage();
        }
        assert!(largest < 0.1, "a jump of {largest}");
    }

    #[test]
    fn a_full_song_goes_on_while_it_is_edited() {
        let (mut engine, mut control) = Engine::new(64);
        let (mut song, first) = Song::new(CONFIG, true, Arc::default());
        let mut next = Some(first);
        for _ in 0..2 * CYCLE {
            let Edit { graph, added } = next.take().unwrap_or_else(|| song.edit());
            assert_eq!(graph.nodes.len(), TRACKS * 4 + 1);
            control.submit(compile(&graph, 64).unwrap(), added).unwrap();
            let (mut out, mut right) = ([0.0; 37 * 64], [0.0; 37 * 64]);
            engine.render(&mut out, &mut right);
            control.collect_garbage();
            let peak = out.iter().fold(0.0_f32, |peak, s| peak.max(s.abs()));
            assert!((0.01..1.0).contains(&peak), "the loudest sample is {peak}");
        }
        assert_eq!(control.failed_node(), None);
    }
}
