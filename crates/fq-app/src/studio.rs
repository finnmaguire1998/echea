//! The whole studio, apart from its window: the song, what is on screen, the
//! sound and the open project.

use std::{
    borrow::Cow,
    collections::BTreeSet,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use crate::auto_grid::Auto;
use crate::swing;
use fq_devices::{
    click::{Kind, MOST_PARTS},
    drum_kit, sampler,
};
use fq_format::{Settings, SettingsFile};
use fq_gfx::{Rect, Scene, TextSystem};
use fq_model::Key as SongKey;
use fq_model::Swing;
use fq_model::{
    Clip, ClipId, ClipTimes, Command, ControlId, DeviceId, EditError, Effect, History, Song,
    StepId, Timing, Track, TrackId,
};
use fq_platform::audio::StreamStats;
use fq_platform::outputs::OutputList;
use fq_time::{TICKS_PER_QUARTER, TICKS_PER_SIXTEENTH, Tempo, bar_start, grid::GridSize};
use fq_ui::{
    button::Button,
    icon::Icon,
    look::{ICON_BUTTON_WIDTH, Theme},
    menu::{BoxLook, MenuButton, MenuItem},
    number::NumberField,
    tabs::Tabs,
    text_field::TextField,
    tree::{
        Action, Clipboard, Event, Key, Modifiers, Motion, Outcome, PointerShape, Services, Size,
        Tree, WidgetId,
    },
    wheel::ScrollSource,
};

use crate::{
    actions::{ActionId, Shortcuts},
    awake::{self, Keeper},
    check_window::CheckWindow,
    choose_panel,
    click_file::{self, Clicks},
    click_loudness,
    compressor_panel::Press,
    cover::Codec,
    crowded::{self, Crowding},
    details_box::DetailsBox,
    export::{Ended, Export, Level},
    files::{Files, NAME_TAKEN, Reply, Request, edits_between},
    guide::Guide,
    instruments::Instruments,
    keys::Keys,
    label::Label,
    links_window::LinksWindow,
    live_sound::LiveSound,
    loader::{Loader, Wait},
    midi::Keyboards,
    mixer::Mixer,
    move_lane::Lane,
    muted_file,
    new_sound_file::{self, NewSound},
    outputs::Outputs,
    pack_window::PackWindow,
    packs::Library,
    panel_file, part_length,
    piano_roll::{Cause, NoteAction, PianoRoll},
    rail::Rail,
    record_file, reshape_panel,
    score::Score,
    scroll_file,
    shell::{
        self, BAR_HEIGHT, BarItem, Divider, GAP, KEYS_WIDTH, NotesPanel, Panel, Parts, SHARE_WIDTH,
        START_EMPTY_WIDTH, Shell, SongMenu,
    },
    shortcut_panel::ShortcutPanel,
    song_sounds::Used,
    sound::{Listen, Output, Sound, known_instrument},
    sound_panel::SoundPanel,
    sounds_window::SoundsWindow,
    steadiness, theme_file,
    touch::Touch,
    track_list::{self, TrackList},
    usual_names,
    wave_view::WaveView,
    windows::{self, Place, Windows},
    zoom::Zoom,
};

mod actions;
mod all_effects;
mod arrange;
mod browser;
#[cfg(test)]
mod browser_tests;
mod checking;
mod choosing;
#[cfg(test)]
mod chord_tests;
mod context;
#[cfg(test)]
mod dial_tests;
mod dials;
mod share;
pub use share::Share;
mod behind;
mod details;
mod dropping;
mod effect_drag;
mod effects;
mod export_options;
mod feedback;
#[cfg(test)]
mod file_preview_tests;
#[cfg(test)]
mod fill_tests;
mod go_to;
#[cfg(test)]
mod go_to_tests;
mod held;
#[cfg(test)]
mod held_tests;
mod in_key;
#[cfg(test)]
mod in_key_tests;
pub mod info_line;
mod instrument;
#[cfg(test)]
mod interval_tests;
mod kept;
mod knobs;
mod live;
mod locks;
mod loop_edit;
#[cfg(test)]
mod loop_key_tests;
#[cfg(any(target_os = "macos", test))]
mod menus;
#[cfg(test)]
mod midi_file_tests;
mod midi_files;
mod mixer_effects;
mod mixing;
mod new_sound;
#[cfg(test)]
mod pack_tests;
mod packs;
mod pads;
pub use behind::Only;
mod panel;
#[cfg(test)]
mod part_tests;
mod parts;
mod pitch_keys;
mod played_by;
mod played_name;
mod popping;
mod reshaping;
mod rubbing;
mod shortcuts;
mod soloing;
mod song_sounds;
mod sound_clips;
#[cfg(test)]
mod start_tests;
mod tour;
#[cfg(test)]
mod tour_tests;
mod tracks;
#[cfg(test)]
mod try_tests;
mod typed_length;
mod words;
#[cfg(test)]
mod words_tests;

use actions::{Finding, key_items, link_items, note_items, song_items, timing_items, touch_items};
use go_to::{Going, Position};
use knobs::Turner;
pub use live::KeyChange;
use live::{FOLLOW_PLAYING, Live};
use reshaping::Reshaping;
use shortcuts::Asking;
use tracks::Tracks;
use typed_length::LengthSlot;

// Each width is what the widest words need, so that nothing moves when they change.
const POSITION_WIDTH: f32 = 58.0;
/// Wide enough for "200:00" in small text.
const TIME_WIDTH: f32 = 40.0;
const TEMPO_WIDTH: f32 = 80.0;
/// Wide enough for "B♭ harmonic minor".
const KEY_WIDTH: f32 = 136.0;
const SLOW_WIDTH: f32 = 40.0;
/// How long the record light stays on, or off, while a recording waits.
const PULSE: Duration = Duration::from_millis(700);
const BUTTON_GAP: f32 = 8.0;
/// Between the icons at the right of the top bar.
const ICON_GAP: f32 = 4.0;
/// All that the smallest window has room for.
const CLICK_MENU_WIDTH: f32 = 13.0;
/// After Keep and the position, so that the name of the song keeps its room.
const KEEP_GAP: f32 = 12.0;
const GRID_WIDTH: f32 = 108.0;
/// Wide enough for "Pedal, in use".
const LANE_WIDTH: f32 = 120.0;
/// Wide enough for "16 bars".
const LENGTH_WIDTH: f32 = 92.0;
const QUANTISE_WIDTH: f32 = 70.0;
const RESHAPE_WIDTH: f32 = 72.0;
const CHOOSE_WIDTH: f32 = 76.0;
const OTHERS_WIDTH: f32 = 100.0;
const STEPS_WIDTH: f32 = 56.0;
const ROWS_WIDTH: f32 = 112.0;
/// The tabs below the song, in the order of [`Parts::panels`].
/// The words are there only while they show, so that they take no room from the tools.
const TABS: [&str; 5] = ["Notes", "Sound", "Mixer", "Score", "Words"];
/// As they are while the chosen track holds sound, which has no notes.
const SOUND_TABS: [&str; 5] = ["Wave", "Sound", "Mixer", "Score", "Words"];
const NOTES: usize = 0;
const SOUND: usize = 1;
const MIXER: usize = 2;
const SCORE: usize = 3;
const WORDS: usize = 4;
/// The pitch and velocity that let a new preset be heard. This is middle C.
const TRY_SOUND: (u8, u8) = (60, 100);
/// How often to look for news from the sound device.
const CHECK_SOUND: Duration = Duration::from_millis(500);
/// How often to look at an export, so that its progress moves.
const CHECK_EXPORT: Duration = Duration::from_millis(100);
/// How often to read levels for the Mixer while the song is stopped.
const CHECK_LEVELS: Duration = Duration::from_millis(100);
/// How often to look for sounds that are ready.
const CHECK_SOUNDS: Duration = Duration::from_millis(30);
/// How long to say that an export worked.
const EXPORTED_TIME: Duration = Duration::from_secs(10);

/// When the studio next needs attention, if nothing else happens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wake {
    Never,
    /// Call [`Studio::update`] after this long.
    After(Duration),
    /// Something is moving, so update and draw with every frame.
    NextFrame,
}

struct Ids {
    /// The strip at the left edge.
    rail: WidgetId,
    instruments: WidgetId,
    /// The song's name, and what to do with its file.
    song_menu: WidgetId,
    play: WidgetId,
    record: WidgetId,
    /// How long Record goes on.
    record_menu: WidgetId,
    /// Shows that the song plays slower, and puts it back.
    slow: WidgetId,
    /// The speeds to practise at, beside the tempo.
    speed_menu: WidgetId,
    /// Turns rubbing out on and off.
    rub: WidgetId,
    keep: WidgetId,
    position: WidgetId,
    position_field: WidgetId,
    time: WidgetId,
    undo: WidgetId,
    redo: WidgetId,
    export: WidgetId,
    export_menu: WidgetId,
    tempo: WidgetId,
    /// The menu of the key.
    key: WidgetId,
    /// Turns the metronome on and off.
    click: WidgetId,
    /// The count-in, and how the metronome clicks.
    click_menu: WidgetId,
    song: WidgetId,
    divider: WidgetId,
    tabs: WidgetId,
    /// What the Wave tab shows, and its button.
    wave: WidgetId,
    find_file: WidgetId,
    /// Whether the chosen track holds sound, so that the first tab shows it.
    holds_sound: bool,
    /// Chooses the grid for notes.
    length: WidgetId,
    /// Where the field takes its place, to type any length.
    length_slot: WidgetId,
    length_field: WidgetId,
    grid: WidgetId,
    steps: WidgetId,
    /// All the note rows, or only those in use. Not for drums.
    rows: WidgetId,
    draw: WidgetId,
    snap: WidgetId,
    /// Chooses what shows below the grid.
    lane: WidgetId,
    /// Turns the loop on and off, above the list of tracks.
    turn_loop: WidgetId,
    quantise: WidgetId,
    /// Opens the Reshape panel.
    reshape: WidgetId,
    /// The button that opens the Choose notes panel.
    choose_notes: WidgetId,
    /// The button that shows other parts.
    others: WidgetId,
    /// What can be done with the chosen notes.
    note_menu: WidgetId,
    /// The menu of what was right-clicked.
    context: WidgetId,
    /// Beside the news of an export.
    share: WidgetId,
    share_menu: WidgetId,
    expand: WidgetId,
    /// Gives the section that shows a window of its own.
    own_window: WidgetId,
    /// Holds the grid and the keys.
    notes: WidgetId,
    roll: WidgetId,
    keys: WidgetId,
    /// The button that shows and hides the keys.
    show_keys: WidgetId,
    sound: Panel,
    mixer: Panel,
    score: WidgetId,
    words: Panel,
    words_full: WidgetId,
    status: WidgetId,
    start_empty: WidgetId,
    /// Chooses the sound output.
    output: WidgetId,
    /// Opens the box that finds actions.
    find: WidgetId,
    finder: WidgetId,
    bars_box: WidgetId,
    bars_fields: [WidgetId; 2],
    /// The box of Send feedback.
    feedback: WidgetId,
    /// The window of the sounds in the song.
    sounds: WidgetId,
    /// The card of the welcome and the tour.
    guide: Guide,
    /// The window of sound packs.
    packs: WidgetId,
    /// The box of Song details.
    details: WidgetId,
    /// The window of connected knobs and buttons.
    links: WidgetId,
    check: WidgetId,
}

impl Ids {
    /// Where each widget goes.
    fn parts(&self) -> Parts {
        let item = |id, width, gap| BarItem { id, width, gap };
        Parts {
            rail: self.rail,
            instruments: self.instruments,
            song_menu: self.song_menu,
            bar_gives_way: self.rub,
            slow: self.slow,
            speed_menu: self.speed_menu,
            middle: vec![
                item(self.play, ICON_BUTTON_WIDTH, ICON_GAP),
                item(self.record, ICON_BUTTON_WIDTH, ICON_GAP),
                item(self.record_menu, CLICK_MENU_WIDTH, ICON_GAP),
                item(self.rub, ICON_BUTTON_WIDTH, ICON_GAP),
                item(self.keep, ICON_BUTTON_WIDTH, KEEP_GAP),
                item(self.position, POSITION_WIDTH, KEEP_GAP),
                item(self.tempo, TEMPO_WIDTH, ICON_GAP),
                item(self.slow, SLOW_WIDTH, ICON_GAP),
                item(self.speed_menu, CLICK_MENU_WIDTH, GAP),
            ],
            position: self.position,
            time: item(self.time, TIME_WIDTH, KEEP_GAP),
            key: item(self.key, KEY_WIDTH, ICON_GAP),
            right: vec![
                item(self.click, ICON_BUTTON_WIDTH, ICON_GAP),
                item(self.click_menu, CLICK_MENU_WIDTH, ICON_GAP),
                item(self.undo, ICON_BUTTON_WIDTH, ICON_GAP),
                item(self.redo, ICON_BUTTON_WIDTH, ICON_GAP),
                item(self.export, ICON_BUTTON_WIDTH, ICON_GAP),
                item(self.export_menu, CLICK_MENU_WIDTH, ICON_GAP),
                item(self.find, ICON_BUTTON_WIDTH, ICON_GAP),
            ],
            song: self.song,
            divider: self.divider,
            tabs: self.tabs,
            expand: self.expand,
            panels: vec![
                Panel {
                    id: self.notes,
                    focus: if self.holds_sound {
                        self.wave
                    } else {
                        self.roll
                    },
                    // None of them means anything for sound.
                    tools: if self.holds_sound {
                        Vec::new()
                    } else {
                        vec![
                            item(self.steps, STEPS_WIDTH, BUTTON_GAP),
                            item(self.rows, ROWS_WIDTH, BUTTON_GAP),
                            item(self.length_slot, LENGTH_WIDTH, BUTTON_GAP),
                            item(self.grid, GRID_WIDTH, BUTTON_GAP),
                            item(self.draw, ICON_BUTTON_WIDTH, BUTTON_GAP),
                            item(self.snap, ICON_BUTTON_WIDTH, BUTTON_GAP),
                            item(self.lane, LANE_WIDTH, BUTTON_GAP),
                            item(self.quantise, QUANTISE_WIDTH, BUTTON_GAP),
                            item(self.reshape, RESHAPE_WIDTH, BUTTON_GAP),
                            item(self.choose_notes, CHOOSE_WIDTH, BUTTON_GAP),
                            item(self.others, OTHERS_WIDTH, BUTTON_GAP),
                            item(self.note_menu, ICON_BUTTON_WIDTH, GAP),
                        ]
                    },
                },
                self.sound.clone(),
                self.mixer.clone(),
                Panel {
                    id: self.score,
                    focus: self.score,
                    tools: Vec::new(),
                },
                self.words.clone(),
            ],
            gives_way: self.lane,
            folding_tools: [
                self.others,
                self.choose_notes,
                self.rows,
                self.steps,
                self.reshape,
                self.quantise,
            ],
            own_window: item(self.own_window, ICON_BUTTON_WIDTH, GAP),
            show_keys: self.show_keys,
            status: self.status,
            context: self.context,
            share: self.share,
            share_menu: self.share_menu,
            start_empty: self.start_empty,
            output: self.output,
            export_menu: self.export_menu,
            bars_box: self.bars_box,
            finder: self.finder,
            feedback: self.feedback,
            sounds: self.sounds,
            guide: self.guide.card,
            packs: self.packs,
            details: self.details,
            links: self.links,
            check: self.check,
            words_full: self.words_full,
        }
    }
}

