//! Changing shortcuts in the box, by mouse and by keyboard.

use std::fs;

use fq_ui::{finder::Row, tree::Modifiers};

use super::{
    action_tests::{COMMAND, SMALLEST, busy},
    file_tests::Folder,
    shortcuts::DAMAGED,
    tests::Test,
    *,
};
use crate::{
    actions::{FOR_THE_MAC, Keys as Shortcut, NEEDS_COMMAND, ONLY_COMMAND, all},
    track_list::Choice,
};

const DUPLICATE: ActionId = ActionId::Note(NoteAction::Duplicate);
const PLAIN: Modifiers = Modifiers {
    command: false,
    ..COMMAND
};
const SHIFT: Modifiers = Modifiers {
    shift: true,
    ..COMMAND
};
const WAITING: &str = "Hold ⌘ and press a key.";
const FORGOTTEN: &str = "This shortcut will be forgotten when you quit.";

impl Test {
    fn press_key(&mut self, key: Key, modifiers: Modifiers, repeat: bool) {
        self.send(Event::KeyDown {
            key,
            modifiers,
            repeat,
        });
    }

    /// Presses a letter as the window does, which also types it without Command.
    fn hold_letter(&mut self, letter: char, modifiers: Modifiers) {
        for repeat in [false, true, true] {
            self.press_key(Key::Character(letter), modifiers, repeat);
            if !modifiers.command && !modifiers.control {
                self.send(Event::Text(letter.into()));
            }
        }
    }

    /// Opens the box if needed, and highlights an action.
    fn highlight(&mut self, action: ActionId) {
        if !self.is_open() {
            self.studio.run(ActionId::Find, false, &mut self.text);
            self.studio.layout(self.size, &mut self.text);
        }
        let name = self.studio.name_of(action);
        self.shortcut('a');
        self.send(Event::Text(name));
        let mut rows = self.studio.finding.rows.iter();
        let place = rows.position(|other| *other == action).unwrap();
        (0..place).for_each(|_| self.key(Key::Down));
    }

    fn start(&mut self, action: ActionId) {
        self.highlight(action);
        self.key(Key::Tab);
    }

    /// Gives an action keys that are free.
    fn give(&mut self, action: ActionId, letter: char) {
        self.start(action);
        self.shortcut(letter);
        assert_eq!(self.asked(), "", "{letter} was free");
        self.key(Key::Escape);
        assert!(!self.is_open());
    }

    /// What the box asks or says, if anything.
    fn asked(&self) -> String {
        let question = self.finder().question();
        question.map_or(String::new(), |question| question.text.clone())
    }

    fn buttons(&self) -> Vec<String> {
        let question = self.finder().question();
        question.map_or(Vec::new(), |question| question.buttons.clone())
    }

    fn row_shown(&self) -> &Row {
        &self.finder().rows()[self.finder().highlighted()]
    }

    fn click_answer(&mut self, name: &str) {
        let place = self.buttons().iter().position(|button| button == name);
        let place = place.unwrap_or_else(|| panic!("there is no {name}"));
        let area = self.finder().answer_areas(self.size)[place];
        let point = [area.x + area.w / 2.0, area.y + area.h / 2.0];
        self.drag(point, point);
    }

    fn click_keys(&mut self) {
        let finder = self.finder();
        let area = finder.keys_area(finder.highlighted(), self.size);
        let area = area.expect("the row shows its keys");
        let point = [area.x + area.w / 2.0, area.y + area.h / 2.0];
        self.drag(point, point);
    }

    /// The keys that Find shows beside an action.
    fn row_keys(&mut self, action: ActionId) -> String {
        self.highlight(action);
        let keys = self.row_shown().keys.clone();
        self.key(Key::Escape);
        keys.unwrap_or_default()
    }

    fn keys_of(&self, action: ActionId) -> String {
        let keys = self.studio.shortcuts.keys(action);
        keys.map_or(String::new(), Shortcut::shown)
    }

