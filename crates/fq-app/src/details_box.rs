//! Song details: title, artist, album, year and cover picture.
//!
//! The box is one widget, like the box of Send feedback, so that it keeps the keyboard
//! throughout and nothing behind it gets any input.

use fq_gfx::{Color, Image, Primitive, Rect, Scene, TextLayout};
use fq_model::{Cover, Details, MOST_CHARACTERS};
use fq_ui::{
    accesskit,
    look::{self, Theme},
    text_field::TextField,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, PointerShape, Pointing, Size,
        Widget,
    },
};

/// The picture as it is shown, with the song's name for its file.
#[derive(Clone, Debug)]
pub struct Shown {
    pub file: String,
    /// The whole picture, which is cut to a square here.
    pub image: Image,
}

/// Something in the box that can have the keyboard or be clicked, in the order of Tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Field(usize),
    Picture,
    Choose,
    Remove,
    Cancel,
    Done,
}

const PARTS: [Part; 9] = [
    Part::Field(0),
    Part::Field(1),
    Part::Field(2),
    Part::Field(3),
    Part::Picture,
    Part::Choose,
    Part::Remove,
    Part::Cancel,
    Part::Done,
];

const NAMES: [&str; 4] = ["Title", "Artist", "Album", "Year"];
const WIDTH: f32 = 520.0;
const MARGIN: f32 = 8.0;
const EDGE: f32 = 12.0;
const GAP: f32 = 8.0;
const HEAD: f32 = 24.0;
const LINE: f32 = 18.0;
/// The side of the square picture.
const PICTURE: f32 = 176.0;
const LABEL: f32 = 48.0;
const BUTTON: f32 = 84.0;
/// How far an arrow key moves the cut, out of 1.
const STEP: f32 = 0.05;

const HINT: &str = "Drop a picture here";
const MOVE_HINT: &str = "Drag the picture, or use the arrows, to choose what is shown.";

#[derive(Clone, Copy)]
struct Places {
    all: Rect,
    picture: Rect,
    labels: [Rect; 4],
    fields: [Rect; 4],
    choose: Rect,
    remove: Rect,
    cancel: Rect,
    done: Rect,
    status: Rect,
}

impl Default for Places {
    fn default() -> Self {
        let none = Rect::new(0.0, 0.0, 0.0, 0.0);
        Self {
            all: none,
            picture: none,
            labels: [none; 4],
            fields: [none; 4],
            choose: none,
            remove: none,
            cancel: none,
            done: none,
            status: none,
        }
    }
}

struct Words {
    heading: TextLayout,
    labels: [TextLayout; 4],
    hint: TextLayout,
    choose: TextLayout,
    remove: TextLayout,
    cancel: TextLayout,
    done: TextLayout,
    status: TextLayout,
}

/// The box over the studio. Sends [`Action::Submitted`] for Done, [`Action::Closed`] for
/// Cancel and [`Action::Pressed`] to choose a picture.
pub struct DetailsBox {
    fields: [TextField; 4],
    picture: Option<Shown>,
    /// Where the square is cut, from 0 to 1.
    cut: f32,
    on: Part,
    /// A line for the user, such as why a picture was refused.
    status: String,
    pressed: Option<Part>,
    /// Where the picture was last held, along its longer side, and the cut then.
    held: Option<(f32, f32)>,
    places: Places,
    words: Option<Words>,
}

impl DetailsBox {
    pub fn new() -> Self {
        Self {
            fields: NAMES.map(|name| TextField::new(name, "").bare()),
            picture: None,
            cut: 0.5,
            on: Part::Field(0),
            status: String::new(),
            pressed: None,
            held: None,
            places: Places::default(),
            words: None,
        }
    }

    /// Shows these details, with the keyboard in the title.
    pub fn open(&mut self, details: &Details, picture: Option<Shown>, ctx: &mut EventCtx) {
        let texts = [
            &details.title,
            &details.artist,
            &details.album,
            &details.year,
        ];
        for (field, text) in self.fields.iter_mut().zip(texts) {
            field.set_text(text, ctx);
        }
        self.cut = details.cover.as_ref().map_or(0.5, |cover| cover.cut);
        self.picture = picture;
        (self.on, self.pressed, self.held) = (Part::Field(0), None, None);
        self.say_how_to_move();
    }

