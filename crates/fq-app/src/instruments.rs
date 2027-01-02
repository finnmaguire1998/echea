//! The panel at the left of the window. It shows one of two things, chosen on the rail,
//! and one search box searches both: every sound that comes with the app, and the user's
//! own files.
//!
//! It never changes the song. It shows what the studio tells it to, and turns what people
//! do into [`Request`]s.

use std::sync::Arc;

use fq_devices::{
    drum_kit,
    presets::{Category, KITS, PRESETS, PresetId},
};
use fq_gfx::{Color, Primitive, Rect, Scene, TextLayout, TextSystem};
use fq_model::{Track, TrackInfo};
use fq_ui::{
    accesskit,
    button::Button,
    help::Help,
    icon::Icon,
    look,
    look::Theme,
    menu::MenuButton,
    scroll::{STRIP, ScrollArea},
    slider::Slider,
    text_field::TextField,
    tree::{
        Action, Event, EventCtx, Handled, Key, LayoutCtx, Modifiers, PaintCtx, PointerShape,
        Pointing, Services, Size, Tree, Widget, WidgetId,
    },
};

use crate::{
    file_browser::{self, Asked as FileAsked, FileList},
    file_strip::{self, Heard, Strip},
    kept_file::{self, Kept},
    kept_list::{KeptList, NameBox},
    marks::{self, Marked, Marks},
    song_area::draw_text,
    track_list::shorten,
};

/// How wide the panel is at first, with the line at its right edge.
pub const WIDTH: f32 = 240.0;
/// Its edge can be dragged between these.
pub const LEAST_WIDTH: f32 = 190.0;
pub const MOST_WIDTH: f32 = 400.0;
/// Dragging the edge to where the panel would be thinner than this puts it away.
pub const CLOSE_BELOW: f32 = 130.0;
/// The panel leaves this much of the window beside it.
pub const LEAST_BESIDE: f32 = 640.0;
/// How far the edge is dragged by one press of an arrow key.
const KEY_STEP: f32 = 10.0;
/// How wide the edge is to the pointer. The list stops short of it.
const EDGE: f32 = 5.0;
/// In a narrower window, the panel and its rail are hidden.
pub const LEAST_WINDOW: f32 = 960.0;
/// A sound, and a row of the folders.
pub(crate) const ROW: f32 = 28.0;
/// The name of a group, with the room above it.
const GROUP: f32 = 32.0;
/// Under the name of a group.
const UNDER_GROUP: f32 = 6.0;
/// Between the sides of the panel and its words.
pub(crate) const INSET: f32 = 16.0;
/// Between the sides of the panel and a row's colour.
pub(crate) const ROW_INSET: f32 = 6.0;
/// From the side of the panel to the middle of a group's arrow, and to its name and those
/// of its sounds.
const ARROW_AT: f32 = 19.0;
const NAME_AT: f32 = 32.0;
/// The least room between a sound's name and its two words.
const WORDS_GAP: f32 = 10.0;
/// The mark in the track's colour beside its sound.
const MARK: [f32; 2] = [2.0, 14.0];
/// The mark beside the track's name, and the space after it.
const TITLE_MARK: [f32; 2] = [3.0, 12.0];
const TITLE_GAP: f32 = 6.0;
/// With less room than this for the track's name, it is left out.
const LEAST_TRACK_NAME: f32 = 40.0;
/// Between the title and the track's mark, at least.
const AFTER_TITLE: f32 = 10.0;
/// Between the sides of the panel and the search box.
const BOX_INSET: f32 = 12.0;
/// The height of the row with the title.
const TITLE: f32 = 44.0;
/// Back and forward, beside the button that puts the panel away.
const TRAIL_BUTTON: f32 = 24.0;
/// Between the title's button and the side of the panel.
const CLOSE_INSET: f32 = 8.0;
const SEARCH_HEIGHT: f32 = 30.0;
/// Below the list, for what is being looked through.
const NOTE_GAP: f32 = 6.0;
/// Between the search box and the list.
const UNDER_BOX: f32 = 2.0;
/// ＋, ▸ and ‖ are clicked anywhere in a square of this size.
pub(crate) const BUTTON: f32 = 24.0;
/// What lights behind the one under the pointer.
const BUTTON_FILL: f32 = 22.0;
/// The space to the right of the buttons.
const RIGHT: f32 = 8.0;
/// The pointer moves this far before a press is a drag.
const DRAG_AFTER: f32 = 4.0;
const LINE: f32 = 1.0;
/// The groups in the order that the list has them.
pub(crate) const GROUPS: [Category; 13] = [
    Category::Drums,
    Category::Bass,
    Category::Keys,
    Category::Organ,
    Category::Guitar,
    Category::Lead,
    Category::Pad,
    Category::Strings,
    Category::Brass,
    Category::Woodwind,
    Category::Pluck,
    Category::Bells,
    Category::Effects,
];

/// One row of the list. Files and effects will join the same list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Item {
    /// The type of instrument.
    pub kind: &'static str,
    pub id: PresetId,
    pub name: &'static str,
    pub category: Category,
    /// Two words that say what it is like.
    pub about: &'static str,
    /// More words to find it by.
    pub also: &'static str,
}

/// Every drum kit is also found by these.
const KIT_WORDS: &str = "kit beat kick snare clap hat tom";

/// Every sound, in the order to show them, with these from packs above the app's own in
/// their group.
pub fn items(recorded: &[Item]) -> Vec<Item> {
    let item = |kind, preset: &'static fq_devices::presets::Preset| Item {
        kind,
        id: preset.id,
        name: preset.name,
        category: preset.category,
        about: preset.about,
        also: preset.also,
    };
    let kits = KITS.iter().map(|kit| item(drum_kit::ID, kit));
    let synth = PRESETS.iter().map(|preset| item(Track::SYNTH, preset));
    let mut items: Vec<_> = kits.chain(recorded.iter().copied()).chain(synth).collect();
    let group = |item: &Item| GROUPS.iter().position(|group| *group == item.category);
    // This keeps the order within a group.
    items.sort_by_key(group);
    items
}

/// Small letters without accents.
pub(crate) fn plain(text: &str) -> String {
    let marks = |c: &char| !matches!(c, '\u{300}'..='\u{36f}');
    let letters = text.chars().filter(marks).flat_map(char::to_lowercase);
    letters
        .map(|c| match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
            'ç' => 'c',
            'è' | 'é' | 'ê' | 'ë' => 'e',
            'ì' | 'í' | 'î' | 'ï' => 'i',
            'ñ' => 'n',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => 'o',
            'ù' | 'ú' | 'û' | 'ü' => 'u',
            'ý' | 'ÿ' => 'y',
            c => c,
        })
        .collect()
}

/// The sounds with every typed word at the start of a word of their name, their group,
/// their two words or their extra words.
pub fn search(typed: &str, recorded: &[Item]) -> Vec<Item> {
    search_marked(typed, recorded, &marks::Library::default())
}

/// The same, where the user's star, lists and tags also count as words.
fn search_marked(typed: &str, recorded: &[Item], marked: &marks::Library) -> Vec<Item> {
    let typed = plain(typed);
    let found = |item: &Item| {
        let kit = match item.category {
            Category::Drums => KIT_WORDS,
            _ => "",
        };
        let group = item.category.name();
        let own = marked.get(&Marked::sound(item.kind, item.id));
        let own = own.map(Marks::words).unwrap_or_default();
        let words = [item.name, group, item.about, item.also, kit, &own].join(" ");
        let words = plain(&words);
        let has = |start: &str| words.split_whitespace().any(|word| word.starts_with(start));
        typed.split_whitespace().all(has)
    };
    items(recorded).into_iter().filter(found).collect()
}

/// The tabs, in their order.
pub const INSTRUMENTS_TAB: usize = 0;
const SHIFT: Modifiers = Modifiers {
    shift: true,
    command: false,
    word: false,
    control: false,
};
pub const FILES_TAB: usize = 1;

/// What someone asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Request {
    /// A click, or Up and Down.
    Use(Item),
    /// ＋.
    Add(Item),
    /// ▸ or ‖.
    Again(Item),
    /// A sound is being dragged, and is at this point of the window.
    Dragged(Item, [f32; 2]),
    /// The drag ended. `false` if it was given up.
    Dropped(bool),
    /// The row that opens the window of packs.
    More,
    /// A group was folded or opened.
    Folded,
    /// The button that shows what the other tab found.
    OtherTab,
    /// Something was typed in the search box.
    Searched,
    /// Escape in the search box.
    ClearSearch,
    /// Something was asked of the Files tab. [`Instruments::take_asked`] says what.
    Files,
    /// "Keep this search".
    Keep,
    /// Go back to the folders and search before, or forward again.
    Back,
    Forward,
    /// Something was asked of the kept searches, their field or their menu.
    Kept,
    /// Return or Tab in the field for tags.
    SaveTags,
    /// Escape there.
    LeaveTags,
}

