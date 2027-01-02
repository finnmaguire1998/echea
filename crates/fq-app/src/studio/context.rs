//! The menu of what was right-clicked: a clip, a track, an empty place, a note, a drum hit, an
//! effect or a sound. Opening it never changes the song. Each item does what its button or
//! shortcut does.

use crate::part_export::Held;
use std::borrow::Cow;

use fq_devices::drum_kit;
use fq_model::Key as SongKey;
use fq_model::{
    ChordKind, ClipId, ClipTimes, DeviceId, NoteId, Scale, Song, Spread, Track, TrackId,
};
use fq_time::bar_start;
use fq_ui::{
    menu::{MenuButton, MenuItem},
    tree::WidgetId,
};

use super::{dials::Dial, in_key::PlayMode, played_by::Pick, *};
use crate::{
    dial_value,
    effect_row::{self, Request as AskedOfRow},
    instruments::{Item as Sound, Request as AskedOfPanel},
    knobs::Kind,
    knobs::Target,
    piano_roll::{ChordChange, Pointed, RowChoice},
    track_list::{self, Choice, INSTRUMENTS, TrackPointed},
};

/// What the menu is about, by id, because the song can change while it is open.
pub(super) enum Subject {
    /// The clip under the pointer, and every clip that the menu is about.
    Clips {
        under: ClipId,
        ids: Vec<ClipId>,
        at: i64,
    },
    /// An empty part of a track.
    Space {
        track: TrackId,
        at: i64,
    },
    /// Below the last track.
    Below,
    Track(TrackId),
    /// The card of an effect.
    Effect(DeviceId),
    /// A sound in the Instruments panel.
    Sound(Sound),
    /// The name of a drum row on the step grid.
    Row {
        clip: ClipId,
        pitch: u8,
    },
    /// Keys suggested for the song. With a way to play, that starts once one is chosen.
    Keys(Option<PlayMode>),
    /// The notes of a chord, by their names.
    Chord(Vec<NoteId>),
    /// Notes, or with `steps` the hits of the step grid.
    /// The keyboards that can play a track.
    PlayedBy(TrackId),
    /// A dial or a slider, which a knob can be linked to. `place` is that of its track, if
    /// it is about one.
    Knob {
        widget: WidgetId,
        target: Target,
        place: Option<usize>,
    },
    /// Notes, or with `steps` the hits of the step grid.
    Notes {
        clip: ClipId,
        ids: Vec<NoteId>,
        under: NoteId,
        tick: i64,
        steps: bool,
    },
}

/// What an item does.
#[derive(Clone, Copy, PartialEq)]
enum Does {
    OpenNotes,
    /// A sound file of the track, or of the chosen parts of one.
    ExportPart,
    Clips(NoteAction),
    Split,
    Lock,
    Loop,
    AddClip,
    PasteHere,
    AddTrack(&'static str),
    AddSound,
    AddPlayed,
    FindFile,
    Rename,
    Mute,
    Change(Choice),
    Notes(NoteAction),
    CutInTwo,
    Row(RowChoice),
    Effect(effect_row::Choice),
    PasteEffect,
    HearSound,
    UseSound,
    AddAsTrack,
    ForNewTracks,
    UsualForNewTracks,
    /// Sets the song's key, and then perhaps plays in it.
    SetKey(SongKey, Option<PlayMode>),
    /// Only says something.
    Nothing,
    Chord(ChordChange),
    ConnectKnob,
    DisconnectKnob,
    CopyValue,
    PasteValue,
    UsualValue,
    KnobKind(Kind),
    /// A heading, which does nothing.
    Heading,
    /// Opens the menu of keyboards.
    ChooseKeyboard,
    /// An item of that menu. `None` for a name, which picks nothing.
    Keyboard(Option<Pick>),
}

#[derive(Default)]
pub(super) struct Context {
    /// What the timeline was right-clicked on, until the menu opens.
    pub clicked: Option<Subject>,
    /// What the open menu is about, and what its items do.
    open: Option<(Subject, Vec<Does>)>,
    /// The dial or slider that was right-clicked, if the open menu is also about what it is
    /// part of.
    knob: Option<Subject>,
    /// The menu gets the keyboard once it has been laid out.
    to_menu: bool,
    /// The menu of a sound was opened by key, so the keyboard goes back to the list.
    by_key: bool,
}

/// The items of a menu as it is put together.
#[derive(Default)]
struct Items {
    items: Vec<Item>,
    line: bool,
}

struct Item {
    name: Cow<'static, str>,
    does: Does,
    /// Its shortcut is shown, if it has one.
    action: Option<ActionId>,
    can: bool,
    line_above: bool,
    ticked: bool,
}

impl Items {
    /// A separator above whatever comes next.
    fn line(&mut self) {
        self.line = true;
    }

