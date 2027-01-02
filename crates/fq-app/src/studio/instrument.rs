//! Gives a track another instrument.

use fq_devices::{
    drum_kit,
    presets::{self, PresetId},
};
use fq_model::{ControlId, Instrument, Sound, TrackId};

use super::*;
use crate::rack;

impl<O: Output> Studio<O> {
    /// Whether the chosen track can take this instrument. Notes on drums say which drum, and
    /// on other instruments which pitch, so a track with notes keeps to one of the two.
    pub(super) fn may_become(&self, kind: &str) -> bool {
        let recording = self.live.is_recording() && self.live.lit() != 0;
        self.song().track(self.tracks.chosen).is_some_and(|track| {
            // A track of sound has no instrument.
            !track.is_sound()
                && (is_drums(track.kind()) == is_drums(kind)
                    || !recording && track.clips().all(|(_, clip)| clip.notes().next().is_none()))
        })
    }

    /// Gives the chosen track this instrument, and this preset if it has one. One undo step.
    /// Changes only the preset if the track has that instrument already. Returns whether
    /// anything changed.
    pub(super) fn change_instrument(
        &mut self,
        kind: &'static str,
        preset: Option<PresetId>,
        text: &mut TextSystem,
    ) -> bool {
        self.cancel_drag(text);
        let id = self.tracks.chosen;
        let has_it = self
            .song()
            .track(id)
            .is_some_and(|track| track.kind() == kind);
        if has_it {
            let Some(preset) = preset else { return false };
            let place = (self.history.song(), id);
            let edits = self.sound_panel.choose_preset(preset, place);
            self.history.end_step();
            let changed = self.change_sound(edits);
            self.history.end_step();
            return changed;
        }
        // What was just played counts too.
        self.follow_playing();
        if !self.may_become(kind) {
            return false;
        }
        // The keys may mean something else now, and what was played belongs to the old one.
        self.end_held_now();
        self.stop_recording();
        self.follow_playing();
        self.new_run();
        let commands = instrument_edits(self.song(), id, kind, preset);
        self.history.end_step();
        if commands.is_empty() || self.history.apply_to(None, &commands).is_err() {
            return false;
        }
        self.history.end_step();
        self.show_song();
        true
    }
}

/// What a new instrument is set to. A preset of another kind of instrument is left out.
pub(super) fn first_sound(kind: &str, preset: Option<PresetId>) -> Sound {
    let mut sound = Sound::default();
    let presets = presets::of(kind);
    let place = preset.and_then(|id| presets.iter().position(|preset| preset.id == id));
    let Some(place) = place else { return sound };
    for (control, value) in presets[place].values {
        let set = sound.set_control(ControlId(control.0), Some(*value));
        debug_assert!(set.is_ok(), "a preset has only good values");
    }
    // The first one is what a new track has, and needs no name.
    sound.set_preset((place > 0).then_some(fq_model::PresetId(presets[place].id.0)));
    sound
}

/// What a new synth track starts with.
pub(crate) fn usual_sound() -> Sound {
    first_sound(Track::SYNTH, Some(presets::STARTING))
}

pub(super) fn is_drums(kind: &str) -> bool {
    kind == drum_kit::ID || kind == Track::RACK
}

/// The edits that give a track another instrument.
fn instrument_edits(
    song: &Song,
    id: TrackId,
    kind: &'static str,
    preset: Option<PresetId>,
) -> Vec<Command> {
    let Some(track) = song.track(id) else {
        return Vec::new();
    };
    // A kit sets the drums on the pads of a rack.
    if kind == drum_kit::ID && track.kind() == Track::RACK {
        return preset.map_or_else(Vec::new, |kit| rack::use_kit(song, id, kit));
    }
    // Drums come as pads.
    if kind == drum_kit::ID && !is_drums(track.kind()) {
        let blank = Track::new(track.info().clone(), song.new_device_id());
        let rack = rack::new_rack(song, blank, preset);
        let pads = rack.pads().map(|(id, pad)| (id, pad.clone())).collect();
        return rack::make_rack(song, id, pads);
    }
    let new = Instrument {
        kind: kind.into(),
        sound: first_sound(kind, preset),
        zone: None,
        recorded: None,
    };
    // A rack lets go of its pads first.
    let mut commands: Vec<_> = track
        .pads()
        .map(|(pad, _)| Command::RemovePad(pad))
        .collect();
    let device = song.new_device_id();
    commands.push(Command::SetInstrument(id, device, Box::new(new)));
    commands
}
