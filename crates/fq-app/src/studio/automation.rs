//! Lines that move controls, and controls that were moved by hand.
//!
//! The value of a control is the one that was set by hand, or else that of its line at this
//! place in the song, or else the one that the song stores. The three are kept apart: nothing
//! here writes to the song, except when someone edits a line. What was set by hand is no part of
//! the song, so a song always opens with every line active.

use std::{
    collections::{BTreeMap, btree_map::Entry},
    ops::Range,
    rc::Rc,
    sync::Arc,
};

use fq_compiler::automation::{Hands, Scale, mix_scale, place, playable};
use fq_engine::{
    automation::Line as Playable,
    device::{DeviceDescriptor, ParameterDescriptor, ParameterKind},
};
use fq_model::{
    PadId, TrackInfo,
    automation::{Line, Owner, PAN, Point, Target, VOLUME},
};
use fq_ui::turn::Moves;

use super::*;
use crate::{
    automation::{
        Do,
        area::{Area, Chosen, Edit, View},
        edits::{self, Copied, Cycle, Shape},
        lanes::{Asked, Read, Shown},
    },
    control, lets_go_file,
    track_list::short_name,
};

/// With "Resume when I let go", a control that keys or a knob moved is let go after this long.
const LET_GO: Duration = Duration::from_secs(1);
/// How long after Stop controls stay where they were, so that the sound can ring out. Then they
/// go to where Play would start. Without this, a tail held by a line would never end.
const RING_OUT: Duration = Duration::from_secs(2);
const NO_LINE: &str = "Show the line of a control first.";

/// What someone set by hand.
#[derive(Clone, Copy)]
struct Hand {
    value: f32,
    at: Instant,
}

/// How people know a control.
pub(super) struct About {
    pub name: String,
    /// The track, and the effect or the pad.
    owner: String,
    scale: Scale,
    /// What the song stores.
    pub rest: f32,
    color: u8,
    pub read: Read,
}

#[derive(Default)]
pub(super) struct Automation {
    open: bool,
    view: View,
    cycle: Cycle,
    /// The control that was touched last, whether it has a line or not.
    touched: Option<Target>,
    /// Lines that stay in view. Like all of this, they are no part of the song.
    pinned: Vec<Target>,
    hands: BTreeMap<Target, Hand>,
    /// "Resume when I let go".
    lets_go: bool,
    copied: Option<Copied>,
    /// The song may have changed since its lines were last read.
    pub stale: bool,
    /// What the lanes show may have changed for another reason.
    lanes_stale: bool,
    /// Every line as the engine plays it.
    lines: BTreeMap<Target, Playable>,
    /// Some control had a mark when they were last shown.
    marked: bool,
    /// Where the song would start to play, as the sound was last told.
    start: Option<i64>,
    /// When the song stopped, while the sound rings out.
    stopped: Option<Instant>,
    /// The place whose values are heard.
    heard_at: i64,
    /// What each kind of device says about itself.
    kinds: BTreeMap<String, Option<Arc<DeviceDescriptor>>>,
}

impl Automation {
    pub fn load(folder: Option<&Path>) -> Self {
        Self {
            lets_go: lets_go_file::load(folder),
            stale: true,
            ..Self::default()
        }
    }

    /// Another song opens. What was copied stays, as copied clips do.
    pub fn restart(&mut self) {
        self.hands.clear();
        self.pinned.clear();
        self.touched = None;
        self.start = None;
        self.stopped = None;
        self.heard_at = 0;
        (self.stale, self.lanes_stale) = (true, true);
    }

    /// The value that a control has now, unless it is just the one that the song stores.
    fn heard(&self, target: Target) -> Option<f32> {
        let hand = self.hands.get(&target).map(|hand| hand.value);
        hand.or_else(|| Some(self.lines.get(&target)?.at(place(self.heard_at))))
    }

    pub(super) fn moves(&self, target: Target) -> Moves {
        if self.hands.contains_key(&target) {
            Moves::Paused
        } else if self.lines.contains_key(&target) {
            Moves::Line
        } else {
            Moves::No
        }
    }

    fn device(&mut self, kind: &str) -> Option<Arc<DeviceDescriptor>> {
        if let Some(known) = self.kinds.get(kind) {
            return known.clone();
        }
        let device = fq_devices::create(kind);
        let about = device.map(|device| device.descriptor());
        self.kinds.insert(kind.to_owned(), about.clone());
        about
    }
}

