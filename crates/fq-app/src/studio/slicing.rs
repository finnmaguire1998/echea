//! Slicing a loop onto pads: the window where the cuts are chosen, and making the rack.

use std::ops::Range;

use fq_devices::sampler;
use fq_dsp::hits::Listened;
use fq_model::{ClipId, ControlId, TrackId, Zone};

use super::*;
use crate::{
    slice_window::{Asked, COLUMNS, View},
    slicing::{Levels, Loop, MOST, Marks, Method, rack},
};

const TOO_LONG: &str = "This sound is too long for a pad. A pad plays up to 5 minutes.";
const NOT_READ: &str = "The sound is still being read. Try again in a moment.";
const TOO_MANY: &str = "More than 64 pieces. Cut less often, or lower the sensitivity.";
const NO_CUTS: &str = "There is nowhere to cut yet. Click the picture to add a cut.";
/// Where the loop is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum From {
    Clip(ClipId),
    Sampler(TrackId),
}

/// The window is open.
pub struct Slicing {
    from: From,
    source: Loop,
    /// Where the notes are to start.
    at: i64,
    /// The loop's sound, both sides together.
    sound: Vec<f32>,
    method: Method,
    sensitivity: f32,
    /// What listening for hits found, once they have been asked for.
    listened: Option<Listened>,
    play_on: bool,
    /// The cuts that the method gives, before what was done by hand.
    worked_out: Vec<u64>,
    marks: Marks,
    chosen: Option<usize>,
    shape: Vec<[f32; 2]>,
}

impl Slicing {
    pub(super) fn cuts(&self) -> Vec<u64> {
        self.marks.cuts(&self.source, &self.worked_out)
    }

    /// Works the cuts out again, after the method or the sensitivity changed.
    fn work_out(&mut self, bpm: f64) {
        self.worked_out = match self.method {
            Method::Hits => {
                let rate = self.source.sound.sample_rate;
                let sound = &self.sound;
                let listened = self
                    .listened
                    .get_or_insert_with(|| Listened::new(sound, rate));
                let found = listened.hits(sound, self.sensitivity);
                let start = self.source.region.start;
                found.into_iter().map(|at| start + at as u64).collect()
            }
            method => self.source.cuts(method, bpm),
        };
    }

    fn place(&self, share: f32) -> u64 {
        let frames = self.source.frames() as f64;
        self.source.region.start + (f64::from(share.clamp(0.0, 1.0)) * frames) as u64
    }

    fn share(&self, place: u64) -> f32 {
        let offset = place.saturating_sub(self.source.region.start);
        (offset as f64 / self.source.frames().max(1) as f64) as f32
    }
}

/// The lowest and highest sample of each of at most [`COLUMNS`] parts.
fn shape_of(sound: &[f32]) -> Vec<[f32; 2]> {
    let step = sound.len().div_ceil(COLUMNS).max(1);
    sound
        .chunks(step)
        .map(|part| {
            part.iter().fold([0.0_f32, 0.0], |[low, high], &sample| {
                [low.min(sample), high.max(sample)]
            })
        })
        .collect()
}

impl<O: Output> Studio<O> {
    /// The loop that the chosen clip of sound plays.
    fn clip_loop(&self, id: ClipId) -> Option<(Loop, i64)> {
        let song = self.song();
        let clip = song.sound_clip(id)?;
        let track = song.track(song.track_of(id)?)?;
        let (_, _, place) = track
            .sound_places(song.tempo())
            .find(|(other, ..)| *other == id)?;
        let rate = f64::from(clip.sound.sample_rate);
        let shown = (place.end - place.start) as f64 * song.tempo().samples_per_tick(rate);
        let length = clip.times.length.min(shown.round() as u64);
        let region = within(clip.times.from..clip.times.from + length, clip.sound.frames)?;
        let sound = clip.sound.clone();
        Some((Loop { sound, region }, place.start))
    }

    /// The loop that a sampler track plays, if it has a sound.
    pub(super) fn sampler_loop(&self, id: TrackId) -> Option<Loop> {
        let track = self.song().track(id)?;
        if track.kind() != sampler::ID {
            return None;
        }
        let Zone {
            sound, start, end, ..
        } = track.zone()?.clone();
        let region = within(start..end, sound.frames)?;
        Some(Loop { sound, region })
    }

    /// What "Slice to pads" would slice: the chosen clip of sound, or the sound of the
    /// chosen sampler track.
    pub(super) fn loop_to_slice(&self) -> Option<From> {
        let clip = self.tracks.clip.filter(|id| self.clip_loop(*id).is_some());
        if let Some(clip) = clip {
            return Some(From::Clip(clip));
        }
        let track = self.tracks.chosen;
        self.sampler_loop(track).map(|_| From::Sampler(track))
    }

    pub(super) fn open_slicing(&mut self, text: &mut TextSystem) {
        match self.loop_to_slice() {
            Some(From::Clip(clip)) => self.open_slicing_of_clip(clip, text),
            Some(From::Sampler(track)) => self.open_slicing_of_track(track, text),
            None => {}
        }
    }

