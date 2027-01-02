//! Keeping a part with its sound, and using it in any song.

use std::{
    io,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver},
    thread,
};

use fq_compiler::{FilePlay, FileStart};
use fq_engine::sample::SoundData;
use fq_format::Media;
use fq_model::{ClipId, ClipTimes, Placed, Song, Track, What};
use fq_time::{bar_at, bar_start};
use fq_ui::{
    menu::MenuButton,
    text_field::TextField,
    tree::{Action, Event, Key, Modifiers, Services, Tree, Widget, WidgetId},
};

use super::*;
use crate::{
    drop,
    instruments::INSTRUMENTS_TAB,
    part_box::{PartBox, Purpose},
    part_list::{self, Asked, CHOICES, Choice, PartList},
    parts_folder::{self, Saved},
    track_list::{self, Landing, short_name},
};

/// Moves a file to the Bin.
type Bin = fn(&Path) -> io::Result<()>;

/// What the box for a name will do.
enum Naming {
    Keep(Box<Song>, Media),
    Rename(PathBuf),
}

/// A part that is being dragged.
struct Dragged {
    folder: PathBuf,
    name: String,
    kind: String,
    /// Where it would land, and at which tick.
    drop: Option<(Landing, i64)>,
}

/// A part whose sound is being made, to be heard.
struct Coming {
    folder: PathBuf,
    sound: Receiver<Option<SoundData>>,
}

pub(super) struct Parts {
    /// Where parts are kept.
    folder: Option<PathBuf>,
    list: Vec<Saved>,
    pub bin: Bin,
    /// The folder of the part that the open menu is about.
    menu: Option<PathBuf>,
    naming: Option<Naming>,
    /// Had the keyboard before the box for a name opened.
    back: Option<WidgetId>,
    dragged: Option<Dragged>,
    coming: Option<Coming>,
    heard: Option<PathBuf>,
    /// Called once a part's sound is ready.
    wake: Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
}

impl Default for Parts {
    fn default() -> Self {
        Self {
            folder: None,
            list: Vec::new(),
            bin: fq_platform::trash::move_to_bin,
            menu: None,
            naming: None,
            back: None,
            dragged: None,
            coming: None,
            heard: None,
            wake: None,
        }
    }
}

/// Adds the box that asks for a name, with its field, the button that does it and Cancel.
pub(super) fn add_box(tree: &mut Tree, root: WidgetId) -> [WidgetId; 4] {
    let card = tree.add(root, PartBox::default());
    let field = tree.add(card, TextField::new("Name", ""));
    let confirm = tree.add(card, Button::new("Keep"));
    let cancel = tree.add(card, Button::new("Cancel"));
    [card, field, confirm, cancel]
}

impl<O: Output> Studio<O> {
    /// Where parts are kept.
    pub fn set_parts_folder(&mut self, folder: &Path) {
        self.parts.folder = Some(folder.to_owned());
        self.read_parts();
    }

    /// Calls `wake` when a part is ready to be heard.
    pub fn set_parts_waker(&mut self, wake: std::sync::Arc<dyn Fn() + Send + Sync>) {
        self.parts.wake = Some(wake);
    }

    fn read_parts(&mut self) {
        let folder = self.parts.folder.as_deref();
        self.parts.list = folder.map(parts_folder::list).unwrap_or_default();
        self.show_parts();
    }

    /// Shows the parts as they are now, and as the search box wants them.
    pub(super) fn show_parts(&mut self) {
        self.instruments
            .show_parts(&mut self.tree, &self.parts.list);
        self.show_part_playing();
    }

    fn part_list(&mut self) -> &mut PartList {
        let list = self.tree.get_mut::<PartList>(self.instruments.part_list());
        list.expect("this widget is the parts")
    }

    /// The part in the row at this place.
    fn part_at(&mut self, place: usize) -> Option<Saved> {
        self.part_list().parts().get(place).cloned()
    }