    /// The keys that the menu beside the notes shows for Duplicate.
    fn in_menu(&self, keys: &str) -> bool {
        let menu = self
            .studio
            .tree
            .get::<MenuButton>(self.studio.ids.note_menu);
        let expected = MenuItem::new("Duplicate").shortcut(keys);
        let faint = expected.clone().disabled();
        let mut items = menu.unwrap().items().iter();
        items.any(|item| [&expected, &faint].contains(&item))
    }
}

#[test]
fn free_keys_are_used_at_once_by_keyboard_and_by_mouse() {
    for by_mouse in [false, true] {
        let mut t = busy(0);
        let notes = t.notes().len();
        t.highlight(DUPLICATE);
        assert_eq!(t.row_shown().keys.as_deref(), Some("⌘D"));
        if by_mouse {
            t.click_keys();
        } else {
            t.key(Key::Tab);
        }
        assert_eq!(t.asked(), WAITING);
        assert_eq!(t.buttons(), ["Cancel", "No shortcut"]);
        t.hold_letter('j', COMMAND);
        assert!(t.is_open());
        assert_eq!(t.asked(), "");
        assert_eq!(t.row_shown().keys.as_deref(), Some("⌘J"));
        assert!(t.in_menu("⌘J"));
        t.key(Key::Escape);
        assert!(!t.is_open());
        assert_eq!(t.notes().len(), notes, "nothing was done meanwhile");
        // The old keys do nothing, and the new ones do it.
        t.shortcut('d');
        assert_eq!(t.notes().len(), notes);
        t.shortcut('j');
        assert!(t.notes().len() > notes);
        // It is not a part of the song.
        while t.undo() {}
        assert_eq!(t.keys_of(DUPLICATE), "⌘J");
    }
}

