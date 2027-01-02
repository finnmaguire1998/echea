//! The sounds that the instruments and the timeline of a song play.

use std::collections::{BTreeMap, BTreeSet};

use fq_engine::sample::{LongSound, Recording, Sample, SmallSound, SoundData};
use fq_model::{Recorded, Song, Zone};

/// The sounds that are ready to play, by their name in `media/`. Copies share them.
#[derive(Clone, Default)]
pub struct Sounds {
    sounds: BTreeMap<String, SoundData>,
    /// Recordings of instruments that have many. Each loop of a file is a sound of its own.
    small: BTreeMap<String, BTreeMap<Repeat, SmallSound>>,
    /// Recordings that cannot be played. An instrument does not wait for these.
    given_up: BTreeSet<(String, Repeat)>,
    /// Those of the timeline.
    long: BTreeMap<String, LongSound>,
}

/// The loop of a recording: its first sample, and the first one after it.
type Repeat = Option<(u64, u64)>;

impl Sounds {
    pub fn insert(&mut self, file: String, data: SoundData) {
        self.sounds.insert(file, data);
    }

    pub fn get(&self, file: &str) -> Option<&SoundData> {
        self.sounds.get(file)
    }

    /// Adds a recording with this loop.
    pub fn insert_recording(&mut self, file: String, repeat: Repeat, sound: SmallSound) {
        self.given_up.remove(&(file.clone(), repeat));
        self.small.entry(file).or_default().insert(repeat, sound);
    }

    pub fn recording(&self, file: &str, repeat: Repeat) -> Option<&SmallSound> {
        self.small.get(file)?.get(&repeat)
    }

    /// Adds a sound of the timeline.
    pub fn insert_long(&mut self, file: String, sound: LongSound) {
        self.long.insert(file, sound);
    }

    pub fn long(&self, file: &str) -> Option<&LongSound> {
        self.long.get(file)
    }

    pub fn remove_long(&mut self, file: &str) {
        self.long.remove(file);
    }

    /// Whether a recording that is ready has two sides. `None` if it is not ready.
    pub fn is_recording_stereo(&self, file: &str) -> Option<bool> {
        let sound = self.small.get(file)?.values().next()?;
        let whole = sound.levels().first();
        Some(whole.is_some_and(|level| level.right.is_some()))
    }

    pub fn remove(&mut self, file: &str) {
        self.sounds.remove(file);
    }

    pub fn remove_recording(&mut self, file: &str, repeat: Repeat) {
        if let Some(loops) = self.small.get_mut(file) {
            loops.remove(&repeat);
            if loops.is_empty() {
                self.small.remove(file);
            }
        }
    }

    /// This recording is missing or damaged, so the instruments that have it play without it.
    pub fn give_up(&mut self, file: String, repeat: Repeat) {
        self.given_up.insert((file, repeat));
    }

    /// Forgets every sound that the song does not use.
    pub fn keep_only(&mut self, song: &Song) {
        let used: BTreeSet<_> = song.zone_files().map(|sound| &sound.file).collect();
        self.sounds.retain(|file, _| used.contains(file));
        let recordings = song.recordings();
        let used: BTreeSet<_> = recordings.map(|r| (&r.sound.file, r.repeat)).collect();
        self.small.retain(|file, loops| {
            loops.retain(|repeat, _| used.contains(&(file, *repeat)));
            !loops.is_empty()
        });
        let used: BTreeSet<_> = song.timeline_files().map(|sound| &sound.file).collect();
        self.long.retain(|file, _| used.contains(file));
    }
}

/// What the engine plays for an instrument made of many recordings. There is nothing until each
/// of them is ready, or known to be missing: notes would jump to other recordings as they come.
pub(crate) fn recordings(recorded: Option<&Recorded>, sounds: &Sounds) -> Vec<Recording> {
    let all = recorded.map_or(&[][..], |recorded| &recorded.recordings);
    let mut ready = Vec::with_capacity(all.len());
    for one in all {
        match sounds.recording(&one.sound.file, one.repeat) {
            Some(sound) => ready.push(Recording {
                sound: sound.clone(),
                key: one.key,
                keys: one.keys,
                soft: one.soft,
                cents: one.cents,
                gain: 10_f32.powf(one.gain_db / 20.0),
                plays_on: one.plays_on,
            }),
            None if sounds
                .given_up
                .contains(&(one.sound.file.clone(), one.repeat)) => {}
            None => return Vec::new(),
        }
    }
    ready
}