    fn add(
        &mut self,
        name: impl Into<Cow<'static, str>>,
        does: Does,
        action: Option<ActionId>,
        can: bool,
    ) {
        self.items.push(Item {
            name: name.into(),
            does,
            action,
            can,
            line_above: std::mem::take(&mut self.line),
            ticked: false,
        });
    }

    /// Puts a tick beside the item that was added last.
    fn tick(&mut self, ticked: bool) {
        if let Some(item) = self.items.last_mut() {
            item.ticked = ticked;
        }
    }

    fn note(&mut self, name: &'static str, action: NoteAction, can: bool) {
        self.add(name, Does::Notes(action), Some(ActionId::Note(action)), can);
    }

    fn clip(&mut self, name: &'static str, action: NoteAction) {
        self.add(
            name,
            Does::Clips(action),
            Some(ActionId::Note(action)),
            true,
        );
    }

    /// What the menu shows, and what each item does.
    fn finish(self, shortcuts: &Shortcuts) -> (Vec<MenuItem>, Vec<Does>) {
        let items = self.items.into_iter().map(|item| {
            let mut shown = MenuItem::new(item.name).ticked(item.ticked);
            if let Some(keys) = item.action.and_then(|action| shortcuts.keys(action)) {
                shown = shown.shortcut(keys.shown());
            }
            if !item.can {
                shown = shown.disabled();
            }
            if item.line_above {
                shown = shown.line_above();
            }
            (shown, item.does)
        });
        items.unzip()
    }
}

impl Context {
    /// The menu of keyboards for a track has just opened.
    pub fn open_keyboards(&mut self, track: TrackId, picks: Vec<Option<Pick>>) {
        let does = picks.into_iter().map(Does::Keyboard).collect();
        self.open = Some((Subject::PlayedBy(track), does));
        self.knob = None;
        self.to_menu = true;
        self.by_key = false;
    }

    /// Whether the menu of a sound is open.
    pub fn is_about_a_sound(&self) -> bool {
        matches!(self.open, Some((Subject::Sound(_), _)))
    }
}

impl<O: Output> Studio<O> {
    /// Shift and Enter on the list of sounds opens the menu of the one that the keyboard
    /// is at. Returns whether it did.
    pub(super) fn open_context_by_key(&mut self, event: &Event, text: &mut TextSystem) -> bool {
        let shift = Modifiers {
            shift: true,
            ..Modifiers::default()
        };
        if matches!(event, Event::KeyDown { key: Key::F10, modifiers, .. } if *modifiers == shift) {
            return self.open_row_menu_by_key(text);
        }
        let list = self.instruments.sound_list();
        if !matches!(event, Event::KeyDown { key: Key::Enter, modifiers, .. } if *modifiers == shift)
            || self.tree.focused() != Some(list)
        {
            return false;
        }
        let area = self.tree.rect(list);
        let [x, y] = self.instruments.pointed_at(&self.tree);
        let opened = self.open_context([area.x + x, area.y + y], true, text);
        self.context.by_key = opened;
        opened
    }

    /// Opens the menu of the drum row that the keyboard is on, beside its name.
    fn open_row_menu_by_key(&mut self, text: &mut TextSystem) -> bool {
        if self.tree.focused() != Some(self.ids.roll) {
            return false;
        }
        let area = self.tree.rect(self.ids.roll);
        let Some([x, y]) = self.roll().point_at_own_row(Size::new(area.w, area.h)) else {
            return false;
        };
        self.open_context([area.x + x, area.y + y], true, text)
    }