#[test]
fn the_help_of_a_button_follows_its_keys() {
    let folder = Folder::new();
    let mut t = folder.launch();
    t.resize((1280.0, 800.0));
    let hint = |t: &mut Test, id| {
        t.leave();
        t.move_to(t.middle(id));
        t.rest();
        t.help().unwrap()
    };
    let buttons = |t: &Test| {
        let ids = &t.studio.ids;
        [
            (ids.undo, "Undo", ActionId::Undo),
            (ids.redo, "Redo", ActionId::Redo),
            (ids.record, "Record", ActionId::Record),
            (ids.click, "Turn the metronome on", ActionId::Metronome),
            (ids.draw, "Turn draw off", ActionId::Draw),
            (ids.snap, "Turn snap off", ActionId::Snap),
            (ids.export, "Export", ActionId::Export),
            (ids.find, "Find", ActionId::Find),
            (ids.expand, "Expand", ActionId::Expand),
            (
                ids.quantise,
                "Quantise",
                ActionId::Note(NoteAction::Quantise),
            ),
            (ids.show_keys, "Keys", ActionId::ShowKeys),
        ]
    };
    let usual = buttons(&t).map(|(id, ..)| hint(&mut t, id));
    assert_eq!(usual[0], "Undo ⌘Z");
    let mut letters = "jypzmrg4ibw".chars();
    for (id, name, action) in buttons(&t) {
        let letter = letters.next().unwrap();
        t.give(action, letter);
        let expected = format!("{name} ⌘{}", letter.to_ascii_uppercase());
        let said = hint(&mut t, id);
        assert!(said.starts_with(&expected), "{said}");
    }
    // They are there the next time.
    let mut t = folder.launch();
    t.resize((1280.0, 800.0));
    let undo = t.studio.ids.undo;
    assert_eq!(hint(&mut t, undo), "Undo ⌘J");
    // None at all, and then all of the usual ones.
    t.start(ActionId::Undo);
    t.click_answer("No shortcut");
    t.key(Key::Escape);
    assert_eq!(hint(&mut t, undo), "Undo");
    t.studio.run(ActionId::RestoreShortcuts, false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    t.click_answer("Restore all");
    t.key(Key::Escape);
    assert_eq!(buttons(&t).map(|(id, ..)| hint(&mut t, id)), usual);
}

#[test]
fn an_action_without_keys_can_have_some() {
    let mut t = Test::new();
    t.highlight(ActionId::Snap);
    assert_eq!(t.row_shown().keys, None);
    t.click_keys();
    assert_eq!(t.buttons(), ["Cancel"]);
    t.press_key(Key::PageUp, SHIFT, false);
    assert_eq!(t.row_shown().keys.as_deref(), Some("⇧⌘ Page Up"));
    t.key(Key::Escape);
    assert!(t.studio.roll().snap());
    t.press_key(Key::PageUp, SHIFT, false);
    assert!(!t.studio.roll().snap());
}

#[test]
fn whatever_is_allowed_works_from_the_grid_and_from_a_button() {
    use Key::*;
    let named = [
        Up, Down, Left, Right, Home, End, PageUp, PageDown, Enter, Backspace, Delete,
    ];
    let characters = "bfgijlmpqtwy123456789[];',./\\é".chars().map(Character);
    let mut t = busy(0);
    let song = t.studio.song().clone();
    for key in named.into_iter().chain(characters) {
        for held in [COMMAND, SHIFT] {
            let Ok(keys) = Shortcut::chosen(key, held) else {
                continue;
            };
            if t.studio.shortcuts.action(keys).is_some() {
                continue;
            }
            t.studio.shortcuts.set(ActionId::Metronome, Some(keys));
            let [name, _, volume, ..] = t.row(0);
            for id in [
                t.studio.ids.roll,
                t.studio.ids.snap,
                t.studio.ids.tabs,
                name,
                volume,
            ] {
                t.focus(id);
                let before = t.studio.sound.has_metronome();
                t.press_key(key, held, false);
                assert_ne!(t.studio.sound.has_metronome(), before, "{keys:?} in {id:?}");
            }
        }
    }
    assert_eq!(*t.studio.song(), song);
}

#[test]
fn taken_keys_name_the_other_action_first() {
    const TEXT: &str = "⌘E is for Export. Use it for Duplicate instead?";
    let accept: [fn(&mut Test); 2] = [|t| t.key(Key::Enter), |t| t.click_answer("Use it here")];
    let refuse: [fn(&mut Test); 3] = [
        |t| t.key(Key::Escape),
        |t| t.click_answer("Cancel"),
        |t| t.drag([5.0, 5.0], [5.0, 5.0]),
    ];
    for (accepts, answer) in accept
        .map(|answer| (true, answer))
        .into_iter()
        .chain(refuse.map(|answer| (false, answer)))
    {
        let mut t = busy(0);
        t.start(DUPLICATE);
        t.hold_letter('e', COMMAND);
        assert_eq!(t.asked(), TEXT);
        assert_eq!(t.buttons(), ["Cancel", "Use it here"]);
        assert_eq!(t.keys_of(ActionId::Export), "⌘E", "nothing changed yet");
        // Neither a bare letter nor its text answers.
        t.hold_letter('x', PLAIN);
        assert_eq!(t.asked(), TEXT);
        answer(&mut t);
        assert!(t.is_open());
        assert_eq!(t.asked(), "");
        let expected = if accepts {
            ["⌘E", ""]
        } else {
            ["⌘D", "⌘E"]
        };
        assert_eq!(
            [t.keys_of(DUPLICATE), t.keys_of(ActionId::Export)],
            expected
        );
        assert_eq!(t.studio.next_request(), None, "nothing was exported");
    }
    // Other keys are another try.
    let mut t = Test::new();
    t.start(DUPLICATE);
    t.shortcut('e');
    t.shortcut('j');
    assert_eq!(t.keys_of(DUPLICATE), "⌘J");
    assert_eq!(t.keys_of(ActionId::Export), "⌘E");
}

#[test]
fn its_own_keys_end_the_question() {
    let mut t = Test::new();
    t.start(DUPLICATE);
    t.hold_letter('d', COMMAND);
    assert_eq!((t.asked(), t.keys_of(DUPLICATE)), ("".into(), "⌘D".into()));
    assert!(t.studio.shortcuts.are_default());
}

#[test]
fn keys_that_are_not_allowed_say_why_and_it_keeps_waiting() {
    let mut t = Test::with_keys();
    t.start(DUPLICATE);
    let typed = t.finder().text().to_owned();
    let option = Modifiers {
        word: true,
        ..COMMAND
    };
    let control = Modifiers {
        control: true,
        ..COMMAND
    };
    for (key, held, reason) in [
        (Key::Character('a'), PLAIN, NEEDS_COMMAND),
        (Key::Space, PLAIN, NEEDS_COMMAND),
        (Key::Tab, PLAIN, NEEDS_COMMAND),
        (Key::Down, PLAIN, NEEDS_COMMAND),
        (Key::Character('j'), option, ONLY_COMMAND),
        (Key::Character('j'), control, ONLY_COMMAND),
        (Key::Character('q'), COMMAND, FOR_THE_MAC),
        (Key::Character('h'), COMMAND, FOR_THE_MAC),
    ] {
        t.press_key(key, held, false);
        assert_eq!(t.asked(), reason, "{key:?}");
        assert_eq!(t.buttons(), ["Cancel", "No shortcut"]);
    }
    // These do not reach the app on a Mac.
    t.press_key(Key::Tab, COMMAND, false);
    assert_eq!(t.asked(), FOR_THE_MAC);
    // The letters neither type nor play.
    t.play('a');
    t.lift('a');
    assert_eq!(t.held(), [0; 0]);
    assert!(!t.studio.is_playing());
    assert_eq!(t.finder().text(), typed);
    t.shortcut('j');
    assert_eq!(t.keys_of(DUPLICATE), "⌘J");
}

#[test]
fn no_shortcut_takes_the_keys_away() {
    let ways: [fn(&mut Test); 3] = [
        |t| t.key(Key::Delete),
        |t| [false, true, true].map(|held| t.press_key(Key::Backspace, PLAIN, held))[0],
        |t| t.click_answer("No shortcut"),
    ];
    for way in ways {
        let mut t = busy(0);
        let notes = t.notes().len();
        t.start(DUPLICATE);
        way(&mut t);
        assert!(t.is_open() && t.asked().is_empty());
        assert_eq!(t.finder().text(), "Duplicate", "a held key deletes no text");
        assert_eq!(
            (t.row_shown().keys.as_deref(), t.keys_of(DUPLICATE)),
            (None, "".into())
        );
        t.key(Key::Escape);
        t.shortcut('d');
        assert_eq!(t.notes().len(), notes);
    }
}

#[test]
fn the_usual_keys_can_come_back() {
    let mut t = Test::new();
    t.start(DUPLICATE);
    t.shortcut('j');
    t.key(Key::Tab);
    assert_eq!(t.buttons(), ["Cancel", "No shortcut", "Use ⌘D again"]);
    t.click_answer("Use ⌘D again");
    assert_eq!((t.asked(), t.keys_of(DUPLICATE)), ("".into(), "⌘D".into()));
    // Something else may have them by now.
    t.start(ActionId::Snap);
    t.shortcut('d');
    t.key(Key::Enter);
    t.start(DUPLICATE);
    assert_eq!(t.buttons(), ["Cancel", "Use ⌘D again"]);
    t.click_answer("Use ⌘D again");
    assert_eq!(
        t.asked(),
        "⌘D is for Turn snap off. Use it for Duplicate instead?"
    );
    t.key(Key::Enter);
    assert_eq!(
        (t.keys_of(DUPLICATE), t.keys_of(ActionId::Snap)),
        ("⌘D".into(), "".into())
    );
    assert!(t.studio.shortcuts.are_default());
}

#[test]
fn cancelling_changes_nothing_and_the_box_stays_open() {
    let ways: [fn(&mut Test); 4] = [
        |t| [false, true].map(|held| t.press_key(Key::Escape, PLAIN, held))[0],
        |t| t.click_answer("Cancel"),
        |t| t.drag([5.0, 5.0], [5.0, 5.0]),
        |t| t.click_keys(),
    ];
    for way in ways {
        let mut t = Test::new();
        t.start(DUPLICATE);
        way(&mut t);
        assert!(t.is_open() && t.asked().is_empty());
        assert!(t.studio.shortcuts.are_default());
        assert_eq!(t.row_shown().name, "Duplicate");
    }
}

#[test]
fn fixed_keys_tracks_and_effects_say_why_they_cannot_change() {
    let mut t = Test::new();
    let track = ActionId::ChooseTrack(t.ids()[0]);
    let echo = ActionId::AddEffect(fq_devices::echo::ID);
    t.studio.run(echo, false, &mut t.text);
    let effect = ActionId::ShowEffect(t.studio.effect_at(0).unwrap());
    for (action, text) in [
        (ActionId::Play, "These keys cannot be changed."),
        (track, "A track belongs to one song, so it cannot have one."),
        (
            effect,
            "An effect belongs to one song, so it cannot have one.",
        ),
    ] {
        t.start(action);
        assert_eq!((t.asked().as_str(), t.buttons().len()), (text, 0));
        // It says so until the next key, which does what it always does.
        t.key(Key::Down);
        assert_eq!(t.asked(), "");
        t.key(Key::Up);
        t.key(Key::Tab);
        t.key(Key::Enter);
        assert!(!t.is_open());
    }
    assert!(t.studio.is_playing());
}

#[test]
fn the_keys_that_stop_all_sound_can_change_and_be_given_away() {
    let mut t = Test::new();
    // While the box asks for new keys, they are an answer.
    t.start(ActionId::Export);
    t.shortcut('.');
    assert_ne!(t.status(), "All sound stopped.");
    t.key(Key::Enter);
    assert_eq!(t.keys_of(ActionId::Export), "⌘.");
    t.key(Key::Escape);
    t.shortcut('.');
    assert_ne!(t.status(), "All sound stopped.");
}

#[test]
fn every_action_but_the_fixed_ones_can_have_other_keys() {
    let fixed = all().into_iter().filter(|action| !action.can_change_keys());
    let fixed: Vec<_> = fixed.collect();
    let notes = [
        NoteAction::Delete,
        NoteAction::OctaveUp,
        NoteAction::OctaveDown,
    ];
    let mut expected = vec![ActionId::Play, ActionId::PlayOn];
    expected.extend(notes.map(ActionId::Note));
    expected.extend(crate::pads::Way::ALL.map(ActionId::MovePad));
    assert_eq!(fixed, expected);
}

#[test]
fn restoring_asks_first_and_puts_everything_back() {
    let restore = ActionId::RestoreShortcuts;
    let folder = Folder::new();
    let mut t = folder.start();
    assert_eq!(t.reason(restore), Some("None have been changed."));
    // Swap two.
    t.start(DUPLICATE);
    t.shortcut('e');
    t.key(Key::Enter);
    t.start(ActionId::Export);
    t.shortcut('d');
    t.highlight(restore);
    t.press_key(Key::Enter, PLAIN, false);
    t.press_key(Key::Enter, PLAIN, true);
    assert_eq!(t.asked(), "Put every shortcut back as it was at first?");
    assert_eq!(t.buttons(), ["Cancel", "Restore all"]);
    t.shortcut('s');
    t.key(Key::Escape);
    assert!(t.is_open());
    assert_eq!(
        (t.keys_of(DUPLICATE), t.keys_of(ActionId::Export)),
        ("⌘E".into(), "⌘D".into())
    );
    t.key(Key::Enter);
    t.key(Key::Enter);
    assert!(t.is_open() && t.asked().is_empty());
    assert_eq!(t.row_shown().note, "None have been changed.");
    assert!(t.studio.shortcuts.are_default() && t.in_menu("⌘D"));
    drop(t);
    assert!(folder.launch().studio.shortcuts.are_default());
}

#[test]
fn restoring_can_have_a_shortcut_that_opens_the_box_to_ask() {
    let mut t = Test::new();
    t.give(ActionId::RestoreShortcuts, 'j');
    t.shortcut('j');
    assert!(t.is_open());
    assert!(t.asked().starts_with("Put every shortcut back"));
    assert_eq!(t.row_shown().name, "Restore all shortcuts");
    t.click_answer("Restore all");
    assert!(t.studio.shortcuts.are_default());
}

#[test]
fn the_box_itself_can_have_other_keys_or_none() {
    let mut t = Test::new();
    t.give(ActionId::Find, 'j');
    t.shortcut('k');
    assert!(!t.is_open());
    t.shortcut('j');
    assert!(t.is_open());
    // It opens and closes with them.
    t.shortcut('j');
    assert!(!t.is_open());
    t.start(ActionId::Find);
    t.key(Key::Delete);
    t.key(Key::Escape);
    t.shortcut('j');
    assert!(!t.is_open());
    t.click_on(t.studio.ids.find);
    assert!(t.is_open());
}

#[test]
fn it_waits_while_another_app_is_in_front() {
    let mut t = Test::new();
    t.start(DUPLICATE);
    t.studio.set_window_active(false);
    t.studio.update();
    t.studio.set_window_active(true);
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.asked(), WAITING);
    t.shortcut('j');
    assert_eq!(t.keys_of(DUPLICATE), "⌘J");
}

