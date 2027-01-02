//! Works out how long everything must wait: the sound, so that it stays in time when an effect
//! delays some of it, and the song on each track, so that one can be early or late.

use std::collections::HashMap;

use fq_engine::plan::NodeId;

/// One node of a graph.
pub(crate) struct Stop {
    pub id: NodeId,
    /// How late its sound comes out, in samples.
    pub latency: u32,
    /// The nodes that it reads.
    pub inputs: Vec<NodeId>,
}

/// For each node, how long the sound from each input must wait, so that everything a node
/// adds together left the start at the same time. In the order of the lists. No cycles.
///
/// An input that is not in the graph counts as a start.
pub(crate) fn waits(graph: &[Stop]) -> Vec<Vec<u32>> {
    let mut left: HashMap<NodeId, Option<u32>> = graph.iter().map(|stop| (stop.id, None)).collect();
    // When the sound of a node comes out, or `None` if that is not known yet.
    let leaves = |left: &HashMap<_, _>, id| left.get(id).copied().unwrap_or(Some(0));
    // Once is enough if every node comes after its inputs.
    let mut more = true;
    while more {
        more = false;
        for stop in graph {
            if leaves(&left, &stop.id).is_some() {
                continue;
            }
            let inputs = stop.inputs.iter().map(|input| leaves(&left, input));
            if let Some(inputs) = inputs.collect::<Option<Vec<u32>>>() {
                let reached = inputs.into_iter().max().unwrap_or(0);
                left.insert(stop.id, Some(reached.saturating_add(stop.latency)));
                more = true;
            }
        }
    }
    let waits = graph.iter().map(|stop| {
        let inputs = stop.inputs.iter();
        let inputs: Vec<_> = inputs
            .map(|input| leaves(&left, input).unwrap_or(0))
            .collect();
        let latest = inputs.iter().copied().max().unwrap_or(0);
        inputs.into_iter().map(|leaves| latest - leaves).collect()
    });
    waits.collect()
}

/// How long the song waits on each track, in samples. A track can only be early if all the others
/// wait, but that is no reason for live notes to wait too. So this is apart from [`waits`], and
/// the players hold back the song alone.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Shift {
    sample_rate: u32,
    /// How long a track waits that is neither early nor late.
    pub usual: u32,
}

impl Shift {
    /// For tracks that are this late, as in [`TrackInfo::late`](fq_model::TrackInfo::late).
    pub fn new(tracks: impl Iterator<Item = i16>, sample_rate: u32) -> Self {
        let on_time = Self {
            sample_rate,
            usual: 0,
        };
        let earliest = tracks.map(|late| on_time.samples(late)).min();
        Self {
            usual: earliest.map_or(0, |samples| samples.min(0).unsigned_abs()),
            ..on_time
        }
    }

    /// How many samples later than usual that is.
    fn samples(&self, late: i16) -> i32 {
        const TENTHS_PER_SECOND: f64 = 10_000.0;
        (f64::from(late) * f64::from(self.sample_rate) / TENTHS_PER_SECOND).round() as i32
    }

