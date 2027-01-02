//! The menu beside Export, the two boxes for typing bars, and "Export again".

use std::path::PathBuf;

use fq_compiler::Stretch;
use fq_format::SongId;
use fq_gfx::{Primitive, Scene, TextLayout};
use fq_ui::{
    accesskit,
    look::{self, Theme},
    text_field::TextField,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, Modifiers, PaintCtx, Services, Size,
        Tree, Widget, WidgetId,
    },
};

use super::*;
use crate::export_choice::{self, Choice, LAST_BAR, Last, Which, next_place};

pub const NOT_BARS: &str = "Type bars from 1 to 1,000, the first no later than the last.";
pub const NOTHING_IN_BARS: &str = "There is nothing to hear in those bars.";
const FOLDER_GONE: &str = "The folder of the last export is gone. Choose where to save this one.";

const FIELD: f32 = 48.0;
const HEIGHT: f32 = 40.0;
const SPACE: f32 = 8.0;

/// One export that is wanted or runs.
#[derive(Clone, Debug)]
pub struct Job {
    pub place: PathBuf,
    pub stretch: Option<Stretch>,
    /// Whether a file that is there is left alone, because nobody was asked about it.
    pub keep_existing: bool,
    /// The song that was open when it was asked for.
    song: SongId,
    choice: Choice,
    words: String,
    /// The file's name, for an "Export again", which asks nothing.
    pub again: Option<String>,
}

/// What the studio keeps about exporting, apart from the export itself.
#[derive(Default)]
pub struct Options {
    /// What the menu beside Export says. It lasts until the song is closed.
    pub choice: Choice,
    /// The boxes are open, and this was chosen before they were.
    before_boxes: Option<Choice>,
    /// What the save window was opened for.
    asked: Option<(Choice, String)>,
    pub running: Option<Job>,
    /// The open song's last export, and which song that was read for.
    last: Option<(SongId, Option<Last>)>,
}

/// What the menu beside Export has.
pub fn export_items(choice: Choice) -> Vec<MenuItem> {
    let which = |which| choice.which == which;
    let bars = MenuItem::new("From bar … to bar …").ticked(which(Which::Bars));
    let bars = match choice.bars {
        Some((first, last)) if which(Which::Bars) => bars.shortcut(format!("{first} to {last}")),
        _ => bars,
    };
    let fade = MenuItem::new("Let the last sounds fade")
        .ticked(choice.fades())
        .line_above();
    let fade = if which(Which::Whole) {
        fade.disabled()
    } else {
        fade
    };
    vec![
        MenuItem::new("Whole song").ticked(which(Which::Whole)),
        MenuItem::new("The loop").ticked(which(Which::Loop)),
        bars,
        fade,
    ]
}

/// The same choices at the end of the song's menu, for while the small menu does not fit.
pub fn song_menu_items(choice: Choice) -> impl Iterator<Item = MenuItem> {
    let names = [
        "Export the whole song",
        "Export only the loop",
        "Export from bar … to bar …",
        "Let the last sounds fade",
    ];
    export_items(choice)
        .into_iter()
        .zip(names)
        .enumerate()
        .map(|(i, (item, name))| {
            let named = MenuItem::new(name).ticked(item.is_ticked());
            let named = if item.is_disabled() {
                named.disabled()
            } else {
                named
            };
            if i == 0 { named.line_above() } else { named }
        })
}

/// The two boxes, "From bar" and "to bar". Sends [`Action::Pressed`] on Escape.
#[derive(Default)]
pub struct BarsBox {
    words: Option<[TextLayout; 2]>,
    /// Where each of the words and fields starts, from the left.
    places: [f32; 2],
}

impl BarsBox {
    /// Adds the box and its two fields.
    pub fn add(tree: &mut Tree, parent: WidgetId) -> (WidgetId, [WidgetId; 2]) {
        let id = tree.add(parent, Self::default());
        let fields = ["From bar", "To bar"]
            .map(|label| tree.add(id, TextField::new(label, "").bare().snug()));
        (id, fields)
    }
}