pub struct Studio<O> {
    tree: Tree,
    ids: Ids,
    /// The theme chosen, and whether it follows the Mac.
    chosen_theme: theme_file::Saved,
    /// The Mac is dark, as far as the window has said.
    mac_is_dark: bool,
    /// Where the theme is remembered, if anywhere.
    folder: Option<PathBuf>,
    /// How large everything in the window is.
    zoom: Zoom,
    windows: Windows,
    clipboard: Box<dyn Clipboard>,
    /// Why copying or pasting last failed, until the next key or click.
    clipboard_error: Option<String>,
    /// Why the last edit to the notes did not do all that was asked, until the next key or
    /// click.
    note_message: Option<String>,
    /// Scrolling over a dial turns it.
    scroll_turns: bool,
    /// Shift is down.
    shift: bool,
    /// The undo step of the pitches that keys have given to the chosen notes.
    pitch_step: Option<StepId>,
    /// What the status line calls the notes that are played.
    played_name: played_name::PlayedName,
    /// A clip for each file that is being read for the timeline.
    reading_clips: Vec<crate::drop::Sign>,
    /// Whether choosing another key moves the notes too. It is not saved, and is off each
    /// time the app opens.
    moves_with_key: bool,
    /// Set while only the chosen notes play, with where that ends.
    plays_chosen_until: Option<i64>,
    /// Playing in key, and chords with one key.
    playing: in_key::KeyPlaying,
    /// The same, for the thread that listens to keyboards.
    plays: std::sync::Arc<crate::midi::Shared>,
    /// The song or the chosen part has changed since low notes were last looked at.
    crowding_stale: bool,
    /// Score does not have the song as it is now. It gets it when it shows.
    score_stale: bool,
    /// Where the pointer is, while it is in the window.
    pointer_at: Option<[f32; 2]>,
    /// What moves on the pictures of the filters.
    live_sound: LiveSound,
    /// See [`take_input_method_reset`](Self::take_input_method_reset).
    resets_input_method: bool,
    /// The pointer's shape as last told to the window.
    pointer_shape: PointerShape,
    /// The chosen clip's times and whether they can change, as the length button last
    /// showed them.
    shown_length: Option<(Option<ClipTimes>, bool, Option<&'static str>)>,
    typing_length: Option<typed_length::Typing>,
    going: Option<Going>,
    history: History,
    /// The undo step for the notes that a held key is changing.
    note_step: Option<StepId>,
    /// The point of an equaliser whose width was just scrolled. More scrolling there goes on
    /// with the same undo step.
    scrolled_point: Option<(DeviceId, usize)>,
    /// The equaliser whose chosen point gets the keyboard once the song shows.
    point_to_focus: Option<DeviceId>,
    /// The same for the clips.
    clip_step: Option<StepId>,
    /// The effects that were copied. They belong to the song, and go when it does.
    copied_effects: Vec<Effect>,
    /// A card that is held over another track.
    effect_drag: Option<effect_drag::Held>,
    /// An effect that is dragged by its name in the Mixer.
    mixer_drag: Option<mixer_effects::Held>,
    check_window: CheckWindow,
    checking: Option<checking::Checking>,
    /// Where the song first went over full level when it was last played.
    over_at: Option<i64>,
    /// The songs whose muted tracks are not mentioned before an export.
    unmentioned: Vec<String>,
    /// Whether Option is held, which makes a dragged effect a copy, and a press of solo
    /// or mute act on all the others.
    option_held: bool,
    /// The clips that were cut or copied. They stay when another song opens.
    copied: Vec<arrange::Copied>,
    /// The drum pad that was copied.
    copied_pad: Option<pads::CopiedPad>,
    /// How many songs have been opened after the first, so that a copy says which it is from.
    song_number: u64,
    /// The pointer's button is down, so there may be a drag.
    pressed: bool,
    files: Files,
    /// The MIDI keyboards. This is dropped before the sound that they play.
    keyboards: Keyboards,
    /// The keyboard that each track of the song has chosen, and of which song that is.
    played_by: crate::played_by::Choices,
    played_song: fq_format::SongId,
    /// The touch of MIDI keyboards, and the knobs on them.
    from_keyboard: knobs::FromKeyboard,
    sound: Sound<O>,
    /// The speakers and headphones, and which of them was chosen.
    outputs: Outputs,
    /// Nothing was playing when the screen was last made to agree with the sound.
    quiet: bool,
    /// The last event was Escape, and it stopped the phrase of a sound.
    phrase_escaped: bool,
    sound_panel: SoundPanel,
    /// The pad whose name is in the field of its card.
    named_pad: Option<fq_model::PadId>,
    /// A control of a pad was turned, so it plays once the turning is over.
    pad_turned: bool,
    instruments: Instruments,
    /// The packs of recorded instruments.
    packs: Library,
    pack_window: PackWindow,
    sounds_window: SoundsWindow,
    /// What the window of sounds lists, in its order.
    sounds_listed: Vec<Used>,
    /// The file that is being typed about, and the undo step that the typing is in.
    sound_typing: Option<(String, StepId)>,
    /// Had the keyboard before the window of sounds opened.
    sounds_back: Option<WidgetId>,
    links_window: LinksWindow,
    /// The instrument that is being copied into the song.
    coming: Option<packs::Coming>,
    packs_token: u64,
    /// The instrument to let be heard once it has been read.
    try_once_read: Option<fq_devices::presets::PresetId>,
    rail: Rail,
    browser: browser::Browser,
    /// The searches that are kept, and what is being done with one.
    searches: kept::Searches,
    /// The sound that new synth tracks start with, if one was chosen.
    new_sound: Option<NewSound>,
    /// The sound that is being dragged from the panel, and where it would land.
    dragged: Option<panel::Dragged>,
    /// The sounds that are being tried on a track.
    trying: Option<panel::Trying>,
    /// The Reshape panel's widgets, and what it is doing.
    reshape: reshape_panel::Widgets,
    info: info_line::Info,
    choose: choose_panel::Widgets,
    choosing: choosing::Choosing,
    /// Whether the buttons that open it and show other parts are usable and lit.
    shows_choose: [bool; 4],
    reshaping: Reshaping,
    tracks: Tracks,
    mixer: Mixer,
    words: words::Words,
    /// The tracks to hear instead of all. It is no part of the song.
    solo: BTreeSet<TrackId>,
    /// What the last press with Option changed.
    before: Option<soloing::Before>,
    live: Live,
    /// Reads sound files, and has every sound that is ready.
    loader: Loader,
    /// The files that are over the window.
    hovering: Option<dropping::Hovering>,
    /// A song to export once its sounds are ready, and where to.
    export_wait: Option<(Wait, parts::Waiting)>,
    export_options: export_options::Options,
    /// The name of the file, if the export that waits or runs is of a track or parts.
    making: Option<String>,
    /// What cannot be heard in the export that runs or ended last.
    export_silent: Vec<dropping::Silent>,
    /// Present while an export runs.
    export: Option<Export>,
    /// How the last export ended, until the user can be told.
    export_ended: Option<Ended>,
    /// Says that an export worked, and when to stop saying so.
    exported: Option<(String, Instant)>,
    /// What a test says the time is.
    #[cfg(test)]
    pretend_time: Option<Instant>,
    /// Whether the button is Stop.
    shows_playing: bool,
    /// Whether the button is red.
    /// Whether the record button says Stop, and whether it is lit.
    shows_recording: (bool, bool, bool),
    /// When the light of a recording that waits began to pulse.
    pulse_began: Instant,
    /// Whether the Rub out button is lit, and whether it can be pressed.
    shows_rubbing: (bool, bool),
    /// How many bars Record goes on for, or 0 for until it is pressed again.
    record_bars: u8,
    /// Keeps the Mac awake while recording.
    recording_awake: Option<awake::Hold>,
    /// What the menu beside the tempo and the button after it show, and whether the slower
    /// speeds can be chosen.
    shows_speed: (u8, bool),
    shows_keep: bool,
    /// Whether the loop's button is lit.
    shows_loop: bool,
    /// Whether the export button is Cancel.
    shows_exporting: bool,
    /// Whether there is anything to quantise.
    can_quantise: bool,
    /// Whether there is anything to reshape, and whether the panel is open.
    can_reshape: (bool, bool),
    /// Whether the roll is for drums, shows steps, draws and snaps, as the tools say.
    shown_tools: Option<[bool; 4]>,
    /// The panel gets the keyboard once it has been laid out.
    to_panel: bool,
    /// Says which track has an instrument that this version does not have.
    unknown: Option<String>,
    shortcuts: Shortcuts,
    /// The panel of shortcuts that shows while Command is held.
    shortcut_panel: ShortcutPanel,
    /// Whether people turned that off.
    hides_held_shortcuts: bool,
    /// What may move by itself.
    motion: Motion,
    context: context::Context,
    finding: Finding,
    /// Whatever the box asks about someone's shortcuts.
    asking: Asking,
    /// Where those are kept. `None` if this program has no folder of its own.
    settings: Option<SettingsFile>,
    /// What went wrong with that file, until the next key or click outside the box.
    settings_message: Option<&'static str>,
    /// Had the keyboard before the box of Send feedback or Song details opened.
    box_back: Option<WidgetId>,
    /// What reads and writes pictures.
    codec: Codec,
    /// Whether Send feedback is offered. Tests of it turn this on.
    has_address: bool,
    /// An email to open, until the window takes it.
    mail: Option<String>,
    tour: tour::State,
    sharing: share::Sharing,
}

impl<O: Output> Studio<O> {
    /// `folder` is where this program keeps its own files, if it may.
    pub fn new(output: O, clipboard: impl Clipboard + 'static, folder: Option<&Path>) -> Self {
        // Before this run leaves anything in the folder.
        let tour = tour::State::new(folder);
        let (files, song) = Files::new(folder);
        let history = History::new(song);
        let song = history.song();
        let first = song.tracks().next();
        let first = first.expect("a song has at least one track").0;
        let (mut settings, mut chosen, mut damaged) = (None, Settings::default(), false);
        if let Some(folder) = folder {
            let file;
            (file, chosen, damaged) = SettingsFile::open(folder);
            settings = Some(file);
        }
        let shortcuts = Shortcuts::with(&chosen.shortcuts);
        let clicks = click_file::load(folder);
        let record_bars = record_file::load(folder);
        let mut tree = Tree::new(Shell::new());
        let chosen_theme = theme_file::load_saved(folder);
        tree.set_theme(chosen_theme.theme);
        tree.set_scroll_turns(scroll_file::load(folder));
        // Only a key brings it.
        tree.hide_ring();
        let root = tree.root();
        let (mut sound_panel, mut list) = (None, None);
        let mut mixer = None;
        let (mut words_panel, mut words) = (None, None);
        let mut instruments = None;
        let mut rail = None;
        let mut pack_window = None;
        let mut sounds_window = None;
        let mut links_window = None;
        let mut check_window = None;
        let panel_file::Left {
            open,
            width: panel_width,
            files: files_tab,
            volume: preview_volume,
            in_time,
            on_track,
            fit_key,
            folded,
        } = panel_file::load(folder);
        let notes;
        let turn_loop;
        let show_keys = keys_button(&shortcuts);
        let reshape_widgets;
        let info;
        let choose_widgets;
        // This is the order for the Tab key.
        let length_slot;
        let wave;
        let position_slot;
        let bars;
        let ids = Ids {
            rail: { rail.insert(Rail::add(&mut tree, root)).id() },
            song_menu: tree.add(root, SongMenu::new()),
            play: tree.add(root, play_button(false, &shortcuts)),
            record: tree.add(root, record_button(false, false, false, &shortcuts)),
            record_menu: tree.add(root, record_menu(record_bars)),
            rub: tree.add(root, rub_button(false, false, &shortcuts)),
            keep: tree.add(root, keep_button(false, &shortcuts)),
            position: {
                position_slot = tree.add(root, Position::new(position_text(None)));
                position_slot
            },
            position_field: tree.add(position_slot, TextField::new("Go to", "17").bare().snug()),
            time: tree.add(root, Label::new("0:00")),
            tempo: tree.add(root, tempo_field(song)),
            slow: tree.add(root, slow_button(100)),
            speed_menu: tree.add(root, speed_menu(100, true)),
            key: tree.add(root, key_button()),
            click: tree.add(root, click_button(false, &shortcuts)),
            click_menu: tree.add(root, click_menu(clicks, song.swing())),
            undo: tree.add(root, undo_button(&shortcuts)),
            redo: tree.add(root, redo_button(&shortcuts)),
            export: tree.add(root, export_button(false, &shortcuts)),
            export_menu: tree.add(root, export_menu()),
            find: tree.add(root, find_button(&shortcuts)),
            instruments: { instruments.insert(Instruments::new(&mut tree, root)).id() },
            song: {
                let button = loop_button(song.loop_range().on, &shortcuts);
                let list = list.insert(TrackList::new(&mut tree, root, button));
                turn_loop = list.turn_loop();
                list.id()
            },
            turn_loop,
            divider: tree.add(root, Divider::default()),
            tabs: tree.add(root, Tabs::new("Panel", &TABS[..WORDS]).height(shell::TABS)),
            steps: tree.add(root, steps_button(false, &shortcuts)),
            rows: tree.add(root, rows_button()),
            length_slot: {
                length_slot = tree.add(root, LengthSlot::default());
                length_slot
            },
            length: tree.add(length_slot, length_button()),
            length_field: tree.add(length_slot, TextField::new("Length", "2.3.0").bare()),
            grid: tree.add(root, grid_button(GridSize::default())),
            draw: tree.add(root, draw_button(false, &shortcuts)),
            snap: tree.add(root, snap_button(true, &shortcuts)),
            lane: tree.add(root, lane_button()),
            quantise: tree.add(root, quantise_button(false, &shortcuts)),
            reshape: tree.add(root, reshape_button(false)),
            choose_notes: tree.add(root, choose_button(false)),
            others: tree.add(root, others_button(false, false)),
            note_menu: {
                let mut items = note_items(
                    [false; 2],
                    [true, false, false],
                    (false, false),
                    |_| false,
                    &shortcuts,
                );
                items.extend(timing_items(None, false, &shortcuts));
                items.extend(touch_items(Touch::default(), &shortcuts));
                items.extend(link_items(&shortcuts));
                let menu = more_menu(items);
                let about = "Copy, paste and other things to do with the chosen notes.";
                tree.add(root, menu.about(about))
            },
            own_window: tree.add(root, own_window_button(NOTES, &shortcuts)),
            expand: tree.add(root, expand_button(false, &shortcuts)),
            notes: {
                notes = tree.add(root, NotesPanel::default());
                notes
            },
            roll: tree.add(notes, PianoRoll::new(song, first, None)),
            keys: {
                let keys = tree.add(notes, Keys::new());
                reshape_widgets = reshape_panel::Widgets::new(&mut tree, notes);
                choose_widgets = Self::choose_widgets(&mut tree, notes);
                info = info_line::Info::new(&mut tree, notes);
                wave = WaveView::add(&mut tree, notes);
                keys
            },
            wave: wave.0,
            find_file: wave.1,
            holds_sound: false,
            sound: {
                let panel = SoundPanel::new(&mut tree, root, song, first);
                sound_panel.insert(panel).panel()
            },
            mixer: mixer.insert(Mixer::new(&mut tree, root)).panel(),
            score: tree.add(root, Score::new(song)),
            words: {
                let panel = *words_panel.insert(words::add_panel(&mut tree, root));
                Panel {
                    id: panel[0],
                    focus: panel[0],
                    tools: Vec::new(),
                }
            },
            show_keys: tree.add(root, show_keys),
            context: tree.add(root, MenuButton::at_pointer("Right-click menu")),
            status: tree.add(root, Label::new("")),
            share: tree.add(root, Button::new("Share").width(SHARE_WIDTH)),
            share_menu: tree.add(root, MenuButton::at_pointer("Share")),
            start_empty: tree.add(root, Button::new("Start empty").width(START_EMPTY_WIDTH)),
            output: tree.add(root, output_button()),
            bars_box: {
                bars = export_options::BarsBox::add(&mut tree, root);
                bars.0
            },
            bars_fields: bars.1,
            // Above everything but the boxes that cover it.
            guide: Guide::add(&mut tree, root, "End the tour"),
            // Last, so that it is on top of everything.
            finder: tree.add(root, actions::finder()),
            packs: pack_window.insert(PackWindow::new(&mut tree, root)).id(),
            sounds: sounds_window
                .insert(SoundsWindow::new(&mut tree, root))
                .id(),
            links: links_window.insert(LinksWindow::new(&mut tree, root)).id(),
            check: check_window.insert(CheckWindow::new(&mut tree, root)).id(),
            feedback: tree.add(root, feedback::feedback_box()),
            details: tree.add(root, DetailsBox::new()),
            words_full: {
                let panel = words_panel.expect("the panel was just added");
                let added = words.insert(words::Words::new(&mut tree, root, panel));
                added.full
            },
        };
        let shell = tree.get_mut::<Shell>(root);
        let shell = shell.expect("the root is the shell");
        shell.set_parts(ids.parts());
        shell.set_instruments_open(open);
        shell.set_instruments_width(panel_width);
        let sound_panel = sound_panel.expect("the panel was just added");
        let mut list = list.expect("the list was just added");
        list.show(&mut tree, song, first);
        let tracks = Tracks::new(list, song, first, files.song_id());
        let mixer = mixer.expect("the mixer was just added");
        let song_loops = song.loop_range().on;
        let mut studio = Self {
            tree,
            ids,
            chosen_theme,
            mac_is_dark: true,
            folder: folder.map(Path::to_path_buf),
            clipboard: Box::new(clipboard),
            clipboard_error: None,
            note_message: None,
            scroll_turns: scroll_file::load(folder),
            shift: false,
            pitch_step: None,
            played_name: played_name::PlayedName::load(folder),
            reading_clips: Vec::new(),
            moves_with_key: false,
            plays_chosen_until: None,
            playing: in_key::KeyPlaying::default(),
            plays: Default::default(),
            crowding_stale: true,
            score_stale: true,
            pointer_at: None,
            live_sound: LiveSound::default(),
            zoom: Zoom::load(folder, crate::SMALLEST_WINDOW),
            windows: Windows::default(),
            resets_input_method: false,
            pointer_shape: PointerShape::Usual,
            shown_length: None,
            typing_length: None,
            going: None,
            history,
            note_step: None,
            scrolled_point: None,
            point_to_focus: None,
            clip_step: None,
            copied_effects: Vec::new(),
            effect_drag: None,
            mixer_drag: None,
            check_window: check_window.expect("the window was just added"),
            checking: None,
            over_at: None,
            unmentioned: muted_file::load(folder),
            option_held: false,
            copied: Vec::new(),
            copied_pad: None,
            song_number: 0,
            pressed: false,
            played_song: files.song_id(),
            files,
            keyboards: Keyboards::default(),
            played_by: Default::default(),
            from_keyboard: knobs::FromKeyboard::load(folder),
            sound: Sound::new(output),
            outputs: Outputs::new(folder),
            quiet: true,
            phrase_escaped: false,
            sound_panel,
            named_pad: None,
            pad_turned: false,
            instruments: instruments.expect("the panel was just added"),
            packs: Library::new(),
            pack_window: pack_window.expect("the window was just added"),
            sounds_window: sounds_window.expect("the window was just added"),
            sounds_listed: Vec::new(),
            sound_typing: None,
            sounds_back: None,
            links_window: links_window.expect("the window was just added"),
            coming: None,
            packs_token: 0,
            try_once_read: None,
            rail: rail.expect("the rail was just added"),
            browser: browser::Browser::new(folder),
            searches: kept::Searches::load(folder),
            new_sound: new_sound_file::load(folder),
            dragged: None,
            trying: None,
            reshape: reshape_widgets,
            choose: choose_widgets,
            choosing: choosing::Choosing::default(),
            shows_choose: [false; 4],
            info,
            reshaping: Reshaping::default(),
            tracks,
            mixer,
            words: words.expect("the words were just added"),
            solo: BTreeSet::new(),
            before: None,
            live: Live::default(),
            loader: Loader::new(),
            hovering: None,
            export_wait: None,
            export_options: Default::default(),
            making: None,
            export_silent: Vec::new(),
            export: None,
            export_ended: None,
            exported: None,
            #[cfg(test)]
            pretend_time: None,
            shows_playing: false,
            shows_recording: (false, false, false),
            pulse_began: Instant::now(),
            shows_rubbing: (false, false),
            record_bars,
            recording_awake: None,
            shows_speed: (100, true),
            shows_keep: false,
            shows_loop: song_loops,
            shows_exporting: false,
            can_quantise: false,
            can_reshape: (false, false),
            shown_tools: None,
            to_panel: true,
            unknown: None,
            shortcuts,
            shortcut_panel: ShortcutPanel::default(),
            hides_held_shortcuts: chosen.hides_held_shortcuts,
            motion: Motion::Off,
            context: context::Context::default(),
            finding: Finding::default(),
            asking: Asking::default(),
            settings,
            settings_message: damaged.then_some(shortcuts::DAMAGED),
            box_back: None,
            codec: Codec::default(),
            has_address: crate::feedback::has_address(),
            mail: None,
            tour,
            sharing: share::Sharing::default(),
        };
        if files_tab {
            let tab = crate::instruments::FILES_TAB;
            studio.instruments.show_tab(&mut studio.tree, tab);
        }
        studio.instruments.set_folded(&mut studio.tree, folded);
        studio.show_rail_keys();
        // Before anything can open the device, so that the first sound is right.
        studio.sound.choose(studio.outputs.chosen());
        let frames = steadiness::load(folder);
        studio.sound.set_frames(frames, studio.history.song());
        if let Some(db) = preview_volume {
            studio
                .sound
                .set_file_volume(db.clamp(fq_model::TrackInfo::SILENT_DB, 0.0));
        }
        let db = studio.sound.file_volume();
        studio.instruments.set_volume(&mut studio.tree, db);
        studio.hear_files(in_time, on_track);
        studio.browser.fit_key = fit_key;
        studio.sound.set_clicks(clicks, studio.history.song());
        let by_place = click_loudness::load(folder);
        studio.keys().go_by_place(by_place);
        let marks = crowded::load(folder);
        studio.roll().set_marks_crowded(marks);
        studio.load_heights();
        studio.load_played_by();
        studio.start_browser();
        studio.show_searches();
        studio.show_new_sound();
        studio.show_song();
        studio.refresh();
        studio
    }