/// The widgets of the panel.
pub struct Instruments {
    panel: WidgetId,
    close: WidgetId,
    edge: WidgetId,
    /// Back and forward, through what the panel showed before.
    trail: [WidgetId; 2],
    search_box: WidgetId,
    field: WidgetId,
    /// The field for tags, and what holds it.
    tags: [WidgetId; 2],
    /// "Keep this search".
    keep: WidgetId,
    kept: WidgetId,
    /// The field for a kept search's new name, and what holds it.
    kept_name: [WidgetId; 2],
    kept_menu: WidgetId,
    list: WidgetId,
    sounds: WidgetId,
    /// Such as "3 in Files", when this tab found nothing and the other did.
    other: WidgetId,
    /// The tab and the number that `other` was last made for.
    other_for: Option<(usize, usize)>,
    files_scroll: WidgetId,
    files: WidgetId,
    /// About the chosen file.
    pub(crate) strip: Strip,
    add_folder: WidgetId,
    menu: WidgetId,
}

impl Instruments {
    /// Adds every widget below `parent`, in the order that Tab follows.
    pub fn new(tree: &mut Tree, parent: WidgetId) -> Self {
        let panel = tree.add(parent, Panel::default());
        // The panel places these by their order.
        let close = Button::new("Close").icon_only(Icon::Back);
        let close = tree.add(panel, close.named("Hide the instruments"));
        let trail = [
            ("‹", "Back", "Go back to the folders and search before"),
            ("›", "Forward", "Go forward again"),
        ];
        let trail = trail.map(|(mark, name, about)| {
            let button = Button::new(mark).quiet().width(TRAIL_BUTTON);
            tree.add(panel, button.named(name).about(about).disabled())
        });
        let search_box = tree.add(panel, SearchBox);
        let field = TextField::new("Search", "Search").bare().icon(Icon::Find);
        let field = field.height(SEARCH_HEIGHT);
        let field = tree.add(search_box, field);
        let tags_box = tree.add(panel, SearchBox);
        let tags = tree.add(tags_box, TextField::new("Tags", ""));
        let keep = tree.add(panel, Button::new("Keep this search").quiet());
        let kept_scroll = tree.add(panel, ScrollArea::new("Kept searches"));
        let kept = tree.add(kept_scroll, KeptList::default());
        let name_box = tree.add(kept, NameBox);
        let name = TextField::new("Name of the search", "").bare();
        let name = tree.add(name_box, name);
        let kept_menu = tree.add(kept, MenuButton::at_pointer("Kept search"));
        let sounds = tree.add(panel, ScrollArea::new("Sounds"));
        let list = tree.add(sounds, SoundList::new(search("", &[])));
        let files_scroll = tree.add(panel, ScrollArea::new("Your files"));
        let [files, add_folder, menu] = file_browser::add(tree, files_scroll);
        let strip = Strip::new(tree, panel);
        let other = tree.add(panel, Button::new(""));
        let edge = tree.add(panel, PanelEdge::default());
        Self {
            panel,
            close,
            edge,
            trail,
            search_box,
            field,
            tags: [tags_box, tags],
            keep,
            kept,
            kept_name: [name_box, name],
            kept_menu,
            list,
            sounds,
            other,
            other_for: None,
            files_scroll,
            files,
            strip,
            add_folder,
            menu,
        }
    }

    /// Lights the buttons that have somewhere to go. Both stay away until one of them
    /// has. Returns whether to lay out again.
    pub fn set_trail(&self, tree: &mut Tree, can: [bool; 2]) -> bool {
        let mut changed = false;
        for (id, can) in self.trail.into_iter().zip(can) {
            let button = tree.get_mut::<Button>(id);
            changed |= button.expect("this widget is a button").set_disabled(!can);
        }
        let panel = tree.get_mut::<Panel>(self.panel);
        let panel = panel.expect("this widget is the panel");
        let shows = can != [false; 2];
        if panel.trail != shows {
            panel.trail = shows;
            panel.shaped = None;
            changed = true;
        }
        changed
    }

    #[cfg(test)]
    pub fn trail(&self) -> [WidgetId; 2] {
        self.trail
    }

    pub fn files(&self) -> WidgetId {
        self.files
    }

    pub fn volume(&self) -> WidgetId {
        self.strip.volume()
    }

    pub fn set_volume(&self, tree: &mut Tree, db: f32) {
        let slider = tree.get_mut::<Slider>(self.volume());
        slider
            .expect("this widget is the volume")
            .set_value(db.into());
    }

    pub fn volume_value(&self, tree: &Tree) -> f32 {
        let slider = tree.get::<Slider>(self.volume());
        slider.expect("this widget is the volume").value() as f32
    }

    /// What is said about the chosen file, or `None` if no file is chosen. Returns whether
    /// that changed.
    pub fn say_heard(&mut self, tree: &mut Tree, heard: Option<Heard>) -> bool {
        if !self.strip.say(tree, heard) {
            return false;
        }
        let shows = self.strip.heard(tree).is_some();
        let panel = tree.get_mut::<Panel>(self.panel);
        panel.expect("this widget is the panel").heard = shows;
        true
    }

    #[cfg(test)]
    pub fn heard_words(&self, tree: &Tree) -> Heard {
        self.strip.heard(tree).cloned().unwrap_or_default()
    }

    /// Marks the sound that new tracks start with, if one was chosen.
    pub fn show_new_sound(&mut self, tree: &mut Tree, sound: Option<PresetId>) {
        let list = tree.get_mut::<SoundList>(self.list);
        list.expect("this widget is the list").new_sound = sound;
    }

    /// Where the menu of a sound that was asked for by key goes, from the top left of
    /// the list.
    pub fn pointed_at(&self, tree: &Tree) -> [f32; 2] {
        let list = tree.get::<SoundList>(self.list);
        [
            NAME_AT,
            list.expect("this widget is the list").pointed_below,
        ]
    }

