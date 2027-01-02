//! What the window shows: the top bar, the box to drop recordings on and the status line.
//! None of it knows about the window, so all of it can be tested anywhere.

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use fq_gfx::{Color, Primitive, Rect, Scene, TextLayout, TextStyle, TextSystem};
use fq_shell::{theme_file, zoom::Zoom};
use fq_ui::{
    accesskit,
    button::Button,
    look::{self, Theme},
    menu::{MenuButton, MenuItem},
    tree::{
        Action, Clipboard, Event, Key, LayoutCtx, Motion, PaintCtx, PointerShape, Services, Size,
        Tree, Widget, WidgetId,
    },
};

#[cfg(test)]
mod tests;

/// Any smaller, and the screen would be cramped.
pub const SMALLEST_WINDOW: (f32, f32) = (900.0, 620.0);
/// The top bar, which is also the window's title bar.
pub const BAR_HEIGHT: f32 = 52.0;
const STATUS_HEIGHT: f32 = 28.0;
/// Between the sides of the window and what is nearest to them in the top bar.
const BAR_MARGIN: f32 = 14.0;
const STATUS_MARGIN: f32 = 20.0;
const LINE: f32 = 1.0;

const HEADING: &str = "Drop your recordings here";
const HEADING_TEXT: TextStyle = TextStyle {
    size: 17.0,
    weight: 500.0,
};
const EXPLANATION: &str = "One sound in each file. It doesn't matter what they're called. Each is placed on the key that it was played at.";
/// The widest line of the explanation.
const EXPLANATION_WIDTH: f32 = 330.0;
/// Between the heading and the explanation.
const HEADING_GAP: f32 = 8.0;
/// Between the words and the sides of the box.
const BOX_PADDING: [f32; 2] = [72.0, 52.0];
const BOX_RADIUS: f32 = 12.0;
/// The length of each dash of the box's edge, and of each gap.
const DASH: [f32; 2] = [4.0, 3.0];

/// The status line after files are dropped, until the app can read them.
pub const CANNOT_READ: &str = "This version can't read recordings yet.";

/// Something to do that the menus offer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Theme(Theme),
    ZoomIn,
    ZoomOut,
    ZoomReset,
}

impl Choice {
    pub const ALL: [Self; 6] = [
        Self::Theme(Theme::Charcoal),
        Self::Theme(Theme::Black),
        Self::Theme(Theme::Light),
        Self::ZoomIn,
        Self::ZoomOut,
        Self::ZoomReset,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Theme(theme) => theme.name(),
            Self::ZoomIn => "Zoom in",
            Self::ZoomOut => "Zoom out",
            Self::ZoomReset => "Actual size",
        }
    }

    /// The key that does it with Command.
    pub fn key(self) -> Option<char> {
        match self {
            Self::Theme(_) => None,
            Self::ZoomIn => Some('='),
            Self::ZoomOut => Some('-'),
            Self::ZoomReset => Some('0'),
        }
    }
}

struct Ids {
    name: WidgetId,
    drop_box: WidgetId,
}

/// The whole window's content, and the choices that are remembered.
pub struct Screen {
    tree: Tree,
    ids: Ids,
    folder: Option<PathBuf>,
    zoom: Zoom,
}

impl Screen {
    /// `folder` is where the app keeps its own files, if it may.
    pub fn new(folder: Option<&Path>) -> Self {
        let mut tree = Tree::new(Layout::default());
        tree.set_theme(theme_file::load(folder));
        let root = tree.root();
        let name = tree.add(root, MenuButton::new("New instrument", Vec::new()));
        tree.add(
            root,
            // It becomes the main button once there is something to add.
            Button::new("Add to Echea")
                .disabled()
                .about("Add some recordings first."),
        );
        let ids = Ids {
            name,
            drop_box: tree.add(root, DropBox::default()),
        };
        let mut screen = Self {
            tree,
            ids,
            folder: folder.map(Path::to_owned),
            zoom: Zoom::load(folder, SMALLEST_WINDOW),
        };
        screen.show_choices();
        screen
    }

    pub fn theme(&self) -> Theme {
        self.tree.theme()
    }