/// Adds the list of the controls whose lines wait, and the button that resumes them all.
pub(super) fn add_resume(tree: &mut Tree, root: WidgetId) -> [WidgetId; 2] {
    let [list, button] = shell::RESUME_WIDTHS;
    let about = "Controls that you moved by hand. Their automation waits until you resume it.";
    let menu = MenuButton::new("Paused", Vec::new()).width(list);
    let menu = tree.add(root, menu.about(about));
    let all = Button::new("Resume").width(button);
    [
        menu,
        tree.add(root, all.about("Lets automation move every control again.")),
    ]
}

/// A widget shows a pan as -100 to 100.
fn on_widget(target: Target) -> f32 {
    match target {
        Target {
            owner: Owner::Track(_) | Owner::Pad(_),
            control: PAN,
        } => 100.0,
        _ => 1.0,
    }
}

fn read_mix(control: ControlId) -> Read {
    if control == PAN {
        Rc::new(|pan| crate::pad_card::pan_words(f64::from(pan) * 100.0))
    } else {
        Rc::new(|db| control::shown(db.into(), "dB", true))
    }
}

fn read_device(parameter: &ParameterDescriptor) -> Read {
    let names: Vec<String> = match &parameter.kind {
        ParameterKind::Number { .. } => {
            let words = control::with_unit(parameter);
            return Rc::new(move |value| words(value.into()));
        }
        ParameterKind::Choice { names, .. } => names.iter().map(ToString::to_string).collect(),
        ParameterKind::Switch { .. } => vec!["Off".into(), "On".into()],
    };
    Rc::new(move |value| {
        let name = names.get(value.round().max(0.0) as usize);
        name.cloned().unwrap_or_default()
    })
}

impl<O: Output> Studio<O> {
    fn lines(&self) -> &Area {
        &self.tracks.list.lines
    }

    /// Every control that shows, with its address.
    pub(super) fn automation_controls(&self) -> Vec<(WidgetId, Target)> {
        let song = self.history.song();
        let mut found = self
            .sound_panel
            .automation_controls(song, self.tracks.chosen);
        let mix = |control, place| {
            let (track, _) = song.tracks().nth(place)?;
            Some(Target::new(Owner::Track(track), control))
        };
        found.extend(self.mixer.knob_controls().filter_map(|(id, what, place)| {
            let control = match what {
                crate::knobs::Target::TrackVolume => VOLUME,
                crate::knobs::Target::TrackPan => PAN,
                _ => return None,
            };
            Some((id, mix(control, place?)?))
        }));
        let rows = self.tracks.list.knob_controls();
        found.extend(rows.filter_map(|(id, place)| Some((id, mix(VOLUME, place)?))));
        found
    }

    /// The address of the control that this widget shows.
    pub(super) fn automation_target(&self, widget: WidgetId) -> Option<Target> {
        let controls = self.automation_controls();
        let (_, target) = controls.into_iter().find(|(id, _)| *id == widget)?;
        Some(target)
    }

    /// `None` if the control is not in the song, or not in this version of the app.
    pub(super) fn about(&mut self, target: Target) -> Option<About> {
        let song = self.history.song();
        let track = song.track_with(target.owner)?;
        let track = song.track(track)?;
        let owner = short_name(track.info());
        let color = track.info().color;
        let mix = |owner, volume_db: f32, pan: f32| {
            let (name, rest) = match target.control {
                VOLUME => ("Volume", volume_db),
                _ => ("Pan", pan),
            };
            Some(About {
                name: name.into(),
                owner,
                scale: mix_scale(target.control)?,
                rest,
                color,
                read: read_mix(target.control),
            })
        };
        let pad_owner = |id: PadId| {
            let pad = song.pad(id)?;
            Some(format!("{owner}, {}", pad.info().name))
        };
        let device = match target.owner {
            Owner::Track(_) => {
                let TrackInfo { volume_db, pan, .. } = *track.info();
                return mix(owner, volume_db, pan);
            }
            Owner::Pad(id) => {
                let info = song.pad(id)?.info();
                return mix(pad_owner(id)?, info.volume_db, info.pan);
            }
            Owner::Device(device) => device,
        };
        let (kind, stored, owner, is_effect) = if let Some(effect) = song.effect(device) {
            let pad = track
                .pads()
                .find(|(_, pad)| pad.effects().any(|(id, _)| id == device));
            let owner = pad.map_or(Some(owner.clone()), |(id, _)| pad_owner(id))?;
            (effect.kind().to_owned(), effect.sound(), owner, true)
        } else if track.instrument().0 == device {
            (track.kind().to_owned(), track.instrument().1, owner, false)
        } else {
            let mut pads = track.pads();
            let (id, pad) = pads.find(|(_, pad)| pad.instrument().0 == device)?;
            (
                pad.kind().to_owned(),
                pad.instrument().1,
                pad_owner(id)?,
                false,
            )
        };
        let value = stored.control(target.control);
        let about = self.automation.device(&kind)?;
        let mut parameters = about.parameters.iter();
        let parameter = parameters.find(|parameter| parameter.id.0 == target.control.0)?;
        let value = value.and_then(|value| parameter.limit(value));
        Some(About {
            name: parameter.name.to_string(),
            owner: match is_effect {
                true => format!("{owner}, {}", about.name),
                false => owner,
            },
            scale: Scale::of(&parameter.kind),
            rest: value.unwrap_or(parameter.default_value()),
            color,
            read: read_device(parameter),
        })
    }

