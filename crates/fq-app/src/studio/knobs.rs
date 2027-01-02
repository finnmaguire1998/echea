//! What a MIDI keyboard's knobs do here, and how hard its keys have to be hit.
//!
//! A knob turns a dial or a slider as a hand would, so that the change is made in the one way
//! that the control already has, and a button presses Play, Record or Loop. See
//! [`crate::knobs`] for the links.

use std::{
    sync::{
        Arc,
        atomic::{AtomicU8, Ordering},
    },
    time::{Duration, Instant},
};

use fq_engine::{device::ParameterId, spsc};
use fq_model::StepId;
use fq_platform::{
    clock::now_nanos,
    midi::{MidiFn, MidiSourceId},
};
use fq_ui::{slider::Slider, tree::WidgetId};

use super::*;
use crate::{
    knobs::{Button, Does, Heard, Kind, Knob, Links, Move, Taken, Target, Turned},
    links_window::{self, Item, Row},
    midi,
    mixer::Request as AskedOfMixer,
    piano_roll,
    routing::Router,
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

/// What "Connect a knob" or "Connect a button" was chosen for.
#[derive(Clone, Debug)]
enum Wanted {
    Dial(Target),
    Button(Does),
}

/// A link that waits for the user to say that it may take the pedal or the wheel.
#[derive(Debug)]
enum Pending {
    Dial(Turned, Target),
    Button(Button, u8, Does),
}

/// The buttons of that question. The first says yes.
const USE_IT: &[&str] = &["Use It", "Cancel"];

#[derive(Default)]
pub(super) struct FromKeyboard {
    /// The place in [`Touch::ALL`] of the chosen touch, which the MIDI thread reads.
    touch: Arc<AtomicU8>,
    /// What the knobs and buttons did, as the MIDI thread hears it.
    turns: Option<spsc::Consumer<Heard>>,
    /// What the MIDI thread keeps from the instruments.
    taken: Arc<Taken>,
    asking: Option<Pending>,
    /// Had the keyboard before the list of links opened.
    back: Option<WidgetId>,
    links: Links,
    /// "Connect a knob" was chosen for this, and no knob has moved yet.
    waiting: Option<Wanted>,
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
        keyboard.share();
        keyboard
    }

    /// Tells the MIDI thread which notes and controllers are linked.
    fn share(&self) {
        let button = matches!(self.waiting, Some(Wanted::Button(_)));
        self.taken.set(self.links.codes(), button);
        self.taken.set_linking(self.waiting.is_some());
    }

    /// What the MIDI thread should call.
    pub fn receiver(&mut self, router: Router, plays: Arc<midi::Shared>) -> MidiFn {
        let (turns, turned) = spsc::channel(WAITING_TURNS);
        self.turns = Some(turned);
        midi::receiver(
            router,
            plays,
            Arc::clone(&self.touch),
            turns,
            Arc::clone(&self.taken),
        )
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
        self.waiting.is_some() || self.asking.is_some() || !self.links.is_empty()
    }

    /// What to say while a knob is waited for.
    pub fn prompt(&self) -> Option<&'static str> {
        let words = match self.waiting.as_ref()? {
            Wanted::Dial(_) if self.has_none => {
                "Connect a MIDI keyboard, then turn a knob. Esc stops."
            }
            Wanted::Dial(_) => "Turn a knob on your keyboard to connect it. Esc stops.",
            Wanted::Button(_) if self.has_none => {
                "Connect a MIDI keyboard, then press a button. Esc stops."
            }
            Wanted::Button(Does::Play) => {
                "Press a button on your keyboard to connect it to Play. Esc stops."
            }
            Wanted::Button(Does::Record) => {
                "Press a button on your keyboard to connect it to Record. Esc stops."
            }
            Wanted::Button(Does::Loop) => {
                "Press a button on your keyboard to connect it to Loop. Esc stops."
            }
        };
        Some(words)
    }

    pub(super) fn unplugged(&mut self, source: MidiSourceId) {
        self.links.unplugged(source);
    }

    pub fn is_waiting(&self) -> bool {
        self.waiting.is_some()
    }

    pub fn stop_waiting(&mut self) {
        self.waiting = None;
        self.share();
    }
}

