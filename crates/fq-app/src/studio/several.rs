//! Choosing several tracks with Command and Shift, and changing them all at once.
//!
//! One track is always the chosen one, whose notes and sound show. The others that are
//! chosen with it are not part of the song. A change to any of them reaches them all, unless
//! Option is held.

use std::collections::{BTreeMap, BTreeSet};

use fq_model::{TrackId, TrackInfo};

use super::*;
use crate::track_list::{Choice, short_name};

/// How a press or a key adds to the chosen tracks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Extend {
    /// Command: adds the track, or takes it away.
    Toggle,
    /// Shift: every track from the chosen one to this one.
    Range,
}

impl Extend {
    pub fn held(modifiers: Modifiers) -> Option<Self> {
        if modifiers.command {
            Some(Self::Toggle)
        } else if modifiers.shift {
            Some(Self::Range)
        } else {
            None
        }
    }
}

/// The volumes, pans or times that the chosen tracks would have if there were no limits. It
/// is what keeps the difference between them after one has reached the end.
pub(super) type Unlimited = BTreeMap<TrackId, f32>;

impl<O: Output> Studio<O> {
    /// The other tracks that are chosen, with the chosen one, if there are any.
    pub(super) fn chosen_set(&self) -> BTreeSet<TrackId> {
        let song = self.song();
        let mut set: BTreeSet<_> = self.tracks.also.iter().copied().collect();
        set.retain(|id| song.track(*id).is_some());
        if !set.is_empty() {
            set.insert(self.tracks.chosen);
        }
        set
    }

    /// The tracks that a change to this one reaches, in the order of the song.
    pub(super) fn reach(&self, id: TrackId) -> Vec<TrackId> {
        let set = self.chosen_set();
        if self.option_held || !set.contains(&id) {
            return vec![id];
        }
        let tracks = self.song().tracks();
        tracks
            .map(|(other, _)| other)
            .filter(|other| set.contains(other))
            .collect()
    }

    /// Adds the track at this place to the chosen ones, or takes it away.
    pub(super) fn choose_also(&mut self, place: usize, how: Extend, text: &mut TextSystem) {
        let Some(id) = self.track_at(place) else {
            return;
        };
        self.cancel_drag(text);
        let main = self.tracks.chosen;
        match how {
            Extend::Toggle => {
                let mut set = self.chosen_set();
                set.insert(main);
                if !set.remove(&id) {
                    set.insert(id);
                } else if id == main {
                    // Another one shows now.
                    let tracks = self.song().tracks();
                    let next = tracks.map(|(other, _)| other).find(|o| set.contains(o));
                    let Some(next) = next else { return };
                    self.set_chosen(next);
                }
                set.remove(&self.tracks.chosen);
                self.tracks.also = set;
            }
            Extend::Range => {
                let from = self.chosen_place();
                let range = from.min(place)..=from.max(place);
                let tracks = self.song().tracks().enumerate();
                let also = tracks
                    .filter(|(at, (other, _))| range.contains(at) && *other != main)
                    .map(|(_, (other, _))| other)
                    .collect();
                self.tracks.also = also;
            }
        }
        self.tracks.far_end = Some(id);
        self.unlimited_volumes.clear();
        self.unlimited_pans.clear();
        self.unlimited_lates.clear();
        self.show_song();
        self.say_how_many();
    }

    /// Shift with an arrow: takes the far end of the range one track further.
    pub(super) fn step_range(&mut self, by: isize, text: &mut TextSystem) {
        let from = self.tracks.far_end.filter(|_| !self.tracks.also.is_empty());
        let place = from
            .and_then(|id| self.song().tracks().position(|(other, _)| other == id))
            .unwrap_or_else(|| self.chosen_place());
        let last = self.song().tracks().count() - 1;
        let next = place.saturating_add_signed(by).min(last);
        self.choose_also(next, Extend::Range, text);
    }

    fn say_how_many(&mut self) {
        let count = self.chosen_set().len();
        if count > 1 {
            self.note_message = Some(format!(
                "{count} tracks are chosen. A change to one reaches all; hold Option for one."
            ));
        }
    }

    /// " and 2 more tracks", if a change to this one reached others.
    pub(super) fn and_more(&self, id: TrackId) -> String {
        match self.reach(id).len() {
            0 | 1 => String::new(),
            2 => ", and 1 more track".into(),
            count => format!(", and {} more tracks", count - 1),
        }
    }

    /// Changes the settings of every one of these tracks, as one change.
    fn change_infos(&mut self, ids: &[TrackId], mut change: impl FnMut(TrackId, &mut TrackInfo)) {
        let mut changed = false;
        for &id in ids {
            let Some(track) = self.song().track(id) else {
                continue;
            };
            let mut info = track.info().clone();
            change(id, &mut info);
            changed |= self.history.apply(Command::ChangeTrack(id, info)).is_ok();
        }
        if changed {
            self.show_song();
        }
    }