#[test]
fn it_waits_while_a_question_about_the_song_is_answered() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 4);
    t.start(DUPLICATE);
    // As ⌘Q does, which the Mac takes before the box can.
    t.studio.ask_to_quit(&mut t.text);
    t.press("Do you want to save", "Cancel");
    assert_eq!(t.asked(), WAITING);
    t.shortcut('j');
    assert_eq!(t.keys_of(DUPLICATE), "⌘J");
}

#[test]
fn a_song_plays_and_records_on_while_it_waits() {
    let mut t = Test::with_keys();
    t.shortcut('r');
    t.wait(4_800);
    t.start(DUPLICATE);
    t.key(Key::Space);
    t.shortcut('r');
    t.shortcut('s');
    assert!(t.studio.is_playing() && t.is_recording());
    assert_eq!(t.studio.next_request(), None);
    assert_eq!(t.asked(), "⌘S is for Save. Use it for Duplicate instead?");
}

#[test]
fn it_fits_the_smallest_window() {
    let mut t = busy(0);
    t.resize(SMALLEST);
    t.start(ActionId::Export);
    t.press_key(Key::Up, COMMAND, false);
    for area in t.finder().answer_areas(t.size) {
        assert!(area.y + area.h <= SMALLEST.1 && area.x + area.w <= SMALLEST.0);
    }
    t.click_answer("Use it here");
    assert_eq!(t.keys_of(ActionId::Export), "⌘↑");
}