    /// The name of the sound whose row is marked as the one for new tracks.
    #[cfg(test)]
    pub fn marked_new<'a>(&self, tree: &'a Tree) -> Option<&'a str> {
        let list = tree.get::<SoundList>(self.list);
        let list = list.expect("this widget is the list");
        let marked = list
            .shown
            .iter()
            .find(|item| Some(item.id) == list.new_sound);
        marked.map(|item| item.name)
    }

    #[cfg(test)]
    pub fn keep_button(&self) -> WidgetId {
        self.keep
    }

    #[cfg(test)]
    pub fn offers_keep(&self, tree: &Tree) -> bool {
        let panel = tree.get::<Panel>(self.panel);
        panel.expect("this widget is the panel").keep
    }

    #[cfg(test)]
    pub fn panel(&self) -> WidgetId {
        self.panel
    }

    pub fn files_scroll(&self) -> WidgetId {
        self.files_scroll
    }

    pub fn sound_list(&self) -> WidgetId {
        self.list
    }

    pub fn menu(&self) -> WidgetId {
        self.menu
    }

    /// The open tab.
    pub fn tab(&self, tree: &Tree) -> usize {
        let panel = tree.get::<Panel>(self.panel);
        panel.expect("this widget is the panel").tab
    }

    /// Shows what a tab has. The search box keeps its words.
    pub fn show_tab(&mut self, tree: &mut Tree, tab: usize) {
        let panel = tree
            .get_mut::<Panel>(self.panel)
            .expect("this widget is the panel");
        panel.tab = tab;
        panel.shaped = None;
    }

    /// How many each tab found, while something is searched for.
    pub fn counts(&self, tree: &Tree) -> [Option<usize>; 2] {
        let panel = tree.get::<Panel>(self.panel);
        panel.expect("this widget is the panel").counts
    }

    /// How many the Files tab found.
    pub fn count_files(&mut self, tree: &mut Tree, count: Option<usize>) {
        self.count(tree, |counts| counts[FILES_TAB] = count);
    }

    fn count(&self, tree: &mut Tree, change: impl FnOnce(&mut [Option<usize>; 2])) {
        let panel = tree
            .get_mut::<Panel>(self.panel)
            .expect("this widget is the panel");
        change(&mut panel.counts);
    }

    /// What is said below the list of files.
    pub fn say_files(&mut self, tree: &mut Tree, note: &str) {
        let panel = tree
            .get_mut::<Panel>(self.panel)
            .expect("this widget is the panel");
        if panel.note != note {
            panel.note = note.into();
            panel.shaped = None;
        }
    }

    /// What is said below the list of instruments.
    pub fn say_sounds(&mut self, tree: &mut Tree, note: &str) {
        let panel = tree
            .get_mut::<Panel>(self.panel)
            .expect("this widget is the panel");
        if panel.sounds_note != note {
            panel.sounds_note = note.into();
            panel.shaped = None;
        }
    }

    #[cfg(test)]
    pub fn sounds_words_now<'a>(&self, tree: &'a Tree) -> &'a str {
        let panel = tree.get::<Panel>(self.panel);
        &panel.expect("this widget is the panel").sounds_note
    }

    /// What Return does with the chosen file, and the words below the list, as they are
    /// now.
    #[cfg(test)]
    pub fn files_words_now(&self, tree: &Tree) -> [String; 2] {
        let panel = tree
            .get::<Panel>(self.panel)
            .expect("this widget is the panel");
        let heard = self.strip.heard(tree);
        let returns = heard.map_or_else(String::new, |heard| heard.returns.clone());
        [returns, panel.note.clone()]
    }

    /// What was asked of the Files tab since this was last called.
    pub fn take_asked(&mut self, tree: &mut Tree) -> Vec<FileAsked> {
        let list = tree.get_mut::<FileList>(self.files);
        list.expect("this widget is the files").take_asked()
    }

    /// The widget that holds all the others.
    pub fn id(&self) -> WidgetId {
        self.panel
    }

    /// The button at the top that closes the panel.
    pub fn close(&self) -> WidgetId {
        self.close
    }

    /// The panel's right edge, which changes its width.
    pub fn edge(&self) -> WidgetId {
        self.edge
    }

    /// Where typing searches.
    pub fn field(&self) -> WidgetId {
        self.field
    }

    /// The rows of kept searches.
    pub fn kept_list(&self) -> WidgetId {
        self.kept
    }

    pub fn kept_menu(&self) -> WidgetId {
        self.kept_menu
    }

    /// The field for a kept search's new name.
    pub fn kept_name(&self) -> WidgetId {
        self.kept_name[1]
    }

    /// Shows these kept searches.
    pub fn show_kept(&self, tree: &mut Tree, searches: &[Kept]) {
        let tab = self.tab(tree);
        let list = tree.get_mut::<KeptList>(self.kept);
        list.expect("this widget is the kept searches")
            .show(searches, tab);
    }

    /// Replaces the words in the search box, and shows what matches them.
    pub fn set_words(&mut self, tree: &mut Tree, words: &str, services: &mut Services) {
        tree.change::<TextField>(self.field, services, |field, ctx| {
            field.set_text(words, ctx);
        });
        self.filter(tree);
    }

    /// Shows which sound the chosen track has, and whether there is room for another
    /// track.
    pub fn show(
        &mut self,
        tree: &mut Tree,
        lit: Option<PresetId>,
        full: bool,
        track: Option<&TrackInfo>,
    ) {
        let list = tree.get_mut::<SoundList>(self.list);
        let list = list.expect("this widget is the list");
        list.lit = lit;
        list.full = full;
        list.mark = track.map_or(0, |track| track.color);
        let track = track.map(|track| (track.name.clone(), track.color));
        let panel = tree.get::<Panel>(self.panel);
        if panel.expect("this widget is the panel").track == track {
            return;
        }
        let panel = tree.get_mut::<Panel>(self.panel);
        let panel = panel.expect("this widget is the panel");
        (panel.track, panel.shaped) = (track, None);
    }

    /// The sound that was right-clicked since this was last called.
    pub fn take_pointed(&mut self, tree: &mut Tree) -> Option<Item> {
        let list = tree.get_mut::<SoundList>(self.list);
        list.expect("this widget is the list").pointed.take()
    }

    /// Shows which sound is being tried on the chosen track, if any.
    pub fn show_trying(&mut self, tree: &mut Tree, trying: Option<PresetId>) {
        let list = tree.get::<SoundList>(self.list);
        if list.expect("this widget is the list").trying != trying {
            let list = tree.get_mut::<SoundList>(self.list);
            list.expect("this widget is the list").trying = trying;
        }
    }

    /// The name of the sound whose row says that it is being tried.
    #[cfg(test)]
    pub fn trying<'a>(&self, tree: &'a Tree) -> Option<&'a str> {
        let list = tree.get::<SoundList>(self.list);
        let list = list.expect("this widget is the list");
        let item = list.shown.iter().find(|item| Some(item.id) == list.trying);
        item.map(|item| item.name)
    }

    /// Shows the sound whose phrase is heard or paused, and whether it is heard. Returns
    /// whether that changed.
    pub fn show_phrase(&mut self, tree: &mut Tree, phrase: Option<(PresetId, bool)>) -> bool {
        let list = tree.get::<SoundList>(self.list);
        if list.expect("this widget is the list").phrase == phrase {
            return false;
        }
        let list = tree.get_mut::<SoundList>(self.list);
        list.expect("this widget is the list").phrase = phrase;
        true
    }

    /// Which groups are folded, with a bit for each.
    pub fn folded(&self, tree: &Tree) -> u16 {
        let list = tree.get::<SoundList>(self.list);
        list.expect("this widget is the list").folded
    }

    pub fn set_folded(&mut self, tree: &mut Tree, folded: u16) {
        let list = tree.get_mut::<SoundList>(self.list);
        list.expect("this widget is the list").folded = folded;
    }

    /// Whether the words in the box are not kept yet for this tab, and how many searches
    /// are kept. Returns whether that changed.
    fn settle_kept(&mut self, tree: &mut Tree) -> bool {
        let tab = self.tab(tree);
        let typed = kept_file::field(&self.typed(tree));
        let list = tree.get::<KeptList>(self.kept);
        let list = list.expect("this widget is the kept searches");
        let (searches, shown_tab) = (list.searches(), list.tab());
        let count = searches.len();
        let has = |words: &String| {
            let mut searches = searches.iter();
            searches.any(|kept| kept.tab == tab && kept.words == *words)
        };
        let keep = typed.is_some_and(|words| !has(&words));
        // The tab's name shows on the rows that lead to the other one.
        if shown_tab != tab {
            let searches = searches.to_vec();
            self.show_kept(tree, &searches);
        }
        let panel = tree.get::<Panel>(self.panel);
        let panel = panel.expect("this widget is the panel");
        if (panel.keep, panel.kept) == (keep, count) {
            return false;
        }
        let panel = tree.get_mut::<Panel>(self.panel);
        let panel = panel.expect("this widget is the panel");
        (panel.keep, panel.kept) = (keep, count);
        true
    }

    /// Keeps the name of a group at the top of the list, and the button to the other tab
    /// up to date. Returns whether to lay out again.
    pub fn settle(&mut self, tree: &mut Tree) -> bool {
        let kept = self.settle_kept(tree);
        let area = tree.get::<ScrollArea>(self.sounds);
        let view_top = area.expect("this widget scrolls").scroll() - look::RING_REACH;
        let list = tree.get::<SoundList>(self.list);
        let mut moved = list.expect("this widget is the list").view_top != view_top;
        if moved {
            let list = tree.get_mut::<SoundList>(self.list);
            list.expect("this widget is the list").view_top = view_top;
        }
        moved |= kept;
        let panel = tree.get::<Panel>(self.panel);
        let panel = panel.expect("this widget is the panel");
        let (tab, counts) = (panel.tab, panel.counts);
        let other = 1 - tab;
        let found = counts[other].filter(|count| *count > 0);
        let wanted = found.filter(|_| counts[tab] == Some(0));
        let wanted = wanted.map(|count| (other, count));
        if wanted == self.other_for {
            return moved;
        }
        self.other_for = wanted;
        if let Some((other, count)) = wanted {
            let words = format!("{} in {}", short_count(count), TAB_NAMES[other]);
            let button = tree.get_mut::<Button>(self.other);
            *button.expect("this widget is a button") = Button::new(words);
        }
        let panel = tree.get_mut::<Panel>(self.panel);
        panel.expect("this widget is the panel").other = wanted.is_some();
        true
    }

    /// What an action asks for, if the widget is one of these.
    pub fn asked(&self, tree: &Tree, id: WidgetId, action: &Action) -> Option<Request> {
        if id == self.field {
            return (*action == Action::TextChanged).then_some(Request::Searched);
        }
        if id == self.tags[0] {
            return (*action == Action::Pressed).then_some(Request::LeaveTags);
        }
        if id == self.tags[1] {
            return (*action == Action::Submitted).then_some(Request::SaveTags);
        }
        if id == self.search_box {
            return (*action == Action::Pressed).then_some(Request::ClearSearch);
        }
        let of_files = [
            self.files,
            self.strip.id(),
            self.strip.volume(),
            self.strip.menu(),
            self.add_folder,
            self.menu,
        ];
        if of_files.contains(&id) {
            return Some(Request::Files);
        }
        if let Some(which) = self.trail.iter().position(|button| *button == id) {
            let request = [Request::Back, Request::Forward][which];
            return (*action == Action::Pressed).then_some(request);
        }
        if id == self.keep {
            return (*action == Action::Pressed).then_some(Request::Keep);
        }
        if [
            self.kept,
            self.kept_menu,
            self.kept_name[0],
            self.kept_name[1],
        ]
        .contains(&id)
        {
            return Some(Request::Kept);
        }
        if id == self.other {
            return (*action == Action::Pressed).then_some(Request::OtherTab);
        }
        if id != self.list {
            return None;
        }
        let list = tree.get::<SoundList>(id).expect("this widget is the list");
        let item = |place: usize| list.shown.get(place).copied();
        match *action {
            Action::Selected(place) => item(place).map(Request::Use),
            Action::Chosen(place) => item(place).map(Request::Add),
            Action::Submitted => list.again.map(Request::Again),
            Action::Pressed => Some(Request::Folded),
            Action::Closed => Some(Request::More),
            Action::PointMoved(place, [x, y]) => {
                let area = tree.rect(id);
                item(place).map(|item| Request::Dragged(item, [area.x + x, area.y + y]))
            }
            Action::Dropped(keep) => Some(Request::Dropped(keep)),
            _ => None,
        }
    }

    /// Shows what matches the typed words.
    pub fn filter(&mut self, tree: &mut Tree) {
        let field = tree.get::<TextField>(self.field);
        let typed = field.expect("this widget is a field").text().to_owned();
        let list = tree.get_mut::<SoundList>(self.list);
        let list = list.expect("this widget is the list");
        list.shown = search_marked(&typed, &list.recorded, &list.marks);
        list.cursor = None;
        list.press = None;
        list.typed = typed;
        let found = (!list.typed.trim().is_empty()).then_some(list.shown.len());
        self.count(tree, |counts| counts[INSTRUMENTS_TAB] = found);
    }

    /// Shows these marks on the sounds, and searches by them.
    pub fn set_marks(&mut self, tree: &mut Tree, marks: Arc<marks::Library>) {
        let list = tree.get_mut::<SoundList>(self.list);
        list.expect("this widget is the list").marks = marks;
        self.filter(tree);
    }

    /// Shows these instruments from packs with the app's own sounds.
    pub fn set_recorded(&mut self, tree: &mut Tree, recorded: Vec<Item>) {
        let list = tree.get_mut::<SoundList>(self.list);
        list.expect("this widget is the list").recorded = recorded;
        self.filter(tree);
    }

    /// The words in the search box.
    pub fn typed(&self, tree: &Tree) -> String {
        let field = tree.get::<TextField>(self.field);
        field.expect("this widget is a field").text().to_owned()
    }

    /// Whether this is the button of an empty Files tab.
    pub fn is_add_folder(&self, id: WidgetId) -> bool {
        id == self.add_folder
    }

    pub fn tags_field(&self) -> WidgetId {
        self.tags[1]
    }

    /// Shows the field for the tags of what is called this, or takes it away.
    pub fn show_tags(&self, tree: &mut Tree, of: Option<&str>) {
        if let Some(name) = of {
            let field = tree.get_mut::<TextField>(self.tags[1]);
            let label = format!("Tags for {name}");
            *field.expect("this widget is a field") = TextField::new(label, "such as dusty, warm");
        }
        let panel = tree.get_mut::<Panel>(self.panel);
        panel.expect("this widget is the panel").tagging = of.is_some();
    }

    /// Puts these words in the search box.
    pub fn set_search(&mut self, tree: &mut Tree, words: &str, services: &mut Services) {
        tree.change::<TextField>(self.field, services, |field, ctx| {
            field.set_text(words, ctx)
        });
        self.filter(tree);
    }

    /// Empties the search box. Returns whether there was anything in it.
    pub fn clear_search(&mut self, tree: &mut Tree, services: &mut Services) -> bool {
        let field = tree.get::<TextField>(self.field);
        let typed = !field.expect("this widget is a field").text().is_empty();
        tree.change::<TextField>(self.field, services, |field, ctx| field.set_text("", ctx));
        self.filter(tree);
        typed
    }
}