    pub fn is_playing(&self) -> bool {
        self.sound.is_playing()
    }

    pub fn theme(&self) -> Theme {
        self.tree.theme()
    }

    /// Changes every colour, and remembers that. Draw again afterwards.
    fn choose_theme(&mut self, theme: Theme) {
        self.chosen_theme.theme = theme;
        self.chosen_theme.follows = false;
        if theme.is_dark() {
            self.chosen_theme.dark = theme;
        }
        self.tree.set_theme(theme);
        theme_file::save_saved(self.folder.as_deref(), self.chosen_theme);
    }

    /// Whether the app turns light and dark with the Mac. The window must not be told its
    /// appearance then, or it would only say that back.
    pub fn follows_mac(&self) -> bool {
        self.chosen_theme.follows
    }

    /// The window says whether the Mac is dark. Returns whether to draw again.
    pub fn set_mac_dark(&mut self, dark: bool) -> bool {
        self.mac_is_dark = dark;
        self.follows_mac() && self.show_theme()
    }

    fn match_mac(&mut self) {
        self.chosen_theme.follows = true;
        self.chosen_theme.theme = self.chosen_theme.dark;
        theme_file::save_saved(self.folder.as_deref(), self.chosen_theme);
        self.show_theme();
    }

    /// Takes the theme that suits the Mac. Returns whether that is a change.
    fn show_theme(&mut self) -> bool {
        let theme = if self.mac_is_dark {
            self.chosen_theme.dark
        } else {
            Theme::Light
        };
        let changed = self.tree.theme() != theme;
        self.tree.set_theme(theme);
        changed
    }

    /// Whether scrolling turns dials, and remembers that.
    fn toggle_scroll_turns(&mut self) {
        self.scroll_turns = !self.scroll_turns;
        self.tree.set_scroll_turns(self.scroll_turns);
        scroll_file::save(self.folder.as_deref(), self.scroll_turns);
    }

    /// Where the scrolling that comes next is from.
    pub fn set_scroll_source(&mut self, source: ScrollSource) {
        self.tree.set_scroll_source(source);
    }

    /// How much to enlarge everything in a window of this many of the system's points.
    /// The window is then laid out that many times smaller.
    pub fn zoom_for(&mut self, window: Size) -> f32 {
        self.zoom.fit(window)
    }

    /// Makes everything in the window bigger or smaller, and remembers that.
    fn zoom_window(&mut self, action: ActionId) {
        let zoomed = match action {
            ActionId::WindowZoomIn => self.zoom.closer(),
            ActionId::WindowZoomOut => self.zoom.further(),
            _ => self.zoom.reset(),
        };
        if zoomed {
            self.zoom.save(self.folder.as_deref());
        } else if action == ActionId::WindowZoomIn {
            self.note_message = Some(self.zoom.why_not_closer().into());
        }
    }

    pub fn sound_stats(&self) -> StreamStats {
        self.sound.stats()
    }

    pub fn set_window_active(&mut self, active: bool) {
        self.tree.set_window_active(active);
        self.window_changed(active);
        if !active {
            self.shortcut_panel.dismiss();
        }
        if active {
            self.look_for_new_instruments();
            self.files.look_for_recent();
            self.show_recent_in_finder();
        }
    }

    /// Slides the tracks and cards that the last change moved.
    fn follow_moves(&mut self) {
        let song = self.files.song_id();
        self.tracks.list.follow(&mut self.tree, song);
        let shown = self.shell_ref().panel().map(|panel| panel.id);
        let is_shown = shown == Some(self.ids.sound.id);
        self.sound_panel
            .follow(&mut self.tree, is_shown.then_some(song));
    }

    /// What may move by itself. Nothing does until this is called.
    pub fn set_motion(&mut self, motion: Motion) {
        self.tree.set_motion(motion);
        self.motion = motion;
        let at_once = motion == Motion::Off;
        self.tracks.list.timeline().set_at_once(at_once);
        self.roll().set_at_once(at_once);
        self.score().set_motion(motion);
        self.tracks.list.timeline().set_motion(motion);
        self.roll().set_motion(motion);
    }

    /// The time that the next frame shows.
    pub fn set_time(&mut self, now: Instant) {
        self.tree.set_time(now);
        self.shell().set_time(now);
    }

    /// Leaves room for buttons that the system draws over the top left corner.
    pub fn set_window_buttons(&mut self, width: f32) {
        self.shell().set_window_buttons(width);
    }

    /// Whether pressing here should move the window: an empty part of the top
    /// bar, while nothing else is being dragged.
    pub fn moves_window(&self, point: [f32; 2]) -> bool {
        let empty = [self.tree.root(), self.ids.position, self.ids.time];
        let hit = self.tree.hit_test(point);
        point[1] < BAR_HEIGHT
            && !self.tree.is_dragging()
            && hit.is_some_and(|id| empty.contains(&id))
    }

    pub fn layout(&mut self, size: Size, text: &mut TextSystem) {
        // Once for each frame, however far a control was turned.
        self.apply_reshape();
        self.show_reshape();
        self.show_info(text);
        self.show_choose();
        // A sound that has just come in may have chosen another pad.
        self.show_pad_name(text);
        self.show_score();
        self.tree.layout(size, text);
        if self.show_note_actions()
            | self.show_song_menu()
            | self.show_grid()
            | self.show_key()
            | self.show_key_play()
        {
            // The menus have to shape their new items.
            self.tree.layout(size, text);
        }
        if self.settle_tracks(text) {
            // The list may have scrolled.
            self.tree.layout(size, text);
        }
        if self.settle_files(text) {
            self.tree.layout(size, text);
        }
        self.follow_moves();
        self.focus_browser(text);
        self.focus_context(text);
        self.focus_share(text);
        self.show_drop(text);
        self.place_held_shortcuts(size, text);
        self.settle_tour(size, text);
        self.show_reading(text);
        // Something with the keyboard may have been hidden, such as a button
        // that no longer fits.
        let to_panel = std::mem::take(&mut self.to_panel) || self.tree.focused().is_none();
        // While the tour shows, its card has the keyboard instead.
        let keyboard = self.tour_keyboard(to_panel);
        let keyboard = keyboard.or_else(|| {
            let panel = self.front_panel().filter(|_| to_panel);
            panel.map(|panel| panel.focus)
        });
        if let Some(keyboard) = keyboard {
            let mut services = Services {
                text,
                clipboard: &mut *self.clipboard,
            };
            self.tree.focus(keyboard, &mut services);
        }
        // An action from one window can start typing in another.
        self.follow_text_window();
    }

    /// Draws everything. Returns where the caret is, if something takes text.
    pub fn paint(&self, scene: &mut Scene) -> Option<Rect> {
        let caret = self.tree.paint(scene);
        self.paint_drop(scene);
        self.paint_effect_drag(scene);
        self.paint_mixer_drag(scene);
        self.shortcut_panel.paint(self.tree.theme(), scene);
        caret
    }

    /// Whether the window must tell the input method to forget its text, since
    /// this was last asked. See [`Outcome::reset_input_method`].
    pub fn take_input_method_reset(&mut self) -> bool {
        std::mem::take(&mut self.resets_input_method)
    }

    /// Handles input. Returns whether to draw again.
    pub fn event(&mut self, event: &Event, text: &mut TextSystem) -> bool {
        // First, so that a shortcut that is pressed takes the panel away and still works.
        let went = self.shortcut_panel.follow(event);
        self.handle_event(event, text) || went
    }

    fn handle_event(&mut self, event: &Event, text: &mut TextSystem) -> bool {
        match *event {
            Event::PointerMove { point } => self.pointer_at = Some(point),
            Event::PointerLeave => self.pointer_at = None,
            _ => {}
        }
        let now = self.playing_time();
        self.tree.set_clock(now);
        // A dial of several pads measures a drag from where it began.
        if matches!(
            event,
            Event::PointerDown { .. } | Event::PointerUp { .. } | Event::PointerCancel
        ) || matches!(event, Event::KeyDown { .. } if !self.pressed)
        {
            self.sound_panel.forget_start();
        }
        if self.waits_for_answer() && windows::is_new_input(event) {
            // Whoever clicks or types here may not have seen the question.
            self.bring_main();
            return false;
        }
        if let Some(redraw) = self.tour_takes(event, text) {
            return redraw;
        }
        // First, so that Undo and Save know about the notes played until now.
        let added = self.follow_playing();
        let said = self.finder().question().is_some();
        if self.answers_question(event) {
            self.live.note_use(event, true);
            self.record();
            self.refresh();
            return true;
        }
        let escaped = matches!(
            event,
            Event::KeyDown {
                key: Key::Escape,
                repeat: false,
                ..
            }
        );
        if escaped && self.from_keyboard.is_waiting() {
            // Only the wait for a knob ends.
            self.from_keyboard.stop_waiting();
            self.refresh();
            return true;
        }
        // Whatever else Escape does, except closing the menu of a sound.
        self.phrase_escaped = escaped && !self.context.is_about_a_sound() && self.stop_phrase();
        if self.follow_try(event) {
            self.live.note_use(event, true);
            self.record();
            self.refresh();
            return true;
        }
        // Escape switches "Pitch from keys" off, and does no more.
        if escaped && self.stop_pitching() {
            self.live.note_use(event, true);
            self.refresh();
            return true;
        }
        // Escape in the Files tab stops the file that is heard, and does no more.
        let in_files = [
            self.instruments.files(),
            self.instruments.volume(),
            self.instruments.strip.menu(),
        ];
        if escaped
            && self.is_previewing()
            && self.tree.focused().is_some_and(|id| in_files.contains(&id))
        {
            self.silence();
            return true;
        }
        let option_changed = self.follow_option(event, text);
        // A held key carries on with the same undo step. So does a drag,
        // whatever else arrives before it ends, such as scrolling.
        let continues = matches!(
            event,
            Event::PointerMove { .. }
                | Event::PointerLeave
                | Event::ModifiersChanged(_)
                | Event::KeyDown { repeat: true, .. }
        );
        let down = matches!(event, Event::PointerDown { .. });
        // `follow_option` has seen to the pointer.
        match event {
            Event::KeyDown { modifiers, .. } => self.option_held = modifiers.word,
            Event::Access(_) => self.option_held = false,
            _ => {}
        }
        // What comes next must see what was last asked of the panel.
        if down || matches!(event, Event::KeyDown { .. }) {
            self.apply_reshape();
        }
        if self.is_enter_for_keep(event) {
            self.follow_reshape(reshape_panel::Asked::Keep);
            self.record();
            self.refresh();
            return true;
        }
        let scrolls = matches!(event, Event::Scroll { .. });
        if !(scrolls || continues) {
            self.scrolled_point = None;
        }
        let scrolls_on = scrolls && self.scrolled_point.is_some();
        if (down || !(continues || self.pressed || scrolls_on)) && !self.tracks.joins_volume(event)
        {
            self.history.end_step();
            self.note_step = None;
            self.clip_step = None;
            self.tracks.end_volume();
        }
        self.pressed |= down;
        self.follow_knob_wait(event);
        if matches!(event, Event::PointerCancel) && self.roll().is_dragging() {
            // It is about the drag that this ends.
            self.note_message = None;
        }
        self.leave_bars_box(event);
        if self.leaves_search(event, text) {
            return true;
        }
        let mut outcome = if self.is_space_for_play(event) || self.is_stop_all(event) {
            Outcome::default()
        } else {
            let mut services = Services {
                text,
                clipboard: &mut *self.clipboard,
            };
            self.tree.event(event, &mut services)
        };
        self.skip_other_tracks(event, &mut outcome, text);
        self.keep_tab_in_tour(event, text);
        // What the box said may be gone, even if nothing else changed.
        let changed = self.respond(event, outcome, text);
        self.name_places() || changed || added || said || option_changed
    }

    /// Whether these are the keys that stop all sound. A sound that howls cannot wait until a
    /// box or a menu is closed, so nothing else gets them.
    fn is_stop_all(&self, event: &Event) -> bool {
        let Event::KeyDown { key, modifiers, .. } = *event else {
            return false;
        };
        let keys = crate::actions::Keys::pressed(key, modifiers);
        keys.and_then(|keys| self.shortcuts.action(keys)) == Some(ActionId::StopAll)
    }

    /// Whether Space must play or stop, even if what has the keyboard would use it. After
    /// a click nothing shows what has the keyboard, so Space must not press it.
    fn is_space_for_play(&mut self, event: &Event) -> bool {
        let is_space = matches!(
            event,
            Event::KeyDown { key: Key::Space, modifiers, .. } if !modifiers.command
        );
        is_space
            && !self.tree.shows_ring()
            && self.tree.popup().is_none()
            && !self.tree.takes_text()
    }

