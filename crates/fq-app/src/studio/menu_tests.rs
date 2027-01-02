//! Choosing from the Mac's menu bar, without a Mac.

use std::{cell::RefCell, rc::Rc};

use fq_platform::menu::{Item, Menu, SystemItem};
use fq_ui::{text_field::TextField, tree::Modifiers};

use super::{
    file_tests::Folder,
    tests::{Test, drawn},
    *,
};
use crate::menu_bar::choices;

const CUT: ActionId = ActionId::Note(NoteAction::Cut);
const COPY: ActionId = ActionId::Note(NoteAction::Copy);
const PASTE: ActionId = ActionId::Note(NoteAction::Paste);
const SELECT_ALL: ActionId = ActionId::Note(NoteAction::ChooseAll);

/// One that works.
#[derive(Clone, Default)]
pub struct Board(Rc<RefCell<Option<String>>>);

impl Clipboard for Board {
    fn read(&mut self) -> Result<Option<String>, String> {
        Ok(self.0.borrow().clone())
    }

    fn write(&mut self, text: &str) -> Result<(), String> {
        *self.0.borrow_mut() = Some(text.into());
        Ok(())
    }
}

impl Test {
    fn menus(&mut self) -> Vec<Menu> {
        self.studio.menus(false)
    }

    /// Chooses from the menu bar.
    pub fn choose_menu(&mut self, action: ActionId) -> bool {
        assert!(self.can(action), "{action:?} is faint");
        let id = choices().position(|other| other == action).unwrap();
        let redraw = self.studio.choose_from_menu(id, &mut self.text);
        self.studio.layout(self.size, &mut self.text);
        redraw
    }

    /// Whether the menu bar lets people choose this now.
    pub fn can(&mut self, action: ActionId) -> bool {
        let id = choices().position(|other| other == action).unwrap();
        let menus = self.menus();
        let mut items = menus.iter().flat_map(|menu| &menu.items);
        items.any(
            |item| matches!(item, Item::Choice { id: other, enabled: true, .. } if *other == id),
        )
    }

    /// Every choice that is not faint.
    fn choosable(&mut self) -> Vec<ActionId> {
        choices().filter(|action| self.can(*action)).collect()
    }

    /// Starts typing the first track's name, all of which is selected.
    fn start_naming(&mut self) {
        let rename = ActionId::Track(track_list::Choice::Rename);
        self.studio.run(rename, false, &mut self.text);
        self.studio.layout(self.size, &mut self.text);
        assert_eq!(self.focused(), Some(self.studio.tracks.list.field()));
    }

    fn typed_name(&self) -> &str {
        let field = self.studio.tracks.list.field();
        self.studio.tree.get::<TextField>(field).unwrap().text()
    }

    fn press_keys_of(&mut self, action: ActionId) -> bool {
        let Some(crate::actions::Keys::Command { key, shift }) = action.default_keys() else {
            panic!("{action:?} has no keys");
        };
        self.send(Event::KeyDown {
            key,
            modifiers: Modifiers {
                command: true,
                shift,
                ..Modifiers::default()
            },
            repeat: false,
        })
    }
}

/// Does the same steps in two copies of the app, once from the menus and once with keys.
fn both_ways(prepare: impl Fn(&mut Test), steps: &[ActionId], check: impl Fn(&mut Test)) {
    let ways: [fn(&mut Test, ActionId) -> bool; 2] = [Test::choose_menu, Test::press_keys_of];
    for way in ways {
        let mut t = Test::new();
        t.studio.clipboard = Box::new(Board::default());
        prepare(&mut t);
        for step in steps {
            assert!(way(&mut t, *step), "{step:?} draws again");
        }
        check(&mut t);
    }
}

#[test]
fn in_the_grid_the_menus_do_what_the_keys_do() {
    let two_notes = |t: &mut Test| {
        t.click(60, 0);
        t.click(64, 4);
    };
    both_ways(two_notes, &[ActionId::Undo], |t| {
        assert_eq!(t.notes(), [(60, 0, 1)], "only one goes");
        assert!(t.can(ActionId::Redo));
    });
    both_ways(two_notes, &[ActionId::Undo, ActionId::Redo], |t| {
        assert_eq!(t.notes().len(), 2);
    });
    both_ways(two_notes, &[SELECT_ALL, CUT], |t| {
        assert_eq!(t.notes(), []);
    });
    both_ways(two_notes, &[SELECT_ALL, COPY, PASTE], |t| {
        assert_eq!(t.notes().len(), 4);
        assert!(t.undo());
        assert_eq!(t.notes().len(), 2, "pasting is one step");
    });
}

