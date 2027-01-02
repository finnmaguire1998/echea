//! What the Mac's menu bar has. This knows nothing about Apple's code, so all of it can be
//! tested anywhere.

use fq_platform::menu::{Item, Menu, MenuKeys, SystemItem};
use fq_ui::{
    look::Theme,
    tree::{Event, Key, Modifiers},
};

use crate::{
    actions::{ActionId, Keys, Shortcuts},
    piano_roll::NoteAction,
    recent_file,
};

/// The places of the list of recent songs, and what empties it.
const RECENT: [&[ActionId]; 2] = [
    &{
        let mut places = [ActionId::ClearRecent; recent_file::MOST];
        let mut n = 0;
        while n < places.len() {
            places[n] = ActionId::OpenRecent(n as u8);
            n += 1;
        }
        places
    },
    &[ActionId::ClearRecent],
];
const FILE: [&[ActionId]; 6] = [
    &[ActionId::New, ActionId::Open],
    &[ActionId::Save, ActionId::SaveAs, ActionId::SecondCopy],
    &[ActionId::UseAsStart, ActionId::StartBlank],
    &[
        ActionId::ImportMidi,
        ActionId::SaveClipMidi,
        ActionId::SaveSongMidi,
    ],
    &[ActionId::SongSounds],
    &[
        ActionId::Export,
        ActionId::ExportAgain,
        ActionId::ShareLast,
        ActionId::SongDetails,
    ],
];
const EDIT: [&[ActionId]; 3] = [
    &[ActionId::Undo, ActionId::Redo],
    &[
        ActionId::Note(NoteAction::Cut),
        ActionId::Note(NoteAction::Copy),
        ActionId::Note(NoteAction::Paste),
        ActionId::Note(NoteAction::ChooseAll),
    ],
    &[ActionId::Note(NoteAction::SwitchOff)],
];
const THEMES: [&[ActionId]; 1] = [&[
    ActionId::Theme(Theme::Charcoal),
    ActionId::Theme(Theme::Black),
    ActionId::Theme(Theme::Light),
    ActionId::MatchMac,
]];
const SCROLLING: [&[ActionId]; 1] = [&[ActionId::ScrollTurnsDials]];
const ZOOM: [&[ActionId]; 1] = [&[
    ActionId::WindowZoomIn,
    ActionId::WindowZoomOut,
    ActionId::WindowZoomReset,
]];
const HELP: [&[ActionId]; 2] = [
    &[ActionId::Find, ActionId::ShowTour, ActionId::SendFeedback],
    &[ActionId::HeldShortcuts],
];

/// Every choice in the menus. The id of each is its place here.
pub fn choices() -> impl Iterator<Item = ActionId> {
    let groups = FILE
        .iter()
        .chain(&EDIT)
        .chain(&THEMES)
        .chain(&ZOOM)
        .chain(&SCROLLING)
        .chain(&HELP)
        .chain(&RECENT);
    groups.flat_map(|group| group.iter().copied())
}

/// What a choice does, by the id that its item has.
pub fn chosen(id: usize) -> Option<ActionId> {
    choices().nth(id)
}

/// What the menus depend on, apart from what can be done now.
pub struct Now<'a> {
    pub shortcuts: &'a Shortcuts,
    pub theme: Theme,
    /// The theme follows the Mac.
    pub follows_mac: bool,
    /// Scrolling turns dials.
    pub scroll_turns: bool,
    /// Whether shortcuts show while Command is held.
    pub held_shortcuts: bool,
    pub exporting: bool,
    pub full_screen: bool,
    /// Something must be answered or closed first, so nearly everything is faint.
    pub busy: bool,
    /// Someone is choosing a shortcut, so macOS must take no keys that it could be.
    pub asks_for_keys: bool,
    /// The names of the recent songs, newest first.
    pub recent: &'a [String],
    /// Whether there is a starting song to give up.
    pub start: bool,
    /// Whether there is an address to send feedback to.
    pub feedback: bool,
}