#[test]
fn a_button_that_is_held_down_answers_only_its_own_question() {
    let mut t = Test::new();
    t.start(DUPLICATE);
    // Where "Use it here" comes next.
    let area = t.finder().answer_areas(t.size)[1];
    let point = [area.x + 5.0, area.y + 5.0];
    t.send(Event::PointerDown {
        point,
        clicks: 1,
        modifiers: PLAIN,
    });
    t.shortcut('e');
    t.send(Event::PointerUp { point });
    assert!(t.asked().starts_with("⌘E is for Export."));
    assert!(t.studio.shortcuts.are_default());
}

#[test]
fn what_it_says_goes_away_on_screen_too() {
    let mut t = Test::new();
    t.start(ActionId::Play);
    assert_eq!(t.asked(), "These keys cannot be changed.");
    // Nothing else changes with this key.
    let redraw = t.send(Event::KeyDown {
        key: Key::Character('j'),
        modifiers: COMMAND,
        repeat: false,
    });
    assert!(redraw && t.asked().is_empty());
}

// The file.

#[test]
fn every_change_is_there_the_next_time() {
    let folder = Folder::new();
    let mut t = folder.start();
    let file = folder.join("Data/settings.json");
    assert!(!file.exists(), "there is nothing to keep yet");
    t.start(DUPLICATE);
    t.shortcut('e');
    t.key(Key::Enter);
    assert_eq!(t.status().find("forgotten"), None);
    // A crash straight after must not lose it.
    drop(t);
    let mut t = folder.launch();
    assert_eq!(
        (t.keys_of(DUPLICATE), t.keys_of(ActionId::Export)),
        ("⌘E".into(), "".into())
    );
    assert!(t.in_menu("⌘E"));
    t.start(DUPLICATE);
    t.shortcut('d');
    t.start(ActionId::Export);
    t.shortcut('e');
    drop(t);
    assert!(folder.launch().studio.shortcuts.are_default());
    assert!(!fs::read_to_string(file).unwrap().contains("cmd"));
}