    /// The control under the pointer, or the one that has the keyboard, is the one that was
    /// touched last.
    pub(super) fn follow_touch(&mut self, event: &Event) {
        let widget = match *event {
            Event::PointerDown { point, .. } => self.tree.hit_test(point),
            Event::KeyDown { .. } => self.tree.focused(),
            _ => None,
        };
        if let Some(target) = widget.and_then(|id| self.automation_target(id)) {
            self.touch(target);
        }
    }

    pub(super) fn touch(&mut self, target: Target) {
        if self.automation.touched == Some(target) {
            return;
        }
        self.automation.touched = Some(target);
        self.automation.lanes_stale = true;
        self.choose_lane(target);
    }

    fn choose_lane(&mut self, target: Target) {
        self.tracks.list.lines.lanes(&mut self.tree).choose(target);
    }

    /// Takes a control by hand, if a line moves it. That line waits from now on, and the song
    /// stays as it is. Returns whether it has a line.
    pub(super) fn grab(&mut self, target: Target, value: f32) -> bool {
        self.touch(target);
        if self.song().line(target).is_none() {
            return false;
        }
        let at = self.playing_time();
        let hand = Hand { value, at };
        self.automation.hands.insert(target, hand);
        self.send_hands();
        true
    }

    fn send_hands(&mut self) {
        self.automation.lanes_stale = true;
        let hands = self.automation.hands.iter();
        let hands: Hands = hands.map(|(target, hand)| (*target, hand.value)).collect();
        self.sound.set_hands(hands, self.history.song());
    }

    /// Takes the control of this widget by hand, if an action of it gives it a value.
    pub(super) fn grab_widget(&mut self, id: WidgetId, action: &Action) -> bool {
        let value = match *action {
            Action::ValueChanged(value) => value as f32,
            Action::Chosen(item) => item as f32,
            _ => return false,
        };
        let Some(target) = self.automation_target(id) else {
            return false;
        };
        self.grab(target, value / on_widget(target))
    }

    /// The same for the volume or the pan of the track at this place.
    pub(super) fn grab_mix(&mut self, place: usize, control: ControlId, value: f32) -> bool {
        let Some(track) = self.track_at(place) else {
            return false;
        };
        self.grab(Target::new(Owner::Track(track), control), value)
    }

    /// Takes controls by hand that something else than their own widget moves, such as a
    /// picture. Returns the edits that are left. A preset is no such move.
    pub(super) fn grab_edits(&mut self, edits: Vec<Command>) -> Vec<Command> {
        let is_preset = |edit: &Command| matches!(edit, Command::SetPreset(..));
        if edits.iter().any(is_preset) {
            return edits;
        }
        edits
            .into_iter()
            .filter(|edit| {
                let Command::SetControl(device, control, value) = *edit else {
                    return true;
                };
                let target = Target::device(device, control);
                if self.song().line(target).is_none() {
                    self.touch(target);
                    return true;
                }
                let Some(usual) = self.usual(target) else {
                    return true;
                };
                let value = value.unwrap_or(usual);
                let is_held = self.automation.hands.contains_key(&target);
                let stored = self.about(target).map(|about| about.rest);
                // One that changes nothing only asks for the value to be shown again.
                if is_held || stored != Some(value) {
                    self.grab(target, value);
                }
                false
            })
            .collect()
    }