    /// The size to draw at in a window of this many of the system's points.
    pub fn zoom_for(&mut self, window: Size) -> f32 {
        let before = self.zoom.now();
        let now = self.zoom.fit(window);
        if before != now {
            self.show_choices();
        }
        now
    }

    /// Whether the choice would change anything now.
    pub fn can(&self, choice: Choice) -> bool {
        match choice {
            Choice::Theme(_) => true,
            Choice::ZoomIn => self.zoom.can_go_closer(),
            Choice::ZoomOut => self.zoom.can_go_further(),
            Choice::ZoomReset => !self.zoom.is_usual(),
        }
    }

    /// Does it, and remembers it. Returns whether anything changed.
    pub fn choose(&mut self, choice: Choice) -> bool {
        let changed = match choice {
            Choice::Theme(theme) => {
                let changed = theme != self.theme();
                if changed {
                    self.tree.set_theme(theme);
                    theme_file::save(self.folder.as_deref(), theme);
                }
                changed
            }
            Choice::ZoomIn => self.zoom.closer(),
            Choice::ZoomOut => self.zoom.further(),
            Choice::ZoomReset => self.zoom.reset(),
        };
        if changed && !matches!(choice, Choice::Theme(_)) {
            self.zoom.save(self.folder.as_deref());
        }
        if changed {
            self.show_choices();
        }
        changed
    }

    /// Ticks the theme in the name's menu, and makes faint what would do nothing.
    fn show_choices(&mut self) {
        let items = Choice::ALL.into_iter().map(|choice| {
            let mut item =
                MenuItem::new(choice.name()).ticked(choice == Choice::Theme(self.theme()));
            if let Some(key) = choice.key() {
                let command = if cfg!(target_os = "macos") {
                    "⌘"
                } else {
                    "Ctrl+"
                };
                item = item.shortcut(format!("{command}{key}"));
            }
            if choice == Choice::ZoomIn {
                item = item.line_above();
            }
            if !self.can(choice) {
                item = item.disabled();
            }
            item
        });
        let items = items.collect();
        if let Some(menu) = self.tree.get_mut::<MenuButton>(self.ids.name) {
            menu.set_items(items);
        }
    }

    pub fn set_window_buttons(&mut self, width: f32) {
        let root = self.tree.root();
        if let Some(layout) = self.tree.get_mut::<Layout>(root) {
            layout.window_buttons = width;
        }
    }

    pub fn set_window_active(&mut self, active: bool) {
        self.tree.set_window_active(active);
    }

    pub fn set_motion(&mut self, motion: Motion) {
        self.tree.set_motion(motion);
    }

    /// The time that the next frame shows.
    pub fn set_time(&mut self, now: Instant) {
        self.tree.set_time(now);
    }

    pub fn layout(&mut self, size: Size, text: &mut TextSystem) {
        self.tree.layout(size, text);
    }

    pub fn paint(&self, scene: &mut Scene) {
        self.tree.paint(scene);
    }

    /// Handles input. Returns whether to draw again.
    pub fn event(
        &mut self,
        event: &Event,
        text: &mut TextSystem,
        clipboard: &mut dyn Clipboard,
    ) -> bool {
        let mut services = Services { text, clipboard };
        let outcome = self.tree.event(event, &mut services);
        let mut redraw = outcome.redraw;
        for (id, action) in outcome.actions {
            if let (true, Action::Chosen(item)) = (id == self.ids.name, action)
                && let Some(choice) = Choice::ALL.get(item)
            {
                redraw |= self.choose(*choice);
            }
        }
        if !outcome.used
            && let Event::KeyDown {
                key: Key::Character(key),
                modifiers,
                ..
            } = *event
            && modifiers.command
        {
            // The key with `+` on it also has `=`.
            let key = if key == '+' { '=' } else { key };
            if let Some(choice) = Choice::ALL.into_iter().find(|c| c.key() == Some(key)) {
                redraw |= self.choose(choice);
            }
        }
        redraw
    }

    /// Files are held over the window, or have left it. Returns whether that is a change.
    pub fn hover_files(&mut self, over: bool) -> bool {
        let drop_box = self.tree.get_mut::<DropBox>(self.ids.drop_box);
        drop_box.is_some_and(|drop_box| std::mem::replace(&mut drop_box.over, over) != over)
    }