pub(crate) const TAB_NAMES: [&str; 2] = ["Instruments", "Files"];

/// A count of what was found, short enough to go under a button of the rail.
pub(crate) fn short_count(count: usize) -> String {
    match count {
        0..1000 => count.to_string(),
        _ => format!("{}k", count / 1000),
    }
}

/// Such as "12,400".
pub fn thousands(number: usize) -> String {
    let digits = number.to_string();
    let mut shown = String::new();
    for (place, digit) in digits.chars().enumerate() {
        if place > 0 && (digits.len() - place).is_multiple_of(3) {
            shown.push(',');
        }
        shown.push(digit);
    }
    shown
}

/// What a [`Panel`] has measured.
struct PanelWords {
    width: f32,
    title: TextLayout,
    /// The chosen track's name, if there is room for it, and how far its right end is from
    /// the panel's left side.
    track: Option<(String, TextLayout, f32)>,
    /// Below the list of files.
    note: Option<TextLayout>,
}

/// The title, the search box, the list and the strip about the chosen file.
#[derive(Default)]
struct Panel {
    /// Whether the field for tags is shown.
    tagging: bool,
    /// Whether back and forward are shown.
    trail: bool,
    tab: usize,
    /// How many each tab found, while something is searched for.
    counts: [Option<usize>; 2],
    note: String,
    /// The same below the list of instruments.
    sounds_note: String,
    /// Whether a file is chosen, so that the strip about it shows.
    heard: bool,
    /// The chosen track's name and colour.
    track: Option<(String, u8)>,
    /// Whether the button to the other tab shows.
    other: bool,
    /// Whether "Keep this search" shows.
    keep: bool,
    /// How many searches are kept.
    kept: usize,
    shaped: Option<PanelWords>,
}

impl Panel {
    fn measure(&self, width: f32, close: f32, text: &mut TextSystem) -> PanelWords {
        let room = width - 2.0 * INSET;
        let files = self.tab == FILES_TAB;
        let note = if files { &self.note } else { &self.sounds_note };
        let note = (!note.is_empty()).then(|| text.layout(note, look::SMALL_TEXT, Some(room)));
        let title = text.layout(TAB_NAMES[self.tab], look::STRONG_TEXT, None);
        let trail = if self.trail { 2.0 * TRAIL_BUTTON } else { 0.0 };
        let right = width - CLOSE_INSET - close - trail - TITLE_GAP;
        let taken = INSET + title.width() + AFTER_TITLE + TITLE_MARK[0] + TITLE_GAP;
        let track = self.track.as_ref().and_then(|(name, _)| {
            let room = right - taken;
            (room >= LEAST_TRACK_NAME).then(|| {
                let (name, layout) = shorten(name, look::SMALL_TEXT, room, text);
                (name, layout, right)
            })
        });
        PanelWords {
            width,
            title,
            track,
            note,
        }
    }
}

impl Widget for Panel {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let width = max.w - LINE;
        let close_size = ctx.children().first().copied();
        let close_size = close_size.map(|close| ctx.layout_child(close, Size::new(width, TITLE)));
        if self
            .shaped
            .as_ref()
            .is_none_or(|shaped| shaped.width != width)
        {
            let close = close_size.map_or(0.0, |size| size.w);
            self.shaped = Some(self.measure(width, close, ctx.text));
        }
        let note = self.shaped.as_ref().and_then(|shaped| shaped.note.as_ref());
        let note = note.map_or(0.0, |note| note.height() + 2.0 * NOTE_GAP);
        let strip_height = if self.heard && self.tab == FILES_TAB {
            file_strip::HEIGHT
        } else {
            0.0
        };
        if let [
            close,
            back,
            forward,
            search_box,
            tags,
            keep,
            kept,
            sounds,
            files,
            strip,
            other,
            edge,
        ] = ctx.children()[..]
        {
            ctx.layout_child(edge, Size::new(EDGE, max.h));
            ctx.place_child(edge, max.w - EDGE, 0.0);
            let button = close_size.expect("the panel has a close button");
            let x = width - CLOSE_INSET - button.w;
            ctx.place_child(close, x, (TITLE - button.h) / 2.0);
            if self.trail {
                for (button, from_right) in [(back, 2.0), (forward, 1.0)] {
                    let size = ctx.layout_child(button, Size::new(TRAIL_BUTTON, TITLE));
                    let left = x - from_right * TRAIL_BUTTON;
                    ctx.place_child(button, left, (TITLE - size.h) / 2.0);
                }
            }
            let across = width - 2.0 * BOX_INSET;
            let size = ctx.layout_child(search_box, Size::new(across, max.h));
            ctx.place_child(search_box, BOX_INSET, TITLE);
            let mut top = TITLE + size.h + UNDER_BOX;
            if self.tagging {
                let size = ctx.layout_child(tags, Size::new(across, max.h));
                ctx.place_child(tags, BOX_INSET, top);
                top += size.h + look::RING_REACH + UNDER_BOX;
            }
            if self.keep {
                let size = ctx.layout_child(keep, Size::new(across, look::CONTROL_HEIGHT));
                // Clear of the ring around the search box.
                ctx.place_child(keep, BOX_INSET, top + look::RING_REACH);
                top += size.h + look::RING_REACH + UNDER_BOX;
            }
            if self.kept > 0 {
                // The rows scroll once they would take more than a third of what is left.
                let room = (max.h - top - strip_height - note).max(0.0);
                let most = (room / 3.0).max(2.0 * ROW);
                // A scroll area keeps room around its rows for the keyboard's ring.
                let rows = self.kept as f32 * ROW + 2.0 * look::RING_REACH;
                let height = rows.min(most);
                ctx.layout_child(kept, Size::new(max.w - EDGE, height));
                ctx.place_child(kept, 0.0, top);
                top += height + UNDER_GROUP;
            }
            let height = (max.h - top - strip_height - note).max(0.0);
            if strip_height > 0.0 {
                ctx.layout_child(strip, Size::new(width, strip_height));
                ctx.place_child(strip, 0.0, max.h - strip_height);
            }
            let shown = if self.tab == FILES_TAB { files } else { sounds };
            let size = ctx.layout_child(shown, Size::new(max.w - EDGE, height));
            ctx.place_child(shown, 0.0, top);
            if self.other {
                ctx.layout_child(other, Size::new(width - 2.0 * INSET, look::CONTROL_HEIGHT));
                ctx.place_child(other, INSET, top + size.h);
            }
        }
        max
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let Rect { x, y, w, h } = ctx.rect();
        let edge = theme.field_edge();
        scene.fill(Rect::new(x, y, w - LINE, h), 0.0, theme.panel());
        scene.fill(Rect::new(x + w - LINE, y, LINE, h), 0.0, edge);
        let Some(shaped) = &self.shaped else {
            return;
        };
        let line =
            |top, layout: &TextLayout| Rect::new(x + INSET, top, w - INSET - LINE, layout.height());
        let top = y + (TITLE - shaped.title.height()) / 2.0;
        draw_text(scene, &shaped.title, line(top, &shaped.title), theme.text());
        if let (Some((_, name, right)), Some((_, color))) = (&shaped.track, &self.track) {
            let left = x + right - name.width();
            let top = y + (TITLE - name.height()) / 2.0;
            let area = Rect::new(left, top, name.width(), name.height());
            draw_text(scene, name, area, theme.faint_text());
            let [wide, high] = TITLE_MARK;
            let mark = Rect::new(
                left - TITLE_GAP - wide,
                y + (TITLE - high) / 2.0,
                wide,
                high,
            );
            scene.fill(mark, 0.0, theme.track(*color));
        }
        let strip = if self.heard && self.tab == FILES_TAB {
            file_strip::HEIGHT
        } else {
            0.0
        };
        let bottom = y + h - strip;
        if let Some(note) = &shaped.note {
            let top = bottom - NOTE_GAP - note.height();
            draw_text(scene, note, line(top, note), theme.faint_text());
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::GenericContainer);
        node.set_label("Instruments and files");
    }
}

