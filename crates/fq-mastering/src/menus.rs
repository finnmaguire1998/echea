//! What the Mac's menu bar has.

use fq_platform::menu::{Item, Menu, MenuKeys, SystemItem};

use crate::screen::{Choice, Screen};

/// The app's name, as the menus say it.
pub const APP: &str = "Mastering";

/// The whole menu bar. The id of each choice is its place in [`Screen::choices`].
pub fn menus(screen: &Screen, full_screen: bool) -> Vec<Menu> {
    let (mut file, mut recent) = (Vec::new(), Vec::new());
    let (mut edit, mut view) = (Vec::new(), Vec::new());
    for (id, choice) in screen.choices().into_iter().enumerate() {
        let item = Item::Choice {
            id,
            name: screen.label(choice),
            keys: choice.key().map(|(key, shift)| MenuKeys { key, shift }),
            ticked: choice == Choice::Theme(screen.theme()),
            enabled: screen.can(choice),
        };
        match choice {
            Choice::AddSongs | Choice::NewRelease => file.push(item),
            Choice::Export => file.extend([Item::Line, item]),
            Choice::Open(_) => recent.push(item),
            Choice::Undo | Choice::Redo => edit.push(item),
            Choice::MoveUp => edit.extend([Item::Line, item]),
            Choice::MoveDown | Choice::Remove => edit.push(item),
            Choice::ZoomIn => view.extend([Item::Line, item]),
            Choice::Theme(_) | Choice::ZoomOut | Choice::ZoomReset => view.push(item),
        }
    }
    file.push(Item::Submenu {
        name: "Open recent".into(),
        enabled: !recent.is_empty(),
        items: recent,
    });
    view.extend([
        Item::Line,
        Item::System(SystemItem::FullScreen {
            on: full_screen,
            enabled: true,
        }),
    ]);
    let menu = |title: &str, items| Menu {
        title: title.into(),
        items,
    };
    vec![
        menu(
            APP,
            vec![
                Item::System(SystemItem::About),
                Item::Line,
                Item::System(SystemItem::Hide),
                Item::System(SystemItem::Quit),
            ],
        ),
        menu("File", file),
        menu("Edit", edit),
        menu("View", view),
        menu(
            "Window",
            vec![
                Item::System(SystemItem::Minimise { keys: true }),
                Item::System(SystemItem::Zoom),
            ],
        ),
    ]
}