    /// Files were dropped on the window. Nothing reads them yet.
    pub fn drop_files(&mut self, paths: &[PathBuf]) {
        self.hover_files(false);
        let root = self.tree.root();
        if let Some(layout) = self.tree.get_mut::<Layout>(root)
            && !paths.is_empty()
        {
            layout.status = CANNOT_READ;
        }
    }

    /// What the status line says.
    #[cfg(test)]
    fn status(&self) -> &'static str {
        let layout = self.tree.get::<Layout>(self.tree.root());
        layout.map_or("", |layout| layout.status)
    }

    /// Whether a press here should move the window, as a press of a title bar does.
    pub fn moves_window(&self, point: [f32; 2]) -> bool {
        point[1] < BAR_HEIGHT
            && self.tree.popup().is_none()
            && self.tree.hit_test(point) == Some(self.tree.root())
    }

    #[cfg(test)]
    fn rect_of_name(&self) -> Rect {
        self.tree.rect(self.ids.name)
    }

    #[cfg(test)]
    fn drop_box(&self) -> Rect {
        self.tree.rect(self.ids.drop_box)
    }

    pub fn pointer_shape(&self) -> PointerShape {
        self.tree.pointer_shape()
    }

    /// Whether something is moving, so that another frame is needed after the one at
    /// this time.
    pub fn is_moving(&self, now: Instant) -> bool {
        self.tree.is_moving(now)
    }

    /// Shows or hides help whose time has come. Returns whether to draw again.
    pub fn update(&mut self, now: Instant) -> bool {
        self.tree.update_help(now)
    }

    /// How long until [`update`](Self::update) has something to do.
    pub fn due(&self, now: Instant) -> Option<Duration> {
        self.tree.help_due(now)
    }
}

/// Places everything, and draws the areas, the lines and the status line.
#[derive(Default)]
struct Layout {
    /// Width that the system's buttons cover in the top left corner.
    window_buttons: f32,
    status: &'static str,
    status_text: Option<(&'static str, TextLayout)>,
}

impl Widget for Layout {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let [name, add, drop_box] = ctx.children()[..] else {
            return max;
        };
        let left = BAR_MARGIN.max(self.window_buttons);
        let mut place_in_bar = |id, x: Option<f32>| {
            let size = ctx.layout_child(id, Size::new(max.w / 2.0, BAR_HEIGHT));
            let x = x.unwrap_or(max.w - BAR_MARGIN - size.w);
            ctx.place_child(id, x, (BAR_HEIGHT - size.h) / 2.0);
        };
        place_in_bar(name, Some(left));
        place_in_bar(add, None);
        let room = (max.h - BAR_HEIGHT - STATUS_HEIGHT).max(0.0);
        let size = ctx.layout_child(drop_box, Size::new(max.w, room));
        ctx.place_child(
            drop_box,
            ((max.w - size.w) / 2.0).round(),
            (BAR_HEIGHT + (room - size.h) / 2.0).round(),
        );
        if self.status_text.as_ref().map(|(words, _)| *words) != Some(self.status) {
            let shaped = ctx.text.layout(self.status, look::SMALL_TEXT, None);
            self.status_text = Some((self.status, shaped));
        }
        max
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let window = ctx.rect();
        let room = (window.h - BAR_HEIGHT - STATUS_HEIGHT).max(0.0);
        let middle = Rect::new(window.x, window.y + BAR_HEIGHT, window.w, room);
        scene.fill(middle, 0.0, theme.panel());
        for top in [BAR_HEIGHT - LINE, BAR_HEIGHT + room] {
            let line = Rect::new(window.x, window.y + top, window.w, LINE);
            scene.fill(line, 0.0, theme.field_edge());
        }
        if let Some((words, shaped)) = &self.status_text
            && !words.is_empty()
        {
            let y = window.y + window.h - (STATUS_HEIGHT + shaped.height()) / 2.0;
            scene.push(Primitive::Text {
                layout: shaped.clone(),
                origin: [window.x + STATUS_MARGIN, y],
                color: theme.faint_text(),
            });
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::GenericContainer);
    }
}