    /// The value that a control of a device has if the song stores none.
    fn usual(&mut self, target: Target) -> Option<f32> {
        let Owner::Device(device) = target.owner else {
            return None;
        };
        let song = self.history.song();
        let track = song.track(song.track_with(target.owner)?)?;
        let pad = track.pads().find(|(_, pad)| pad.instrument().0 == device);
        let kind = match (song.effect(device), pad) {
            (Some(effect), _) => effect.kind(),
            (_, Some((_, pad))) => pad.kind(),
            _ => track.kind(),
        };
        let kind = kind.to_owned();
        let about = self.automation.device(&kind)?;
        let mut parameters = about.parameters.iter();
        let parameter = parameters.find(|parameter| parameter.id.0 == target.control.0)?;
        Some(parameter.default_value())
    }

    /// Lets the line of one control go on, or of all.
    pub(super) fn resume(&mut self, target: Option<Target>) {
        match target {
            Some(target) => drop(self.automation.hands.remove(&target)),
            None => self.automation.hands.clear(),
        }
        self.send_hands();
    }

    /// Lets lines go on whose controls were let go of, if that was asked for.
    fn let_go(&mut self) {
        if !self.automation.lets_go || self.pressed || self.automation.hands.is_empty() {
            return;
        }
        let now = self.playing_time();
        let before = self.automation.hands.len();
        let wait = |hand: &Hand| now.duration_since(hand.at) < LET_GO;
        self.automation.hands.retain(|_, hand| wait(hand));
        if self.automation.hands.len() != before {
            self.send_hands();
        }
    }

    /// When controls next move without the song.
    pub(super) fn controls_move_in(&self) -> Option<Duration> {
        let now = self.playing_time();
        let stopped = self.automation.stopped;
        let stopped = stopped.filter(|_| !self.automation.lines.is_empty());
        let rests = stopped.map(|at| RING_OUT.saturating_sub(now.duration_since(at)));
        rests.into_iter().chain(self.resumes_in(now)).min()
    }

    fn resumes_in(&self, now: Instant) -> Option<Duration> {
        if !self.automation.lets_go || self.pressed {
            return None;
        }
        let hands = self.automation.hands.values();
        let left = hands.map(|hand| LET_GO.saturating_sub(now.duration_since(hand.at)));
        left.min()
    }

    /// What to say while lines wait.
    pub(super) fn paused_text(&mut self) -> Option<String> {
        let first = *self.automation.hands.keys().next()?;
        let more = self.automation.hands.len() - 1;
        let name = self.full_name(first)?;
        Some(match more {
            0 => format!("Paused by hand: {name}."),
            _ => format!("Paused by hand: {name}, and {more} more."),
        })
    }

    /// Such as "Cutoff on Bass".
    fn full_name(&mut self, target: Target) -> Option<String> {
        let About { name, owner, .. } = self.about(target)?;
        Some(format!("{name} on {owner}"))
    }

    /// Makes the lanes, the marks and the values of controls agree with the song and with what
    /// plays. Returns whether anything changed.
    pub(super) fn show_automation(&mut self) -> bool {
        if std::mem::take(&mut self.automation.stale) {
            self.read_lines();
            self.automation.lanes_stale = true;
        }
        self.let_go();
        if let Some(at) = self.playing_at() {
            self.automation.heard_at = at;
            self.automation.stopped = Some(self.playing_time());
        } else if !self.automation.lines.is_empty() {
            let now = self.playing_time();
            let stopped = self.automation.stopped;
            let rung_out = stopped.is_some_and(|at| now.duration_since(at) >= RING_OUT);
            if rung_out {
                self.automation.stopped = None;
            }
            let start = self.start_place();
            if rung_out || self.automation.start != Some(start) {
                self.automation.start = Some(start);
                self.automation.heard_at = start;
                self.sound.set_rest(start);
            }
        }
        let mut changed = self.show_moves();
        if std::mem::take(&mut self.automation.lanes_stale) {
            self.show_resume();
            changed = true;
            if self.automation.open {
                self.show_lanes_of_lines();
            }
        }
        if self.automation.open {
            let has_line = self.lane().is_some_and(|lane| !lane.points.is_empty());
            let copied = self.automation.copied.is_some();
            let area = &self.tracks.list.lines;
            area.show_edits(&mut self.tree, has_line, copied);
        }
        changed
    }