    /// What has been filled in.
    pub fn details(&self) -> Details {
        let [title, artist, album, year] = self.fields.each_ref().map(|field| {
            let text = field.text().trim();
            let text = text.chars().filter(|c| !c.is_control());
            text.take(MOST_CHARACTERS).collect::<String>()
        });
        let year = year.chars().filter(char::is_ascii_digit).take(4).collect();
        let cover = self.picture.as_ref().map(|picture| Cover {
            file: picture.file.clone(),
            cut: self.cut,
        });
        Details {
            title,
            artist,
            album,
            year,
            cover,
        }
    }

    /// Another picture, cut in the middle.
    pub fn set_picture(&mut self, picture: Shown) {
        (self.picture, self.cut) = (Some(picture), 0.5);
        self.say_how_to_move();
    }

    fn say_how_to_move(&mut self) {
        let hint = if self.can_move() { MOVE_HINT } else { "" };
        self.say(hint);
    }

    pub fn say(&mut self, status: &str) {
        self.status = status.into();
        self.words = None;
    }

    #[cfg(test)]
    pub fn status(&self) -> &str {
        &self.status
    }

    #[cfg(test)]
    pub fn cut(&self) -> f32 {
        self.cut
    }

    #[cfg(test)]
    pub fn picture(&self) -> Option<&Shown> {
        self.picture.as_ref()
    }

    /// Where a part was in the last layout.
    #[cfg(test)]
    pub fn area(&self, part: Part) -> Rect {
        self.area_of(part)
    }

    /// The part of the picture that the square shows, and how far it can move, in the
    /// picture's own dots.
    fn source(&self) -> Option<(Rect, f32)> {
        let image = &self.picture.as_ref()?.image;
        let (width, height) = (image.width() as f32, image.height() as f32);
        let side = width.min(height);
        let spare = width.max(height) - side;
        let at = (spare * self.cut).round();
        let [x, y] = if width > height { [at, 0.0] } else { [0.0, at] };
        Some((Rect::new(x, y, side, side), spare))
    }

    fn can_move(&self) -> bool {
        self.source().is_some_and(|(_, spare)| spare >= 1.0)
    }

    fn can_use(&self, part: Part) -> bool {
        match part {
            Part::Picture => self.can_move(),
            Part::Remove => self.picture.is_some(),
            _ => true,
        }
    }

    fn area_of(&self, part: Part) -> Rect {
        let places = &self.places;
        match part {
            Part::Field(i) => places.fields[i],
            Part::Picture => places.picture,
            Part::Choose => places.choose,
            Part::Remove => places.remove,
            Part::Cancel => places.cancel,
            Part::Done => places.done,
        }
    }

    fn part_at(&self, point: [f32; 2]) -> Option<Part> {
        let mut parts = PARTS.into_iter().filter(|part| self.can_use(*part));
        parts.find(|part| self.area_of(*part).contains(point))
    }

    /// Moves the keyboard to the next part, or the one before.
    fn step(&mut self, back: bool) {
        let parts: Vec<Part> = PARTS
            .into_iter()
            .filter(|part| self.can_use(*part))
            .collect();
        let now = parts.iter().position(|part| *part == self.on).unwrap_or(0);
        let step = if back { parts.len() - 1 } else { 1 };
        self.on = parts[(now + step) % parts.len()];
    }

    fn press(&mut self, part: Part, ctx: &mut EventCtx) {
        match part {
            Part::Choose => ctx.emit(Action::Pressed),
            Part::Remove => {
                self.picture = None;
                self.on = Part::Choose;
                self.say("");
            }
            Part::Cancel => ctx.emit(Action::Closed),
            Part::Done => ctx.emit(Action::Submitted),
            Part::Field(_) | Part::Picture => {}
        }
        ctx.redraw();
    }

    /// Passes an event to a field, with its point measured from that field.
    fn type_in(&mut self, i: usize, event: &Event, ctx: &mut EventCtx) {
        let Rect { x, y, .. } = self.places.fields[i];
        let mut event = event.clone();
        if let Event::PointerDown { point, .. }
        | Event::PointerMove { point }
        | Event::PointerUp { point } = &mut event
        {
            *point = [point[0] - x, point[1] - y];
        }
        let _ = self.fields[i].event(ctx, &event);
    }

    fn move_cut(&mut self, by: f32, ctx: &mut EventCtx) {
        self.cut = (self.cut + by).clamp(0.0, 1.0);
        ctx.redraw();
    }

    /// The pointer's place along the side of the picture that is cut.
    fn along(&self, [x, y]: [f32; 2]) -> f32 {
        let wide = self.picture.as_ref();
        let wide = wide.is_some_and(|p| p.image.width() > p.image.height());
        if wide { x } else { y }
    }