#[test]
fn a_damaged_file_is_kept_and_the_app_says_so() {
    let folder = Folder::new();
    drop(folder.start());
    fs::write(folder.join("Data/settings.json"), "{oh no").unwrap();
    let mut t = folder.launch();
    assert_eq!(t.status(), DAMAGED);
    assert!(t.studio.shortcuts.are_default());
    t.give(DUPLICATE, 'j');
    assert_ne!(t.status(), DAMAGED);
    let kept = fs::read_to_string(folder.join("Data/settings-damaged.json"));
    assert_eq!(kept.unwrap(), "{oh no");
    drop(t);
    let t = folder.launch();
    assert_eq!(t.keys_of(DUPLICATE), "⌘J");
    assert_ne!(t.status(), DAMAGED);
}

#[test]
fn without_a_place_for_the_file_it_says_that_a_change_will_not_last() {
    let mut t = Test::new();
    t.give(DUPLICATE, 'j');
    // It still says so once the box has closed and people can see it.
    assert_eq!(t.status(), FORGOTTEN);
    t.key(Key::Down);
    assert_ne!(t.status(), FORGOTTEN);
    assert_eq!(t.keys_of(DUPLICATE), "⌘J");
}

#[test]
fn the_last_choice_wins_between_two_copies_of_the_app() {
    let folder = Folder::new();
    let (mut one, mut two) = (folder.start(), folder.launch());
    one.give(ActionId::Record, 'j');
    two.give(DUPLICATE, 'j');
    let after = folder.launch();
    assert_eq!(after.keys_of(DUPLICATE), "⌘J");
    assert_eq!(after.keys_of(ActionId::Record), "");
    // Restoring in one also takes back what the other changed.
    two.highlight(ActionId::RestoreShortcuts);
    two.key(Key::Enter);
    two.key(Key::Enter);
    assert!(folder.launch().studio.shortcuts.are_default());
}