    /// Does what the widgets asked for. Returns whether to draw again.
    fn respond(&mut self, event: &Event, outcome: Outcome, text: &mut TextSystem) -> bool {
        if matches!(event, Event::PointerDown { .. } | Event::KeyDown { .. }) {
            self.sound.stay_ready(self.history.song());
            self.clipboard_error = None;
            self.note_message = None;
            if !self.shell().is_finder_open() {
                self.settings_message = None;
            }
        }
        if outcome.error.is_some() {
            self.clipboard_error = outcome.error;
        }
        self.resets_input_method |= outcome.reset_input_method;
        self.live.note_use(event, outcome.used);
        let mut redraw = outcome.redraw;
        self.follow_renaming(event);
        self.follow_typing_length(event);
        self.follow_info(event, text);
        self.follow_going();
        self.follow_bars_box();
        self.follow_naming_search(event);
        // What scrolling turns is one step to undo until it rests.
        let turned = outcome.turned.map(|widget| {
            let by = Turner::Scroll(widget);
            (by, self.begin_turn(by))
        });
        // As with a knob, a drum is not played for what scrolling turns, because nothing
        // says when the turning is over.
        let scrolled = turned.is_some();
        let mut tempo_changed = false;
        let mut sound_edits = Vec::new();
        let mut points_used = false;
        for (id, action) in outcome.actions {
            if let Some(asked) = self.ids.guide.asked(id, &action) {
                self.follow_guide(asked, text);
                redraw = true;
                continue;
            }
            if self.follow_choose(id, &action) {
                self.free_space_after_press(&action, event, text);
                redraw = true;
                continue;
            }
            if let Some(asked) = self.reshape.asked(id, &action, self.reshaping.tool) {
                self.follow_reshape(asked);
                // So that Space still plays.
                self.free_space_after_press(&action, event, text);
                redraw = true;
                continue;
            }
            if let Some(asked) = self.links_window.asked(&self.tree, id, &action) {
                self.follow_links_window(asked, text);
                redraw = true;
                continue;
            }
            if let Some(asked) = self.pack_window.asked(&self.tree, id, &action) {
                self.follow_pack_window(asked);
                redraw = true;
                continue;
            }
            if let Some(asked) = self.sounds_window.asked(&self.tree, id, &action) {
                self.follow_sounds_window(asked, text);
                redraw = true;
                continue;
            }
            if let Some(asked) = self.check_window.asked(id, &action) {
                self.follow_check_window(asked, text);
                redraw = true;
                continue;
            }
            if self.answer_words(id, &action, text) {
                redraw = true;
                continue;
            }
            if let Some(asked) = self.mixer.respond(id, &action) {
                self.follow_mixer(asked, event, text);
                redraw = true;
                continue;
            }
            if let Some(asked) = self.tracks.list.respond(id, &action) {
                self.change_tracks(asked, Some(event), text);
                continue;
            }
            if let Some(edits) = self.follow_points(id, &action) {
                points_used = true;
                sound_edits.extend(edits);
                redraw = true;
                continue;
            }
            if let Some(asked) = self.sound_panel.asked(&self.tree, id, &action) {
                self.change_effects(asked, Some(event), text);
                redraw = true;
                continue;
            }
            if self.follow_effect_drag(id, &action, event, text) {
                redraw = true;
                continue;
            }
            if let Some(asked) = self.sound_panel.follow_lift(&mut self.tree, id, &action) {
                if let Some(asked) = asked {
                    self.change_effects(asked, Some(event), text);
                }
                redraw = true;
                continue;
            }
            if self.sound_panel.is_fit_button(id) && action == Action::Pressed {
                self.fit_loop();
                redraw = true;
                continue;
            }
            if self.answer_going(id, &action, text) {
                redraw = true;
                continue;
            }
            if self.answer_bars_box(id, &action, text) {
                redraw = true;
                continue;
            }
            if self.answer_info(id, &action, text) {
                // So that Space still plays.
                self.free_space_after_press(&action, event, text);
                redraw = true;
                continue;
            }
            if self.answer_typed_length(id, &action) {
                redraw = true;
                continue;
            }
            if let Some(tab) = self.rail.asked(id, &action) {
                self.use_rail(tab);
                // For the keys that come next.
                self.free_space(event, text);
                redraw = true;
                continue;
            }
            if let Some(asked) = self.instruments.asked(&self.tree, id, &action) {
                match asked {
                    crate::instruments::Request::Files => self.use_files_tab(id, &action, text),
                    crate::instruments::Request::Kept => self.use_kept(id, &action, text),
                    asked => self.use_instruments(asked, text),
                }
                redraw = true;
                continue;
            }
            if self.follow_wave(id) {
                redraw = true;
                continue;
            }
            if self.follow_pads(id, &action, event, text) {
                redraw = true;
                continue;
            }
            if let Some(meaning) = self.meaning(id, &action) {
                redraw |= self.press(id, meaning, event, text);
                if self.sound_panel.is_tool(id) {
                    self.free_space(event, text);
                }
                continue;
            }
            if let Some(pitch) = self.sound_panel.heard(id, &action) {
                // A pad is as loud as the keys. The small button only tries the drum.
                let velocity = if self.sound_panel.is_hear_button(id) {
                    TRY_SOUND.1
                } else {
                    self.keys().velocity()
                };
                if !self.live.rub.is_on() {
                    self.sound.preview(pitch, velocity, self.history.song());
                }
                // A pad also shows its drum's controls.
                self.show_sound();
                redraw = true;
                self.free_space(event, text);
                continue;
            }
            if self.sound_panel.follow_tab(&mut self.tree, id, &action) {
                // The keyboard may have been on a widget of the other tab.
                self.show_sound();
                redraw = true;
                continue;
            }
            if self.sound_panel.unmark_level(&mut self.tree, id, &action) {
                // Nothing is left to press, so the keyboard goes back.
                self.free_space(event, text);
                redraw = true;
                continue;
            }
            let pressed = self.sound_panel.effect_press(&self.tree, id, &action);
            if let Some((effect, press)) = pressed {
                self.press_effect(effect, press);
                redraw = true;
                // The keyboard stays where it is. Giving it back would bring the
                // instrument's card into view, and take this one away.
                continue;
            }
            match action {
                Action::ValueChanged(bpm) if id == self.ids.tempo => {
                    if let Some(tempo) = Tempo::new(bpm) {
                        self.apply(Command::SetTempo(tempo));
                        tempo_changed = true;
                    }
                }
                Action::Chosen(item) if id == self.ids.output => {
                    self.choose_in_output_list(item);
                    self.free_space(event, text);
                    redraw = true;
                }
                Action::ValueChanged(level) if id == self.ids.click_menu => {
                    self.change_clicks(Clicks {
                        level: level as f32,
                        ..self.sound.clicks()
                    });
                    redraw = true;
                }
                Action::BoxClicked(beat) if id == self.ids.click_menu => {
                    self.change_beat(beat);
                    redraw = true;
                }
                Action::ValueChanged(by) if id == self.ids.divider => {
                    self.shell().move_divider(by as f32);
                }
                Action::ValueChanged(by) if id == self.instruments.edge() => {
                    if self.shell().move_instruments_edge(by as f32) {
                        // At once, under the pointer that drags it.
                        self.toggle_instruments();
                        let open = self.shell().instruments_open();
                        self.shell().set_instruments_open(open);
                    }
                }
                Action::Dropped(_) if id == self.instruments.edge() => {
                    self.save_instruments();
                }
                Action::ValueChanged(share) if id == self.ids.wave => {
                    self.point_in_wave(share);
                }
                Action::Selected(later) if id == self.ids.wave => {
                    self.step_in_wave(later == 1);
                }
                _ if id == self.ids.find_file => self.find_file(),
                _ if id == self.ids.finder => self.follow_finder(&action, text),
                _ if id == self.ids.feedback => self.follow_feedback(&action, text),
                _ if id == self.ids.details => self.follow_details(&action, text),
                _ if id == self.ids.context => self.use_context(&action, text),
                _ if id == self.ids.share_menu => self.use_share(&action, text),
                _ => {
                    let place = (self.history.song(), self.tracks.chosen);
                    let edits = self.sound_panel.respond(id, &action, place);
                    // A Mute is a Mute, also when several pads share it.
                    if !edits.is_empty() && self.sound_panel.pad_card().mute.contains(&id) {
                        self.before = None;
                    }
                    self.pad_turned |= !scrolled
                        && !edits.is_empty()
                        && self.sound_panel.pad().is_some()
                        && !matches!(action, Action::Pressed | Action::Chosen(_));
                    sound_edits.extend(edits);
                    let is_list = matches!(action, Action::Chosen(_));
                    if is_list && self.sound_panel.is_in_effect(id) {
                        // An effect's lists are often clicked while the song plays.
                        self.free_space(event, text);
                    }
                    if self.sound_panel.is_synth() {
                        // So are the shapes of a wave, and its dot.
                        self.free_space_after_press(&action, event, text);
                    }
                }
            }
        }
        self.play_presses();
        for (pitch, down) in self.sound_panel.take_pad_holds(&mut self.tree) {
            self.hold_pad(down.then_some(pitch));
        }
        if tempo_changed && matches!(event, Event::PointerDown { .. }) {
            // A click elsewhere applied a typed tempo. What the click itself
            // does, such as dragging a note, is another step.
            self.history.end_step();
        }
        redraw |= self.follow_timeline(text);
        redraw |= self.follow_asked_part(text);
        if let Event::SecondaryDown { point, .. } = *event {
            redraw |= self.open_context(point, outcome.used, text);
        }
        redraw |= self.open_context_by_key(event, text);
        self.edit_notes();
        if !self.change_sound(sound_edits) && points_used {
            // Which point is chosen is not in the song.
            self.show_sound();
        }
        self.focus_point();
        if let Some((by, turn)) = turned {
            self.end_turn(by, turn);
        }
        if matches!(event, Event::PointerUp { .. } | Event::PointerCancel) {
            if !self.tracks.keeps_step() {
                self.history.end_step();
            }
            self.pressed = false;
        }
        let space = matches!(
            event,
            Event::KeyDown { key: Key::Space, modifiers, repeat: false } if !modifiers.command
        );
        if space && !outcome.used {
            let shift = matches!(event, Event::KeyDown { modifiers, .. } if modifiers.shift);
            let action = if shift && !self.is_playing() {
                ActionId::PlayOn
            } else {
                ActionId::Play
            };
            redraw |= self.run(action, false, text);
        }
        // Holding Escape down does no more than pressing it, such as after it closed the box.
        let escape = matches!(
            event,
            Event::KeyDown {
                key: Key::Escape,
                repeat: false,
                ..
            }
        );
        if escape && self.tracks.list.timeline().is_dragging() {
            // The timeline may not have the keyboard yet.
            return self.cancel_drag(text);
        }
        if escape && !outcome.used && !self.pressed {
            if self.leave_words(text) {
                return true;
            }
            if self.is_previewing() {
                self.silence();
                return true;
            }
            if self.phrase_escaped {
                self.refresh();
                return true;
            }
            if self.notes_have_keys() && self.stop_tidying() {
                self.refresh();
                return true;
            }
            if self.notes_have_keys() && self.reshaping.open {
                self.cancel_reshape();
                self.record();
                self.refresh();
                return true;
            }
            if self.notes_have_keys() && self.choosing.open {
                self.show_choose_panel(false);
                self.refresh();
                return true;
            }
            if self.notes_have_keys() && self.roll().choose_none() {
                self.refresh();
                return true;
            }
            let is_main = self.windows.front == Place::Main;
            let shell = self.shell();
            if is_main && shell.is_expanded() && shell.can_expand() {
                self.set_expanded(false);
                redraw = true;
            }
        }
        if !outcome.used {
            redraw |= self.run_shortcut(event, text);
            redraw |= self.move_finely(event);
        }
        redraw |= self.follow_playing();
        self.follow_reshaped();
        let done = matches!(event, Event::PointerUp { .. } | Event::KeyDown { .. });
        if done && std::mem::take(&mut self.pad_turned) && !self.is_playing() {
            self.hear_pad();
        }
        self.show_pad_name(text);
        self.record();
        self.refresh() || redraw
    }

    /// Command with Left or Right moves the chosen notes by less than the grid, unless
    /// someone gave those keys to something else. Returns whether to draw again.
    fn move_finely(&mut self, event: &Event) -> bool {
        let Event::KeyDown { key, modifiers, .. } = *event else {
            return false;
        };
        let taken = crate::actions::Keys::pressed(key, modifiers)
            .is_none_or(|keys| self.shortcuts.action(keys).is_some());
        if taken || self.tree.focused() != Some(self.ids.roll) || !self.shows_notes() {
            return false;
        }
        if !self.roll().command_arrow(key, modifiers.shift) {
            return false;
        }
        self.edit_notes();
        true
    }

    /// The pointer's shape, if it has changed since this was last asked.
    pub fn take_pointer_shape(&mut self) -> Option<PointerShape> {
        let shape = self.tree.pointer_shape();
        let changed = shape != self.pointer_shape;
        self.pointer_shape = shape;
        changed.then_some(shape)
    }

    /// The next thing for the window to do, such as asking the user something.
    pub fn next_request(&mut self) -> Option<Request> {
        let request = self.files.next_request()?;
        // The window does not hear about keys while a dialog is open.
        self.release_keys();
        self.shortcut_panel.dismiss();
        Some(request)
    }

    /// Takes in the answer to a request. Returns whether to draw again.
    pub fn reply(&mut self, reply: Reply, text: &mut TextSystem) -> bool {
        self.settle_playing(text);
        let song = self.files.reply(reply, self.history.song());
        let changed = self.replace_song(song, text);
        self.keep_heights();
        self.keep_played_by();
        if let Some(button) = self.files.take_confirmed() {
            self.follow_link_answer(button);
        }
        if let Some(place) = self.files.take_export_place() {
            let job = self.chosen_job(place);
            self.export(job);
        }
        if let Some(folder) = self.files.take_sound_folder() {
            self.add_folder(folder);
        }
        if let Some(path) = self.files.take_midi() {
            self.import_midi(&path, Some(self.tracks.chosen));
        }
        if let Some((held, place)) = self.files.take_part_place() {
            self.make_part(&held, place, None);
        }
        if let Some(path) = self.files.take_picture() {
            self.use_picture(&path);
        }
        if let Some(name) = self.files.take_midi_saved() {
            self.note_message = Some(format!("Saved “{name}”."));
        }
        if let Some((paths, over)) = self.files.take_chosen_sounds() {
            self.use_files(&crate::drop::Files::new(paths), over);
        }
        self.follow_second_copy();
        self.follow_export();
        self.refresh() || changed
    }

    fn follow_second_copy(&mut self) {
        if let Some(status) = self.files.follow_second_copy() {
            self.note_message = Some(status);
        }
    }

    /// The user wants to close the window. If they may,
    /// [`next_request`](Self::next_request) says so.
    pub fn ask_to_quit(&mut self, text: &mut TextSystem) {
        self.settle_playing(text);
        self.files.quit(self.history.song());
    }

    /// The app is closing, whatever the user may have wanted to save.
    pub fn close(&mut self, text: &mut TextSystem) {
        self.keyboards.stop();
        self.settle_playing(text);
        self.files.close(self.history.song());
        // This cancels it. The song comes first, because it matters more.
        self.export_wait = None;
        self.export = None;
        // Last, so that a slow device cannot delay the files.
        self.sound.shutdown();
    }

    /// The open project's name, and whether everything in it has been saved.
    pub fn title(&self) -> (String, bool) {
        (self.files.name(), self.files.is_saved(self.song()))
    }

    /// The Mac's outputs have changed. Returns whether to draw again.
    pub fn outputs_changed(&mut self, list: OutputList) -> bool {
        let playing = self.sound.is_playing();
        if self.outputs.show(list, playing) && playing {
            self.stop_for_lost_output();
        }
        self.take_back_output();
        self.record();
        self.refresh()
    }

    /// Deals with a chosen output that the sound could not use.
    fn follow_missing_output(&mut self) {
        let Some(id) = self.sound.take_missing() else {
            return;
        };
        let playing = self.sound.is_playing();
        if self.outputs.missing(&id, playing) && playing {
            self.stop_for_lost_output();
        }
    }

    /// Does what Stop does, because the output that the song played on has gone.
    fn stop_for_lost_output(&mut self) {
        self.toggle_playing();
        // The list may not know yet, so this is not the moment to try the output again.
        self.quiet = true;
    }

    /// Whether the song is stopped, nothing is being recorded and no live note is held.
    fn is_quiet(&self) -> bool {
        !self.sound.is_playing() && !self.live.is_busy()
    }

    /// Goes back to the chosen output, if it is there again and nothing plays.
    fn take_back_output(&mut self) {
        if self.is_quiet() && self.outputs.take_return() {
            self.sound.choose(self.outputs.chosen());
        }
    }

    /// The list has the outputs, and then the settings for how steady the sound is.
    fn choose_in_output_list(&mut self, item: usize) {
        match item.checked_sub(self.outputs.items().len()) {
            None => {
                self.outputs.choose(item);
                self.sound.choose(self.outputs.chosen());
            }
            Some(index) => {
                if let Some(&(_, frames)) = steadiness::SIZES.get(index) {
                    self.sound.set_frames(frames, self.history.song());
                    steadiness::save(self.folder.as_deref(), frames);
                }
            }
        }
    }

    /// Shows the outputs on their button. Returns whether it changed.
    fn show_outputs(&mut self) -> bool {
        let mut items = self.outputs.items();
        let sound = &self.sound;
        let (frames, used, rate) = (sound.frames(), sound.used_frames(), sound.sample_rate());
        items.extend(steadiness::items(frames, used, rate));
        let (ticked, face) = (self.outputs.ticked(), self.outputs.in_use());
        let button = self.tree.get_mut::<MenuButton>(self.ids.output);
        let button = button.expect("this widget is a menu button");
        let mut changed = replace_items(button, items);
        if button.chosen() != ticked {
            button.set_chosen(ticked);
            changed = true;
        }
        if button.face() != Some(face) {
            button.set_face(face);
            changed = true;
        }
        changed
    }

    /// Follows the sound. Returns whether to draw again. See [`wake`](Self::wake)
    /// for when to call it.
    pub fn update(&mut self) -> bool {
        self.follow_keyboards();
        let turned = self.follow_knobs() | self.show_links();
        let helped = self.tree.update_help(Instant::now());
        let drifted = self.sound_panel.drift(&mut self.tree, Instant::now());
        // First, because a MIDI note that was just played keeps the sound device open.
        let changed = self.follow_playing();
        if self.live.holds_midi() {
            self.sound.midi_used();
        }
        let was_playing = self.is_playing();
        self.sound.update(self.history.song());
        if was_playing && !self.is_playing() {
            self.song_ended();
        }
        self.follow_missing_output();
        let loaded = self.follow_loader();
        let listed = self.follow_library();
        let listed = self.follow_preview() || listed;
        self.follow_export();
        let mut packs_changed = false;
        self.follow_packs(&mut packs_changed);
        let loaded = loaded || packs_changed;
        self.follow_second_copy();
        let changed = self.follow_playing() || changed || loaded;
        if changed {
            self.record();
        }
        let now = self.playing_time();
        let heard = self.follow_levels(now);
        let mut scrolled = self.tracks.list.timeline().auto_scroll(Instant::now());
        let size = self.tree.rect(self.ids.roll);
        let size = Size::new(size.w, size.h);
        scrolled |= self.roll().auto_scroll(size, Instant::now());
        let held = self.follow_held_shortcuts();
        self.refresh()
            || turned
            || changed
            || helped
            || drifted
            || heard
            || scrolled
            || listed
            || held
    }

    pub fn wake(&self) -> Wake {
        self.wake_at(Instant::now())
    }

    /// The same for another time. For that of a frame, this says whether another one must
    /// follow it, even if whatever moved in it has arrived since.
    pub fn wake_at(&self, now: Instant) -> Wake {
        if self.is_playing()
            || self.tree.is_moving(now)
            || self.shell_ref().is_sliding(now)
            || self.sound_panel.is_drifting(&self.tree)
            || self.sound_panel.levels_move(&self.tree)
            || self.live_sound.is_moving()
            || self.shows_mixer_panel() && self.mixer.is_moving(&self.tree)
            || self.tracks.list.timeline_scrolls()
            || self.roll_scrolls()
            || self.is_fading()
            || self.motion == Motion::Full && self.shortcut_panel.is_fading(now)
            // Nothing else says that the pointer moved.
            || self.hovering.is_some()
        {
            return Wake::NextFrame;
        }
        let follows_sound = self.sound.is_open() || self.sound.is_opening();
        // Previews and live notes move the meters while the song is stopped.
        let hears_phrase = self.sound.phrase().is_some_and(|(_, heard)| heard);
        let often = if hears_phrase {
            // So that its button changes soon after its end.
            FOLLOW_PLAYING
        } else if self.shows_mixer_panel() {
            CHECK_LEVELS
        } else {
            CHECK_SOUND
        };
        let sound = follows_sound.then_some(often);
        let opening = self.sound.opening_shows_in();
        let export = self.export.as_ref().map(|_| CHECK_EXPORT);
        let notice = self.exported.as_ref();
        let notice = notice.map(|(_, until)| until.saturating_duration_since(now));
        let help = self.tree.help_due(now);
        let live = self.live.is_busy() || self.sound.owes_an_end();
        let live = live.then_some(FOLLOW_PLAYING);
        // Knobs move dials, which should keep up with the hand.
        let follows_closely = self.live.shows_keys() || self.from_keyboard.wants_turns();
        let midi = self.keyboards.wake(follows_closely);
        let loading = self.loader.is_busy() || self.export_wait.is_some() || self.packs.is_busy();
        let loading = loading.then_some(CHECK_SOUNDS);
        let reading = self.reading_shows_in();
        let output = self.outputs.message_ends_in(now);
        let held = self.shortcut_panel.wake(now);
        let named = self.played_name.wake(now);
        let soonest = [
            live, midi, sound, opening, export, notice, help, loading, output, reading, held, named,
        ];
        let soonest = soonest.into_iter().flatten().min();
        soonest.map_or(Wake::Never, Wake::After)
    }

    /// Moves the meters of the Sound tab. While it does not show, nothing is measured.
    /// Returns whether anything changed.
    fn follow_levels(&mut self, now: Instant) -> bool {
        let mixed = self.follow_mixer_levels(now);
        let is_shown = self.shows(SOUND);
        self.sound
            .watch_levels(is_shown.then_some(self.tracks.chosen));
        if !is_shown {
            let rested = self.live_sound.rest(&mut self.tree);
            return self.sound_panel.rest_levels(&mut self.tree) || rested || mixed;
        }
        let playing = self.is_playing();
        let listens = self.sound_panel.set_listening(
            &mut self.tree,
            self.sound.listening().map(|listen| listen.effect),
        );
        let sound = &self.sound;
        let moved = self.sound_panel.follow_sound(
            &mut self.live_sound,
            &mut self.tree,
            now,
            sound.rate(),
            self.history.song(),
            |device| sound.scope(device),
        );
        let named = self.name_places();
        // Each closure needs the sound in turn.
        let sound = std::cell::RefCell::new(&mut self.sound);
        let take = |device| sound.borrow_mut().take_device_peak(device);
        let read = |effect| sound.borrow_mut().take_device_reading(effect);
        let pieces = |effect| sound.borrow_mut().take_device_pieces(effect);
        let heard =
            self.sound_panel
                .follow_levels(&mut self.tree, (now, playing), take, read, pieces);
        heard || moved || named || listens || mixed
    }

    /// Does what a button of a compressor's card, or of Soften S's, asks for.
    fn press_effect(&mut self, effect: DeviceId, press: Press) {
        match press {
            Press::Listen(control) => {
                let listen = Listen {
                    effect,
                    control: ControlId(control.0),
                    value: 1.0,
                };
                // Pressed again, it stops.
                let next = (self.sound.listening() != Some(listen)).then_some(listen);
                self.sound.listen_to(next, self.history.song());
                self.show_sound();
            }
            Press::Match(level) => {
                self.history.end_step();
                self.change_sound(vec![level]);
                self.history.end_step();
            }
        }
    }

