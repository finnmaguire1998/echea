//! Which speakers or headphones people chose, what the list of them shows, the messages
//! about it and the file that remembers it.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fq_platform::outputs::{OutputDevice, OutputId, OutputList};
use fq_ui::menu::MenuItem;

use crate::more_outputs;

const FILE: &str = "sound-output.txt";
const MESSAGE_TIME: Duration = Duration::from_secs(10);
/// The longest name in a message, in characters.
const LONGEST_NAME: usize = 24;
const SAME: &str = "Same as the Mac";

/// Why the chosen output is not the one in use.
#[derive(Clone, Copy, PartialEq)]
enum Away {
    /// The stream could not use it, though the list still has it.
    Unseen,
    /// It is not in the list.
    Gone,
    /// It was gone, and the list has it again.
    Back,
}

/// The last choice, what is plugged in and what to say about it.
pub struct Outputs {
    /// Where the choice is remembered, if anywhere.
    file: Option<PathBuf>,
    /// The chosen output. `None` is the same as the Mac.
    chosen: Option<OutputDevice>,
    /// `None` until the first list arrives.
    list: Option<OutputList>,
    away: Option<Away>,
    /// What was in use in the last list that had any output.
    used: Option<OutputDevice>,
    message: Option<(String, Instant)>,
    /// The furthest pair of outputs that anything is to play on. 0 is the first.
    needed: u8,
    /// The output that went while something played on its further pairs. Until it is back or
    /// someone chooses another, everything plays on Main, because the further pairs of the
    /// next one may lead anywhere.
    lost: Option<OutputId>,
}

impl Outputs {
    /// Reads the last choice. Without a folder, it is not remembered.
    pub fn new(folder: Option<&Path>) -> Self {
        let file = folder.map(|folder| folder.join(FILE));
        let chosen = file.as_deref().and_then(read);
        Self {
            file,
            chosen,
            list: None,
            away: None,
            used: None,
            message: None,
            needed: 0,
            lost: None,
        }
    }

    /// How many pairs of outputs there are to use after the first.
    pub fn more_pairs(&self) -> u8 {
        if self.is_main_only() {
            return 0;
        }
        self.device_in_use().map_or(0, more_outputs::more_pairs)
    }

    /// Whether everything has to play on Main, whatever else the output in use has.
    pub fn is_main_only(&self) -> bool {
        self.lost.is_some()
    }