#[test]
fn restoring_says_that_shortcuts_come_back_only_if_they_were_saved() {
    let restore = |t: &mut Test| {
        t.highlight(ActionId::RestoreShortcuts);
        t.key(Key::Enter);
        t.key(Key::Enter);
        assert!(t.studio.shortcuts.are_default());
        t.key(Key::Escape);
        t.status().contains("will be back")
    };
    // There is no folder, so nothing was ever saved.
    let mut t = Test::new();
    t.give(DUPLICATE, 'j');
    assert!(!restore(&mut t));
    assert_ne!(t.status(), FORGOTTEN);
    // These were saved, but the file can no longer be changed.
    let folder = Folder::new();
    let mut t = folder.start();
    t.give(DUPLICATE, 'j');
    let new = folder.join("Data/settings.json.new");
    fs::create_dir(&new).unwrap();
    assert!(restore(&mut t));
    drop(t);
    assert_eq!(folder.launch().keys_of(DUPLICATE), "⌘J");
}

#[test]
fn command_2_and_1_change_the_tab() {
    let mut t = Test::new();
    t.shortcut('2');
    assert_eq!(t.shown_panel(), SOUND);
    t.shortcut('1');
    assert_eq!(t.shown_panel(), NOTES);
}

#[test]
fn the_keys_give_the_panel_the_keyboard() {
    let mut t = Test::new();
    t.click(60, 0);
    t.focus(t.studio.ids.tempo);
    t.shortcut('2');
    let sound = t.studio.ids.sound.focus;
    assert_eq!(t.focused(), Some(sound));
    t.key(Key::Tab);
    assert_ne!(t.focused(), Some(sound), "Tab goes through its controls");
    t.shortcut('1');
    assert_eq!(t.focused(), Some(t.studio.ids.roll));
    t.shortcut('a');
    assert_eq!(t.chosen().len(), 1, "Command A works on the notes at once");
}

#[test]
fn the_keys_of_the_tab_that_shows_only_move_the_keyboard() {
    for (keys, index) in [('1', NOTES), ('2', SOUND)] {
        let mut t = Test::new();
        t.shortcut(keys);
        let panel = t.focused();
        t.focus(t.studio.ids.tempo);
        let song = t.studio.song().clone();
        t.shortcut(keys);
        assert_eq!(t.shown_panel(), index);
        assert_eq!(t.focused(), panel);
        assert_eq!(*t.studio.song(), song);
    }
}

