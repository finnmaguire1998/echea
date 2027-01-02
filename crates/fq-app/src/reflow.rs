//! Slides what has changed places between one layout and the next, such as the tracks
//! after one is deleted. A change of size, a scroll or a fold alone moves nothing, and nor
//! does showing something else altogether.

use fq_ui::tree::{Tree, WidgetId};

/// Where each thing was at the last layout.
pub struct Reflow<K, C> {
    /// What the things belong to, such as a song.
    context: Option<C>,
    /// Each with its widgets, the first of which says where it is.
    things: Vec<(K, Vec<WidgetId>, [f32; 2])>,
}

impl<K, C> Default for Reflow<K, C> {
    fn default() -> Self {
        Self {
            context: None,
            things: Vec::new(),
        }
    }
}

impl<K: PartialEq, C: PartialEq> Reflow<K, C> {
    /// What shows next is something else, even if it looks like the same.
    pub fn forget(&mut self) {
        self.context = None;
    }

    /// Call after each layout with what shows, in order. `None` if none of it does.
    pub fn follow(&mut self, tree: &mut Tree, context: Option<C>, things: Vec<(K, Vec<WidgetId>)>) {
        let things: Vec<_> = things
            .into_iter()
            .filter_map(|(key, widgets)| {
                let rect = tree.rect(*widgets.first()?);
                Some((key, widgets, [rect.x, rect.y]))
            })
            .collect();
        let same = context.is_some() && self.context == context;
        let order = self.things.iter().map(|(key, ..)| key);
        if same && order.eq(things.iter().map(|(key, ..)| key)) {
            // Only their places may differ, which is not a reason to move.
        } else if same {
            // Read everything before changing it, because widgets can change hands.
            let moves: Vec<_> = things
                .iter()
                .map(|(key, widgets, to)| {
                    let old = self.things.iter().find(|(old, ..)| old == key);
                    old.map(|(_, old, from)| {
                        let [x, y] = tree.drawn_offset(old[0]);
                        let from = [from[0] + x - to[0], from[1] + y - to[1]];
                        (from, old == widgets)
                    })
                })
                .collect();
            for ((_, widgets, _), moved) in things.iter().zip(moves) {
                for widget in widgets {
                    match moved {
                        Some((from, kept)) => {
                            tree.glide_from(*widget, from);
                            // A fade that it had was for whatever these widgets showed before.
                            if !kept {
                                tree.end_fade(*widget);
                            }
                        }
                        None => {
                            tree.glide_from(*widget, [0.0; 2]);
                            tree.fade_in(*widget);
                        }
                    }
                }
            }
        } else {
            for widget in things.iter().flat_map(|(_, widgets, _)| widgets) {
                tree.glide_from(*widget, [0.0; 2]);
                tree.end_fade(*widget);
            }
        }
        (self.context, self.things) = (context, things);
    }
}
