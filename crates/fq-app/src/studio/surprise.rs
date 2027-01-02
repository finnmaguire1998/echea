//! "Surprise me": trying versions of the sound that shows, as one step to undo.

use std::collections::BTreeSet;

use fq_devices::{drum_kit, one_drum};
use fq_engine::device::{DeviceDescriptor, ParameterDescriptor};
use fq_model::{
    Clip, ClipId, ClipTimes, Command, ControlId, DeviceId, Note, NoteId, Recorded, Song, Sound,
    StepId, Track, Zone,
};
use fq_time::{TICKS_PER_SIXTEENTH, bar_start};

use super::*;
use crate::{
    sound::known_instrument,
    surprise_window::{Asked, NONE_LEFT, Shown},
    vary::{self, Loudness},
};

const RATE: u32 = 48_000;
/// The loudest part of this long is how loud a sound is.
const WINDOW: usize = RATE as usize / 10;

pub(super) struct Surprise {
    device: DeviceId,
    kind: String,
    from: Sound,
    zone: Option<Zone>,
    recorded: Option<std::sync::Arc<Recorded>>,
    /// The note that a drum pad plays.
    pitch: Option<u8>,
    descriptor: std::sync::Arc<DeviceDescriptor>,
    groups: Vec<String>,
    versions: Vec<Sound>,
    at: usize,
    blend: f32,
    set: u32,
    step: Option<StepId>,
}

/// What is kept between openings.
pub(super) struct Wishes {
    pub locked: BTreeSet<String>,
    pub amount: f32,
}

impl Default for Wishes {
    fn default() -> Self {
        Self {
            locked: BTreeSet::new(),
            amount: 0.35,
        }
    }
}

/// A short phrase for one instrument alone, without effects.
fn phrase(surprise: &Surprise, sound: &Sound) -> Song {
    let mut song = Song::default();
    let notes: Vec<(u8, i64, i64)> = match (surprise.pitch, surprise.kind.as_str()) {
        (Some(pitch), _) => vec![(pitch, 0, 2), (pitch, 4, 2)],
        (None, drum_kit::ID) => {
            let places = drum_kit::PLACES.iter().take(3).zip(0..);
            places.map(|(drum, at)| (drum.pitch, at * 2, 2)).collect()
        }
        _ => vec![(48, 0, 2), (60, 2, 2), (55, 4, 4), (64, 4, 4), (67, 4, 4)],
    };
    let first = song.new_note_id().number();
    let notes = notes
        .into_iter()
        .zip(first..)
        .map(|((pitch, start, length), id)| {
            let note = Note {
                pitch,
                start: start * TICKS_PER_SIXTEENTH,
                length: length * TICKS_PER_SIXTEENTH,
                velocity: 100,
            };
            (NoteId::new(id), note)
        });
    let clip = Clip::new(ClipTimes::new(0, bar_start(1))).with_notes(notes);
    let track = Track::new(song.new_track_info(), song.new_device_id())
        .with_kind(surprise.kind.as_str())
        .with_sound(sound.clone())
        .with_zone(surprise.zone.clone())
        .with_recorded(surprise.recorded.clone())
        .with_clip(ClipId::new(song.new_clip_id().number()), clip);
    let old = song.tracks().next().map(|(id, _)| id);
    let add = Command::AddTrack(song.new_track_id(), 1, Box::new(track));
    for command in [Some(add), old.map(Command::RemoveTrack)]
        .into_iter()
        .flatten()
    {
        let applied = song.apply(command);
        debug_assert!(applied.is_ok(), "{applied:?}");
    }
    song
}

fn loudness(sides: &[Vec<f32>; 2]) -> Loudness {
    let [left, right] = sides;
    let peak = left
        .iter()
        .chain(right)
        .fold(0.0_f32, |peak, s| peak.max(s.abs()));
    let windows = left.chunks(WINDOW).zip(right.chunks(WINDOW));
    let power = windows.map(|(left, right)| {
        let sum: f32 = left.iter().chain(right).map(|s| s * s).sum();
        sum / (2 * WINDOW) as f32
    });
    let most = power.fold(0.0_f32, f32::max);
    Loudness {
        level: 10.0 * most.max(1e-12).log10(),
        peak,
    }
}

impl<O: Output> Studio<O> {
    pub(super) fn measure(&self, surprise: &Surprise, sound: &Sound) -> Loudness {
        let song = phrase(surprise, sound);
        let rendered = fq_compiler::render_to_end(
            &song,
            self.loader.sounds(),
            crate::sound::instrument,
            RATE,
            &mut |_| true,
        );
        match rendered {
            Ok(Some((left, right))) => loudness(&[left, right]),
            // It cannot be offered if it cannot be heard.
            _ => Loudness {
                level: -120.0,
                peak: 0.0,
            },
        }
    }

    /// The instrument that the Sound tab shows: a pad's, or the track's.
    pub(super) fn shown_instrument(&self) -> Option<Surprise> {
        let track = self.song().track(self.tracks.chosen)?;
        if track.is_sound() {
            return None;
        }
        let pad = self.sound_panel.pad();
        let pad = pad.and_then(|id| track.pads().find(|(other, _)| *other == id));
        let (kind, instrument, zone, recorded, pitch) = match pad {
            Some((_, pad)) => (
                pad.kind().to_owned(),
                pad.instrument(),
                pad.zone().cloned(),
                None,
                Some(pad.info().note),
            ),
            None => (
                track.kind().to_owned(),
                track.instrument(),
                track.zone().cloned(),
                track.recorded().cloned(),
                one_drum::IDS
                    .iter()
                    .any(|(_, id)| *id == track.kind())
                    .then_some(36),
            ),
        };
        let (device, sound) = instrument;
        let descriptor = known_instrument(&kind)?.descriptor();
        let mut groups: Vec<String> = Vec::new();
        for parameter in &descriptor.parameters {
            if vary::can_move(parameter) && !groups.iter().any(|g| *g == parameter.group) {
                groups.push(parameter.group.to_string());
            }
        }
        (!groups.is_empty()).then(|| Surprise {
            device,
            kind,
            from: sound.clone(),
            zone,
            recorded,
            pitch,
            descriptor,
            groups,
            versions: Vec::new(),
            at: 0,
            blend: 1.0,
            set: 1,
            step: None,
        })
    }