    /// Takes in the lines of the song as it is now. What was set by hand on a control whose
    /// line has gone goes with it.
    fn read_lines(&mut self) {
        let all: Vec<(Target, Line)> = {
            let lines = self.song().all_lines();
            lines.map(|(target, line)| (target, line.clone())).collect()
        };
        let mut lines = BTreeMap::new();
        for (target, line) in all {
            let scale = self.about(target).map(|about| about.scale);
            if let (Entry::Vacant(place), Some(line)) = (
                lines.entry(target),
                scale.and_then(|scale| playable(&line, scale)),
            ) {
                place.insert(line);
            }
        }
        self.automation.lines = lines;
        let before = self.automation.hands.len();
        let Automation { hands, lines, .. } = &mut self.automation;
        hands.retain(|target, _| lines.contains_key(target));
        if hands.len() != before {
            self.send_hands();
        }
    }

    /// Shows which controls a line moves, and the value of each of those.
    fn show_moves(&mut self) -> bool {
        let any = !self.automation.lines.is_empty();
        if !any && !self.automation.marked {
            return false;
        }
        self.automation.marked = any;
        let mut changed = false;
        for (id, target) in self.automation_controls() {
            let moves = self.automation.moves(target);
            // It must not slip away from the hand that is about to move it.
            let is_held =
                self.pressed && moves == Moves::Line && self.automation.touched == Some(target);
            let value = self.automation.heard(target).filter(|_| !is_held);
            let value = value.map(|value| f64::from(value * on_widget(target)));
            if let Some(turn) = self.tree.turn(id) {
                changed |= turn.set_moves(moves);
                changed |= value.is_some_and(|value| turn.show(value));
            } else if let Some(menu) = self.tree.get_mut::<MenuButton>(id) {
                changed |= menu.set_moves(moves);
                let item = value.map(|value| value.round().max(0.0) as usize);
                if item.is_some() && item != menu.chosen() {
                    menu.set_chosen(item);
                    changed = true;
                }
            }
        }
        changed
    }

    /// Shows how many lines wait, and which.
    fn show_resume(&mut self) {
        let waiting: Vec<_> = self.automation.hands.keys().copied().collect();
        let names: Vec<_> = waiting
            .iter()
            .map(|target| self.full_name(*target).unwrap_or_default())
            .collect();
        let mut items: Vec<_> = names.iter().map(|name| MenuItem::new(&**name)).collect();
        let lets_go = self.automation.lets_go;
        let item = MenuItem::new("Resume when I let go").ticked(lets_go);
        items.push(item.line_above());
        let menu = self.tree.get_mut::<MenuButton>(self.ids.resume[0]);
        let menu = menu.expect("this widget is a menu");
        menu.set_label(format!("{} paused", waiting.len()));
        replace_items(menu, items);
        self.shell().set_paused(!waiting.is_empty());
    }

    fn show_lanes_of_lines(&mut self) {
        let Automation {
            view,
            pinned,
            touched,
            ..
        } = &self.automation;
        let mut targets = pinned.clone();
        match view {
            View::Touched => {
                if let Some(touched) = touched.filter(|target| !targets.contains(target)) {
                    targets.insert(0, touched);
                }
            }
            View::All => targets = self.song().all_lines().map(|(target, _)| target).collect(),
            View::Moving => {
                let lines = self.song().all_lines().filter(|(_, line)| line.moves());
                targets = lines.map(|(target, _)| target).collect();
            }
        }
        let lanes: Vec<Shown> = targets
            .into_iter()
            .filter_map(|target| {
                let About {
                    name,
                    owner,
                    scale,
                    rest,
                    color,
                    read,
                } = self.about(target)?;
                let line = self.song().line(target);
                Some(Shown {
                    target,
                    name,
                    owner,
                    scale,
                    points: line.map_or(Vec::new(), |line| line.points().to_vec()),
                    rest,
                    hand: self.automation.hands.get(&target).map(|hand| hand.value),
                    color,
                    pinned: self.automation.pinned.contains(&target),
                    read,
                })
            })
            .collect();
        self.tracks.list.lines.show(&mut self.tree, lanes);
    }

    /// The line that keys and menus act on.
    fn lane(&mut self) -> Option<Shown> {
        let lanes = self.tracks.list.lines.lanes(&mut self.tree);
        lanes.chosen().filter(|_| self.automation.open).cloned()
    }