/// Holds the search field, and hears Escape in it. It then sends [`Action::Pressed`].
struct SearchBox;

impl Widget for SearchBox {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        let [field] = ctx.children()[..] else {
            return Size::new(max.w, 0.0);
        };
        let size = ctx.layout_child(field, max);
        ctx.place_child(field, 0.0, 0.0);
        size
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        let Event::KeyDown {
            key: Key::Escape, ..
        } = event
        else {
            return Handled::No;
        };
        ctx.emit(Action::Pressed);
        Handled::Yes
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::GenericContainer);
    }
}

/// A button held down on a row of a list, which becomes a drag once it has moved.
#[derive(Clone, Copy)]
pub(crate) struct Pull {
    from: [f32; 2],
    pub(crate) dragging: bool,
}

impl Pull {
    pub(crate) fn new(from: [f32; 2]) -> Self {
        Self {
            from,
            dragging: false,
        }
    }

    /// The pointer is now at `point`. Only a press that `can_drag` becomes a drag. Returns
    /// whether it is one.
    pub(crate) fn moved(&mut self, point: [f32; 2], can_drag: bool) -> bool {
        let [x, y] = [point[0] - self.from[0], point[1] - self.from[1]];
        self.dragging |= can_drag && x.hypot(y) > DRAG_AFTER;
        self.dragging
    }
}

/// What of a row is pressed or under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Name,
    /// ＋.
    Add,
    /// ▸ or ‖, on the sound under the pointer and the one whose phrase is heard or paused.
    Again,
}

/// What is at a point of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    /// The row with a group's name.
    Group(Category),
    /// The row that opens the window of packs.
    More,
    /// A part of the sound at this place.
    Sound(usize, Part),
}

struct Press {
    hit: Hit,
    pull: Pull,
}

/// Every name in the list, as measured for this width.
struct Shaped {
    width: f32,
    shown: Vec<Item>,
    names: Vec<TextLayout>,
    abouts: Vec<TextLayout>,
    /// Each group's name and how many sounds it has.
    groups: Vec<[TextLayout; 2]>,
    nothing: Option<TextLayout>,
    more: TextLayout,
    /// The sound that was being tried, whose name leaves room to say so.
    trying: Option<PresetId>,
    tried: TextLayout,
}

/// Where everything is, from the top of the list.
struct Places {
    /// The top of every group's name.
    groups: Vec<(f32, Category)>,
    /// The top of every sound, unless its group is folded.
    rows: Vec<Option<f32>>,
    /// The top of "More instruments".
    more: f32,
    height: f32,
}

/// The group's bit among the folded ones.
pub(crate) fn bit(group: Category) -> u16 {
    1 << group as u16
}

/// The rows.
///
/// A click sends [`Action::Selected`], ＋ sends [`Action::Chosen`] and ▸ sends
/// [`Action::Submitted`]. While a sound is dragged it sends [`Action::PointMoved`], and
/// then [`Action::Dropped`]. Up and Down send [`Action::Selected`] for the next sound.
/// Folding or opening a group sends [`Action::Pressed`].
struct SoundList {
    shown: Vec<Item>,
    /// The user's star, lists and tags.
    marks: Arc<marks::Library>,
    /// The instruments from packs.
    recorded: Vec<Item>,
    lit: Option<PresetId>,
    /// The sound that new tracks start with, which has a tick.
    new_sound: Option<PresetId>,
    /// The bottom of the row whose menu was asked for by key.
    pointed_below: f32,
    /// The sound that is being tried.
    trying: Option<PresetId>,
    /// The chosen track's colour, by its place in the palette.
    mark: u8,
    /// Which groups are folded, with a bit for each. A search opens them all.
    folded: u16,
    /// How far down the list the top of what is in view is.
    view_top: f32,
    /// The song has as many tracks as it can, so ＋ is faint.
    full: bool,
    typed: String,
    /// The sound that the keyboard was at last, for when none is lit.
    cursor: Option<usize>,
    /// The sound that ▸ was last pressed on.
    again: Option<Item>,
    /// The sound that was right-clicked, until its menu opens.
    pointed: Option<Item>,
    /// The sound whose phrase is heard or paused, and whether it is heard.
    phrase: Option<(PresetId, bool)>,
    pointer: Option<[f32; 2]>,
    press: Option<Press>,
    shaped: Option<Shaped>,
}

impl SoundList {
    fn new(shown: Vec<Item>) -> Self {
        Self {
            marks: Arc::default(),
            shown,
            recorded: Vec::new(),
            lit: None,
            new_sound: None,
            pointed_below: 0.0,
            trying: None,
            mark: 0,
            folded: 0,
            view_top: -look::RING_REACH,
            full: false,
            typed: String::new(),
            cursor: None,
            again: None,
            pointed: None,
            phrase: None,
            pointer: None,
            press: None,
            shaped: None,
        }
    }

    fn searches(&self) -> bool {
        !self.typed.trim().is_empty()
    }

    fn is_folded(&self, group: Category) -> bool {
        !self.searches() && self.folded & bit(group) != 0
    }

    fn places(&self) -> Places {
        let (mut groups, mut rows, mut height) = (Vec::new(), Vec::new(), 0.0);
        let mut last = None;
        for item in &self.shown {
            if last != Some(item.category) {
                groups.push((height, item.category));
                height += GROUP;
                last = Some(item.category);
            }
            let open = !self.is_folded(item.category);
            rows.push(open.then_some(height));
            if open {
                height += ROW;
            }
        }
        if self.shown.is_empty() {
            // Room for the words that say nothing was found.
            height = ROW;
        }
        let more = height + UNDER_GROUP;
        Places {
            groups,
            rows,
            more,
            height: more + ROW,
        }
    }

    /// The group whose name stays at the top, and where that is. The next group's name
    /// pushes it away.
    fn stuck(&self, places: &Places) -> Option<(usize, f32)> {
        let place = places
            .groups
            .iter()
            .rposition(|(top, _)| *top < self.view_top)?;
        let next = places.groups.get(place + 1);
        let next = next.map_or(places.height, |(top, _)| *top);
        Some((place, self.view_top.min(next - GROUP)))
    }

    fn lit_place(&self) -> Option<usize> {
        self.shown.iter().position(|item| Some(item.id) == self.lit)
    }

    /// Whether the phrase of this sound is heard or paused, and which.
    fn phrase_of(&self, place: usize) -> Option<bool> {
        let (id, heard) = self.phrase?;
        (self.shown.get(place)?.id == id).then_some(heard)
    }

    /// Whether the two bars of this sound can be heard. A recorded instrument is only read
    /// once a track has it.
    fn can_hear(&self, place: usize) -> bool {
        let item = self.shown.get(place);
        item.is_some_and(|item| item.kind != Track::RECORDED) || self.lit_place() == Some(place)
    }

    /// What is at a point, and for a sound what of it is there.
    fn at(&self, [x, y]: [f32; 2], width: f32) -> Option<Hit> {
        let places = self.places();
        if let Some((place, top)) = self.stuck(&places)
            && (self.view_top..top + GROUP).contains(&y)
        {
            return Some(Hit::Group(places.groups[place].1));
        }
        let group = places
            .groups
            .iter()
            .find(|(top, _)| (*top..top + GROUP).contains(&y));
        if let Some((_, group)) = group {
            return Some(Hit::Group(*group));
        }
        if (places.more..places.more + ROW).contains(&y) {
            return Some(Hit::More);
        }
        let has = |top: &Option<f32>| top.is_some_and(|top| (top..top + ROW).contains(&y));
        let place = places.rows.iter().position(has)?;
        let last = width - RIGHT - BUTTON;
        let add = last - BUTTON;
        let part = if (last..last + BUTTON).contains(&x) && self.can_hear(place) {
            Part::Again
        } else if (add..add + BUTTON).contains(&x) {
            Part::Add
        } else {
            Part::Name
        };
        Some(Hit::Sound(place, part))
    }

    /// Up or Down. Returns the sound to use, if there is another in a group that is open.
    fn step(&self, down: bool) -> Option<usize> {
        let open = |place: &usize| !self.is_folded(self.shown[*place].category);
        let count = self.shown.len();
        match self.lit_place().or(self.cursor) {
            None => (0..count).find(open),
            Some(from) if down => (from + 1..count).find(open),
            Some(from) => (0..from).rev().find(open),
        }
    }