    /// Opens the menu of what was right-clicked, at the pointer, and returns whether it did.
    /// `used` is whether a widget used the click.
    pub(super) fn open_context(
        &mut self,
        point: [f32; 2],
        used: bool,
        text: &mut TextSystem,
    ) -> bool {
        // A drag carries on as if nothing had been clicked.
        if self.tree.is_dragging() {
            return false;
        }
        let mut knob = self.clicked_knob(point);
        let subject = self
            .context
            .clicked
            .take()
            .or_else(|| self.clicked_note())
            .or_else(|| self.clicked_row())
            .or_else(|| {
                self.instruments
                    .take_pointed(&mut self.tree)
                    .map(Subject::Sound)
            })
            .or_else(|| self.clicked_effect(point, used))
            .or_else(|| self.clicked_track(point, used));
        let Some(subject) = subject.or_else(|| knob.take()) else {
            return false;
        };
        self.choose_for_context(&subject, text);
        let (mut items, mut does) = self.context_items(&subject);
        if let Some(knob) = &knob {
            // A volume or a pan is that of its track, which the knob then follows.
            self.choose_for_context(knob, text);
            let (mut more, what) = self.context_items(knob);
            more[0] = more[0].clone().line_above();
            items.extend(more);
            does.extend(what);
        }
        self.context.knob = knob;
        self.open_menu(subject, items, does, point)
    }

    /// Opens the menu about something at a point. Returns whether there was anything to show.
    pub(super) fn show_context(&mut self, subject: Subject, point: [f32; 2]) -> bool {
        let (items, does) = self.context_items(&subject);
        self.context.knob = None;
        self.open_menu(subject, items, does, point)
    }

    fn open_menu(
        &mut self,
        subject: Subject,
        items: Vec<MenuItem>,
        does: Vec<Does>,
        point: [f32; 2],
    ) -> bool {
        if let Some(shell) = self.tree.get_mut::<Shell>(self.tree.root()) {
            shell.context_at = point;
        }
        let menu = self.tree.get_mut::<MenuButton>(self.ids.context);
        menu.expect("this widget is the menu").open_at(items);
        self.context.open = Some((subject, does));
        self.context.to_menu = true;
        self.context.by_key = false;
        true
    }

    /// Opens the menu of the chord whose name was clicked, or that "More" asked about.
    pub(super) fn open_chord_menu(&mut self) {
        let Some((ids, [x, y])) = self.roll().take_asked_chord() else {
            return;
        };
        let roll = self.tree.rect(self.ids.roll);
        self.show_context(Subject::Chord(ids), [roll.x + x, roll.y + y]);
    }

    fn clicked_note(&mut self) -> Option<Subject> {
        let Pointed {
            ids,
            under,
            tick,
            steps,
        } = self.roll().take_pointed()?;
        Some(Subject::Notes {
            clip: self.tracks.clip?,
            ids,
            under,
            tick,
            steps,
        })
    }

    fn clicked_row(&mut self) -> Option<Subject> {
        let pitch = self.roll().take_pointed_row()?;
        Some(Subject::Row {
            clip: self.tracks.clip?,
            pitch,
        })
    }

    /// The dial or slider under the pointer.
    fn clicked_knob(&mut self, point: [f32; 2]) -> Option<Subject> {
        let widget = self.tree.hit_test(point)?;
        let (target, place) = self.knob_target(widget)?;
        Some(Subject::Knob {
            widget,
            target,
            place,
        })
    }

    /// The effect whose card is under the pointer, unless what is there has a menu of its
    /// own.
    fn clicked_effect(&self, point: [f32; 2], used: bool) -> Option<Subject> {
        let hit = self.tree.hit_test(point).filter(|_| !used)?;
        let count = self.effect_ids().len();
        let place = (0..count).find(|place| {
            let card = self.sound_panel.card(*place);
            holds(&self.tree, card, hit)
        })?;
        self.effect_at(place).map(Subject::Effect)
    }

    fn clicked_track(&mut self, point: [f32; 2], used: bool) -> Option<Subject> {
        let hit = self.tree.hit_test(point).filter(|_| !used)?;
        match self.tracks.list.pointed(&self.tree, hit, point)? {
            TrackPointed::Track(place) => self.track_at(place).map(Subject::Track),
            TrackPointed::Below => Some(Subject::Below),
        }
    }