#[test]
fn an_expanded_panel_stays_expanded() {
    let mut t = Test::new();
    t.resize((1280.0, 800.0));
    t.expand(true);
    for keys in ['2', '1'] {
        t.shortcut(keys);
        assert!(t.studio.shell().is_expanded());
    }
}

#[test]
fn a_tempo_that_is_being_typed_is_kept() {
    let mut t = Test::new();
    t.click_on(t.studio.ids.tempo);
    t.shortcut('a');
    t.type_text("90");
    t.shortcut('2');
    assert_eq!(t.shown_panel(), SOUND);
    assert_eq!(t.focused(), Some(t.studio.ids.sound.focus));
    assert_eq!(t.studio.song().tempo().bpm(), 90.0);
}

#[test]
fn a_name_that_is_being_typed_is_kept() {
    let mut t = Test::new();
    t.click_on(t.row(0)[0]);
    t.studio
        .run(ActionId::Track(Choice::Rename), false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    t.type_text("Lead");
    t.shortcut('1');
    assert_eq!(t.shown_panel(), NOTES);
    assert_eq!(t.focused(), Some(t.studio.ids.roll));
    assert_eq!(t.names(), ["Lead"]);
}

#[test]
fn neither_does_anything_while_find_or_a_question_is_open() {
    let mut t = Test::new();
    t.studio.run(ActionId::Find, false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    t.shortcut('2');
    assert!(t.is_open());
    assert_eq!(t.shown_panel(), NOTES);
    t.key(Key::Escape);
    // A question about shortcuts.
    t.give(DUPLICATE, 'j');
    t.highlight(ActionId::RestoreShortcuts);
    t.key(Key::Enter);
    assert!(!t.asked().is_empty());
    t.shortcut('2');
    assert_eq!(t.shown_panel(), NOTES);
}

#[test]
fn from_find_and_from_a_tab_the_keyboard_stays_as_before() {
    let mut t = Test::new();
    t.focus(t.studio.ids.tempo);
    t.highlight(ActionId::ShowSound);
    t.key(Key::Enter);
    assert_eq!(t.shown_panel(), SOUND);
    assert_eq!(t.focused(), Some(t.studio.ids.tempo));
    assert_eq!(t.row_keys(ActionId::ShowNotes), "⌘1");
    assert_eq!(t.row_keys(ActionId::ShowSound), "⌘2");
}

#[test]
fn a_drag_is_given_up_first() {
    let mut t = Test::new();
    t.click(60, 0);
    let song = t.studio.song().clone();
    let from = t.point(60, 0, 0.5);
    t.down(from);
    let point = [from[0] + 100.0, from[1] - 40.0];
    t.send(Event::PointerMove { point });
    t.shortcut('2');
    assert_eq!(t.shown_panel(), SOUND);
    t.send(Event::PointerUp { point });
    assert_eq!(*t.studio.song(), song);
}

#[test]
fn a_persons_own_choice_of_command_1_wins() {
    let quantise = ActionId::Note(NoteAction::Quantise);
    let folder = Folder::new();
    drop(folder.start());
    // As someone had it before these tabs had keys.
    let id = quantise.id().unwrap();
    let settings = format!(r#"{{"shortcuts": {{"{id}": "cmd+1"}}}}"#);
    fs::write(folder.join("Data/settings.json"), settings).unwrap();
    let mut t = folder.launch();
    assert_eq!(t.keys_of(quantise), "⌘1");
    assert_eq!(t.keys_of(ActionId::ShowNotes), "");
    t.shortcut('2');
    t.shortcut('1');
    assert_eq!(t.shown_panel(), SOUND, "Command 1 quantises now");
    // Putting the shortcuts back gives both again.
    t.highlight(ActionId::RestoreShortcuts);
    t.key(Key::Enter);
    t.key(Key::Enter);
    t.key(Key::Escape);
    assert_eq!(t.keys_of(ActionId::ShowNotes), "⌘1");
    assert_eq!(t.keys_of(ActionId::ShowSound), "⌘2");
}