    /// Folds or opens a group. Returns whether that changed anything. While there are words
    /// in the search box every group is open.
    fn fold(&mut self, group: Category, fold: bool, ctx: &mut EventCtx) -> bool {
        if self.searches() || (self.folded & bit(group) != 0) == fold {
            return false;
        }
        self.folded ^= bit(group);
        ctx.redraw();
        ctx.emit(Action::Pressed);
        true
    }

    /// Shows a sound, with room above it for the name that stays at the top.
    fn show_row(&self, place: usize, ctx: &mut EventCtx) {
        if let Some(Some(top)) = self.places().rows.get(place) {
            ctx.show_area(Rect::new(0.0, top - GROUP, ctx.size().w, GROUP + ROW));
        }
    }

    /// The colour behind a row whose top is here.
    fn row(area: Rect, top: f32) -> Rect {
        Rect::new(area.x + ROW_INSET, top, area.w - 2.0 * ROW_INSET, ROW)
    }

    /// The whole width of the scroll area, which keeps some at the right for its bar.
    fn across(rect: Rect) -> Rect {
        let width = Self::full(rect.w);
        Rect::new(rect.x - look::RING_REACH, rect.y, width, rect.h)
    }

    /// The width of a row, in a list this wide.
    fn full(width: f32) -> f32 {
        width + look::RING_REACH + STRIP
    }

    /// Where the name of a sound goes, and its two words if there is room for them.
    fn words(shaped: &Shaped, place: usize, area: Rect, top: f32) -> (Rect, Option<Rect>) {
        let line = |x: f32, layout: &TextLayout| {
            let y = top + (ROW - layout.height()) / 2.0;
            Rect::new(x, y, layout.width(), layout.height())
        };
        let name = line(area.x + NAME_AT, &shaped.names[place]);
        let about = &shaped.abouts[place];
        let x = area.x + area.w - INSET - about.width();
        let fits = x - (name.x + name.w) >= WORDS_GAP;
        (name, fits.then(|| line(x, about)))
    }

    /// The row with a group's name, whose top is here.
    fn paint_group(
        &self,
        ctx: &PaintCtx,
        scene: &mut Scene,
        area: Rect,
        top: f32,
        group: Category,
        [name, count]: &[TextLayout; 2],
    ) {
        let theme = ctx.theme();
        let color = theme.faint_text();
        let line = |x: f32, layout: &TextLayout| {
            let y = top + GROUP - UNDER_GROUP - layout.height();
            Rect::new(x, y, layout.width(), layout.height())
        };
        let words = line(area.x + NAME_AT, name);
        draw_text(scene, name, words, color);
        let x = area.x + area.w - INSET - count.width();
        draw_text(scene, count, line(x, count), color);
        let middle = [area.x + ARROW_AT, words.y + words.h / 2.0];
        let folded = self.is_folded(group);
        arrow(scene, middle, folded, color);
        let lit = self.lit_place().map(|place| self.shown[place].category);
        if folded && lit == Some(group) {
            mark(scene, area, middle[1], theme.track(self.mark));
        }
    }
}

impl Widget for SoundList {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        let fresh = self.shaped.as_ref().is_some_and(|shaped| {
            shaped.width == max.w && shaped.shown == self.shown && shaped.trying == self.trying
        });
        if !fresh {
            let room = Self::full(max.w) - NAME_AT - RIGHT - 2.0 * BUTTON;
            let short = |text: &str, style, ctx: &mut TextSystem| shorten(text, style, room, ctx).1;
            let tried = short("Trying", look::SMALL_TEXT, ctx.text);
            let mut names = Vec::new();
            let mut abouts = Vec::new();
            let mut groups = Vec::new();
            let mut last = None;
            for item in &self.shown {
                if last != Some(item.category) {
                    let count = self.shown.iter();
                    let count = count.filter(|other| other.category == item.category);
                    let count = count.count().to_string();
                    groups.push([
                        short(item.category.name(), look::SMALL_TEXT, ctx.text),
                        short(&count, look::SMALL_TEXT, ctx.text),
                    ]);
                    last = Some(item.category);
                }
                let name = if Some(item.id) == self.trying {
                    let taken = tried.width() + WORDS_GAP;
                    shorten(item.name, look::TEXT, room - taken, ctx.text).1
                } else {
                    short(item.name, look::TEXT, ctx.text)
                };
                names.push(name);
                abouts.push(short(item.about, look::SMALL_TEXT, ctx.text));
            }
            let nothing = self.shown.is_empty().then(|| {
                let text = format!("Nothing called “{}”.", self.typed.trim());
                let room = Self::full(max.w) - 2.0 * INSET;
                shorten(&text, look::TEXT, room, ctx.text).1
            });
            let more = shorten("More instruments…", look::TEXT, room, ctx.text).1;
            self.shaped = Some(Shaped {
                more,
                width: max.w,
                shown: self.shown.clone(),
                names,
                abouts,
                groups,
                nothing,
                trying: self.trying,
                tried,
            });
        }
        Size::new(max.w, self.places().height)
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        // Points are measured from this widget, which starts a little inside the panel.
        let inside = |[x, y]: [f32; 2]| [x + look::RING_REACH, y];
        match *event {
            Event::PointerDown { point, .. } => {
                ctx.request_focus();
                let hit = self.at(inside(point), Self::full(ctx.size().w));
                self.press = hit.map(|hit| Press {
                    hit,
                    pull: Pull::new(point),
                });
                ctx.redraw();
            }
            // The menu opens without the sound being chosen or heard.
            Event::SecondaryDown { point, .. } => {
                let hit = self.at(inside(point), Self::full(ctx.size().w));
                let Some(Hit::Sound(place, _)) = hit else {
                    return Handled::No;
                };
                self.pointed = self.shown.get(place).copied();
            }
            Event::PointerMove { point } => {
                if self.pointer.replace(point) != Some(point) {
                    ctx.redraw();
                }
                if let Some(press) = &mut self.press
                    && let Hit::Sound(place, part) = press.hit
                    && press.pull.moved(point, part == Part::Name)
                {
                    ctx.emit(Action::PointMoved(place, point));
                }
            }
            Event::PointerUp { point } => {
                let Some(press) = self.press.take() else {
                    return Handled::No;
                };
                ctx.redraw();
                if press.pull.dragging {
                    if let Hit::Sound(place, _) = press.hit {
                        ctx.emit(Action::PointMoved(place, point));
                        ctx.emit(Action::Dropped(true));
                    }
                    return Handled::Yes;
                }
                let under = self.at(inside(point), Self::full(ctx.size().w));
                if under != Some(press.hit) {
                    return Handled::Yes;
                }
                match press.hit {
                    Hit::More => ctx.emit(Action::Closed),
                    Hit::Group(group) => {
                        let fold = self.folded & bit(group) == 0;
                        self.fold(group, fold, ctx);
                    }
                    Hit::Sound(place, part) => {
                        self.cursor = Some(place);
                        match part {
                            Part::Name => ctx.emit(Action::Selected(place)),
                            Part::Add => ctx.emit(Action::Chosen(place)),
                            Part::Again => {
                                self.again = self.shown.get(place).copied();
                                ctx.emit(Action::Submitted);
                            }
                        }
                    }
                }
            }
            Event::PointerCancel => {
                if self.press.take().is_some_and(|press| press.pull.dragging) {
                    ctx.emit(Action::Dropped(false));
                }
                ctx.redraw();
            }
            Event::KeyDown {
                key: Key::Escape, ..
            } if self.press.is_some() => {
                if self.press.take().is_some_and(|press| press.pull.dragging) {
                    ctx.emit(Action::Dropped(false));
                }
                ctx.redraw();
            }
            // The menu of a sound, as the other button opens it.
            Event::KeyDown {
                key: Key::Enter,
                modifiers,
                ..
            } if modifiers == SHIFT => {
                let Some(place) = self.lit_place().or(self.cursor) else {
                    return Handled::No;
                };
                let Some(Some(top)) = self.places().rows.get(place).copied() else {
                    return Handled::No;
                };
                self.show_row(place, ctx);
                self.pointed = self.shown.get(place).copied();
                self.pointed_below = top + ROW;
            }
            Event::KeyDown { key, modifiers, .. } if modifiers == Modifiers::default() => match key
            {
                Key::Up | Key::Down => {
                    if let Some(next) = self.step(key == Key::Down) {
                        self.cursor = Some(next);
                        self.show_row(next, ctx);
                        ctx.emit(Action::Selected(next));
                    }
                }
                Key::Left | Key::Right => {
                    let Some(place) = self.lit_place().or(self.cursor) else {
                        return Handled::No;
                    };
                    let group = self.shown[place].category;
                    if self.fold(group, key == Key::Left, ctx) {
                        let places = self.places();
                        if key == Key::Right {
                            self.show_row(place, ctx);
                        } else if let Some((top, _)) =
                            places.groups.iter().find(|(_, other)| *other == group)
                        {
                            ctx.show_area(Rect::new(0.0, *top, ctx.size().w, GROUP));
                        }
                    }
                }
                _ => return Handled::No,
            },
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let rect = ctx.rect();
        let area = Self::across(rect);
        let Some(shaped) = &self.shaped else {
            return;
        };
        if let Some(nothing) = &shaped.nothing {
            let y = rect.y + (ROW - nothing.height()) / 2.0;
            let line = Rect::new(area.x + INSET, y, area.w - INSET, nothing.height());
            draw_text(scene, nothing, line, theme.faint_text());
        }
        let places = self.places();
        for ((top, group), words) in places.groups.iter().zip(&shaped.groups) {
            self.paint_group(ctx, scene, area, rect.y + top, *group, words);
        }
        let hovered = self.pointer.filter(|_| ctx.hovered());
        let under_pointer = hovered.map(|[x, y]| [x + look::RING_REACH, y]);
        let hovered = under_pointer.and_then(|point| self.at(point, area.w));
        let lit = self.lit_place();
        for (place, top) in places.rows.iter().enumerate() {
            let Some(top) = top else {
                continue;
            };
            let row = Self::row(area, rect.y + top);
            let under = match hovered {
                Some(Hit::Sound(under, part)) if under == place => Some(part),
                _ => None,
            };
            if lit == Some(place) || under.is_some() {
                scene.fill(row, look::RADIUS, theme.chosen_row());
            }
            if lit == Some(place) {
                mark(scene, area, row.y + ROW / 2.0, theme.track(self.mark));
            }
            if self.new_sound == Some(self.shown[place].id) {
                tick(
                    scene,
                    [area.x + ARROW_AT, row.y + ROW / 2.0],
                    theme.faint_text(),
                );
            }
            let (name, about) = Self::words(shaped, place, area, row.y);
            draw_text(scene, &shaped.names[place], name, theme.text());
            let item = self.shown[place];
            if let Some(own) = self.marks.get(&Marked::sound(item.kind, item.id)) {
                paint_marks(scene, theme, [area.x + area.w - MARKS_IN, row.y], own);
            }
            let phrase = self.phrase_of(place);
            let quiet = under.is_none() && phrase.is_none();
            let tried = self.trying == Some(self.shown[place].id);
            if tried {
                // At the right, or left of the buttons.
                let words = &shaped.tried;
                let taken = if quiet { INSET } else { RIGHT + 2.0 * BUTTON };
                let x = area.x + area.w - taken - words.width();
                let y = row.y + (ROW - words.height()) / 2.0;
                let line = Rect::new(x, y, words.width(), words.height());
                draw_text(scene, words, line, theme.text());
            }
            if quiet {
                if let Some(about) = about.filter(|_| !tried) {
                    draw_text(scene, &shaped.abouts[place], about, theme.faint_text());
                }
                continue;
            }
            let button = |from_right: f32, over: bool, scene: &mut Scene| {
                let x = area.x + area.w - RIGHT - BUTTON * (from_right - 0.5);
                let y = row.y + ROW / 2.0;
                if over {
                    let half = BUTTON_FILL / 2.0;
                    let fill = Rect::new(x - half, y - half, BUTTON_FILL, BUTTON_FILL);
                    scene.fill(fill, look::NOTE_RADIUS, theme.control_hovered());
                }
                [x, y]
            };
            if self.can_hear(place) {
                let middle = button(1.0, under == Some(Part::Again), scene);
                let icon = if phrase == Some(true) {
                    Icon::Pause
                } else {
                    Icon::Play
                };
                icon.paint(scene, middle, theme.text());
            }
            if under.is_none() {
                continue;
            }
            let color = if self.full {
                theme.faint_text()
            } else {
                theme.text()
            };
            let middle = button(2.0, under == Some(Part::Add) && !self.full, scene);
            plus(scene, middle, color);
        }
        let row = Self::row(area, rect.y + places.more);
        if hovered == Some(Hit::More) {
            scene.fill(row, look::RADIUS, theme.chosen_row());
        }
        let y = row.y + (ROW - shaped.more.height()) / 2.0;
        let line = Rect::new(
            area.x + NAME_AT,
            y,
            shaped.more.width(),
            shaped.more.height(),
        );
        draw_text(scene, &shaped.more, line, theme.faint_text());
        // The keyboard's sound, or the name of its group if that is folded.
        if ctx.shows_ring()
            && let Some(place) = lit.or(self.cursor)
            && let Some(row) = places.rows.get(place)
        {
            let group = self.shown[place].category;
            let folded = || places.groups.iter().find(|(_, other)| *other == group);
            let top = row.or_else(|| folded().map(|(top, _)| top + GROUP - ROW));
            if let Some(top) = top {
                let reach = look::RING_REACH;
                let inside = Rect::new(
                    area.x + ROW_INSET + reach,
                    rect.y + top + reach,
                    area.w - 2.0 * (ROW_INSET + reach),
                    ROW - 2.0 * reach,
                );
                look::ring(scene, theme, inside, look::NOTE_RADIUS);
            }
        }
        if let Some((place, top)) = self.stuck(&places) {
            let top = rect.y + top;
            scene.fill(Rect::new(area.x, top, area.w, GROUP), 0.0, theme.panel());
            let group = places.groups[place].1;
            self.paint_group(ctx, scene, area, top, group, &shaped.groups[place]);
        }
    }

