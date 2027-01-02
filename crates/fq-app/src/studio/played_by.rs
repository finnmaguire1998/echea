//! "Played by" in a track's menu: which keyboard plays the track, whichever track is chosen.

use std::path::Path;

use fq_model::TrackId;
use fq_platform::midi::MidiSourceId;
use fq_ui::menu::{MenuButton, MenuItem};

use super::*;
use crate::played_by::{self, Choice};

const ANY: &str = "Any keyboard, while this track is chosen";
const CHANNELS: u8 = 16;

/// What an item of the menu chooses: a keyboard with one of its channels or all of them, or
/// `None` for any keyboard.
pub(super) type Pick = Option<(MidiSourceId, Option<u8>)>;

impl<O: Output> Studio<O> {
    /// Shows the choices of the song that is open now.
    pub(super) fn load_played_by(&mut self) {
        self.played_song = self.files.song_id();
        self.played_by = played_by::load(self.folder.as_deref(), self.played_song);
        self.send_routes();
    }

    /// Save As makes another song of the same music, which is played the same way.
    pub(super) fn keep_played_by(&mut self) {
        if self.played_song != self.files.song_id() {
            self.save_played_by();
        }
    }

    fn save_played_by(&mut self) {
        self.played_song = self.files.song_id();
        let folder: Option<&Path> = self.folder.as_deref();
        played_by::save(folder, self.played_song, &self.played_by);
    }

    /// Tells the sound which track plays which keyboard.
    pub(super) fn send_routes(&mut self) {
        let routes = played_by::routes(&self.played_by, self.keyboards.connected());
        self.sound.set_routes(routes);
    }

    /// The menu of keyboards and channels for this track, and what each item picks. An item
    /// that only names a keyboard picks nothing.
    pub(super) fn played_by_items(&self, track: TrackId) -> (Vec<MenuItem>, Vec<Option<Pick>>) {
        let chosen = self.played_by.get(&track);
        let connected = self.keyboards.connected();
        let found = chosen.and_then(|choice| played_by::find(choice, connected));
        let mut items = vec![MenuItem::new(ANY).ticked(chosen.is_none())];
        let mut picks = vec![Some(None)];
        for source in connected {
            let name = MenuItem::new(source.name.clone()).disabled().line_above();
            items.push(name);
            picks.push(None);
            let is_it = found.is_some_and(|found| found.id == source.id);
            for channel in std::iter::once(None).chain((0..CHANNELS).map(Some)) {
                let name = channel.map_or("Every channel".into(), |c| format!("Channel {}", c + 1));
                let ticked = is_it && chosen.is_some_and(|choice| choice.channel == channel);
                items.push(MenuItem::new(name).ticked(ticked));
                picks.push(Some(Some((source.id, channel))));
            }
        }
        if let Some(choice) = chosen.filter(|_| found.is_none()) {
            let name = MenuItem::new(choice.name.clone()).disabled().line_above();
            let channel = choice
                .channel
                .map_or("every channel".into(), |c| format!("channel {}", c + 1));
            let lost = MenuItem::new(format!("Not connected, {channel}"));
            items.extend([name, lost.ticked(true).disabled()]);
            picks.extend([None, None]);
        }
        (items, picks)
    }

    /// Takes in what was picked for this track. Notes that are held end where the keyboard no
    /// longer plays.
    pub(super) fn pick_keyboard(&mut self, track: TrackId, pick: Pick) {
        match pick {
            None => {
                self.played_by.remove(&track);
            }
            Some((source, channel)) => {
                let connected = self.keyboards.connected().iter();
                let mut connected = connected.filter(|other| other.id == source);
                // It may have been unplugged while the menu was open.
                let Some(found) = connected.next() else {
                    return;
                };
                let choice = Choice {
                    source,
                    name: found.name.clone(),
                    channel,
                };
                self.played_by.insert(track, choice);
            }
        }
        self.save_played_by();
        self.send_routes();
        self.sound.song_changed(self.history.song());
    }

    /// Opens the menu of keyboards for this track, at the button of its row.
    pub(super) fn open_played_by(&mut self, track: TrackId) {
        let Some(place) = self.song().tracks().position(|(id, _)| id == track) else {
            return;
        };
        let [_, _, _, button, _] = self.tracks.list.controls(place);
        let button = self.tree.rect(button);
        if let Some(shell) = self.tree.get_mut::<Shell>(self.tree.root()) {
            shell.context_at = [button.x, button.y + button.h];
        }
        let (items, picks) = self.played_by_items(track);
        let menu = self.tree.get_mut::<MenuButton>(self.ids.context);
        menu.expect("this widget is the menu").open_at(items);
        self.context.open_keyboards(track, picks);
    }
}