    /// What was clicked becomes chosen, unless it already is one of several that are.
    fn choose_for_context(&mut self, subject: &Subject, text: &mut TextSystem) {
        if let Subject::Knob {
            place: Some(place), ..
        } = subject
        {
            // A volume or a pan is that of the chosen track.
            self.choose_knob_track(*place);
        }
        if let Subject::Clips { under, .. } = subject {
            let chosen = self.tracks.list.timeline().selection();
            if !chosen.contains(under) {
                self.select_clips(Some(*under), vec![*under], text);
            }
        }
    }

    fn context_items(&mut self, subject: &Subject) -> (Vec<MenuItem>, Vec<Does>) {
        let mut menu = Items::default();
        match *subject {
            Subject::Clips { under, at, .. } => {
                let split = self.split_place(under, at).is_some();
                if self.song().sound_clip(under).is_some() {
                    menu.add("Open the wave", Does::OpenNotes, None, true);
                    if self.is_lost(under) {
                        menu.add(crate::wave_view::FIND, Does::FindFile, None, true);
                    }
                } else {
                    menu.add("Open notes", Does::OpenNotes, None, true);
                }
                menu.line();
                menu.clip("Cut", NoteAction::Cut);
                menu.clip("Copy", NoteAction::Copy);
                menu.clip("Duplicate", NoteAction::Duplicate);
                menu.line();
                let action = Some(ActionId::SplitClips);
                menu.add("Split here", Does::Split, action, split);
                let action = Some(ActionId::LoopClip);
                menu.add("Loop this clip", Does::Loop, action, true);
                menu.line();
                menu.add("Export as a sound file…", Does::ExportPart, None, true);
                menu.line();
                menu.clip("Delete", NoteAction::Delete);
                menu.line();
                let locked = self.all_locked(&self.clips_of_menu(subject));
                let lock = if locked { "Unlock" } else { "Lock" };
                menu.add(lock, Does::Lock, Some(ActionId::LockClips), true);
            }
            Subject::Space { track, .. } => {
                // A track of sound gets clips from files.
                if !self.song().track(track).is_some_and(Track::is_sound) {
                    menu.add("Add a clip here", Does::AddClip, None, true);
                }
                let paste = self.can_arrange(NoteAction::Paste).0;
                let action = Some(ActionId::Note(NoteAction::Paste));
                menu.add("Paste here", Does::PasteHere, action, paste);
            }
            Subject::Below => {
                let room = self.song().tracks().count() < Song::MOST_TRACKS;
                for (_, kind) in INSTRUMENTS {
                    let name = if kind == drum_kit::ID {
                        "Add a drum track"
                    } else if kind == Track::SYNTH {
                        "Add a synth track"
                    } else {
                        "Add a track"
                    };
                    let action = Some(ActionId::AddTrack(kind));
                    menu.add(name, Does::AddTrack(kind), action, room);
                }
                let action = Some(ActionId::AddSound);
                menu.add(track_list::SOUND_FILE, Does::AddSound, action, room);
                let action = Some(ActionId::AddPlayed);
                menu.add(track_list::PLAYED_FILE, Does::AddPlayed, action, room);
            }
            Subject::Track(id) => {
                let count = self.song().tracks().count();
                let place = self.place_of_track(id).unwrap_or(0);
                let muted = self.song().track(id).is_some_and(|t| t.info().muted);
                let can_copy = track_list::Copies::of(self.song(), id);
                let locked = self.song().track(id).is_some_and(Track::is_locked);
                let track = |choice| Some(ActionId::Track(choice));
                let can = |choice| track_list::can_choose(choice, place, count, can_copy);
                let item = |menu: &mut Items, choice: Choice, name: &'static str| {
                    menu.add(name, Does::Change(choice), track(choice), can(choice));
                };
                let rename = track(Choice::Rename);
                // There is nowhere to type without the list.
                let listed = self.tracks.list.is_shown(&self.tree);
                menu.add("Rename", Does::Rename, rename, listed);
                item(&mut menu, Choice::Duplicate, "Duplicate track");
                let empty = "Duplicate without clips";
                item(&mut menu, Choice::DuplicateEmpty, empty);
                menu.add("Export as a sound file…", Does::ExportPart, None, true);
                menu.line();
                let mute = if muted { "Unmute" } else { "Mute" };
                menu.add(mute, Does::Mute, Some(ActionId::MuteTrack), true);
                item(
                    &mut menu,
                    Choice::Lock,
                    if locked { "Unlock" } else { "Lock" },
                );
                menu.line();
                item(&mut menu, Choice::Up, "Move up");
                item(&mut menu, Choice::Down, "Move down");
                menu.line();
                item(&mut menu, Choice::Delete, "Delete");
                menu.line();
                menu.add("Played by…", Does::ChooseKeyboard, None, true);
            }
            Subject::Effect(id) => {
                let ids = self.effect_ids();
                let place = ids.iter().position(|other| *other == id).unwrap_or(0);
                let now = self.effect_now(id);
                let paste = self.paste_refusal().is_none();
                let (place, count) = self.standing(place);
                for choice in effect_row::Choice::ALL {
                    if matches!(
                        choice,
                        effect_row::Choice::Copy
                            | effect_row::Choice::Earlier
                            | effect_row::Choice::Remove
                    ) {
                        menu.line();
                    }
                    let (name, can) = choice.item((place, count), now);
                    let action = Some(ActionId::Effect(choice));
                    menu.add(name, Does::Effect(choice), action, can);
                    menu.tick(choice == effect_row::Choice::HearChange && now.hears_change);
                    if choice == effect_row::Choice::CopyAll {
                        let action = Some(ActionId::PasteEffect);
                        menu.add("Paste effect", Does::PasteEffect, action, paste);
                    }
                }
            }
            Subject::Sound(item) => {
                let heard = self.sound.phrase() == Some((item.id, true));
                let hear = if heard { "Pause" } else { "Hear it" };
                // A recorded instrument is only read once a track has it.
                let track = self.song().track(self.tracks.chosen);
                let readable = item.kind != Track::RECORDED
                    || track.and_then(super::panel::lit_sound) == Some(item.id);
                menu.add(hear, Does::HearSound, None, readable);
                menu.line();
                menu.add("Use on this track", Does::UseSound, None, true);
                let room = self.song().tracks().count() < Song::MOST_TRACKS;
                menu.add("Add as a new track", Does::AddAsTrack, None, room);
                // New drum tracks have their own sounds.
                if item.kind != drum_kit::ID {
                    menu.line();
                    menu.add("Use for new tracks", Does::ForNewTracks, None, true);
                    let chosen = self.new_sound.as_ref();
                    menu.tick(chosen.is_some_and(|chosen| chosen.id == item.id));
                    if chosen.is_some() {
                        let does = Does::UsualForNewTracks;
                        menu.add("Use the usual sound again", does, None, true);
                    }
                }
            }
            Subject::Row { pitch, .. } => {
                let roll = self.roll();
                for choice in RowChoice::ALL {
                    if matches!(choice, RowChoice::Fill(2) | RowChoice::Clear) {
                        menu.line();
                    }
                    let can = roll.can_change_row(pitch, choice);
                    let action = Some(ActionId::Note(NoteAction::Row(choice)));
                    menu.add(choice.name(), Does::Row(choice), action, can);
                }
            }
            Subject::Chord(ref ids) => {
                if let Some(found) = self.roll().chord_of(ids) {
                    for kind in ChordKind::ALL {
                        let does = Does::Chord(ChordChange::Kind(kind));
                        menu.add(kind.name(), does, None, true);
                        menu.tick(found.chord.kind == kind);
                    }
                    menu.line();
                    let names = [
                        "Root position",
                        "First inversion",
                        "Second inversion",
                        "Third inversion",
                        "Fourth inversion",
                    ];
                    let size = found.chord.kind.intervals().len();
                    for (inversion, name) in (0..).zip(names).take(size) {
                        let does = Does::Chord(ChordChange::Inversion(inversion));
                        menu.add(name, does, None, true);
                        menu.tick(found.inversion == inversion);
                    }
                    menu.line();
                    menu.add("Spread out", Does::Chord(ChordChange::Spread), None, true);
                    menu.tick(found.spread == Spread::Open);
                }
            }
            Subject::Keys(then) => {
                for (key, outside) in self.likely_keys() {
                    let s = if outside == 1 { "note" } else { "notes" };
                    let fits = match outside {
                        0 => "every note fits".into(),
                        outside => format!("{outside} {s} outside"),
                    };
                    let name = format!("{}, {fits}", key.name());
                    menu.add(name, Does::SetKey(key, then), None, true);
                }
                if then.is_some() {
                    menu.line();
                    menu.add("Or choose a key:", Does::Nothing, None, false);
                    for scale in [Scale::Major, Scale::Minor] {
                        for root in 0..12 {
                            let key = SongKey::new(root, scale);
                            menu.add(key.name(), Does::SetKey(key, then), None, true);
                        }
                    }
                }
            }
            Subject::Knob {
                widget,
                ref target,
                place,
            } => {
                let dial = Dial {
                    widget,
                    target: target.clone(),
                    place,
                };
                let copy = Some(ActionId::Note(NoteAction::Copy));
                menu.add("Copy", Does::CopyValue, copy, true);
                let paste = self.value_to_paste(&dial);
                let action = Some(ActionId::Note(NoteAction::Paste));
                menu.add("Paste", Does::PasteValue, action, paste.is_ok());
                // Says why Paste is faint, if there is something that could have gone.
                if let Err(why) = paste
                    && why != dial_value::NOTHING
                {
                    menu.add(why, Does::PasteValue, None, false);
                }
                let usual = self.tree.turn(widget).and_then(|turn| turn.usual());
                let action = Some(ActionId::UsualValue);
                menu.add(
                    "Back to the usual value",
                    Does::UsualValue,
                    action,
                    usual.is_some(),
                );
                menu.line();
                let linked = self.is_knob_linked(target);
                let action = Some(ActionId::ConnectKnob);
                menu.add("Connect a knob", Does::ConnectKnob, action, true);
                let action = Some(ActionId::DisconnectKnob);
                menu.add("Disconnect knob", Does::DisconnectKnob, action, linked);
                if let Some(seen) = self.knob_kind(target) {
                    menu.line();
                    menu.add("Kind of knob", Does::Heading, None, false);
                    for kind in Kind::CHOICES {
                        menu.add(kind.name(), Does::KnobKind(kind), None, true);
                        menu.tick(kind == seen);
                    }
                }
            }
            // It is put together where it opens.
            Subject::PlayedBy(_) => {}
            Subject::Notes { under, steps, .. } => {
                let roll = self.roll();
                let can = |action| roll.can(action);
                menu.note("Cut", NoteAction::Cut, can(NoteAction::Cut));
                menu.note("Copy", NoteAction::Copy, can(NoteAction::Copy));
                let duplicate = can(NoteAction::Duplicate);
                menu.note("Duplicate", NoteAction::Duplicate, duplicate);
                menu.line();
                if !steps {
                    let cut = roll.can_cut(under);
                    menu.add("Cut in two here", Does::CutInTwo, None, cut);
                    menu.note("Join", NoteAction::Join, can(NoteAction::Join));
                    let up = can(NoteAction::OctaveUp);
                    menu.note("Octave up", NoteAction::OctaveUp, up);
                    let down = can(NoteAction::OctaveDown);
                    menu.note("Octave down", NoteAction::OctaveDown, down);
                    menu.line();
                    let quantise = can(NoteAction::Quantise);
                    menu.note("Quantise", NoteAction::Quantise, quantise);
                    menu.note("Reshape", NoteAction::Reshape, can(NoteAction::Reshape));
                    menu.line();
                }
                menu.note("Delete", NoteAction::Delete, can(NoteAction::Delete));
            }
        }
        menu.finish(&self.shortcuts)
    }

