//! The menu of what was right-clicked: a clip, a track, an empty place, a note, a drum hit, an
//! effect or a sound. Opening it never changes the song. Each item does what its button or
//! shortcut does.

use std::borrow::Cow;

use fq_devices::drum_kit;
use fq_model::Key as SongKey;
use fq_model::{
    ChordKind, ClipId, ClipTimes, DeviceId, Effect, NoteId, Scale, Song, Spread, Track, TrackId,
};
use fq_time::bar_start;
use fq_ui::{
    menu::{MenuButton, MenuItem},
    tree::WidgetId,
};

use super::in_key::PlayMode;
use super::*;
use crate::{
    effect_row::{self, Request as AskedOfRow},
    instruments::{Item as Sound, Request as AskedOfPanel},
    knobs::Target,
    piano_roll::{ChordChange, Pointed},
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
    /// The card of the chosen track's instrument.
    Instrument(TrackId),
    /// One of the user's sounds, which is about to be deleted.
    DeleteSound(Sound),
    /// Keys suggested for the song. With a way to play, that starts once one is chosen.
    Keys(Option<PlayMode>),
    /// The notes of a chord, by their names.
    Chord(Vec<NoteId>),
    /// Notes, or with `steps` the hits of the step grid.
    /// A dial or a slider, which a knob can be linked to. `place` is that of its track, if
    /// it is about one.
    Knob {
        widget: WidgetId,
        target: Target,
        place: Option<usize>,
    },
    Notes {
        clip: ClipId,
        ids: Vec<NoteId>,
        under: NoteId,
        tick: i64,
        steps: bool,
    },
}

/// What an item does.
#[derive(Clone, Copy)]
enum Does {
    OpenNotes,
    Clips(NoteAction),
    Split,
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
    Effect(effect_row::Choice),
    PasteEffect,
    HearSound,
    UseSound,
    AddAsTrack,
    ForNewTracks,
    UsualForNewTracks,
    /// Keeps the track's sound: one of the user's own, or a new one, with its effects or not.
    SaveSound,
    SaveSoundAsNew,
    SaveTrackAsNew,
    LikeThis,
    UsualStart,
    SurpriseMe,
    RenameSound,
    AskToDelete,
    DeleteSound,
    EffectLikeThis,
    EffectUsualStart,
    /// Sets the song's key, and then perhaps plays in it.
    SetKey(SongKey, Option<PlayMode>),
    /// Only says something.
    Nothing,
    Chord(ChordChange),
    ConnectKnob,
    DisconnectKnob,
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
    /// Where the last menu was opened, for one that follows it.
    at: [f32; 2],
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
        self.context.at = point;
        let subject = self
            .context
            .clicked
            .take()
            .or_else(|| self.clicked_note())
            .or_else(|| {
                self.instruments
                    .take_pointed(&mut self.tree)
                    .map(Subject::Sound)
            })
            .or_else(|| self.clicked_effect(point, used))
            .or_else(|| self.clicked_instrument(point, used))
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

    /// The card of the instrument, unless what is under the pointer has a menu of its own.
    fn clicked_instrument(&self, point: [f32; 2], used: bool) -> Option<Subject> {
        let hit = self.tree.hit_test(point).filter(|_| !used)?;
        let card = self.sound_panel.instrument_card();
        let track = self.tracks.chosen;
        let has_one = self.song().track(track).is_some_and(|t| !t.is_sound());
        (has_one && holds(&self.tree, card, hit)).then_some(Subject::Instrument(track))
    }

