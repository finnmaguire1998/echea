//! What the Mac's menu bar has.

use fq_platform::menu::{Item, Menu, MenuKeys, SystemItem};

use crate::screen::{Choice, Screen};

/// The app's name, as the menus say it.
pub const APP: &str = "Instrument maker";

/// The whole menu bar. The id of each choice is its place in [`Choice::ALL`].
pub fn menus(screen: &Screen, full_screen: bool) -> Vec<Menu> {
    let (mut file, mut edit, mut view) = (Vec::new(), Vec::new(), Vec::new());
    for (id, choice) in Choice::ALL.into_iter().enumerate() {
        let item = Item::Choice {
            id,
            name: choice.name().into(),
            keys: choice.key().map(|(key, shift)| MenuKeys { key, shift }),
            ticked: choice == Choice::Theme(screen.theme()),
            enabled: screen.can(choice),
        };
        match choice {
            Choice::NewInstrument | Choice::AddRecordings => file.push(item),
            Choice::RemoveFromEchea => file.extend([Item::Line, item]),
            Choice::Undo | Choice::Redo => edit.push(item),
            Choice::Remove => edit.extend([Item::Line, item]),
            Choice::ZoomIn => view.extend([Item::Line, item]),
            Choice::Theme(_) | Choice::ZoomOut | Choice::ZoomReset => view.push(item),
        }
    }
    // The other instruments, after what is always there.
    for (place, name) in screen.others().enumerate() {
        if place == 0 {
            file.push(Item::Line);
        }
        file.push(Item::Choice {
            id: Choice::ALL.len() + place,
            name: format!("Open “{name}”"),
            keys: None,
            ticked: false,
            enabled: !screen.is_busy(),
        });
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Pretend;

    #[test]
    fn the_menus_have_every_choice_and_tick_the_theme() {
        let mut screen = Screen::new(None, Box::new(Pretend::default()));
        screen.choose(Choice::Theme(fq_ui::look::Theme::Light));
        let bar = menus(&screen, false);
        let titles: Vec<_> = bar.iter().map(|menu| menu.title.as_str()).collect();
        assert_eq!(titles, [APP, "File", "Edit", "View", "Window"]);
        let items = bar.iter().flat_map(|menu| &menu.items);
        let choices = items.filter_map(|item| match item {
            Item::Choice { id, ticked, .. } => Some((Choice::ALL[*id], *ticked)),
            _ => None,
        });
        let ticked: Vec<_> = choices.clone().filter(|(_, ticked)| *ticked).collect();
        assert_eq!(ticked, [(Choice::Theme(fq_ui::look::Theme::Light), true)]);
        assert!(choices.map(|(choice, _)| choice).eq(Choice::ALL));
    }
}