    pub(super) fn open_slicing_of_clip(&mut self, id: ClipId, text: &mut TextSystem) {
        if let Some((source, at)) = self.clip_loop(id) {
            self.open_slice_window(From::Clip(id), source, at, text);
        }
    }

    pub(super) fn open_slicing_of_track(&mut self, id: TrackId, text: &mut TextSystem) {
        let Some(source) = self.sampler_loop(id) else {
            return;
        };
        let song = self.song();
        // Where the track's first clip is, so that the pieces play when the loop did.
        let first = song.track(id).and_then(|track| track.clips().next());
        let at = first.map_or_else(
            || fq_time::bar_start(fq_time::bar_at(self.tracks.list.timeline().cursor())),
            |(_, clip)| clip.times().start,
        );
        self.open_slice_window(From::Sampler(id), source, at, text);
    }

    /// The samples of the loop, both sides together, once they have been read.
    fn sound_of(&self, from: From, source: &Loop) -> Option<Vec<f32>> {
        let Range { start, end } = source.region.clone();
        let (start, length) = (usize::try_from(start).ok()?, (end - start) as usize);
        let file = &source.sound.file;
        let sounds = self.loader.sounds();
        let mut left = vec![0.0; length];
        let mut right = vec![0.0; length];
        match from {
            From::Clip(_) => {
                let sound = sounds.long(file)?;
                let level = sound.levels().first()?;
                level.left.read(start as i64, &mut left);
                let other = level.right.as_ref().unwrap_or(&level.left);
                other.read(start as i64, &mut right);
            }
            From::Sampler(_) => {
                let level = sounds.get(file)?.levels().first()?;
                let other = level.right.as_ref().unwrap_or(&level.left);
                for (to, side) in [(&mut left, &level.left), (&mut right, other)] {
                    let from = side.get(start..).unwrap_or_default();
                    to.iter_mut().zip(from).for_each(|(to, from)| *to = *from);
                }
            }
        }
        Some(
            left.iter()
                .zip(&right)
                .map(|(left, right)| (left + right) / 2.0)
                .collect(),
        )
    }

    fn open_slice_window(&mut self, from: From, source: Loop, at: i64, text: &mut TextSystem) {
        self.cancel_drag(text);
        self.finish_renaming(true);
        self.finish_typing_length(true);
        self.bring_main();
        if source.sound.frames > fq_media::MOST_FRAMES as u64 {
            self.note_message = Some(TOO_LONG.into());
            return;
        }
        let Some(sound) = self.sound_of(from, &source) else {
            self.note_message = Some(NOT_READ.into());
            return;
        };
        let mut slicing = Slicing {
            shape: shape_of(&sound),
            from,
            source,
            at,
            sound,
            method: Method::Hits,
            sensitivity: 0.5,
            listened: None,
            play_on: false,
            worked_out: Vec::new(),
            marks: Marks::default(),
            chosen: None,
        };
        slicing.work_out(self.song().tempo().bpm());
        self.slicing = Some(slicing);
        self.shell().set_slice_open(true);
        self.show_slicing();
        self.tracks.to_focus = Some(self.slice_window.first());
        let Rect { w, h, .. } = self.tree.rect(self.tree.root());
        self.layout(Size::new(w, h), text);
    }

    fn show_slicing(&mut self) {
        let Some(slicing) = &self.slicing else { return };
        let cuts = slicing.cuts();
        let refusal = if cuts.len() >= MOST {
            Some(TOO_MANY.to_owned())
        } else {
            cuts.is_empty().then(|| NO_CUTS.to_owned())
        };
        let view = View {
            name: slicing.source.sound.name.clone(),
            method: Some(slicing.method),
            play_on: slicing.play_on,
            sensitivity: slicing.sensitivity,
            chosen: slicing.chosen.filter(|&i| i < cuts.len()),
            cuts: cuts.iter().map(|&cut| slicing.share(cut)).collect(),
            shape: slicing.shape.clone(),
            refusal,
        };
        self.slice_window.show(&mut self.tree, view);
    }

    pub(super) fn close_slicing(&mut self) {
        self.slicing = None;
        self.shell().set_slice_open(false);
    }

    /// Whether a window covers everything, so that shortcuts and menus wait.
    pub(super) fn is_covered(&mut self) -> bool {
        let shell = self.shell();
        shell.is_feedback_open() || shell.is_check_open() || shell.is_slice_open()
    }