    /// Names the note under the pointer on the picture of a filter. Returns whether anything
    /// changed.
    fn name_places(&mut self) -> bool {
        self.sound_panel
            .name_places(&mut self.tree, self.pointer_at)
    }

    fn song(&self) -> &Song {
        self.history.song()
    }

    fn shell_ref(&self) -> &Shell {
        let shell = self.tree.get(self.tree.root());
        shell.expect("the root is the shell")
    }

    fn shell(&mut self) -> &mut Shell {
        let shell = self.tree.get_mut(self.tree.root());
        shell.expect("the root is the shell")
    }

    /// Shows a tab's panel. With `focus`, also gives it the keyboard.
    fn show_panel(&mut self, index: usize, focus: bool) {
        if self.windows.is_out(index) {
            return;
        }
        if index != NOTES && !self.windows.is_out(NOTES) {
            self.keep_reshape();
        }
        self.windows.showed(index);
        let button = self.tree.get_mut(self.ids.own_window);
        *button.expect("this widget is a button") = own_window_button(index, &self.shortcuts);
        self.shell().show_panel(index);
        let tabs = self.tree.get_mut::<Tabs>(self.ids.tabs);
        let tabs = tabs.expect("this widget is the tabs");
        tabs.set_tabs(tab_names(self.ids.holds_sound, index));
        tabs.select(index);
        self.to_panel |= focus;
    }

    /// Gives the panel nearly all the height, or shares it with the song again.
    fn set_expanded(&mut self, expanded: bool) {
        self.shell().set_expanded(expanded);
        self.show_lane_if_room();
        let button = self.tree.get_mut(self.ids.expand);
        *button.expect("this widget is a button") = expand_button(expanded, &self.shortcuts);
    }

    /// Whether notes or clips still fade.
    fn is_fading(&self) -> bool {
        let roll = self.tree.get::<PianoRoll>(self.ids.roll);
        self.tracks.list.timeline_is_fading() || roll.is_some_and(PianoRoll::is_fading)
    }

    /// Looks again at which low notes are too close, after something changed. Returns
    /// whether it did.
    fn follow_crowding(&mut self) -> bool {
        // While notes are dragged, the old marks stay.
        if !self.crowding_stale || self.roll().is_dragging() {
            return false;
        }
        self.crowding_stale = false;
        let (track, clip) = (self.tracks.chosen, self.tracks.clip);
        let crowding = Crowding::of(self.history.song(), track, clip);
        let changed = self.roll().marked() != crowding.marked();
        self.roll().set_crowding(crowding);
        changed
    }

    /// How loud the held click plays, if the loudness goes by the place of the click.
    fn click_words(&mut self) -> Option<String> {
        let heard = self.keys().heard()?;
        Some(format!("Loudness {heard}"))
    }

    /// Why the note under the pointer is marked.
    fn crowded_text(&self) -> Option<String> {
        let point = self.pointer_at?;
        if self.tree.hit_test(point) != Some(self.ids.roll) {
            return None;
        }
        let rect = self.tree.rect(self.ids.roll);
        let point = [point[0] - rect.x, point[1] - rect.y];
        let roll = self.tree.get::<PianoRoll>(self.ids.roll)?;
        roll.crowded_note_at(Size::new(rect.w, rect.h), point)
    }

    fn roll_scrolls(&self) -> bool {
        let roll = self.tree.get::<PianoRoll>(self.ids.roll);
        roll.is_some_and(PianoRoll::is_auto_scrolling)
    }

    fn roll(&mut self) -> &mut PianoRoll {
        let roll = self.tree.get_mut(self.ids.roll);
        roll.expect("this widget is the piano roll")
    }

    /// Takes the keyboard from a button that was clicked, so that Space plays and stops
    /// instead of pressing it again. One pressed with a key keeps the keyboard.
    fn free_space(&mut self, event: &Event, text: &mut TextSystem) {
        if matches!(event, Event::PointerUp { .. }) {
            let mut services = Services {
                text,
                clipboard: &mut *self.clipboard,
            };
            self.tree.clear_focus(&mut services);
        }
    }

    /// After a click on a button of the panel, but not on its sliders or menus, which the
    /// arrows carry on with.
    fn free_space_after_press(&mut self, action: &Action, event: &Event, text: &mut TextSystem) {
        if matches!(action, Action::Pressed) {
            self.free_space(event, text);
        }
    }

    fn toggle_playing(&mut self) {
        let playing = !self.sound.is_playing();
        if playing {
            self.take_back_output();
        } else {
            self.stop_recording();
            self.stop_rubbing();
            self.live.song_stops();
        }
        self.live.interrupt_memory();
        let from = playing.then(|| self.heard_from(self.start_place()));
        self.sound.set_playing(from, self.history.song());
        if !playing {
            // This is also the cure if one ever sticks.
            self.end_midi();
        }
    }

    /// Stops the song as Stop does, and everything else that can be heard as well: echoes and
    /// reverbs, held notes, and sounds that are being tried. Nothing in the song changes.
    fn stop_all_sound(&mut self) {
        if self.sound.is_playing() {
            self.toggle_playing();
        }
        self.end_held_now();
        // The panels show that these have stopped.
        self.stop_phrase();
        self.silence();
        self.sound.stop_all(self.history.song());
        self.note_message = Some("All sound stopped.".into());
    }

    /// Plays from where the song last stopped, or as Play does if there is no such place.
    fn play_on(&mut self) {
        let stopped = self.sound.stopped_at();
        let stopped = stopped.filter(|at| self.plays_from(*at));
        let from = stopped.unwrap_or_else(|| self.heard_from(self.start_place()));
        self.sound.set_playing(Some(from), self.history.song());
    }

    fn toggle_metronome(&mut self) {
        let on = !self.sound.has_metronome();
        self.sound.set_metronome(on, self.history.song());
        let button = self.tree.get_mut(self.ids.click);
        *button.expect("this widget is a button") = click_button(on, &self.shortcuts);
    }

    /// Chooses how long Record goes on, and remembers that.
    fn choose_record_length(&mut self, bars: u8) {
        self.record_bars = bars;
        record_file::save(self.folder.as_deref(), bars);
        let folded = self.folded_record_items(self.shows_rubbing);
        self.set_items(self.ids.record_menu, record_items(bars, folded));
    }

    /// Changes the count-in or the clicks, and remembers that. The song stays the same.
    fn change_clicks(&mut self, clicks: Clicks) {
        self.sound.set_clicks(clicks, self.history.song());
        click_file::save(self.folder.as_deref(), clicks);
        self.show_click_menu();
    }

    fn show_click_menu(&mut self) {
        let clicks = self.sound.clicks();
        let items = click_items(clicks, self.song().swing());
        self.set_items(self.ids.click_menu, items);
        let menu = self.tree.get_mut::<MenuButton>(self.ids.click_menu);
        menu.expect("this widget is a menu")
            .set_boxes(&beat_looks(clicks));
    }

    /// As one undo step, which is heard at once if the song plays.
    fn choose_swing(&mut self, choice: swing::Choice) {
        self.history.end_step();
        self.apply(Command::SetSwing(choice.swing()));
        self.history.end_step();
        self.note_message = Some(choice.message());
    }

    /// A strong beat becomes ordinary, an ordinary one silent, and a silent one strong.
    fn change_beat(&mut self, beat: usize) {
        let mut clicks = self.sound.clicks();
        let Some(kind) = clicks.pattern.beats.get_mut(beat) else {
            return;
        };
        *kind = match kind {
            Kind::Strong => Kind::Ordinary,
            Kind::Ordinary | Kind::Between => Kind::Silent,
            Kind::Silent => Kind::Strong,
        };
        self.change_clicks(clicks);
    }

    /// Makes the top bar agree with the speed. A song that gains a sound file goes back to
    /// full speed. Returns whether anything changed.
    fn show_speed(&mut self) -> bool {
        let usable = self.can_slow_down();
        if !usable && self.sound.speed() < 100 {
            self.sound.set_speed(100, self.history.song());
        }
        let percent = self.sound.speed();
        if std::mem::replace(&mut self.shows_speed, (percent, usable)) == (percent, usable) {
            return false;
        }
        self.set_items(self.ids.speed_menu, speed_items(percent, usable));
        let menu = self.tree.get_mut::<MenuButton>(self.ids.speed_menu);
        menu.expect("this widget is a menu")
            .set_about(speed_about(usable));
        if percent < 100 {
            let button = self.tree.get_mut(self.ids.slow);
            *button.expect("this widget is a button") = slow_button(percent);
        }
        self.shell().set_slow(percent < 100);
        true
    }

    fn folded_record_items(&mut self, rub: (bool, bool)) -> Option<Folded> {
        let speed = (self.sound.speed(), self.can_slow_down());
        self.shell()
            .is_bar_folded()
            .then_some(Folded { rub, speed })
    }

    /// Plays the song slower, or at its tempo again. It is no part of the song.
    fn choose_speed(&mut self, percent: u8) {
        if percent < 100 && !self.can_slow_down() {
            return;
        }
        self.sound.set_speed(percent, self.history.song());
    }

    /// Whether the light of a recording that waits is on just now.
    fn pulse_is_lit(&self) -> bool {
        (self.pulse_began.elapsed().as_millis() / PULSE.as_millis()).is_multiple_of(2)
    }

    /// Sound files cannot be slowed down.
    fn can_slow_down(&self) -> bool {
        let mut tracks = self.song().tracks();
        tracks.all(|(_, track)| track.sound_clips().next().is_none())
    }

    /// How long a tick of the song lasts as it is heard now, in nanoseconds.
    fn heard_nanos_per_tick(&self) -> f64 {
        let percent = self.sound.applied_speed();
        self.song().tempo().samples_per_tick(1e9) * 100.0 / f64::from(percent)
    }

    fn apply(&mut self, command: Command) {
        // One that is refused changes nothing.
        if self.history.apply(command).is_ok() {
            self.show_song();
        }
    }

    /// Gives the part of the shown clip the length that its end was dragged to.
    fn drag_part_end(&mut self, length: i64) {
        let Some(clip) = self.tracks.clip else { return };
        let commands = part_length::drag_length(self.history.song(), clip, length);
        if commands.is_empty() {
            return;
        }
        if let Err(error) = self.history.apply_to(None, &commands) {
            self.note_message = Some(format!("That was not done, because {error}."));
        }
        self.show_song();
    }

    /// Makes the changes that the roll asks for, all or none of them, as one undo step.
    fn edit_notes(&mut self) {
        if let Some(length) = self.roll().take_length() {
            self.drag_part_end(length);
        }
        let mut commands = self.roll().take_commands();
        let mut refused = false;
        if !commands.is_empty() {
            // An edit to a note keeps the result first.
            self.keep_reshape();
            self.song().keep_note_moves(&mut commands);
            // The roll leaves out what cannot be done, apart from too many movements.
            match self.history.apply_to(self.note_step, &commands) {
                Ok(step) => self.note_step = Some(step),
                Err(EditError::TooManyMoves | EditError::TooManyMovesToPlay) => {
                    self.note_message = Some(live::NO_ROOM_FOR_MOVES.into());
                    refused = true;
                }
                Err(_) => {}
            }
            self.show_song();
        }
        let holds = self.follow_held_note();
        self.open_chord_menu();
        // A held note is heard already.
        for (pitch, velocity) in self.roll().take_heard() {
            if holds {
                self.live.roll_heard = Some((pitch, velocity));
            } else {
                self.sound.preview(pitch, velocity, self.history.song());
            }
        }
        if let Some(message) = self.roll().take_message().filter(|_| !refused) {
            self.note_message = Some(message).filter(|message| !message.is_empty());
        }
        if let Some(result) = self.roll().take_quantised() {
            let folded = self.folded_tools()[0];
            let Ids {
                note_menu,
                quantise,
                ..
            } = self.ids;
            let button = if folded { note_menu } else { quantise };
            self.tree.say(button, &*result, Instant::now());
            self.note_message = Some(result);
        }
    }

    fn shows_notes(&mut self) -> bool {
        self.shows(NOTES)
    }

    /// Turns the song into an empty one, as one step to undo.
    fn start_empty(&mut self, text: &mut TextSystem) {
        self.settle_playing(text);
        self.history.end_step();
        let before = self.song().clone();
        // All or none, so that a lock leaves the song as it was.
        let edits = edits_between(&before, &Song::default());
        let made = self.history.apply_to(None, &edits);
        debug_assert!(matches!(made, Ok(_) | Err(EditError::Locked)), "{made:?}");
        self.history.end_step();
        self.choose_after(&before);
        self.show_song();
    }

    /// Makes edits from the sound panel as one change. Returns whether there was one.
    fn change_sound(&mut self, edits: Vec<Command>) -> bool {
        if edits.is_empty() {
            return false;
        }
        let mut changed = false;
        for edit in edits {
            let undo = self.history.apply(edit.clone());
            changed |= undo.is_ok_and(|undo| undo != edit);
        }
        // Even if nothing changed, because a control may show what was refused.
        self.show_sound();
        if changed {
            let song = self.history.song();
            self.mixer.show_effects(&mut self.tree, song);
            self.sound.song_changed(song);
            // It says which preset each track has.
            let list = &mut self.tracks.list;
            list.show(&mut self.tree, song, self.tracks.chosen);
            let song = song.clone();
            self.show_strips(&song);
            self.show_instruments();
        }
        changed
    }

    /// Makes the sound panel follow the song.
    fn show_sound(&mut self) {
        self.forget_pads();
        let (song, track) = (self.history.song(), self.tracks.chosen);
        let misfit = self.misfit(track);
        let loader = &self.loader;
        let heard = |file: &str| crate::sound_panel::Heard {
            misfit: misfit.as_deref() == Some(file),
            ..loader.heard(file)
        };
        self.sound_panel.change_of = self.sound.change_of(song);
        self.sound_panel.show(&mut self.tree, song, track, heard);
        self.listen_to_point();
        self.sound_panel.set_listening(
            &mut self.tree,
            self.sound.listening().map(|listen| listen.effect),
        );
        self.show_pad_keys();
        self.show_clears();
        let panel = self.sound_panel.panel();
        if panel.focus != self.ids.sound.focus {
            // Another kind of device has other widgets.
            self.ids.sound = panel;
            let parts = self.ids.parts();
            self.shell().set_parts(parts);
        }
    }

    /// Keeps the latest edits safe from a crash.
    fn record(&mut self) {
        let edits = self.history.take_changes();
        self.crowding_stale |= !edits.is_empty();
        self.files.record(&edits, self.history.song());
    }

    /// Returns whether to draw again.
    fn new_song(&mut self, text: &mut TextSystem) -> bool {
        self.finish_typing_length(false);
        self.settle_playing(text);
        let song = self.files.new_song(self.history.song());
        self.replace_song(song, text)
    }

    /// Returns whether to draw again.
    fn open(&mut self, text: &mut TextSystem) -> bool {
        self.finish_typing_length(false);
        self.settle_playing(text);
        let song = self.files.open(self.history.song());
        self.replace_song(song, text)
    }

    /// Opens the song at this place of the recent ones. Returns whether to draw again.
    fn open_recent(&mut self, place: usize, text: &mut TextSystem) -> bool {
        let Some(path) = self.files.recent().get(place).cloned() else {
            return false;
        };
        self.finish_typing_length(false);
        self.settle_playing(text);
        let song = self.files.open_recent(path, self.history.song());
        self.replace_song(song, text)
    }

    /// Starts this export once the song's sounds are ready.
    fn export(&mut self, job: export_options::Job) {
        self.exported = None;
        self.making = None;
        let wait = self.loader.wait_for(self.song().clone());
        self.export_wait = Some((wait, parts::Waiting::Song(job)));
        self.start_export();
    }

    /// Asks where to put the sound, or cancels the export that is running.
    fn export_or_cancel(&mut self, text: &mut TextSystem) {
        if self.export_wait.take().is_some() {
            self.loader.end_wait(None);
        } else if let Some(export) = &self.export {
            export.cancel();
        } else if self.files.is_asking() {
            // One question at a time.
        } else if !self.has_something_to_export() {
            self.files
                .tell("There is nothing to export yet", "Add a note first.");
        } else if !self.check_before_export(text) {
            self.ask_where_to_export();
        }
    }

    /// Whether the song has notes, or sound files on its timeline.
    fn has_something_to_export(&self) -> bool {
        let song = self.song();
        song.notes().next().is_some() || song.timeline_files().next().is_some()
    }

    /// Whether an export runs, or waits for sounds.
    fn is_exporting(&self) -> bool {
        self.export.is_some() || self.export_wait.is_some()
    }

    /// Tells the user how an export ended, once nothing else is being asked.
    fn follow_export(&mut self) {
        if let Some(export) = &mut self.export
            && let Some(ended) = export.take_result()
        {
            self.sharing.ended = export.place().to_owned();
            self.export = None;
            self.export_ended = Some(ended);
        }
        if matches!(self.exported, Some((_, until)) if Instant::now() >= until) {
            self.exported = None;
        }
        if self.files.is_asking() {
            return;
        }
        match self.export_ended.take() {
            Some(Ended::Done { length, level }) => {
                self.remember_export();
                let silent = dropping::exported_text(&self.export_silent);
                let text = silent.unwrap_or_else(|| exported_text(length, level));
                self.offer_share(&text);
                self.exported = Some((text, Instant::now() + EXPORTED_TIME));
            }
            Some(Ended::Silent) => {
                let silent = dropping::silent_text(&self.export_silent);
                let running = self.export_options.running.as_ref();
                let in_bars = running.is_some_and(|job| job.stretch.is_some());
                let detail = silent.unwrap_or_else(|| match &self.making {
                    Some(name) => format!("“{name}” makes no sound."),
                    None if in_bars => export_options::NOTHING_IN_BARS.into(),
                    None => "The song makes no sound.".into(),
                });
                self.files.tell("There is nothing to export", &detail);
            }
            Some(Ended::NameTaken) => {
                let [title, detail] = NAME_TAKEN;
                self.files.tell(title, detail);
            }
            Some(Ended::Failed(why)) => self.files.tell("The song could not be exported", &why),
            Some(Ended::Cancelled) | None => {}
        }
    }