#[test]
fn in_a_name_the_menus_mean_its_text() {
    let naming = |t: &mut Test| {
        t.click(60, 0);
        t.start_naming();
        t.type_text("Bass");
    };
    both_ways(naming, &[SELECT_ALL, COPY, PASTE, PASTE], |t| {
        assert_eq!(t.typed_name(), "BassBass");
        assert_eq!(t.notes(), [(60, 0, 1)], "the notes stay as they were");
    });
    both_ways(naming, &[SELECT_ALL, CUT], |t| {
        assert_eq!(t.typed_name(), "");
        assert_eq!(t.notes(), [(60, 0, 1)]);
    });
    both_ways(naming, &[ActionId::Undo], |t| {
        assert_ne!(t.focused(), Some(t.studio.tracks.list.field()));
        assert_eq!(t.notes(), [(60, 0, 1)], "only the name is forgotten");
    });
}

#[test]
fn other_keys_or_none_change_what_shows_and_not_what_happens() {
    let command_j = crate::actions::Keys::Command {
        key: Key::Character('j'),
        shift: false,
    };
    for keys in [None, Some(command_j)] {
        let mut t = Test::new();
        t.studio.clipboard = Box::new(Board::default());
        for action in [ActionId::Undo, COPY, PASTE, SELECT_ALL] {
            t.studio.shortcuts.set(action, keys);
            t.studio.shortcuts.set(CUT, None);
            t.click(60, 0);
            t.click(64, 4);
            t.choose_menu(SELECT_ALL);
            t.choose_menu(COPY);
            t.choose_menu(PASTE);
            assert_eq!(t.notes().len(), 4, "{action:?} {keys:?}");
            t.choose_menu(ActionId::Undo);
            assert_eq!(t.notes().len(), 2, "{action:?} {keys:?}");
            t.choose_menu(ActionId::Undo);
            t.choose_menu(ActionId::Undo);
            assert_eq!(t.notes(), [], "{action:?} {keys:?}");
            t.start_naming();
            t.type_text("Bass");
            for step in [SELECT_ALL, COPY, PASTE, PASTE] {
                t.choose_menu(step);
            }
            assert_eq!(t.typed_name(), "BassBass", "{action:?} {keys:?}");
            t.choose_menu(ActionId::Undo);
        }
    }
}

#[test]
fn faint_items_follow_what_can_be_done() {
    let mut t = Test::new();
    let always = [
        ActionId::New,
        ActionId::Open,
        ActionId::Save,
        ActionId::SaveAs,
        ActionId::UseAsStart,
        ActionId::ImportMidi,
    ];
    // After what saves MIDI files, which needs notes.
    let about = [
        ActionId::SongNotes,
        ActionId::SoundFiles,
        ActionId::BorrowTrack,
    ];
    let last = Theme::ALL.map(ActionId::Theme);
    // At the usual size, only there is nothing to reset.
    let zoom = [
        ActionId::WindowZoomIn,
        ActionId::WindowZoomOut,
        ActionId::Find,
    ];
    let last: Vec<_> = last
        .into_iter()
        .chain([ActionId::MatchMac])
        .chain(zoom)
        .collect();
    let with = |middle: &[ActionId]| {
        let saves = |a: &&ActionId| matches!(a, ActionId::SaveClipMidi | ActionId::SaveSongMidi);
        let (midi, rest) = middle.split_at(middle.iter().take_while(saves).count());
        [&always, midi, &about, rest, &last].concat()
    };
    assert_eq!(t.choosable(), with(&[]), "there is nothing in the song");

    t.click(60, 0);
    let off = ActionId::Note(NoteAction::SwitchOff);
    let notes = [
        ActionId::SaveClipMidi,
        ActionId::SaveSongMidi,
        ActionId::Export,
        ActionId::Undo,
        CUT,
        COPY,
        SELECT_ALL,
        off,
    ];
    assert_eq!(t.choosable(), with(&notes));
    t.choose_menu(COPY);
    assert!(t.can(PASTE));
    t.show_sound_tab();
    assert_eq!(t.choosable(), with(&notes[..4]), "the grid is hidden");

    t.click_on(t.studio.ids.tempo);
    assert!(!t.can(COPY) && !t.can(PASTE), "a tempo cannot be copied");
}

