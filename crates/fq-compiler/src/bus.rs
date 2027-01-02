//! The effects on the whole song.
//!
//! ```text
//! every track → add together → effects → main output
//! ```
//!
//! The metronome, and sounds that are only being tried, go straight to the main output. They
//! wait for as long as these effects delay the sound, so they stay in time.

use std::sync::Arc;

use fq_engine::engine::Controller;
use fq_engine::nodes::Mix;
use fq_engine::plan::{Node, NodeId};
use fq_engine::song_time::SongTime;
use fq_model::{Effect, Song};

use crate::align::Stop;
use crate::row::{Row, Tools, Updated};

pub(crate) struct Bus {
    /// Adds the tracks together.
    sum_id: NodeId,
    /// Until a plan has taken it.
    sum: Option<Box<dyn Node>>,
    pub row: Row,
}

impl Bus {
    /// `time` is that of a player which is one of the inputs.
    pub fn new(time: Arc<SongTime>, next_node: &mut u32) -> Self {
        // Never used again, as the ids of all nodes.
        let sum_id = NodeId(*next_node);
        *next_node += 1;
        Self {
            sum_id,
            sum: Some(Box::new(Mix::new(1.0))),
            row: Row::new(time),
        }
    }

    /// Does the next step towards the song's effects. While they are switched off together,
    /// each is as if it were switched off.
    pub fn update(&mut self, song: &Song, tools: &mut Tools<'_>, is_new: bool) -> Updated {
        let on = song.main_effects_on();
        let effects: Vec<(_, Effect)> = (song.main_effects())
            .map(|(id, effect)| (id, effect.clone().with_on(effect.is_on() && on)))
            .collect();
        let effects: Vec<_> = effects.iter().map(|(id, effect)| (*id, effect)).collect();
        self.row.update(&effects, tools, is_new)
    }

    /// Lets go of the effects of a song that is not open any more.
    pub fn forget(&mut self) {
        self.row.forget();
    }

    /// Adds its nodes, which read these, and returns the last of them.
    pub fn stops(&self, inputs: Vec<NodeId>, stops: &mut Vec<Stop>) -> NodeId {
        stops.push(Stop {
            id: self.sum_id,
            latency: 0,
            inputs,
        });
        let mut last = self.sum_id;
        for (effect, latency) in self.row.node_ids().zip(self.row.latencies()) {
            stops.push(Stop {
                id: effect,
                latency,
                inputs: vec![last],
            });
            last = effect;
        }
        last
    }

    /// How late the effects make the sound.
    pub fn latency(&self) -> u32 {
        self.row.latencies().fold(0, u32::saturating_add)
    }

    /// Whether a fault has silenced a part of it, and so every track.
    pub fn has_failed(&self, controller: &Controller) -> bool {
        let mut nodes = std::iter::once(self.sum_id).chain(self.row.node_ids());
        nodes.any(|id| controller.has_failed(id))
    }

    /// The nodes that no plan has taken yet.
    pub fn take_nodes(&mut self) -> Vec<(NodeId, Box<dyn Node>)> {
        let sum = self.sum.take().map(|sum| (self.sum_id, sum));
        let mut nodes: Vec<_> = sum.into_iter().collect();
        nodes.extend(self.row.take_nodes());
        nodes
    }

    /// Keeps a node for the next plan, if it is from here. Otherwise it comes back.
    pub fn give_back(&mut self, id: NodeId, node: Box<dyn Node>) -> Option<Box<dyn Node>> {
        if id == self.sum_id {
            self.sum = Some(node);
            return None;
        }
        self.row.give_back(id, node)
    }
}

#[cfg(test)]
mod tests {
    use fq_devices::{drive, echo, filter, reverb, utility};
    use fq_engine::device::{Device, ParameterId};
    use fq_engine::nodes::Synth;
    use fq_model::{
        Chain, ClipId, Command, ControlId, DeviceId, Effect, Note, Song, Track, TrackId,
    };
    use fq_time::{TICKS_PER_SIXTEENTH, Tempo};

    use crate::band::{Playback, playback};
    use crate::{Sides, Sounds, render_offline, render_to_end};

    const RATE: u32 = 48_000;

    fn synth(_: TrackId, _: &Track) -> Box<dyn Device> {
        Box::new(Synth::new(RATE.into()).0)
    }

