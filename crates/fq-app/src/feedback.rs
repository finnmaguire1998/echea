//! Send feedback: the message, the email it becomes, and the box it is written in.
//!
//! The box is one widget, so that it keeps the keyboard throughout and nothing behind it
//! gets any input. Only what the preview shows is ever sent.

use fq_gfx::{Color, Primitive, Rect, Scene, TextLayout, TextStyle};
use fq_ui::{
    accesskit,
    look::{self, Theme},
    text_area::TextArea,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, PaintCtx, PointerShape, Pointing, Size,
        Widget,
    },
};

/// Where feedback goes. Anyone with the app can see it, so its replacement must be a new
/// mailbox, never a personal one.
pub const MAILBOX: &str = "feedback@example.com";
/// Nothing offers Send feedback while the address is a made-up one.
pub fn has_address() -> bool {
    !MAILBOX.ends_with("@example.com")
}

/// Who looks after what is sent.
pub const NAME: &str = "Echea Team";
/// The most characters in a message.
pub const LIMIT: usize = 2000;
/// From this many, the box counts them.
const COUNT_FROM: usize = 1800;

const SMALL_PRINT: &str = "Your email address is sent with your message. We use it only to reply \
    and to fix problems.";
const SENT: &str = "Press Send in your email app to finish.";
const COPIED: &str = "Copied.";
const NOT_COPIED: &str = "The message could not be copied.";

/// The short form of `docs/privacy.md`.
pub fn notice() -> String {
    [
        format!("{NAME} looks after these details. Write to {MAILBOX}."),
        "We get your message, the email address it came from, the app version, the macOS \
         version and the Mac model."
            .into(),
        "We use them to reply, fix faults and decide what to build. The legal basis is \
         legitimate interests."
            .into(),
        "Our email provider handles them, and so does Anthropic if Claude reads or sorts the \
         messages. These companies may store them outside the UK."
            .into(),
        "Emails are deleted after 12 months.".into(),
        "You can ask to see, correct or delete your details, or object to their use. A \
         complaint about how they are handled is acknowledged within 30 days."
            .into(),
        "You can also complain to the Information Commissioner's Office (ico.org.uk).".into(),
    ]
    .join("\n\n")
}

/// What the message is about.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Broken,
    Idea,
    Question,
}

impl Kind {
    pub const ALL: [Self; 3] = [Self::Broken, Self::Idea, Self::Question];

    fn name(self) -> &'static str {
        match self {
            Self::Broken => "Something's broken",
            Self::Idea => "An idea",
            Self::Question => "A question",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Broken => "What happened, and what did you expect?",
            Self::Idea => "What would you like to do?",
            Self::Question => "What would you like to know?",
        }
    }

    fn subject(self) -> String {
        format!("Echea: {}", self.name())
    }
}

/// The line that says which app and Mac the message came from.
pub fn details(version: &str, commit: &str, macos: Option<&str>, model: Option<&str>) -> String {
    let macos = macos.unwrap_or("unknown");
    let model = model.unwrap_or("Mac unknown");
    format!("Echea {version} (commit {commit}) · macOS {macos} · {model}")
}

/// The whole of the email's text.
pub fn body(message: &str, details: &str) -> String {
    format!("{message}\n\n{details}")
}

/// The address that opens a ready-filled email.
pub fn mailto(kind: Kind, body: &str) -> String {
    let subject = encoded(&kind.subject());
    format!("mailto:{MAILBOX}?subject={subject}&body={}", encoded(body))
}

/// What goes on the clipboard, for someone to put into an email themselves.
pub fn copied(kind: Kind, body: &str) -> String {
    format!("To: {MAILBOX}\nSubject: {}\n\n{body}", kind.subject())
}