/// The whole menu bar. `can` says whether an action would do anything now.
pub fn menus(now: &Now, mut can: impl FnMut(ActionId) -> bool) -> Vec<Menu> {
    let mut choice = |action| Item::Choice {
        id: choices()
            .position(|other| other == action)
            .expect("every choice is in the list"),
        name: match action {
            ActionId::OpenRecent(place) => now.recent[usize::from(place)].clone(),
            _ => name(action, now.exporting),
        },
        keys: now.shortcuts.keys(action).and_then(shown_keys),
        ticked: if action == ActionId::ScrollTurnsDials {
            now.scroll_turns
        } else if action == ActionId::HeldShortcuts {
            now.held_shortcuts
        } else if now.follows_mac {
            action == ActionId::MatchMac
        } else {
            action == ActionId::Theme(now.theme)
        },
        enabled: !now.busy && can(action),
    };
    let mut groups = |groups: &[&[ActionId]]| {
        let mut items = Vec::new();
        for group in groups {
            if !items.is_empty() {
                items.push(Item::Line);
            }
            let shown = |action: &&ActionId| match **action {
                ActionId::StartBlank => now.start,
                ActionId::SendFeedback => now.feedback,
                _ => true,
            };
            items.extend(group.iter().filter(shown).map(|action| choice(*action)));
        }
        items
    };
    let menu = |title: &str, items| Menu {
        title: title.into(),
        items,
    };
    let mut file = groups(&FILE);
    let places = &RECENT[0][..now.recent.len().min(recent_file::MOST)];
    let mut songs = groups(&[places]);
    songs.push(Item::Line);
    songs.extend(groups(&RECENT[1..]));
    // After New and Open.
    let after_open = FILE[0].len();
    file.insert(
        after_open,
        Item::Submenu {
            name: "Open Recent".into(),
            enabled: !now.busy && !now.recent.is_empty(),
            items: songs,
        },
    );
    let mut view = groups(&THEMES);
    view.push(Item::Line);
    view.extend(groups(&ZOOM));
    view.push(Item::Line);
    view.extend(groups(&SCROLLING));
    view.extend([
        Item::Line,
        Item::System(SystemItem::FullScreen {
            on: now.full_screen,
            enabled: !now.busy,
        }),
    ]);
    // Someone may have chosen these for something else, which then comes first.
    let command_m = Keys::Command {
        key: Key::Character('m'),
        shift: false,
    };
    let keys = !now.asks_for_keys && now.shortcuts.action(command_m).is_none();
    vec![
        menu(
            "Echea",
            vec![
                Item::System(SystemItem::About),
                Item::Line,
                Item::System(SystemItem::Hide),
                Item::System(SystemItem::Quit),
            ],
        ),
        menu("File", file),
        menu("Edit", groups(&EDIT)),
        menu("View", view),
        menu(
            "Window",
            vec![
                Item::System(SystemItem::Minimise { keys }),
                Item::System(SystemItem::Zoom),
            ],
        ),
        menu("Help", groups(&HELP)),
    ]
}

fn name(action: ActionId, exporting: bool) -> String {
    let name = match action {
        ActionId::New => "New",
        ActionId::Open => "Open…",
        ActionId::ClearRecent => "Clear this list",
        ActionId::Save => "Save",
        ActionId::SaveAs => "Save as…",
        ActionId::SecondCopy => "Second copy…",
        ActionId::UseAsStart => "Use this song for new songs",
        ActionId::StartBlank => "Start new songs blank again",
        ActionId::ImportMidi => "Import MIDI file…",
        ActionId::SaveClipMidi => "Save clip as MIDI file…",
        ActionId::SaveSongMidi => "Save song as MIDI file…",
        ActionId::SongSounds => "Sounds in this song…",
        ActionId::Export if exporting => "Cancel export",
        ActionId::Export => "Export WAV…",
        ActionId::ShareLast => "Share last export…",
        ActionId::ExportAgain => "Export again",
        ActionId::SongDetails => "Song details…",
        ActionId::Undo => "Undo",
        ActionId::Redo => "Redo",
        ActionId::Note(NoteAction::Cut) => "Cut",
        ActionId::Note(NoteAction::Copy) => "Copy",
        ActionId::Note(NoteAction::Paste) => "Paste",
        ActionId::Note(NoteAction::ChooseAll) => "Select all",
        ActionId::Note(NoteAction::SwitchOff) => "Switch off",
        ActionId::Theme(theme) => return format!("Theme: {}", theme.name()),
        ActionId::MatchMac => "Theme: Match the Mac",
        ActionId::ScrollTurnsDials => "Scrolling turns dials",
        ActionId::WindowZoomIn => "Zoom in",
        ActionId::WindowZoomOut => "Zoom out",
        ActionId::WindowZoomReset => "Actual size",
        ActionId::Find => "Find anything…",
        ActionId::ShowTour => "Show me around",
        ActionId::SendFeedback => "Send feedback…",
        ActionId::HeldShortcuts => "Show shortcuts while I hold ⌘",
        _ => unreachable!("no menu has this"),
    };
    name.into()
}

