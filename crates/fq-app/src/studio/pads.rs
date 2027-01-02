//! What people do with the pads of a drum rack.

use std::{collections::BTreeSet, rc::Rc};

use fq_devices::{one_drum::DRUMS, sampler};
use fq_model::{DeviceId, EditError, Pad, PadId, PadInfo};
use fq_ui::text_field::TextField;

use super::*;
use crate::{
    drop::{self, Over},
    effect_row,
    keys::RackKeys,
    pad_card::pad_name,
    pads::{Asked as PadAsked, Choice, DrumPad, Fill, Way, fill_at, place_beside},
    piano_roll,
    rack::{self, BANK, move_pads, step_bank},
    sound_panel::{OWN_PITCH, added_from_menu},
    studio::tracks::{free_name, numbered},
    track_list::{FULL, typed_name},
};

impl<O: Output> Studio<O> {
    /// The pad that shows, with its settings.
    pub(super) fn chosen_pad(&self) -> Option<(PadId, PadInfo)> {
        let id = self.sound_panel.pad()?;
        let info = self.song().pad(id)?.info().clone();
        Some((id, info))
    }

    /// The note of the pad that copying or pasting means, if this is one of them: the pad
    /// that has the keyboard, or on the Sound tab the chosen one, such as after a dial of
    /// its card was turned. While the box that finds actions is open, what counts is where
    /// the keyboard was.
    pub(super) fn pad_with_keys(&mut self, action: ActionId) -> Option<u8> {
        let is_for_pads = matches!(action, ActionId::Note(NoteAction::Copy | NoteAction::Paste));
        if !is_for_pads || !self.sound_panel.is_rack() {
            return None;
        }
        let focused = if self.shell().is_finder_open() {
            self.finding.back
        } else {
            self.tree.focused()
        };
        if let Some(place) = focused.and_then(|id| self.sound_panel.pad_place(id)) {
            return Some(self.sound_panel.pad_note(place));
        }
        // Elsewhere it may mean clips, or what is typed.
        let name = self.sound_panel.pad_card().name;
        let means_other = focused.is_some_and(|id| {
            id == name || id == self.ids.tempo || self.tracks.list.is_timeline(id)
        });
        // The notes have the keys when they are in front in a window of their own.
        if means_other
            || self.notes_have_keys()
            || self.is_in_text()
            || self.sound_panel.is_several()
            || self.shell().shown_panel() != SOUND
        {
            return None;
        }
        self.chosen_pad().map(|(_, info)| info.note)
    }

    pub(super) fn pad_on(&self, note: u8) -> Option<PadId> {
        let track = self.song().track(self.tracks.chosen)?;
        let mut pads = track.pads();
        pads.find(|(_, pad)| pad.info().note == note)
            .map(|(id, _)| id)
    }

    /// Makes several edits as one undo step, and shows the song.
    pub(super) fn one_step(&mut self, commands: Vec<Command>) -> bool {
        if commands.is_empty() {
            return false;
        }
        self.history.end_step();
        let done = self.history.apply_to(None, &commands).is_ok();
        self.history.end_step();
        self.show_song();
        done
    }

    /// Shows a pad, and lets it be heard.
    fn choose_pad(&mut self, id: PadId) {
        self.sound_panel.choose_pad(Some(id));
        self.show_sound();
        // It was played by hand, so it is as loud as the keys.
        let velocity = self.keys().velocity();
        self.hear_pad_at(velocity);
    }

    /// Plays the chosen pad once.
    pub(super) fn hear_pad(&mut self) {
        self.hear_pad_at(TRY_SOUND.1);
    }

    fn hear_pad_at(&mut self, velocity: u8) {
        // While rubbing out, a pad that is pressed makes no sound.
        if let Some((_, info)) = self.chosen_pad().filter(|_| !self.live.rub.is_on()) {
            self.sound.preview(info.note, velocity, self.history.song());
        }
    }