    fn key(&mut self, event: &Event, ctx: &mut EventCtx) {
        let Event::KeyDown {
            key,
            modifiers,
            repeat,
        } = *event
        else {
            return;
        };
        match key {
            Key::Escape => ctx.emit(Action::Closed),
            Key::Tab if !modifiers.command => {
                self.step(modifiers.shift);
                ctx.redraw();
            }
            // Return finishes from a field too.
            Key::Enter if matches!(self.on, Part::Field(_)) => {
                if !repeat {
                    ctx.emit(Action::Submitted);
                }
            }
            _ if matches!(self.on, Part::Field(_)) => {
                if let Part::Field(i) = self.on {
                    self.type_in(i, event, ctx);
                }
            }
            Key::Enter | Key::Space if !repeat && !modifiers.command => {
                if self.can_use(self.on) {
                    self.press(self.on, ctx);
                }
            }
            Key::Left | Key::Up if self.on == Part::Picture => self.move_cut(-STEP, ctx),
            Key::Right | Key::Down if self.on == Part::Picture => self.move_cut(STEP, ctx),
            _ => {}
        }
    }

    fn arrange(window: Size) -> Places {
        let w = WIDTH.min(window.w - 2.0 * MARGIN).max(0.0);
        let buttons_height = look::CONTROL_HEIGHT;
        let h = 2.0 * EDGE + HEAD + PICTURE + GAP + LINE + GAP + buttons_height;
        let h = h.min(window.h - 2.0 * MARGIN).max(0.0);
        let all = Rect::new((window.w - w) / 2.0, (window.h - h) / 2.0, w, h);
        let x = all.x + EDGE;
        let top = all.y + EDGE + HEAD;
        let picture = Rect::new(x, top, PICTURE, PICTURE);
        let left = x + PICTURE + EDGE;
        let right = all.x + w - EDGE;
        let row = |i: usize| top + i as f32 * (look::CONTROL_HEIGHT + GAP);
        let labels = [0, 1, 2, 3].map(|i| Rect::new(left, row(i), LABEL, look::CONTROL_HEIGHT));
        let fields = [0, 1, 2, 3].map(|i| {
            let from = left + LABEL;
            Rect::new(from, row(i), (right - from).max(0.0), look::CONTROL_HEIGHT)
        });
        let status = Rect::new(x, top + PICTURE + GAP, w - 2.0 * EDGE, LINE);
        let y = status.y + LINE + GAP;
        let button = |from: f32, width: f32| Rect::new(from, y, width, buttons_height);
        Places {
            all,
            picture,
            labels,
            fields,
            choose: button(x, 130.0),
            remove: button(x + 130.0 + GAP, BUTTON),
            cancel: button(right - 2.0 * BUTTON - GAP, BUTTON),
            done: button(right - BUTTON, BUTTON),
            status,
        }
    }

    fn paint_button(&self, theme: Theme, scene: &mut Scene, part: Part, text: &TextLayout) {
        let area = self.area_of(part);
        let (fill, ink) = match (part, self.can_use(part)) {
            (Part::Done, _) => (theme.accent(), theme.on_accent()),
            (_, true) => (theme.control_hovered(), theme.text()),
            (_, false) => (theme.control(), theme.faint_text()),
        };
        scene.push(Primitive::Quad {
            rect: area,
            radius: look::RADIUS,
            fill,
            border: 1.0,
            border_color: theme.field_edge(),
        });
        let x = area.x + (area.w - text.width()) / 2.0;
        draw(scene, text, area, x, ink);
    }
}

/// Draws one line in the middle of an area, cut off outside it.
fn draw(scene: &mut Scene, layout: &TextLayout, area: Rect, x: f32, color: Color) {
    scene.push_clip(area);
    scene.push(Primitive::Text {
        layout: layout.clone(),
        origin: [x, area.y + (area.h - layout.height()) / 2.0],
        color,
    });
    scene.pop_clip();
}