/// The keys as a menu shows them.
fn shown_keys(keys: Keys) -> Option<MenuKeys> {
    let Keys::Command { key, shift } = keys else {
        return None;
    };
    // Keys without a character have one that only macOS uses.
    let key = match key {
        Key::Character(letter) => letter,
        Key::Up => '\u{F700}',
        Key::Down => '\u{F701}',
        Key::Left => '\u{F702}',
        Key::Right => '\u{F703}',
        Key::Home => '\u{F729}',
        Key::End => '\u{F72B}',
        Key::PageUp => '\u{F72C}',
        Key::PageDown => '\u{F72D}',
        Key::Enter => '\r',
        Key::Backspace => '\u{8}',
        Key::Delete => '\u{7F}',
        Key::F10 => '\u{F70D}',
        Key::Tab | Key::Space | Key::Escape => return None,
    };
    Some(MenuKeys { key, shift })
}

/// The key press that does the same as choosing this, if there is one. In a text field,
/// Cut, Copy, Paste and Select all always have the usual keys, whatever people chose for
/// the notes.
pub fn key_press(action: ActionId, in_text: bool, shortcuts: &Shortcuts) -> Option<Event> {
    let keys = if in_text && matches!(action, ActionId::Note(_)) {
        action.default_keys()
    } else {
        shortcuts.keys(action)
    };
    let Some(Keys::Command { key, shift }) = keys else {
        return None;
    };
    Some(Event::KeyDown {
        key,
        modifiers: Modifiers {
            command: true,
            shift,
            ..Modifiers::default()
        },
        repeat: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now(shortcuts: &Shortcuts) -> Now<'_> {
        Now {
            shortcuts,
            theme: Theme::Charcoal,
            follows_mac: false,
            scroll_turns: false,
            held_shortcuts: false,
            exporting: false,
            full_screen: false,
            busy: false,
            asks_for_keys: false,
            recent: &[],
            start: true,
            feedback: false,
        }
    }

    /// Each menu as text, such as "Undo ⌘Z", with "-" for a line, "✓" for a tick and
    /// brackets around what is faint.
    fn written(menus: &[Menu]) -> Vec<(&str, Vec<String>)> {
        let item = |item: &Item| match item {
            Item::Line => "-".into(),
            Item::Choice {
                name,
                keys,
                ticked,
                enabled,
                ..
            } => {
                let keys = keys.map_or(String::new(), |MenuKeys { key, shift }| {
                    let shift = if shift { "⇧" } else { "" };
                    format!(" {shift}⌘{}", key.to_uppercase())
                });
                let tick = if *ticked { " ✓" } else { "" };
                let text = format!("{name}{keys}{tick}");
                if *enabled { text } else { format!("({text})") }
            }
            Item::System(item) => format!("{item:?}"),
            Item::Submenu { name, enabled, .. } => {
                if *enabled {
                    format!("{name} ▸")
                } else {
                    format!("({name} ▸)")
                }
            }
        };
        let menus = menus.iter();
        menus
            .map(|menu| (&*menu.title, menu.items.iter().map(item).collect()))
            .collect()
    }

    #[test]
    fn the_menus_have_what_was_agreed() {
        let menus = menus(&now(&Shortcuts::default()), |_| true);
        let expected: [(&str, &[&str]); 6] = [
            ("Echea", &["About", "-", "Hide", "Quit"]),
            (
                "File",
                &[
                    "New ⌘N",
                    "Open… ⌘O",
                    "(Open Recent ▸)",
                    "-",
                    "Save ⌘S",
                    "Save as… ⇧⌘S",
                    "Second copy…",
                    "-",
                    "Use this song for new songs",
                    "Start new songs blank again",
                    "-",
                    "Import MIDI file…",
                    "Save clip as MIDI file…",
                    "Save song as MIDI file…",
                    "-",
                    "Sounds in this song…",
                    "-",
                    "Export WAV… ⌘E",
                    "Export again",
                    "Share last export…",
                    "Song details…",
                ],
            ),
            (
                "Edit",
                &[
                    "Undo ⌘Z",
                    "Redo ⇧⌘Z",
                    "-",
                    "Cut ⌘X",
                    "Copy ⌘C",
                    "Paste ⌘V",
                    "Select all ⌘A",
                    "-",
                    "Switch off ⇧⌘D",
                ],
            ),
            (
                "View",
                &[
                    "Theme: Charcoal ✓",
                    "Theme: Black",
                    "Theme: Light",
                    "Theme: Match the Mac",
                    "-",
                    "Zoom in ⌘=",
                    "Zoom out ⌘-",
                    "Actual size ⌘0",
                    "-",
                    "Scrolling turns dials",
                    "-",
                    "FullScreen { on: false, enabled: true }",
                ],
            ),
            ("Window", &["Minimise { keys: true }", "Zoom"]),
            (
                "Help",
                &[
                    "Find anything… ⌘K",
                    "Show me around",
                    "-",
                    "Show shortcuts while I hold ⌘",
                ],
            ),
        ];
        let expected = expected.map(|(title, items)| {
            let items = items.iter().map(|item| (*item).to_owned());
            (title, items.collect::<Vec<_>>())
        });
        assert_eq!(written(&menus), expected);
    }

    #[test]
    fn the_tick_follows_the_theme() {
        for theme in Theme::ALL {
            let shortcuts = Shortcuts::default();
            let now = Now {
                theme,
                ..now(&shortcuts)
            };
            let menus = menus(&now, |_| true);
            let items = menus.iter().flat_map(|menu| &menu.items);
            let ticked = items.filter_map(|item| match item {
                Item::Choice {
                    name, ticked: true, ..
                } => Some(name.clone()),
                _ => None,
            });
            let ticked: Vec<_> = ticked.collect();
            assert_eq!(ticked, [format!("Theme: {}", theme.name())]);
        }
    }

    #[test]
    fn what_cannot_be_used_is_faint_and_never_missing() {
        let shortcuts = Shortcuts::default();
        let menus_now = menus(&now(&shortcuts), |action| action != ActionId::Redo);
        let edit = &written(&menus_now)[2].1;
        assert_eq!(edit[..2], ["Undo ⌘Z", "(Redo ⇧⌘Z)"]);

        let busy = Now {
            busy: true,
            ..now(&shortcuts)
        };
        let busy = menus(&busy, |_| true);
        assert_eq!(busy.len(), 6);
        for (old, new) in menus_now.iter().zip(&busy) {
            assert_eq!(old.items.len(), new.items.len(), "{}", old.title);
            if ["Echea", "Window"].contains(&&*new.title) {
                assert_eq!(old, new);
                continue;
            }
            for item in &new.items {
                match item {
                    Item::Choice { enabled, .. }
                    | Item::System(SystemItem::FullScreen { enabled, .. }) => {
                        assert!(!enabled, "{item:?}");
                    }
                    Item::Line => {}
                    Item::Submenu { enabled, .. } => assert!(!enabled, "{item:?}"),
                    Item::System(_) => panic!("{item:?} is always black"),
                }
            }
        }
    }

    #[test]
    fn an_export_can_be_cancelled() {
        let shortcuts = Shortcuts::default();
        let now = Now {
            exporting: true,
            ..now(&shortcuts)
        };
        let menus = menus(&now, |_| true);
        let file = &written(&menus)[1].1;
        assert!(file.contains(&"Cancel export ⌘E".to_owned()), "{file:?}");
        assert_eq!(file.last().map(String::as_str), Some("Song details…"));
    }

    #[test]
    fn people_see_their_own_shortcuts() {
        let mut shortcuts = Shortcuts::default();
        let up = Keys::Command {
            key: Key::Up,
            shift: true,
        };
        let command_m = Keys::Command {
            key: Key::Character('m'),
            shift: false,
        };
        shortcuts.set(ActionId::New, None);
        shortcuts.set(ActionId::Open, Some(up));
        shortcuts.set(ActionId::Theme(Theme::Light), Some(command_m));
        let menus = menus(&now(&shortcuts), |_| true);
        let written = written(&menus);
        assert_eq!(written[1].1[..2], ["New", "Open… ⇧⌘\u{F700}"]);
        assert_eq!(written[3].1[2], "Theme: Light ⌘M");
        assert_eq!(written[4].1[0], "Minimise { keys: false }");
    }

    #[test]
    fn full_screen_can_be_left() {
        let shortcuts = Shortcuts::default();
        let now = Now {
            full_screen: true,
            ..now(&shortcuts)
        };
        let leave = SystemItem::FullScreen {
            on: true,
            enabled: true,
        };
        let menus = menus(&now, |_| true);
        assert_eq!(menus[3].items.last(), Some(&Item::System(leave)));
    }

    #[test]
    fn every_id_leads_back_to_its_action() {
        let shortcuts = Shortcuts::default();
        let mut asked = Vec::new();
        let menus = menus(&now(&shortcuts), |action| {
            asked.push(action);
            true
        });
        let items = menus.iter().flat_map(|menu| &menu.items);
        let ids = items.filter_map(|item| match item {
            Item::Choice { id, .. } => Some(*id),
            _ => None,
        });
        let ids: Vec<_> = ids.collect();
        assert_eq!(ids.len(), 31);
        for id in ids {
            assert!(asked.contains(&chosen(id).unwrap()));
        }
        assert_eq!(chosen(choices().count()), None);
    }
}