    pub(super) fn open_surprise(&mut self, text: &mut TextSystem) {
        self.keep_tried();
        let Some(surprise) = self.shown_instrument() else {
            self.note_message = Some("There is nothing here to change.".into());
            return;
        };
        self.stop_phrase();
        self.history.end_step();
        self.surprise = Some(surprise);
        self.make_versions();
        self.shell().set_surprise_open(true);
        self.show_surprise();
        self.tracks.to_focus = Some(self.surprise_window.first());
        let Rect { w, h, .. } = self.tree.rect(self.tree.root());
        self.layout(Size::new(w, h), text);
    }

    fn make_versions(&mut self) {
        let Some(surprise) = &self.surprise else {
            return;
        };
        let mut measure = |sound: &Sound| self.measure(surprise, sound);
        // The same set of the same sound is always the same eight.
        let seed = u64::from(surprise.set);
        let versions = vary::versions(
            &surprise.descriptor.parameters,
            &surprise.from,
            &self.wishes.locked,
            self.wishes.amount,
            seed,
            &mut measure,
        );
        if let Some(surprise) = &mut self.surprise {
            surprise.versions = versions;
            surprise.at = 0;
        }
    }

    fn show_surprise(&mut self) {
        let Some(surprise) = &self.surprise else {
            return;
        };
        let groups = surprise.groups.iter();
        let groups = groups.map(|name| (name.clone(), self.wishes.locked.contains(name)));
        let shown = Shown {
            groups: groups.collect(),
            versions: surprise.versions.len(),
            at: surprise.at,
            set: surprise.set,
            note: if surprise.versions.is_empty() {
                NONE_LEFT
            } else {
                ""
            },
        };
        let blend = surprise.blend;
        self.surprise_window
            .show(&mut self.tree, shown, self.wishes.amount, blend);
    }

    /// Puts the sound that the window points at on the instrument, in the same step.
    fn hear_surprise(&mut self) {
        let Some(surprise) = &self.surprise else {
            return;
        };
        let parameters: &[ParameterDescriptor] = &surprise.descriptor.parameters;
        let from = &surprise.from;
        let target = match surprise.at.checked_sub(1) {
            Some(place) => match surprise.versions.get(place) {
                Some(version) => vary::blend(parameters, from, version, surprise.blend),
                None => return,
            },
            None => from.clone(),
        };
        let edits = parameters.iter().filter_map(|parameter| {
            let id = ControlId(parameter.id.0);
            let value = target.control(id);
            (value != from.control(id)).then_some(Command::SetControl(surprise.device, id, value))
        });
        let edits: Vec<_> = edits.collect();
        let step = surprise.step.filter(|step| self.history.is_latest(*step));
        let made = self.history.replace_step(step, &edits);
        debug_assert!(made.is_ok(), "{made:?}");
        let step = made.ok().filter(|_| !edits.is_empty());
        let pitch = surprise.pitch.unwrap_or(TRY_SOUND.0);
        if let Some(surprise) = &mut self.surprise {
            surprise.step = step;
        }
        self.show_song();
        if !self.is_playing() {
            self.sound.preview(pitch, TRY_SOUND.1, self.history.song());
        }
    }

    fn close_surprise(&mut self, keep: bool) {
        let Some(surprise) = self.surprise.take() else {
            return;
        };
        let step = surprise.step.filter(|step| self.history.is_latest(*step));
        if !keep && step.is_some() {
            let undone = self.history.replace_step(step, &[]);
            debug_assert!(undone.is_ok(), "{undone:?}");
            self.show_song();
        }
        self.history.end_step();
        self.shell().set_surprise_open(false);
    }

    pub(super) fn follow_surprise(&mut self, asked: Asked) {
        let Some(surprise) = &mut self.surprise else {
            return;
        };
        match asked {
            Asked::Amount(amount) => {
                // The versions are made again when "Eight more" is pressed.
                self.wishes.amount = amount;
                return;
            }
            Asked::Lock(place) => {
                if let Some(group) = surprise.groups.get(place)
                    && !self.wishes.locked.remove(group)
                {
                    self.wishes.locked.insert(group.clone());
                }
                // What is locked goes back to how it was, in the versions too.
                self.make_versions();
                self.hear_surprise();
            }
            Asked::More | Asked::Back => {
                let set = surprise.set;
                surprise.set = if asked == Asked::More {
                    set.saturating_add(1)
                } else {
                    set.saturating_sub(1).max(1)
                };
                self.make_versions();
                self.hear_surprise();
            }
            Asked::Hear(at) => {
                if at > surprise.versions.len() {
                    return;
                }
                surprise.at = at;
                surprise.blend = 1.0;
                self.hear_surprise();
            }
            Asked::Blend(blend) => {
                surprise.blend = blend;
                self.hear_surprise();
            }
            Asked::Keep => return self.close_surprise(true),
            Asked::Cancel => return self.close_surprise(false),
        }
        self.show_surprise();
    }
}