/// What the engine plays for a zone, once its sound is ready.
pub(crate) fn sample(zone: Option<&Zone>, sounds: &Sounds) -> Option<Sample> {
    let zone = zone?;
    // The instrument limits these to the sound that there is.
    let place = |place: u64| usize::try_from(place).unwrap_or(usize::MAX);
    Some(Sample {
        data: sounds.get(&zone.sound.file)?.clone(),
        start: place(zone.start),
        end: place(zone.end),
        loop_start: place(zone.loop_start),
        loop_end: place(zone.loop_end),
    })
}

/// Whether two samples sound the same.
pub(crate) fn is_same(a: Option<&Sample>, b: Option<&Sample>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            let places = |s: &Sample| (s.start, s.end, s.loop_start, s.loop_end);
            a.data.is_same(&b.data) && places(a) == places(b)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use fq_devices::recorded;
    use fq_devices::sampler::{self, Sampler};
    use fq_engine::device::Device;
    use fq_engine::nodes::Synth;
    use fq_engine::sample::Recordings;
    use fq_model::{
        ClipTimes, Command, DeviceId, History, LoopRange, Note, SoundFile, Track, TrackId,
    };
    use fq_time::{TICKS_PER_SIXTEENTH as STEP, bar_start};

    use super::*;
    use crate::{Playback, playback, render_offline};

    const RATE: u32 = 48_000;
    /// A sixteenth at 120 beats per minute.
    const STEP_FRAMES: usize = 6_000;

    /// A sampler for a track that has one, and a plain synth for the others.
    fn instrument(_: TrackId, track: &Track) -> Box<dyn Device> {
        if track.kind() == sampler::ID {
            Box::new(Sampler::new())
        } else {
            Box::new(Synth::new(RATE.into()).0)
        }
    }

    fn data(level: f32) -> SoundData {
        // Not quite a straight line, so that places can be told apart.
        let sound = (0..96_000).map(|i| level * (1.0 + (i as f32 * 0.01).sin() / 4.0));
        sampler::prepare(RATE, sound.collect(), None).unwrap()
    }

    fn zone(file: &str) -> Zone {
        Zone::whole(SoundFile {
            file: file.into(),
            name: "Kick.wav".into(),
            sample_rate: RATE,
            frames: 96_000,
        })
    }

    const UP: &str = "0000000000000001.wav";
    const DOWN: &str = "0000000000000002.wav";

    /// One is above zero all the time, and the other below.
    fn sounds() -> Sounds {
        let mut sounds = Sounds::default();
        sounds.insert(UP.into(), data(0.2));
        sounds.insert(DOWN.into(), data(-0.2));
        sounds
    }

    const SAMPLER: DeviceId = DeviceId::new(0);

    fn set(zone: Option<Zone>) -> Command {
        Command::SetZone(SAMPLER, zone.map(Box::new))
    }

    /// A sampler that plays a short note at each of these steps.
    fn song(steps: &[i64]) -> Song {
        let plain = Song::default();
        let (id, track) = plain.tracks().next().unwrap();
        let clip = track.clips().next().unwrap().0;
        let track = track.clone().with_kind(sampler::ID);
        let mut song = Song::with_track(id, track).unwrap();
        for step in steps {
            let note = Note {
                pitch: 60,
                start: step * STEP,
                length: STEP / 2,
                velocity: 100,
            };
            song.apply(Command::AddNote(clip, song.new_note_id(), note))
                .unwrap();
        }
        song
    }

    fn every_step() -> Song {
        song(&(0..32).collect::<Vec<_>>())
    }

    fn update(playback: &mut Playback, song: &Song, sounds: &Sounds) {
        while !playback.band.update(song, sounds).unwrap() {
            playback.engine.render(&mut [0.0], &mut [0.0]);
        }
    }

    fn start(song: &Song, sounds: &Sounds) -> Playback {
        let mut playback = playback(RATE, 256, instrument);
        playback.band.play_from(0);
        update(&mut playback, song, sounds);
        playback
    }

    fn render(playback: &mut Playback, frames: usize) -> Vec<f32> {
        let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
        for (left, right) in left.chunks_mut(256).zip(right.chunks_mut(256)) {
            playback.engine.render(left, right);
        }
        assert_eq!(playback.band.fault(), None);
        left
    }

    /// The lowest and highest sample over a few notes, once the change before has settled.
    fn range(playback: &mut Playback) -> (f32, f32) {
        render(playback, 2 * STEP_FRAMES);
        let heard = render(playback, 2 * STEP_FRAMES);
        let all = |pick: fn(f32, f32) -> f32| heard.iter().copied().fold(0.0, pick);
        (all(f32::min), all(f32::max))
    }

    #[test]
    fn a_song_plays_its_sound_as_the_sampler_alone_does() {
        let mut song = every_step();
        let mut part = zone(UP);
        (part.start, part.end) = (500, 5_000);
        song.apply(set(Some(part.clone()))).unwrap();
        let heard = |song: &Song, sounds: &Sounds, block| {
            render_offline(song, sounds, 0, instrument, RATE, block, 60_000).unwrap()
        };
        let with_song = heard(&song, &sounds(), 256);
        assert!(with_song.0.iter().any(|sample| *sample > 0.05));

        // This sampler has the sound from the start, and the song knows nothing of it.
        let alone = move |_, _: &Track| {
            let mut sampler = Sampler::new();
            sampler.set_sample(sample(Some(&part), &sounds()));
            Box::new(sampler) as Box<dyn Device>
        };
        let none = Sounds::default();
        let alone = render_offline(&every_step(), &none, 0, alone, RATE, 256, 60_000).unwrap();
        assert!(with_song == alone);
        for block in [1, 64, 1_000] {
            assert!(heard(&song, &sounds(), block) == with_song, "{block}");
        }
        assert!(heard(&song, &none, 256).0.iter().all(|s| *s == 0.0));
    }

    #[test]
    fn a_clip_plays_its_sound_wherever_it_is() {
        let early = {
            let mut song = song(&[0, 3, 4]);
            song.apply(set(Some(zone(UP)))).unwrap();
            let on = false;
            let range = song.loop_range();
            song.apply(Command::SetLoop(LoopRange { on, ..range }))
                .unwrap();
            song
        };
        let bars = 2 * 16 * STEP_FRAMES;
        // It plays its two bars twice, from the third bar on.
        let mut late = early.clone();
        let (track, clips) = late.tracks().next().unwrap();
        let clip = clips.clips().next().unwrap().0;
        let mut times = ClipTimes::new(bar_start(2), bar_start(4));
        times.loop_length = bar_start(2);
        late.apply(Command::ChangeClip(clip, track, times)).unwrap();
        let heard = |song: &Song, from| {
            let sound = render_offline(song, &sounds(), from, instrument, RATE, 256, 3 * bars);
            sound.unwrap().0
        };
        let (once, all) = (heard(&early, 0), heard(&late, 0));
        assert!(once.iter().any(|sample| *sample > 0.05));
        assert!(all[..bars].iter().all(|sample| *sample == 0.0));
        assert!(all[bars..2 * bars] == once[..bars]);
        assert!(all[2 * bars..] == once[..bars]);
        assert!(heard(&late, bar_start(2))[..2 * bars] == all[bars..]);
    }

    #[test]
    fn a_sound_can_change_while_it_plays() {
        let sounds = sounds();
        let mut history = History::new(every_step());
        history.apply(set(Some(zone(UP)))).unwrap();
        history.end_step();
        let mut playback = start(history.song(), &sounds);
        let up = |(low, high): (f32, f32)| low == 0.0 && high > 0.05;
        let down = |(low, high): (f32, f32)| low < -0.05 && high == 0.0;
        assert!(up(range(&mut playback)));

        history.apply(set(Some(zone(DOWN)))).unwrap();
        history.end_step();
        update(&mut playback, history.song(), &sounds);
        assert!(down(range(&mut playback)));

        // So short that most of each step is silent.
        let mut short = zone(DOWN);
        short.end = 1_000;
        history.apply(set(Some(short))).unwrap();
        history.end_step();
        let quiet = |playback: &mut Playback| {
            let heard = render(playback, 2 * STEP_FRAMES);
            heard.iter().filter(|sample| **sample == 0.0).count()
        };
        assert!(quiet(&mut playback) < STEP_FRAMES);
        update(&mut playback, history.song(), &sounds);
        assert!(down(range(&mut playback)));
        assert!(quiet(&mut playback) > STEP_FRAMES);

        history.apply(set(None)).unwrap();
        update(&mut playback, history.song(), &sounds);
        assert_eq!(range(&mut playback), (0.0, 0.0));

        for expected in [true, true, false] {
            assert!(history.undo());
            update(&mut playback, history.song(), &sounds);
            let heard = range(&mut playback);
            assert!(if expected { down(heard) } else { up(heard) }, "{heard:?}");
        }
        assert!(history.undo());
        update(&mut playback, history.song(), &sounds);
        assert_eq!(range(&mut playback), (0.0, 0.0));
    }

    #[test]
    fn a_sound_that_is_ready_late_starts_with_the_next_note() {
        let mut song = song(&[0, 4]);
        // The first note is still down when the sound arrives.
        let (id, mut first) = song.notes().next().unwrap();
        first.length = 3 * STEP;
        song.apply(Command::ChangeNote(id, first)).unwrap();
        song.apply(set(Some(zone(UP)))).unwrap();
        let mut late = Sounds::default();
        let mut playback = start(&song, &late);
        assert!(render(&mut playback, STEP_FRAMES).iter().all(|s| *s == 0.0));
        late.insert(UP.into(), data(0.2));
        update(&mut playback, &song, &late);
        let rest = render(&mut playback, 5 * STEP_FRAMES);
        let begins = rest.iter().position(|sample| *sample != 0.0).unwrap();
        assert!(begins.abs_diff(3 * STEP_FRAMES) < 256, "{begins}");
    }

    #[test]
    fn a_track_without_its_sound_leaves_the_others_alone() {
        let mut song = every_step();
        let (id, clip) = (song.new_track_id(), song.new_clip_id());
        let plain = Song::default();
        let old = plain.tracks().next().unwrap().1.clips().next().unwrap().1;
        let track = Track::new(song.new_track_info(), song.new_device_id());
        let track = Box::new(track.with_clip(clip, old.clone()));
        song.apply(Command::AddTrack(id, 1, track)).unwrap();
        let note = Note {
            pitch: 60,
            start: 0,
            length: STEP,
            velocity: 100,
        };
        song.apply(Command::AddNote(clip, song.new_note_id(), note))
            .unwrap();
        let heard = |song: &Song| {
            let none = Sounds::default();
            render_offline(song, &none, 0, instrument, RATE, 256, 20_000).unwrap()
        };
        let before = heard(&song);
        assert!(before.0.iter().any(|sample| *sample != 0.0));
        song.apply(set(Some(zone(UP)))).unwrap();
        assert!(heard(&song) == before);
    }

    #[test]
    fn more_changes_than_the_player_takes_at_once_end_with_the_last() {
        let sounds = sounds();
        let mut song = every_step();
        let mut playback = start(&song, &sounds);
        let mut was_full = false;
        for number in 0..200 {
            let mut zone = zone(if number == 199 { UP } else { DOWN });
            zone.start = number;
            song.apply(set(Some(zone))).unwrap();
            was_full |= !playback.band.update(&song, &sounds).unwrap();
        }
        assert!(was_full);
        update(&mut playback, &song, &sounds);
        let (low, high) = range(&mut playback);
        assert!(low == 0.0 && high > 0.05, "{low} {high}");
    }

    fn piano(files: &[(&str, u8, f32)]) -> Recorded {
        let recordings = files
            .iter()
            .map(|(file, key, gain_db)| fq_model::Recording {
                sound: zone(file).sound,
                key: *key,
                keys: (0, 127),
                soft: false,
                cents: 0.0,
                gain_db: *gain_db,
                repeat: None,
                plays_on: false,
            });
        Recorded {
            name: "Piano".into(),
            recordings: recordings.collect(),
        }
    }

    /// A track whose notes, all at key 60, are played by these recordings.
    fn recorded_song(piano: Recorded) -> Song {
        let song = every_step();
        let (id, track) = song.tracks().next().unwrap();
        let track = track.clone().with_kind(Track::RECORDED);
        Song::with_track(id, track.with_recorded(Some(Arc::new(piano)))).unwrap()
    }

    fn recorded_instrument(_: TrackId, track: &Track) -> Box<dyn Device> {
        assert_eq!(track.kind(), recorded::ID);
        Box::new(recorded::Recorded::new())
    }

    fn small(level: f32) -> SmallSound {
        recorded::prepare(RATE, vec![level; 96_000], None, None).unwrap()
    }

    #[test]
    fn a_recorded_instrument_waits_for_all_of_its_files() {
        let song = recorded_song(piano(&[(UP, 62, 0.0), (DOWN, 40, -6.0)]));
        let mut playback = playback(RATE, 256, recorded_instrument);
        playback.band.play_from(0);
        let mut sounds = Sounds::default();
        // The one that it would play is not ready.
        sounds.insert_recording(DOWN.into(), None, small(-0.2));
        update(&mut playback, &song, &sounds);
        assert_eq!(range(&mut playback), (0.0, 0.0));
        // Another loop of that file does not count.
        sounds.insert_recording(UP.into(), Some((0, 64)), small(0.1));
        update(&mut playback, &song, &sounds);
        assert_eq!(range(&mut playback), (0.0, 0.0));
        let missing = sounds.clone();
        sounds.insert_recording(UP.into(), None, small(0.2));
        update(&mut playback, &song, &sounds);
        let (low, high) = range(&mut playback);
        assert!(low == 0.0 && high > 0.05, "{low} {high}");

        // If a file is missing, the nearest of the others plays.
        sounds = missing;
        sounds.give_up(UP.into(), None);
        update(&mut playback, &song, &sounds);
        let (low, high) = range(&mut playback);
        assert!(low < -0.05 && high == 0.0, "{low} {high}");
        sounds = Sounds::default();
        sounds.give_up(UP.into(), None);
        sounds.give_up(DOWN.into(), None);
        update(&mut playback, &song, &sounds);
        assert_eq!(range(&mut playback), (0.0, 0.0));
    }

    #[test]
    fn an_edit_sends_the_recordings_only_once() {
        let song = recorded_song(piano(&[(UP, 62, 0.0)]));
        let mut sounds = Sounds::default();
        sounds.insert_recording(UP.into(), None, small(0.2));
        let recorded = song.tracks().next().unwrap().1.recorded().unwrap().clone();
        let sent = Recordings::new(recordings(Some(&recorded), &sounds));
        assert!(sent.are(&recordings(Some(&recorded), &sounds)));
        sounds.insert_recording(UP.into(), None, small(0.2));
        assert!(!sent.are(&recordings(Some(&recorded), &sounds)));
    }

    #[test]
    fn only_the_recordings_of_the_song_are_kept() {
        let song = recorded_song(piano(&[(UP, 62, 0.0)]));
        let mut sounds = Sounds::default();
        sounds.insert_recording(UP.into(), None, small(0.2));
        sounds.insert_recording(UP.into(), Some((0, 64)), small(0.2));
        sounds.insert_recording(DOWN.into(), None, small(0.2));
        sounds.insert(UP.into(), data(0.2));
        sounds.keep_only(&song);
        assert!(sounds.recording(UP, None).is_some());
        assert!(sounds.recording(UP, Some((0, 64))).is_none());
        assert!(sounds.recording(DOWN, None).is_none() && sounds.get(UP).is_none());
    }

    #[test]
    fn only_the_sounds_of_the_song_are_kept() {
        let mut sounds = sounds();
        let mut song = every_step();
        song.apply(set(Some(zone(UP)))).unwrap();
        sounds.keep_only(&song);
        assert!(sounds.get(UP).is_some() && sounds.get(DOWN).is_none());
        sounds.keep_only(&Song::default());
        assert!(sounds.get(UP).is_none());
    }
}