    /// Takes in what a widget of the Sound tab asks that is about pads. Returns whether it
    /// was one of those.
    pub(super) fn follow_pads(
        &mut self,
        id: WidgetId,
        action: &Action,
        event: &Event,
        text: &mut TextSystem,
    ) -> bool {
        let board = self.sound_panel.board;
        if self.sound_panel.pad_place(id).is_some() {
            match action {
                Action::Chosen(item) => self.choose_from_pad(id, *item, text),
                _ => {
                    if let Some((place, asked)) = self.sound_panel.take_asked(&mut self.tree, id) {
                        self.pad_asked(place, asked, event, text);
                    }
                }
            }
            return true;
        }
        if id == board.all && *action == Action::Pressed {
            self.sound_panel.choose_pad(None);
            self.show_sound();
        } else if id == board.add
            && let Action::Chosen(item) = *action
        {
            self.sound_panel.choose_pad(None);
            self.show_sound();
            self.change_effects(added_from_menu(item), Some(event), text);
            return true;
        } else if (id == board.before || id == board.after) && *action == Action::Pressed {
            let bank = step_bank(self.sound_panel.bank(), id == board.after);
            self.sound_panel.show_bank(bank);
            self.show_sound();
        } else if self.sound_panel.turns_into_pads(id) && *action == Action::Pressed {
            let commands = rack::turn_into_pads(self.song(), self.tracks.chosen);
            self.end_held_now();
            self.one_step(commands);
        } else if self.sound_panel.is_rack() && self.is_pad_tool(id, action) {
            self.use_pad_tool(id, action);
        } else {
            return false;
        }
        self.free_space(event, text);
        true
    }

    fn is_pad_tool(&self, id: WidgetId, action: &Action) -> bool {
        let card = self.sound_panel.pad_card();
        let pressed = *action == Action::Pressed;
        let mute = card.mute.contains(&id) && !self.sound_panel.is_several();
        let solo = (card.solo.contains(&id) || mute) && pressed;
        let name = card.name == id && *action == Action::Submitted;
        solo || name
    }

    fn use_pad_tool(&mut self, id: WidgetId, action: &Action) {
        if *action == Action::Submitted {
            self.rename_pad();
        } else if self.sound_panel.is_several() {
            // Option does nothing more for several pads. Their Mute is the card's own.
            self.toggle_solo_of(&self.sound_panel.chosen_pads());
        } else if let Some(pad) = self.sound_panel.pad() {
            if self.sound_panel.pad_card().solo.contains(&id) {
                self.press_pad_solo(pad, self.option_held);
            } else {
                self.press_pad_mute(pad, self.option_held);
            }
        }
    }

    pub(super) fn toggle_pad_solo(&mut self, pad: PadId) {
        self.toggle_solo_of(&[pad]);
    }

    /// Solos these pads, or stops soloing them if every one of them is.
    pub(super) fn toggle_solo_of(&mut self, pads: &[PadId]) {
        self.before = None;
        let solo = &mut self.sound_panel.solo;
        if pads.iter().all(|pad| solo.contains(pad)) {
            for pad in pads {
                solo.remove(pad);
            }
        } else {
            solo.extend(pads);
        }
        self.sound.set_solo_pads(&self.sound_panel.solo);
        self.show_sound();
    }

    /// Keeps the name of a track or pad that is being typed, before something else shows.
    pub(super) fn keep_typed_names(&mut self) {
        self.finish_renaming(true);
        let field = self.sound_panel.pad_card().name;
        let pad = self.sound_panel.pad();
        if pad.is_some() && self.named_pad == pad && self.tree.focused() == Some(field) {
            self.rename_pad();
        }
    }

    /// Gives the chosen pad the name in its field, if that is one.
    pub(super) fn rename_pad(&mut self) {
        let Some((id, mut info)) = self.chosen_pad() else {
            return;
        };
        let field = self.sound_panel.pad_card().name;
        let typed = self
            .tree
            .get::<TextField>(field)
            .and_then(|field| typed_name(field.text()));
        if let Some(name) = typed.filter(|name| *name != info.name) {
            info.name = name;
            self.one_step(vec![Command::ChangePad(id, info)]);
        }
    }

