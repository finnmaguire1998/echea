//! What a MIDI keyboard's knobs do here, and how hard its keys have to be hit.
//!
//! A knob turns a dial or a slider as a hand would, so that the change is made in the one way
//! that the control already has. See [`crate::knobs`] for the links.

use std::{
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
    time::{Duration, Instant},
};

use fq_engine::{live::LiveSender, spsc};
use fq_model::StepId;
use fq_platform::midi::{MidiFn, MidiSourceId};
use fq_ui::{slider::Slider, tree::WidgetId};

use super::*;
use crate::{
    knobs::{Knob, Links, Target, Turned},
    midi,
    mixer::Request as AskedOfMixer,
    touch::{self, Touch},
};

/// A knob that rests this long has finished a turn, which is one step to undo.
const TURN_GAP: Duration = Duration::from_secs(1);
/// How many moves of knobs can wait for the window. A knob sends a few hundred a second at
/// most, and they are taken many times a second.
const WAITING_TURNS: usize = 1024;

const CHOOSE_CONTROL: &str = "Choose a dial or a slider first.";

/// What is turning a control, little by little.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Turner {
    Knob(Knob),
    Scroll(WidgetId),
}

/// The undo step of the turn that is being made.
#[derive(Clone, Copy)]
pub(super) struct Turning {
    by: Turner,
    step: StepId,
    at: Instant,
}

#[derive(Default)]
pub(super) struct FromKeyboard {
    /// The place in [`Touch::ALL`] of the chosen touch, which the MIDI thread reads.
    touch: Arc<AtomicU8>,
    /// What the knobs did, as the MIDI thread hears it.
    turns: Option<spsc::Consumer<Turned>>,
    links: Links,
    /// "Connect a knob" was chosen for this, and no knob has moved yet.
    waiting: Option<Target>,
    turning: Option<Turning>,
    /// No MIDI keyboard was connected when the wait began.
    has_none: bool,
}

impl FromKeyboard {
    pub fn load(folder: Option<&Path>) -> Self {
        let keyboard = Self {
            links: Links::load(folder),
            ..Self::default()
        };
        keyboard.set_touch(touch::load(folder));
        keyboard
    }

    /// What the MIDI thread should call.
    pub fn receiver(&mut self, sender: LiveSender, plays: Arc<midi::Shared>) -> MidiFn {
        let (turns, turned) = spsc::channel(WAITING_TURNS);
        self.turns = Some(turned);
        midi::receiver(sender, plays, Arc::clone(&self.touch), turns)
    }

    pub fn touch(&self) -> Touch {
        let place = usize::from(self.touch.load(Ordering::Relaxed));
        Touch::ALL.get(place).copied().unwrap_or_default()
    }

    fn set_touch(&self, touch: Touch) {
        let place = Touch::ALL.iter().position(|other| *other == touch);
        // There are only a few.
        self.touch
            .store(place.unwrap_or(0) as u8, Ordering::Relaxed);
    }

    /// Whether knobs may be moving something, so that they have to be followed closely.
    pub fn wants_turns(&self) -> bool {
        self.waiting.is_some() || !self.links.is_empty()
    }

    /// What to say while a knob is waited for.
    pub fn prompt(&self) -> Option<&'static str> {
        self.waiting.as_ref().map(|_| match self.has_none {
            true => "Connect a MIDI keyboard, then turn a knob. Esc stops.",
            false => "Turn a knob on your keyboard to connect it. Esc stops.",
        })
    }

    pub(super) fn unplugged(&mut self, source: MidiSourceId) {
        self.links.unplugged(source);
    }

    pub fn is_waiting(&self) -> bool {
        self.waiting.is_some()
    }

    pub fn stop_waiting(&mut self) {
        self.waiting = None;
    }
}

impl<O: Output> Studio<O> {
    pub(super) fn choose_touch(&mut self, touch: Touch) {
        self.from_keyboard.set_touch(touch);
        touch::save(self.folder.as_deref(), touch);
    }

    /// A click elsewhere gives up waiting for a knob.
    pub(super) fn follow_knob_wait(&mut self, event: &Event) {
        if matches!(
            event,
            Event::PointerDown { .. } | Event::SecondaryDown { .. }
        ) {
            self.from_keyboard.stop_waiting();
        }
    }

