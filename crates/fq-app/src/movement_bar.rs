//! What chooses the kind of movement while a note is open, and closes it. It sits over the
//! top of the grid, at the right.

use fq_model::NoteMoveKind;
use fq_ui::{
    accesskit,
    button::Button,
    menu::{MenuButton, MenuItem},
    tree::{Action, LayoutCtx, Size, Tree, Widget, WidgetId},
};

const MENU_WIDTH: f32 = 112.0;
const DONE_WIDTH: f32 = 56.0;
const GAP: f32 = 4.0;

const NAMES: [&str; 3] = ["Pitch", "Brightness", "Loudness"];

/// What the bar asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    Kind(NoteMoveKind),
    Done,
}

pub struct Widgets {
    pub kind: WidgetId,
    pub done: WidgetId,
    /// What the menu last showed.
    shown: Option<(NoteMoveKind, bool)>,
}

impl Widgets {
    pub fn new(tree: &mut Tree, parent: WidgetId) -> Self {
        let bar = tree.add(parent, Bar);
        Self {
            kind: tree.add(bar, menu(NoteMoveKind::Pitch, true)),
            done: tree.add(bar, Button::new("Done").width(DONE_WIDTH)),
            shown: None,
        }
    }

    /// Makes the menu agree with the note that is open.
    pub fn show(&mut self, tree: &mut Tree, kind: NoteMoveKind, brightens: bool) {
        if self.shown.replace((kind, brightens)) != Some((kind, brightens)) {
            *tree.get_mut(self.kind).expect("this widget is a menu") = menu(kind, brightens);
        }
    }

    pub fn asked(&self, id: WidgetId, action: &Action) -> Option<Asked> {
        match *action {
            Action::Chosen(item) if id == self.kind => {
                NoteMoveKind::ALL.get(item).copied().map(Asked::Kind)
            }
            Action::Pressed if id == self.done => Some(Asked::Done),
            _ => None,
        }
    }
}

fn menu(kind: NoteMoveKind, brightens: bool) -> MenuButton {
    let items = NoteMoveKind::ALL.into_iter().zip(NAMES);
    let items = items.map(|(kind, name)| {
        let item = MenuItem::new(name);
        // Only the synth has a filter for each note.
        if kind == NoteMoveKind::Brightness && !brightens {
            item.disabled()
        } else {
            item
        }
    });
    let place = NoteMoveKind::ALL.iter().position(|other| *other == kind);
    MenuButton::choice("Movement", items.collect(), place).width(MENU_WIDTH)
}

/// The menu and the button, side by side.
struct Bar;

impl Widget for Bar {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let mut x = 0.0;
        let mut height = 0.0_f32;
        for id in ctx.children() {
            let size = ctx.layout_child(id, Size::new(max.w, max.h));
            ctx.place_child(id, x, 0.0);
            x += size.w + GAP;
            height = height.max(size.h);
        }
        Size::new((x - GAP).max(0.0), height)
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::GenericContainer);
        node.set_label("Draw movement");
    }
}