impl Widget for BarsBox {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let words = self.words.get_or_insert_with(|| {
            ["From bar", "to bar"].map(|word| ctx.text.layout(word, look::TEXT, None))
        });
        let widths = words.each_ref().map(TextLayout::width);
        let mut x = look::PADDING;
        for (i, field) in ctx.children().into_iter().enumerate().take(2) {
            self.places[i] = x;
            x += widths[i] + SPACE;
            let size = ctx.layout_child(field, Size::new(FIELD, look::CONTROL_HEIGHT));
            ctx.place_child(field, x, (HEIGHT - size.h) / 2.0);
            x += FIELD + look::PADDING;
        }
        Size::new(x.min(max.w), HEIGHT.min(max.h))
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match event {
            Event::KeyDown {
                key: Key::Escape, ..
            } => ctx.emit(Action::Pressed),
            // Nothing behind the box hears of a click on it.
            Event::PointerDown { .. } | Event::SecondaryDown { .. } => {}
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme: Theme = ctx.theme();
        let rect = ctx.rect();
        scene.push(Primitive::Quad {
            rect,
            radius: look::RADIUS,
            fill: theme.control(),
            border: 1.0,
            border_color: theme.field_edge(),
        });
        for (words, x) in self.words.iter().flatten().zip(self.places) {
            scene.push(Primitive::Text {
                layout: words.clone(),
                origin: [rect.x + x, rect.y + (rect.h - words.height()) / 2.0],
                color: theme.text(),
            });
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Group);
        node.set_label("Bars to export");
    }
}

impl<O: Output> Studio<O> {
    /// Chooses which part Export writes. Bars are then typed in their boxes.
    pub(super) fn choose_export(&mut self, which: Which, text: &mut TextSystem) {
        self.close_bars_box(true);
        match which {
            Which::Bars => self.open_bars_box(text),
            which => self.export_options.choice.which = which,
        }
    }