    /// Makes the field have the pad's name, unless someone is typing in it.
    pub(super) fn show_pad_name(&mut self, text: &mut TextSystem) {
        let Some((id, info)) = self.chosen_pad() else {
            self.named_pad = None;
            return;
        };
        let field = self.sound_panel.pad_card().name;
        let typing = self.tree.focused() == Some(field);
        if typing && self.named_pad == Some(id) {
            return;
        }
        self.named_pad = Some(id);
        let shown = self.tree.get::<TextField>(field).map(TextField::text);
        if shown != Some(info.name.as_str()) {
            let mut services = Services {
                text,
                clipboard: &mut *self.clipboard,
            };
            self.tree
                .change::<TextField>(field, &mut services, |field, ctx| {
                    field.set_text(&info.name, ctx);
                });
        }
    }

    /// Something was chosen from the menu of a pad.
    fn choose_from_pad(&mut self, id: WidgetId, item: usize, text: &mut TextSystem) {
        let Some(place) = self.sound_panel.pad_place(id) else {
            return;
        };
        let note = self.sound_panel.pad_note(place);
        match self.pad_on(note) {
            None => match fill_at(item) {
                Some(Fill::Drum(drum)) => self.add_pad(drum, note),
                Some(Fill::Paste) => {
                    if let Some(copied) = self.copied_pad.clone() {
                        self.paste_pad(&copied, note);
                    }
                }
                Some(Fill::SoundFile) => {
                    let over = Over::Pad(self.tracks.chosen, note);
                    self.files.ask_for_sounds(Some(over), true);
                }
                None => {}
            },
            Some(pad) => {
                if let Some(choice) = Choice::ALL.get(item) {
                    self.do_to_pad(pad, *choice, text);
                }
            }
        }
    }

    /// Puts the drum at this place in [`DRUMS`] on a pad that is empty, and plays it.
    pub(super) fn add_pad(&mut self, drum: usize, note: u8) {
        let song = self.song();
        let track = self.tracks.chosen;
        let Some(found) = song.track(track) else {
            return;
        };
        if drum >= DRUMS.len() || self.pad_on(note).is_some() {
            return;
        }
        let pad = rack::drum_pad(song, drum, note, found.info().color, 0);
        let id = song.new_pad_id();
        let add = Command::AddPad(track, id, Box::new(pad));
        if self.one_step(vec![add]) {
            self.choose_pad(id);
        }
    }

    /// The pads that something done to this one is done to: all that are chosen, if it is
    /// one of them.
    fn with_chosen(&self, pad: PadId) -> Vec<PadId> {
        let chosen = self.sound_panel.chosen_pads();
        if chosen.contains(&pad) {
            chosen
        } else {
            vec![pad]
        }
    }

    /// Keeps a copy of this pad, with its sound file, to paste in this song or another.
    pub(super) fn copy_pad(&mut self, pad: PadId) {
        let Some(copied) = self.copy_of(pad) else {
            return;
        };
        self.note_message = Some(format!("“{}” copied.", pad_name(copied.pad.info())));
        self.copied_pad = Some(copied);
        self.sound_panel.pad_copied = true;
        self.show_sound();
    }

    fn copy_of(&self, id: PadId) -> Option<CopiedPad> {
        let song = self.song();
        let pad = song.pad(id)?.clone();
        let track = song
            .tracks()
            .find(|(_, track)| track.pads().any(|p| p.0 == id))?;
        // Read now, because the song may be gone when it is pasted.
        let sound = pad.zone().and_then(|zone| {
            let bytes = self.files.media()?.read(&zone.sound.file).ok()?;
            Some(Rc::new(bytes))
        });
        Some(CopiedPad {
            pad,
            from: (self.song_number, track.0),
            sound,
        })
    }

    /// Puts a copy on the pad of the chosen track that plays this note, whether or not one
    /// is there. One undo step.
    pub(super) fn paste_pad(&mut self, copied: &CopiedPad, note: u8) {
        let track = self.tracks.chosen;
        let over = self.pad_on(note);
        let (commands, id) = match paste(self.song(), track, over, note, copied, self.song_number) {
            Ok(pasted) => pasted,
            Err(why) => {
                self.note_message = Some(why.into());
                return;
            }
        };
        if let Err(why) = self.keep_sound(copied) {
            self.note_message = Some(why.into());
            return;
        }
        self.end_held_now();
        if self.one_step(commands) {
            self.choose_pad(id);
        }
    }