    /// Every control that a knob can be linked to now, what it means, and the place of its
    /// track if it is about one.
    pub(super) fn knob_controls(&mut self) -> Vec<(WidgetId, Target, Option<usize>)> {
        let mut controls: Vec<_> = self.mixer.knob_controls().collect();
        let rows = self.tracks.list.knob_controls();
        controls.extend(rows.map(|(id, place)| (id, Target::TrackVolume, Some(place))));
        let sound = self.sound_panel.knob_targets(self.history.song());
        controls.extend(sound.into_iter().map(|(id, target)| (id, target, None)));
        controls.push((self.instruments.volume(), Target::PreviewVolume, None));
        if self.reshaping.open {
            let mut ids = vec![self.ids.notes];
            while let Some(id) = ids.pop() {
                ids.extend_from_slice(self.tree.children(id));
                if let Some(slider) = self.tree.get::<Slider>(id)
                    && self.tree.is_shown(id)
                {
                    let target = Target::Reshape(slider.label().to_owned());
                    controls.push((id, target, None));
                }
            }
        }
        // The Sound tab and the rest also have dials that are not there now.
        controls.retain(|(id, ..)| self.tree.turn(*id).is_some());
        controls
    }

    /// The control that a knob linked to `target` moves now.
    pub(super) fn knob_control(&mut self, target: &Target) -> Option<WidgetId> {
        let chosen = self.chosen_place();
        let found = self
            .knob_controls()
            .into_iter()
            .find(|(_, other, place)| other == target && place.is_none_or(|place| place == chosen));
        found.map(|(id, ..)| id)
    }

    /// What a knob would be linked to if it were linked to this widget, and the place of its
    /// track if it is about one.
    pub(super) fn knob_target(&mut self, widget: WidgetId) -> Option<(Target, Option<usize>)> {
        let found = self
            .knob_controls()
            .into_iter()
            .find(|(id, ..)| *id == widget);
        found.map(|(_, target, place)| (target, place))
    }

    /// The same for what has the keyboard, or had it before the box that finds actions.
    fn knob_target_at_focus(&mut self) -> Option<(Target, Option<usize>)> {
        let focused = match self.shell().is_finder_open() {
            true => self.finding.back,
            false => self.tree.focused(),
        };
        self.knob_target(focused?)
    }

    pub(super) fn is_knob_linked(&self, target: &Target) -> bool {
        self.from_keyboard.links.is_linked(target)
    }