    fn open_lines(&mut self, open: bool) {
        self.automation.open = open;
        self.automation.lanes_stale = true;
        if open && self.automation.touched.is_none() {
            // Something to draw on, before anything was touched.
            let track = Owner::Track(self.tracks.chosen);
            self.automation.touched = Some(Target::new(track, VOLUME));
        }
        self.tracks.list.lines.set_open(&mut self.tree, open);
        if open && self.shell().is_expanded() {
            self.set_expanded(false);
        }
    }

    /// Shows the line of the control that this widget has, and gives it the keyboard.
    pub(super) fn show_control(&mut self, widget: WidgetId) {
        let Some(target) = self.automation_target(widget) else {
            return;
        };
        self.automation.touched = Some(target);
        let has_line = self.song().line(target).is_some();
        if self.automation.view != View::Touched && !has_line {
            self.choose_view(View::Touched);
        }
        self.open_lines(true);
        self.show_lanes_of_lines();
        self.choose_lane(target);
        self.tracks.to_focus = Some(self.lines().lanes);
    }

    fn choose_view(&mut self, view: View) {
        self.automation.view = view;
        self.automation.lanes_stale = true;
        self.tracks.list.lines.show_view(&mut self.tree, view);
        if view == View::Moving && !self.song().all_lines().any(|(_, line)| line.moves()) {
            self.note_message = Some("No line changes anything yet.".into());
        }
    }

    /// What a button or a menu about lines asks for.
    pub(super) fn line_meaning(&self, id: WidgetId, action: &Action) -> Option<ActionId> {
        let what = match *action {
            Action::Pressed if self.lines().is_show_button(id) => Do::Toggle,
            Action::Pressed if id == self.ids.resume[1] => Do::Resume,
            Action::Chosen(item) => match self.lines().chosen(id, item)? {
                Chosen::View(view) => Do::View(view),
                Chosen::Shape(shape) => Do::Shape(shape),
                Chosen::Cycle(cycle) => Do::Cycle(cycle),
                Chosen::Edit(edit) => Do::Edit(edit),
            },
            _ => return None,
        };
        Some(ActionId::Automation(what))
    }

    /// Resumes the line that was chosen from the list of those that wait. Returns whether the
    /// action was about that list.
    pub(super) fn follow_paused(
        &mut self,
        id: WidgetId,
        action: &Action,
        event: &Event,
        text: &mut TextSystem,
    ) -> bool {
        let Action::Chosen(item) = *action else {
            return false;
        };
        if id != self.ids.resume[0] {
            return false;
        }
        match self.automation.hands.keys().nth(item).copied() {
            Some(target) => self.resume(Some(target)),
            None => self.toggle_lets_go(),
        }
        self.free_space(event, text);
        true
    }

    fn toggle_lets_go(&mut self) {
        self.automation.lets_go = !self.automation.lets_go;
        self.automation.lanes_stale = true;
        lets_go_file::save(self.folder.as_deref(), self.automation.lets_go);
        let on = match self.automation.lets_go {
            true => "Automation resumes when you let go of a control.",
            false => "Automation waits until you resume it.",
        };
        self.note_message = Some(on.into());
    }

    /// Does what was asked for in the lanes. Returns whether to draw again.
    pub(super) fn follow_lanes(&mut self) -> bool {
        let asked = self.tracks.list.lines.lanes(&mut self.tree).take_asked();
        let any = !asked.is_empty();
        for asked in asked {
            match asked {
                Asked::Edit(target, points) => self.edit_line(target, points),
                Asked::Pin(target) => self.pin(target),
                Asked::Resume(target) => self.resume(Some(target)),
                Asked::Cursor(at) => self.move_cursor(at),
            }
        }
        any
    }

    fn pin(&mut self, target: Target) {
        let pinned = &mut self.automation.pinned;
        match pinned.iter().position(|other| *other == target) {
            Some(place) => drop(pinned.remove(place)),
            None => pinned.push(target),
        }
        self.automation.lanes_stale = true;
    }

    /// Gives a line these points, or takes it away if there are none.
    fn edit_line(&mut self, target: Target, new: Vec<Point>) {
        let line = self.song().line(target);
        let old = line.map_or(Vec::new(), |line| line.points().to_vec());
        let Some(command) = edits::change(target, &old, new) else {
            return;
        };
        if let Err(error) = self.history.apply(command) {
            self.note_message = Some(format!("That was not done, because {error}."));
        }
        self.show_song();
        // So that the next key sees it.
        self.show_automation();
    }

