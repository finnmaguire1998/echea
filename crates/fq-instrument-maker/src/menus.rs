//! What the Mac's menu bar has.

use fq_platform::menu::{Item, Menu, MenuKeys, SystemItem};

use crate::screen::{Choice, Screen};

/// The app's name, as the menus say it.
pub const APP: &str = "Instrument maker";

/// The whole menu bar. The id of each choice is its place in [`Choice::ALL`].
pub fn menus(screen: &Screen, full_screen: bool) -> Vec<Menu> {
    let mut view = Vec::new();
    for (id, choice) in Choice::ALL.into_iter().enumerate() {
        if choice == Choice::ZoomIn {
            view.push(Item::Line);
        }
        view.push(Item::Choice {
            id,
            name: choice.name().into(),
            keys: choice.key().map(|key| MenuKeys { key, shift: false }),
            ticked: choice == Choice::Theme(screen.theme()),
            enabled: screen.can(choice),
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

    #[test]
    fn the_view_menu_has_every_choice_and_ticks_the_theme() {
        let mut screen = Screen::new(None);
        screen.choose(Choice::Theme(fq_ui::look::Theme::Light));
        let bar = menus(&screen, false);
        let titles: Vec<_> = bar.iter().map(|menu| menu.title.as_str()).collect();
        assert_eq!(titles, [APP, "View", "Window"]);
        let choices = bar[1].items.iter().filter_map(|item| match item {
            Item::Choice { id, ticked, .. } => Some((Choice::ALL[*id], *ticked)),
            _ => None,
        });
        let ticked: Vec<_> = choices.clone().filter(|(_, ticked)| *ticked).collect();
        assert_eq!(ticked, [(Choice::Theme(fq_ui::look::Theme::Light), true)]);
        assert!(choices.map(|(choice, _)| choice).eq(Choice::ALL));
    }
}