    /// The clips that the menu of a clip is about.
    fn clips_of_menu(&self, subject: &Subject) -> Vec<ClipId> {
        let Subject::Clips { under, ids, .. } = subject else {
            return Vec::new();
        };
        let chosen = self.tracks.list.timeline().selection();
        if chosen.contains(under) {
            chosen
        } else {
            ids.clone()
        }
    }

    fn place_of_track(&self, id: TrackId) -> Option<usize> {
        self.song().tracks().position(|(other, _)| other == id)
    }

    /// Where "Split here" would cut this clip, if it can.
    fn split_place(&mut self, id: ClipId, at: i64) -> Option<i64> {
        let line = self.tracks.list.timeline().grid().nearest(at);
        let times = self.song().clip(id)?.times();
        let inside = times.start + ClipTimes::SHORTEST..=times.end() - ClipTimes::SHORTEST;
        inside.contains(&line).then_some(line)
    }

    /// Does what was chosen from the menu, or nothing if it closed without a choice. The
    /// keyboard then goes back to the timeline or the notes.
    pub(super) fn use_context(&mut self, action: &Action, text: &mut TextSystem) {
        let Some((subject, does)) = self.context.open.take() else {
            return;
        };
        let chosen = match action {
            Action::Chosen(item) => does.get(*item).copied(),
            // Something else may have taken the keyboard, which keeps it.
            _ if self.tree.focused().is_some_and(|id| id != self.ids.context) => return,
            _ => None,
        };
        let knob = self.context.knob.take();
        let subject = match chosen {
            Some(Does::ConnectKnob | Does::DisconnectKnob) => knob.unwrap_or(subject),
            _ => subject,
        };
        if let Subject::Knob { widget, .. } = subject {
            self.focus(widget, text);
        } else if matches!(
            subject,
            Subject::Notes { .. } | Subject::Row { .. } | Subject::Keys(_) | Subject::Chord(_)
        ) {
            self.focus(self.ids.roll, text);
        } else if matches!(subject, Subject::Sound(_)) && self.context.by_key {
            self.focus(self.instruments.sound_list(), text);
        } else if !matches!(chosen, Some(Does::Rename)) {
            // Rename gives the keyboard to the name instead.
            self.tracks.focus_timeline = true;
        }
        if let Some(does) = chosen {
            self.do_for_context(subject, does, text);
        }
    }