    /// How long a track waits that is this late.
    pub fn wait(&self, late: i16) -> u32 {
        self.usual.saturating_add_signed(self.samples(late))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::f64::consts::TAU;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use fq_devices::{click, drum_kit, echo, filter, one_drum, sampler, silent, synth, utility};
    use fq_engine::align::Align;
    use fq_engine::device::{
        Device, DeviceDescriptor, DeviceEvent, DeviceKind, EventBuffer, NoteKey, ProcessConfig,
        ProcessContext, Tail, TimedEvent, Transport,
    };
    use fq_engine::plan::{Stereo, StereoMut};
    use fq_model::{
        Chain, Clip, ClipTimes, Command, DeviceId, Effect, Note, NoteId, Song, Track, TrackId,
        TrackInfo,
    };
    use fq_time::{TICKS_PER_QUARTER, TICKS_PER_SIXTEENTH, Tempo};

    use super::*;
    use crate::band::{Playback, playback_with};
    use crate::row::MakeEffect;
    use crate::{BLOCK, Sides, Sounds, export, render_frames, start};

    fn stop(id: NodeId, latency: u32, inputs: &[NodeId]) -> Stop {
        Stop {
            id,
            latency,
            inputs: inputs.to_vec(),
        }
    }

    #[test]
    fn the_quicker_path_waits_for_the_slower_one() {
        let [start, limiter, main] = [0, 1, 2].map(NodeId);
        let graph = [
            stop(start, 0, &[]),
            stop(limiter, 72, &[start]),
            stop(main, 0, &[start, limiter]),
        ];
        assert_eq!(waits(&graph), [vec![], vec![0], vec![72, 0]]);
    }

    #[test]
    fn every_path_through_a_random_graph_takes_equally_long() {
        let mut random = 0x9E37_79B9_7F4A_7C15_u64;
        let mut below = |limit: usize| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            (random % limit as u64) as usize
        };
        let (mut waited, mut joined) = (0, 0);
        for _ in 0..10_000 {
            // The first node is the only start. Each later one reads some before it, perhaps
            // twice.
            let count = 2 + below(9);
            let mut graph = vec![stop(NodeId(0), below(3) as u32 * 50, &[])];
            for id in 1..count {
                let inputs: Vec<_> = (0..1 + below(4))
                    .map(|_| NodeId(below(id) as u32))
                    .collect();
                let latency = [0, below(1_000)][below(2)];
                graph.push(stop(NodeId(id as u32), latency as u32, &inputs));
            }
            // The order of the list must not matter.
            for i in (1..count).rev() {
                graph.swap(i, below(i + 1));
            }
            let waits = waits(&graph);

            // Each different time that a path from the start to this node takes.
            let mut times = vec![BTreeSet::new(); count];
            for id in 0..count {
                let at = graph.iter().position(|stop| stop.id.0 == id as u32);
                let (stop, waits) = (&graph[at.unwrap()], &waits[at.unwrap()]);
                assert_eq!(stop.inputs.len(), waits.len());
                let mut all = BTreeSet::new();
                if id == 0 {
                    all.insert(stop.latency);
                }
                for (input, wait) in stop.inputs.iter().zip(waits) {
                    let before = times[input.0 as usize].iter();
                    all.extend(before.map(|time| time + wait + stop.latency));
                    waited += usize::from(*wait > 0);
                }
                joined += usize::from(stop.inputs.len() > 1);
                // Nobody waits for longer than necessary.
                assert!(stop.inputs.is_empty() || waits.contains(&0));
                assert_eq!(all.len(), 1, "node {id}");
                times[id] = all;
            }
        }
        assert!(waited > 10_000 && joined > 10_000, "{waited} {joined}");
    }

    const RATE: u32 = 48_000;
    /// How long a fade takes.
    const FADE: usize = 480;
    /// The samples in one turn of the tone, which has 100 Hz.
    const TURN: usize = 480;
    const LEVEL: f64 = 0.1;

    struct Random(u64);