    /// Moves a volume, and those of the other chosen tracks by as much.
    pub(super) fn shift_volume(&mut self, id: TrackId, volume_db: f32) {
        let ids = self.reach(id);
        let limits = TrackInfo::SILENT_DB..=TrackInfo::LOUDEST_DB;
        let mut kept = std::mem::take(&mut self.unlimited_volumes);
        let now = self.song().track(id).map_or(0.0, |t| t.info().volume_db);
        let by = volume_db - now;
        self.change_infos(&ids, |other, info| {
            info.volume_db = if other == id {
                kept.insert(other, volume_db);
                volume_db
            } else {
                shifted(&mut kept, other, info.volume_db, by, &limits)
            };
        });
        self.unlimited_volumes = kept;
    }

    /// The same for the pan.
    pub(super) fn shift_pan(&mut self, id: TrackId, pan: f32) {
        let ids = self.reach(id);
        let limits = -1.0..=1.0;
        let mut kept = std::mem::take(&mut self.unlimited_pans);
        let now = self.song().track(id).map_or(0.0, |t| t.info().pan);
        let by = pan - now;
        self.change_infos(&ids, |other, info| {
            info.pan = if other == id {
                kept.insert(other, pan);
                pan
            } else {
                shifted(&mut kept, other, info.pan, by, &limits)
            };
        });
        self.unlimited_pans = kept;
    }

    /// The same for how early or late they are, in tenths of a millisecond.
    pub(super) fn shift_late(&mut self, id: TrackId, late: i16) {
        let ids = self.reach(id);
        let most = f32::from(TrackInfo::MOST_LATE);
        let mut kept = std::mem::take(&mut self.unlimited_lates);
        let now = self.song().track(id).map_or(0, |t| t.info().late);
        let by = f32::from(late) - f32::from(now);
        self.change_infos(&ids, |other, info| {
            info.late = if other == id {
                kept.insert(other, late.into());
                late
            } else {
                // Whole numbers this small are exact.
                shifted(&mut kept, other, info.late.into(), by, &(-most..=most)) as i16
            };
        });
        self.unlimited_lates = kept;
    }

    /// Mutes them all, or none: whatever the pressed one would become.
    pub(super) fn mute_tracks(&mut self, id: TrackId) {
        let muted = self.song().track(id).is_some_and(|t| t.info().muted);
        let ids = self.reach(id);
        self.history.end_step();
        self.change_infos(&ids, |_, info| info.muted = !muted);
        self.history.end_step();
    }

    /// Gives them all the colour after that of this one.
    pub(super) fn recolor_tracks(&mut self, id: TrackId) {
        let Some(track) = self.song().track(id) else {
            return;
        };
        let color = (track.info().color + 1) % TrackInfo::COLORS;
        let ids = self.reach(id);
        self.history.end_step();
        self.change_infos(&ids, |_, info| info.color = color);
        self.history.end_step();
    }

    /// The commands that move or delete every one of these tracks. Returns none if that
    /// cannot be done.
    pub(super) fn order_commands(&self, ids: &[TrackId], choice: Choice) -> Vec<Command> {
        let order: Vec<_> = self.song().tracks().map(|(id, _)| id).collect();
        match choice {
            Choice::Delete if ids.len() < order.len() => {
                ids.iter().map(|id| Command::RemoveTrack(*id)).collect()
            }
            Choice::Up | Choice::Down => {
                let mut order = order;
                let mut places: Vec<_> = (0..order.len()).collect();
                if choice == Choice::Down {
                    places.reverse();
                }
                let mut commands = Vec::new();
                for place in places {
                    let id = order[place];
                    let to = match choice {
                        Choice::Up => place.checked_sub(1),
                        _ => Some(place + 1).filter(|to| *to < order.len()),
                    };
                    // One that is against the end, or against another of them, stays.
                    if let Some(to) =
                        to.filter(|to| ids.contains(&id) && !ids.contains(&order[*to]))
                    {
                        commands.push(Command::MoveTrack(id, to));
                        order.swap(place, to);
                    }
                }
                commands
            }
            _ => Vec::new(),
        }
    }

    /// What the status line says after a volume changed.
    pub(super) fn volume_said(&self, id: TrackId) -> Option<String> {
        let track = self.song().track(id)?;
        let text = crate::track_list::volume_text(track.info());
        Some(format!("{text}{}", self.and_more(id)))
    }

    /// The name of one of these tracks, or how many they are.
    pub(super) fn named_or_counted(&self, ids: &[TrackId]) -> String {
        match ids {
            [one] => {
                let track = self.song().track(*one);
                track.map(|t| short_name(t.info())).unwrap_or_default()
            }
            ids => format!("{} tracks", ids.len()),
        }
    }
}

/// Moves the value of a track that was not the one pressed.
fn shifted(
    kept: &mut Unlimited,
    id: TrackId,
    now: f32,
    by: f32,
    limits: &std::ops::RangeInclusive<f32>,
) -> f32 {
    let within = |value: f32| value.clamp(*limits.start(), *limits.end());
    // What was kept counts only while the track still is where that would put it.
    let from = kept.get(&id).copied().filter(|value| within(*value) == now);
    let value = from.unwrap_or(now) + by;
    kept.insert(id, value);
    within(value)
}