impl Widget for DetailsBox {
    fn takes_text(&self) -> bool {
        true
    }

    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        let places = Self::arrange(max);
        self.places = places;
        for (i, field) in self.fields.iter_mut().enumerate() {
            let area = places.fields[i];
            field.layout(ctx, Size::new(area.w, area.h));
            field.set_active(self.on == Part::Field(i));
        }
        if self.words.is_none() {
            let mut plain = |text: &str| ctx.text.layout(text, look::TEXT, None);
            let words = Words {
                heading: plain("Song details"),
                labels: NAMES.map(&mut plain),
                hint: plain(HINT),
                choose: plain("Choose picture…"),
                remove: plain("Remove"),
                cancel: plain("Cancel"),
                done: plain("Done"),
                status: ctx.text.layout(&self.status, look::SMALL_TEXT, None),
            };
            self.words = Some(words);
        }
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match *event {
            Event::PointerDown { point, .. } => {
                ctx.request_focus();
                self.pressed = self.part_at(point);
                match self.pressed {
                    Some(Part::Field(i)) => {
                        self.on = Part::Field(i);
                        self.type_in(i, event, ctx);
                    }
                    Some(Part::Picture) => {
                        self.on = Part::Picture;
                        self.held = Some((self.along(point), self.cut));
                    }
                    _ => {}
                }
                ctx.redraw();
            }
            Event::PointerMove { point } => match (self.pressed, self.held) {
                (Some(Part::Field(i)), _) => self.type_in(i, event, ctx),
                (Some(Part::Picture), Some((from, cut))) => {
                    if let Some((source, spare)) = self.source() {
                        // The picture follows the pointer.
                        let moved = (self.along(point) - from) * source.w / PICTURE;
                        self.cut = (cut - moved / spare.max(1.0)).clamp(0.0, 1.0);
                        ctx.redraw();
                    }
                }
                _ => {}
            },
            Event::PointerUp { point } => {
                self.held = None;
                match self.pressed.take() {
                    Some(Part::Field(i)) => self.type_in(i, event, ctx),
                    Some(part) if self.part_at(point) == Some(part) => self.press(part, ctx),
                    _ => {}
                }
            }
            Event::PointerCancel | Event::FocusLost => {
                (self.pressed, self.held) = (None, None);
                for i in 0..self.fields.len() {
                    self.type_in(i, event, ctx);
                }
            }
            Event::KeyDown { .. } => self.key(event, ctx),
            Event::Text(_) | Event::ReplaceBefore { .. } | Event::Composition { .. } => {
                if let Part::Field(i) = self.on {
                    self.type_in(i, event, ctx);
                }
            }
            // Nothing behind the box hears of anything.
            _ => {}
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let window = ctx.rect();
        let places = self.places;
        scene.fill(window, 0.0, Color([0.0, 0.0, 0.0, 0.45]));
        scene.push(Primitive::Quad {
            rect: places.all,
            radius: look::RADIUS,
            fill: theme.panel(),
            border: 1.0,
            border_color: theme.field_edge(),
        });
        let Some(words) = &self.words else { return };
        let left = places.all.x + EDGE;
        let head = Rect::new(left, places.all.y + EDGE, places.status.w, HEAD - GAP);
        draw(scene, &words.heading, head, left, theme.text());
        scene.push(Primitive::Quad {
            rect: places.picture,
            radius: 0.0,
            fill: theme.control(),
            border: 1.0,
            border_color: theme.field_edge(),
        });
        match (self.source(), &self.picture) {
            (Some((source, _)), Some(picture)) => scene.push(Primitive::Image {
                rect: places.picture,
                image: picture.image.clone(),
                source,
                opacity: 1.0,
            }),
            _ => {
                let x = places.picture.x + (places.picture.w - words.hint.width()) / 2.0;
                draw(scene, &words.hint, places.picture, x, theme.faint_text());
            }
        }
        for (i, field) in self.fields.iter().enumerate() {
            let label = places.labels[i];
            draw(scene, &words.labels[i], label, label.x, theme.faint_text());
            field.paint(&mut ctx.within(places.fields[i]), scene);
        }
        draw(
            scene,
            &words.status,
            places.status,
            left,
            theme.faint_text(),
        );
        self.paint_button(theme, scene, Part::Choose, &words.choose);
        self.paint_button(theme, scene, Part::Remove, &words.remove);
        self.paint_button(theme, scene, Part::Cancel, &words.cancel);
        self.paint_button(theme, scene, Part::Done, &words.done);
        // The fields show their own.
        if ctx.shows_ring() && ctx.focused() && !matches!(self.on, Part::Field(_)) {
            scene.push(Primitive::Quad {
                rect: self.area_of(self.on),
                radius: look::RADIUS,
                fill: Color::TRANSPARENT,
                border: 2.0,
                border_color: theme.accent(),
            });
        }
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        match self.part_at(at.point) {
            Some(Part::Field(_)) => PointerShape::Text,
            Some(Part::Picture) => PointerShape::Grab,
            Some(_) => PointerShape::Hand,
            None => PointerShape::Usual,
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Dialog);
        node.set_label("Song details");
    }
}