    /// Shows another song, if there is one, with nothing to undo yet. Returns
    /// whether to draw again.
    fn replace_song(&mut self, song: Option<Song>, text: &mut TextSystem) -> bool {
        let Some(song) = song else { return false };
        self.cancel_drag(text);
        self.trying = None;
        self.coming = None;
        self.sound.set_playing(None, self.history.song());
        self.forget_playing();
        self.history = History::new(song);
        self.song_number += 1;
        self.reshaping = Reshaping::default();
        self.show_reshape_panel(false);
        self.stop_tidying();
        self.choosing = choosing::Choosing::default();
        self.show_choose_panel(false);
        self.loader
            .restart(self.export_wait.as_ref().map(|(wait, ..)| wait));
        self.forget_preview();
        self.sound.start_another_song();
        self.close_bars_box(false);
        self.export_options.choice = Default::default();
        self.sound.set_speed(100, self.history.song());
        // It may have an effect with the same id, whose picture is of the old song.
        self.sound_panel.choose(None);
        self.sound_panel.forget_shown();
        self.tracks.list.forget_shown();
        self.copied_effects.clear();
        self.sound_panel.can_paste = false;
        self.sound_panel.rest_levels(&mut self.tree);
        self.tracks.list.timeline().restart();
        self.score().restart();
        self.solo.clear();
        self.before = None;
        self.mixer.clear_peaks(&mut self.tree);
        self.over_at = None;
        self.close_check();
        self.choose_first();
        self.load_heights();
        self.load_played_by();
        let (song, track) = (self.song().clone(), self.tracks.chosen);
        let clip = self.tracks.clip;
        self.roll().restart(&song, track, clip);
        self.show_song();
        true
    }

    /// Returns whether to draw again.
    fn undo(&mut self, text: &mut TextSystem) -> bool {
        if self.cancel_renaming() | self.finish_typing_length(false) {
            return true;
        }
        if self.roll().is_dragging() || self.tracks.list.timeline().is_dragging() {
            // Nothing has been done yet.
            return self.cancel_drag(text);
        }
        let cancelled = self.cancel_drag(text);
        let reshaped = self.undo_reshape();
        let before = self.song().clone();
        let chosen = self.tracks.list.timeline().selection();
        let undone = self.history.undo();
        if undone {
            self.roll().expect(Cause::History);
            self.choose_after(&before);
            self.show_song();
            self.choose_again(&before, chosen);
            if let Some(chosen) = reshaped {
                self.roll().set_chosen(&chosen);
            }
        }
        undone || cancelled
    }

    /// Returns whether to draw again.
    fn redo(&mut self, text: &mut TextSystem) -> bool {
        if self.cancel_renaming() | self.finish_typing_length(false) {
            return true;
        }
        let cancelled = self.cancel_drag(text);
        self.keep_reshape();
        let before = self.song().clone();
        let chosen = self.tracks.list.timeline().selection();
        let redone = self.history.redo();
        if redone {
            self.roll().expect(Cause::History);
            self.choose_after(&before);
            self.show_song();
            self.choose_again(&before, chosen);
        }
        redone || cancelled
    }

    /// Lets go of whatever is being dragged, so that it cannot change the song
    /// again straight away. Returns whether to draw again.
    fn cancel_drag(&mut self, text: &mut TextSystem) -> bool {
        self.pressed = false;
        // The list is told, but what it answers is not heard here.
        self.dragged = None;
        self.cancel_file_drag();
        self.effect_drag = None;
        self.mixer_drag = None;
        self.tracks.list.show_drop(&mut self.tree, None);
        let mut services = Services {
            text,
            clipboard: &mut *self.clipboard,
        };
        self.tree.event(&Event::PointerCancel, &mut services).redraw
    }

    /// Makes the sound and the screen follow the changed song.
    fn show_song(&mut self) {
        self.show_notes();
        self.show_sound();
        let shown = shown_tempo(self.song());
        let tempo = self.tree.get_mut::<NumberField>(self.ids.tempo);
        let tempo = tempo.expect("this widget is a number");
        tempo.set_value(shown);
    }

    /// As [`show_song`](Self::show_song), but leaves a half-typed tempo alone.
    fn show_notes(&mut self) {
        let song = self.history.song().clone();
        let track = self.tracks.chosen;
        self.loader.follow(&song, || self.files.media());
        self.sound.choose_track(track, &song);
        self.sound.set_sounds(self.loader.sounds().clone(), &song);
        let clip = self.tracks.clip;
        self.roll().choose_clip(&song, track, clip);
        self.roll().show(&song);
        self.show_click_menu();
        self.crowding_stale = true;
        self.score_stale = true;
        self.show_solo(&song);
        self.show_timeline_files(&song);
        self.tracks.list.timeline().show(&song, track, clip);
        self.show_wave();
        self.tracks.list.show(&mut self.tree, &song, track);
        self.show_strips(&song);
        self.show_clears();
        self.show_instruments();
        self.show_instrument();
    }

    /// Makes the keys and the status line fit the instruments.
    fn show_instrument(&mut self) {
        let drums = self.roll().is_drums();
        self.keys().show_drums(drums);
        self.show_pad_keys();
        self.show_tools();
        self.unknown = unknown_text(self.history.song()).or_else(|| self.missing_text());
    }

    /// Makes the switches beside the notes agree with the roll. In steps, a click always adds a
    /// hit on the step, so Draw and Snap mean nothing.
    fn show_tools(&mut self) {
        let roll = self.roll();
        let (is_drums, steps) = (roll.is_drums(), roll.shows_steps());
        let (draws, snap) = (roll.draws(), roll.snap());
        let tools = Some([is_drums, steps, draws, snap]);
        if self.shown_tools == tools {
            return;
        }
        self.shown_tools = tools;
        let faint_if = |faint, button: Button| if faint { button.disabled() } else { button };
        for (id, button) in [
            (self.ids.steps, steps_button(steps, &self.shortcuts)),
            (
                self.ids.draw,
                faint_if(steps, draw_button(draws, &self.shortcuts)),
            ),
            (
                self.ids.snap,
                faint_if(steps, snap_button(snap, &self.shortcuts)),
            ),
        ] {
            *self.tree.get_mut(id).expect("this widget is a button") = button;
        }
    }

    /// Leaves out what this track does not have, and makes the menu of lanes agree with the
    /// roll. Returns whether that changed.
    fn show_lanes(&mut self) -> bool {
        let is_expanded = self.shell().is_expanded() || self.windows.is_out(NOTES);
        let roll = self.roll();
        let (is_drums, used) = (roll.is_drums(), roll.shows_used());
        let lanes = roll.lanes();
        let lane = lanes.iter().position(|lane| *lane == roll.lane());
        let items = lanes.into_iter().map(|lane| {
            let in_use = if roll.is_in_use(lane) { ", in use" } else { "" };
            MenuItem::new(format!("{}{in_use}", lane.name()))
        });
        let items = items.collect::<Vec<_>>();
        let mut unused = Vec::new();
        unused.extend(is_drums.then_some(self.ids.rows));
        unused.extend((!is_expanded).then_some(self.ids.lane));
        self.shell().leave_out(unused);
        // Drum tracks have their steps where they can be seen.
        let pinned = is_drums.then_some(self.ids.steps);
        self.shell().pin(pinned.into_iter().collect());
        let changed = self.set_items(self.ids.lane, items);
        let items = row_items(used, "All rows", "Used rows only");
        let changed = self.set_items(self.ids.rows, items) || changed;
        let label = if used { "Rows: Used" } else { "Rows: All" };
        let menu = self.tree.get_mut::<MenuButton>(self.ids.rows);
        let menu = menu.expect("this widget is a menu");
        let relabelled = menu.face_text() != label;
        if relabelled {
            menu.set_label(label);
        }
        let changed = changed || relabelled;
        let menu = self.tree.get_mut::<MenuButton>(self.ids.lane);
        let menu = menu.expect("this widget is a menu");
        let changed = changed || menu.chosen() != lane;
        if changed {
            menu.set_chosen(lane);
        }
        // "Pressure, in use" does not fit.
        let short = (self.roll().lane() == Lane::Pressure).then(|| Lane::Pressure.name().into());
        let menu = self.tree.get_mut::<MenuButton>(self.ids.lane);
        menu.expect("this widget is a menu").set_shows(short) || changed
    }

    /// Lets the grid follow the zoom, if it is set to, and makes its button show the size in
    /// use. Returns whether the button changed.
    fn show_grid(&mut self) -> bool {
        self.roll().follow_zoom();
        let (size, auto) = (self.roll().grid_size(), self.roll().auto_grid());
        let item = match auto {
            Some(auto) => Auto::ALL
                .iter()
                .position(|other| *other == auto)
                .map(|at| GridSize::ALL.len() + at),
            None => GridSize::ALL.iter().position(|other| *other == size),
        };
        // "1/16 triplet" after "Auto" would not fit.
        let shows = auto.map(|_| format!("Auto {}", size.name().replace(" triplet", "T")));
        let shows = shows.or_else(|| short_grid_name(size));
        let menu = self.tree.get_mut::<MenuButton>(self.ids.grid);
        let menu = menu.expect("this widget is a menu");
        let moved = menu.chosen() != item;
        if moved {
            menu.set_chosen(item);
        }
        menu.set_shows(shows) || moved
    }

    /// The key that the menu of the key is about: the chosen clip's, or the song's.
    fn shown_key(&self) -> (Option<SongKey>, bool) {
        let clip = self
            .tracks
            .clip
            .filter(|id| self.song().clip(*id).is_some());
        let own = clip.and_then(|id| self.song().clip(id)?.own_key());
        (own.unwrap_or(self.song().key()), own.is_some())
    }

    /// Makes the key's button and menu agree with the song. Returns whether that changed.
    fn show_key(&mut self) -> bool {
        let (key, own) = self.shown_key();
        let label = key.map_or_else(|| "No key".into(), SongKey::name);
        let has_clip = self.tracks.clip.is_some();
        let roll = self.tree.get::<PianoRoll>(self.ids.roll);
        let roll = roll.expect("this widget is the piano roll");
        let view = (roll.keeps_in_key(), roll.shows_only_key());
        let moves = self.moves_with_key;
        let playing = &self.playing;
        let items = key_items(key, own, has_clip, view, moves, playing, &self.shortcuts);
        let changed = self.set_items(self.ids.key, items);
        let menu = self.tree.get_mut::<MenuButton>(self.ids.key);
        let menu = menu.expect("this widget is a menu");
        if menu.face_text() == label {
            return changed;
        }
        menu.set_label(label);
        true
    }

    /// Makes the length button agree with the chosen clip. Returns whether that changed.
    fn show_length(&mut self) -> bool {
        let times = self.chosen_times();
        let usable = self.refusal(ActionId::PartLength(1)).is_none();
        let no_double = self.refusal(ActionId::DoublePart);
        if self.shown_length == Some((times, usable, no_double)) {
            return false;
        }
        self.shown_length = Some((times, usable, no_double));
        let bars = times.map(|times| times.loop_length);
        let chosen = part_length::BARS
            .iter()
            .position(|other| Some(bar_start(*other)) == bars);
        let label = bars.map_or_else(|| "Bars".into(), part_length::text);
        let menu = self.tree.get_mut::<MenuButton>(self.ids.length);
        let menu = menu.expect("this widget is a menu");
        menu.set_label(label);
        menu.set_items(length_items(usable, no_double.is_none()));
        let about = match no_double {
            Some(why) if usable => format!("{LENGTH_ABOUT} It cannot be doubled: {why}").into(),
            _ => Cow::Borrowed(LENGTH_ABOUT),
        };
        menu.set_about(about);
        menu.set_chosen(chosen);
        true
    }

    fn chosen_times(&self) -> Option<ClipTimes> {
        let clip = self.tracks.clip.and_then(|id| self.song().clip(id))?;
        Some(clip.times())
    }

    /// Makes a clip's part this long, as one step to undo.
    fn set_part_length(&mut self, id: ClipId, length: i64) {
        if self.live.is_recording() {
            self.note_message = Some("Stop recording first.".into());
            return;
        }
        let commands = part_length::set_length(self.song(), id, length);
        if commands.is_empty() {
            return;
        }
        let before = self.song().clone();
        self.history.end_step();
        let made = self.history.apply_to(None, &commands);
        self.history.end_step();
        self.note_message = Some(match made {
            Ok(_) => length_message(&before, self.song(), id),
            Err(EditError::ClipOverlap) => {
                "Another clip is in the way, so the length has not changed.".into()
            }
            Err(error) => format!("The length has not changed, because {error}."),
        });
        self.show_song();
    }

    /// Makes a clip's part twice as long, with a copy of it in the new half, as one step to
    /// undo.
    fn double_part(&mut self, id: ClipId) {
        let commands = part_length::double(self.song(), id);
        if commands.is_empty() {
            return;
        }
        self.history.end_step();
        let made = self.history.apply_to(None, &commands);
        self.history.end_step();
        self.note_message = Some(match made {
            Ok(_) => {
                let part = self
                    .song()
                    .clip(id)
                    .map_or(0, |clip| clip.times().loop_length);
                let part = part_length::words(part);
                format!("This clip is now {part} long, and the new half is a copy of the first.")
            }
            Err(error) => format!("The clip has not been doubled, because {error}."),
        });
        self.show_song();
    }

    /// Plays the chosen clip this much closer to the lines of the grid as it is now, as one
    /// step to undo. Its notes stay as they were played.
    fn set_timing(&mut self, strength: Option<u8>) {
        let Some(id) = self.tracks.clip else { return };
        self.keep_reshape();
        let grid = self.roll().grid_size();
        let timing = strength.map(|strength| Timing { grid, strength });
        let old = self.song().clip(id).and_then(Clip::timing);
        if old != timing {
            self.history.end_step();
            let made = self
                .history
                .apply_to(None, &[Command::SetTiming(id, timing)]);
            self.history.end_step();
            if let Err(error) = made {
                self.note_message = Some(format!("The timing has not changed, because {error}."));
                return;
            }
            self.show_song();
        }
        self.note_message = Some(match timing {
            Some(Timing { grid, strength }) => format!(
                "Timing: {strength}% to the {} grid. Your notes are kept as you played them.",
                grid.name()
            ),
            None => "You now hear the notes as you played them.".into(),
        });
    }

    /// Whether Quantise and Reshape are in "More", for want of room.
    fn folded_tools(&mut self) -> [bool; 2] {
        let tools = [self.ids.quantise, self.ids.reshape];
        tools.map(|tool| self.shell().is_folded(tool))
    }

    /// Whether the switch for steps, and the choice of rows, are in "More" for want of room.
    fn folded_views(&mut self) -> [bool; 2] {
        let [steps, rows] = [self.ids.steps, self.ids.rows];
        let drums = self.roll().is_drums();
        [steps, rows].map(|tool| !drums && self.shell().is_folded(tool))
    }

    /// Updates what "More" beside the notes has. Returns whether that changed.
    fn show_note_actions(&mut self) -> bool {
        let clip = self.tracks.clip.and_then(|id| self.song().clip(id));
        let timing = clip.map(Clip::timing);
        let usable = self.refusal(ActionId::Timing(None)).is_none();
        let folded = self.folded_tools();
        let [steps_folded, rows_folded] = self.folded_views();
        let roll = self.tree.get::<PianoRoll>(self.ids.roll);
        let roll = roll.expect("this widget is the piano roll");
        let ticks = [
            roll.marks_crowded(),
            roll.pitches_from_keys(),
            roll.shows_others(),
        ];
        let recording = self.live.is_recording();
        let can = |action| roll.can(action) && !(recording && action == NoteAction::PitchFromKeys);
        let chords = (roll.places_chords(), roll.chord_shape().2);
        let mut items = note_items(folded, ticks, chords, can, &self.shortcuts);
        if steps_folded {
            let turn = if roll.shows_steps() {
                "Turn steps off"
            } else {
                "Turn steps on"
            };
            items.push(MenuItem::new(turn));
        }
        if rows_folded {
            let used = roll.shows_used();
            items.extend(row_items(used, "Show all note rows", "Show only used rows"));
        }
        items.extend(timing_items(timing, usable, &self.shortcuts));
        items.extend(touch_items(self.from_keyboard.touch(), &self.shortcuts));
        items.extend(link_items(&self.shortcuts));
        self.set_items(self.ids.note_menu, items)
    }

    /// Updates what the menu behind the song's name has. Returns whether that changed.
    fn show_song_menu(&mut self) -> bool {
        let no_earlier = self.files.why_no_earlier();
        let start = self.files.has_start();
        let folded = self.shell().is_export_menu_folded();
        let mut items = song_items(
            self.shows_exporting,
            no_earlier,
            start,
            self.has_notes(),
            &self.shortcuts,
        );
        if folded {
            items.extend(export_options::song_menu_items(self.export_options.choice));
        }
        replace_items(&mut self.song_menu().menu, items)
    }

    fn song_menu(&mut self) -> &mut SongMenu {
        let menu = self.tree.get_mut(self.ids.song_menu);
        menu.expect("this widget is the song's menu")
    }

    /// Replaces the items of a menu, if they are different. Returns whether they were.
    fn set_items(&mut self, menu: WidgetId, items: Vec<MenuItem>) -> bool {
        let menu = self.tree.get_mut::<MenuButton>(menu);
        replace_items(menu.expect("this widget is a menu"), items)
    }

