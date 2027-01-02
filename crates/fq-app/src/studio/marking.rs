//! Putting a star, a coloured list and tags on a sound or a file.

use std::sync::Arc;

use fq_ui::{text_field::TextField, tree::Services};

use super::*;
use crate::marks::{self, LISTS, Marked, tags_in};

/// What an item of a menu does to the marks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MarkDoes {
    Star,
    List(usize),
    Tags,
    Export,
}

/// One item of a menu. It does nothing if it only says something.
pub(super) struct MarkItem {
    pub(super) name: String,
    pub(super) does: Option<MarkDoes>,
    pub(super) ticked: bool,
    pub(super) line_above: bool,
}

#[derive(Default)]
pub(super) struct Marking {
    pub(super) library: Arc<marks::Library>,
    /// What the field for tags is about, with its name.
    tagging: Option<(Marked, String)>,
}

impl Marking {
    pub(super) fn new(folder: Option<&Path>) -> Self {
        Self {
            library: Arc::new(marks::Library::load(folder)),
            tagging: None,
        }
    }

    /// The items of a menu about this. `folders` are the names that it is in, from which
    /// and from its own name some tags are guessed.
    pub(super) fn items(&self, marked: &Marked, name: &str, folders: &str) -> Vec<MarkItem> {
        let marks = self.library.get(marked).cloned().unwrap_or_default();
        let item = |name: String, does, ticked| MarkItem {
            name,
            does,
            ticked,
            line_above: false,
        };
        let mut items = vec![MarkItem {
            line_above: true,
            ..item("Star".into(), Some(MarkDoes::Star), marks.star)
        }];
        for (list, color) in LISTS.iter().enumerate() {
            let does = Some(MarkDoes::List(list));
            items.push(item(format!("{color} list"), does, marks.is_in(list)));
        }
        items.push(item("Tags…".into(), Some(MarkDoes::Tags), false));
        let guessed = marks::guess(name, folders, &marks.tags);
        if !guessed.is_empty() {
            let words = format!("Guessed: {}", guessed.join(", "));
            items.push(item(words, None, false));
        }
        items.push(MarkItem {
            line_above: true,
            ..item(
                "Export favourites and tags…".into(),
                Some(MarkDoes::Export),
                false,
            )
        });
        items
    }
}

impl<O: Output> Studio<O> {
    pub(super) fn do_mark(
        &mut self,
        marked: Marked,
        name: &str,
        does: MarkDoes,
        text: &mut TextSystem,
    ) {
        match does {
            MarkDoes::Star => self.change_marks(&marked, name, |marks| marks.star = !marks.star),
            MarkDoes::List(list) => {
                self.change_marks(&marked, name, |marks| marks.lists ^= 1 << list);
            }
            MarkDoes::Tags => self.start_tags(marked, name, text),
            MarkDoes::Export => {
                let text = self.marking.library.to_text();
                self.files.ask_where_to_save_marks(text);
            }
        }
    }

    fn change_marks(
        &mut self,
        marked: &Marked,
        name: &str,
        change: impl FnOnce(&mut marks::Marks),
    ) {
        let library = Arc::make_mut(&mut self.marking.library);
        if !library.change(marked, name, change) {
            return;
        }
        library.save(self.folder.as_deref());
        self.show_marks();
    }

    /// Puts the marks on the rows of both lists, and searches by them again.
    pub(super) fn show_marks(&mut self) {
        let library = self.marking.library.clone();
        self.instruments.set_marks(&mut self.tree, library);
        self.ask_files();
    }

    /// Shows the field with this thing's tags in it.
    fn start_tags(&mut self, marked: Marked, name: &str, text: &mut TextSystem) {
        let marks = self.marking.library.get(&marked);
        let tags = marks.map(|marks| marks.tags.iter().cloned().collect::<Vec<_>>());
        let tags = tags.unwrap_or_default().join(", ");
        self.instruments.show_tags(&mut self.tree, Some(name));
        let field = self.instruments.tags_field();
        let mut services = Services {
            text,
            clipboard: &mut *self.clipboard,
        };
        self.tree
            .change::<TextField>(field, &mut services, |field, ctx| {
                field.set_text(&tags, ctx);
            });
        self.marking.tagging = Some((marked, name.to_owned()));
        self.tracks.to_focus = Some(field);
    }

    /// Takes the field away, and keeps what is in it if `keep`.
    pub(super) fn end_tags(&mut self, keep: bool) {
        let Some((marked, name)) = self.marking.tagging.take() else {
            return;
        };
        let field = self.tree.get::<TextField>(self.instruments.tags_field());
        let typed = field.expect("this widget is a field").text();
        let tags = tags_in(typed);
        self.instruments.show_tags(&mut self.tree, None);
        if keep {
            self.change_marks(&marked, &name, |marks| marks.tags = tags);
        }
    }
}