    /// What Copy, Paste and the like mean while a line has the keyboard.
    pub(super) fn line_with_keys(&mut self, action: ActionId) -> Option<LineKeys> {
        let ActionId::Note(action) = action else {
            return None;
        };
        let focused = match self.shell().is_finder_open() {
            true => self.finding.back,
            false => self.tree.focused(),
        };
        if !self.automation.open || focused != Some(self.lines().lanes) {
            return None;
        }
        Some(match action {
            NoteAction::ChooseAll => LineKeys::Edit(Edit::SelectAll),
            NoteAction::Copy => LineKeys::Edit(Edit::Copy),
            NoteAction::Paste => LineKeys::Edit(Edit::Paste),
            NoteAction::Cut => LineKeys::Cut,
            NoteAction::Delete => LineKeys::Delete,
            _ => return None,
        })
    }

    pub(super) fn do_to_line(&mut self, what: LineKeys) {
        if let LineKeys::Edit(edit) = what {
            return self.automate(Do::Edit(edit));
        }
        let Some(lane) = self.lane() else { return };
        if what == LineKeys::Cut {
            self.automate(Do::Edit(Edit::Copy));
        }
        let Some(range) = self.chosen_range() else {
            return;
        };
        self.history.end_step();
        self.edit_line(lane.target, edits::removed(&lane.points, &range));
        self.history.end_step();
    }

    /// The chosen part of the line that keys act on.
    fn chosen_range(&mut self) -> Option<Range<i64>> {
        self.tracks.list.lines.lanes(&mut self.tree).range()
    }

    pub(super) fn automation_name(&self, what: Do) -> String {
        let either = |now, on: &str, off: &str| if now { on } else { off }.to_owned();
        match what {
            Do::Toggle => either(self.automation.open, "Hide automation", "Show automation"),
            Do::ShowControl => "Show automation of the control".into(),
            Do::Pin => {
                let touched = self.automation.touched;
                let pinned = touched.is_some_and(|t| self.automation.pinned.contains(&t));
                either(pinned, "Unpin the line", "Pin the line")
            }
            Do::Resume => "Resume automation".into(),
            Do::LetGo => either(
                self.automation.lets_go,
                "Resume automation only when I ask",
                "Resume automation when I let go",
            ),
            Do::View(view) => format!("Automation: {}", view.name().to_lowercase()),
            Do::Shape(shape) => format!("Fill the line: {}", shape.name().to_lowercase()),
            Do::Cycle(cycle) => format!("Shapes: {}", cycle.name().to_lowercase()),
            Do::Edit(edit) => edit.name().into(),
        }
    }