    /// Makes the screen agree with the sound. Returns whether it changed.
    fn refresh(&mut self) -> bool {
        self.say_what_was_refused();
        self.follow_chosen();
        let recording = self.live.is_recording();
        self.sound.set_open_ended(recording, self.history.song());
        let playing = self.sound.is_playing();
        let quiet = self.is_quiet();
        if !std::mem::replace(&mut self.quiet, quiet) && quiet {
            self.take_back_output();
        }
        let mut changed = self.show_outputs();
        self.drop_stale_try();
        changed |= self.show_phrase();
        // Another track may have been chosen, or a chord played.
        changed |= self.show_key_play();
        changed |= self.shows_playing != playing;
        if self.shows_playing != playing {
            self.shows_playing = playing;
            let button = self.tree.get_mut(self.ids.play);
            *button.expect("this widget is a button") = play_button(playing, &self.shortcuts);
            if playing {
                // The peak is the highest level since Play.
                self.mixer.clear_peaks(&mut self.tree);
                self.over_at = None;
                self.tracks.list.timeline().follow();
                self.roll().follow();
            }
        }
        let recording = self.live.is_recording();
        if recording != self.recording_awake.is_some() {
            self.recording_awake = recording.then(|| Keeper::current().hold(awake::Work::Record));
        }
        let waiting = self.sound.is_waiting();
        let lit = recording && (!waiting || self.pulse_is_lit());
        if self.shows_recording != (recording, lit, waiting) {
            self.shows_recording = (recording, lit, waiting);
            let button = self.tree.get_mut(self.ids.record);
            *button.expect("this widget is a button") =
                record_button(recording, lit, waiting, &self.shortcuts);
            changed = true;
        }
        let rubbing = self.live.rub.is_on();
        let begun = self.sound.count_left().is_none() && !self.sound.is_waiting();
        let can_rub = rubbing || playing && begun;
        let folded = self.folded_record_items((rubbing, can_rub));
        let faint = folded.as_ref().is_some_and(|folded| !folded.speed.1);
        let items = record_items(self.record_bars, folded);
        changed |= self.set_items(self.ids.record_menu, items);
        let menu = self.tree.get_mut::<MenuButton>(self.ids.record_menu);
        menu.expect("this widget is a menu").set_about(if faint {
            RECORD_ABOUT_FULL_SPEED
        } else {
            RECORD_ABOUT
        });
        changed |= self.show_speed();
        if self.shows_rubbing != (rubbing, can_rub) {
            self.shows_rubbing = (rubbing, can_rub);
            let button = self.tree.get_mut(self.ids.rub);
            *button.expect("this widget is a button") =
                rub_button(rubbing, can_rub, &self.shortcuts);
            changed = true;
        }
        let can_keep = !recording && self.live.can_keep();
        if self.shows_keep != can_keep {
            self.shows_keep = can_keep;
            let button = self.tree.get_mut(self.ids.keep);
            *button.expect("this widget is a button") = keep_button(can_keep, &self.shortcuts);
            changed = true;
        }
        let loops = self.song().loop_range().on;
        if self.shows_loop != loops {
            self.shows_loop = loops;
            let button = self.tree.get_mut(self.ids.turn_loop);
            *button.expect("this widget is a button") = loop_button(loops, &self.shortcuts);
            changed = true;
        }
        let lit = self.live.lit();
        changed |= self.keys().light(lit);
        changed |= self.roll().light(lit);
        changed |= self.light_pads();
        self.live.check_room(self.history.song());
        self.follow_played_name(Instant::now());
        let exporting = self.is_exporting();
        if self.shows_exporting != exporting {
            changed = true;
            self.shows_exporting = exporting;
            let button = self.tree.get_mut(self.ids.export);
            *button.expect("this widget is a button") = export_button(exporting, &self.shortcuts);
        }
        changed |= self.show_knob_marks();
        let items = export_options::export_items(self.export_options.choice);
        let menu = self.tree.get::<MenuButton>(self.ids.export_menu);
        if menu.is_some_and(|menu| menu.items() != items) {
            changed = true;
            self.set_items(self.ids.export_menu, items);
        }
        changed |= self.show_length();
        changed |= self.show_key();
        changed |= self.show_lanes();
        changed |= self.show_words();
        changed |= self.follow_crowding();
        self.show_note_actions();
        changed |= self.show_choose();
        let can_choose = self.roll().can(NoteAction::Choose);
        let roll = self.roll();
        let others = [roll.can(NoteAction::ShowOthers), roll.shows_others()];
        let now = [can_choose, self.choosing.open, others[0], others[1]];
        if self.shows_choose != now {
            changed = true;
            self.shows_choose = now;
            let button = self.tree.get_mut(self.ids.choose_notes);
            let new = lit_if(self.choosing.open, choose_button(can_choose));
            *button.expect("this widget is a button") = new;
            let button = self.tree.get_mut(self.ids.others);
            let new = others_button(others[0], others[1]);
            *button.expect("this widget is a button") = new;
        }
        let can_quantise = self.song().notes().next().is_some();
        let can_reshape = self.roll().can(NoteAction::Reshape);
        if self.can_reshape != (can_reshape, self.reshaping.open) {
            changed = true;
            self.can_reshape = (can_reshape, self.reshaping.open);
            let button = self.tree.get_mut(self.ids.reshape);
            let new = lit_if(self.reshaping.open, reshape_button(can_reshape));
            *button.expect("this widget is a button") = new;
        }
        if self.can_quantise != can_quantise {
            changed = true;
            self.can_quantise = can_quantise;
            let button = self.tree.get_mut(self.ids.quantise);
            *button.expect("this widget is a button") =
                quantise_button(can_quantise, &self.shortcuts);
        }
        let words = self.words_hint();
        let progress = self.export_progress();
        let exported = self.exported.as_ref().map(|(text, _)| text.clone());
        let export = progress.or(exported);
        let reading = self.loader.reading();
        let reading = reading.map(|name| format!("Reading “{}”…", crate::drop::short(&name)));
        let roll = self.roll();
        let (drums, hidden) = (roll.is_drums(), roll.hidden());
        let range = self.keys().range();
        let (draws, steps) = (self.roll().draws(), self.roll().shows_steps());
        let chosen = self.shows_notes() && self.roll().has_chosen();
        // Only while the pointer holds a key or pad.
        let loudness = self.click_words();
        let pitching = self.roll().takes_pitches().then_some(pitch_keys::ON);
        let cannot_use = self.sound.is_lost().then(|| self.outputs.cannot_use());
        let cannot_use = cannot_use.flatten();
        let sound = self
            .sound
            .message_with(self.outputs.message(), cannot_use.as_deref());
        let message = self
            .clipboard_error
            .as_deref()
            .or(self.note_message.as_deref())
            .or(sound)
            .or(self.live.message())
            .or(self.files.message())
            // A song that is not safe matters more than a shortcut.
            .or(self.settings_message)
            .or(self.from_keyboard.prompt())
            .or(self.keyboards.message());
        let hidden = hidden_text(hidden);
        // The hints show for as long as the keys do, so these must come first. What to know
        // while recording matters more than hits that do not show.
        let counts = self.sound.count_left().is_some();
        let waits = self.sound.is_waiting();
        let hint = self
            .live
            .hint(self.sound_panel.is_rack(), drums, range, counts, waits);
        let hint = hint.as_deref();
        let unkept = self
            .is_reshaping()
            .then_some("Not kept yet. Press Enter to keep it, or Escape to put it back.");
        let news = message.or(export.as_deref()).or(reading.as_deref());
        let news = news.or(self.unknown.as_deref());
        let news = news.or(loudness.as_deref());
        let soloed = self.solo_text();
        let change = self.change_text();
        // Both change what is heard, so neither line may hide the other.
        let listening = match (&change, &soloed) {
            (Some(change), Some(soloed)) => Some(format!("{change} {soloed}")),
            _ => change.or(soloed),
        };
        // What keys do now comes before what they are called.
        let news = news.or(unkept).or(pitching);
        let news = news.or(self.played_name.text());
        let news = news.or(listening.as_deref());
        let crowded = self.crowded_text();
        let news = news.or(crowded.as_deref());
        let text = news.or(hidden.as_deref().filter(|_| !recording)).or(hint);
        let text = text.or(words.as_deref());
        let is_starter = text.is_none() && self.files.is_starter();
        let status = match text {
            Some(text) => text,
            None if is_starter => "This is a starter loop. Change anything. It is yours to keep.",
            None if chosen && drums => "Arrows move the chosen hits.",
            None if chosen => {
                "Arrows move the chosen notes. Hold Shift to change their length or octave."
            }
            None if self.song().tracks().count() == Song::MOST_TRACKS => track_list::FULL,
            None if self.holds_sound() => "Drag a clip to move it. Press Space to play.",
            None if self.song().notes().next().is_none() && steps && drums => {
                "Click a step to add a hit, then press Space to play."
            }
            None if self.song().notes().next().is_none() && steps => {
                "Click a step to add a note, then press Space to play."
            }
            None if self.song().notes().next().is_none() && !draws => {
                "Double-click the grid to add a note, then press Space to play."
            }
            None if self.song().notes().next().is_none() => {
                "Click the grid to add a note, then press Space to play."
            }
            None if steps && !drums => {
                "Click or drag to add or remove notes. Drag a note up or down to change how loud it is."
            }
            None if steps => {
                "Click or drag to add or remove hits. Drag a hit up or down to change how loud it is."
            }
            None if !draws => {
                "Double-click to add or remove a note. Drag across empty space to choose several."
            }
            None if drums => "Drag a hit to move it. Right-click for more.",
            None => {
                "Drag a note or its edge. Right-click for more, or Option-right-click to cut it."
            }
        };
        let offered = self.offers_share(status);
        let label = self.tree.get_mut::<Label>(self.ids.status);
        changed |= label.expect("this widget is a label").set(status);
        self.shell().set_share(offered);
        self.shell().set_starter(is_starter);
        let (name, saved) = self.title();
        changed |= self.song_menu().show(name, !saved);
        let position = self.playing_at();
        let cursor = self.tracks.list.timeline().cursor();
        let (tempo, end) = (self.song().tempo(), self.song().end());
        let at = position.unwrap_or(cursor);
        let time = self.tree.get_mut::<Label>(self.ids.time);
        changed |= time
            .expect("this widget is a label")
            .set(&crate::go_to::clock(at, tempo));
        changed |= self.position().set_length(&crate::go_to::clock(end, tempo));
        let place = match self.sound.count_left() {
            // Only the beats that are left, so that nobody takes it for a place in the song.
            Some(left) => (left.max(1) as u64)
                .div_ceil(TICKS_PER_QUARTER as u64)
                .to_string(),
            None => self
                .live
                .bars_left()
                .unwrap_or_else(|| position_text(Some(at))),
        };
        changed |= self.position().set(&place);
        self.show_playing(position, self.playing_time()) || changed
    }

    /// Moves the playheads, and fades what is heard and what is not. Returns whether
    /// anything changed.
    fn show_playing(&mut self, position: Option<i64>, now: Instant) -> bool {
        let changed = self.tracks.list.timeline().set_playhead(position, now);
        let changed = self.follow_score(position, now) || changed;
        let heard = position.is_some() && self.is_heard(self.tracks.chosen);
        let quiet = heard.then(|| self.quiet_pitches());
        let clip = self.tracks.clip.and_then(|id| self.song().clip(id));
        let position = position.and_then(|at| clip?.times().content_at(at));
        self.roll().set_playhead(position, quiet, now) || changed
    }

    /// Tells Score where the playhead is, whichever tab shows, so that it knows what was
    /// heard when it opens. Returns whether what shows changed.
    fn follow_score(&mut self, position: Option<i64>, now: Instant) -> bool {
        let cursor = self.tracks.list.timeline().cursor();
        let (around, tempo) = (self.song().loop_range(), self.song().tempo());
        let place = self.sound.place().filter(|place| place.pass == 0);
        let since = place.map_or(0, |place| place.total.max(0));
        let changed = self
            .score()
            .follow(position, since, cursor, around, tempo, now);
        changed && self.shell().shown_panel() == SCORE
    }

    /// Gives Score the song and what is muted, if it shows and something changed.
    fn show_score(&mut self) {
        if !self.score_stale || self.shell().shown_panel() != SCORE {
            return;
        }
        self.score_stale = false;
        let song = self.history.song().clone();
        let tracks = song.tracks().map(|(id, _)| id);
        let silent = tracks.filter(|id| !self.is_heard(*id)).collect();
        self.score().set_silent(silent);
        self.score().show(&song);
    }

    fn score(&mut self) -> &mut Score {
        let score = self.tree.get_mut(self.ids.score);
        score.expect("this widget is the score")
    }

    /// The pitches of the chosen track's pads that are muted, or left out by a solo.
    fn quiet_pitches(&self) -> u128 {
        let Some(track) = self.song().track(self.tracks.chosen) else {
            return 0;
        };
        let solo = &self.sound_panel.solo;
        let soloed = track.pads().any(|(id, _)| solo.contains(&id));
        let quiet = track.pads().filter(|(id, pad)| {
            if soloed {
                !solo.contains(id)
            } else {
                pad.info().muted
            }
        });
        quiet.fold(0, |quiet, (_, pad)| quiet | 1 << pad.info().note)
    }

    /// The time by which notes and clips fade, and levels fall.
    fn playing_time(&self) -> Instant {
        #[cfg(test)]
        if let Some(time) = self.pretend_time {
            return time;
        }
        Instant::now()
    }
}

fn output_button() -> MenuButton {
    MenuButton::choice("Sound output", Vec::new(), None)
        .icon(Icon::Speaker)
        .width(shell::OUTPUT_WIDTH)
}

fn replace_items(menu: &mut MenuButton, items: Vec<MenuItem>) -> bool {
    let changed = menu.items() != items;
    if changed {
        menu.set_items(items);
    }
    changed
}

/// The keys of an action as text, which is empty if it has none.
fn shown_keys(action: ActionId, shortcuts: &Shortcuts) -> String {
    let keys = shortcuts.keys(action);
    keys.map_or(String::new(), crate::actions::Keys::shown)
}

/// A button without words. The name and keys of what it does show in its help.
fn icon_button(icon: Icon, name: &str, action: ActionId, shortcuts: &Shortcuts) -> Button {
    let mut button = Button::new(name).icon_only(icon);
    button.set_shortcut(shown_keys(action, shortcuts));
    button
}

/// The same, but lit while it is `on`.
fn lit_if(on: bool, button: Button) -> Button {
    if on { button.primary() } else { button }
}

fn play_button(playing: bool, shortcuts: &Shortcuts) -> Button {
    let (icon, name) = if playing {
        (Icon::Stop, "Stop")
    } else {
        (Icon::Play, "Play")
    };
    icon_button(icon, name, ActionId::Play, shortcuts)
}

/// Faint when there is nothing to keep, and while recording.
fn keep_button(can: bool, shortcuts: &Shortcuts) -> Button {
    let name = "Keep what you just played";
    let button = icon_button(Icon::Keep, name, ActionId::Keep, shortcuts)
        .about("Adds what you played while Record was off.");
    if can { button } else { button.disabled() }
}

/// Beside Record.
fn record_menu(bars: u8) -> MenuButton {
    MenuButton::new("Record for", record_items(bars, None))
        .arrow_only()
        .width(CLICK_MENU_WIDTH)
        .about(RECORD_ABOUT)
}

const RECORD_ABOUT: &str = "How long a recording goes on. After a set number of bars, they loop.";
/// Where the menu beside Record has the speeds too, and they are faint.
const RECORD_ABOUT_FULL_SPEED: &str = "How long a recording goes on. A song with sound files on a \
     track can only play at full speed.";

/// What the menu beside Record also has where the top bar has no room for it.
struct Folded {
    /// Whether Rub out is on, and whether it can be pressed.
    rub: (bool, bool),
    /// The speed, and whether the slower ones can be chosen.
    speed: (u8, bool),
}

fn record_items(chosen: u8, folded: Option<Folded>) -> Vec<MenuItem> {
    let items = record_file::BARS
        .map(|bars| MenuItem::new(actions::record_for_name(bars)).ticked(bars == chosen));
    let folded = folded.into_iter().flat_map(|Folded { rub, speed }| {
        let (on, can) = rub;
        let rub = MenuItem::new("Rub out").ticked(on).line_above();
        let rub = if can { rub } else { rub.disabled() };
        let speeds = speed_items(speed.0, speed.1)
            .into_iter()
            .zip(actions::SPEEDS);
        let speeds = speeds.map(|(item, percent)| {
            let name = format!("Speed: {}", actions::speed_name(percent));
            let named = MenuItem::new(name).ticked(item.is_ticked());
            let named = if item.is_disabled() {
                named.disabled()
            } else {
                named
            };
            if percent == 100 {
                named.line_above()
            } else {
                named
            }
        });
        [rub].into_iter().chain(speeds).collect::<Vec<_>>()
    });
    items.into_iter().chain(folded).collect()
}

/// Lit while rubbing out, and faint while the song is stopped.
fn rub_button(on: bool, can: bool, shortcuts: &Shortcuts) -> Button {
    let name = if on { "Stop rubbing out" } else { "Rub out" };
    let button = icon_button(Icon::Rub, name, ActionId::RubOut, shortcuts)
        .about("Hold a key or pad to remove its notes as the song passes them.");
    match can {
        true => lit_if(on, button),
        false => button.disabled(),
    }
}

/// Red while recording.
fn record_button(recording: bool, lit: bool, waiting: bool, shortcuts: &Shortcuts) -> Button {
    let name = if recording {
        "Stop recording"
    } else {
        "Record"
    };
    let button = icon_button(Icon::Record, name, ActionId::Record, shortcuts)
        .about("Records the notes you play, on your computer keyboard or a MIDI keyboard.");
    let button = lit_if(lit, button);
    // While it waits it goes on and off, which is enough movement.
    if recording && !waiting {
        button.swelling()
    } else {
        button
    }
}

/// Lit while the metronome is on.
fn click_button(on: bool, shortcuts: &Shortcuts) -> Button {
    let name = if on {
        "Turn the metronome off"
    } else {
        "Turn the metronome on"
    };
    let button = icon_button(Icon::Click, name, ActionId::Metronome, shortcuts)
        .about("A click on every beat, to help you keep time.");
    lit_if(on, button)
}

/// Beside the metronome's button.
fn export_menu() -> MenuButton {
    MenuButton::new(
        "What to export",
        export_options::export_items(Default::default()),
    )
    .arrow_only()
    .width(CLICK_MENU_WIDTH)
    .about("Export the whole song, the loop or some bars.")
}

fn click_menu(clicks: Clicks, swing: Swing) -> MenuButton {
    MenuButton::new("Count-in, click and swing", click_items(clicks, swing))
        .level(
            "Click level",
            f64::from(Clicks::MOST_LEVEL),
            clicks.level.into(),
        )
        .arrow_only()
        .width(CLICK_MENU_WIDTH)
        .boxes("Strong beats", beat_looks(clicks))
        .about("How a recording begins, what the clicks are like, and the song's swing.")
}

fn click_items(clicks: Clicks, swing: Swing) -> Vec<MenuItem> {
    let bars = (0..=Clicks::MOST_BARS).map(|bars| {
        let ticked = bars == clicks.count_in && !clicks.start_on_note;
        MenuItem::new(actions::count_in_name(bars)).ticked(ticked)
    });
    let on_note = MenuItem::new(actions::START_ON_NOTE).ticked(clicks.start_on_note);
    let only = MenuItem::new("Click only while recording")
        .ticked(clicks.only_recording)
        .line_above();
    let heading = MenuItem::new("Between the beats").disabled().line_above();
    let parts = (1..=MOST_PARTS).map(|parts| {
        MenuItem::new(actions::click_parts_name(parts)).ticked(parts == clicks.pattern.parts)
    });
    let swings = swing::Choice::all().map(|choice| {
        let item = MenuItem::new(choice.name()).ticked(choice.is(swing));
        if choice.starts_group() {
            item.line_above()
        } else {
            item
        }
    });
    let items = bars.chain([on_note, only, heading]).chain(parts);
    items.chain(swings).collect()
}

fn beat_looks(clicks: Clicks) -> Vec<BoxLook> {
    let look = |kind: &Kind| match kind {
        Kind::Strong => BoxLook::Lit,
        Kind::Silent => BoxLook::Off,
        Kind::Ordinary | Kind::Between => BoxLook::Plain,
    };
    clicks.pattern.beats.iter().map(look).collect()
}

/// Beside the tempo.
fn speed_menu(percent: u8, usable: bool) -> MenuButton {
    MenuButton::new("Speed", speed_items(percent, usable))
        .arrow_only()
        .width(CLICK_MENU_WIDTH)
        .about(speed_about(usable))
}

fn speed_items(chosen: u8, usable: bool) -> Vec<MenuItem> {
    let item = |percent| {
        let item = MenuItem::new(actions::speed_name(percent)).ticked(percent == chosen);
        if usable || percent == 100 {
            item
        } else {
            item.disabled()
        }
    };
    actions::SPEEDS.map(item).into_iter().collect()
}

fn speed_about(usable: bool) -> &'static str {
    if usable {
        "Plays the song slower, without changing its tempo."
    } else {
        "A song with sound files on a track can only play at full speed."
    }
}