    /// The items about the sound of the chosen track.
    fn sound_items(&self, menu: &mut Items) {
        let own = self.own_sound_of_chosen().is_some();
        if own {
            let action = Some(ActionId::SaveSound);
            menu.add("Save the sound", Does::SaveSound, action, true);
        }
        let action = Some(ActionId::SaveSoundAsNew);
        menu.add("Save as a new sound", Does::SaveSoundAsNew, action, true);
        let action = Some(ActionId::SaveTrackAsNew);
        menu.add(
            "Save the sound with its effects",
            Does::SaveTrackAsNew,
            action,
            true,
        );
        menu.line();
        let action = Some(ActionId::SurpriseMe);
        menu.add("Surprise me…", Does::SurpriseMe, action, true);
        menu.line();
        let action = Some(ActionId::StartLikeThis);
        menu.add(effect_row::LIKE_THIS, Does::LikeThis, action, true);
        let action = Some(ActionId::UsualStart);
        let has = self.chosen_kind_has_start();
        menu.add(effect_row::USUAL_START, Does::UsualStart, action, has);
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
                menu.clip("Delete", NoteAction::Delete);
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
                let can_copy = self.song().room_to_copy(id).is_ok();
                let track = |choice| Some(ActionId::Track(choice));
                let can = |choice| track_list::can_choose(choice, place, count, can_copy);
                let item = |menu: &mut Items, choice: Choice, name: &'static str| {
                    menu.add(name, Does::Change(choice), track(choice), can(choice));
                };
                let rename = track(Choice::Rename);
                menu.add("Rename", Does::Rename, rename, true);
                item(&mut menu, Choice::Duplicate, "Duplicate track");
                menu.line();
                let mute = if muted { "Unmute" } else { "Mute" };
                menu.add(mute, Does::Mute, Some(ActionId::MuteTrack), true);
                menu.line();
                item(&mut menu, Choice::Up, "Move up");
                item(&mut menu, Choice::Down, "Move down");
                menu.line();
                item(&mut menu, Choice::Delete, "Delete");
                // The same for the sound of a track that has an instrument.
                let sound = self.song().track(id).is_some_and(|t| !t.is_sound());
                if sound && id == self.tracks.chosen {
                    menu.line();
                    self.sound_items(&mut menu);
                }
            }
            Subject::Instrument(_) => self.sound_items(&mut menu),
            Subject::DeleteSound(item) => {
                let name = format!("Delete “{}” for good", item.name);
                menu.add(name, Does::DeleteSound, None, true);
                menu.add("Keep it", Does::Nothing, None, true);
            }
            Subject::Effect(id) => {
                let ids = self.effect_ids();
                let place = ids.iter().position(|other| *other == id).unwrap_or(0);
                let on = self.song().effect(id).is_some_and(Effect::is_on);
                let room = (self.room_for_another(id), self.on_pad());
                let paste = self.paste_refusal().is_none();
                let (place, count) = self.standing(place);
                let effect = self.song().effect(id);
                let has_start = effect.is_some_and(|effect| self.has_start(effect.kind()));
                for choice in effect_row::Choice::ALL {
                    if matches!(
                        choice,
                        effect_row::Choice::Copy
                            | effect_row::Choice::Earlier
                            | effect_row::Choice::Remove
                    ) {
                        menu.line();
                    }
                    let (name, can) = choice.item((place, count), on, room);
                    let action = Some(ActionId::Effect(choice));
                    menu.add(name, Does::Effect(choice), action, can);
                    if choice == effect_row::Choice::CopyAll {
                        let action = Some(ActionId::PasteEffect);
                        menu.add("Paste effect", Does::PasteEffect, action, paste);
                    }
                }
                menu.line();
                menu.add(effect_row::LIKE_THIS, Does::EffectLikeThis, None, true);
                let usual = effect_row::USUAL_START;
                menu.add(usual, Does::EffectUsualStart, None, has_start);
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
                if crate::own_sounds::is_own(item.id) {
                    menu.line();
                    menu.add("Rename", Does::RenameSound, None, true);
                    menu.add("Delete…", Does::AskToDelete, None, true);
                }
                // New drum tracks have their own sounds.
                if !super::instrument::is_drums(item.kind) {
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
            Subject::Knob { ref target, .. } => {
                let linked = self.is_knob_linked(target);
                let action = Some(ActionId::ConnectKnob);
                menu.add("Connect a knob", Does::ConnectKnob, action, true);
                let action = Some(ActionId::DisconnectKnob);
                menu.add("Disconnect knob", Does::DisconnectKnob, action, linked);
            }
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

    fn use_sound_item(&mut self, does: Does, text: &mut TextSystem) {
        match does {
            Does::SaveSound => self.save_own(false, false, text),
            Does::SaveSoundAsNew => self.save_own(true, false, text),
            Does::SaveTrackAsNew => self.save_own(true, true, text),
            Does::LikeThis => self.start_instrument_like_this(),
            Does::UsualStart => self.usual_instrument_start(),
            Does::SurpriseMe => self.open_surprise(text),
            _ => {}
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
            Subject::Notes { .. } | Subject::Keys(_) | Subject::Chord(_)
        ) {
            self.focus(self.ids.roll, text);
        } else if matches!(subject, Subject::Sound(_) | Subject::DeleteSound(_))
            && self.context.by_key
        {
            self.focus(self.instruments.sound_list(), text);
        } else if !matches!(
            chosen,
            Some(Does::Rename | Does::RenameSound | Does::SaveSoundAsNew | Does::SaveTrackAsNew)
        ) {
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
                ids.retain(|id| self.song().track_of(*id).is_some());
                let Some(&first) = ids.first() else { return };
                let primary = if ids.contains(&under) { under } else { first };
                let shown = self.tracks.clip.filter(|id| ids.contains(id));
                self.select_clips(shown.or(Some(primary)), ids.clone(), text);
                match does {
                    Does::OpenNotes if primary == under => self.open_clip(under, ids, text),
                    Does::Clips(action) => self.clip_action(action, text),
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
            Subject::Below => match does {
                Does::AddTrack(kind) => {
                    self.change_tracks(track_list::Request::Add(kind), None, text)
                }
                Does::AddSound => self.change_tracks(track_list::Request::AddSound, None, text),
                Does::AddPlayed => self.change_tracks(track_list::Request::AddPlayed, None, text),
                _ => {}
            },
            Subject::Instrument(id) => {
                if self.tracks.chosen == id {
                    self.use_sound_item(does, text);
                }
            }
            Subject::DeleteSound(item) => {
                if matches!(does, Does::DeleteSound) {
                    self.delete_own(item.id);
                }
            }
            Subject::Track(id) => {
                let Some(place) = self.place_of_track(id) else {
                    return;
                };
                if self.tracks.chosen == id {
                    self.use_sound_item(does, text);
                }
                match does {
                    Does::Rename => self.rename_in_place(place, text),
                    Does::Mute => {
                        self.change_tracks(track_list::Request::Mute(place), None, text);
                    }
                    Does::Change(choice) => {
                        self.change_order(id, place, choice, text);
                    }
                    _ => {}
                }
            }
            Subject::Effect(id) => {
                let place = self.effect_ids().iter().position(|other| *other == id);
                match (place, does) {
                    (Some(place), Does::Effect(choice)) => {
                        self.change_effects(AskedOfRow::Do(place, choice), None, text);
                    }
                    (Some(_), Does::EffectLikeThis) => self.start_effect_like_this(id),
                    (Some(_), Does::EffectUsualStart) => {
                        let effect = self.song().effect(id);
                        if let Some(kind) = effect.map(|effect| effect.kind().to_owned()) {
                            self.usual_start(&kind);
                        }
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
                Does::RenameSound => self.rename_own(item.id, text),
                Does::AskToDelete => {
                    let by_key = self.context.by_key;
                    self.context.clicked = Some(Subject::DeleteSound(item));
                    let opened = self.open_context(self.context.at, true, text);
                    self.context.by_key = opened && by_key;
                }
                _ => {}
            },
            Subject::Knob { target, .. } => match does {
                Does::ConnectKnob => self.connect_knob(target),
                Does::DisconnectKnob => self.disconnect_knob(&target),
                _ => {}
            },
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

    fn focus(&mut self, id: WidgetId, text: &mut TextSystem) {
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