    fn help(&self) -> Option<Help> {
        let [x, y] = self.pointer?;
        let width = Self::full(self.shaped.as_ref()?.width);
        let Hit::Sound(place, part) = self.at([x + look::RING_REACH, y], width)? else {
            return None;
        };
        let name = match part {
            Part::Name => return None,
            Part::Again if self.phrase_of(place) == Some(true) => "Pause",
            Part::Again => "Hear it",
            Part::Add if self.full => crate::track_list::FULL,
            Part::Add => "Put it on a new track",
        };
        Some(Help {
            name: name.into(),
            ..Help::default()
        })
    }

    fn pointer_shape(&self, at: Pointing) -> PointerShape {
        if self.press.as_ref().is_some_and(|press| press.pull.dragging) {
            return PointerShape::Grabbing;
        }
        let [x, y] = at.point;
        let under = self.at([x + look::RING_REACH, y], Self::full(at.size.w));
        if under.is_some() {
            PointerShape::Hand
        } else {
            PointerShape::Usual
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::ListBox);
        node.set_label("Sounds");
    }
}

/// The mark beside the track's sound, or beside its folded group.
fn mark(scene: &mut Scene, area: Rect, middle: f32, color: Color) {
    let [wide, high] = MARK;
    let mark = Rect::new(area.x + ROW_INSET, middle - high / 2.0, wide, high);
    scene.fill(mark, 0.0, color);
}

/// Points to the right beside a folded group, and down beside an open one.
fn arrow(scene: &mut Scene, [x, y]: [f32; 2], folded: bool, color: Color) {
    const LONG: f32 = 3.5;
    const SHORT: f32 = 1.75;
    let [from, tip, to] = if folded {
        [[-SHORT, -LONG], [SHORT, 0.0], [-SHORT, LONG]]
    } else {
        [[-LONG, -SHORT], [0.0, SHORT], [LONG, -SHORT]]
    }
    .map(|[across, down]| [x + across, y + down]);
    for [from, to] in [[from, tip], [tip, to]] {
        scene.push(Primitive::Line {
            from,
            to,
            width: 1.25,
            color,
        });
    }
}

/// The panel's right edge, to drag or move with the keys.
///
/// Sends [`Action::ValueChanged`] with how far right to move from where it was last laid
/// out, and then [`Action::Dropped`] once it is let go.
#[derive(Default)]
struct PanelEdge {
    /// How far right of the line it is held.
    held: Option<f32>,
}

impl Widget for PanelEdge {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        match *event {
            Event::PointerDown { point, .. } => {
                ctx.request_focus();
                self.held = Some(point[0]);
                ctx.redraw();
            }
            Event::PointerMove { point } => {
                let Some(held) = self.held else {
                    return Handled::No;
                };
                ctx.emit(Action::ValueChanged(f64::from(point[0] - held)));
            }
            Event::PointerUp { .. } | Event::PointerCancel => {
                if self.held.take().is_some() {
                    ctx.emit(Action::Dropped(true));
                }
                ctx.redraw();
            }
            Event::KeyDown { key, modifiers, .. } if !modifiers.command => {
                let by = match key {
                    Key::Left => -KEY_STEP,
                    Key::Right => KEY_STEP,
                    Key::Home => f32::NEG_INFINITY,
                    Key::End => f32::INFINITY,
                    _ => return Handled::No,
                };
                ctx.emit(Action::ValueChanged(by.into()));
                ctx.emit(Action::Dropped(true));
            }
            _ => return Handled::No,
        }
        Handled::Yes
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let theme = ctx.theme();
        let Rect { x, y, w, h } = ctx.rect();
        // The panel draws the line itself. This shows over it under the pointer.
        let thick = Rect::new(x + w - 2.0 * LINE, y, 2.0 * LINE, h);
        if self.held.is_some() || ctx.hovered() {
            scene.fill(thick, 0.0, theme.accent());
        }
        if ctx.shows_ring() {
            let reach = look::RING_REACH;
            let height = (h - 2.0 * reach).max(0.0);
            look::ring(
                scene,
                theme,
                Rect::new(thick.x, y + reach, LINE, height),
                2.0,
            );
        }
    }

    fn pointer_shape(&self, _: Pointing) -> PointerShape {
        PointerShape::Sideways
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Splitter);
        node.set_label("Width of the instruments");
    }
}

/// From the right of a row to the middle of its marks.
pub(crate) const MARKS_IN: f32 = 8.0;
/// Red, yellow, green and blue, as the coloured lists are called.
const LIST_COLORS: [u32; 4] = [0xe0_5a4f, 0xe0_b33c, 0x5f_a862, 0x4f_8fd6];