    /// Why this part cannot be kept, if it cannot.
    pub(super) fn why_not_keep(&self, clip: Option<ClipId>) -> Option<&'static str> {
        let track = clip.and_then(|clip| self.song().track_of(clip));
        let track = track.and_then(|id| self.song().track(id));
        match track {
            None => Some("Choose a clip first."),
            Some(track) if track.kind() == Track::SOUND => {
                Some("A clip of sound cannot be kept as a part.")
            }
            Some(_) if self.parts.folder.is_none() => Some("There is nowhere to keep parts."),
            Some(_) => None,
        }
    }

    /// Asks for a name to keep this clip under. Returns whether it did.
    pub(super) fn keep_part(&mut self, clip: ClipId, text: &mut TextSystem) -> bool {
        if let Some(why) = self.why_not_keep(Some(clip)) {
            self.note_message = Some(why.into());
            return false;
        }
        // Notes that are being played go in too.
        self.follow_playing();
        let Some(part) = self.song().part(clip) else {
            return false;
        };
        let Some(media) = self.files.media() else {
            self.note_message = Some(drop::NOWHERE.into());
            return false;
        };
        let name = part.part_of().map(|(track, ..)| track.info().name.clone());
        let name = name.and_then(|name| parts_folder::clean(&name));
        let name = name.unwrap_or_else(|| "Part".into());
        self.ask_name(Naming::Keep(Box::new(part), media), &name, text)
    }

    fn ask_name(&mut self, naming: Naming, name: &str, text: &mut TextSystem) -> bool {
        if self.tree.is_dragging() || self.shell().is_feedback_open() {
            return false;
        }
        self.finish_renaming(true);
        // The box is in the main window.
        self.bring_main();
        self.parts.back = self.tree.focused();
        let (purpose, words) = match naming {
            Naming::Keep(..) => (Purpose::Keep, "Keep"),
            Naming::Rename(_) => (Purpose::Rename, "Rename"),
        };
        self.parts.naming = Some(naming);
        let [card, field, confirm, _] = self.ids.part_box;
        let card = self.tree.get_mut::<PartBox>(card);
        card.expect("this widget is the box").ask(purpose);
        let button = self.tree.get_mut::<Button>(confirm);
        *button.expect("this widget is a button") = Button::new(words);
        let mut services = Services {
            text,
            clipboard: &mut *self.clipboard,
        };
        self.tree
            .change::<TextField>(field, &mut services, |field, ctx| {
                field.set_text(name, ctx);
                let all = Event::KeyDown {
                    key: Key::Character('a'),
                    modifiers: Modifiers {
                        command: true,
                        ..Modifiers::default()
                    },
                    repeat: false,
                };
                let _ = field.event(ctx, &all);
            });
        self.shell().set_part_box_open(true);
        self.tracks.to_focus = Some(field);
        self.move_keyboard(text);
        true
    }

    /// Whether the widget is part of the box for a name.
    pub(super) fn is_part_box(&self, id: WidgetId) -> bool {
        self.ids.part_box.contains(&id)
    }

    /// Does what was asked of the box for a name.
    pub(super) fn follow_part_box(&mut self, id: WidgetId, action: &Action, text: &mut TextSystem) {
        let [card, field, confirm, cancel] = self.ids.part_box;
        if (id == field && *action == Action::Submitted)
            || (id == confirm && *action == Action::Pressed)
        {
            self.confirm_name(text);
        } else if (id == card && *action == Action::Closed)
            || (id == cancel && *action == Action::Pressed)
        {
            self.close_part_box(text);
        }
    }

    fn close_part_box(&mut self, text: &mut TextSystem) {
        self.parts.naming = None;
        self.shell().set_part_box_open(false);
        self.tracks.to_focus = self.parts.back.take();
        self.move_keyboard(text);
    }

    fn confirm_name(&mut self, text: &mut TextSystem) {
        let field = self.tree.get::<TextField>(self.ids.part_box[1]);
        let typed = field.expect("this widget is a field").text();
        // With no name, the box stays.
        let Some(name) = parts_folder::clean(typed) else {
            return;
        };
        let done = match self.parts.naming.take() {
            Some(Naming::Keep(part, media)) => {
                let folder = self.parts.folder.clone();
                let kept = folder.map(|parts| parts_folder::keep(&parts, &name, &part, &media));
                kept.map(|kept| kept.map(|_| format!("Kept “{name}” in Your parts.")))
            }
            Some(Naming::Rename(folder)) => {
                let renamed = parts_folder::rename(&folder, &name);
                Some(renamed.map(|_| String::new()))
            }
            None => None,
        };
        self.note_message = done
            .map(|done| done.unwrap_or_else(|why| why))
            .filter(|message| !message.is_empty());
        self.close_part_box(text);
        self.read_parts();
    }

    /// Does what was asked of the rows and their menu.
    pub(super) fn use_parts(&mut self, id: WidgetId, action: &Action, text: &mut TextSystem) {
        if id == self.instruments.part_menu() {
            self.use_part_menu(action, text);
            return;
        }
        for asked in self.part_list().take_asked() {
            match asked {
                Asked::Play(place) => self.play_part(place),
                Asked::Add(place) => {
                    if let Some(saved) = self.part_at(place) {
                        self.add_part(&saved.folder, &saved.name, None, text);
                    }
                }
                Asked::Menu(place) => self.open_part_menu(place),
                Asked::Dragged(place, point) => self.drag_part(place, point),
                Asked::Dropped(keep) => self.drop_part(keep, text),
            }
        }
    }

    /// The chosen track, if it can take only the notes of this part.
    fn takes_notes(&self, folder: &Path) -> Option<String> {
        let (part, _) = parts_folder::read(folder).ok()?;
        let (kind, _, _) = part.part_of()?;
        let track = self.song().track(self.tracks.chosen)?;
        (track.kind() == kind.kind()).then(|| short_name(track.info()))
    }

    fn open_part_menu(&mut self, place: usize) {
        let Some(saved) = self.part_at(place) else {
            return;
        };
        let plays = self.parts.heard.as_ref() == Some(&saved.folder);
        let notes_to = self.takes_notes(&saved.folder);
        let items = part_list::menu_items(plays, saved.look.is_ok(), notes_to.as_deref());
        let id = self.instruments.part_menu();
        let menu = self.tree.get_mut::<MenuButton>(id);
        menu.expect("this widget is the menu").open_at(items);
        self.parts.menu = Some(saved.folder);
        self.tracks.to_focus = Some(id);
    }

    fn use_part_menu(&mut self, action: &Action, text: &mut TextSystem) {
        let Some(folder) = self.parts.menu.take() else {
            return;
        };
        let menu = self.instruments.part_menu();
        let kept = self.tree.focused().is_none_or(|id| id == menu);
        let choice = match *action {
            Action::Chosen(item) => CHOICES.get(item).copied(),
            _ => None,
        };
        let parts = self.part_list().parts().iter();
        let found = parts
            .cloned()
            .enumerate()
            .find(|(_, part)| part.folder == folder);
        if kept {
            self.tracks.to_focus = Some(self.instruments.part_list());
        }
        let Some((place, saved)) = found else { return };
        self.part_list().go_to(place);
        match choice {
            Some(Choice::Play) => self.play_part(place),
            Some(Choice::Add) => self.add_part(&folder, &saved.name, None, text),
            Some(Choice::Notes) => {
                let chosen = track_list::place_of(self.song(), self.tracks.chosen);
                if let Some(chosen) = chosen {
                    // Where the cursor is, on the bar line.
                    let at = self.tracks.list.timeline().cursor();
                    let at = bar_start(bar_at(at));
                    let land = (Landing::Track(chosen), at);
                    self.add_part(&folder, &saved.name, Some(land), text);
                }
            }
            Some(Choice::Rename) => {
                self.ask_name(Naming::Rename(folder), &saved.name, text);
            }
            Some(Choice::Remove) => {
                if self.parts.heard.as_ref() == Some(&folder) {
                    self.stop_part();
                }
                if let Err(error) = (self.parts.bin)(&folder) {
                    let name = &saved.name;
                    self.note_message =
                        Some(format!("“{name}” could not be moved to the Bin. {error}."));
                }
                self.read_parts();
            }
            None => {}
        }
    }

    /// Where a part that is dragged to this point would go, and at which tick.
    fn landing(&self, point: [f32; 2]) -> Option<(Landing, i64)> {
        let below = [self.ids.divider, self.ids.tabs];
        let drop = self.tracks.list.drop_at(&self.tree, point, &below)?;
        let tick = self.tracks.list.tick_under(&self.tree, point[0]);
        Some((drop, bar_start(bar_at(tick))))
    }

    /// Whether dropping here only adds notes: a track with the same kind of instrument.
    fn only_notes(&self, drop: Landing, kind: &str) -> Option<TrackId> {
        let Landing::Track(place) = drop else {
            return None;
        };
        let (id, track) = self.song().tracks().nth(place)?;
        (track.kind() == kind).then_some(id)
    }

    /// The point of a drag is measured from the list.
    fn drag_part(&mut self, place: usize, [x, y]: [f32; 2]) {
        let Some(saved) = self.part_at(place) else {
            return;
        };
        let known = self.parts.dragged.take();
        let known = known.filter(|dragged| dragged.folder == saved.folder);
        let kind = match known {
            Some(dragged) => Some(dragged.kind),
            None => parts_folder::read(&saved.folder)
                .ok()
                .and_then(|(part, _)| {
                    let (track, _, _) = part.part_of()?;
                    Some(track.kind().to_owned())
                }),
        };
        let Some(kind) = kind else { return };
        let list = self.tree.rect(self.instruments.part_list());
        let drop = self.landing([list.x + x, list.y + y]);
        let onto = drop.and_then(|(drop, _)| self.only_notes(drop, &kind));
        // On a track of another kind, it makes a new track.
        let drop = drop.map(|(landing, at)| match onto {
            Some(_) => (landing, at),
            None => (Landing::New, at),
        });
        self.tracks
            .list
            .show_drop(&mut self.tree, drop.map(|(landing, _)| landing));
        let name = drop::short(&saved.name);
        self.note_message = Some(match (drop, onto) {
            (Some((_, at)), Some(id)) => {
                let track = self.song().track(id);
                let track = track.map_or(String::new(), |track| short_name(track.info()));
                let bar = bar_at(at) + 1;
                format!("Let go to add only the notes of {name} to {track}, at bar {bar}.")
            }
            (Some(_), None) if self.song().tracks().count() >= Song::MOST_TRACKS => {
                track_list::FULL.into()
            }
            (Some((_, at)), None) => {
                let bar = bar_at(at) + 1;
                format!("Let go for a new track with {name}, at bar {bar}.")
            }
            (None, _) => format!("Drag {name} onto a track, or below them."),
        });
        self.parts.dragged = Some(Dragged {
            folder: saved.folder,
            name: saved.name,
            kind,
            drop,
        });
    }

    fn drop_part(&mut self, keep: bool, text: &mut TextSystem) {
        let dragged = self.parts.dragged.take();
        self.tracks.list.show_drop(&mut self.tree, None);
        self.note_message = None;
        if let Some(dragged) = dragged.filter(|_| keep)
            && let Some(land) = dragged.drop
        {
            self.add_part(&dragged.folder, &dragged.name, Some(land), text);
        }
    }

    /// Forgets a part that was being dragged, and takes down what it said.
    pub(super) fn cancel_part_drag(&mut self) {
        if self.parts.dragged.take().is_some() {
            self.note_message = None;
        }
    }

    /// Puts a kept part in the song as one step to undo: only its notes on a track of its
    /// kind, and otherwise a new track with everything. With no `land`, that is a new track
    /// at the start.
    pub(super) fn add_part(
        &mut self,
        folder: &Path,
        name: &str,
        land: Option<(Landing, i64)>,
        text: &mut TextSystem,
    ) {
        self.cancel_drag(text);
        self.keep_tried();
        self.follow_playing();
        let (part, from) = match parts_folder::read(folder) {
            Ok(read) => read,
            Err(why) => {
                let name = drop::short(name);
                self.note_message = Some(format!("“{name}” cannot be used: {why}."));
                self.read_parts();
                return;
            }
        };
        let Some((track, clip, times)) = part.part_of() else {
            return;
        };
        let (drop, at) = land.unwrap_or((Landing::New, 0));
        let onto = self.only_notes(drop, track.kind());
        let song = self.song();
        let edits = match onto {
            Some(onto) => {
                let clip = part.clip(clip).expect("this is its clip").clone();
                let placed = Placed {
                    track: onto,
                    times: ClipTimes { start: at, ..times },
                    what: What::Copy(Box::new(clip)),
                };
                song.place(&[placed])
            }
            None => {
                let name = tracks::free_name(song, name);
                song.add_part(&part, at, name).map(|add| vec![add])
            }
        };
        let mut after = song.clone();
        let edits = edits.and_then(|edits| {
            for edit in &edits {
                after.apply(edit.clone())?;
            }
            Ok(edits)
        });
        let edits = match edits {
            Ok(edits) => edits,
            Err(error) => {
                self.note_message = Some(format!("The part could not be added: {error}."));
                return;
            }
        };
        // Only a new track needs the part's sounds, which go in before it does.
        if onto.is_none()
            && after.sound_files().next().is_some()
            && let Err(error) = self.files.take_sounds(&after, &from)
        {
            self.note_message = Some(format!(
                "The sounds of this part could not be copied. {error}."
            ));
            return;
        }
        self.keep_typed_names();
        self.history.end_step();
        if self.history.apply_to(None, &edits).is_err() {
            return;
        }
        self.history.end_step();
        let id = onto.or_else(|| self.song().tracks().last().map(|(id, _)| id));
        let Some(id) = id else { return };
        let new = self.song().track(id).and_then(|track| {
            let mut clips = track.clips();
            clips.find(|(_, clip)| clip.times().start == at)
        });
        let new = new.map(|(clip, _)| clip);
        self.set_chosen(id);
        self.tracks.clip = new.or(self.tracks.clip);
        self.tracks.reveal = true;
        self.show_song();
    }

    fn play_part(&mut self, place: usize) {
        let Some(saved) = self.part_at(place) else {
            return;
        };
        let is_on = self.parts.heard.as_ref() == Some(&saved.folder);
        self.stop_part();
        self.stop_phrase();
        self.silence();
        if is_on || saved.look.is_err() {
            return;
        }
        let tempo = self.song().tempo();
        let (send, sound) = mpsc::channel();
        let folder = saved.folder.clone();
        let wake = self.parts.wake.clone();
        let made = thread::Builder::new().name("part".into()).spawn(move || {
            // Nobody may be waiting any more.
            drop(send.send(parts_folder::render(&folder, tempo)));
            if let Some(wake) = wake {
                wake();
            }
        });
        if made.is_err() {
            return;
        }
        self.parts.heard = Some(saved.folder.clone());
        self.parts.coming = Some(Coming {
            folder: saved.folder,
            sound,
        });
        self.show_part_playing();
    }

    /// Whether a kept part is heard or on its way. It is not a file of the Files tab.
    pub(super) fn hears_part(&self) -> bool {
        self.parts.heard.is_some()
    }

    /// Stops the part that is heard or on its way.
    pub(super) fn stop_part(&mut self) {
        if self.parts.heard.take().is_none() {
            return;
        }
        if self.parts.coming.take().is_none() {
            self.sound.stop_file(self.history.song());
        }
        self.show_part_playing();
    }

    fn show_part_playing(&mut self) -> bool {
        let heard = self.parts.heard.clone();
        let list = self.part_list();
        let place = heard.and_then(|heard| {
            let mut parts = list.parts().iter();
            parts.position(|part| part.folder == heard)
        });
        list.show_playing(place)
    }

    /// Plays a part once its sound is ready, and notices when it has been heard. Returns
    /// whether anything on screen changed.
    pub(super) fn follow_parts(&mut self) -> bool {
        if let Some(coming) = self.parts.coming.take() {
            match coming.sound.try_recv() {
                Err(mpsc::TryRecvError::Empty) => self.parts.coming = Some(coming),
                Ok(Some(sound)) if self.parts.heard.as_ref() == Some(&coming.folder) => {
                    let file = FilePlay {
                        sound,
                        start: FileStart::Now,
                        through: None,
                    };
                    self.sound.play_file(file, self.history.song());
                }
                _ => {
                    self.parts.heard = None;
                    self.note_message = Some("This part could not be played.".into());
                }
            }
        } else if !self.sound.is_playing_file() {
            self.parts.heard = None;
        }
        // Only while its button can be seen.
        let shows =
            self.shell().instruments_shown() && self.instruments.tab(&self.tree) == INSTRUMENTS_TAB;
        if self.parts.heard.is_some() && !shows {
            self.stop_part();
        }
        self.show_part_playing()
    }

    #[cfg(test)]
    pub(super) fn part_is_coming(&self) -> bool {
        self.parts.coming.is_some()
    }

    #[cfg(test)]
    pub(super) fn part_heard(&self) -> Option<&Path> {
        self.parts.heard.as_deref()
    }

    #[cfg(test)]
    pub(super) fn set_bin(&mut self, bin: Bin) {
        self.parts.bin = bin;
    }
}