    fn open_bars_box(&mut self, text: &mut TextSystem) {
        self.finish_renaming(true);
        self.finish_typing_length(true);
        let before = self.export_options.choice;
        let (first, last) = before.bars_or_song(self.history.song());
        self.export_options.before_boxes = Some(before);
        self.export_options.choice.which = Which::Bars;
        self.export_options.choice.bars = Some((first, last));
        self.shell().set_bars_open(true);
        let mut services = Services {
            text,
            clipboard: &mut *self.clipboard,
        };
        for (field, bar) in self.ids.bars_fields.into_iter().zip([first, last]) {
            self.tree
                .change::<TextField>(field, &mut services, |field, ctx| {
                    field.set_text(&bar.to_string(), ctx);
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
        }
        self.tracks.to_focus = Some(self.ids.bars_fields[0]);
    }

    /// Closes the boxes, if they are open. With `keep`, takes what was typed, and says so
    /// if that makes no sense. Otherwise goes back to what was chosen before.
    pub(super) fn close_bars_box(&mut self, keep: bool) -> bool {
        let Some(before) = self.export_options.before_boxes.take() else {
            return false;
        };
        self.shell().set_bars_open(false);
        if !keep {
            self.export_options.choice = before;
            return true;
        }
        let [first, last] = self.ids.bars_fields.map(|field| {
            let field = self.tree.get::<TextField>(field);
            let typed = field.expect("this widget is a field").text().trim();
            typed.parse::<i64>().ok()
        });
        match (first, last) {
            (Some(first), Some(last)) if 1 <= first && first <= last && last <= LAST_BAR => {
                self.export_options.choice.bars = Some((first, last));
            }
            _ => self.note_message = Some(NOT_BARS.into()),
        }
        true
    }

    /// Acts on Return or Escape in the boxes. Returns whether this was one of them.
    pub(super) fn answer_bars_box(
        &mut self,
        id: WidgetId,
        action: &Action,
        text: &mut TextSystem,
    ) -> bool {
        let keep = match action {
            Action::Submitted if self.ids.bars_fields.contains(&id) => true,
            Action::Pressed if id == self.ids.bars_box => false,
            _ => return false,
        };
        self.close_bars_box(keep);
        // So that Space plays.
        let mut services = Services {
            text,
            clipboard: &mut *self.clipboard,
        };
        self.tree.clear_focus(&mut services);
        true
    }

    /// Keeps what was typed once the keyboard has left the boxes.
    pub(super) fn follow_bars_box(&mut self) {
        let [first, last] = self.ids.bars_fields;
        // Until the next layout, the first may still be waiting for it.
        let waits = self.tracks.to_focus == Some(first);
        let within = self
            .tree
            .focused()
            .is_some_and(|id| id == first || id == last);
        if !waits && !within {
            self.close_bars_box(true);
        }
    }

    /// A click anywhere else keeps what was typed.
    pub(super) fn leave_bars_box(&mut self, event: &Event) {
        if let Event::PointerDown { point, .. } | Event::SecondaryDown { point, .. } = *event
            && self.export_options.before_boxes.is_some()
        {
            let area = self.tree.rect(self.ids.bars_box);
            if !area.contains(point) {
                self.close_bars_box(true);
            }
        }
    }

    fn job(&self, place: PathBuf, choice: Choice, words: String) -> Job {
        Job {
            place,
            stretch: choice.stretch(self.history.song()),
            keep_existing: false,
            song: self.files.song_id(),
            choice,
            words,
            again: None,
        }
    }

    /// Opens the save window for what the menu says.
    pub(super) fn ask_where_to_export(&mut self) {
        let choice = self.export_options.choice;
        let words = choice.words(self.history.song());
        let name = self.files.name();
        let name = match words.as_str() {
            "" => name,
            words => format!("{name} {words}"),
        };
        self.export_options.asked = Some((choice, words));
        self.files.ask_where_to_export(&name, None);
    }

    /// The export to start at the place that was chosen in the save window.
    pub(super) fn chosen_job(&mut self, place: PathBuf) -> Job {
        let asked = self.export_options.asked.take();
        let (choice, words) = asked.unwrap_or_default();
        self.job(place, choice, words)
    }

    /// The open song's last export that worked, if it had one.
    pub(super) fn last_export(&mut self) -> Option<&Last> {
        let song = self.files.song_id();
        if !matches!(self.export_options.last, Some((id, _)) if id == song) {
            let last = export_choice::load(self.folder.as_deref(), song);
            self.export_options.last = Some((song, last));
        }
        self.export_options.last.as_ref()?.1.as_ref()
    }

    /// Remembers the export that has just worked.
    pub(super) fn remember_export(&mut self) {
        let Some(job) = self.export_options.running.take() else {
            return;
        };
        let last = Last {
            choice: job.choice,
            words: job.words,
            place: job.place,
        };
        export_choice::save(self.folder.as_deref(), job.song, &last);
        self.export_options.last = Some((job.song, Some(last)));
    }

    /// Repeats the last export, with the next number on its name.
    pub(super) fn export_again(&mut self) {
        if self.is_exporting() || self.files.is_asking() {
            return;
        }
        let Some(last) = self.last_export().cloned() else {
            return;
        };
        let choice = last.choice;
        let words = choice.words(self.history.song());
        let place = next_place(&last, &words);
        if !place.parent().is_some_and(std::path::Path::is_dir) {
            let name = place.file_stem().unwrap_or_default().to_string_lossy();
            let name = name.into_owned();
            self.export_options.asked = Some((choice, words));
            self.files.ask_where_to_export(&name, Some(FOLDER_GONE));
            return;
        }
        let name = place.file_name().unwrap_or_default().to_string_lossy();
        let mut job = self.job(place.clone(), choice, words);
        job.again = Some(name.into_owned());
        job.keep_existing = true;
        self.export(job);
    }
}