    pub(super) fn why_not_automate(&mut self, what: Do) -> Option<&'static str> {
        let (can, why) = match what {
            Do::Toggle | Do::LetGo | Do::View(_) | Do::Cycle(_) => return None,
            Do::ShowControl => {
                let focused = match self.shell().is_finder_open() {
                    true => self.finding.back,
                    false => self.tree.focused(),
                };
                let target = focused.and_then(|id| self.automation_target(id));
                (target.is_some(), "Choose a control first.")
            }
            Do::Resume => (
                !self.automation.hands.is_empty(),
                "No automation is paused.",
            ),
            Do::Pin | Do::Shape(_) => (self.lane().is_some(), NO_LINE),
            Do::Edit(Edit::Paste) => {
                let copied = self.automation.copied.is_some();
                match self.lane() {
                    Some(_) => (copied, "Copy a line first."),
                    None => (false, NO_LINE),
                }
            }
            Do::Edit(_) => match self.lane() {
                Some(lane) => (!lane.points.is_empty(), "This control has no line yet."),
                None => (false, NO_LINE),
            },
        };
        (!can).then_some(why)
    }

    pub(super) fn automate(&mut self, what: Do) {
        if self.why_not_automate(what).is_some() {
            return;
        }
        match what {
            Do::Toggle => {
                self.open_lines(!self.automation.open);
                if self.automation.open {
                    self.tracks.to_focus = Some(self.lines().lanes);
                }
            }
            Do::ShowControl => {
                let focused = match self.shell().is_finder_open() {
                    true => self.finding.back,
                    false => self.tree.focused(),
                };
                if let Some(id) = focused {
                    self.show_control(id);
                }
            }
            Do::Pin => {
                if let Some(lane) = self.lane() {
                    self.pin(lane.target);
                }
            }
            Do::Resume => self.resume(None),
            Do::LetGo => self.toggle_lets_go(),
            Do::View(view) => self.choose_view(view),
            Do::Cycle(cycle) => {
                self.automation.cycle = cycle;
                self.tracks.list.lines.show_cycle(&mut self.tree, cycle);
            }
            Do::Shape(shape) => self.fill(shape),
            Do::Edit(edit) => self.change_line(edit),
        }
    }

    /// Fills the chosen part of the line with a shape, or the bar at the cursor.
    fn fill(&mut self, shape: Shape) {
        let Some(lane) = self.lane() else { return };
        let Shown {
            target,
            scale,
            rest,
            ref points,
            ..
        } = lane;
        // One point is not a part.
        let range = self
            .chosen_range()
            .filter(|range| range.end - range.start > 1);
        let range = range.unwrap_or_else(|| {
            let here = self.tracks.list.timeline().here();
            let start = here - here % bar_start(1);
            start..(start + bar_start(1)).min(Song::LONGEST)
        });
        let up = |value: f32| scale.along(value);
        let held = points[edits::inside(points, &range)].iter();
        let ends = [range.start, range.end - 1].map(|at| edits::value_at(points, scale, rest, at));
        let heights = held.map(|point| up(point.value)).chain(ends.map(up));
        let (low, high) = heights.fold((1.0_f64, 0.0_f64), |(low, high), up| {
            (low.min(up), high.max(up))
        });
        let height = if high - low > 0.01 {
            (low, high)
        } else if target.control == VOLUME && !matches!(target.owner, Owner::Device(_)) {
            // Never louder than it was.
            (0.0, up(rest).max(0.01))
        } else {
            (0.0, 1.0)
        };
        let new = edits::shape(shape, self.automation.cycle, &range, scale, height);
        let new = edits::filled(points, scale, rest, &range, &new);
        self.history.end_step();
        self.edit_line(target, new);
        self.history.end_step();
        let lanes = self.tracks.list.lines.lanes(&mut self.tree);
        lanes.set_range(Some(range));
    }

    fn change_line(&mut self, edit: Edit) {
        let Some(lane) = self.lane() else { return };
        let Shown {
            target,
            scale,
            rest,
            ref points,
            ..
        } = lane;
        let whole = points.last().map_or(0..1, |last| 0..last.tick + 1);
        let chosen = self.chosen_range();
        // One point is not a part.
        let part = chosen
            .clone()
            .filter(|range| edits::inside(points, range).len() > 1);
        let new = match edit {
            Edit::Copy => {
                self.automation.copied = Copied::new(points, scale, part.as_ref());
                self.note_message = Some(match part {
                    Some(_) => "Copied that part of the line.".into(),
                    None => "Copied the line. Choose another control to paste it on.".into(),
                });
                return;
            }
            Edit::SelectAll => {
                let first = points.first().map_or(0, |first| first.tick);
                let lanes = self.tracks.list.lines.lanes(&mut self.tree);
                lanes.set_range(Some(first..whole.end));
                return;
            }
            Edit::Paste => {
                let here = self.tracks.list.timeline().here();
                let at = chosen.map_or(here, |range| range.start);
                let Some(copied) = &self.automation.copied else {
                    return;
                };
                copied.pasted(points, scale, rest, at)
            }
            Edit::Hold => edits::held(points, &chosen.unwrap_or(whole)),
            Edit::Longer | Edit::Shorter => {
                let range = part.unwrap_or(whole);
                let length = range.end - range.start;
                let length = match edit {
                    Edit::Longer => length * 2,
                    _ => length / 2,
                };
                let to = range.start..range.start + length.max(1);
                if to.end > Song::LONGEST {
                    self.note_message = Some("The song cannot be that long.".into());
                    return;
                }
                let lanes = self.tracks.list.lines.lanes(&mut self.tree);
                if lanes.range().is_some() {
                    lanes.set_range(Some(to.clone()));
                }
                edits::stretched(points, &range, &to)
            }
            Edit::Clear => Vec::new(),
        };
        self.history.end_step();
        self.edit_line(target, new);
        self.history.end_step();
    }
}

/// What a key that usually means notes does to a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LineKeys {
    Edit(Edit),
    Cut,
    Delete,
}