    /// Makes sure that the song has the sound file of a copy.
    fn keep_sound(&self, copied: &CopiedPad) -> Result<(), &'static str> {
        let Some(zone) = copied.pad.zone() else {
            return Ok(());
        };
        let media = self.files.media().ok_or(drop::NOWHERE)?;
        let file = &zone.sound.file;
        if media.has(file) {
            return Ok(());
        }
        let extension = file.rsplit('.').next().unwrap_or_default();
        let bytes = copied.sound.as_ref().ok_or(NO_COPY)?;
        media.add(bytes, extension).map_err(|_| NO_COPY)?;
        Ok(())
    }

    /// Whether the chosen pad plays on past its own end, if it is a piece of a loop.
    pub(super) fn plays_on_chosen(&self) -> Option<bool> {
        let zone = self.song().pad(self.sound_panel.pad()?)?.zone()?;
        crate::slicing::other_end(zone)?;
        Some(zone.end == zone.sound.frames)
    }

    /// Makes the pieces of a loop that are chosen play on past their own ends, or stop at
    /// them, as the one that was asked is to do.
    fn toggle_play_on(&mut self, asked: PadId, pads: &[PadId]) {
        let song = self.song();
        let plays_on = |id| {
            let zone = song.pad(id)?.zone()?;
            crate::slicing::other_end(zone)?;
            Some((zone, zone.end == zone.sound.frames))
        };
        let Some((_, was)) = plays_on(asked) else {
            return;
        };
        // The other pieces of the same sound in its rack. A piece that plays on stops where
        // one of them begins.
        let others = |id: PadId, file: &str| {
            let same = |pad: &fq_model::Pad| pad.zone().is_some_and(|z| z.sound.file == file);
            let rack = song
                .tracks()
                .find(|(_, track)| track.pads().any(|(other, _)| other == id));
            let pads = rack.into_iter().flat_map(|(_, track)| track.pads());
            pads.filter(|(other, pad)| *other != id && same(pad))
                .map(|(other, _)| other)
                .collect::<Vec<_>>()
        };
        let mut commands = Vec::new();
        for &id in pads {
            let Some((zone, on)) = plays_on(id) else {
                continue;
            };
            let (Some(end), Some(pad)) = (crate::slicing::other_end(zone), song.pad(id)) else {
                continue;
            };
            if on != was {
                continue;
            }
            let mut new = zone.clone();
            new.end = end;
            commands.push(Command::SetZone(pad.instrument().0, Some(Box::new(new))));
            let mut info = pad.info().clone();
            for other in others(id, &zone.sound.file) {
                if was {
                    info.cut_by.remove(&other);
                } else {
                    info.cut_by.insert(other);
                }
            }
            commands.push(Command::ChangePad(id, info));
        }
        self.one_step(commands);
    }

    pub(super) fn do_to_pad(&mut self, pad: PadId, choice: Choice, text: &mut TextSystem) {
        let Some(info) = self.song().pad(pad).map(|pad| pad.info().clone()) else {
            return;
        };
        let pads = self.with_chosen(pad);
        let for_one = !matches!(
            choice,
            Choice::Color
                | Choice::Mute
                | Choice::Solo
                | Choice::Remove
                | Choice::Copy
                | Choice::Paste
                | Choice::PlayOn
        );
        // The menu of the menu bar can ask for one of these while several are chosen.
        if for_one && pads.len() > 1 {
            self.sound_panel.choose_pad(Some(pad));
            self.show_sound();
        }
        let mut new = info.clone();
        match choice {
            Choice::Rename => {
                self.sound_panel.choose_pad(Some(pad));
                self.show_sound();
                self.tracks.to_focus = Some(self.sound_panel.pad_card().name);
                self.show_pad_name(text);
                return;
            }
            Choice::Replace => {
                let over = Over::Pad(self.tracks.chosen, info.note);
                return self.files.ask_for_sounds(Some(over), false);
            }
            Choice::Copy => return self.copy_pad(pad),
            Choice::Paste => {
                if let Some(copied) = self.copied_pad.clone() {
                    self.paste_pad(&copied, info.note);
                }
                return;
            }
            Choice::Color => new.color = (info.color + 1) % fq_model::TrackInfo::COLORS,
            Choice::Mute if pads.len() == 1 => return self.press_pad_mute(pad, false),
            Choice::Mute => {
                self.before = None;
                new.muted = !info.muted;
            }
            Choice::Solo => return self.toggle_solo_of(&pads),
            Choice::PlayOn => return self.toggle_play_on(pad, &pads),
            Choice::MoveOut => return self.pad_to_own_track(pad, false, text),
            Choice::CopyOut => return self.pad_to_own_track(pad, true, text),
            Choice::Remove => return self.remove_pads(&pads),
        }
        // The others are given what this one was given.
        let commands = pads.into_iter().filter_map(|other| {
            let mut info = self.song().pad(other)?.info().clone();
            if choice == Choice::Color {
                info.color = new.color;
            } else {
                info.muted = new.muted;
            }
            Some(Command::ChangePad(other, info))
        });
        let commands = commands.collect();
        self.one_step(commands);
    }

    #[cfg(test)]
    pub(super) fn remove_pad(&mut self, pad: PadId) {
        self.remove_pads(&[pad]);
    }

    /// Takes pads away. Their notes stay, and the status line says how many.
    fn remove_pads(&mut self, pads: &[PadId]) {
        let song = self.song();
        let infos: Vec<_> = pads
            .iter()
            .filter_map(|pad| Some(song.pad(*pad)?.info().clone()))
            .collect();
        if infos.is_empty() {
            return;
        }
        let track = self.song().track(self.tracks.chosen);
        let notes = track.into_iter().flat_map(Track::clips);
        let notes = notes.flat_map(|(_, clip)| clip.notes());
        let kept = notes.filter(|(_, note)| infos.iter().any(|info| info.note == note.pitch));
        let kept = kept.count();
        for pad in pads {
            self.sound_panel.solo.remove(pad);
        }
        self.sound.set_solo_pads(&self.sound_panel.solo);
        let remove = pads.iter().map(|pad| Command::RemovePad(*pad)).collect();
        if self.one_step(remove) && kept > 0 {
            let notes = if kept == 1 { "note is" } else { "notes are" };
            let name = match &infos[..] {
                [one] => pad_name(one),
                _ => format!("{} pads", infos.len()),
            };
            self.note_message = Some(format!("{kept} {notes} kept for {name}."));
        }
    }

    /// Moves or copies a pad of the chosen track into a new track below, and chooses that.
    fn pad_to_own_track(&mut self, pad: PadId, keep: bool, text: &mut TextSystem) {
        let old = self.tracks.chosen;
        let song = self.song();
        let (Some(track), Some(found)) = (song.track(old), song.pad(pad)) else {
            return;
        };
        let info = found.info();
        let linked =
            !info.cut_by.is_empty() || track.pads().any(|(_, o)| o.info().cut_by.contains(&pad));
        let has_effects = track.effects().next().is_some();
        let name = free_name(song, &info.name);
        let commands = match song.pad_to_track(pad, keep, name) {
            Ok(commands) => commands,
            Err(error) => return self.not_split(error),
        };
        // The part that shows goes on showing, on the new track.
        let part = track
            .clips()
            .position(|(clip, _)| Some(clip) == self.tracks.clip);
        self.cancel_drag(text);
        self.end_held_now();
        self.history.end_step();
        if let Err(error) = self.history.apply_to(None, &commands) {
            return self.not_split(error);
        }
        self.history.end_step();

        let tracks = self.song().tracks().map(|(id, _)| id);
        let Some(new) = tracks.skip_while(|id| *id != old).nth(1) else {
            return;
        };
        // A soloed track would otherwise leave the pad unheard.
        if self.solo.contains(&old) {
            self.solo.insert(new);
        }
        self.set_chosen(new);
        let clip = part.and_then(|part| self.song().track(new)?.clips().nth(part));
        let clip = clip.map(|(id, _)| id);
        self.tracks.clip = clip.or(self.tracks.clip);
        self.show_song();
        let moved = self.song().track(new).and_then(|track| track.pads().next());
        let moved = moved.map(|(id, _)| id);
        if let Some(moved) = moved {
            // Solo wins over mute, so the old pad must not keep it.
            if self.sound_panel.solo.remove(&pad) {
                self.sound_panel.solo.insert(moved);
                self.sound.set_solo_pads(&self.sound_panel.solo);
            }
            self.sound_panel.choose_pad(Some(moved));
            self.show_sound();
        }
        let said = [
            (linked, "The new pad has no cut-off links."),
            (has_effects, "Track effects were copied."),
        ];
        let said: Vec<_> = said.into_iter().filter(|(say, _)| *say).collect();
        if !said.is_empty() {
            let said: Vec<_> = said.into_iter().map(|(_, text)| text).collect();
            self.note_message = Some(said.join(" "));
        }
    }

    /// Says why a pad did not get a track of its own.
    fn not_split(&mut self, error: EditError) {
        self.note_message = Some(match error {
            EditError::TooManyTracks => FULL.into(),
            EditError::TooManyClips => "The song has no room for more clips.".into(),
            EditError::TooManyPads => "The song has no room for more pads.".into(),
            EditError::TooManyEchoesAndReverbs => effect_row::SONG_FULL.into(),
            error => format!("That was not done, because {error}."),
        });
    }

    fn pad_asked(&mut self, place: usize, asked: PadAsked, event: &Event, text: &mut TextSystem) {
        let note = self.sound_panel.pad_note(place);
        let pad = self.pad_on(note);
        match asked {
            PadAsked::Press(true) => {
                if let Some(pad) = pad {
                    self.sound_panel.toggle_pad(pad);
                    self.show_sound();
                    // Only the pad that was pressed sounds.
                    let velocity = self.keys().velocity();
                    self.sound.preview(note, velocity, self.history.song());
                }
                self.free_space(event, text);
            }
            PadAsked::Press(false) => {
                if let Some(pad) = pad {
                    self.choose_pad(pad);
                }
                self.free_space(event, text);
            }
            PadAsked::Play if !self.live.rub.is_on() => {
                let velocity = self.keys().velocity();
                self.sound.preview(note, velocity, self.history.song());
            }
            PadAsked::Play => {}
            PadAsked::Step(way) => {
                if let Some(next) = place_beside(place, way.steps()) {
                    self.tracks.to_focus = Some(self.sound_panel.board.pads[next]);
                }
            }
            PadAsked::Move(way) => {
                if let Some(pad) = pad {
                    self.move_pad_by(pad, way);
                }
            }
            PadAsked::Drag(point, copies) => {
                self.note_message = pad
                    .and_then(|pad| Some((pad, self.pad_under(place, point)?)))
                    .map(|(pad, to)| {
                        let note = piano_roll::name(self.sound_panel.pad_note(to));
                        match self.with_chosen(pad).len() {
                            _ if copies => format!("Let go to copy the pad to {note}."),
                            1 => format!("Let go to move the pad to {note}."),
                            count => format!("Let go to move {count} pads."),
                        }
                    });
            }
            PadAsked::Drop(point, copies) => {
                self.note_message = None;
                let to = point.and_then(|point| self.pad_under(place, point));
                if let (Some(pad), Some(to)) = (pad, to) {
                    let note = self.sound_panel.pad_note(to);
                    if copies {
                        // The clipboard keeps what it has.
                        if let Some(copied) = self.copy_of(pad) {
                            self.paste_pad(&copied, note);
                        }
                    } else if let Some(commands) = self.moving(pad, note) {
                        self.end_held_now();
                        self.one_step(commands);
                    }
                }
            }
        }
    }

    /// The changes that take a pad to this note, and with it all that are chosen if it is
    /// one of them. Says why if they cannot go.
    fn moving(&mut self, pad: PadId, note: u8) -> Option<Vec<Command>> {
        let from = self.song().pad(pad)?.info().note;
        let by = i16::from(note) - i16::from(from);
        let pads = self.with_chosen(pad);
        let commands = move_pads(self.song(), self.tracks.chosen, &pads, by);
        if commands.is_none() {
            self.note_message = Some("There is no room there for all of them.".into());
        }
        commands
    }

    /// The sixteen that show a pad, and where it is among them after going this way.
    pub(super) fn pad_beside(&self, pad: PadId, way: Way) -> Option<(u8, usize)> {
        let note = self.song().pad(pad)?.info().note;
        let mut bank = self.sound_panel.bank();
        if !(bank..bank.saturating_add(BANK)).contains(&note) {
            bank = rack::bank_of(note);
        }
        let place = place_beside(usize::from(note - bank), way.steps())?;
        Some((bank, place))
    }

    /// Moves a pad of the chosen track one pad over, as dragging it there does. It is the
    /// chosen pad afterwards, and the keyboard stays with it if it was on a pad.
    pub(super) fn move_pad_by(&mut self, pad: PadId, way: Way) {
        let Some((bank, place)) = self.pad_beside(pad, way) else {
            return;
        };
        let note = bank + place as u8;
        let Some(commands) = self.moving(pad, note) else {
            return;
        };
        let on_a_pad = self
            .tree
            .focused()
            .is_some_and(|id| self.sound_panel.pad_place(id).is_some());
        self.end_held_now();
        self.sound_panel.show_bank(bank);
        if !self.sound_panel.chosen_pads().contains(&pad) || !self.sound_panel.is_several() {
            self.sound_panel.choose_pad(Some(pad));
        }
        self.one_step(commands);
        if on_a_pad {
            self.tracks.to_focus = Some(self.sound_panel.board.pads[place]);
        }
    }

    /// Another pad that shows at a point, measured from the pad at this place.
    fn pad_under(&self, place: usize, [x, y]: [f32; 2]) -> Option<usize> {
        let from = self.tree.rect(self.sound_panel.board.pads[place]);
        let hit = self.tree.hit_test([from.x + x, from.y + y])?;
        self.sound_panel
            .pad_place(hit)
            .filter(|other| *other != place)
    }

    /// Lets go of pads that no longer are in the song.
    pub(super) fn forget_pads(&mut self) {
        let song = self.history.song();
        let solo: BTreeSet<_> = self
            .sound_panel
            .solo
            .iter()
            .copied()
            .filter(|id| song.pad(*id).is_some())
            .collect();
        self.sound_panel.solo = solo;
        self.sound.set_solo_pads(&self.sound_panel.solo);
    }

    /// Lights the pads that are being played, by hand or by the song.
    pub(super) fn light_pads(&mut self) -> bool {
        if !self.sound_panel.is_rack() {
            return false;
        }
        let mut lit = self.live.lit();
        let track = self.song().track(self.tracks.chosen);
        if let (Some(playing), Some(track)) = (self.playing_at(), track) {
            // Any clip of the track may be the one that plays, not only the open one.
            for (_, clip) in track.clips() {
                let Some(at) = clip.times().content_at(playing) else {
                    continue;
                };
                let on = clip.notes().filter(|(id, _)| clip.is_on(*id));
                let sounding = on.filter(|(_, note)| {
                    let length = note.length.min(TICKS_PER_SIXTEENTH);
                    (note.start..note.start + length).contains(&at)
                });
                lit = sounding.fold(lit, |lit, (_, note)| lit | 1 << (note.pitch & 127));
            }
        }
        let mut changed = false;
        for place in 0..usize::from(BANK) {
            let note = self.sound_panel.pad_note(place);
            let id = self.sound_panel.board.pads[place];
            let pad = self.tree.get_mut::<DrumPad>(id);
            let lit = lit & (1 << note) != 0;
            changed |= pad.expect("this widget is a pad").light(lit);
        }
        changed
    }

    /// Makes the on-screen keys the pads of a rack, if that is what the track has.
    pub(super) fn show_pad_keys(&mut self) {
        let track = self.history.song().track(self.tracks.chosen);
        let rack = track
            .filter(|track| track.kind() == Track::RACK && self.sound_panel.is_rack())
            .map(|track| {
                let first = self.sound_panel.bank();
                let names = std::array::from_fn(|place| {
                    let note = first + place as u8;
                    let pad = track.pads().find(|(_, pad)| pad.info().note == note);
                    pad.map(|(_, pad)| pad.info().name.clone())
                });
                RackKeys { first, names }
            });
        self.keys().show_rack(rack);
    }

    /// Adds the drum on its usual note, or the first empty one of the pads that show.
    pub(super) fn add_drum(&mut self, drum: usize) {
        let usual = DRUMS[drum].pitch;
        let bank = self.sound_panel.bank();
        let free = std::iter::once(usual)
            .chain((0..BANK).map(|place| bank + place))
            .find(|note| self.pad_on(*note).is_none());
        match free {
            Some(note) => {
                self.sound_panel.show_bank(rack::bank_of(note));
                self.add_pad(drum, note);
            }
            None => self.note_message = Some(FULL.into()),
        }
    }
}