    /// Nothing happens if what the menu was about has gone.
    fn do_for_context(&mut self, subject: Subject, does: Does, text: &mut TextSystem) {
        match subject {
            Subject::Clips { under, mut ids, at } => {
                let chosen = self.tracks.list.timeline().selection();
                if chosen.contains(&under) {
                    ids = chosen;
                }
                if does == Does::ExportPart {
                    // Those of the track that was clicked, notes or sound.
                    let track = self.song().track_of(under);
                    ids.retain(|id| self.song().track_of(*id) == track);
                    return self.export_part(Held::Parts(ids));
                }
                ids.retain(|id| self.song().track_of(*id).is_some());
                let Some(&first) = ids.first() else { return };
                let primary = if ids.contains(&under) { under } else { first };
                let shown = self.tracks.clip.filter(|id| ids.contains(id));
                self.select_clips(shown.or(Some(primary)), ids.clone(), text);
                match does {
                    Does::OpenNotes if primary == under => self.open_clip(under, ids, text),
                    Does::Clips(action) => self.clip_action(action, text),
                    Does::Lock => self.toggle_clip_locks(&ids, text),
                    Does::Split => {
                        if let Some(line) = self.split_place(under, at) {
                            self.cancel_drag(text);
                            self.split_clips_at(&[under], line);
                        }
                    }
                    Does::Loop if primary == under => self.loop_around(under),
                    Does::FindFile if primary == under => self.find_file_of(under),
                    _ => {}
                }
            }
            Subject::Space { track, at } => {
                let Some(place) = self.place_of_track(track) else {
                    return;
                };
                match does {
                    Does::AddClip => self.add_clip_at(place, at),
                    Does::PasteHere => {
                        let line = self.tracks.list.timeline().grid().nearest(at);
                        self.paste_clips_at(line, place);
                    }
                    _ => {}
                }
            }
            Subject::PlayedBy(track) => {
                if let Does::Keyboard(Some(pick)) = does {
                    self.pick_keyboard(track, pick);
                }
            }
            Subject::Below => match does {
                Does::AddTrack(kind) => {
                    self.change_tracks(track_list::Request::Add(kind), None, text)
                }
                Does::AddSound => self.change_tracks(track_list::Request::AddSound, None, text),
                Does::AddPlayed => self.change_tracks(track_list::Request::AddPlayed, None, text),
                _ => {}
            },
            Subject::Track(id) if does == Does::ExportPart => {
                self.export_part(Held::Track(id));
            }
            Subject::Track(id) => {
                let Some(place) = self.place_of_track(id) else {
                    return;
                };
                match does {
                    Does::Rename => self.rename_in_place(place, text),
                    Does::Mute => {
                        self.change_tracks(track_list::Request::Mute(place), None, text);
                    }
                    Does::Change(choice) => {
                        self.change_order(id, place, choice, text);
                    }
                    Does::ChooseKeyboard => self.open_played_by(id),
                    _ => {}
                }
            }
            Subject::Effect(id) => {
                let place = self.effect_ids().iter().position(|other| *other == id);
                match (place, does) {
                    (Some(place), Does::Effect(choice)) => {
                        self.change_effects(AskedOfRow::Do(place, choice), None, text);
                    }
                    (_, Does::PasteEffect) => {
                        self.change_effects(AskedOfRow::Paste, None, text);
                    }
                    _ => {}
                }
            }
            Subject::Chord(ids) => {
                if let Does::Chord(change) = does {
                    // A step of its own, whatever was done just before.
                    self.history.end_step();
                    self.note_step = None;
                    self.roll().change_chord(&ids, change);
                    self.edit_notes();
                }
            }
            Subject::Keys(_) => {
                if let Does::SetKey(key, then) = does {
                    self.use_key(key, then);
                }
            }
            Subject::Sound(item) => match does {
                Does::HearSound => self.use_instruments(AskedOfPanel::Again(item), text),
                Does::UseSound => self.use_instruments(AskedOfPanel::Use(item), text),
                Does::AddAsTrack => self.use_instruments(AskedOfPanel::Add(item), text),
                Does::ForNewTracks => self.choose_new_sound(Some(item)),
                Does::UsualForNewTracks => self.choose_new_sound(None),
                _ => {}
            },
            Subject::Knob {
                widget,
                target,
                place,
            } => {
                let dial = Dial {
                    widget,
                    target,
                    place,
                };
                match does {
                    Does::ConnectKnob => self.connect_knob(dial.target),
                    Does::DisconnectKnob => self.disconnect_knob(&dial.target),
                    Does::CopyValue => self.copy_value(&dial),
                    Does::PasteValue => self.paste_value(&dial),
                    Does::UsualValue => self.back_to_usual(&dial),
                    Does::KnobKind(kind) => self.choose_kind(&dial.target, kind),
                    _ => {}
                }
            }
            Subject::Row { clip, pitch } => {
                if let Does::Row(choice) = does
                    && self.tracks.clip == Some(clip)
                {
                    self.roll().change_row(pitch, choice);
                    self.edit_notes();
                }
            }
            Subject::Notes {
                clip,
                ids,
                under,
                tick,
                ..
            } => {
                if self.tracks.clip != Some(clip) || !self.roll().choose_these(&ids) {
                    return;
                }
                match does {
                    Does::Notes(action) => {
                        self.run(ActionId::Note(action), false, text);
                    }
                    Does::CutInTwo => {
                        self.roll().cut_at(under, tick);
                        self.edit_notes();
                    }
                    _ => {}
                }
            }
        }
    }