    pub(super) fn follow_slice_window(&mut self, asked: Asked, text: &mut TextSystem) {
        let bpm = self.song().tempo().bpm();
        let Some(slicing) = &mut self.slicing else {
            return;
        };
        match asked {
            Asked::Close => return self.close_slicing(),
            Asked::Slice => return self.slice(text),
            Asked::Method(method) => {
                slicing.method = method;
                slicing.marks.forget_removed();
                slicing.chosen = None;
                slicing.work_out(bpm);
            }
            Asked::Sensitivity(sensitivity) => {
                slicing.sensitivity = sensitivity;
                slicing.chosen = None;
                slicing.work_out(bpm);
            }
            Asked::PlayOn(play_on) => slicing.play_on = play_on,
            Asked::Add(share) => {
                let at = slicing.place(share);
                let before = slicing.cuts();
                slicing.marks.add(&slicing.source, at);
                let after = slicing.cuts();
                slicing.chosen = after.iter().position(|cut| !before.contains(cut));
            }
            Asked::Move(i, share) => {
                let cuts = slicing.cuts();
                let Some(&cut) = cuts.get(i) else { return };
                let to = slicing.place(share);
                // Not onto or past its neighbours, which would swallow it.
                let before = i
                    .checked_sub(1)
                    .map_or(slicing.source.region.start, |i| cuts[i]);
                let after = cuts
                    .get(i + 1)
                    .copied()
                    .unwrap_or(slicing.source.region.end);
                let room = slicing.source.sound.sample_rate as u64 / 40;
                if to >= before + room && to + room <= after {
                    slicing.marks.shift(&slicing.source, cut, to);
                    slicing.chosen = Some(i);
                }
            }
            Asked::Remove(i) => {
                if let Some(&cut) = slicing.cuts().get(i) {
                    slicing.marks.remove(cut);
                    slicing.chosen = i.checked_sub(1);
                }
            }
            Asked::Choose(i) => slicing.chosen = Some(i),
        }
        self.show_slicing();
    }

    /// Makes the rack, as one undo step. The track that had the loop is muted, so that it is
    /// not heard twice, if it has nothing else on it.
    fn slice(&mut self, text: &mut TextSystem) {
        let Some(slicing) = &self.slicing else { return };
        let cuts = slicing.cuts();
        if cuts.is_empty() || cuts.len() >= MOST {
            return;
        }
        let (from, source) = (slicing.from, slicing.source.clone());
        let (at, play_on) = (slicing.at, slicing.play_on);
        self.close_slicing();
        let song = self.song();
        let old = match from {
            From::Clip(clip) => song.track_of(clip),
            From::Sampler(track) => Some(track),
        };
        let Some((old, track)) = old.and_then(|id| Some((id, song.track(id)?))) else {
            return;
        };
        let info = track.info().clone();
        let control = |id: u32| match from {
            From::Sampler(_) => track.instrument().1.control(ControlId(id)).unwrap_or(0.0),
            From::Clip(_) => 0.0,
        };
        let levels = Levels {
            volume_db: info.volume_db,
            pan: info.pan,
            sampler_db: control(1),
            tune: control(2),
            fade_in: control(3),
            fade_out: control(4),
            fine_tune: control(5),
            effects: (track.effects())
                .map(|(_, effect)| effect.clone())
                .collect(),
        };
        let (mut edits, new, clip) = match rack(song, (&source, &cuts, play_on), at, &levels) {
            Ok(made) => made,
            Err(error) => {
                self.note_message = Some(dropping::refusal_of(error));
                return;
            }
        };
        // Muting would silence whatever else is on the track, so that is left to the person.
        let length = edits.iter().find_map(|edit| match edit {
            Command::AddTrack(_, _, track) => {
                track.clips().next().map(|(_, clip)| clip.times().length)
            }
            _ => None,
        });
        let alone = match from {
            From::Clip(_) => track.sound_clips().count() == 1,
            // Clips without notes play nothing.
            From::Sampler(_) => {
                let mut played = track
                    .clips()
                    .filter(|(_, clip)| clip.notes().next().is_some());
                let first = played.next();
                played.next().is_none()
                    && first.is_none_or(|(_, clip)| {
                        let within = |(_, note): (_, fq_model::Note)| Some(note.start) < length;
                        clip.times().start == at && clip.notes().all(within)
                    })
            }
        };
        let muted = alone && !info.muted;
        let still_plays = !alone && !info.muted;
        let name = info.name.clone();
        if muted {
            let mut quiet = info;
            quiet.muted = true;
            edits.push(Command::ChangeTrack(old, quiet));
        }
        self.keep_reshape();
        self.keep_typed_names();
        if !self.one_step(edits) {
            return;
        }
        self.set_chosen(new);
        self.tracks.clip = Some(clip);
        self.tracks.reveal = true;
        self.show_song();
        self.note_message = if muted {
            Some(format!("“{name}” is muted, so that you hear the pads."))
        } else {
            still_plays
                .then(|| format!("“{name}” still plays the loop. Mute it to hear the pads alone."))
        };
        let Rect { w, h, .. } = self.tree.rect(self.tree.root());
        self.layout(Size::new(w, h), text);
    }

    #[cfg(test)]
    pub(super) fn slice_window(&self) -> SliceWindow {
        self.slice_window
    }
}

/// The part of these samples that the file has, unless there is too little to cut.
fn within(region: Range<u64>, frames: u64) -> Option<Range<u64>> {
    let region = region.start.min(frames)..region.end.min(frames);
    (region.end.saturating_sub(region.start) >= 2 * Zone::SHORTEST).then_some(region)
}