    impl Random {
        fn below(&mut self, limit: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % limit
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

    /// Holds sound back by its latency.
    struct Late {
        kept: Vec<f32>,
        at: usize,
    }

    impl Late {
        fn new(latency: u32) -> Self {
            Self {
                kept: vec![0.0; latency as usize],
                at: 0,
            }
        }

        fn next(&mut self, sample: f32) -> f32 {
            let most = self.kept.len();
            let Some(kept) = self.kept.get_mut(self.at) else {
                return sample;
            };
            self.at = (self.at + 1) % most;
            std::mem::replace(kept, sample)
        }
    }

    /// Plays a steady tone, or a click for each note. Each is late.
    struct Instrument {
        late: Late,
        level: f32,
        clicks: Arc<AtomicBool>,
        time: usize,
    }

    impl Device for Instrument {
        fn descriptor(&self) -> Arc<DeviceDescriptor> {
            descriptor(DeviceKind::Instrument)
        }

        fn prepare(&mut self, _: &ProcessConfig) {}

        fn process(&mut self, context: ProcessContext<'_>) {
            let clicks = self.clicks.load(Ordering::Relaxed);
            let starts = context.events.iter();
            let starts = starts.filter(|event| matches!(event.event, DeviceEvent::NoteOn { .. }));
            let starts: Vec<_> = starts.map(|event| event.frame).collect();
            for (i, left) in context.output.left.iter_mut().enumerate() {
                self.time += 1;
                let sound = if clicks {
                    f32::from(starts.contains(&i)) * self.level
                } else {
                    let turns = (self.time % TURN) as f64 / TURN as f64;
                    (LEVEL * (TAU * turns).sin()) as f32
                };
                *left = self.late.next(sound);
            }
            context.output.right.copy_from_slice(context.output.left);
        }

        fn reset(&mut self) {}

        fn latency_samples(&self) -> u32 {
            self.late.kept.len() as u32
        }

        fn tail(&self) -> Tail {
            Tail::Samples(0)
        }
    }

    /// Changes the sound by a factor, late.
    struct LateEffect(Late, f32);

    impl Device for LateEffect {
        fn descriptor(&self) -> Arc<DeviceDescriptor> {
            descriptor(DeviceKind::Effect)
        }

        fn prepare(&mut self, _: &ProcessConfig) {}

        fn process(&mut self, context: ProcessContext<'_>) {
            assert!(self.1.is_finite(), "a deliberate fault");
            let input = context.inputs[0].left;
            for (left, input) in context.output.left.iter_mut().zip(input) {
                *left = self.0.next(*input) * self.1;
            }
            context.output.right.copy_from_slice(context.output.left);
        }

        fn reset(&mut self) {
            self.0.kept.fill(0.0);
        }

        fn latency_samples(&self) -> u32 {
            self.0.kept.len() as u32
        }

        fn tail(&self) -> Tail {
            Tail::Samples(self.0.kept.len() as u64)
        }
    }

    /// Makes effects of types such as `"-0.5 72"`: the factor, and how late it is.
    fn make_effect() -> MakeEffect {
        Box::new(|kind| {
            let (factor, latency) = kind.split_once(' ')?;
            let late = Late::new(latency.parse().unwrap());
            Some(Box::new(LateEffect(late, factor.parse().unwrap())))
        })
    }

    /// Each track's instrument is late by the number at its place, or not at all.
    fn testing(rate: u32, block: usize, late: Vec<u32>, clicks: &Arc<AtomicBool>) -> Playback {
        let clicks = Arc::clone(clicks);
        let make = move |id: TrackId, _: &Track| {
            let place = id.number() as usize;
            Box::new(Instrument {
                late: Late::new(late.get(place).copied().unwrap_or(0)),
                // Each track has a level of its own, so that no two sums are the same.
                level: 0.01 * (1 << (place % 5)) as f32,
                clicks: Arc::clone(&clicks),
                time: 0,
            }) as Box<dyn Device>
        };
        playback_with(rate, block, make, make_effect())
    }

    fn clicking() -> Arc<AtomicBool> {
        Arc::new(AtomicBool::new(true))
    }

    /// A track with a note on each of the first two beats.
    fn new_track(song: &Song) -> Track {
        let note = |beat| Note {
            pitch: 60,
            velocity: 100,
            start: beat * TICKS_PER_QUARTER,
            length: TICKS_PER_SIXTEENTH,
        };
        let first = song.new_note_id();
        let second = NoteId::new(first.number() + 1);
        let clip = Clip::new(ClipTimes::new(0, song.loop_length()));
        let clip = clip.with_notes([(first, note(0)), (second, note(1))]);
        let track = Track::new(song.new_track_info(), song.new_device_id());
        track.with_clip(song.new_clip_id(), clip)
    }

    fn add_effect(song: &mut Song, track: TrackId, place: usize, effect: Effect) -> DeviceId {
        let id = song.new_device_id();
        song.apply(Command::AddEffect(
            Chain::Track(track),
            id,
            place,
            Box::new(effect),
        ))
        .unwrap();
        id
    }

    /// Only tracks as in [`new_track`].
    fn new_song(tracks: usize) -> Song {
        let mut song = Song::default();
        let old: Vec<_> = song.tracks().map(|(id, _)| id).collect();
        for _ in 0..tracks {
            let add =
                Command::AddTrack(song.new_track_id(), usize::MAX, Box::new(new_track(&song)));
            song.apply(add).unwrap();
        }
        for id in old {
            song.apply(Command::RemoveTrack(id)).unwrap();
        }
        song
    }

    fn block(playback: &mut Playback, frames: usize) -> Vec<f32> {
        let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
        playback.engine.render(&mut left, &mut right);
        left
    }

    /// Updates and plays until the engine has everything.
    fn settle(playback: &mut Playback, song: &Song) {
        for _ in 0..200 {
            if playback.band.update(song, &Sounds::default()).unwrap() {
                return;
            }
            block(playback, 256);
        }
        panic!("the engine never had everything");
    }

    #[test]
    fn every_track_of_a_random_song_arrives_on_the_same_sample() {
        // Low, so that the beats are close together.
        const RATE: u32 = 8_000;
        let mut random = Random(0x9E37_79B9_7F4A_7C15);
        let mut late_songs = 0;
        for _ in 0..1_000 {
            let mut song = new_song(1 + random.below(5) as usize);
            let bpm = 120.0 + random.below(180) as f64;
            song.apply(Command::SetTempo(Tempo::new(bpm).unwrap()))
                .unwrap();
            let plain = song.clone();
            let ids: Vec<_> = song.tracks().map(|(id, _)| id).collect();
            let mut late = vec![0; 10];
            let mut longest = 0;
            for id in ids {
                let place = id.number() as usize;
                late[place] = [0, random.below(700) as u32][random.below(2) as usize];
                let mut sum = late[place];
                for _ in 0..random.below(Track::MOST_EFFECTS as u64 + 1) {
                    let latency = [0, random.below(900) as u32][random.below(2) as usize];
                    let effect = Effect::new(format!("1 {latency}"));
                    // The sound that goes past one that is off is as late.
                    let effect = effect.with_on(random.below(3) > 0);
                    add_effect(&mut song, id, usize::MAX, effect);
                    sum += latency;
                }
                longest = longest.max(sum);
            }
            let metronome = random.below(2) == 0;
            let render = |song: &Song, late: Vec<u32>, frames| {
                let mut playback = testing(RATE, 256, late, &clicking());
                playback.band.set_metronome(metronome);
                let mut playback = start(song, &Sounds::default(), 0, playback).unwrap();
                let blocks = (0..frames).step_by(256);
                let sound: Vec<_> = blocks.flat_map(|_| block(&mut playback, 256)).collect();
                (playback.band.latency_samples() as usize, sound)
            };
            let (none, expected) = render(&plain, Vec::new(), 5_000);
            assert_eq!(none, 0);
            if !metronome {
                // Both beats, with all tracks on one sample.
                let clicks: Vec<_> = (0..5_000).filter(|i| expected[*i] != 0.0).collect();
                assert_eq!((clicks.len(), clicks[0]), (2, 0));
            }
            let longest = longest as usize;
            let (latency, sound) = render(&song, late, 5_000 + longest);
            assert_eq!(latency, longest);
            assert!(sound[..longest].iter().all(|sample| *sample == 0.0));
            assert!(sound[longest..][..5_000] == expected[..5_000]);
            late_songs += usize::from(longest > 0);
        }
        assert!(late_songs > 500, "{late_songs}");
    }

    /// An edit that a person could make.
    fn random_edit(song: &mut Song, random: &mut Random) -> Option<Command> {
        let tracks: Vec<_> = song.tracks().map(|(id, _)| id).collect();
        let track = tracks.get(random.below(tracks.len().max(1) as u64) as usize);
        let Some(&track) = track else {
            let new = Box::new(new_track(song));
            return song
                .apply(Command::AddTrack(song.new_track_id(), 0, new))
                .ok();
        };
        let effects = song.track(track).unwrap().effects();
        let effects: Vec<_> = effects.map(|(id, _)| id).collect();
        let effect = effects.get(random.below(effects.len().max(1) as u64) as usize);
        let effect = effect.copied().unwrap_or(song.new_device_id());
        let place = random.below(4) as usize;
        let command = match random.below(20) {
            0..=4 if effects.len() < MOST_EFFECTS => {
                let factor = ["1", "-1", "0.5"][random.below(3) as usize];
                let latency = [0, 72, random.below(2_000)][random.below(3) as usize];
                let new = Effect::new(format!("{factor} {latency}"));
                let new = new.with_on(random.below(4) > 0);
                Command::AddEffect(
                    Chain::Track(track),
                    song.new_device_id(),
                    place,
                    Box::new(new),
                )
            }
            0..=6 => Command::RemoveEffect(effect),
            7..=10 => Command::MoveEffect(effect, place),
            11..=13 => Command::SwitchEffect(effect, random.below(2) == 0),
            14 | 15 if tracks.len() < MOST_TRACKS => {
                let new = Box::new(new_track(song));
                Command::AddTrack(song.new_track_id(), place, new)
            }
            14..=16 => Command::RemoveTrack(track),
            17 => {
                let muted = random.below(2) == 0;
                let info = song.track(track).unwrap().info().clone();
                Command::ChangeTrack(track, TrackInfo { muted, ..info })
            }
            _ => Command::SetTempo(Tempo::new(60.0 + random.below(200) as f64).unwrap()),
        };
        song.apply(command).ok()
    }

    /// At most this many tracks, and effects on each, while a song is edited.
    const MOST_TRACKS: usize = 3;
    const MOST_EFFECTS: usize = 3;

    #[test]
    fn no_edit_clicks_and_every_track_ends_in_line() {
        let mut random = Random(0x2545_F491_4F6C_DD1D);
        let clicks = Arc::<AtomicBool>::default();
        // Some instruments are late too.
        let late: Vec<_> = (0..20_000).map(|id| [0, 0, 300][id % 3]).collect();
        let mut playback = testing(RATE, 512, late.clone(), &clicks);
        playback.band.play_from(0);
        let mut song = new_song(2);
        let mut undo: Vec<Command> = Vec::new();
        // Every tone starts from 0, so it is no click either.
        let mut last = 0.0;
        let (mut largest, mut asleep) = (0.0_f32, 0);
        let (mut unfinished, mut changes, mut latency) = (0, 0, 0);
        for round in 0..10_000 {
            if random.below(3) == 0 {
                if let Some(command) = undo.pop() {
                    song.apply(command).unwrap();
                }
            } else {
                undo.extend(random_edit(&mut song, &mut random));
            }
            unfinished += usize::from(!playback.band.update(&song, &Sounds::default()).unwrap());
            changes += usize::from(playback.band.latency_samples() != latency);
            latency = playback.band.latency_samples();
            // Nobody has to know what was played, but the list must not fill up.
            while playback.band.next_played().is_some() {}
            // Sometimes the engine is slow, and many edits come together. In that time the
            // queues for plans, notes and the tempo fill up.
            if round % 500 == 0 {
                asleep = 200;
            }
            asleep -= asleep.min(1);
            if asleep > 0 || random.below(3) == 0 {
                continue;
            }
            // Sometimes there is time for everything to finish.
            let blocks = if random.below(20) == 0 { 30 } else { 1 };
            for _ in 0..blocks {
                let frames = 1 + random.below(512) as usize;
                for sample in block(&mut playback, frames) {
                    largest = largest.max((sample - last).abs());
                    last = sample;
                }
                playback.band.update(&song, &Sounds::default()).unwrap();
                playback.band.collect_garbage();
            }
        }
        assert!(
            unfinished > 2_000 && changes > 500,
            "{unfinished} {changes}"
        );

        // The largest step of the tone itself. No effect here makes it larger.
        let tone = LEVEL * TAU / TURN as f64;
        // Each effect can add to that while it fades: what goes in changes by up to LEVEL in
        // one fade, and what comes out by up to twice LEVEL. So does a wait. A track that
        // comes, goes or is muted changes by LEVEL.
        let fades = (3 * MOST_EFFECTS + 2 + 1) as f64 * LEVEL / FADE as f64;
        // As many tracks again can be fading out. The last part is for rounding.
        let most = (2 * MOST_TRACKS) as f64 * (tone + fades) * 1.001;
        // One track that jumped by half a turn would make a step of up to 0.2.
        assert!(
            most < 0.03 && f64::from(largest) <= most,
            "{largest}, {most}"
        );

        // Now the tones stop, and everything old dies away.
        playback.band.stop();
        clicks.store(true, Ordering::Relaxed);
        while song.tracks().count() < MOST_TRACKS {
            let new = Box::new(new_track(&song));
            let add = Command::AddTrack(song.new_track_id(), 0, new);
            song.apply(add).unwrap();
        }
        let ids: Vec<_> = song.tracks().map(|(id, _)| id).collect();
        for id in ids {
            let info = song.track(id).unwrap().info().clone();
            let info = TrackInfo {
                muted: false,
                ..info
            };
            song.apply(Command::ChangeTrack(id, info)).unwrap();
        }
        settle(&mut playback, &song);
        for _ in 0..100 {
            block(&mut playback, 512);
        }
        assert!(block(&mut playback, 512).iter().all(|s| *s == 0.0));

        // It sounds as if nothing had ever changed.
        playback.band.play_from(0);
        settle(&mut playback, &song);
        let latency = playback.band.latency_samples();
        assert!(latency > 0);
        let frames = 60_000;
        let live = render_frames(playback, 512, frames).0;
        let fresh = start(
            &song,
            &Sounds::default(),
            0,
            testing(RATE, 512, late, &clicks),
        )
        .unwrap();
        assert_eq!(fresh.band.latency_samples(), latency);
        assert!(live == render_frames(fresh, 512, frames).0);
        assert!(live[0] != 0.0, "every track has a note on the first beat");
    }

    #[test]
    fn a_change_of_wait_happens_with_the_change_of_the_effect() {
        let mut song = new_song(2);
        let (first, _) = song.tracks().next().unwrap();
        let clicks = Arc::<AtomicBool>::default();
        let mut playback = testing(RATE, 256, Vec::new(), &clicks);
        settle(&mut playback, &song);
        for _ in 0..4 {
            block(&mut playback, 256);
        }
        assert_eq!(playback.band.latency_samples(), 0);
        let add = Effect::new("1 240");
        let id = add_effect(&mut song, first, 0, add);
        // The engine does not have the effect yet, so nothing waits.
        assert!(!playback.band.update(&song, &Sounds::default()).unwrap());
        assert_eq!(playback.band.latency_samples(), 0);
        for _ in 0..5 {
            assert!(!playback.band.update(&song, &Sounds::default()).unwrap());
        }
        assert_eq!(playback.band.latency_samples(), 0);
        // Now the engine plays it, but its sound is not whole yet.
        block(&mut playback, 256);
        assert!(!playback.band.update(&song, &Sounds::default()).unwrap());
        assert_eq!(playback.band.latency_samples(), 0);
        block(&mut playback, 256);
        assert!(playback.band.update(&song, &Sounds::default()).unwrap());
        assert_eq!(playback.band.latency_samples(), 240);
        // Switching it off changes no wait.
        song.apply(Command::SwitchEffect(id, false)).unwrap();
        settle(&mut playback, &song);
        assert_eq!(playback.band.latency_samples(), 240);
        for _ in 0..8 {
            block(&mut playback, 256);
        }
        song.apply(Command::RemoveEffect(id)).unwrap();
        assert!(!playback.band.update(&song, &Sounds::default()).unwrap());
        assert_eq!(playback.band.latency_samples(), 0);
        settle(&mut playback, &song);
        assert_eq!(playback.band.latency_samples(), 0);
    }

    #[test]
    fn nobody_waits_for_a_track_that_has_failed() {
        let mut song = new_song(2);
        let (first, _) = song.tracks().next().unwrap();
        // It panics as soon as it runs.
        add_effect(&mut song, first, 0, Effect::new("inf 500"));
        let mut playback = testing(RATE, 256, Vec::new(), &clicking());
        settle(&mut playback, &song);
        assert_eq!(playback.band.latency_samples(), 500);
        block(&mut playback, 256);
        assert!(playback.band.remove_failed());
        settle(&mut playback, &song);
        assert_eq!(playback.band.latency_samples(), 0);
        for _ in 0..4 {
            block(&mut playback, 256);
        }
        // The other track is on time.
        playback.band.play_from(0);
        settle(&mut playback, &song);
        assert!(block(&mut playback, 256)[0] != 0.0);
    }

    #[test]
    fn another_song_starts_with_waits_of_its_own() {
        let mut old = new_song(2);
        let (first, _) = old.tracks().next().unwrap();
        add_effect(&mut old, first, 0, Effect::new("1 900"));
        let mut playback = testing(RATE, 256, Vec::new(), &clicking());
        settle(&mut playback, &old);
        block(&mut playback, 256);
        assert_eq!(playback.band.latency_samples(), 900);
        for latency in [0, 500] {
            let mut song = new_song(3);
            let (first, _) = song.tracks().next().unwrap();
            add_effect(&mut song, first, 0, Effect::new(format!("1 {latency}")));
            playback.band.start_another_song();
            playback.band.play_from(0);
            assert!(
                !playback.band.update(&song, &Sounds::default()).unwrap(),
                "the old tracks fade"
            );
            assert_eq!(playback.band.latency_samples(), latency);
            let live: Vec<_> = (0..20).flat_map(|_| block(&mut playback, 256)).collect();
            let fresh = start(
                &song,
                &Sounds::default(),
                0,
                testing(RATE, 256, Vec::new(), &clicking()),
            )
            .unwrap();
            let fresh = render_frames(fresh, 256, 4_000).0;
            assert!(live[latency as usize..][..4_000] == fresh);
            playback.band.stop();
            settle(&mut playback, &song);
            for _ in 0..50 {
                block(&mut playback, 256);
            }
        }
    }

    #[test]
    fn an_export_starts_on_the_beat_and_keeps_its_length() {
        let sound = |latency: Option<u32>| -> (Sides, Sides) {
            let mut song = new_song(2);
            let (first, _) = song.tracks().next().unwrap();
            if let Some(latency) = latency {
                add_effect(&mut song, first, 0, Effect::new(format!("1 {latency}")));
            }
            let playback = || {
                let synth = |_, _: &Track| Box::new(synth::Synth::new()) as Box<dyn Device>;
                playback_with(RATE, BLOCK, synth, make_effect())
            };
            let start = render_frames(
                start(&song, &Sounds::default(), 0, playback()).unwrap(),
                BLOCK,
                30_000,
            );
            let whole = export(&song, &Sounds::default(), playback(), RATE, &mut |_| true);
            (start, whole.unwrap().unwrap())
        };
        let expected = sound(None);
        assert!(expected.0.0[..100].iter().any(|sample| *sample != 0.0));
        for latency in [0, 1, 72, 256, 5_000] {
            assert!(sound(Some(latency)) == expected, "{latency} late");
        }
    }

    #[test]
    fn no_built_in_device_is_too_late_or_changes_how_late_it_is() {
        let drums = one_drum::IDS.iter().map(|(_, id)| *id);
        let mut devices: Vec<_> = [synth::ID, drum_kit::ID, echo::ID, filter::ID, utility::ID]
            .into_iter()
            .chain(drums)
            .map(|id| fq_devices::create(id).unwrap())
            .collect();
        devices.push(Box::new(click::Click::new()));
        devices.push(Box::new(sampler::Sampler::new()));
        devices.push(Box::new(silent::Silent::new()));
        for mut device in devices {
            let id = device.descriptor().id.clone();
            device.prepare(&ProcessConfig {
                sample_rate: RATE.into(),
                max_frames: 256,
            });
            let before = device.latency_samples();
            assert!(before <= Align::MOST_WAIT, "{id}: {before}");
            let events = [TimedEvent {
                frame: 0,
                event: DeviceEvent::NoteOn {
                    key: NoteKey(1),
                    pitch: 60,
                    velocity: 100,
                },
            }];
            let (left, right) = ([0.5; 256], [0.5; 256]);
            let input = [Stereo {
                left: &left,
                right: &right,
            }];
            let is_effect = device.descriptor().kind == DeviceKind::Effect;
            for i in 0..100 {
                let (mut left, mut right) = ([0.0; 256], [0.0; 256]);
                device.process(ProcessContext {
                    inputs: if is_effect { &input } else { &[] },
                    output: StereoMut {
                        left: &mut left,
                        right: &mut right,
                    },
                    events: if i == 0 && !is_effect { &events } else { &[] },
                    sent: &mut EventBuffer::new(16),
                    transport: Transport {
                        playing: true,
                        bpm: 120.0,
                        position: 0.0,
                    },
                });
                assert_eq!(device.latency_samples(), before, "{id}");
            }
        }
    }
}
