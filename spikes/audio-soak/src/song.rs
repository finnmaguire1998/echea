//! The project that plays, and the edits made to it.

use std::sync::Arc;

use fq_engine::nodes::{Mix, Synth, SynthKeys};
use fq_engine::plan::{GraphSpec, Node, NodeId};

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
    synth: NodeId,
    gain: NodeId,
    keys: SynthKeys,
    lowest: u8,
}

/// The edited document. Every edit changes the graph.
pub struct Song {
    tracks: Vec<Track>,
    extra: Option<Track>,
    next_id: u32,
    edits: u32,
    sample_rate: f64,
    probe: Arc<Probe>,
}

impl Song {
    /// Starts with a four-note chord on every track.
    pub fn new(sample_rate: u32, probe: Arc<Probe>) -> (Song, Edit) {
        let mut song = Song {
            tracks: Vec::with_capacity(TRACKS),
            extra: None,
            next_id: MASTER.0 + 1,
            edits: 0,
            sample_rate: sample_rate.into(),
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
            // The queue holds far more notes than can arrive between edits.
            let _ = track.keys.note_off(track.lowest);
            let _ = track.keys.note_on(moved, 100);
            track.lowest = moved;
        }

        if step == 0 {
            // Any earlier extra track has been silent for a while.
            self.extra = None;
            self.extra = Some(self.new_track(48, &mut added));
        } else if step == RELEASE_AT {
            if let Some(extra) = &mut self.extra {
                for note in CHORD {
                    let _ = extra.keys.note_off(extra.lowest + note);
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
        let (synth, gain) = (self.new_id(), self.new_id());
        let (node, mut keys) = Synth::new(self.sample_rate);
        for note in CHORD {
            // The queue is new, so it has room.
            let _ = keys.note_on(lowest + note, 100);
        }
        self.add(synth, node, added);
        self.add(gain, Mix::new(TRACK_GAIN), added);
        Track {
            synth,
            gain,
            keys,
            lowest,
        }
    }

    fn graph(&self) -> GraphSpec {
        let tracks = || self.tracks.iter().chain(&self.extra);
        let mut nodes = vec![(MASTER, tracks().map(|track| track.gain).collect())];
        for track in tracks() {
            nodes.push((track.synth, vec![]));
            nodes.push((track.gain, vec![track.synth]));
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

    #[test]
    fn every_edit_changes_the_graph_and_can_be_played() {
        let (mut engine, mut control) = Engine::new(64);
        let (mut song, first) = Song::new(48_000, Arc::default());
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
        let (mut song, first) = Song::new(48_000, Arc::default());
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
}