    /// Why "Connect a knob" or "Disconnect knob" would do nothing now.
    pub(super) fn knob_refusal(&mut self, disconnects: bool) -> Option<&'static str> {
        match self.knob_target_at_focus() {
            None => Some(CHOOSE_CONTROL),
            Some((target, _)) if disconnects && !self.is_knob_linked(&target) => {
                Some("No knob is connected to it.")
            }
            Some(_) => None,
        }
    }

    /// For the action on what has the keyboard.
    pub(super) fn knob_action(&mut self, disconnects: bool) {
        let Some((target, place)) = self.knob_target_at_focus() else {
            return;
        };
        if disconnects {
            self.disconnect_knob(&target);
        } else {
            // A volume or a pan is that of the chosen track.
            if let Some(place) = place {
                self.choose_knob_track(place);
            }
            self.connect_knob(target);
        }
    }

    pub(super) fn choose_knob_track(&mut self, place: usize) {
        if let Some(id) = self.track_at(place) {
            self.tracks.chosen = id;
            self.show_song();
        }
    }

    /// Waits for the knob that should move `target`.
    pub(super) fn connect_knob(&mut self, target: Target) {
        self.note_message = None;
        self.from_keyboard.has_none = !self.keyboards.any_connected();
        // What was turned before now is not the knob that is being asked for.
        self.from_keyboard.waiting = None;
        self.follow_knobs();
        self.from_keyboard.waiting = Some(target);
    }

    pub(super) fn disconnect_knob(&mut self, target: &Target) {
        if self.from_keyboard.links.disconnect(target) {
            self.from_keyboard.links.save(self.folder.as_deref());
            self.note_message = Some("The knob is disconnected.".into());
        }
    }

    /// Marks the controls that have a knob. Returns whether any mark changed.
    pub(super) fn show_knob_marks(&mut self) -> bool {
        let chosen = self.chosen_place();
        let mut changed = false;
        for (id, target, place) in self.knob_controls() {
            let linked = self.is_knob_linked(&target) && place.is_none_or(|p| p == chosen);
            if let Some(turn) = self.tree.turn(id) {
                changed |= turn.set_linked(linked);
            }
        }
        changed
    }

    /// Takes in what the knobs did. Returns whether anything changed.
    pub(super) fn follow_knobs(&mut self) -> bool {
        // Only where each knob is now matters.
        let mut latest: Vec<Turned> = Vec::new();
        while let Some(turned) = self.from_keyboard.turns.as_mut().and_then(|t| t.pop()) {
            match latest.iter_mut().find(|other| other.knob == turned.knob) {
                Some(other) => *other = turned,
                None => latest.push(turned),
            }
        }
        let mut changed = false;
        for turned in latest {
            changed |= self.follow_knob(turned);
        }
        changed
    }

    /// The step to undo of a knob that is partway through a turn.
    pub(super) fn knob_step(&self) -> Option<StepId> {
        let now = self.playing_time();
        let turning = self.from_keyboard.turning?;
        (now.duration_since(turning.at) < TURN_GAP).then_some(turning.step)
    }

    fn follow_knob(&mut self, turned: Turned) -> bool {
        if let Some(target) = self.from_keyboard.waiting.take() {
            self.from_keyboard.links.connect(turned, target);
            self.from_keyboard.links.save(self.folder.as_deref());
            self.note_message = Some("The knob is connected.".into());
            return true;
        }
        let Some(target) = self.from_keyboard.links.target(turned.knob).cloned() else {
            return false;
        };
        // Nothing moves under a drag, or in a song that may be about to close.
        let busy = self.pressed || self.files.is_asking();
        let widget = (!busy).then(|| self.knob_control(&target)).flatten();
        let Some(widget) = widget else {
            self.from_keyboard.links.ignored(turned);
            return false;
        };
        let Some(turn) = self.tree.turn(widget) else {
            return false;
        };
        let at = turn.place();
        let Some(to) = self.from_keyboard.links.turn(turned, at) else {
            return false;
        };
        let Some(action) = turn.turn_to(to) else {
            self.from_keyboard.links.left(turned.knob, at);
            return false;
        };
        self.turn_as_one_step(turned.knob, &target, widget, &action);
        if let Some(turn) = self.tree.turn(widget) {
            let at = turn.place();
            self.from_keyboard.links.left(turned.knob, at);
        }
        self.record();
        true
    }

    /// Makes the change that the control asks for, in the undo step of this turn.
    fn turn_as_one_step(&mut self, knob: Knob, target: &Target, widget: WidgetId, action: &Action) {
        if matches!(target, Target::PreviewVolume | Target::Reshape(_)) {
            // Neither is a step of the song's.
            self.follow_turned(target, widget, action);
            return;
        }
        let by = Turner::Knob(knob);
        let turn = self.begin_turn(by);
        self.follow_turned(target, widget, action);
        self.end_turn(by, turn);
    }

    /// Gets ready for a change that is part of a turn. It joins the step of the one before,
    /// if that was a moment ago by the same hand. Give the answer to
    /// [`end_turn`](Self::end_turn) once the change is made.
    pub(super) fn begin_turn(&mut self, by: Turner) -> (Option<StepId>, Option<Turning>) {
        // A sound that is being tried is kept, as it is by any other change.
        self.keep_tried();
        self.history.end_step();
        let before = self.history.latest_step();
        let now = self.playing_time();
        let turning = self.from_keyboard.turning.filter(|turning| {
            turning.by == by
                && now.duration_since(turning.at) < TURN_GAP
                && before == Some(turning.step)
        });
        if let Some(turning) = turning {
            self.history.reopen(turning.step);
        }
        (before, turning)
    }

    pub(super) fn end_turn(
        &mut self,
        by: Turner,
        (before, turning): (Option<StepId>, Option<Turning>),
    ) {
        self.history.end_step();
        let now = self.playing_time();
        self.from_keyboard.turning = match turning {
            // A turn that came back to where it began leaves no step.
            Some(turning) => self
                .history
                .is_latest(turning.step)
                .then_some(Turning { at: now, ..turning }),
            None => self
                .history
                .latest_step()
                .filter(|step| Some(*step) != before)
                .map(|step| Turning { by, step, at: now }),
        };
        // A double click must not join this step.
        self.tracks.end_volume();
    }

    pub(super) fn follow_turned(&mut self, target: &Target, widget: WidgetId, action: &Action) {
        match target {
            Target::Instrument { .. }
            | Target::Effect { .. }
            | Target::PadVolume
            | Target::PadPan => {
                let place = (self.history.song(), self.tracks.chosen);
                let edits = self.sound_panel.respond(widget, action, place);
                self.change_sound(edits);
            }
            Target::TrackVolume | Target::TrackPan | Target::MainVolume => {
                match self.mixer.respond(widget, action) {
                    Some(AskedOfMixer::Volume(place, db)) => self.set_volume(place, db),
                    Some(AskedOfMixer::Pan(place, pan)) => self.set_pan(place, pan),
                    Some(AskedOfMixer::MainVolume(db)) => self.set_main_volume(db),
                    _ => {}
                }
            }
            Target::PreviewVolume => {
                let db = self.instruments.volume_value(&self.tree);
                self.sound.set_file_volume(db);
                self.save_instruments();
            }
            Target::Reshape(_) => {
                let tool = self.reshaping.tool;
                if let Some(asked) = self.reshape.asked(widget, action, tool) {
                    self.follow_reshape(asked);
                }
            }
        }
    }
}