    /// A song with a few notes on its one track.
    fn song() -> Song {
        let mut song = Song::default();
        for (pitch, start) in [(48, 0), (60, 3), (67, 6), (72, 14)] {
            let note = Note {
                pitch,
                velocity: 110,
                start: start * TICKS_PER_SIXTEENTH,
                length: 2 * TICKS_PER_SIXTEENTH,
            };
            let id = song.new_note_id();
            song.apply(Command::AddNote(ClipId::new(0), id, note))
                .unwrap();
        }
        song
    }

    fn add(song: &mut Song, chain: Chain, kind: &str) -> DeviceId {
        let id = song.new_device_id();
        let effect = Box::new(Effect::new(kind));
        song.apply(Command::AddEffect(chain, id, usize::MAX, effect))
            .unwrap();
        id
    }

    fn first(song: &Song) -> Chain {
        Chain::Track(song.tracks().next().unwrap().0)
    }

    fn render(song: &Song) -> Sides {
        render_offline(song, &Sounds::default(), 0, synth, RATE, 256, 200_000).unwrap()
    }

    fn export(song: &Song) -> Sides {
        let sound = render_to_end(song, &Sounds::default(), synth, RATE, &mut |_| true);
        sound.unwrap().unwrap()
    }

    /// With one track, the end of its row and the start of the song's are the same place, so
    /// the samples must be the same. That includes the tempo that the echo follows.
    #[test]
    fn an_effect_on_the_whole_song_sounds_as_on_the_only_track() {
        for kind in [echo::ID, reverb::ID, drive::ID] {
            let (mut on_track, mut on_main) = (song(), song());
            let chain = first(&on_track);
            add(&mut on_track, chain, kind);
            add(&mut on_main, Chain::Main, kind);
            for song in [&mut on_track, &mut on_main] {
                song.apply(Command::SetMainVolume(-6.0)).unwrap();
            }
            assert_ne!(render(&on_main), render(&song()), "{kind}");
            assert!(render(&on_main) == render(&on_track), "{kind}");
            // Also the end of an export, where an echo is still ringing.
            let (main, track) = (export(&on_main), export(&on_track));
            assert_eq!(main.0.len(), track.0.len(), "{kind}");
            assert!(main == track, "{kind}");
        }
    }

    #[test]
    fn without_effects_on_the_whole_song_every_sample_is_as_before() {
        let mut changed = song();
        let echo = add(&mut changed, Chain::Main, echo::ID);
        changed.apply(Command::SwitchMainEffects(false)).unwrap();
        assert!(render(&changed) == render(&song()));
        changed.apply(Command::SwitchMainEffects(true)).unwrap();
        assert_ne!(render(&changed), render(&song()));
        changed.apply(Command::SwitchEffect(echo, false)).unwrap();
        assert!(render(&changed) == render(&song()));
        changed.apply(Command::RemoveEffect(echo)).unwrap();
        assert!(render(&changed) == render(&song()));
    }

    /// Everything that a new engine plays with the metronome on.
    fn clicks(song: &Song, frames: usize) -> Vec<f32> {
        let mut playback = playback(RATE, 256, synth);
        playback.band.set_metronome(true);
        playback.band.play_from(0);
        settle(&mut playback, song);
        let late = playback.band.latency_samples() as usize;
        let (mut left, mut right) = (vec![0.0; frames + late], vec![0.0; frames + late]);
        for (left, right) in left.chunks_mut(256).zip(right.chunks_mut(256)) {
            playback.engine.render(left, right);
        }
        left.split_off(late)
    }

    fn settle(playback: &mut Playback, song: &Song) {
        while !playback.band.update(song, &Sounds::default()).unwrap() {
            playback.engine.render(&mut [0.0], &mut [0.0]);
        }
    }

    /// The echo would repeat them, and drive would bend them. Drive also delays the sound,
    /// and the clicks must stay in time with that.
    #[test]
    fn the_metronome_does_not_go_through_them() {
        let mut changed = Song::default();
        add(&mut changed, Chain::Main, echo::ID);
        add(&mut changed, Chain::Main, drive::ID);
        assert!(clicks(&changed, 100_000) == clicks(&Song::default(), 100_000));
    }

    /// The effects on the whole song have a player of their own for the time. It must not
    /// take what is the metronome's, however often the song is sent.
    #[test]
    fn the_metronome_and_they_each_keep_their_own_time() {
        let mut song = song();
        song.apply(Command::SetTempo(Tempo::new(90.0).unwrap()))
            .unwrap();
        let mut changed = song.clone();
        add(&mut changed, Chain::Main, utility::ID);
        let heard = |song: &Song| {
            let mut playback = playback(RATE, 256, synth);
            playback.band.set_metronome(true);
            playback.band.play_from(0);
            settle(&mut playback, song);
            let (mut left, mut right) = (vec![0.0; 200_192], vec![0.0; 200_192]);
            for (left, right) in left.chunks_mut(256).zip(right.chunks_mut(256)) {
                playback.band.update(song, &Sounds::default()).unwrap();
                playback.engine.render(left, right);
                playback.band.collect_garbage();
            }
            left
        };
        assert!(heard(&changed) == heard(&song));
    }