/// The dashed box with the words about what to do.
#[derive(Default)]
struct DropBox {
    /// Files are held over the window.
    over: bool,
    heading: Option<TextLayout>,
    /// The explanation, a line at a time, so that each can be centred.
    lines: Vec<TextLayout>,
}

impl Widget for DropBox {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        if self.heading.is_none() {
            self.heading = Some(ctx.text.layout(HEADING, HEADING_TEXT, None));
            self.lines = wrap(EXPLANATION, EXPLANATION_WIDTH, ctx.text);
        }
        let heading = self.heading.as_ref();
        let words = self.lines.iter().chain(heading);
        let width = words.clone().map(TextLayout::width).fold(0.0, f32::max);
        let height = words.map(TextLayout::height).sum::<f32>() + HEADING_GAP;
        Size::new(
            (width + 2.0 * BOX_PADDING[0]).ceil().min(max.w),
            (height + 2.0 * BOX_PADDING[1]).ceil().min(max.h),
        )
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let area = ctx.rect();
        let (edge, width) = if self.over {
            (theme.accent(), 2.0)
        } else {
            (theme.field_edge(), 1.0)
        };
        dashed(area, edge, width, scene);
        let Some(heading) = &self.heading else { return };
        let mut y = area.y + BOX_PADDING[1];
        let mut line = |words: &TextLayout, color, gap| {
            let x = area.x + (area.w - words.width()) / 2.0;
            scene.push(Primitive::Text {
                layout: words.clone(),
                origin: [x, y],
                color,
            });
            y += words.height() + gap;
        };
        line(heading, theme.text(), HEADING_GAP);
        for words in &self.lines {
            line(words, theme.faint_text(), 0.0);
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Label);
        node.set_label(HEADING);
    }
}

/// Breaks text into lines no wider than this, between words.
fn wrap(words: &str, width: f32, text: &mut TextSystem) -> Vec<TextLayout> {
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut shaped = None;
    for word in words.split(' ') {
        let longer = if line.is_empty() {
            word.to_owned()
        } else {
            format!("{line} {word}")
        };
        let layout = text.layout(&longer, look::TEXT, None);
        if layout.width() <= width || line.is_empty() {
            (line, shaped) = (longer, Some(layout));
        } else {
            lines.extend(shaped.take());
            line = word.to_owned();
            shaped = Some(text.layout(word, look::TEXT, None));
        }
    }
    lines.extend(shaped);
    lines
}

/// A dashed line around a rounded box.
fn dashed(area: Rect, color: Color, width: f32, scene: &mut Scene) {
    let [dash, gap] = DASH;
    let along = |length: f32| {
        let count = ((length + gap) / (dash + gap)).floor().max(0.0) as usize;
        (0..count).map(move |i| i as f32 * (dash + gap))
    };
    let straight = [area.w, area.h].map(|side| (side - 2.0 * BOX_RADIUS).max(0.0));
    for offset in along(straight[0]) {
        for y in [area.y, area.y + area.h - width] {
            let x = area.x + BOX_RADIUS + offset;
            scene.fill(Rect::new(x, y, dash, width), 0.0, color);
        }
    }
    for offset in along(straight[1]) {
        for x in [area.x, area.x + area.w - width] {
            let y = area.y + BOX_RADIUS + offset;
            scene.fill(Rect::new(x, y, width, dash), 0.0, color);
        }
    }
    let quarter = std::f32::consts::FRAC_PI_2;
    let inner = BOX_RADIUS - width / 2.0;
    let (left, top) = (area.x + BOX_RADIUS, area.y + BOX_RADIUS);
    let (right, bottom) = (area.x + area.w - BOX_RADIUS, area.y + area.h - BOX_RADIUS);
    for (center, start) in [
        ([right, bottom], 0.0),
        ([left, bottom], quarter),
        ([left, top], 2.0 * quarter),
        ([right, top], 3.0 * quarter),
    ] {
        scene.push(Primitive::Arc {
            center,
            radius: inner,
            width,
            start,
            sweep: quarter,
            color,
        });
    }
}