/// What a link calls the control that it moves.
fn target_name(target: &Target) -> String {
    let parameter = |kind: &str, control: u32| {
        let device = fq_devices::create(kind)?.descriptor();
        let parameter = device.parameters.iter();
        let parameter = parameter
            .into_iter()
            .find(|parameter| parameter.id == ParameterId(control))?;
        Some(format!("{} ({})", parameter.name, device.name))
    };
    match target {
        Target::Instrument { kind, control } | Target::Effect { kind, control } => {
            parameter(kind, *control).unwrap_or_else(|| "A dial".into())
        }
        Target::PadVolume => "Pad volume".into(),
        Target::PadPan => "Pad pan".into(),
        Target::TrackVolume => "Track volume".into(),
        Target::TrackPan => "Track pan".into(),
        Target::MainVolume => "Main volume".into(),
        Target::PreviewVolume => "Preview volume".into(),
        Target::Reshape(name) => format!("{name} (Reshape)"),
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
        self.wait_for(Wanted::Dial(target));
    }

    /// Waits for the button that should press what `does` names.
    pub(super) fn connect_button(&mut self, does: Does) {
        self.wait_for(Wanted::Button(does));
    }

    fn wait_for(&mut self, wanted: Wanted) {
        self.note_message = None;
        self.from_keyboard.has_none = !self.keyboards.any_connected();
        // What was turned before now is not what is being asked for.
        self.from_keyboard.stop_waiting();
        self.follow_knobs();
        self.from_keyboard.waiting = Some(wanted);
        self.from_keyboard.share();
    }

    pub(super) fn choose_kind(&mut self, target: &Target, kind: Kind) {
        self.from_keyboard.links.choose_kind(target, kind);
        self.from_keyboard.links.save(self.folder.as_deref());
    }

    pub(super) fn knob_kind(&self, target: &Target) -> Option<Kind> {
        self.from_keyboard.links.kind(target)
    }

    pub(super) fn disconnect_knob(&mut self, target: &Target) {
        if self.from_keyboard.links.disconnect(target) {
            self.keep_links();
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
        // Only where a knob with ends is now matters. Each step of an endless one counts,
        // and so does each press.
        let mut heard: Vec<Heard> = Vec::new();
        while let Some(new) = self.from_keyboard.turns.as_mut().and_then(|t| t.pop()) {
            let links = &self.from_keyboard.links;
            let has_ends = |knob: Knob| {
                let target = links.target(knob);
                target.and_then(|target| links.kind(target)) == Some(Kind::Ends)
            };
            let older = heard.iter_mut().find(|old| {
                matches!((old, &new), (Heard::Turned(old), Heard::Turned(new))
                    if old.knob == new.knob && has_ends(new.knob))
            });
            match older {
                Some(older) => *older = new,
                None => heard.push(new),
            }
        }
        let mut changed = false;
        for heard in heard {
            changed |= match heard {
                Heard::Turned(turned) => self.follow_knob(turned),
                Heard::Key(button, velocity) => self.follow_key(button, velocity),
            };
        }
        changed
    }

    fn follow_key(&mut self, button: Button, velocity: u8) -> bool {
        match self.from_keyboard.waiting {
            Some(Wanted::Button(does)) => {
                self.link_button(button, velocity, does);
                true
            }
            Some(Wanted::Dial(_)) => false,
            None => match self.from_keyboard.links.pressed(button, velocity) {
                Some(does) => self.press_by_button(does),
                None => false,
            },
        }
    }

    /// Does what pressing it on screen does.
    fn press_by_button(&mut self, does: Does) -> bool {
        if self.pressed || self.files.is_asking() {
            return false;
        }
        match does {
            Does::Play => self.toggle_playing(),
            Does::Record => self.toggle_recording(),
            Does::Loop => self.toggle_loop(),
        }
        true
    }

    fn link_button(&mut self, button: Button, value: u8, does: Does) {
        self.from_keyboard.waiting = None;
        self.from_keyboard.links.connect_button(button, value, does);
        self.keep_links();
        self.note_message = Some("The button is connected.".into());
    }

    fn link_dial(&mut self, turned: Turned, target: Target) {
        self.from_keyboard.waiting = None;
        self.from_keyboard.links.connect(turned, target);
        self.keep_links();
        self.note_message = Some("The knob is connected.".into());
    }

    /// Saves the links, and tells the MIDI thread of them.
    fn keep_links(&mut self) {
        self.from_keyboard.links.save(self.folder.as_deref());
        self.from_keyboard.share();
    }

    /// Asks before a link takes the sustain pedal or the modulation wheel.
    fn ask_first(&mut self, knob: Knob, pending: Pending) {
        // While something else is asked, it goes on waiting.
        if self.files.is_asking() {
            return;
        }
        self.from_keyboard.stop_waiting();
        let (name, job) = match knob.controller {
            1 => ("modulation wheel", "add vibrato"),
            _ => ("sustain pedal", "hold notes"),
        };
        let use_for = match &pending {
            Pending::Dial(_, target) => format!("turn {}", target_name(target)),
            Pending::Button(_, _, does) => format!("press {}", does.name()),
        };
        self.files.confirm(
            &format!("Use the {name} to {use_for}?"),
            &format!("It will no longer {job}."),
            USE_IT,
        );
        self.from_keyboard.asking = Some(pending);
    }

    /// Takes in the answer to that question.
    pub(super) fn follow_link_answer(&mut self, button: usize) {
        let Some(pending) = self.from_keyboard.asking.take() else {
            return;
        };
        if button != 0 {
            return;
        }
        let source = match &pending {
            Pending::Dial(turned, _) => turned.knob.source,
            Pending::Button(button, ..) => button.source,
        };
        // A pedal that is down would otherwise stay down, because its release is taken.
        self.sound.end_midi(midi::keys_of(source), now_nanos());
        match pending {
            Pending::Dial(turned, target) => self.link_dial(turned, target),
            Pending::Button(button, value, does) => self.link_button(button, value, does),
        }
    }

    /// The step to undo of a knob that is partway through a turn.
    pub(super) fn knob_step(&self) -> Option<StepId> {
        let now = self.playing_time();
        let turning = self.from_keyboard.turning?;
        (now.duration_since(turning.at) < TURN_GAP).then_some(turning.step)
    }

    fn follow_knob(&mut self, turned: Turned) -> bool {
        let button = turned.knob.button();
        match self.from_keyboard.waiting.clone() {
            Some(Wanted::Dial(target)) => {
                if turned.knob.is_asked_first() {
                    self.ask_first(turned.knob, Pending::Dial(turned, target));
                } else {
                    self.link_dial(turned, target);
                }
                return true;
            }
            // A controller that sends nothing is a button that was let go.
            Some(Wanted::Button(_)) if turned.value == 0 => return false,
            Some(Wanted::Button(does)) => {
                if turned.knob.is_asked_first() {
                    let pending = Pending::Button(button, turned.value, does);
                    self.ask_first(turned.knob, pending);
                } else {
                    self.link_button(button, turned.value, does);
                }
                return true;
            }
            None => {}
        }
        if self.from_keyboard.links.is_button(button) {
            return match self.from_keyboard.links.pressed(button, turned.value) {
                Some(does) => self.press_by_button(does),
                None => false,
            };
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
        let kind = self.from_keyboard.links.kind(&target);
        let way = self.from_keyboard.links.turn(turned, at);
        // What kind of knob it is has just been seen.
        if self.from_keyboard.links.kind(&target) != kind {
            self.from_keyboard.links.save(self.folder.as_deref());
        }
        let Some(way) = way else {
            return false;
        };
        let action = match way {
            Move::To(to) => turn.turn_to(to),
            Move::Step(steps) => {
                let mut action = turn.step(steps);
                // It stays between the ends that were chosen for the knob, and a control
                // that is already past one does not jump back.
                let [low, high] = self.from_keyboard.links.bounds(turned.knob);
                let end = turn.place().clamp(low.min(at), high.max(at));
                if end != turn.place() {
                    action = turn.turn_to(end).or(action);
                }
                action.filter(|_| turn.place() != at)
            }
        };
        let Some(action) = action else {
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

    /// What the list of connected knobs and buttons has.
    fn link_rows(&self) -> Vec<Row> {
        let keyboard = |source: MidiSourceId| {
            let mut found = self.keyboards.connected().iter();
            match found.find(|other| other.id == source) {
                Some(found) => found.name.clone(),
                None => "A keyboard that is not connected".into(),
            }
        };
        let links = &self.from_keyboard.links;
        let dials = links.knobs().map(|(knob, target, kind)| Row {
            item: Item::Knob(target.clone()),
            title: format!(
                "{}: knob {}, channel {}",
                target_name(target),
                knob.controller,
                knob.channel + 1
            ),
            detail: format!("{}. {}.", keyboard(knob.source), kind.name()),
            range: links.range(target),
        });
        let buttons = links.presses().iter().map(|press| {
            let button = press.button;
            let (sends, taken) = match button.note {
                true => (
                    format!("key {}", piano_roll::name(button.number)),
                    " It no longer plays a note.",
                ),
                false => (format!("button {}", button.number), ""),
            };
            Row {
                item: Item::Button(button),
                title: format!(
                    "{}: {sends}, channel {}",
                    press.does.name(),
                    button.channel + 1
                ),
                detail: format!("{}.{taken}", keyboard(button.source)),
                range: None,
            }
        });
        dials.chain(buttons).collect()
    }

    /// Shows the list as it is now, if it is open. Returns whether anything changed.
    pub(super) fn show_links(&mut self) -> bool {
        if !self.shell().is_links_open() {
            return false;
        }
        let rows = self.link_rows();
        self.links_window.show(&mut self.tree, rows)
    }

    pub(super) fn open_links(&mut self, text: &mut TextSystem) {
        self.from_keyboard.stop_waiting();
        self.from_keyboard.back = self.tree.focused();
        self.links_window.start(&mut self.tree);
        self.shell().set_links_open(true);
        self.show_links();
        self.tracks.to_focus = Some(self.links_window.first());
        let Rect { w, h, .. } = self.tree.rect(self.tree.root());
        self.layout(Size::new(w, h), text);
    }

    pub(super) fn follow_links_window(
        &mut self,
        asked: links_window::Asked,
        text: &mut TextSystem,
    ) {
        // The button that was pressed may be gone, so the keyboard goes to Close.
        let moves = !matches!(
            asked,
            links_window::Asked::Range(..) | links_window::Asked::Close
        );
        match asked {
            links_window::Asked::Close => {
                self.shell().set_links_open(false);
                self.tracks.to_focus = self.from_keyboard.back.take();
                self.move_keyboard(text);
            }
            links_window::Asked::Page(on) => self.links_window.turn_page(&mut self.tree, on),
            links_window::Asked::Range(target, range) => {
                self.from_keyboard.links.set_range(&target, range);
                self.keep_links();
            }
            links_window::Asked::Disconnect(Item::Knob(target)) => self.disconnect_knob(&target),
            links_window::Asked::Disconnect(Item::Button(button)) => {
                self.from_keyboard.links.disconnect_button(button);
                self.keep_links();
            }
        }
        self.show_links();
        if moves {
            self.tracks.to_focus = Some(self.links_window.first());
            self.move_keyboard(text);
        }
    }
}
