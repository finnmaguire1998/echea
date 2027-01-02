//! Keeping searches of the panel, and using the rows that they become.

use fq_ui::{
    menu::MenuButton,
    text_field::TextField,
    tree::{Action, Event, Key, Modifiers, Services, Widget, WidgetId},
};

use super::*;
use crate::{
    kept_file::{self, Kept},
    kept_list::{self, Asked, CHOICES, Choice, KeptList},
};

#[derive(Default)]
pub(super) struct Searches {
    /// In the order of their rows.
    list: Vec<Kept>,
    /// The row that the open menu is about.
    menu: Option<usize>,
    naming: Option<Naming>,
}

struct Naming {
    place: usize,
    /// The field has had the keyboard, so it is over when that goes elsewhere.
    focused: bool,
}

impl Searches {
    pub fn load(folder: Option<&Path>) -> Self {
        Self {
            list: kept_file::load(folder),
            ..Self::default()
        }
    }
}

impl<O: Output> Studio<O> {
    /// Keeps the words in the box for the open tab, and goes to the row that they became.
    pub(super) fn keep_search(&mut self) {
        let tab = self.instruments.tab(&self.tree);
        let Some(kept) = Kept::new(tab, &self.instruments.typed(&self.tree)) else {
            return;
        };
        self.searches.list.push(kept);
        self.save_searches();
        self.go_to_search(self.searches.list.len() - 1);
    }

    /// Shows the searches as they are now.
    pub(super) fn show_searches(&mut self) {
        self.instruments
            .show_kept(&mut self.tree, &self.searches.list);
    }

    fn save_searches(&mut self) {
        kept_file::save(self.folder.as_deref(), &self.searches.list);
        self.show_searches();
    }

    fn kept_list(&mut self) -> &mut KeptList {
        let list = self.tree.get_mut::<KeptList>(self.instruments.kept_list());
        list.expect("this widget is the kept searches")
    }

    /// Gives the keyboard to this row, once it has been laid out.
    fn go_to_search(&mut self, place: usize) {
        if self.searches.list.is_empty() {
            self.tracks.to_focus = Some(self.instruments.field());
            return;
        }
        self.kept_list().go_to(place);
        self.tracks.to_focus = Some(self.instruments.kept_list());
    }

    /// Does what was asked of the rows, their menu or the field for a name.
    pub(super) fn use_kept(&mut self, id: WidgetId, action: &Action, text: &mut TextSystem) {
        if self.instruments.is_own_name(id) {
            return self.use_own_name(id, action);
        }
        if id == self.instruments.kept_name() {
            if matches!(action, Action::Submitted) {
                self.end_naming_and_return(true);
            }
        } else if id == self.instruments.kept_menu() {
            self.use_search_menu(action, text);
        } else if id == self.instruments.kept_list() {
            for asked in self.kept_list().take_asked() {
                match asked {
                    Asked::Open(place) => self.open_search(place, text),
                    Asked::Menu(place) => self.open_search_menu(place),
                }
            }
        } else {
            // What holds the field says that Escape was pressed in it.
            self.end_naming_and_return(false);
        }
    }

    /// Puts the words of a row in the box, on its tab. The row stays as it is.
    fn open_search(&mut self, place: usize, text: &mut TextSystem) {
        let Some(kept) = self.searches.list.get(place).cloned() else {
            return;
        };
        if self.instruments.tab(&self.tree) != kept.tab {
            self.open_tab(kept.tab);
        }
        let mut services = Services {
            text,
            clipboard: &mut *self.clipboard,
        };
        self.instruments
            .set_words(&mut self.tree, &kept.words, &mut services);
        self.search_files();
        self.show_rail();
    }

    fn open_search_menu(&mut self, place: usize) {
        let items = kept_list::menu_items(place, self.searches.list.len());
        let id = self.instruments.kept_menu();
        let menu = self.tree.get_mut::<MenuButton>(id);
        menu.expect("this widget is the menu").open_at(items);
        self.searches.menu = Some(place);
        self.tracks.to_focus = Some(id);
    }

    fn use_search_menu(&mut self, action: &Action, text: &mut TextSystem) {
        let Some(place) = self.searches.menu.take() else {
            return;
        };
        // Something else may have taken the keyboard, which keeps it.
        let menu = self.instruments.kept_menu();
        let kept = self.tree.focused().is_none_or(|id| id == menu);
        let count = self.searches.list.len();
        let choice = match *action {
            Action::Chosen(item) => CHOICES.get(item).copied(),
            _ => None,
        };
        let Some(choice) = choice.filter(|_| place < count) else {
            if kept {
                self.go_to_search(place);
            }
            return;
        };
        match choice {
            Choice::Rename => return self.start_naming(place, text),
            Choice::Up if place > 0 => {
                self.searches.list.swap(place, place - 1);
                self.go_to_search(place - 1);
            }
            Choice::Down if place + 1 < count => {
                self.searches.list.swap(place, place + 1);
                self.go_to_search(place + 1);
            }
            Choice::Remove => {
                self.searches.list.remove(place);
                self.go_to_search(place);
            }
            Choice::Up | Choice::Down => {}
        }
        self.save_searches();
    }

    /// Puts a field over a row, with all of its name selected.
    fn start_naming(&mut self, place: usize, text: &mut TextSystem) {
        let name = self.searches.list[place].name.clone();
        let mut services = Services {
            text,
            clipboard: &mut *self.clipboard,
        };
        let field = self.instruments.kept_name();
        self.tree
            .change::<TextField>(field, &mut services, |field, ctx| {
                field.set_text(&name, ctx);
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
        self.kept_list().rename(Some(place));
        self.tracks.to_focus = Some(field);
        self.searches.naming = Some(Naming {
            place,
            focused: false,
        });
    }

    /// Takes the field away, and keeps the name in it if `keep`. Returns its row.
    fn end_naming(&mut self, keep: bool) -> Option<usize> {
        let Naming { place, .. } = self.searches.naming.take()?;
        self.kept_list().rename(None);
        let field = self.tree.get::<TextField>(self.instruments.kept_name());
        let typed = field.expect("this widget is a field").text();
        let name = kept_file::field(typed).filter(|_| keep);
        if let (Some(name), Some(kept)) = (name, self.searches.list.get_mut(place)) {
            kept.name = name;
            self.save_searches();
        }
        Some(place)
    }

    /// Ends the naming from the keyboard, which goes back to the row.
    fn end_naming_and_return(&mut self, keep: bool) {
        if let Some(place) = self.end_naming(keep) {
            self.go_to_search(place);
        }
    }

    /// Keeps a typed name if this event was meant for something else. Call this before the
    /// widgets' actions are followed.
    pub(super) fn follow_naming_search(&mut self, event: &Event) {
        let Some(naming) = &mut self.searches.naming else {
            return;
        };
        let field = Some(self.instruments.kept_name());
        let on_field = self.tree.focused() == field;
        let left = naming.focused && !on_field;
        naming.focused |= on_field;
        let elsewhere = match event {
            Event::PointerDown { point, .. } | Event::SecondaryDown { point, .. } => {
                self.tree.hit_test(*point) != field
            }
            _ => false,
        };
        if left || elsewhere {
            self.end_naming(true);
        }
    }
}