/// A pad as it was when it was copied.
#[derive(Clone)]
pub struct CopiedPad {
    pad: Pad,
    /// Which of the songs that have been open, and which track of it.
    from: (u64, TrackId),
    /// The bytes of its sound file, if it has one that could be read.
    sound: Option<Rc<Vec<u8>>>,
}

const NO_COPY: &str = "The pad's sound file could not be copied.";

/// The changes that paste a copy onto the pad of `track` that plays `note`, which is `over`
/// if there is one, and the id of the pad it makes. Otherwise says why not.
fn paste(
    song: &Song,
    track: TrackId,
    over: Option<PadId>,
    note: u8,
    copied: &CopiedPad,
    song_number: u64,
) -> Result<(Vec<Command>, PadId), &'static str> {
    let Some(found) = song.track(track).filter(|t| t.kind() == Track::RACK) else {
        return Err("Only drum tracks have pads.");
    };
    let source = &copied.pad;
    let target = over.and_then(|id| song.pad(id));
    let count = |pad: &Pad| pad.effects().filter(|(_, e)| e.is_echo_or_reverb()).count();
    if target.is_none() {
        if found.pads().count() >= Track::MOST_PADS {
            return Err(drop::FULL_RACK);
        }
        if song.tracks().flat_map(|(_, t)| t.pads()).count() >= Song::MOST_PADS {
            return Err(drop::ALL_PADS);
        }
    }
    let gone = target.map_or(0, count);
    if song.echoes_and_reverbs() + count(source) > Song::MOST_ECHOES_AND_REVERBS + gone {
        return Err(effect_row::SONG_FULL);
    }

    let mut commands = Vec::new();
    // What stays of a pad that is there, and the pads that it stops.
    let (id, info, cuts) = match (over, target) {
        (Some(id), Some(pad)) => {
            let mut without = song.clone();
            let cuts: Vec<_> = match without.apply(Command::RemovePad(id)) {
                Ok(Command::AddPad(_, _, old)) => old.cuts().collect(),
                _ => return Err("That pad is gone."),
            };
            commands.push(Command::RemovePad(id));
            (id, pad.info().clone(), cuts)
        }
        _ => {
            let mut info = source.info().clone();
            info.note = note;
            let names: BTreeSet<_> = found.pads().map(|(_, p)| &p.info().name).collect();
            let mut numbers = 2..;
            while names.contains(&info.name) {
                let number = numbers.next().expect("there are always more numbers");
                info.name = numbered(&source.info().name, number);
            }
            // Which pads cut it off means something only beside the same pads.
            let same = copied.from == (song_number, track);
            info.cut_by
                .retain(|other| same && found.pads().any(|(id, _)| id == *other));
            (song.new_pad_id(), info, Vec::new())
        }
    };

    let first = song.new_device_id().number();
    let mut sound = source.instrument().1.clone();
    // A sound file plays on its new pad as it did on the one it came from.
    if source.kind() == sampler::ID
        && let Some(own) = sound.control(OWN_PITCH)
    {
        let moved = own + f32::from(info.note) - f32::from(source.info().note);
        let set = sound.set_control(OWN_PITCH, Some(moved.clamp(0.0, 127.0)));
        debug_assert!(set.is_ok(), "it has this control already");
    }
    let mut new = Pad::new(info, DeviceId::new(first))
        .with_kind(source.kind())
        .with_sound(sound)
        .with_zone(source.zone().cloned())
        .with_cuts(cuts);
    for (number, (_, effect)) in (first + 1..).zip(source.effects()) {
        new = new.with_effect(DeviceId::new(number), effect.clone());
    }
    commands.push(Command::AddPad(track, id, Box::new(new)));
    Ok((commands, id))
}
