//! Arranges widgets from top to bottom.

use crate::tree::{LayoutCtx, Size, Widget};

const MARGIN: f32 = 24.0;
const GAP: f32 = 16.0;

/// Children in order, each as wide as the column allows.
pub struct Column;

impl Widget for Column {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let width = (max.w - 2.0 * MARGIN).max(0.0);
        let mut y = MARGIN;
        for child in ctx.children() {
            let height = (max.h - y - MARGIN).max(0.0);
            let size = ctx.layout_child(child, Size::new(width, height));
            ctx.place_child(child, MARGIN, y);
            y += size.h + GAP;
        }
        max
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::GenericContainer);
    }
}