/// Shows that the song plays slower, and puts it back.
fn slow_button(percent: u8) -> Button {
    let name = actions::speed_name(percent);
    lit_if(
        true,
        Button::new(name).about("Press to play at full speed again."),
    )
}

fn undo_button(shortcuts: &Shortcuts) -> Button {
    icon_button(Icon::Undo, "Undo", ActionId::Undo, shortcuts)
}

fn redo_button(shortcuts: &Shortcuts) -> Button {
    icon_button(Icon::Redo, "Redo", ActionId::Redo, shortcuts)
}

fn find_button(shortcuts: &Shortcuts) -> Button {
    icon_button(Icon::Find, "Find", ActionId::Find, shortcuts)
        .about("Search for anything the app can do.")
}

fn expand_button(expanded: bool, shortcuts: &Shortcuts) -> Button {
    let (icon, name, about) = if expanded {
        let about = "Shares the window with the song again.";
        (Icon::Shrink, "Shrink", about)
    } else {
        let about = "Gives the notes more room, and shows how loud each one is.";
        (Icon::Expand, "Expand", about)
    };
    icon_button(icon, name, ActionId::Expand, shortcuts).about(about)
}

/// The tabs while this one shows.
fn tab_names(holds_sound: bool, shown: usize) -> &'static [&'static str] {
    let all: &[&str; 5] = if holds_sound { &SOUND_TABS } else { &TABS };
    &all[..if shown == WORDS { all.len() } else { WORDS }]
}

/// What gives the section of this tab a window.
fn window_action(tab: usize) -> ActionId {
    match tab {
        NOTES => ActionId::NotesWindow,
        SOUND => ActionId::SoundWindow,
        _ => ActionId::MixerWindow,
    }
}

fn own_window_button(tab: usize, shortcuts: &Shortcuts) -> Button {
    let name = "Open in its own window";
    icon_button(Icon::OwnWindow, name, window_action(tab), shortcuts)
        .about("You can put it beside the song or on another screen.")
}

/// A menu of what has no button of its own.
fn more_menu(items: Vec<MenuItem>) -> MenuButton {
    MenuButton::new("More", items).icon_only(Icon::More)
}

fn key_button() -> MenuButton {
    MenuButton::new("No key", Vec::new())
        .width(KEY_WIDTH)
        .icon_when_narrow(Icon::Sharp)
        .about("The key of the song. The notes that fit it are lighter.")
}

fn tempo_field(song: &Song) -> NumberField {
    let range = Tempo::MIN as u32..=Tempo::MAX as u32;
    NumberField::new("Tempo", " bpm", range, shown_tempo(song)).width(TEMPO_WIDTH)
}

const LENGTH_ABOUT: &str =
    "How long this clip is before it repeats. Choose Other to type any length.";

/// How many bars the chosen clip's part has. [`Studio::show_length`] fills it in.
fn length_button() -> MenuButton {
    MenuButton::choice("Bars", length_items(false, false), None)
        .width(LENGTH_WIDTH)
        .about(LENGTH_ABOUT)
}

fn length_items(usable: bool, can_double: bool) -> Vec<MenuItem> {
    let items = part_length::BARS.iter().map(|bars| {
        let item = MenuItem::new(part_length::text(bar_start(*bars)));
        if usable { item } else { item.disabled() }
    });
    let double = MenuItem::new("Double").line_above();
    let double = if can_double {
        double
    } else {
        double.disabled()
    };
    let other = MenuItem::new("Other…");
    let items = items.chain([double, if usable { other } else { other.disabled() }]);
    items.collect()
}

/// What the button shows for a size whose name would not fit it. "1/16 dotted" is wider than
/// it in the Mac's font.
fn short_grid_name(size: GridSize) -> Option<String> {
    let name = size.name().strip_suffix(" dotted")?;
    Some(format!("{name} dot"))
}

fn grid_button(chosen: GridSize) -> MenuButton {
    let sizes = GridSize::ALL.iter().map(|size| {
        let item = MenuItem::new(size.name());
        match size {
            GridSize::QuarterTriplet => item.line_above().under("Triplets"),
            GridSize::EighthTriplet | GridSize::SixteenthTriplet => item.under("Triplets"),
            GridSize::QuarterDotted | GridSize::EighthDotted | GridSize::SixteenthDotted => {
                item.under("Dotted")
            }
            GridSize::Five | GridSize::Seven => item.under("Five or seven"),
            _ => item,
        }
    });
    let automatic = Auto::ALL.iter().map(|auto| {
        let item = MenuItem::new(auto.name());
        if *auto == Auto::Straight {
            item.line_above()
        } else {
            item
        }
    });
    let items = sizes.chain(automatic).collect();
    let chosen = GridSize::ALL.iter().position(|size| *size == chosen);
    let mut button = MenuButton::choice("Grid", items, chosen)
        .width(GRID_WIDTH)
        .about("How far apart the grid lines are. Snap and Quantise both use them.");
    button.set_shows(chosen.and_then(|at| short_grid_name(GridSize::ALL[at])));
    button
}

/// The choice of rows, then the two ways to add one, which only mean something while only
/// those in use show.
fn row_items(used: bool, all: &str, only: &str) -> Vec<MenuItem> {
    let mut items = vec![
        MenuItem::new(all).ticked(!used),
        MenuItem::new(only).ticked(used),
    ];
    items.extend([true, false].map(|above| {
        let side = if above { "above" } else { "below" };
        let item = MenuItem::new(format!("Add a row {side}"));
        if used { item } else { item.disabled() }
    }));
    items
}

fn rows_button() -> MenuButton {
    MenuButton::new("Rows: All", Vec::new())
        .width(ROWS_WIDTH)
        .about("Show every note row, or only the rows that have notes.")
}

fn lane_button() -> MenuButton {
    MenuButton::choice("Lane", Vec::new(), None)
        .width(LANE_WIDTH)
        .about(
            "What to show below the notes: how loud they are, or what the pedal or a wheel does.",
        )
        .also(usual_names::LANE)
}

/// What to say after a part's length changed.
fn length_message(before: &Song, song: &Song, id: ClipId) -> String {
    let (Some(old), Some(clip)) = (before.clip(id), song.clip(id)) else {
        return String::new();
    };
    let times = clip.times();
    let part = times.loop_length;
    let length = part_length::words(part);
    let hides = part < old.times().loop_length && clip.notes().any(|(_, note)| note.start >= part);
    if hides {
        format!("This clip is now {length} long. Notes after that are hidden, not deleted.")
    } else if times.length > part {
        format!("This clip is now {length} long, and repeats to fill the loop.")
    } else {
        format!("This clip is now {length} long.")
    }
}

/// Lit while the track shows steps.
fn steps_button(on: bool, shortcuts: &Shortcuts) -> Button {
    let name = if on {
        "Turn steps off"
    } else {
        "Turn steps on"
    };
    let button = Button::new("Steps")
        .width(STEPS_WIDTH)
        .named(name)
        .shortcut(shown_keys(ActionId::Steps, shortcuts))
        .about(
            "Shows a box for every step, to click a beat together. The hits stay the same when \
             you turn it off.",
        );
    lit_if(on, button)
}

/// Lit while one click adds a note.
fn draw_button(on: bool, shortcuts: &Shortcuts) -> Button {
    let name = if on { "Turn draw off" } else { "Turn draw on" };
    let button = icon_button(Icon::Draw, name, ActionId::Draw, shortcuts)
        .about("While this is lit, one click adds a note. While it is off, a double click does.");
    lit_if(on, button)
}

/// Lit while notes line up with the grid.
fn snap_button(on: bool, shortcuts: &Shortcuts) -> Button {
    let name = if on { "Turn snap off" } else { "Turn snap on" };
    let button = icon_button(Icon::Snap, name, ActionId::Snap, shortcuts)
        .about("While this is lit, notes you add or move line up with the grid.");
    lit_if(on, button)
}

/// Lit while the loop is on.
fn loop_button(on: bool, shortcuts: &Shortcuts) -> Button {
    let name = if on {
        "Turn the loop off"
    } else {
        "Turn the loop on"
    };
    let button = icon_button(Icon::Loop, name, ActionId::Loop, shortcuts)
        .about("Repeats the part of the song below the loop's bar.");
    lit_if(on, button)
}

fn keys_button(shortcuts: &Shortcuts) -> Button {
    Button::new("Keys")
        .width(KEYS_WIDTH)
        .shortcut(shown_keys(ActionId::ShowKeys, shortcuts))
        .about("Play notes with the letters on your computer keyboard.")
}

/// Faint while the part has no notes.
fn reshape_button(can: bool) -> Button {
    let button = Button::new("Reshape").width(RESHAPE_WIDTH).about(
        "Changes the chosen notes all at once, such as backwards or twice as fast. You hear \
         the result before you keep it.",
    );
    if can { button } else { button.disabled() }
}

/// Faint while the part has no notes.
fn choose_button(can: bool) -> Button {
    let button = Button::new("Choose…")
        .width(CHOOSE_WIDTH)
        .about("Chooses notes that are alike, such as every quiet hat or every second kick.");
    if can { button } else { button.disabled() }
}

/// Lit while other parts show.
fn others_button(can: bool, on: bool) -> Button {
    let button = Button::new("Other tracks")
        .width(OTHERS_WIDTH)
        .about("Shows the notes of other tracks faintly. Click one to go to its clip.");
    let button = lit_if(on, button);
    if can { button } else { button.disabled() }
}

/// Faint while there is nothing to quantise.
fn quantise_button(can: bool, shortcuts: &Shortcuts) -> Button {
    let action = ActionId::Note(NoteAction::Quantise);
    let button = Button::new("Quantise")
        .width(QUANTISE_WIDTH)
        .shortcut(shown_keys(action, shortcuts))
        .about(
            "Tidies timing. Moves each note to its nearest grid line: the chosen notes, or all \
             of them if none are chosen. It happens once per press, and Undo takes it back.",
        );
    if can { button } else { button.disabled() }
}

fn export_button(exporting: bool, shortcuts: &Shortcuts) -> Button {
    let icon = if exporting {
        Icon::Cancel
    } else {
        Icon::Export
    };
    let name = if exporting { "Cancel" } else { "Export" };
    icon_button(icon, name, ActionId::Export, shortcuts).about(if exporting {
        ""
    } else {
        "Saves the song as a sound file that you can share, and says how loud it is. LUFS is \
         the usual unit of loudness. It is close to a dB, and 0 is as loud as a file can be."
    })
}

/// What to say if this version does not have every instrument in the song.
fn unknown_text(song: &Song) -> Option<String> {
    let is_known = |kind: &str| {
        // Without making one, because this runs after every edit.
        [
            Track::SYNTH,
            drum_kit::ID,
            Track::RACK,
            sampler::ID,
            Track::RECORDED,
            Track::SOUND,
        ]
        .contains(&kind)
            || known_instrument(kind).is_some()
    };
    let mut tracks = song.tracks().map(|(_, track)| track);
    let is_silent = |track: &&Track| {
        !is_known(track.kind()) || track.pads().any(|(_, pad)| !is_known(pad.kind()))
    };
    let name = track_list::short_name(tracks.find(is_silent)?.info());
    Some(format!(
        "“{name}” has an instrument that this version of Echea does not have, so it is \
         silent."
    ))
}

/// What to say about hits that no row shows.
fn hidden_text(count: usize) -> Option<String> {
    Some(match count {
        0 => return None,
        1 => "1 note on this track has no drum, so it is not shown.".into(),
        _ => format!("{count} notes on this track have no drum, so they are not shown."),
    })
}

fn exported_text(length: Duration, level: Option<Level>) -> String {
    let seconds = length.as_secs_f64().round();
    let plural = if seconds == 1.0 { "" } else { "s" };
    let mut text = format!("Exported. The sound lasts {seconds} second{plural}.");
    if let Some(Level { loudness, peak }) = level {
        let (loudness, peak) = (tenths(loudness), tenths(peak));
        let above = if peak > 0.0 { "+" } else { "" };
        let said = |number: f32| format!("{number:.1}").replace('-', "−");
        let (loudness, peak) = (said(loudness), said(peak));
        text += &format!(" Loudness {loudness} LUFS, highest peak {above}{peak} dB.");
    }
    text
}

/// To one decimal place, without a zero that has a minus sign.
fn tenths(number: f32) -> f32 {
    (number * 10.0).round() / 10.0 + 0.0
}

/// The tempo as the top bar shows it, which is always a whole number.
fn shown_tempo(song: &Song) -> u32 {
    song.tempo().bpm().round() as u32
}

/// The bar, beat and step, all counted from 1.
fn position_text(ticks: Option<i64>) -> String {
    let step = ticks.unwrap_or(0) / TICKS_PER_SIXTEENTH;
    format!("{}.{}.{}", step / 16 + 1, step / 4 % 4 + 1, step % 4 + 1)
}

#[cfg(test)]
impl<O: Output> Studio<O> {
    fn playhead(&self) -> Option<i64> {
        self.tree.get::<PianoRoll>(self.ids.roll)?.playhead()
    }

    fn status(&self) -> &str {
        self.tree
            .get::<Label>(self.ids.status)
            .map_or("", Label::text)
    }
}

#[cfg(test)]
mod action_tests;
#[cfg(test)]
mod all_effects_tests;
#[cfg(test)]
mod auto_grid_tests;
#[cfg(test)]
mod awake_tests;
#[cfg(test)]
mod card_tests;
#[cfg(test)]
mod change_key_tests;
#[cfg(test)]
mod check_tests;
#[cfg(test)]
mod choose_tests;
#[cfg(test)]
mod click_loudness_tests;
#[cfg(test)]
mod clip_tests;
#[cfg(test)]
mod cloud_tests;
#[cfg(test)]
mod compressor_tests;
#[cfg(test)]
mod context_tests;
#[cfg(test)]
mod copy_track_tests;
#[cfg(test)]
mod count_tests;
#[cfg(test)]
mod crowded_tests;
#[cfg(test)]
mod details_tests;
#[cfg(test)]
pub mod drop_tests;
#[cfg(test)]
mod drum_row_tests;
#[cfg(test)]
mod drum_tests;
#[cfg(test)]
mod earlier_tests;
#[cfg(test)]
mod effect_tests;
#[cfg(test)]
mod end_marker_tests;
#[cfg(test)]
mod export_option_tests;
#[cfg(test)]
mod export_tests;
#[cfg(test)]
mod feedback_tests;
#[cfg(test)]
pub(crate) mod file_tests;
#[cfg(test)]
mod group_tests;
#[cfg(test)]
mod grow_tests;
#[cfg(test)]
mod height_tests;
#[cfg(test)]
mod info_tests;
#[cfg(test)]
mod instrument_tests;
#[cfg(test)]
mod keep_tests;
#[cfg(test)]
mod kept_tests;
#[cfg(test)]
mod key_tests;
#[cfg(test)]
mod kit_tests;
#[cfg(test)]
mod knob_tests;
#[cfg(test)]
mod lane_key_tests;
#[cfg(test)]
mod lane_tests;
#[cfg(test)]
mod layout_tests;
#[cfg(test)]
mod length_tests;
#[cfg(test)]
mod limiter_tests;
#[cfg(test)]
mod live_sound_tests;
#[cfg(test)]
mod live_tests;
#[cfg(test)]
mod lock_tests;
#[cfg(test)]
mod loop_tests;
#[cfg(test)]
mod loudness_tests;
#[cfg(test)]
mod make_way_tests;
#[cfg(test)]
mod melody_step_tests;
#[cfg(test)]
mod menu_tests;
#[cfg(test)]
mod midi_tests;
#[cfg(test)]
mod mixer_effect_tests;
#[cfg(test)]
mod mixer_tests;
#[cfg(test)]
mod movement_tests;
#[cfg(test)]
mod new_sound_tests;
#[cfg(test)]
mod note_move_tests;
#[cfg(test)]
mod note_off_tests;
#[cfg(test)]
mod note_tests;
#[cfg(test)]
mod output_tests;
#[cfg(test)]
mod pad_copy_tests;
#[cfg(test)]
mod pad_group_tests;
#[cfg(test)]
mod pad_key_tests;
#[cfg(test)]
mod pad_tests;
#[cfg(test)]
mod pad_track_tests;
#[cfg(test)]
mod panel_tests;
#[cfg(test)]
mod phrase_tests;
#[cfg(test)]
mod pitch_key_tests;
#[cfg(test)]
mod played_by_tests;
#[cfg(test)]
mod played_name_tests;
#[cfg(test)]
mod playing_tests;
#[cfg(test)]
mod pointer_tests;
#[cfg(test)]
mod practise_tests;
#[cfg(test)]
mod recent_tests;
#[cfg(test)]
mod recorded_tests;
#[cfg(test)]
mod reflow_tests;
#[cfg(test)]
mod reshape_tests;
#[cfg(test)]
mod row_tests;
#[cfg(test)]
mod rub_tests;
#[cfg(test)]
mod run_tests;
#[cfg(test)]
mod score_tests;
#[cfg(test)]
mod second_copy_tests;
#[cfg(test)]
mod set_take_tests;
#[cfg(test)]
mod share_tests;
#[cfg(test)]
mod shortcut_tests;
#[cfg(test)]
mod soften_tests;
#[cfg(test)]
mod solo_tests;
#[cfg(test)]
mod song_sounds_tests;
#[cfg(test)]
mod sound_tests;
#[cfg(test)]
mod starter_tests;
#[cfg(test)]
mod steadiness_tests;
#[cfg(test)]
mod step_tests;
#[cfg(test)]
mod stop_all_tests;
#[cfg(test)]
mod stretch_tests;
#[cfg(test)]
mod swing_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod theme_tests;
#[cfg(test)]
mod timeline_screen_tests;
#[cfg(test)]
mod timeline_sound_tests;
#[cfg(test)]
mod timeline_tests;
#[cfg(test)]
mod track_tests;
#[cfg(test)]
mod waveform_tests;
#[cfg(test)]
mod window_tests;
#[cfg(test)]
mod zoom_tests;