    /// An echo's time is counted in beats, so it must hear the song's tempo.
    #[test]
    fn an_echo_on_the_whole_song_follows_the_tempo() {
        let (mut on_track, mut on_main) = (song(), song());
        for song in [&mut on_track, &mut on_main] {
            song.apply(Command::SetTempo(Tempo::new(90.0).unwrap()))
                .unwrap();
        }
        let chain = first(&on_track);
        add(&mut on_track, chain, echo::ID);
        add(&mut on_main, Chain::Main, echo::ID);
        assert!(render(&on_main) == render(&on_track));
    }

    #[test]
    fn changing_them_while_playing_never_clicks() {
        // A low note, so that any jump stands out from the sound itself.
        let mut song = Song::default();
        let note = Note {
            pitch: 36,
            velocity: 100,
            start: 0,
            length: 32 * TICKS_PER_SIXTEENTH,
        };
        let id = song.new_note_id();
        song.apply(Command::AddNote(ClipId::new(0), id, note))
            .unwrap();
        let mut playback = playback(RATE, 256, synth);
        playback.band.play_from(0);
        settle(&mut playback, &song);
        let (mut last, mut largest) = (0.0_f32, 0.0_f32);
        let mut play = |playback: &mut Playback, song: &Song| {
            let (mut left, mut right) = ([0.0; 256], [0.0; 256]);
            for _ in 0..40 {
                playback.band.update(song, &Sounds::default()).unwrap();
                playback.engine.render(&mut left, &mut right);
                playback.band.collect_garbage();
                for sample in left {
                    largest = largest.max((sample - last).abs());
                    last = sample;
                }
            }
            largest
        };
        let plain = play(&mut playback, &song);
        assert!(plain > 0.0);
        let filter = add(&mut song, Chain::Main, filter::ID);
        play(&mut playback, &song);
        let drive = add(&mut song, Chain::Main, drive::ID);
        play(&mut playback, &song);
        song.apply(Command::MoveEffect(drive, 0)).unwrap();
        play(&mut playback, &song);
        song.apply(Command::SwitchMainEffects(false)).unwrap();
        play(&mut playback, &song);
        song.apply(Command::SwitchMainEffects(true)).unwrap();
        play(&mut playback, &song);
        song.apply(Command::RemoveEffect(drive)).unwrap();
        play(&mut playback, &song);
        song.apply(Command::RemoveEffect(filter)).unwrap();
        let largest = play(&mut playback, &song);
        assert!(largest < 2.0 * plain, "{largest} against {plain}");
    }

    #[test]
    fn a_control_of_one_changes_what_is_heard() {
        let mut changed = song();
        let echo = add(&mut changed, Chain::Main, echo::ID);
        let before = render(&changed);
        let amount: ParameterId = echo::AMOUNT;
        changed
            .apply(Command::SetControl(echo, ControlId(amount.0), Some(0.0)))
            .unwrap();
        assert_ne!(render(&changed), before);
    }

    #[test]
    fn the_echo_of_one_song_is_not_heard_in_the_next() {
        let mut old = song();
        add(&mut old, Chain::Main, echo::ID);
        let mut playback = playback(RATE, 256, synth);
        playback.band.play_from(0);
        settle(&mut playback, &old);
        let block = |playback: &mut Playback, song: &Song| {
            playback.band.update(song, &Sounds::default()).unwrap();
            let (mut left, mut right) = ([0.0; 256], [0.0; 256]);
            playback.engine.render(&mut left, &mut right);
            playback.band.collect_garbage();
            left.iter().fold(0.0_f32, |high, s| high.max(s.abs()))
        };
        for _ in 0..100 {
            block(&mut playback, &old);
        }
        // Another song, without notes, whose echo has the same id.
        let mut new = Song::default();
        add(&mut new, Chain::Main, echo::ID);
        playback.band.stop();
        playback.band.start_another_song();
        for _ in 0..40 {
            block(&mut playback, &new);
        }
        let loudest = (0..400).fold(0.0_f32, |high, _| high.max(block(&mut playback, &new)));
        assert!(loudest < 1e-4, "{loudest}");
    }
}
