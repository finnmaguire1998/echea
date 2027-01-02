//! The card that says what is new after an update: its words, the version that was last
//! opened, and the card itself.

use std::{fs, io, path::Path};

use fq_gfx::{Primitive, Scene};
use fq_ui::{
    accesskit,
    button::Button,
    icon::Icon,
    look::{self, ICON_BUTTON_WIDTH},
    tree::{Event, EventCtx, Handled, LayoutCtx, PaintCtx, Size, Tree, Widget, WidgetId},
};

use crate::{actions::ActionId, label::Label};

/// The list of every change.
pub const EVERY_CHANGE: &str = "https://finnmaguire1998.github.io/echea/changelog/";
/// Holds the newest version that has been opened, as its first two numbers, such as "0.2".
const FILE: &str = "version.txt";
/// The first version, which nothing was new in.
const FIRST: Version = Version(0, 1);

/// What the card says. Write this again whenever the first or middle number of the version
/// goes up: a test fails until it is done. Each line is for people who make music, and is
/// short enough for one line of the card.
pub const NEWS: News = News {
    version: "0.2",
    lines: &[
        Line {
            words: "Shape a sound with an equaliser you draw",
            shows: ActionId::ShowSound,
        },
        Line {
            words: "Write a melody in steps",
            shows: ActionId::ShowNotes,
        },
        Line {
            words: "Give the whole song a swing",
            shows: ActionId::ShowNotes,
        },
    ],
};
// At most three, so that the card stays small.
const _: () = assert!(!NEWS.lines.is_empty() && NEWS.lines.len() <= 3);

/// A version's first two numbers. The last one only goes up when faults are fixed, so it
/// brings nothing new to say.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(u32, u32);

impl Version {
    /// From text such as "0.2" or "0.2.1".
    pub fn read(text: &str) -> Option<Self> {
        let mut numbers = text.trim().split('.').map(|number| number.parse().ok());
        let first = numbers.next()??;
        let second = numbers.next()??;
        numbers
            .all(|number: Option<u32>| number.is_some())
            .then_some(Self(first, second))
    }

    /// Whether the card has something to say about this version.
    pub fn has_news(self) -> bool {
        self > FIRST && Self::read(NEWS.version) == Some(self)
    }
}

/// One thing that is new.
pub struct Line {
    pub words: &'static str,
    /// What its button does, to show the thing.
    pub shows: ActionId,
}

/// What the card says.
pub struct News {
    /// The version that brought these.
    pub version: &'static str,
    pub lines: &'static [Line],
}

/// What was opened before.
#[derive(Debug, PartialEq, Eq)]
pub enum Seen {
    /// Nothing says.
    Nothing,
    Version(Version),
    /// The file is there, but does not hold a version.
    Damaged,
}

pub fn seen(folder: &Path) -> Seen {
    match fs::read_to_string(folder.join(FILE)) {
        Ok(text) => Version::read(&text).map_or(Seen::Damaged, Seen::Version),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Seen::Nothing,
        Err(_) => Seen::Damaged,
    }
}

/// If this fails, the card comes again the next time.
pub fn remember(folder: &Path, version: Version) {
    let file = folder.join(FILE);
    // A crash leaves the old version or the new one, and never half of one.
    let new = file.with_extension("txt.new");
    let Version(first, second) = version;
    let _ = fs::create_dir_all(folder)
        .and_then(|()| fs::write(&new, format!("{first}.{second}")))
        .and_then(|()| fs::rename(&new, &file));
}

const WIDTH: f32 = 360.0;
const PADDING: f32 = look::PADDING;
const GAP: f32 = 8.0;
const ROW: f32 = look::CONTROL_HEIGHT;
const SHOW_WIDTH: f32 = 80.0;
const ALL_WIDTH: f32 = 140.0;

/// The widgets of one line.
pub struct Row {
    pub words: WidgetId,
    pub button: WidgetId,
}

/// The widgets of the card.
pub struct Card {
    pub id: WidgetId,
    heading: WidgetId,
    pub close: WidgetId,
    pub lines: Vec<Row>,
    /// The link to the whole list.
    pub all: WidgetId,
}

impl Card {
    pub fn add(tree: &mut Tree, parent: WidgetId) -> Self {
        let id = tree.add(parent, NewsCard::default());
        let heading = format!("New in {}", NEWS.version);
        let heading = tree.add(id, Label::value(heading));
        let close = Button::new("Close").icon_only(Icon::Cancel).quiet();
        let close = tree.add(id, close);
        let lines = NEWS.lines.iter().map(|line| Row {
            words: tree.add(id, Label::heading(line.words)),
            button: tree.add(id, Button::new("Show me").width(SHOW_WIDTH)),
        });
        let lines = lines.collect();
        let all = tree.add(id, Button::new("See every change").width(ALL_WIDTH));
        Self {
            id,
            heading,
            close,
            lines,
            all,
        }
    }

    /// Whether this is the card or something on it.
    pub fn holds(&self, id: WidgetId) -> bool {
        let rows = self.lines.iter();
        let mut rows = rows.flat_map(|row| [row.words, row.button]);
        [self.id, self.heading, self.close, self.all].contains(&id) || rows.any(|row| row == id)
    }