    /// Why there are no pairs after the first, if there are none.
    pub fn why_no_more(&self) -> &'static str {
        let device = self.device_in_use().filter(|_| self.is_main_only());
        if device.is_some_and(|device| more_outputs::more_pairs(device) > 0) {
            more_outputs::STANDS_IN
        } else {
            more_outputs::NO_MORE
        }
    }

    /// Call this before the devices or the choice change.
    pub fn set_needed(&mut self, output: u8) {
        self.needed = output;
    }

    /// Whether something has to play on Main, because its own outputs are not here.
    fn lacks_outputs(&self) -> bool {
        self.needed > self.more_pairs()
    }

    /// What to pass to `Sound::choose`. `None` is the same as the Mac.
    pub fn chosen(&self) -> Option<OutputId> {
        self.chosen.as_ref().map(|chosen| chosen.id.clone())
    }

    /// Takes in a new list. Returns whether the output in use has gone.
    pub fn show(&mut self, list: OutputList, playing: bool) -> bool {
        let first = self.list.is_none();
        let old = self.list.replace(list);
        // For a moment there can be none at all, which says nothing about any one of them.
        if self
            .list
            .as_ref()
            .is_some_and(|list| list.devices.is_empty())
        {
            return false;
        }
        let used = self.used.take();
        let gone = old.is_some()
            && used
                .as_ref()
                .is_some_and(|used| self.listed(&used.id).is_none());
        if let Some(used) = used.filter(|_| gone) {
            let before = self.lost.is_some();
            if more_outputs::more_pairs(&used) > 0 {
                self.lose(&used.id);
            }
            if playing {
                self.say(disconnected_while_playing(&used.name, self.lacks_outputs()));
            } else if !before && self.is_main_only() {
                self.say(disconnected(&short(&used.name), true));
            }
        }
        if let Some(chosen) = self.chosen.clone() {
            match self.listed(&chosen.id).cloned() {
                Some(found) => {
                    if self.away == Some(Away::Gone) {
                        self.away = Some(Away::Back);
                        if playing {
                            self.say(format!(
                                "{} is connected again. Sound returns to it when you stop.",
                                short(&found.name)
                            ));
                        }
                    }
                    // The Mac may have a new name for it.
                    if found.name != chosen.name {
                        self.chosen = Some(found);
                        self.remember();
                    }
                }
                None => {
                    let before = self.away.replace(Away::Gone);
                    if before.is_none() {
                        self.lose(&chosen.id);
                    }
                    let name = short(&chosen.name);
                    if first && before.is_none() {
                        let where_to = plays_on(self.lacks_outputs());
                        self.say(format!("{name} is not connected. {where_to}"));
                    } else if matches!(before, None | Some(Away::Back)) {
                        if !playing {
                            self.say(disconnected(&name, self.lacks_outputs()));
                        } else if before == Some(Away::Back) {
                            // What it said about its return is not true any more.
                            self.message = None;
                        }
                    }
                }
            }
        }
        self.follow_device();
        gone
    }

    /// The stream had to use the Mac's output instead. Ignored unless this is the chosen one.
    /// Returns whether it was in use until now.
    pub fn missing(&mut self, id: &OutputId, playing: bool) -> bool {
        let Some(chosen) = self.chosen.clone().filter(|chosen| chosen.id == *id) else {
            return false;
        };
        if self.away.is_some() {
            return false;
        }
        self.away = Some(match self.listed(id) {
            Some(_) => Away::Unseen,
            None => Away::Gone,
        });
        self.lose(id);
        if playing {
            self.say(disconnected_while_playing(
                &chosen.name,
                self.lacks_outputs(),
            ));
        } else {
            self.say(disconnected(&short(&chosen.name), self.lacks_outputs()));
        }
        self.follow_device();
        true
    }

    /// Chooses an item of the menu, and remembers it.
    pub fn choose(&mut self, item: usize) {
        let chosen = match item.checked_sub(1) {
            None => None,
            Some(index) => {
                let devices = self.list.as_ref().map(|list| &list.devices);
                let Some(device) = devices.and_then(|devices| devices.get(index)) else {
                    return;
                };
                Some(device.clone())
            }
        };
        self.chosen = chosen;
        self.away = None;
        self.lost = None;
        self.message = None;
        self.used = self.device_in_use().cloned();
        if self.list.is_some() && self.lacks_outputs() {
            let missing = more_outputs::name(self.needed);
            self.say(format!(
                "There is no {missing} on this output. What goes there plays on Main."
            ));
        }
        self.remember();
    }

    /// Whether the chosen output is back and not in use yet. Call it only while nothing
    /// plays. If so, call `Sound::choose` again.
    pub fn take_return(&mut self) -> bool {
        let Some(away) = self.away else { return false };
        let chosen = self.chosen.as_ref();
        let Some(found) = chosen.and_then(|chosen| self.listed(&chosen.id)) else {
            return false;
        };
        let name = short(&found.name);
        self.away = None;
        self.follow_device();
        // One that was never seen to go has not come back. This only tries it again.
        if away == Away::Back {
            self.say(format!("Sound plays on {name} again."));
        }
        true
    }

    pub fn items(&self) -> Vec<MenuItem> {
        let Some(list) = &self.list else {
            return vec![MenuItem::new(SAME)];
        };
        let default = list.default.as_ref().and_then(|id| self.listed(id));
        let same = default.map_or_else(
            || SAME.to_owned(),
            |default| format!("{SAME} ({})", default.name),
        );
        let mut items = vec![MenuItem::new(same)];
        for (index, device) in list.devices.iter().enumerate() {
            let item = MenuItem::new(&device.name);
            items.push(if index == 0 { item.line_above() } else { item });
        }
        if let Some(chosen) = &self.chosen
            && self.listed(&chosen.id).is_none()
        {
            let item = MenuItem::new(format!("{} (not connected)", chosen.name)).disabled();
            items.push(if list.devices.is_empty() {
                item.line_above()
            } else {
                item
            });
        }
        items
    }

    pub fn ticked(&self) -> Option<usize> {
        let Some(chosen) = &self.chosen else {
            return Some(0);
        };
        let devices = &self.list.as_ref()?.devices;
        let place = devices.iter().position(|device| device.id == chosen.id);
        Some(1 + place.unwrap_or(devices.len()))
    }

    /// For the button.
    pub fn in_use(&self) -> &str {
        match &self.list {
            None => "Sound output",
            Some(_) => self
                .device_in_use()
                .map_or("No output", |device| &device.name),
        }
    }

    pub fn message(&self) -> Option<&str> {
        let (text, until) = self.message.as_ref()?;
        (Instant::now() < *until).then_some(text)
    }

    /// How long the message has left, so that it can be taken down then.
    pub fn message_ends_in(&self, now: Instant) -> Option<Duration> {
        let (_, until) = self.message.as_ref()?;
        let left = until.saturating_duration_since(now);
        (!left.is_zero()).then_some(left)
    }

    /// What to say when an output is connected but does not work. `None` if there is no
    /// output at all.
    pub fn cannot_use(&self) -> Option<String> {
        let chosen = self.chosen.as_ref();
        let chosen = chosen.filter(|chosen| self.listed(&chosen.id).is_some());
        let device = chosen.or_else(|| self.device_in_use())?;
        Some(format!(
            "{} cannot be used right now. Trying again, or choose another.",
            short(&device.name)
        ))
    }

    /// Acts as if the message has been shown for long enough.
    #[cfg(test)]
    pub fn finish_message(&mut self) {
        if let Some((_, until)) = &mut self.message {
            *until = Instant::now();
        }
    }

    fn listed(&self, id: &OutputId) -> Option<&OutputDevice> {
        let devices = &self.list.as_ref()?.devices;
        devices.iter().find(|device| device.id == *id)
    }

    /// The output that sound plays on, or that the next sound will.
    fn device_in_use(&self) -> Option<&OutputDevice> {
        let chosen = self.chosen.as_ref().filter(|_| self.away.is_none());
        let chosen = chosen.and_then(|chosen| self.listed(&chosen.id));
        chosen.or_else(|| self.listed(self.list.as_ref()?.default.as_ref()?))
    }

    /// This output is not there any more. If something played on its further pairs, that is
    /// on Main from now on.
    fn lose(&mut self, id: &OutputId) {
        if self.needed > 0 && self.lost.is_none() {
            self.lost = Some(id.clone());
        }
    }

    /// Notes what is in use now.
    fn follow_device(&mut self) {
        self.used = self.device_in_use().cloned();
        let used = self.used.as_ref().map(|used| &used.id);
        self.lost.take_if(|lost| used == Some(&*lost));
    }

    fn say(&mut self, text: String) {
        self.message = Some((text, Instant::now() + MESSAGE_TIME));
    }

    /// Writes the choice down. If this fails, it lasts until the app closes.
    fn remember(&self) {
        let Some(file) = &self.file else { return };
        let Some(chosen) = &self.chosen else {
            let _ = fs::remove_file(file);
            return;
        };
        // A crash leaves the old choice or the new one, and never half of one.
        let new = file.with_extension("txt.new");
        let text = format!("{}\n{}\n", chosen.id.0, chosen.name);
        let _ = fs::write(&new, text).and_then(|()| fs::rename(&new, file));
    }
}