#[test]
fn nothing_can_be_chosen_while_find_or_a_question_is_open() {
    let mut t = Test::new();
    t.click(60, 0);
    assert!(t.choose_menu(ActionId::Find));
    assert!(t.studio.shell().is_finder_open());
    assert_eq!(t.choosable(), []);
    t.key(Key::Escape);
    assert!(!t.choosable().is_empty());

    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 0);
    t.choose_menu(ActionId::SaveAs);
    assert!(t.studio.next_request().is_some());
    assert_eq!(t.choosable(), []);
    t.studio.reply(Reply::Path(None), &mut t.text);
    assert!(!t.choosable().is_empty());
}

#[test]
fn the_themes_change_from_the_menu() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 0);
    t.key(Key::Space);
    assert!(t.choose_menu(ActionId::Theme(Theme::Light)));
    assert_eq!(t.studio.theme(), Theme::Light);
    assert!(t.studio.is_playing());
    assert!(!drawn(&t, Theme::Light.text()).is_empty());
    assert!(t.undo());
    assert_eq!(t.notes(), [], "the note is still the last step");
    assert_eq!(folder.launch().studio.theme(), Theme::Light);
}

#[test]
fn playing_leaves_the_menus_alone() {
    let mut t = Test::new();
    t.click(60, 0);
    let before = t.menus();
    t.key(Key::Space);
    for _ in 0..20 {
        t.listen(4_800);
        t.studio.update();
        assert_eq!(t.menus(), before);
    }
    assert!(t.studio.is_playing());
}

#[test]
fn an_export_can_be_cancelled_from_the_menu() {
    let folder = Folder::new();
    let mut t = folder.start();
    t.click(60, 0);
    t.choose_menu(ActionId::Export);
    t.export_to(folder.join("Song.wav"));
    let cancel = |t: &mut Test| {
        let menus = t.menus();
        let mut items = menus.iter().flat_map(|menu| &menu.items);
        items.any(|item| matches!(item, Item::Choice { name, .. } if name == "Cancel export"))
    };
    assert!(cancel(&mut t));
    t.choose_menu(ActionId::Export);
    t.finish();
    assert!(!cancel(&mut t) && !folder.join("Song.wav").exists());
}

#[test]
fn an_open_menu_in_the_window_does_not_swallow_a_choice() {
    let mut t = Test::new();
    t.click(60, 0);
    for menu in [t.studio.ids.note_menu, t.studio.ids.grid] {
        t.click_on(menu);
        assert!(t.studio.tree.popup().is_some());
        t.choose_menu(ActionId::Undo);
        assert!(t.studio.tree.popup().is_none());
        assert_eq!(t.notes(), []);
        t.choose_menu(ActionId::Redo);
        assert_eq!(t.notes(), [(60, 0, 1)]);
    }
}

#[test]
fn command_m_can_be_chosen_as_a_shortcut() {
    let mut t = Test::new();
    let minimise = |t: &mut Test| t.menus()[4].items[0].clone();
    let with_keys = |keys| Item::System(SystemItem::Minimise { keys });
    assert_eq!(minimise(&mut t), with_keys(true));
    t.choose_menu(ActionId::Find);
    assert_eq!(minimise(&mut t), with_keys(true));
    t.studio.change_keys(ActionId::New);
    assert_eq!(minimise(&mut t), with_keys(false), "the box must hear it");
    t.shortcut('m');
    t.key(Key::Escape);
    assert_eq!(minimise(&mut t), with_keys(false), "it is New's now");
    t.choose_menu(ActionId::New);
}

#[test]
fn on_the_timeline_the_menus_act_on_clips() {
    let on_a_clip = |t: &mut Test| {
        t.click(60, 0);
        t.show_sound_tab();
        t.click_on(t.row(0)[4]);
    };
    both_ways(on_a_clip, &[SELECT_ALL, CUT], |t| {
        assert_eq!(t.notes(), [], "the clip went, with its note");
    });
}