    /// Shows the link to the whole list, or leaves it out.
    pub fn set_link(&self, tree: &mut Tree, shown: bool) -> bool {
        let card = tree.get_mut::<NewsCard>(self.id);
        let card = card.expect("this widget is the card of what is new");
        std::mem::replace(&mut card.link, shown) != shown
    }

    #[cfg(test)]
    pub fn is_words(&self, id: WidgetId) -> bool {
        id == self.heading || self.lines.iter().any(|row| row.words == id)
    }

    #[cfg(test)]
    pub fn heading_text<'a>(&self, tree: &'a Tree) -> &'a str {
        tree.get::<Label>(self.heading).unwrap().text()
    }

    #[cfg(test)]
    pub fn line_text<'a>(&self, tree: &'a Tree, line: usize) -> &'a str {
        tree.get::<Label>(self.lines[line].words).unwrap().text()
    }

    /// Whether no line is cut off.
    #[cfg(test)]
    pub fn words_fit(&self, tree: &Tree, text: &mut fq_gfx::TextSystem) -> bool {
        self.lines.iter().enumerate().all(|(line, row)| {
            let words = text.layout(self.line_text(tree, line), look::SMALL_TEXT, None);
            words.width() <= tree.rect(row.words).w
        })
    }
}

/// The box that the card's widgets are in. Its children are the heading, the cross, then the
/// words and button of each line, and last the link.
#[derive(Default)]
struct NewsCard {
    link: bool,
}

impl Widget for NewsCard {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let children = ctx.children();
        let [heading, close, ref lines @ .., all] = children[..] else {
            return Size::new(0.0, 0.0);
        };
        let width = WIDTH.min(max.w);
        let inside = (width - 2.0 * PADDING).max(0.0);
        let mut put = |id, x: f32, y: f32, room: f32| {
            let size = ctx.layout_child(id, Size::new(room.max(0.0), ROW));
            ctx.place_child(id, x, y + (ROW - size.h) / 2.0);
        };
        let mut y = PADDING;
        put(heading, PADDING, y, inside - ICON_BUTTON_WIDTH - GAP);
        put(
            close,
            width - PADDING - ICON_BUTTON_WIDTH,
            y,
            ICON_BUTTON_WIDTH,
        );
        for line in lines.as_chunks::<2>().0 {
            y += ROW + GAP;
            put(line[0], PADDING, y, inside - SHOW_WIDTH - GAP);
            put(line[1], width - PADDING - SHOW_WIDTH, y, SHOW_WIDTH);
        }
        if self.link {
            y += ROW + GAP;
            put(all, PADDING, y, ALL_WIDTH.min(inside));
        }
        Size::new(width, (y + ROW + PADDING).min(max.h))
    }

    fn event(&mut self, _: &mut EventCtx, event: &Event) -> Handled {
        // Nothing below the card gets what is meant for it.
        match event {
            Event::PointerDown { .. } | Event::SecondaryDown { .. } | Event::Scroll { .. } => {
                Handled::Yes
            }
            _ => Handled::No,
        }
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        scene.push(Primitive::Quad {
            rect: ctx.rect(),
            radius: look::RADIUS,
            fill: theme.panel(),
            border: 1.0,
            border_color: theme.field_edge(),
        });
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Group);
        node.set_label("What\u{2019}s new");
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn folder(name: &str) -> PathBuf {
        let name = format!("fq-version-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    #[test]
    fn only_the_first_two_numbers_count() {
        assert_eq!(Version::read("0.2.0"), Some(Version(0, 2)));
        assert_eq!(Version::read("0.2.7"), Version::read("0.2"));
        assert_eq!(Version::read("12.30.1\n"), Some(Version(12, 30)));
        for wrong in ["", "2", "a.b", "0.-1", "0.2.x.y z"] {
            assert_eq!(Version::read(wrong), None, "{wrong:?}");
        }
        assert!(Version(0, 10) > Version(0, 9) && Version(1, 0) > Version(0, 10));
    }

    #[test]
    fn the_version_last_opened_comes_back() {
        let folder = folder("saved");
        assert_eq!(seen(&folder), Seen::Nothing);
        remember(&folder, Version(0, 2));
        assert_eq!(seen(&folder), Seen::Version(Version(0, 2)));
        let files = fs::read_dir(&folder).unwrap();
        let names: Vec<_> = files.map(|file| file.unwrap().file_name()).collect();
        assert_eq!(names, [FILE], "nothing else is left behind");
        for damaged in [&b""[..], b"soon", b"\xFF\xFE"] {
            fs::write(folder.join(FILE), damaged).unwrap();
            assert_eq!(seen(&folder), Seen::Damaged);
        }
        fs::remove_dir_all(&folder).unwrap();
    }

    /// Fails when the version number has changed and its words have not been written.
    #[test]
    fn this_version_has_its_words() {
        let this = Version::read(env!("CARGO_PKG_VERSION")).unwrap();
        let words = Version::read(NEWS.version).unwrap();
        if this > FIRST {
            assert_eq!(words, this, "write what is new in {this:?} in whats_new.rs");
        }
        assert!(words > FIRST, "nothing was new in the first version");
    }
}