/// Percent-encodes all but letters, digits and four marks. Line breaks in email are two
/// characters.
fn encoded(text: &str) -> String {
    let mut encoded = String::new();
    for byte in text.replace('\n', "\r\n").bytes() {
        match byte {
            b'-' | b'.' | b'_' | b'~' => encoded.push(char::from(byte)),
            byte if byte.is_ascii_alphanumeric() => encoded.push(char::from(byte)),
            byte => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

/// Something in the box that can have the keyboard or be clicked, in the order of Tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Kind(usize),
    Message,
    Preview,
    /// The link to the notice, and back from it.
    Privacy,
    Open,
    Copy,
    Cancel,
}

const PARTS: [Part; 9] = [
    Part::Kind(0),
    Part::Kind(1),
    Part::Kind(2),
    Part::Message,
    Part::Preview,
    Part::Privacy,
    Part::Open,
    Part::Copy,
    Part::Cancel,
];

const WIDTH: f32 = 560.0;
const TALLEST: f32 = 600.0;
/// Around the box, and inside it.
const MARGIN: f32 = 8.0;
const EDGE: f32 = 12.0;
const GAP: f32 = 6.0;
const HEAD: f32 = 24.0;
const LINE: f32 = 18.0;
const SMALL_PRINT_HEIGHT: f32 = 32.0;
const LINK: f32 = 22.0;

/// Where everything is.
#[derive(Clone, Copy)]
struct Places {
    all: Rect,
    kinds: [Rect; 3],
    message: Rect,
    count: Rect,
    label: Rect,
    /// The preview, or the notice.
    preview: Rect,
    small_print: Rect,
    privacy: Rect,
    open: Rect,
    copy: Rect,
    cancel: Rect,
    status: Rect,
}

impl Default for Places {
    fn default() -> Self {
        let none = Rect::new(0.0, 0.0, 0.0, 0.0);
        Self {
            all: none,
            kinds: [none; 3],
            message: none,
            count: none,
            label: none,
            preview: none,
            small_print: none,
            privacy: none,
            open: none,
            copy: none,
            cancel: none,
            status: none,
        }
    }
}

struct Words {
    heading: TextLayout,
    kinds: [TextLayout; 3],
    count: TextLayout,
    label: TextLayout,
    /// The preview, or the notice.
    preview: TextLayout,
    small_print: TextLayout,
    privacy: TextLayout,
    open: TextLayout,
    copy: TextLayout,
    cancel: TextLayout,
    status: TextLayout,
}

/// The box over the studio. Sends [`Action::Submitted`] to open the email and
/// [`Action::Closed`]. What was typed stays while it is closed.
pub struct FeedbackBox {
    details: String,
    kind: Kind,
    message: TextArea,
    /// What will be sent.
    preview: String,
    /// The part with the keyboard.
    on: Part,
    notice: bool,
    status: String,
    scroll: f32,
    /// Where the pointer's button went down.
    pressed: Option<Part>,
    places: Places,
    words: Option<Words>,
}

impl FeedbackBox {
    /// `details` is the line about the app and the Mac.
    pub fn new(details: String) -> Self {
        let message = TextArea::new("Message", Kind::default().hint(), LIMIT);
        let preview = body("", &details);
        Self {
            details,
            kind: Kind::default(),
            message,
            preview,
            on: Part::Message,
            notice: false,
            status: String::new(),
            scroll: 0.0,
            pressed: None,
            places: Places::default(),
            words: None,
        }
    }

    /// Starts again at the message, with what was typed before.
    pub fn open(&mut self) {
        (self.on, self.notice, self.scroll) = (Part::Message, false, 0.0);
        self.pressed = None;
        self.say("");
    }

    #[cfg(test)]
    pub fn kind(&self) -> Kind {
        self.kind
    }

    #[cfg(test)]
    pub fn preview(&self) -> &str {
        &self.preview
    }

    #[cfg(test)]
    pub fn status(&self) -> &str {
        &self.status
    }

    #[cfg(test)]
    pub fn shows_notice(&self) -> bool {
        self.notice
    }

    #[cfg(test)]
    pub fn scrolled(&self) -> f32 {
        self.scroll
    }

    /// What is said of the message's length.
    pub(crate) fn count(&self) -> String {
        let count = self.message.text().chars().count();
        if count < COUNT_FROM {
            return String::new();
        }
        format!("{} / {}", grouped(count), grouped(LIMIT))
    }

    /// Where a part was in the last layout.
    #[cfg(test)]
    pub fn area(&self, part: Part) -> Rect {
        self.area_of(part)
    }

    /// The address that opens the email.
    pub fn address(&self) -> String {
        mailto(self.kind, &self.preview)
    }

    /// Says whether an email app took the address.
    pub fn opened(&mut self, opened: bool) {
        if opened {
            self.say(SENT);
        } else {
            self.say(&format!(
                "No email app opened. Copy the message and send it to {MAILBOX}."
            ));
        }
    }

    fn say(&mut self, status: &str) {
        self.status = status.into();
        self.words = None;
    }

    fn is_empty(&self) -> bool {
        self.message.text().trim().is_empty()
    }

    /// Whether a part is there to be used now.
    fn can_use(&self, part: Part) -> bool {
        match part {
            Part::Open | Part::Copy => !self.notice && !self.is_empty(),
            Part::Preview | Part::Privacy | Part::Cancel => true,
            Part::Kind(_) | Part::Message => !self.notice,
        }
    }

    fn area_of(&self, part: Part) -> Rect {
        let places = &self.places;
        match part {
            Part::Kind(i) => places.kinds[i],
            Part::Message => places.message,
            Part::Preview => places.preview,
            Part::Privacy => places.privacy,
            Part::Open => places.open,
            Part::Copy => places.copy,
            Part::Cancel => places.cancel,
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

    fn choose_kind(&mut self, kind: Kind) {
        self.kind = kind;
        self.message.set_placeholder(kind.hint());
        self.say("");
    }

    fn press(&mut self, part: Part, ctx: &mut EventCtx) {
        match part {
            Part::Kind(i) => self.choose_kind(Kind::ALL[i]),
            Part::Privacy => {
                (self.notice, self.scroll, self.words) = (!self.notice, 0.0, None);
            }
            Part::Open => ctx.emit(Action::Submitted),
            Part::Copy => {
                let text = copied(self.kind, &self.preview);
                match ctx.clipboard.write(&text) {
                    Ok(()) => self.say(COPIED),
                    Err(error) => {
                        ctx.report_error(error);
                        self.say(NOT_COPIED);
                    }
                }
            }
            Part::Cancel => ctx.emit(Action::Closed),
            Part::Message | Part::Preview => {}
        }
        ctx.redraw();
    }

    /// Passes an event to the text box, with its point measured from that box.
    fn type_in(&mut self, event: &Event, ctx: &mut EventCtx) {
        let Rect { x, y, .. } = self.places.message;
        let mut event = event.clone();
        if let Event::PointerDown { point, .. }
        | Event::PointerMove { point }
        | Event::PointerUp { point }
        | Event::Scroll { point, .. } = &mut event
        {
            *point = [point[0] - x, point[1] - y];
        }
        let _ = self.message.event(ctx, &event);
        let now = body(self.message.text(), &self.details);
        if now != self.preview {
            self.preview = now;
            self.say("");
        }
    }

    /// How far the preview can be scrolled down.
    fn furthest(&self) -> f32 {
        let words = self.words.as_ref();
        let height = words.map_or(0.0, |words| words.preview.height());
        (height + 2.0 * GAP - self.places.preview.h).max(0.0)
    }

    fn scroll_preview(&mut self, by: f32, ctx: &mut EventCtx) {
        self.scroll = (self.scroll + by).clamp(0.0, self.furthest());
        ctx.redraw();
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
            _ if self.on == Part::Message && !self.notice => self.type_in(event, ctx),
            Key::Enter | Key::Space if !repeat && !modifiers.command => {
                if self.can_use(self.on) {
                    self.press(self.on, ctx);
                }
            }
            Key::Up | Key::Down if self.on == Part::Preview => {
                let line = if key == Key::Up { -LINE } else { LINE };
                self.scroll_preview(line, ctx);
            }
            Key::Left | Key::Right => {
                if let Part::Kind(i) = self.on {
                    let next = if key == Key::Left { i + 2 } else { i + 1 } % 3;
                    self.on = Part::Kind(next);
                    self.choose_kind(Kind::ALL[next]);
                    ctx.redraw();
                }
            }
            _ => {}
        }
    }

    fn arrange(&self, window: Size) -> Places {
        let w = WIDTH.min(window.w - 2.0 * MARGIN).max(0.0);
        let h = TALLEST.min(window.h - 2.0 * MARGIN).max(0.0);
        let all = Rect::new((window.w - w) / 2.0, (window.h - h) / 2.0, w, h);
        let (x, inside) = (all.x + EDGE, (w - 2.0 * EDGE).max(0.0));
        let line = |y: f32, height: f32| Rect::new(x, y, inside, height);
        let kinds_y = all.y + EDGE + HEAD;
        let third = (inside - 2.0 * GAP) / 3.0;
        let kinds = [0.0, 1.0, 2.0].map(|i| {
            let left = x + i * (third + GAP);
            Rect::new(left, kinds_y, third, look::CONTROL_HEIGHT)
        });
        // From the bottom up.
        let status = line(all.y + h - EDGE - LINE, LINE);
        let buttons = status.y - GAP - look::CONTROL_HEIGHT;
        let button = |i: f32| {
            let left = x + i * (third + GAP);
            Rect::new(left, buttons, third, look::CONTROL_HEIGHT)
        };
        // Wider than its word, so that the ring does not touch it.
        let privacy = Rect::new(x - GAP, buttons - GAP - LINK, 64.0, LINK);
        let small_print = line(privacy.y - SMALL_PRINT_HEIGHT, SMALL_PRINT_HEIGHT);
        // The message and the preview share what is left.
        let top = kinds_y + look::CONTROL_HEIGHT + GAP;
        let room = (small_print.y - GAP - top - 2.0 * LINE).max(0.0);
        let message = line(top, (room * 0.55).round());
        let count = line(message.y + message.h, LINE);
        let label = line(count.y + LINE, LINE);
        let mut preview = line(label.y + LINE, room - message.h);
        if self.notice {
            preview = line(kinds_y, privacy.y - GAP - kinds_y);
        }
        Places {
            all,
            kinds,
            message,
            count,
            label,
            preview,
            small_print,
            privacy,
            open: button(0.0),
            copy: button(1.0),
            cancel: button(2.0),
            status,
        }
    }

    fn paint_button(
        &self,
        theme: Theme,
        scene: &mut Scene,
        part: Part,
        text: &TextLayout,
        chosen: bool,
    ) {
        let area = self.area_of(part);
        let (fill, ink) = match (chosen, self.can_use(part)) {
            (true, _) => (theme.accent(), theme.on_accent()),
            (false, true) => (theme.control_hovered(), theme.text()),
            (false, false) => (theme.control(), theme.faint_text()),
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

/// A number with a comma between the thousands.
fn grouped(number: usize) -> String {
    match number {
        0..1000 => number.to_string(),
        _ => format!("{},{:03}", number / 1000, number % 1000),
    }
}

impl Widget for FeedbackBox {
    fn takes_text(&self) -> bool {
        true
    }

    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let places = self.arrange(max);
        if self.places.message.w != places.message.w || self.places.preview != places.preview {
            self.words = None;
        }
        self.places = places;
        // This also accepts the keyboard, for the whole widget.
        self.message
            .layout(ctx, Size::new(places.message.w, places.message.h));
        self.message.set_active(self.on == Part::Message);
        if self.words.is_none() {
            let count = self.count();
            let (preview, link) = match self.notice {
                true => (notice(), "Back"),
                false => (self.preview.clone(), "Privacy"),
            };
            let wide = Some((places.preview.w - 2.0 * look::PADDING).max(0.0));
            let mut shape =
                |text: &str, style: TextStyle, width| ctx.text.layout(text, style, width);
            let mut plain = |text: &str| shape(text, look::TEXT, None);
            let words = Words {
                heading: plain("Send feedback"),
                kinds: Kind::ALL.map(|kind| plain(kind.name())),
                label: plain("What will be sent"),
                privacy: plain(link),
                open: plain("Open in email"),
                copy: plain("Copy message"),
                cancel: plain("Cancel"),
                preview: shape(&preview, look::TEXT, wide),
                count: shape(&count, look::SMALL_TEXT, None),
                small_print: shape(SMALL_PRINT, look::SMALL_TEXT, Some(places.small_print.w)),
                status: shape(&self.status, look::SMALL_TEXT, None),
            };
            self.words = Some(words);
        }
        // The text may be shorter now, or the window larger.
        self.scroll = self.scroll.min(self.furthest());
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match *event {
            Event::PointerDown { point, .. } => {
                ctx.request_focus();
                self.pressed = self.part_at(point);
                // A click on a button leaves the keyboard where typing goes.
                self.on = match self.pressed {
                    Some(part @ (Part::Message | Part::Preview)) => part,
                    _ => Part::Message,
                };
                if self.pressed == Some(Part::Message) {
                    self.type_in(event, ctx);
                }
                ctx.redraw();
            }
            Event::PointerMove { .. } if self.pressed == Some(Part::Message) => {
                self.type_in(event, ctx);
            }
            Event::PointerUp { point } => {
                let pressed = self.pressed.take();
                if pressed == Some(Part::Message) {
                    self.type_in(event, ctx);
                } else if let Some(part) = pressed
                    && self.part_at(point) == pressed
                {
                    self.press(part, ctx);
                }
            }
            Event::PointerCancel | Event::FocusLost => {
                self.pressed = None;
                self.type_in(event, ctx);
            }
            Event::Scroll { point, delta } => {
                if !self.notice && self.places.message.contains(point) {
                    self.type_in(event, ctx);
                } else if self.places.preview.contains(point) {
                    self.scroll_preview(delta[1], ctx);
                }
            }
            Event::KeyDown { .. } => self.key(event, ctx),
            Event::Text(_) | Event::ReplaceBefore { .. }
                if self.on == Part::Message && !self.notice =>
            {
                self.type_in(event, ctx);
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
        let head = Rect::new(left, places.all.y + EDGE, places.message.w, HEAD - GAP);
        draw(scene, &words.heading, head, left, theme.text());
        if !self.notice {
            for (i, name) in words.kinds.iter().enumerate() {
                let chosen = Kind::ALL[i] == self.kind;
                self.paint_button(theme, scene, Part::Kind(i), name, chosen);
            }
            self.message.paint(&mut ctx.within(places.message), scene);
            let right = places.count.x + places.count.w - words.count.width();
            draw(scene, &words.count, places.count, right, theme.faint_text());
            draw(scene, &words.label, places.label, left, theme.faint_text());
        }
        let preview = places.preview;
        scene.push(Primitive::Quad {
            rect: preview,
            radius: look::RADIUS,
            fill: theme.control(),
            border: 1.0,
            border_color: theme.field_edge(),
        });
        scene.push_clip(preview);
        scene.push(Primitive::Text {
            layout: words.preview.clone(),
            origin: [preview.x + look::PADDING, preview.y + GAP - self.scroll],
            color: theme.text(),
        });
        scene.pop_clip();
        if !self.notice {
            scene.push(Primitive::Text {
                layout: words.small_print.clone(),
                origin: [left, places.small_print.y],
                color: theme.faint_text(),
            });
        }
        draw(scene, &words.privacy, places.privacy, left, theme.accent());
        if !self.notice {
            self.paint_button(theme, scene, Part::Open, &words.open, false);
            self.paint_button(theme, scene, Part::Copy, &words.copy, false);
        }
        self.paint_button(theme, scene, Part::Cancel, &words.cancel, false);
        draw(
            scene,
            &words.status,
            places.status,
            left,
            theme.faint_text(),
        );
        // The message shows its own.
        if ctx.shows_ring() && ctx.focused() && self.on != Part::Message {
            let area = self.area_of(self.on);
            scene.push(Primitive::Quad {
                rect: area,
                radius: look::RADIUS,
                fill: Color::TRANSPARENT,
                border: 2.0,
                border_color: theme.accent(),
            });
        }
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        match self.part_at(at.point) {
            Some(Part::Message) => PointerShape::Text,
            Some(Part::Preview) | None => PointerShape::Usual,
            Some(_) => PointerShape::Hand,
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Dialog);
        node.set_label("Send feedback");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DETAILS: &str = "Echea 0.0.0 (commit abc1234) · macOS 15.2 · Mac15,3";

    /// What an email app reads from the address.
    fn read(address: &str) -> (String, String, String) {
        let rest = address.strip_prefix("mailto:").unwrap();
        let (to, rest) = rest.split_once("?subject=").unwrap();
        let (subject, body) = rest.split_once("&body=").unwrap();
        let decode = |text: &str| {
            let mut bytes = Vec::new();
            let mut rest = text.bytes();
            while let Some(byte) = rest.next() {
                match byte {
                    b'%' => {
                        let hex = [rest.next().unwrap(), rest.next().unwrap()];
                        let hex = std::str::from_utf8(&hex).unwrap();
                        bytes.push(u8::from_str_radix(hex, 16).unwrap());
                    }
                    byte => {
                        assert!(byte.is_ascii_alphanumeric() || b"-._~".contains(&byte));
                        bytes.push(byte);
                    }
                }
            }
            String::from_utf8(bytes).unwrap().replace("\r\n", "\n")
        };
        (to.into(), decode(subject), decode(body))
    }

    #[test]
    fn the_details_name_the_build_and_the_mac() {
        let all = details("0.0.0", "abc1234", Some("15.2"), Some("Mac15,3"));
        assert_eq!(all, DETAILS);
        let none = details("0.0.0", "unknown", None, None);
        assert_eq!(
            none,
            "Echea 0.0.0 (commit unknown) · macOS unknown · Mac unknown"
        );
    }

    #[test]
    fn each_kind_has_its_subject_and_hint() {
        let expected = [
            (
                "Echea: Something's broken",
                "What happened, and what did you expect?",
            ),
            ("Echea: An idea", "What would you like to do?"),
            ("Echea: A question", "What would you like to know?"),
        ];
        for (kind, (subject, hint)) in Kind::ALL.into_iter().zip(expected) {
            assert_eq!(read(&mailto(kind, "x")).1, subject);
            assert_eq!(kind.hint(), hint);
        }
    }

    #[test]
    fn awkward_text_arrives_unchanged_and_nothing_is_added() {
        let message = "A & B? #1 = 100% + é ü 日本\n\nSecond paragraph; 'quotes' \"too\"/\\";
        let body = body(message, DETAILS);
        assert_eq!(body, format!("{message}\n\n{DETAILS}"));
        let address = mailto(Kind::Broken, &body);
        assert!(address.contains("%0D%0A%0D%0A"));
        let (to, _, read_body) = read(&address);
        assert_eq!(to, MAILBOX);
        assert_eq!(read_body, body);
        assert_eq!(
            copied(Kind::Idea, &body),
            format!("To: {MAILBOX}\nSubject: Echea: An idea\n\n{body}")
        );
    }

    #[test]
    fn the_longest_message_is_whole() {
        let message = "é&?#%".repeat(LIMIT / 5);
        assert_eq!(message.chars().count(), LIMIT);
        let body = body(&message, DETAILS);
        assert_eq!(read(&mailto(Kind::Broken, &body)).2, body);
    }

    #[test]
    fn the_short_notice_uses_the_name_and_the_mailbox() {
        let notice = notice();
        for part in [
            NAME,
            MAILBOX,
            "macOS",
            "Mac model",
            "legitimate interests",
            "Anthropic",
            "outside the UK",
            "12 months",
            "correct or delete",
            "30 days",
            "ico.org.uk",
        ] {
            assert!(notice.contains(part), "{part}");
        }
        let page = include_str!("../../../docs/privacy.md");
        for part in [
            NAME,
            MAILBOX,
            "12 months",
            "30 days",
            "ico.org.uk",
            "Anthropic",
        ] {
            assert!(page.contains(part), "{part}");
        }
    }
}