/// The chosen output, if the file has one.
fn read(file: &Path) -> Option<OutputDevice> {
    let text = fs::read_to_string(file).ok()?;
    let mut lines = text.lines();
    let (id, name) = (lines.next()?, lines.next()?);
    (lines.next().is_none() && !id.is_empty()).then(|| OutputDevice {
        // Only what the Mac lists is asked about this.
        channels: 0,
        id: OutputId(id.into()),
        name: name.into(),
    })
}

/// With `all_main`, something was on other outputs than Main, which the next one lacks.
fn disconnected_while_playing(name: &str, all_main: bool) -> String {
    let what = if all_main {
        "Press Play to hear everything on Main."
    } else {
        "Press Play to use another output."
    };
    format!("{} was disconnected. {what}", short(name))
}

fn disconnected(name: &str, all_main: bool) -> String {
    format!("{name} was disconnected. {}", plays_on(all_main))
}

fn plays_on(all_main: bool) -> &'static str {
    if all_main {
        "Everything plays on Main for now."
    } else {
        "Sound plays on the Mac’s output for now."
    }
}

/// Cut to fit in a message.
fn short(name: &str) -> String {
    match name.char_indices().nth(LONGEST_NAME) {
        None => name.into(),
        Some(_) => {
            let kept: String = name.chars().take(LONGEST_NAME - 1).collect();
            format!("{}…", kept.trim_end())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio::file_tests::Folder;

    fn device(name: &str) -> OutputDevice {
        OutputDevice {
            channels: 2,
            id: id(name),
            name: name.into(),
        }
    }

    fn id(name: &str) -> OutputId {
        OutputId(format!("{name} id"))
    }

    /// The first is the Mac's own choice.
    fn list(names: &[&str]) -> OutputList {
        OutputList {
            devices: names.iter().map(|name| device(name)).collect(),
            default: names.first().map(|name| id(name)),
        }
    }

    const SPEAKERS: &str = "Speakers";
    const PHONES: &str = "Headphones";

    fn both() -> OutputList {
        list(&[SPEAKERS, PHONES])
    }

    /// Shows both, and chooses the headphones.
    fn chose_phones() -> Outputs {
        let mut outputs = Outputs::new(None);
        outputs.show(both(), false);
        outputs.choose(2);
        outputs
    }

    const GONE_PLAYING: &str = "Headphones was disconnected. Press Play to use another output.";
    const GONE: &str = "Headphones was disconnected. Sound plays on the Mac’s output for now.";
    const AWAY: &str = "Headphones is not connected. Sound plays on the Mac’s output for now.";
    const BACK_PLAYING: &str = "Headphones is connected again. Sound returns to it when you stop.";
    const BACK: &str = "Sound plays on Headphones again.";

    #[test]
    fn before_a_list_there_is_only_the_mac() {
        let outputs = Outputs::new(None);
        assert_eq!(outputs.items(), [MenuItem::new("Same as the Mac")]);
        assert_eq!(outputs.ticked(), Some(0));
        assert_eq!(outputs.in_use(), "Sound output");
        assert_eq!(outputs.chosen(), None);
        assert_eq!(outputs.message(), None);
    }

    #[test]
    fn the_list_has_the_mac_then_every_output() {
        let mut outputs = Outputs::new(None);
        assert!(!outputs.show(both(), false));
        let items = [
            MenuItem::new("Same as the Mac (Speakers)"),
            MenuItem::new(SPEAKERS).line_above(),
            MenuItem::new(PHONES),
        ];
        assert_eq!(outputs.items(), items);
        assert_eq!(outputs.ticked(), Some(0));
        assert_eq!(outputs.in_use(), SPEAKERS);
        assert_eq!(outputs.message(), None);
    }

    #[test]
    fn with_no_outputs_the_button_says_so() {
        let mut outputs = Outputs::new(None);
        outputs.show(OutputList::default(), false);
        assert_eq!(outputs.in_use(), "No output");
        assert_eq!(outputs.items(), [MenuItem::new("Same as the Mac")]);
        assert_eq!(outputs.cannot_use(), None);
    }

    #[test]
    fn two_choices_in_a_row() {
        let mut outputs = chose_phones();
        assert_eq!(
            (outputs.chosen(), outputs.ticked()),
            (Some(id(PHONES)), Some(2))
        );
        assert_eq!(outputs.in_use(), PHONES);
        outputs.choose(1);
        assert_eq!(
            (outputs.chosen(), outputs.ticked()),
            (Some(id(SPEAKERS)), Some(1))
        );
        outputs.choose(0);
        assert_eq!((outputs.chosen(), outputs.ticked()), (None, Some(0)));
        outputs.choose(9);
        assert_eq!(outputs.chosen(), None, "there is no such item");
    }

    #[test]
    fn the_chosen_one_that_goes_while_the_song_plays() {
        let mut outputs = chose_phones();
        assert!(outputs.show(list(&[SPEAKERS]), true));
        assert_eq!(outputs.message(), Some(GONE_PLAYING));
        assert_eq!(outputs.in_use(), SPEAKERS);
        let away = MenuItem::new("Headphones (not connected)").disabled();
        assert_eq!(outputs.items().last(), Some(&away));
        assert_eq!(outputs.ticked(), Some(2));
        assert_eq!(outputs.chosen(), Some(id(PHONES)), "it is still chosen");
    }

    #[test]
    fn the_chosen_one_that_goes_while_nothing_plays() {
        let mut outputs = chose_phones();
        assert!(outputs.show(list(&[SPEAKERS]), false));
        assert_eq!(outputs.message(), Some(GONE));
    }

    #[test]
    fn the_macs_own_output_that_goes() {
        let mut outputs = Outputs::new(None);
        outputs.show(list(&[PHONES, SPEAKERS]), false);
        assert!(outputs.show(list(&[SPEAKERS]), false));
        assert_eq!(outputs.message(), None, "nothing stopped");
        outputs.show(list(&[PHONES, SPEAKERS]), true);
        assert!(outputs.show(list(&[SPEAKERS]), true));
        assert_eq!(outputs.message(), Some(GONE_PLAYING));
    }

    #[test]
    fn another_output_for_the_mac_is_not_one_that_has_gone() {
        let mut outputs = Outputs::new(None);
        outputs.show(both(), false);
        let mut moved = both();
        moved.default = Some(id(PHONES));
        assert!(!outputs.show(moved, true));
        assert_eq!(outputs.in_use(), PHONES);
        assert_eq!(outputs.message(), None);
    }

    #[test]
    fn an_empty_list_is_passed_over() {
        let mut outputs = chose_phones();
        assert!(!outputs.show(OutputList::default(), true));
        assert_eq!(outputs.message(), None);
        assert_eq!(outputs.in_use(), "No output");
        assert!(!outputs.show(both(), true));
        assert_eq!(outputs.message(), None);
        assert_eq!(outputs.in_use(), PHONES);
        // What was in use before the empty list can still be missed after it.
        outputs.show(OutputList::default(), true);
        assert!(outputs.show(list(&[SPEAKERS]), true));
    }

    #[test]
    fn an_output_that_goes_and_returns_twice() {
        let mut outputs = chose_phones();
        for _ in 0..2 {
            assert!(outputs.show(list(&[SPEAKERS]), true));
            assert!(!outputs.take_return(), "it is not back");
            assert!(!outputs.show(both(), true));
            assert_eq!(outputs.message(), Some(BACK_PLAYING));
            assert_eq!(outputs.in_use(), SPEAKERS, "not while the song plays");
            assert!(outputs.take_return());
            assert_eq!(outputs.message(), Some(BACK));
            assert_eq!(outputs.in_use(), PHONES);
            assert!(!outputs.take_return(), "it is in use already");
        }
    }

    #[test]
    fn one_that_returns_and_goes_again_before_it_is_used() {
        let mut outputs = chose_phones();
        outputs.show(list(&[SPEAKERS]), true);
        outputs.show(both(), true);
        assert!(!outputs.show(list(&[SPEAKERS]), true), "it was not in use");
        assert_eq!(outputs.message(), None);
        outputs.show(both(), false);
        outputs.show(list(&[SPEAKERS]), false);
        assert_eq!(outputs.message(), Some(GONE));
    }

    #[test]
    fn the_chosen_one_is_away_when_the_app_starts() {
        let folder = Folder::new();
        std::fs::write(folder.join(FILE), "Headphones id\nHeadphones\n").unwrap();
        let mut outputs = Outputs::new(Some(&folder.join("")));
        assert_eq!(outputs.chosen(), Some(id(PHONES)));
        assert_eq!(outputs.in_use(), "Sound output");
        assert!(!outputs.show(list(&[SPEAKERS]), false));
        assert_eq!(outputs.message(), Some(AWAY));
        assert_eq!(outputs.in_use(), SPEAKERS);
        outputs.show(list(&[SPEAKERS]), false);
        outputs.show(both(), false);
        assert!(outputs.take_return());
        assert_eq!(outputs.message(), Some(BACK));
    }

    #[test]
    fn the_stream_can_be_first_to_say_that_one_has_gone() {
        let mut outputs = chose_phones();
        assert!(
            !outputs.missing(&id(SPEAKERS), true),
            "it is not the chosen one"
        );
        assert!(outputs.missing(&id(PHONES), true));
        assert_eq!(outputs.message(), Some(GONE_PLAYING));
        assert!(!outputs.missing(&id(PHONES), true), "only the first counts");
        assert!(
            !outputs.show(list(&[SPEAKERS]), false),
            "only the first counts"
        );
        assert_eq!(outputs.message(), Some(GONE_PLAYING));
    }

    #[test]
    fn the_list_can_be_first_to_say_that_one_has_gone() {
        let mut outputs = chose_phones();
        assert!(outputs.show(list(&[SPEAKERS]), true));
        assert!(!outputs.missing(&id(PHONES), false));
        assert_eq!(outputs.message(), Some(GONE_PLAYING));
    }

    #[test]
    fn one_that_the_stream_missed_and_the_list_still_has_is_tried_again_quietly() {
        let mut outputs = chose_phones();
        assert!(outputs.missing(&id(PHONES), false));
        assert_eq!(outputs.message(), Some(GONE));
        assert_eq!(outputs.in_use(), SPEAKERS);
        assert!(outputs.take_return());
        assert_eq!(outputs.message(), Some(GONE), "it was never seen to go");
        assert_eq!(outputs.in_use(), PHONES);
    }

    #[test]
    fn choosing_takes_effect_at_once_and_clears_what_was_said() {
        let mut outputs = chose_phones();
        outputs.show(list(&[SPEAKERS]), true);
        outputs.show(both(), true);
        outputs.choose(2);
        assert_eq!(outputs.in_use(), PHONES);
        assert_eq!(outputs.message(), None);
        assert!(!outputs.take_return());
    }

    #[test]
    fn a_message_lasts_ten_seconds() {
        let mut outputs = chose_phones();
        outputs.show(list(&[SPEAKERS]), false);
        let now = Instant::now();
        let left = outputs.message_ends_in(now).unwrap();
        assert!(left > Duration::from_secs(9) && left <= Duration::from_secs(10));
        outputs.finish_message();
        assert_eq!(outputs.message(), None);
        assert_eq!(outputs.message_ends_in(Instant::now()), None);
    }

    #[test]
    fn long_names_are_cut_in_messages_only() {
        let long = "A very long name of some headphones";
        let mut outputs = Outputs::new(None);
        outputs.show(list(&[SPEAKERS, long]), false);
        outputs.choose(2);
        assert_eq!(outputs.in_use(), long);
        assert!(
            outputs
                .cannot_use()
                .unwrap()
                .starts_with("A very long name of som… cannot")
        );
        outputs.show(list(&[SPEAKERS]), false);
        let said = outputs.message().unwrap();
        assert!(said.starts_with("A very long name of som… was"), "{said}");
        assert_eq!(short("Studio Display Speakers"), "Studio Display Speakers");
    }

    #[test]
    fn one_that_is_connected_and_does_not_work() {
        let outputs = chose_phones();
        assert_eq!(
            outputs.cannot_use().unwrap(),
            "Headphones cannot be used right now. Trying again, or choose another."
        );
        let mut outputs = Outputs::new(None);
        outputs.show(both(), false);
        assert!(outputs.cannot_use().unwrap().starts_with("Speakers cannot"));
    }

    #[test]
    fn the_choice_is_written_down_and_read_again() {
        let folder = Folder::new();
        let here = folder.join("");
        let mut outputs = Outputs::new(Some(&here));
        outputs.show(both(), false);
        outputs.choose(2);
        let written = std::fs::read_to_string(folder.join(FILE)).unwrap();
        assert_eq!(written, "Headphones id\nHeadphones\n");
        assert_eq!(Outputs::new(Some(&here)).chosen(), Some(id(PHONES)));
        outputs.choose(0);
        assert!(!folder.join(FILE).exists());
        assert_eq!(Outputs::new(Some(&here)).chosen(), None);
    }

    #[test]
    fn a_new_name_for_the_chosen_one_is_written_down() {
        let folder = Folder::new();
        let here = folder.join("");
        let mut outputs = Outputs::new(Some(&here));
        outputs.show(both(), false);
        outputs.choose(2);
        let mut renamed = both();
        renamed.devices[1].name = "Mine".into();
        outputs.show(renamed, false);
        assert_eq!(outputs.in_use(), "Mine");
        let written = std::fs::read_to_string(folder.join(FILE)).unwrap();
        assert_eq!(written, "Headphones id\nMine\n");
    }

    #[test]
    fn a_file_that_cannot_be_read_means_the_macs_output() {
        let folder = Folder::new();
        let here = folder.join("");
        for text in ["", "only one line\n", "\nno id\n", "one\ntwo\nthree\n"] {
            std::fs::write(folder.join(FILE), text).unwrap();
            assert_eq!(Outputs::new(Some(&here)).chosen(), None, "{text:?}");
        }
    }

    #[test]
    fn a_folder_that_cannot_be_written_keeps_the_choice_until_the_app_closes() {
        let folder = Folder::new();
        let mut outputs = Outputs::new(Some(&folder.join("not there")));
        outputs.show(both(), false);
        outputs.choose(2);
        assert_eq!(outputs.chosen(), Some(id(PHONES)));
    }
}