/// A star and a square for each list, one under another, from the top of a row.
pub(crate) fn paint_marks(scene: &mut Scene, theme: Theme, [x, y]: [f32; 2], marks: &Marks) {
    const SPACE: f32 = 5.0;
    let mut y = y + 4.0;
    if marks.star {
        // Five points, each joined to the one two on.
        let point = |i: u8| {
            let angle = f32::from(i) * std::f32::consts::TAU * 2.0 / 5.0;
            [x + 3.5 * angle.sin(), y - 3.5 * angle.cos()]
        };
        for i in 0..5 {
            scene.push(Primitive::Line {
                from: point(i),
                to: point(i + 1),
                width: 1.0,
                color: theme.text(),
            });
        }
        y += SPACE + 1.0;
    }
    for (list, color) in LIST_COLORS.into_iter().enumerate() {
        if marks.is_in(list) {
            scene.fill(
                Rect::new(x - 2.0, y - 2.0, 4.0, 4.0),
                1.0,
                Color::hex(color),
            );
            y += SPACE;
        }
    }
}

/// ✓, beside the sound that new tracks start with.
fn tick(scene: &mut Scene, [x, y]: [f32; 2], color: Color) {
    let points = [[x - 4.0, y], [x - 1.0, y + 3.0], [x + 4.5, y - 3.5]];
    for ends in points.windows(2) {
        scene.push(Primitive::Line {
            from: ends[0],
            to: ends[1],
            width: 1.5,
            color,
        });
    }
}

fn plus(scene: &mut Scene, [x, y]: [f32; 2], color: Color) {
    const REACH: f32 = 4.5;
    const WIDE: f32 = 1.25;
    for (from, to) in [
        ([x - REACH, y], [x + REACH, y]),
        ([x, y - REACH], [x, y + REACH]),
    ] {
        scene.push(Primitive::Line {
            from,
            to,
            width: WIDE,
            color,
        });
    }
}

#[cfg(test)]
impl Instruments {
    /// The sound whose row keeps its button, and whether that is ‖.
    pub fn phrase(&self, tree: &Tree) -> Option<(PresetId, bool)> {
        tree.get::<SoundList>(self.list).unwrap().phrase
    }

    pub fn list(&self) -> WidgetId {
        self.list
    }

    /// The sounds that the list has now.
    pub fn shown<'a>(&self, tree: &'a Tree) -> &'a [Item] {
        let list = tree.get::<SoundList>(self.list);
        &list.expect("this widget is the list").shown
    }

    pub fn lit(&self, tree: &Tree) -> Option<PresetId> {
        tree.get::<SoundList>(self.list).unwrap().lit
    }

    pub fn add_folder(&self) -> WidgetId {
        self.add_folder
    }

    /// Where a part of a sound's row is in the window. `from_right` counts the places of
    /// the buttons at the right, and 0 is the name.
    pub fn point(&self, tree: &Tree, name: &str, from_right: u8) -> [f32; 2] {
        let list = tree.get::<SoundList>(self.list).unwrap();
        let place = list.shown.iter().position(|item| item.name == name);
        let top = list.places().rows[place.expect("the list has it")];
        let area = SoundList::across(tree.rect(self.list));
        let x = match from_right {
            0 => area.x + NAME_AT,
            slot => area.x + area.w - RIGHT - BUTTON * (f32::from(slot) - 0.5),
        };
        [x, area.y + top.expect("its group is open") + ROW / 2.0]
    }

    /// Where the name of a group is in the window.
    pub fn group_point(&self, tree: &Tree, group: &str) -> [f32; 2] {
        let list = tree.get::<SoundList>(self.list).unwrap();
        let places = list.places();
        let place = places.groups.iter().position(|(_, g)| g.name() == group);
        let place = place.expect("the list has the group");
        let top = match list.stuck(&places) {
            Some((stuck, top)) if stuck == place => top,
            _ => places.groups[place].0,
        };
        let area = tree.rect(self.list);
        [area.x + NAME_AT, area.y + top + GROUP - UNDER_GROUP - 7.0]
    }

    /// The sounds in groups that are open.
    pub fn open_names(&self, tree: &Tree) -> Vec<&'static str> {
        let list = tree.get::<SoundList>(self.list).unwrap();
        let rows = list.places().rows;
        let open = list.shown.iter().zip(rows).filter(|(_, top)| top.is_some());
        open.map(|(item, _)| item.name).collect()
    }

    /// The group whose name stays at the top.
    pub fn stuck(&self, tree: &Tree) -> Option<&'static str> {
        let list = tree.get::<SoundList>(self.list).unwrap();
        let places = list.places();
        let (place, _) = list.stuck(&places)?;
        Some(places.groups[place].1.name())
    }

    /// Where each open sound's name and two words are drawn.
    pub fn row_words(&self, tree: &Tree) -> Vec<(Rect, Option<Rect>)> {
        let list = tree.get::<SoundList>(self.list).unwrap();
        let shaped = list.shaped.as_ref().expect("it is laid out");
        let area = SoundList::across(tree.rect(self.list));
        let rows = list.places().rows.into_iter().enumerate();
        rows.filter_map(|(place, top)| Some(SoundList::words(shaped, place, area, area.y + top?)))
            .collect()
    }

    pub fn sounds_scroll(&self) -> WidgetId {
        self.sounds
    }

    pub fn other_tab(&self) -> WidgetId {
        self.other
    }

    pub fn other_text(&self, tree: &Tree) -> String {
        let button = tree.get::<Button>(self.other);
        let mut node = accesskit::Node::new(accesskit::Role::Button);
        button.expect("this widget is a button").access(&mut node);
        node.label().unwrap_or_default().to_owned()
    }

    /// The track's name beside the title, as it is shown.
    pub fn title_track(&self, tree: &Tree) -> Option<String> {
        let panel = tree.get::<Panel>(self.panel).unwrap();
        let track = panel.shaped.as_ref()?.track.as_ref()?;
        Some(track.0.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(items: &[Item]) -> Vec<&str> {
        items.iter().map(|item| item.name).collect()
    }

    #[test]
    fn every_sound_is_listed_once_by_group() {
        let items = items(&[]);
        assert_eq!(items.len(), KITS.len() + PRESETS.len());
        let mut groups: Vec<_> = items.iter().map(|item| item.category).collect();
        groups.dedup();
        // Only packs have guitars and woodwind.
        let own = GROUPS.into_iter();
        let own = own.filter(|g| ![Category::Guitar, Category::Woodwind].contains(g));
        assert_eq!(groups, own.collect::<Vec<_>>());
        assert_eq!(items[0].name, "Plain Oak");
        assert_eq!(items[0].kind, drum_kit::ID);
    }

    #[test]
    fn the_list_has_thirteen_groups() {
        let names: Vec<_> = GROUPS.iter().map(|group| group.name()).collect();
        let expected = [
            "Drums", "Bass", "Keys", "Organ", "Guitar", "Lead", "Pad", "Strings", "Brass",
            "Woodwind", "Pluck", "Bells", "Effects",
        ];
        assert_eq!(names, expected);
    }

    #[test]
    fn the_newer_sounds_are_found_and_grouped() {
        assert_eq!(
            names(&search("cello", &[])),
            ["Bowed Branch", "Heavy Curtain"]
        );
        assert_eq!(names(&search("marimba", &[])), ["Wooden Spoon"]);
        let mut classic: Vec<_> = search("classic", &[])
            .iter()
            .map(|item| item.id.0)
            .collect();
        classic.sort_unstable();
        assert_eq!(classic, (201..=222).collect::<Vec<_>>());
        let acorn = items(&[])
            .into_iter()
            .find(|item| item.name == "Glass Acorn");
        assert_eq!(acorn.map(|item| item.category), Some(Category::Bells));
    }

    #[test]
    fn search_takes_words_in_any_order_and_ignores_capitals_and_accents() {
        for typed in ["deep water", "WATER deep", "dèép  wat", "bass deep"] {
            assert_eq!(names(&search(typed, &[])), ["Deep Water"], "{typed}");
        }
        // A combining accent, as some keyboards type it.
        assert_eq!(names(&search("de\u{300}ep wat", &[])), ["Deep Water"]);
        assert_eq!(search("drums", &[]).len(), KITS.len());
        assert_eq!(search("  ", &[]).len(), items(&[]).len());
        assert_eq!(search("xyz", &[]), []);
        assert_eq!(search("eep", &[]), []);
    }

    #[test]
    fn search_understands_what_a_sound_is_like() {
        let warm = [
            "Open Doors",
            "Lamplight",
            "Back Pew",
            "Warm Bread",
            "Blue Carpet",
            "Amber Drop",
            "Wooden Spoon",
        ];
        assert_eq!(names(&search("warm", &[])), warm);
        let piano = [
            "Clear Morning",
            "Lamplight",
            "Velvet Chair",
            "Smoky Room",
            "Kitchen Table",
            "Rainy Window",
            "Glass Stairs",
            "Sunday Best",
            "Garden Gate",
        ];
        assert_eq!(names(&search("piano", &[])), piano);
        assert_eq!(names(&search("kick", &[])), names(&search("drums", &[])));
        assert_eq!(search("kick", &[]).len(), 16);
        assert_eq!(names(&search("808 bass", &[])), ["Deep Water", "Long Fuse"]);
    }
}