    fn open_clip(&mut self, id: ClipId, chosen: Vec<ClipId>, text: &mut TextSystem) {
        let Some(track) = self.song().track_of(id) else {
            return;
        };
        self.tracks.focus_timeline = false;
        self.choose_clip(track, Some(id), text);
        self.tracks.list.timeline().set_others(chosen);
        self.tracks.reveal = false;
        self.open_notes(true);
    }

    /// Puts a new empty clip, a bar long, at the grid line nearest this tick.
    fn add_clip_at(&mut self, place: usize, at: i64) {
        let times = self
            .tracks
            .list
            .timeline()
            .new_clip_at(place, at, bar_start(1));
        let Some((track, times)) = times else { return };
        self.place_clip(None, track, times);
    }

    /// Gives the keyboard to the menu that has just opened, once it has been laid out.
    pub(super) fn focus_context(&mut self, text: &mut TextSystem) {
        if std::mem::take(&mut self.context.to_menu) {
            self.focus(self.ids.context, text);
        }
    }

    pub(super) fn focus(&mut self, id: WidgetId, text: &mut TextSystem) {
        let mut services = Services {
            text,
            clipboard: &mut *self.clipboard,
        };
        self.tree.focus(id, &mut services);
    }
}

/// Whether `id` is this widget, or is inside it.
pub(super) fn holds(tree: &Tree, widget: WidgetId, id: WidgetId) -> bool {
    widget == id
        || tree
            .children(widget)
            .iter()
            .any(|child| holds(tree, *child, id))
}
