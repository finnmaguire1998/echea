//! What each action does, whether it can be done now, and the box that finds them.

use crate::actions::{KeyChoice, LoopEdit};
use crate::auto_grid::{self, Auto};
use crate::export_choice::Which;
use fq_devices::{
    drum_kit, one_drum,
    presets::{KITS, PRESETS},
    sampler,
};
use fq_format::Version;
use fq_model::{Key, OutOfRange, Scale, Spread, change_key, semitones};
use fq_model::{Timing, Track};
use fq_time::bar_start;
use fq_ui::finder::{Finder, Row};

use super::in_key::{KeyPlaying, PlayMode};
use crate::effect_row::ON_NOTES;

use super::*;
use crate::knobs::Does;
use crate::touch::Touch;
use crate::{
    actions::{Entry, Keys, RECENT, all, find},
    drop::Over,
    effect_row::{self, Request as AskedOfRow},
    mixer::Asked as InStrip,
    mixer::Request,
    recent_file,
    reshape::ToolKind,
    row_height::Height,
    track_list::{Choice, Request as Asked, short_name},
};
use crate::{
    pads::{Choice as PadChoice, Way},
    sound_panel::added_from_menu,
};

/// The box that finds actions, and what it found.
#[derive(Default)]
pub struct Finding {
    /// The box lists these earlier saves, with their dates, and not actions.
    earlier: Option<Vec<(Version, String)>>,
    /// What each row stands for.
    pub rows: Vec<ActionId>,
    /// Used from the box since the app opened, latest first.
    recent: Vec<ActionId>,
    /// Had the keyboard before the box opened.
    pub back: Option<WidgetId>,
}

pub fn finder() -> Finder {
    Finder::new(
        "Find an action",
        "What do you want to do?",
        "Nothing matches that. Try another word.",
    )
}

fn earlier_finder() -> Finder {
    Finder::new(
        "Earlier saves",
        "Which save do you want?",
        "No save matches that.",
    )
    .with_hint("↑ ↓ choose     Enter opens it     Esc closes")
}

/// What the menu behind the song's name has. `start` is whether there is a starting song to
/// give up.
pub fn song_actions(start: bool) -> Vec<ActionId> {
    let mut actions = vec![
        ActionId::New,
        ActionId::Open,
        ActionId::Save,
        ActionId::EarlierSaves,
        ActionId::SecondCopy,
        ActionId::ImportMidi,
        ActionId::SaveClipMidi,
        ActionId::SaveSongMidi,
        ActionId::SongSounds,
        ActionId::UseAsStart,
    ];
    if start {
        actions.push(ActionId::StartBlank);
    }
    actions.push(ActionId::Export);
    actions.push(ActionId::SongDetails);
    actions
}

/// One for each of [`song_actions`]. `no_earlier` says why there is no earlier save to open,
/// if there is none. `has_notes` is whether the chosen clip, and then the song, has any.
pub fn song_items(
    exporting: bool,
    no_earlier: Option<&str>,
    start: bool,
    has_notes: [bool; 2],
    shortcuts: &Shortcuts,
) -> Vec<MenuItem> {
    let items = song_actions(start).into_iter().map(|action| {
        let item = MenuItem::new(match action {
            ActionId::New => "New",
            ActionId::Open => "Open",
            ActionId::Save => "Save",
            ActionId::EarlierSaves => "Earlier saves",
            ActionId::SecondCopy => "Second copy…",
            ActionId::ImportMidi => "Import MIDI file…",
            ActionId::SaveClipMidi => "Save clip as MIDI file…",
            ActionId::SaveSongMidi => "Save song as MIDI file…",
            ActionId::SongSounds => "Sounds in this song…",
            ActionId::UseAsStart => "Use this song for new songs",
            ActionId::StartBlank => "Start new songs blank again",
            ActionId::SongDetails => "Song details…",
            _ if exporting => "Cancel export",
            _ => "Export",
        });
        let item = with_keys(item, action, shortcuts);
        match (action, no_earlier) {
            (
                ActionId::ImportMidi
                | ActionId::SongSounds
                | ActionId::UseAsStart
                | ActionId::Export,
                _,
            ) => item.line_above(),
            // The reason is where keys would show, so there is room for only a few words.
            (ActionId::EarlierSaves, Some(why)) => {
                let never_saved = why == crate::files::NEVER_SAVED;
                let why = if never_saved {
                    "Save first"
                } else {
                    "None yet"
                };
                item.shortcut(why).disabled()
            }
            (ActionId::SaveClipMidi, _) if !has_notes[0] => item.disabled(),
            (ActionId::SaveSongMidi, _) if !has_notes[1] => item.disabled(),
            _ => item,
        }
    });
    items.collect()
}

/// What the menu beside Export does, by the place of the item.
fn export_action(item: usize) -> Option<ActionId> {
    let parts = [Which::Whole, Which::Loop, Which::Bars].map(ActionId::ExportPart);
    parts.into_iter().chain([ActionId::ExportFade]).nth(item)
}

/// What "More" beside the notes has. Quantise and Reshape are there while their own buttons
/// do not fit, which `folded` says for each.
pub fn note_actions(folded: [bool; 2]) -> Vec<NoteAction> {
    let mut actions = NoteAction::ALL.to_vec();
    let extra = [NoteAction::Quantise, NoteAction::Reshape];
    let folded = extra.into_iter().zip(folded).filter(|(_, folded)| *folded);
    actions.extend(folded.map(|(action, _)| action));
    actions
}

/// What the items about rows stand for, in their order.
const ROW_ACTIONS: [ActionId; 4] = [
    ActionId::Rows(false),
    ActionId::Rows(true),
    ActionId::AddRow(true),
    ActionId::AddRow(false),
];
const DRUM_ROWS: &str = "Drum tracks show every drum.";

/// One for each of [`note_actions`]. Those that cannot be used now are faint.
pub fn note_items(
    folded: [bool; 2],
    ticks: [bool; 3],
    chords: (bool, bool),
    can: impl Fn(NoteAction) -> bool,
    shortcuts: &Shortcuts,
) -> Vec<MenuItem> {
    let items = note_actions(folded).into_iter().map(|action| {
        // Beside the notes, it is clear what these are about.
        let name = match action {
            NoteAction::ChooseAll => "Choose all",
            NoteAction::Delete => "Delete",
            _ => note_name(action),
        };
        let mut item = with_keys(MenuItem::new(name), ActionId::Note(action), shortcuts);
        let starts_tools =
            action == NoteAction::Quantise || action == NoteAction::Reshape && !folded[0];
        match action {
            NoteAction::MarkCrowded => item = item.ticked(ticks[0]),
            NoteAction::PitchFromKeys => item = item.ticked(ticks[1]),
            NoteAction::ShowOthers => item = item.ticked(ticks[2]),
            _ => {}
        }
        if action == NoteAction::Chords {
            item = item.ticked(chords.0);
        }
        if action == NoteAction::ChordSpread {
            item = item.ticked(chords.1);
        }
        let starts_group = matches!(
            action,
            NoteAction::OctaveUp
                | NoteAction::PlayChosen
                | NoteAction::OpenUp
                | NoteAction::Chords
                | NoteAction::Fit
        );
        if starts_tools || starts_group {
            item = item.line_above();
        }
        if can(action) { item } else { item.disabled() }
    });
    items.collect()
}

/// What the menu of the key has, one for each of [`KeyChoice::all`]. `view` is whether notes
/// are kept in key, and whether only the key's rows show.
pub fn key_items(
    key: Option<Key>,
    own: bool,
    has_clip: bool,
    view: (bool, bool),
    moves: bool,
    playing: &KeyPlaying,
    shortcuts: &Shortcuts,
) -> Vec<MenuItem> {
    let scale = key.map_or(Scale::Major, |key| key.scale);
    let items = KeyChoice::all().map(|choice| {
        let (name, ticked) = match choice {
            KeyChoice::None => ("No key".into(), key.is_none()),
            KeyChoice::Root(root) => {
                let name = Key::new(root, scale).note_name(root);
                (name, key.is_some_and(|key| key.root() == root))
            }
            KeyChoice::Scale(other) => {
                let name = capital(other.name());
                (name, key.is_some_and(|key| key.scale == other))
            }
            KeyChoice::Keep => ("Keep notes in key".into(), view.0),
            KeyChoice::Only => ("Show only the key's notes".into(), view.1),
            KeyChoice::Move => ("Move notes with the key".into(), moves),
            KeyChoice::Part => ("Only for this clip".into(), own),
            KeyChoice::Find => ("Find the key from my notes".into(), false),
            KeyChoice::InKey => ("Play in key".into(), playing.mode == Some(PlayMode::Notes)),
            KeyChoice::Chords => (
                "One key plays a chord".into(),
                playing.mode == Some(PlayMode::Chords),
            ),
            KeyChoice::Size(size) => (
                format!("Chords of {size} notes"),
                playing.chords.size == size,
            ),
            KeyChoice::Spread => (
                "Spread chords out".into(),
                playing.chords.spread == Spread::Open,
            ),
            KeyChoice::Smooth => ("Move smoothly between chords".into(), playing.chords.smooth),
            KeyChoice::Next => ("Show what fits next".into(), playing.next),
        };
        let item = with_keys(MenuItem::new(name), ActionId::Key(choice), shortcuts).ticked(ticked);
        let starts = matches!(
            choice,
            KeyChoice::Root(0)
                | KeyChoice::Scale(Scale::Major)
                | KeyChoice::Find
                | KeyChoice::Keep
                | KeyChoice::InKey
        );
        let item = if starts { item.line_above() } else { item };
        let only_for_chords = matches!(
            choice,
            KeyChoice::Size(_) | KeyChoice::Spread | KeyChoice::Smooth | KeyChoice::Next
        );
        if choice == KeyChoice::Part && !has_clip
            || only_for_chords && playing.mode != Some(PlayMode::Chords)
        {
            item.disabled()
        } else {
            item
        }
    });
    items.collect()
}

fn capital(name: &str) -> String {
    let mut letters = name.chars();
    let first = letters.next().map(|first| first.to_uppercase().to_string());
    first.unwrap_or_default() + letters.as_str()
}

/// Whether a track's notes stay where they are when the key changes: drums, and a sound
/// from a file that is only ever played on one pitch, which is most likely a loop or a hit.
pub(super) fn stays_put(track: &Track) -> bool {
    let notes = track.clips().flat_map(|(_, clip)| clip.notes());
    let mut pitches = notes.map(|(_, note)| note.pitch);
    let first = pitches.next();
    track.kind() == drum_kit::ID
        || track.kind() == Track::RACK
        || track.zone().is_some() && pitches.all(|pitch| Some(pitch) == first)
}

/// What the status line says after the notes have moved.
fn moved_to_key(clips: usize, from: SongKey, to: SongKey) -> String {
    let s = |count: usize| if count == 1 { "" } else { "s" };
    let by = semitones(from, to);
    let how_far = match usize::from(by.unsigned_abs()) {
        0 => String::new(),
        far => {
            let way = if by > 0 { "up" } else { "down" };
            format!(", {far} semitone{} {way}", s(far))
        }
    };
    let (from, to) = (from.name(), to.name());
    format!(
        "Moved {clips} clip{} from {from} to {to}{how_far}.",
        s(clips)
    )
}

/// How strong the timing of a clip can be made in the app. `None` is as played.
pub const TIMINGS: [Option<u8>; 4] = [None, Some(50), Some(75), Some(100)];

/// What "More" beside the notes has after [`note_items`], one for each of [`TIMINGS`]. The one
/// that `chosen` has gets a tick, if there is a clip.
pub fn timing_items(
    chosen: Option<Option<Timing>>,
    usable: bool,
    shortcuts: &Shortcuts,
) -> Vec<MenuItem> {
    let chosen = chosen.map(|timing| timing.map(|timing| timing.strength));
    let mut items = TIMINGS.map(|strength| {
        let item = MenuItem::new(timing_name(strength)).ticked(chosen == Some(strength));
        let item = with_keys(item, ActionId::Timing(strength), shortcuts);
        if usable { item } else { item.disabled() }
    });
    items[0] = items[0].clone().line_above();
    items.into()
}

/// What "More" beside the notes has after the timings, one for each touch of a MIDI
/// keyboard. The chosen one has a tick.
pub fn touch_items(chosen: Touch, shortcuts: &Shortcuts) -> Vec<MenuItem> {
    let mut items = Touch::ALL.map(|touch| {
        let item = MenuItem::new(touch.name()).ticked(touch == chosen);
        with_keys(item, ActionId::Touch(touch), shortcuts)
    });
    items[0] = items[0].clone().line_above();
    items.into()
}

/// What is listed after the touches, to connect buttons and see what is connected.
const LINKS: [ActionId; 4] = [
    ActionId::ConnectButton(Does::Play),
    ActionId::ConnectButton(Does::Record),
    ActionId::ConnectButton(Does::Loop),
    ActionId::ConnectedList,
];

/// What the menu beside the notes has about a keyboard's knobs and buttons.
pub fn link_items(shortcuts: &Shortcuts) -> Vec<MenuItem> {
    let mut items =
        LINKS.map(|action| with_keys(MenuItem::new(link_name(action)), action, shortcuts));
    items[0] = items[0].clone().line_above();
    items.into()
}

fn link_name(action: ActionId) -> &'static str {
    match action {
        ActionId::ConnectButton(Does::Play) => "Connect a button for Play",
        ActionId::ConnectButton(Does::Record) => "Connect a button for Record",
        ActionId::ConnectButton(Does::Loop) => "Connect a button for Loop",
        _ => "Connected knobs and buttons",
    }
}

fn timing_name(strength: Option<u8>) -> String {
    match strength {
        None => "Timing: as played".into(),
        Some(strength) => format!("Timing: {strength}% to the grid"),
    }
}

fn with_keys(item: MenuItem, action: ActionId, shortcuts: &Shortcuts) -> MenuItem {
    match shortcuts.keys(action) {
        Some(keys) => item.shortcut(keys.shown()),
        None => item,
    }
}

/// What a menu calls a count-in of this many bars.
/// For the list of the menu beside Record, and the box that finds actions.
pub(super) fn record_for_name(bars: u8) -> String {
    match bars {
        0 => "Record until I stop".into(),
        1 => "Record 1 bar".into(),
        bars => format!("Record {bars} bars"),
    }
}

/// The choices in the menu beside the tempo.
pub(super) const SPEEDS: [u8; 4] = [100, 90, 75, 50];

/// What an item of the menu beside the metronome does. [`click_items`] has the same order.
fn click_choice(item: usize) -> Option<ActionId> {
    let bars = usize::from(Clicks::MOST_BARS);
    // A heading comes before the parts of a beat.
    match item.checked_sub(bars + 1) {
        None => u8::try_from(item).ok().map(ActionId::CountIn),
        Some(0) => Some(ActionId::StartOnNote),
        Some(1) => Some(ActionId::ClickOnlyRecording),
        Some(2) => None,
        Some(after) if after <= 2 + usize::from(MOST_PARTS) => {
            u8::try_from(after - 2).ok().map(ActionId::ClickParts)
        }
        // The swings of the song come last.
        Some(after) => {
            let place = after - 3 - usize::from(MOST_PARTS);
            swing::Choice::all().nth(place).map(ActionId::Swing)
        }
    }
}

pub(super) const START_ON_NOTE: &str = "Start when I play";

/// What the menu beside the metronome calls each choice of clicks between the beats.
pub(super) fn click_parts_name(parts: u8) -> &'static str {
    match parts {
        2 => "Halves",
        3 => "Thirds",
        4 => "Quarters",
        _ => "Nothing",
    }
}

/// The same for the menu beside the tempo.
pub(super) fn speed_name(percent: u8) -> &'static str {
    match percent {
        90 => "90%",
        75 => "75%",
        50 => "50%",
        _ => "Full",
    }
}

pub(super) fn count_in_name(bars: u8) -> String {
    match bars {
        0 => "No count-in".into(),
        1 => "Count in 1 bar".into(),
        bars => format!("Count in {bars} bars"),
    }
}

fn note_name(action: NoteAction) -> &'static str {
    match action {
        NoteAction::ChooseAll => "Choose all notes",
        NoteAction::Cut => "Cut",
        NoteAction::Copy => "Copy",
        NoteAction::Paste => "Paste",
        NoteAction::Duplicate => "Duplicate",
        NoteAction::Delete => "Delete the chosen notes",
        NoteAction::SwitchOff => "Switch off",
        NoteAction::Join => "Join",
        NoteAction::ToKey => "Move to the key",
        NoteAction::PitchFromKeys => "Pitch from keys",
        NoteAction::OctaveUp => "Octave up",
        NoteAction::OctaveDown => "Octave down",
        NoteAction::StretchLonger => "Stretch longer",
        NoteAction::StretchShorter => "Stretch shorter",
        NoteAction::EditLane => "Edit the lane with keys",
        NoteAction::Fit => "Show the whole clip",
        NoteAction::ClearMoves => "Clear movements",
        NoteAction::Quantise => "Quantise",
        NoteAction::Reshape => "Reshape",
        NoteAction::Choose => "Choose notes…",
        NoteAction::ChooseRow => "Choose this row",
        NoteAction::AddRow => "Add this row to the choice",
        NoteAction::PlayChosen => "Play the chosen notes",
        NoteAction::ShowOthers => "Show other tracks",
        NoteAction::SwitchPart => "Go to a track behind",
        NoteAction::OpenUp => "Open up low notes",
        NoteAction::MarkCrowded => "Mark crowded low notes",
        NoteAction::Row(choice) => choice.name_in_find(),
        NoteAction::Tidy => "Tidy up notes…",
        NoteAction::Chords => "Place whole chords",
        NoteAction::ChordSize => "Next chord: 3, 4 or 5 notes",
        NoteAction::ChordTurn => "Next chord: turn upside down",
        NoteAction::ChordSpread => "Next chord: spread out",
        NoteAction::ChordTry => "Try the next chord of the key",
        NoteAction::ChangeChord => "Change the chord",
    }
}

impl<O: Output> Studio<O> {
    /// Everything that can be listed now, with the names it has now.
    pub(super) fn entries(&mut self) -> Vec<Entry> {
        let tracks = self.song().tracks();
        let tracks: Vec<_> = tracks.map(|(id, _)| ActionId::ChooseTrack(id)).collect();
        let mut actions = all();
        // The instruments from packs, after the app's own sounds.
        let last = actions
            .iter()
            .rposition(|a| matches!(a, ActionId::Preset(_)));
        let place = last.map_or(actions.len(), |place| place + 1);
        let recorded = self
            .packs
            .items()
            .into_iter()
            .map(|item| ActionId::Preset(item.id));
        actions.splice(place..place, recorded);
        let effects = self.effect_ids().into_iter().map(ActionId::ShowEffect);
        // The recent songs, after what else is about the song.
        let last = actions.iter().rposition(|a| a.group() == "Song");
        let place = last.map_or(actions.len(), |place| place + 1);
        let recent = (0..self.files.recent().len()).map(|n| ActionId::OpenRecent(n as u8));
        actions.splice(place..place, recent);
        if !self.files.has_start() {
            actions.retain(|action| *action != ActionId::StartBlank);
        }
        if !self.has_address {
            actions.retain(|action| *action != ActionId::SendFeedback);
        }
        // Each after the others of its group.
        for (next, more) in [("Sounds", effects.collect()), ("Effects", tracks)] {
            let place = actions.iter().position(|action| action.group() == next);
            let place = place.unwrap_or(actions.len());
            actions.splice(place..place, more);
        }
        let entries = actions.into_iter().map(|action| Entry {
            action,
            name: self.name_of(action),
            reason: match action {
                // It is only listed so that people can change its keys.
                ActionId::Find => Some("This is already open."),
                _ => self.refusal(action),
            },
        });
        entries.collect()
    }

    pub(super) fn name_of(&mut self, action: ActionId) -> String {
        let either = |now: bool, yes: &str, no: &str| if now { yes } else { no }.to_owned();
        let name = match action {
            ActionId::Play => return either(self.is_playing(), "Stop", "Play"),
            ActionId::PlayOn => "Play from where it stopped",
            ActionId::StopAll => "Stop all sound",
            ActionId::Record => {
                return either(self.live.is_recording(), "Stop recording", "Record");
            }
            ActionId::RecordFor(bars) => return record_for_name(bars),
            ActionId::RubOut => {
                return either(self.live.rub.is_on(), "Stop rubbing out", "Rub out");
            }
            ActionId::Keep => "Keep what you just played",
            ActionId::Undo => "Undo",
            ActionId::Redo => "Redo",
            ActionId::New => "New song",
            ActionId::Open => "Open a song",
            ActionId::OpenRecent(place) => {
                let names = recent_file::names(self.files.recent());
                let name = names.get(usize::from(place));
                return format!("Open {}", name.map_or("", String::as_str));
            }
            ActionId::ClearRecent => "Clear this list",
            ActionId::Save => "Save",
            ActionId::SaveAs => "Save as",
            ActionId::EarlierSaves => "Earlier saves",
            ActionId::SecondCopy => "Second copy",
            ActionId::UseAsStart => "Use this song for new songs",
            ActionId::StartBlank => "Start new songs blank again",
            ActionId::ImportMidi => "Import MIDI file",
            ActionId::SaveClipMidi => "Save clip as MIDI file",
            ActionId::SaveSongMidi => "Save song as MIDI file",
            ActionId::Metronome => {
                let on = self.sound.has_metronome();
                return either(on, "Turn the metronome off", "Turn the metronome on");
            }
            ActionId::CountIn(bars) => return count_in_name(bars),
            ActionId::Swing(swing::Choice::Straight) => "Swing: straight",
            ActionId::Swing(choice) => return format!("Swing: {}", choice.name()),
            ActionId::ClickOnlyRecording => {
                let only = self.sound.clicks().only_recording;
                return either(
                    only,
                    "Click whenever the song plays",
                    "Click only while recording",
                );
            }
            ActionId::StartOnNote => START_ON_NOTE,
            ActionId::ClickParts(1) => "No clicks between the beats",
            ActionId::ClickParts(2) => "Click on halves of a beat",
            ActionId::ClickParts(3) => "Click on thirds of a beat",
            ActionId::ClickParts(_) => "Click on quarters of a beat",
            ActionId::Speed(100) => "Play at full speed",
            ActionId::Speed(90) => "Play at 90% speed",
            ActionId::Speed(75) => "Play at 75% speed",
            ActionId::Speed(_) => "Play at half speed",
            ActionId::GoToBar => "Go to a bar",
            ActionId::Loop => {
                let on = self.song().loop_range().on;
                return either(on, "Turn the loop off", "Turn the loop on");
            }
            ActionId::LoopClip => "Loop the chosen clip",
            ActionId::LoopEdit(edit) => match edit {
                LoopEdit::Later => "Move the loop on",
                LoopEdit::Earlier => "Move the loop back",
                LoopEdit::Longer => "Loop twice as long",
                LoopEdit::Shorter => "Loop half as long",
                LoopEdit::StartHere => "Loop starts here",
                LoopEdit::EndHere => "Loop ends here",
            },
            ActionId::DeleteClip => "Delete the chosen clip",
            ActionId::SplitClips => "Split at the cursor",
            ActionId::LockClips => {
                let chosen = self.chosen_for_lock();
                return either(
                    self.all_locked(&chosen),
                    "Unlock the chosen clips",
                    "Lock the chosen clips",
                );
            }
            ActionId::FindSound => "Find the sound file of the clip",
            ActionId::Export => {
                return either(self.is_exporting(), "Cancel the export", "Export");
            }
            ActionId::ShareLast => "Share last export",
            ActionId::ExportAgain => "Export again",
            ActionId::ExportPart(Which::Whole) => "Export from start to end",
            ActionId::ExportPart(Which::Loop) => "Export only the loop",
            ActionId::ExportPart(Which::Bars) => "Export from bar to bar",
            ActionId::ExportFade => "Let the last sounds fade",
            ActionId::CheckSong => "Check the song",
            ActionId::StartEmpty => "Start empty",
            ActionId::SongDetails => "Song details",
            ActionId::Find => "Find an action",
            ActionId::SendFeedback => "Send feedback",
            ActionId::SongSounds => "Sounds in this song",
            ActionId::HeldShortcuts => {
                let hides = self.hides_held_shortcuts;
                return either(
                    hides,
                    "Show shortcuts while I hold ⌘",
                    "Stop showing shortcuts while I hold ⌘",
                );
            }
            ActionId::ShowTour => "Show me around",
            ActionId::ShowNotes => "Show Notes",
            ActionId::ShowSound => "Show Sound",
            ActionId::ShowMixer => "Show Mixer",
            ActionId::NotesWindow => {
                let out = self.has_window(Place::Notes);
                return either(out, "Put Notes back", "Open Notes in its own window");
            }
            ActionId::SoundWindow => {
                let out = self.has_window(Place::Sound);
                return either(out, "Put Sound back", "Open Sound in its own window");
            }
            ActionId::ShowScore => "Show Score",
            ActionId::ShowWords => "Show Words",
            ActionId::WordsFull => "Show words in the full window",
            ActionId::MarkLine => "Start this line of the words here",
            ActionId::LineBar => "Type the bar of this line of the words",
            ActionId::MixerWindow => {
                let out = self.has_window(Place::Mixer);
                return either(
                    out,
                    "Put the Mixer back",
                    "Open the Mixer in its own window",
                );
            }
            ActionId::ClearPeak => "Clear the peak",
            ActionId::AllEffects => "All effects",
            ActionId::ClearSolo => "Clear every solo",
            ActionId::ClearMutes => "Clear every mute",
            ActionId::Solo => {
                let soloed = self.solo.contains(&self.tracks.chosen);
                return either(soloed, "Stop soloing the track", "Solo the track");
            }
            ActionId::Expand => {
                let expanded = self.shell().is_expanded();
                return either(expanded, "Shrink the panel", "Expand the panel");
            }
            ActionId::ClickLoudness => "Loudness from where I click",
            ActionId::NameChords => {
                let on = self.played_name.is_on();
                return either(
                    on,
                    "Stop naming the chords you play",
                    "Name the chords you play",
                );
            }
            ActionId::ShowKeys => {
                let panel = self.tree.get::<NotesPanel>(self.ids.notes);
                let shown = panel.is_some_and(|panel| panel.show_keys);
                return either(shown, "Hide the on-screen keys", "Show the on-screen keys");
            }
            ActionId::Instruments => {
                let open = self.shell().instruments_open();
                return either(open, "Hide the instruments", "Show the instruments");
            }
            ActionId::ShowFiles => "Show your files",
            ActionId::SearchPanel => "Search instruments and files",
            ActionId::ZoomIn => "Zoom in",
            ActionId::ZoomOut => "Zoom out",
            ActionId::WindowZoomIn => "Zoom the window in",
            ActionId::WindowZoomOut => "Zoom the window out",
            ActionId::WindowZoomReset => "Window at actual size",
            ActionId::Theme(theme) => return format!("Theme: {}", theme.name()),
            ActionId::MatchMac => "Theme: Match the Mac",
            ActionId::RestoreShortcuts => "Restore all shortcuts",
            ActionId::Louder => match self.roll().lane_for_keys() {
                Lane::Loudness => "Louder",
                Lane::Pedal => "Hold the pedal",
                Lane::Bend => "Bend up",
                Lane::Wheel => "More wheel",
                Lane::Pressure => "More pressure",
                Lane::Swell => "Swell up",
            },
            ActionId::Quieter => match self.roll().lane_for_keys() {
                Lane::Loudness => "Quieter",
                Lane::Pedal => "Lift the pedal",
                Lane::Bend => "Bend down",
                Lane::Wheel => "Less wheel",
                Lane::Pressure => "Less pressure",
                Lane::Swell => "Swell down",
            },
            ActionId::ShowLane(lane) => return format!("Show {}", lane.name().to_lowercase()),
            ActionId::Steps => {
                return either(self.roll().shows_steps(), "Turn steps off", "Turn steps on");
            }
            ActionId::Rows(false) => "Show all note rows",
            ActionId::Rows(true) => "Show only used note rows",
            ActionId::AddRow(true) => "Add a row above",
            ActionId::AddRow(false) => "Add a row below",
            ActionId::Draw => {
                return either(self.roll().draws(), "Turn draw off", "Turn draw on");
            }
            ActionId::Snap => {
                return either(self.roll().snap(), "Turn snap off", "Turn snap on");
            }
            ActionId::Note(NoteAction::Fit) if self.zooms_song(action) => "Show the whole song",
            ActionId::Note(action) => note_name(action),
            ActionId::Timing(strength) => return timing_name(strength),
            ActionId::Touch(touch) => touch.name(),
            ActionId::ConnectKnob => "Connect a knob",
            ActionId::DisconnectKnob => "Disconnect knob",
            ActionId::UsualValue => "Back to the usual value",
            ActionId::ScrollTurnsDials => "Scrolling turns dials",
            ActionId::ConnectButton(_) | ActionId::ConnectedList => link_name(action),
            ActionId::Grid(size) => return format!("Grid: {}", size.name()),
            ActionId::AutoGrid(auto) => return format!("Grid: {}", auto.name()),
            ActionId::FinerGrid => "Finer grid",
            ActionId::CoarserGrid => "Coarser grid",
            ActionId::Key(choice) => return self.key_name(choice),
            ActionId::Reshape(kind) => return format!("Reshape: {}", kind.name()),
            ActionId::PartLength(bars) => {
                return format!("Length: {}", part_length::text(bar_start(bars)));
            }
            ActionId::PartLengthOther => "Length: other…",
            ActionId::DoublePart => "Double the clip",
            ActionId::AddTrack(kind) if kind == drum_kit::ID => "Add a drum track",
            ActionId::AddTrack(kind) if kind == Track::SYNTH => "Add a synth track",
            ActionId::AddTrack(_) => "Add a track",
            ActionId::AddSound => "Add a sound file",
            ActionId::AddPlayed => "Add a sound file played by notes",
            ActionId::ReplaceSound => "Replace the sound",
            ActionId::MuteTrack => {
                let track = self.song().track(self.tracks.chosen);
                let muted = track.is_some_and(|track| track.info().muted);
                return either(muted, "Unmute the track", "Mute the track");
            }
            ActionId::Track(choice) => match choice {
                Choice::Rename => "Rename the track",
                Choice::Duplicate => "Duplicate track",
                Choice::DuplicateEmpty => "Duplicate without clips",
                Choice::Lock => {
                    let track = self.song().track(self.tracks.chosen);
                    let locked = track.is_some_and(Track::is_locked);
                    return either(locked, "Unlock the track", "Lock the track");
                }
                Choice::Up => "Move the track up",
                Choice::Down => "Move the track down",
                Choice::Delete => "Delete the track",
                Choice::PlayedBy => "Choose the keyboard that plays the track",
            },
            ActionId::Height(height) => match height {
                Height::Folded => "Fold the track",
                Height::Normal => "Reset the track's height",
                Height::Tall => "Make the track tall",
            },
            ActionId::AllHeights(height) => match height {
                Height::Folded => "Fold all tracks",
                Height::Normal => "Reset every track's height",
                Height::Tall => "Make all tracks tall",
            },
            ActionId::ChooseTrack(id) => {
                let track = self.song().track(id);
                let name = track.map_or(String::new(), |track| short_name(track.info()));
                return format!("Track: {name}");
            }
            ActionId::AddEffect(kind) if kind == fq_devices::echo::ID => "Add an echo",
            ActionId::AddEffect(kind) if kind == fq_devices::filter::ID => {
                // A synth has a filter of its own.
                return either(
                    self.sound_panel.is_synth(),
                    "Add a track filter",
                    "Add a filter",
                );
            }
            ActionId::AddPanel(panel) => {
                return format!("Add panel: {}", panel.name());
            }
            ActionId::AddWave => "Add wave",
            ActionId::AddEffect(kind) if kind == fq_devices::utility::ID => "Add a utility effect",
            ActionId::AddEffect(kind) if kind == fq_devices::tone::ID => "Add a tone effect",
            ActionId::AddEffect(kind) if kind == fq_devices::reverb::ID => "Add a reverb",
            ActionId::AddEffect(kind) if kind == fq_devices::crush::ID => "Add a crush effect",
            ActionId::AddEffect(kind) if kind == fq_devices::drive::ID => "Add a drive effect",
            ActionId::AddEffect(kind) if kind == fq_devices::compressor::ID => "Add a compressor",
            ActionId::AddEffect(kind) if kind == fq_devices::limiter::ID => "Add a limiter",
            ActionId::AddEffect(kind) if kind == fq_devices::equaliser::ID => "Add an equaliser",
            ActionId::AddEffect(kind) if kind == fq_devices::soften_s::ID => "Add Soften S",
            ActionId::AddEffect(kind) if kind == fq_devices::cloud::ID => "Add a cloud",
            ActionId::AddEffect(kind) if kind == fq_devices::halo::ID => "Add a halo",
            ActionId::AddEffect(kind) if kind == fq_devices::smear::ID => "Add a smear",
            ActionId::AddEffect(kind) if kind == ON_NOTES.1 => "Add an arpeggiator",
            ActionId::AddEffect(_) => "Add an effect",
            ActionId::Effect(choice) => match choice {
                effect_row::Choice::Switch => {
                    let effect = self.sound_panel.chosen();
                    let effect = effect.and_then(|id| self.song().effect(id));
                    let off = effect.is_some_and(|effect| !effect.is_on());
                    return either(off, "Turn the effect on", "Turn the effect off");
                }
                effect_row::Choice::HearChange => {
                    let effect = self.sound.change_of(self.song());
                    let hears = effect.is_some() && effect == self.sound_panel.chosen();
                    let only = "Hear only what the effect changes";
                    return either(hears, "Hear everything again", only);
                }
                effect_row::Choice::Duplicate => "Duplicate effect",
                effect_row::Choice::Copy => "Copy the effect",
                effect_row::Choice::CopyAll => "Copy all effects",
                effect_row::Choice::Earlier => "Move the effect earlier",
                effect_row::Choice::Later => "Move the effect later",
                effect_row::Choice::Remove => "Remove the effect",
            },
            ActionId::PasteEffect => "Paste effect",
            ActionId::ShowInstrument => "Show the instrument",
            ActionId::MoreInstruments => "More instruments…",
            ActionId::ShowEffect(id) => return format!("Effect: {}", self.effect_name(id)),
            ActionId::AddDrum(drum) => {
                let place = one_drum::DRUMS.get(usize::from(drum));
                return format!("Add a pad: {}", place.map_or("", |place| place.name));
            }
            ActionId::Pad(choice) => {
                let pad = self.chosen_pad();
                let muted = pad.as_ref().is_some_and(|(_, info)| info.muted);
                // As choosing it does: it stops only if every chosen pad is soloed.
                let chosen = self.sound_panel.chosen_pads();
                let solo = !chosen.is_empty()
                    && chosen.iter().all(|id| self.sound_panel.solo.contains(id));
                return match choice {
                    PadChoice::Mute => either(muted, "Unmute the pad", "Mute the pad"),
                    PadChoice::Solo => either(solo, "Stop soloing the pad", "Solo the pad"),
                    PadChoice::Copy => "Copy the pad".into(),
                    PadChoice::Paste => "Paste onto the pad".into(),
                    PadChoice::Color => "Change the pad's colour".into(),
                    PadChoice::MoveOut => "Move the pad to its own track".into(),
                    PadChoice::CopyOut => "Copy the pad to its own track".into(),
                    _ => "Remove the pad".into(),
                };
            }
            ActionId::MovePad(way) => match way {
                Way::Left => "Move the pad left",
                Way::Right => "Move the pad right",
                Way::Up => "Move the pad up",
                Way::Down => "Move the pad down",
            },
            ActionId::Preset(id) if crate::packs::seen(id).is_some() => {
                let name = crate::packs::seen(id).map_or("", |item| item.name);
                return format!("Sound: {name}");
            }
            ActionId::Preset(id) => {
                let preset = PRESETS.iter().chain(KITS).find(|preset| preset.id == id);
                return format!("Sound: {}", preset.map_or("", |preset| preset.name));
            }
        };
        name.into()
    }

    /// Why an action would do nothing now.
    pub(super) fn refusal(&mut self, action: ActionId) -> Option<&'static str> {
        const CHOOSE: &str = "Choose a note first.";
        const CHOOSE_CLIP: &str = "Choose a clip first.";
        const NO_NOTES: &str = "There are no notes.";
        let (can, reason) = match action {
            ActionId::EarlierSaves => return self.files.why_no_earlier(),
            ActionId::OpenRecent(place) => (
                usize::from(place) < self.files.recent().len(),
                "That song is no longer in the list.",
            ),
            ActionId::ClearRecent => (!self.files.recent().is_empty(), "The list is empty."),
            ActionId::StartBlank => (self.files.has_start(), "New songs already start blank."),
            // Cheap, because the menus ask this often.
            ActionId::SaveClipMidi => (self.has_notes()[0], "Choose a clip with notes first."),
            ActionId::SaveSongMidi => (self.has_notes()[1], "Add a note first."),
            ActionId::PlayOn => (!self.is_playing(), "The song is already playing."),
            ActionId::Undo => (self.history.can_undo(), "There is nothing to undo."),
            ActionId::Redo => (self.history.can_redo(), "There is nothing to redo."),
            ActionId::ClearPeak => (self.mixer.has_peak(), "There is no peak to clear."),
            ActionId::ClearSolo => (self.solos_and_mutes()[0], "Nothing is soloed."),
            ActionId::ClearMutes => (self.solos_and_mutes()[1], "Nothing is muted."),
            ActionId::RubOut => (
                self.live.rub.is_on() || self.sound.is_playing(),
                "Play the song first.",
            ),
            ActionId::Keep if self.live.is_recording() => (false, "Your notes are being recorded."),
            ActionId::Keep => (self.live.can_keep(), "Play something first."),
            ActionId::ShareLast => (self.can_share(), "Export the song first."),
            ActionId::ExportFade => {
                let part = self.export_options.choice.which != Which::Whole;
                (part, "The whole song always fades.")
            }
            ActionId::ExportAgain if self.is_exporting() => (false, "An export is running."),
            ActionId::ExportAgain if self.song().notes().next().is_none() => {
                (false, "Add a note first.")
            }
            ActionId::ExportAgain => (self.last_export().is_some(), "Export the song first."),
            ActionId::Export => {
                let can = self.is_exporting() || self.has_something_to_export();
                (can, "Add a note first.")
            }
            ActionId::FinerGrid => {
                let can = auto_grid::finer(self.roll().grid_size()).is_some();
                (can, "There is no finer grid.")
            }
            ActionId::CoarserGrid => {
                let can = auto_grid::coarser(self.roll().grid_size()).is_some();
                (can, "There is no coarser grid.")
            }
            ActionId::Key(KeyChoice::Part) => {
                let notes = self.tracks.clip.and_then(|id| self.song().clip(id));
                (notes.is_some(), CHOOSE_CLIP)
            }
            ActionId::LoopClip | ActionId::DeleteClip => (self.tracks.clip.is_some(), CHOOSE_CLIP),
            ActionId::LockClips => {
                let clip = self.tracks.clip;
                let sound = clip.is_some_and(|clip| self.song().sound_clip(clip).is_some());
                let reason = if sound {
                    "A clip of sound is locked with its track."
                } else {
                    CHOOSE_CLIP
                };
                (!self.chosen_for_lock().is_empty(), reason)
            }
            ActionId::FindSound => {
                let lost = self.tracks.clip.is_some_and(|clip| self.is_lost(clip));
                (lost, "Choose a missing or damaged clip.")
            }
            ActionId::SplitClips => {
                let chosen = self.tracks.list.timeline().selection();
                let song = self.song();
                let is_sound = |id: &fq_model::ClipId| song.sound_clip(*id).is_some();
                let can = chosen.is_empty() || !chosen.iter().all(is_sound);
                (can, "A clip of sound cannot be split yet.")
            }
            ActionId::LoopEdit(edit) => return self.why_not_loop(edit),
            ActionId::DoublePart => {
                let why = match self.tracks.clip.filter(|_| self.chosen_times().is_some()) {
                    None => Some(CHOOSE_CLIP),
                    Some(_) if self.live.is_recording() => Some("Stop recording first."),
                    Some(clip) => part_length::cannot_double(self.song(), clip),
                };
                return why;
            }
            ActionId::PartLength(_) | ActionId::PartLengthOther => match self.chosen_times() {
                None => (false, CHOOSE_CLIP),
                _ if self.live.is_recording() => (false, "Stop recording first."),
                Some(times) => (
                    part_length::can_change(times),
                    "This clip starts partway through its notes.",
                ),
            },
            ActionId::WindowZoomIn => (self.zoom.can_go_closer(), self.zoom.why_not_closer()),
            ActionId::WindowZoomOut => {
                (self.zoom.can_go_further(), "This is as far out as it goes.")
            }
            ActionId::WindowZoomReset => {
                (!self.zoom.is_usual(), "This is already the actual size.")
            }
            ActionId::Timing(_) if self.chosen_times().is_none() => (false, CHOOSE_CLIP),
            ActionId::Timing(_) => (!self.live.is_recording(), "Stop recording first."),
            ActionId::StartEmpty => (self.files.is_starter(), "The starter loop is not open."),
            ActionId::Expand => (self.shell().can_expand(), "The window is too small."),
            ActionId::Instruments | ActionId::ShowFiles | ActionId::SearchPanel => (
                self.shell().has_room_for_instruments(),
                "The window is too narrow.",
            ),
            ActionId::AddPanel(_) if !self.sound_panel.is_synth() => {
                (false, "Only the synth has panels.")
            }
            ActionId::AddPanel(panel) => {
                (!self.sound_panel.has_panel(panel), "It is already added.")
            }
            ActionId::ConnectKnob => return self.knob_refusal(false),
            ActionId::DisconnectKnob => return self.knob_refusal(true),
            ActionId::UsualValue => return self.usual_refusal(),
            // The clipboard is only read when Paste is asked for, so nothing is refused here.
            ActionId::Note(NoteAction::Copy | NoteAction::Paste) if self.acts_on_dial(action) => {
                return None;
            }
            ActionId::AddWave if !self.sound_panel.is_synth() => {
                (false, "Only the synth has waves.")
            }
            ActionId::AddWave => (
                self.sound_panel.next_wave().is_some(),
                "A sound can have four waves.",
            ),
            ActionId::RestoreShortcuts => {
                (!self.shortcuts.are_default(), "None have been changed.")
            }
            ActionId::AddDrum(_) => (self.sound_panel.is_rack(), "Only drum tracks have pads."),
            ActionId::Pad(PadChoice::MoveOut | PadChoice::CopyOut)
                if self.sound_panel.pad().is_some() =>
            {
                let count = self.song().tracks().count();
                (count < Song::MOST_TRACKS, track_list::FULL)
            }
            ActionId::Pad(PadChoice::Paste) if self.copied_pad.is_none() => {
                (false, "Copy a pad first.")
            }
            ActionId::Pad(_) => (self.sound_panel.pad().is_some(), "Choose a pad first."),
            ActionId::MovePad(way) => match self.sound_panel.pad() {
                Some(pad) => (
                    self.pad_beside(pad, way).is_some(),
                    "The pad is at the edge.",
                ),
                None => (false, "Choose a pad first."),
            },
            // Any track can take one, unless its notes are for drums.
            ActionId::Preset(_) if self.holds_sound() => (
                self.song().tracks().count() < Song::MOST_TRACKS,
                track_list::FULL,
            ),
            ActionId::Preset(id) if self.packs.find(id).is_some() => (
                self.may_become(Track::RECORDED),
                "This track has notes for drums.",
            ),
            ActionId::Preset(id) => (
                self.sound_panel.has_preset(id),
                if KITS.iter().any(|kit| kit.id == id) {
                    "Only drum tracks have these kits."
                } else {
                    "Only synth tracks have these sounds."
                },
            ),
            _ if self.zooms_song(action) => return None,
            ActionId::ZoomIn | ActionId::ZoomOut => (self.roll().has_clip(), CHOOSE_CLIP),
            ActionId::Rows(_) => (!self.roll().is_drums(), DRUM_ROWS),
            ActionId::AddRow(_) if self.roll().is_drums() => (false, DRUM_ROWS),
            ActionId::AddRow(_) => (self.roll().shows_used(), "Show only the used rows first."),
            ActionId::Draw | ActionId::Snap => {
                (!self.roll().shows_steps(), "Turn steps off first.")
            }
            ActionId::Louder | ActionId::Quieter => {
                let roll = self.roll();
                (roll.has_target() || roll.lane_place().is_some(), CHOOSE)
            }
            ActionId::ShowLane(lane) => {
                if !lane.is_for_drums() && self.roll().is_drums() {
                    (false, "Drums have only loudness and swells.")
                } else {
                    // A window that is too low to expand the notes gives them all its room
                    // already. That is enough, unless the piano keys take some of it.
                    let has_room = self.shell().can_expand() || !self.has_keys_below();
                    (has_room, "Hide the piano keys first.")
                }
            }
            ActionId::Note(note) if self.effect_with_keys(action).is_some() => {
                // Copy is only the effect's where it can be done.
                let reason = (note == NoteAction::Paste)
                    .then(|| self.paste_refusal())
                    .flatten();
                (reason.is_none(), reason.unwrap_or_default())
            }
            ActionId::Note(note) if self.acts_on_clips(action) => self.can_arrange(note),
            ActionId::Note(note) if self.pad_with_keys(action).is_some() => {
                let pad = self
                    .pad_with_keys(action)
                    .and_then(|note| self.pad_on(note));
                if note == NoteAction::Copy {
                    (pad.is_some(), "This pad is empty.")
                } else {
                    (self.copied_pad.is_some(), "Copy a pad first.")
                }
            }
            ActionId::Note(action) => {
                let recording = self.live.is_recording();
                let records = recording && action == NoteAction::PitchFromKeys;
                let roll = self.roll();
                let reason = match action {
                    _ if !roll.has_clip() => CHOOSE_CLIP,
                    NoteAction::ChooseAll
                    | NoteAction::Choose
                    | NoteAction::Quantise
                    | NoteAction::Reshape
                    | NoteAction::Tidy => NO_NOTES,
                    NoteAction::Paste => "Copy a note first.",
                    NoteAction::SwitchOff => CHOOSE,
                    NoteAction::ChooseRow | NoteAction::AddRow => "No notes are on this row.",
                    NoteAction::PlayChosen => CHOOSE,
                    NoteAction::ShowOthers => "Drum tracks cannot show other tracks.",
                    NoteAction::SwitchPart => "Show other tracks first.",
                    NoteAction::Join if roll.is_drums() => "Hits have no length to join.",
                    NoteAction::Join => "Choose two notes of one pitch.",
                    NoteAction::PitchFromKeys if roll.is_drums() => "Drums have no pitch.",
                    NoteAction::PitchFromKeys => "Stop recording first.",
                    NoteAction::ToKey if roll.is_drums() => "Drums have no key.",
                    NoteAction::ToKey => "No note is outside the key.",
                    NoteAction::ClearMoves if roll.has_target() => "These notes do not move.",
                    NoteAction::OpenUp => "No low notes crowd each other.",
                    NoteAction::EditLane => "Show the pedal or a wheel first.",
                    NoteAction::StretchLonger | NoteAction::StretchShorter
                        if roll.shows_steps() =>
                    {
                        "Turn steps off first."
                    }
                    NoteAction::StretchLonger => "Choose notes that can stretch further.",
                    NoteAction::StretchShorter => "Choose notes that can stretch closer.",
                    _ if !roll.has_chosen() => CHOOSE,
                    NoteAction::OctaveUp | NoteAction::OctaveDown if roll.is_drums() => {
                        "Drums have no octaves."
                    }
                    NoteAction::OctaveUp => "They cannot go any higher.",
                    NoteAction::OctaveDown => "They cannot go any lower.",
                    NoteAction::Row(_) if !roll.shows_steps() => {
                        "Show the steps of a drum track first."
                    }
                    NoteAction::Row(_) => "That row has no hits.",
                    _ => CHOOSE,
                };
                (roll.can(action) && !records, reason)
            }
            ActionId::Reshape(kind) => {
                let notes = self.reshape_notes();
                let melody = kind == ToolKind::NewMelody;
                let keyless = melody && self.clip_key().is_none();
                let roll = self.roll();
                let drums = roll.is_drums();
                let keyless = keyless && !drums;
                let refusal = kind.refusal(&notes, drums);
                let refusal = refusal.or(keyless.then_some("Choose a key first."));
                let reason = match refusal {
                    _ if !roll.has_clip() => CHOOSE_CLIP,
                    Some(refusal)
                        if !notes.is_empty() || drums || keyless || kind.has_to_have_drums() =>
                    {
                        refusal
                    }
                    _ => NO_NOTES,
                };
                // The others change the notes there are.
                let writes = melody || kind == ToolKind::Spread;
                let something = writes || !notes.is_empty();
                (
                    roll.can(NoteAction::Reshape) && refusal.is_none() && something,
                    reason,
                )
            }
            ActionId::AddTrack(_) | ActionId::AddSound | ActionId::AddPlayed => {
                let count = self.song().tracks().count();
                (count < Song::MOST_TRACKS, track_list::FULL)
            }
            ActionId::ReplaceSound => {
                let track = self.song().track(self.tracks.chosen);
                let can = track.is_some_and(|track| track.kind() == sampler::ID);
                let can = can || self.sound_panel.pad().is_some();
                (can, "This track does not play a sound file.")
            }
            ActionId::Track(choice) => {
                let (place, count) = (self.chosen_place(), self.song().tracks().count());
                match choice {
                    Choice::Rename => (
                        self.tracks.list.is_shown(&self.tree),
                        "The list of tracks is hidden.",
                    ),
                    Choice::Lock => (true, ""),
                    Choice::Duplicate | Choice::DuplicateEmpty => {
                        let id = self.tracks.chosen;
                        let room = if choice == Choice::Duplicate {
                            self.song().room_to_copy(id)
                        } else {
                            self.song().room_to_copy_without_clips(id)
                        };
                        match room {
                            Ok(()) => (true, ""),
                            Err(EditError::TooManyTracks) => (false, "A song can have 16 tracks."),
                            Err(EditError::TooManyClips) => {
                                (false, "The song has no room for more clips.")
                            }
                            Err(EditError::TooManyPads) => {
                                (false, "The song has no room for more pads.")
                            }
                            Err(EditError::TooManyEchoesAndReverbs) => {
                                (false, effect_row::SONG_FULL)
                            }
                            Err(_) => (false, "The song has no room for more notes."),
                        }
                    }
                    Choice::Up => (place > 0, "This is the first track."),
                    Choice::Down => (place + 1 < count, "This is the last track."),
                    Choice::Delete => (count > 1, "A song needs at least one track."),
                    Choice::PlayedBy => (
                        self.tracks.list.is_shown(&self.tree),
                        "The list of tracks is hidden.",
                    ),
                }
            }
            ActionId::AddEffect(kind) if kind == ON_NOTES.1 && !self.sound_panel.is_synth() => {
                (false, "Only the synth can have an arpeggiator.")
            }
            ActionId::AddEffect(kind) if kind == ON_NOTES.1 && self.effect_on_notes().is_some() => {
                (false, "It is already added.")
            }
            ActionId::AddEffect(kind) => {
                if self.effect_ids().len() >= Track::MOST_EFFECTS {
                    (false, effect_row::FULL)
                } else {
                    (self.room_for(kind), effect_row::SONG_FULL)
                }
            }
            ActionId::PasteEffect => (false, self.paste_refusal()?),
            ActionId::Effect(effect_row::Choice::CopyAll) if self.on_pad() => {
                (false, "Effects on a drum pad cannot be copied.")
            }
            ActionId::Effect(effect_row::Choice::CopyAll) => {
                (!self.effect_ids().is_empty(), "This track has no effects.")
            }
            ActionId::Effect(choice) => {
                let count = self.effect_ids().len();
                match (self.chosen_effect(), choice) {
                    (None, _) => (false, "Show an effect first."),
                    (Some(place), effect_row::Choice::HearChange) => {
                        let now = self.effect_now(self.effect_ids()[place]);
                        let why = if !now.on {
                            "Turn the effect on first."
                        } else if self.effect_on_notes() == Some(place) {
                            "It changes the notes, not the sound."
                        } else {
                            "The effect cannot be heard."
                        };
                        (now.plays, why)
                    }
                    (Some(place), effect_row::Choice::Duplicate)
                        if self.effect_on_notes() == Some(place) =>
                    {
                        (false, "A track can have one arpeggiator.")
                    }
                    (Some(place), effect_row::Choice::Earlier | effect_row::Choice::Later)
                        if self.effect_on_notes() == Some(place) =>
                    {
                        (false, "It is always before the instrument.")
                    }
                    (Some(place), effect_row::Choice::Duplicate) => {
                        if count >= Track::MOST_EFFECTS {
                            (false, effect_row::FULL)
                        } else {
                            let id = self.effect_ids()[place];
                            (self.room_for_another(id), effect_row::SONG_FULL)
                        }
                    }
                    (Some(_), effect_row::Choice::Copy) => {
                        (!self.on_pad(), "Effects on a drum pad cannot be copied.")
                    }
                    (Some(place), effect_row::Choice::Earlier) => {
                        (self.standing(place).0 > 0, "This is the first effect.")
                    }
                    (Some(place), effect_row::Choice::Later) => {
                        let (place, count) = self.standing(place);
                        (place + 1 < count, "This is the last effect.")
                    }
                    _ => return None,
                }
            }
            _ => return None,
        };
        (!can).then_some(reason)
    }

    /// Which action a button or a menu item stands for.
    pub(super) fn meaning(&mut self, id: WidgetId, action: &Action) -> Option<ActionId> {
        if let Some(asked) = self.tracks.list.respond(id, action) {
            return match asked {
                Asked::Mute(_) => Some(ActionId::MuteTrack),
                Asked::Menu(_, choice) => Some(ActionId::Track(choice)),
                Asked::Choose(place) => self.track_at(place).map(ActionId::ChooseTrack),
                Asked::Add(kind) => Some(ActionId::AddTrack(kind)),
                Asked::AddSound => Some(ActionId::AddSound),
                Asked::ClearSolo => Some(ActionId::ClearSolo),
                Asked::ClearMutes => Some(ActionId::ClearMutes),
                Asked::AddPlayed => Some(ActionId::AddPlayed),
                _ => None,
            };
        }
        if id == self.ids.find_file {
            return Some(ActionId::FindSound);
        }
        if let Some(asked) = self.sound_panel.asked(&self.tree, id, action) {
            return Some(match asked {
                AskedOfRow::ShowInstrument => ActionId::ShowInstrument,
                AskedOfRow::Show(place) => ActionId::ShowEffect(self.effect_at(place)?),
                AskedOfRow::Do(_, choice) => ActionId::Effect(choice),
                // Only a drag asks for this, and it has no button.
                AskedOfRow::Move(..) => return None,
                AskedOfRow::AddPanel(panel) => ActionId::AddPanel(panel),
                AskedOfRow::AddWave => ActionId::AddWave,
                AskedOfRow::ShowPanel(_)
                | AskedOfRow::ShowWave(_)
                | AskedOfRow::SwitchWave(_)
                | AskedOfRow::RemoveWave(_)
                | AskedOfRow::SwitchPanel(_)
                | AskedOfRow::RemovePanel(_) => return None,
                AskedOfRow::Add(kind) => ActionId::AddEffect(kind),
                AskedOfRow::Paste => ActionId::PasteEffect,
            });
        }
        // "+ Effect" above the pads adds to the whole track.
        if id == self.sound_panel.board.add
            && let Action::Chosen(item) = *action
        {
            return Some(match added_from_menu(item) {
                AskedOfRow::Add(kind) => ActionId::AddEffect(kind),
                _ => ActionId::PasteEffect,
            });
        }
        match self.mixer.respond(id, action) {
            Some(Request::Mute(_)) => return Some(ActionId::MuteTrack),
            Some(Request::Solo(_)) => return Some(ActionId::Solo),
            Some(Request::ClearSolo) => return Some(ActionId::ClearSolo),
            Some(Request::ClearMutes) => return Some(ActionId::ClearMutes),
            Some(Request::AllEffects) => return Some(ActionId::AllEffects),
            Some(Request::Effect(place, asked)) => {
                return match asked {
                    InStrip::Add(kind) => Some(ActionId::AddEffect(kind)),
                    InStrip::Paste => Some(ActionId::PasteEffect),
                    InStrip::Switch(_) => Some(ActionId::Effect(crate::effect_row::Choice::Switch)),
                    InStrip::Open(row) => {
                        let effect = self.mixer.effect(place, row);
                        effect.map(|fx| ActionId::ShowEffect(fx.id))
                    }
                    // A drag and the keys that move, which have no button.
                    InStrip::Lift(_) | InStrip::Drop(..) | InStrip::Step(..) => None,
                };
            }
            _ => {}
        }
        let ids = &self.ids;
        match *action {
            Action::Pressed => {
                let buttons = [
                    (ids.play, ActionId::Play),
                    (ids.slow, ActionId::Speed(100)),
                    (ids.record, ActionId::Record),
                    (ids.rub, ActionId::RubOut),
                    (ids.keep, ActionId::Keep),
                    (ids.click, ActionId::Metronome),
                    (ids.undo, ActionId::Undo),
                    (ids.redo, ActionId::Redo),
                    (ids.export, ActionId::Export),
                    (ids.share, ActionId::ShareLast),
                    (ids.find, ActionId::Find),
                    (ids.start_empty, ActionId::StartEmpty),
                    (ids.steps, ActionId::Steps),
                    (ids.draw, ActionId::Draw),
                    (ids.snap, ActionId::Snap),
                    (ids.turn_loop, ActionId::Loop),
                    (ids.quantise, ActionId::Note(NoteAction::Quantise)),
                    (ids.reshape, ActionId::Note(NoteAction::Reshape)),
                    (ids.choose_notes, ActionId::Note(NoteAction::Choose)),
                    (ids.others, ActionId::Note(NoteAction::ShowOthers)),
                    (ids.expand, ActionId::Expand),
                    (
                        ids.own_window,
                        window_action(self.shell_ref().shown_panel()),
                    ),
                    (ids.show_keys, ActionId::ShowKeys),
                    (self.words.open_full, ActionId::WordsFull),
                    (self.words.close, ActionId::WordsFull),
                    (self.instruments.close(), ActionId::Instruments),
                ];
                let button = buttons.into_iter().find(|(button, _)| *button == id);
                let preset = || {
                    let preset = self.sound_panel.preset_of(id, action);
                    preset.map(ActionId::Preset)
                };
                let action = button.map(|(_, action)| action);
                let replace = || {
                    let replace = self.sound_panel.replace();
                    (replace == Some(id)).then_some(ActionId::ReplaceSound)
                };
                action.or_else(replace).or_else(preset)
            }
            Action::Chosen(item) if id == ids.song_menu => {
                // Then what the menu beside Export has, while it does not fit.
                let actions = song_actions(self.files.has_start());
                let after = item.checked_sub(actions.len());
                after.map_or_else(|| actions.get(item).copied(), export_action)
            }
            Action::Chosen(item) if id == ids.length => match part_length::BARS.get(item) {
                Some(bars) => Some(ActionId::PartLength(*bars)),
                None if item == part_length::BARS.len() => Some(ActionId::DoublePart),
                None => Some(ActionId::PartLengthOther),
            },
            Action::Chosen(item) if id == ids.key => KeyChoice::all().nth(item).map(ActionId::Key),
            Action::Chosen(item) if id == ids.grid => {
                let size = GridSize::ALL.get(item).copied().map(ActionId::Grid);
                let auto = || Auto::ALL.get(item - GridSize::ALL.len()).copied();
                size.or_else(|| auto().map(ActionId::AutoGrid))
            }
            Action::Chosen(item) if id == ids.record_menu => {
                let bars = record_file::BARS
                    .get(item)
                    .copied()
                    .map(ActionId::RecordFor);
                // Where the bar has no room for them, the menu has Rub out after the lengths,
                // and then the speeds.
                let folded = || {
                    let after = item.checked_sub(record_file::BARS.len())?;
                    match after.checked_sub(1) {
                        None => Some(ActionId::RubOut),
                        Some(speed) => SPEEDS.get(speed).copied().map(ActionId::Speed),
                    }
                };
                bars.or_else(folded)
            }
            Action::Chosen(item) if id == ids.click_menu => click_choice(item),
            Action::Chosen(item) if id == ids.speed_menu => {
                SPEEDS.get(item).copied().map(ActionId::Speed)
            }
            Action::Chosen(item) if id == ids.export_menu => export_action(item),
            Action::Chosen(item) if id == ids.rows => ROW_ACTIONS.get(item).copied(),
            Action::Chosen(item) if id == ids.lane => {
                let lanes = self.roll().lanes();
                lanes.get(item).copied().map(ActionId::ShowLane)
            }
            Action::Chosen(item) if id == ids.note_menu => {
                let folded = self.folded_tools();
                let actions = note_actions(folded).into_iter().map(ActionId::Note);
                let [steps, rows] = self.folded_views();
                let actions = actions.chain(steps.then_some(ActionId::Steps));
                let rows = rows.then_some(ROW_ACTIONS);
                let actions = actions.chain(rows.into_iter().flatten());
                let mut actions = actions
                    .chain(TIMINGS.map(ActionId::Timing))
                    .chain(Touch::ALL.map(ActionId::Touch))
                    .chain(LINKS);
                actions.nth(item)
            }
            Action::Chosen(item) if id == self.reshape.tools => {
                ToolKind::ALL.get(item).copied().map(ActionId::Reshape)
            }
            Action::Selected(NOTES) if id == ids.tabs => Some(ActionId::ShowNotes),
            Action::Selected(SOUND) if id == ids.tabs => Some(ActionId::ShowSound),
            Action::Selected(MIXER) if id == ids.tabs => Some(ActionId::ShowMixer),
            Action::Selected(SCORE) if id == ids.tabs => Some(ActionId::ShowScore),
            Action::Selected(WORDS) if id == ids.tabs => Some(ActionId::ShowWords),
            _ => {
                let preset = self.sound_panel.preset_of(id, action);
                preset.map(ActionId::Preset)
            }
        }
    }

    /// Does what a button or a menu item stands for. Returns whether to draw again.
    pub(super) fn press(
        &mut self,
        id: WidgetId,
        meaning: ActionId,
        event: &Event,
        text: &mut TextSystem,
    ) -> bool {
        let Ids {
            song_menu,
            record,
            click,
            turn_loop,
            show_keys,
            steps,
            draw,
            quantise,
            reshape,
            note_menu,
            choose_notes,
            others,
            own_window,
            ..
        } = self.ids;
        // Whether it opens a box that takes the keyboard.
        let finds = matches!(meaning, ActionId::Find | ActionId::EarlierSaves);
        if finds {
            // First, so that the keyboard does not come back to the button.
            self.free_space(event, text);
        }
        let redraw = self.run(meaning, false, text);
        let from_button = [
            song_menu,
            record,
            click,
            turn_loop,
            show_keys,
            self.instruments.close(),
            steps,
            draw,
            quantise,
            reshape,
            choose_notes,
            others,
            own_window,
        ];
        if !finds && from_button.contains(&id) {
            self.free_space(event, text);
        }
        // For the arrows and shortcuts that come next.
        // But not from the menu of a chord, which it opens and which has the keyboard.
        self.to_panel |= id == note_menu && meaning != ActionId::Note(NoteAction::ChangeChord);
        let opens = matches!(
            meaning,
            ActionId::Note(NoteAction::Reshape) | ActionId::Reshape(_)
        );
        if opens && self.reshaping.open && matches!(event, Event::KeyDown { .. }) {
            self.to_panel = false;
            self.focus_reshape(text);
        }
        redraw
    }

    /// Does what a key press means, if it is a shortcut. Returns whether to draw again.
    pub(super) fn run_shortcut(&mut self, event: &Event, text: &mut TextSystem) -> bool {
        let Event::KeyDown {
            key,
            modifiers,
            repeat,
        } = *event
        else {
            return false;
        };
        let keys = Keys::pressed(key, modifiers);
        let Some(action) = keys.and_then(|keys| self.shortcuts.action(keys)) else {
            return false;
        };
        // See `is_stop_all`.
        if action == ActionId::StopAll {
            return self.run(action, repeat, text);
        }
        if self.is_box_open() {
            return false;
        }
        if self.shell().is_finder_open() && action != ActionId::Find {
            return false;
        }
        if !self.words_allow(action) {
            return false;
        }
        if action.is_for_grid() && !self.grid_has_keys(action) {
            return false;
        }
        let tab = matches!(
            action,
            ActionId::ShowNotes | ActionId::ShowSound | ActionId::ShowMixer | ActionId::ShowScore
        );
        // It would cut the drag into two steps to undo. A click on the button is not a key.
        if action == ActionId::Keep && self.tree.is_dragging() {
            return true;
        }
        // The shortcut can be pressed when the button is faint, so it says why.
        if action == ActionId::Keep && self.refusal(action).is_some() {
            // At more length than there is room for beside it in the box.
            let why = if self.live.is_recording() {
                "You are recording, so your notes are being kept."
            } else {
                "There is nothing to keep yet. Play something first."
            };
            self.note_message = Some(why.into());
            return true;
        }
        if !tab || repeat {
            return self.run(action, repeat, text);
        }
        // Someone who uses the keys has a hand on the keyboard, so the panel takes it.
        self.cancel_drag(text);
        // Taking the keyboard would otherwise lose a name that is being typed.
        self.finish_renaming(true);
        self.run(action, repeat, text);
        if self.windows.to_front.is_some() {
            // The panel of the window that comes to the front takes it then.
            self.windows.back = [None; 4];
        } else {
            self.to_panel = true;
        }
        true
    }

    /// Whether what has the keyboard takes typed words, so that copying means them.
    pub(super) fn is_in_text(&self) -> bool {
        let fields = [
            self.tracks.list.field(),
            self.ids.length_field,
            self.info.boxes[0],
            self.info.boxes[1],
            self.info.boxes[2],
            self.info.boxes[3],
            self.ids.position_field,
            self.instruments.field(),
            self.ids.bars_fields[0],
            self.ids.bars_fields[1],
            self.words.typing,
        ];
        self.tree.focused().is_some_and(|id| fields.contains(&id))
    }

    /// Whether a shortcut for the grid works now. In the tempo or some text, it means that,
    /// even when there is none to copy or paste.
    pub(super) fn grid_has_keys(&mut self, action: ActionId) -> bool {
        let is_typing = self.is_in_text() || self.tree.focused() == Some(self.ids.tempo);
        !is_typing
            && (self.notes_have_keys()
                || self.zooms_song(action)
                || self.acts_on_clips(action)
                || self.effect_with_keys(action).is_some()
                || self.pad_with_keys(action).is_some())
            || self.acts_on_dial(action)
    }

    /// The only way to do any of them, apart from the buttons in a row of tracks or effects.
    /// `repeat` means that a key is being held down. Returns whether to draw again.
    pub(super) fn run(&mut self, action: ActionId, repeat: bool, text: &mut TextSystem) -> bool {
        if repeat && !action.repeats() {
            return false;
        }
        // Copy and Paste mean the effect while its card has the keyboard.
        if let Some((place, note)) = self.effect_with_keys(action) {
            let asked = match note {
                NoteAction::Copy => AskedOfRow::Do(place, effect_row::Choice::Copy),
                _ => AskedOfRow::Paste,
            };
            self.change_effects(asked, None, text);
            return true;
        }
        let explains = matches!(
            action,
            // Undo also ends a drag or a name that is being typed.
            ActionId::Undo | ActionId::Redo | ActionId::Export
            // It says why, in the status line.
                | ActionId::WindowZoomIn
        );
        if !explains && self.refusal(action).is_some() {
            return false;
        }
        if let ActionId::Note(note @ (NoteAction::Copy | NoteAction::Paste)) = action
            && self.acts_on_dial(action)
            && let Some(dial) = self.dial_at_focus()
        {
            if note == NoteAction::Copy {
                self.copy_value(&dial);
            } else {
                self.paste_value(&dial);
            }
            return true;
        }
        if let ActionId::Note(note) = action
            && self.acts_on_clips(action)
        {
            self.clip_action(note, text);
            return true;
        }
        if let ActionId::Note(asked) = action
            && let Some(note) = self.pad_with_keys(action)
        {
            if asked == NoteAction::Copy {
                if let Some(pad) = self.pad_on(note) {
                    self.copy_pad(pad);
                }
            } else if let Some(copied) = self.copied_pad.clone() {
                self.paste_pad(&copied, note);
            }
            return true;
        }
        // Anything but listening keeps a sound that is being tried.
        if !matches!(
            action,
            ActionId::Play | ActionId::PlayOn | ActionId::StopAll
        ) {
            self.keep_tried();
        }
        match action {
            ActionId::Play => {
                self.toggle_playing();
                return false;
            }
            ActionId::PlayOn => {
                self.play_on();
                return false;
            }
            ActionId::StopAll => self.stop_all_sound(),
            ActionId::Record => {
                self.toggle_recording();
                return false;
            }
            ActionId::RecordFor(bars) => self.choose_record_length(bars),
            ActionId::RubOut => self.toggle_rubbing(),
            ActionId::Keep => return self.keep(text),
            ActionId::Undo => return self.undo(text),
            ActionId::Redo => return self.redo(text),
            ActionId::New => return self.new_song(text),
            ActionId::Open => return self.open(text),
            ActionId::OpenRecent(place) => return self.open_recent(usize::from(place), text),
            ActionId::ClearRecent => self.files.clear_recent(),
            ActionId::Save => {
                let renamed = self.finish_renaming(true) | self.finish_typing_length(true);
                // A recorded note may have just arrived. Saving starts a new journal, which
                // must not add it again.
                self.record();
                self.files.save(self.history.song());
                return renamed;
            }
            ActionId::SaveAs => {
                let renamed = self.finish_renaming(true) | self.finish_typing_length(true);
                self.files.save_as();
                return renamed;
            }
            ActionId::EarlierSaves => return self.open_earlier_list(text),
            ActionId::UseAsStart => {
                let renamed = self.finish_renaming(true) | self.finish_typing_length(true);
                // A recorded note may have just arrived.
                self.record();
                let done = self.files.use_for_new(self.history.song());
                self.note_message = done.map(str::to_owned);
                return renamed | done.is_some();
            }
            ActionId::StartBlank => {
                let done = self.files.start_blank();
                self.note_message = done.map(str::to_owned);
            }
            ActionId::SecondCopy => self.files.ask_about_second_copy(),
            ActionId::ImportMidi => self.files.ask_for_midi(),
            ActionId::SongDetails => return self.open_details(text),
            ActionId::SaveClipMidi => self.save_clip_midi(),
            ActionId::SaveSongMidi => self.save_song_midi(),
            ActionId::ExportPart(which) => self.choose_export(which, text),
            ActionId::ExportFade => self.export_options.choice.toggle_fade(),
            ActionId::ExportAgain => {
                self.close_bars_box(true);
                self.export_again();
                return false;
            }
            ActionId::Export => {
                self.close_bars_box(true);
                self.export_or_cancel(text);
                return false;
            }
            ActionId::ShareLast => self.open_share_menu(),
            ActionId::CheckSong => {
                self.open_check(false, text);
                return true;
            }
            ActionId::Metronome => self.toggle_metronome(),
            ActionId::CountIn(bars) => self.change_clicks(Clicks {
                count_in: bars,
                start_on_note: false,
                ..self.sound.clicks()
            }),
            ActionId::StartOnNote => {
                let clicks = self.sound.clicks();
                self.change_clicks(Clicks {
                    start_on_note: !clicks.start_on_note,
                    ..clicks
                });
            }
            ActionId::ClickParts(parts) => {
                let mut clicks = self.sound.clicks();
                clicks.pattern.parts = parts;
                self.change_clicks(clicks);
            }
            ActionId::Speed(percent) => self.choose_speed(percent),
            ActionId::ClickOnlyRecording => {
                let clicks = self.sound.clicks();
                self.change_clicks(Clicks {
                    only_recording: !clicks.only_recording,
                    ..clicks
                });
            }
            ActionId::GoToBar => self.start_going(text),
            ActionId::Swing(choice) => {
                self.cancel_drag(text);
                self.choose_swing(choice);
            }
            ActionId::Loop => self.toggle_loop(),
            ActionId::LoopClip => self.loop_clip(),
            ActionId::LoopEdit(edit) => {
                self.cancel_drag(text);
                self.edit_loop(edit);
            }
            ActionId::DeleteClip => self.clip_action(NoteAction::Delete, text),
            ActionId::LockClips => {
                let chosen = self.chosen_for_lock();
                self.toggle_clip_locks(&chosen, text);
            }
            ActionId::SplitClips => {
                self.cancel_drag(text);
                let chosen = self.tracks.list.timeline().selection();
                self.split_clips(&chosen);
            }
            ActionId::FindSound => self.find_file(),
            ActionId::StartEmpty => self.start_empty(text),
            ActionId::Find => {
                if self.shell().is_finder_open() {
                    self.close_finder(text);
                } else {
                    return self.open_finder(text);
                }
            }
            ActionId::SendFeedback => return self.open_feedback(text),
            ActionId::SongSounds => self.open_song_sounds(text),
            ActionId::HeldShortcuts => self.toggle_held_shortcuts(),
            ActionId::ShowTour => return self.start_tour(text),
            ActionId::RestoreShortcuts => {
                if !self.shell().is_finder_open() && !self.open_finder(text) {
                    return false;
                }
                self.ask_to_restore();
            }
            ActionId::ShowNotes => self.reveal_panel(NOTES, false),
            ActionId::ShowSound => self.reveal_panel(SOUND, false),
            ActionId::ShowMixer => self.show_mixer(),
            ActionId::ShowWords => self.open_words(text),
            ActionId::WordsFull => {
                if self.shell().is_words_full() {
                    self.close_words_full(text);
                } else {
                    self.open_words_full(text);
                }
            }
            ActionId::MarkLine => self.mark_line(),
            ActionId::LineBar => self.type_line_bar(text),
            ActionId::NotesWindow => self.toggle_window(Place::Notes, text),
            ActionId::SoundWindow => self.toggle_window(Place::Sound, text),
            ActionId::MixerWindow => self.toggle_window(Place::Mixer, text),
            ActionId::ShowScore => self.reveal_panel(SCORE, false),
            ActionId::Solo => self.toggle_solo(self.chosen_place()),
            ActionId::ClearPeak => self.mixer.clear_peak(&mut self.tree),
            ActionId::AllEffects => {
                self.show_all_effects(true);
                self.show_mixer();
                self.tracks.to_focus = Some(self.mixer.page().list);
            }
            ActionId::ClearSolo => self.clear_solo(),
            ActionId::ClearMutes => self.clear_mutes(),
            ActionId::Expand => {
                let expanded = self.shell().is_expanded();
                self.set_expanded(!expanded);
            }
            ActionId::ShowKeys => self.toggle_keys(),
            ActionId::ClickLoudness => self.toggle_click_loudness(),
            ActionId::NameChords => self.played_name.switch(self.folder.as_deref()),
            ActionId::Instruments => self.toggle_instruments(),
            ActionId::ShowFiles => self.show_your_files(),
            ActionId::SearchPanel => self.search_panel(),
            _ if self.zooms_song(action) => self.zoom_song(action),
            ActionId::ZoomIn | ActionId::ZoomOut => self.roll().zoom(action == ActionId::ZoomIn),
            ActionId::WindowZoomIn | ActionId::WindowZoomOut | ActionId::WindowZoomReset => {
                self.zoom_window(action);
            }
            ActionId::Theme(theme) => self.choose_theme(theme),
            ActionId::MatchMac => self.match_mac(),
            ActionId::Louder | ActionId::Quieter => {
                let louder = action == ActionId::Louder;
                self.roll().change_lane(louder, !repeat);
                self.edit_notes();
            }
            ActionId::Steps => {
                let steps = !self.roll().shows_steps();
                self.roll().show_steps(steps);
                self.show_tools();
            }
            ActionId::Rows(used) => {
                if self.roll().set_used(used) {
                    self.show_song();
                    if used {
                        self.roll().reveal_all();
                    }
                }
            }
            ActionId::AddRow(above) => {
                self.roll().add_row(above);
                self.edit_notes();
            }
            ActionId::Draw => {
                let draws = !self.roll().draws();
                self.roll().set_draws(draws);
                self.show_tools();
            }
            ActionId::Snap => {
                let snap = !self.roll().snap();
                self.roll().set_snap(snap);
                self.show_tools();
            }
            ActionId::ShowLane(lane) => {
                self.reveal_panel(NOTES, false);
                if !self.has_window(Place::Notes) && !self.shell().is_expanded() {
                    self.set_expanded(true);
                }
                self.roll().choose_lane(lane);
            }
            ActionId::Note(NoteAction::Choose) => {
                self.reveal_panel(NOTES, false);
                self.toggle_choose();
            }
            ActionId::Note(NoteAction::Reshape) => {
                self.reveal_panel(NOTES, false);
                self.toggle_reshape();
            }
            ActionId::Note(NoteAction::Tidy) => {
                self.show_panel(NOTES, false);
                self.start_tidying();
            }
            ActionId::Reshape(kind) => {
                self.reveal_panel(NOTES, false);
                self.choose_tool(kind);
            }
            ActionId::Note(action) => {
                // It must go by the notes as they are now.
                self.follow_crowding();
                self.roll().act(action);
                self.edit_notes();
                match action {
                    NoteAction::ShowOthers => self.show_song(),
                    NoteAction::SwitchPart => {
                        self.follow_asked_part(text);
                    }
                    NoteAction::PlayChosen => self.play_chosen(),
                    _ => {}
                }
                if action == NoteAction::MarkCrowded {
                    let marks = self.roll().marks_crowded();
                    crowded::save(self.folder.as_deref(), marks);
                }
            }
            ActionId::PartLength(bars) => {
                self.cancel_drag(text);
                if let Some(clip) = self.tracks.clip {
                    self.set_part_length(clip, bar_start(bars));
                }
            }
            ActionId::PartLengthOther => self.start_typing_length(text),
            ActionId::DoublePart => {
                self.cancel_drag(text);
                if let Some(clip) = self.tracks.clip {
                    self.double_part(clip);
                }
            }
            ActionId::Touch(touch) => self.choose_touch(touch),
            ActionId::ConnectKnob => self.knob_action(false),
            ActionId::DisconnectKnob => self.knob_action(true),
            ActionId::UsualValue => {
                if let Some(dial) = self.dial_at_focus() {
                    self.back_to_usual(&dial);
                }
            }
            ActionId::ScrollTurnsDials => self.toggle_scroll_turns(),
            ActionId::ConnectButton(does) => self.connect_button(does),
            ActionId::ConnectedList => self.open_links(text),
            ActionId::Timing(strength) => {
                self.cancel_drag(text);
                self.set_timing(strength);
            }
            ActionId::Grid(size) => {
                self.roll().set_grid(size);
                self.show_grid();
            }
            ActionId::AutoGrid(auto) => {
                self.roll().set_auto_grid(auto);
                self.show_grid();
            }
            ActionId::Key(choice) => self.choose_key(choice),
            ActionId::FinerGrid | ActionId::CoarserGrid => {
                let size = self.roll().grid_size();
                let next = if action == ActionId::FinerGrid {
                    auto_grid::finer(size)
                } else {
                    auto_grid::coarser(size)
                };
                if let Some(next) = next {
                    self.roll().set_grid(next);
                    self.show_grid();
                }
            }
            ActionId::AddTrack(kind) => self.change_tracks(Asked::Add(kind), None, text),
            ActionId::AddSound => self.put_chosen_files(),
            ActionId::AddPlayed => self.files.ask_for_sounds(None, true),
            ActionId::ReplaceSound => {
                let track = self.tracks.chosen;
                let pad = self.chosen_pad();
                let over = pad.map_or(Over::Track(track), |(_, pad)| Over::Pad(track, pad.note));
                self.files.ask_for_sounds(Some(over), false);
            }
            ActionId::MuteTrack => {
                self.change_tracks(Asked::Mute(self.chosen_place()), None, text);
            }
            ActionId::Track(choice) => {
                self.change_tracks(Asked::Menu(self.chosen_place(), choice), None, text);
            }
            ActionId::Height(height) => {
                self.set_height(self.chosen_place(), height, false, text);
            }
            ActionId::AllHeights(height) => {
                self.set_height(self.chosen_place(), height, true, text);
            }
            ActionId::ChooseTrack(id) => {
                if let Some(place) = track_list::place_of(self.song(), id) {
                    self.change_tracks(Asked::Choose(place), None, text);
                }
            }
            ActionId::AddEffect(kind) => self.change_effects(AskedOfRow::Add(kind), None, text),
            ActionId::AddPanel(panel) => {
                self.change_effects(AskedOfRow::AddPanel(panel), None, text);
            }
            ActionId::AddWave => self.change_effects(AskedOfRow::AddWave, None, text),
            ActionId::PasteEffect => self.change_effects(AskedOfRow::Paste, None, text),
            ActionId::Effect(effect_row::Choice::CopyAll) => {
                self.change_effects(AskedOfRow::Do(0, effect_row::Choice::CopyAll), None, text);
            }
            ActionId::Effect(choice) => {
                if let Some(place) = self.chosen_effect() {
                    self.change_effects(AskedOfRow::Do(place, choice), None, text);
                }
            }
            ActionId::ShowInstrument => self.show_device(None),
            ActionId::MoreInstruments => {
                self.bring_main();
                self.open_packs(text);
            }
            ActionId::ShowEffect(id) => self.show_device(Some(id)),
            ActionId::AddDrum(drum) => self.add_drum(usize::from(drum)),
            ActionId::Pad(choice) => {
                if let Some(pad) = self.sound_panel.pad() {
                    self.do_to_pad(pad, choice, text);
                }
            }
            ActionId::MovePad(way) => {
                if let Some(pad) = self.sound_panel.pad() {
                    self.move_pad_by(pad, way);
                }
            }
            ActionId::Preset(id) if self.holds_sound() => {
                let recorded = self.packs.find(id).map(|found| found.item);
                let built_in = || {
                    let mut all = crate::instruments::items(&[]).into_iter();
                    all.find(|item| item.id == id)
                };
                if let Some(item) = recorded.or_else(built_in) {
                    self.add_sound(item, text);
                }
            }
            ActionId::Preset(id) if self.packs.find(id).is_some() => {
                if let Some(item) = self.packs.find(id).map(|found| found.item) {
                    self.bring_recorded(item, false);
                }
            }
            ActionId::Preset(id) if self.sound_panel.is_rack() => {
                self.use_kit(id);
                if !self.is_playing() {
                    let pitch = drum_kit::PLACES[0].pitch;
                    self.sound.preview(pitch, TRY_SOUND.1, self.history.song());
                }
            }
            ActionId::Preset(id) => {
                self.show_device(None);
                let place = (self.history.song(), self.tracks.chosen);
                let edits = self.sound_panel.choose_preset(id, place);
                if self.change_sound(edits) && !self.is_playing() {
                    // So that people can browse by ear.
                    let (mut pitch, velocity) = TRY_SOUND;
                    if KITS.iter().any(|kit| kit.id == id) {
                        pitch = drum_kit::PLACES[0].pitch;
                    }
                    self.sound.preview(pitch, velocity, self.history.song());
                }
            }
        }
        true
    }

    /// Returns whether it opened.
    fn open_finder(&mut self, text: &mut TextSystem) -> bool {
        self.open_box(None, text)
    }

    /// Opens the box on the earlier saves of the song.
    fn open_earlier_list(&mut self, text: &mut TextSystem) -> bool {
        // Others may have come or gone since the last look.
        self.files.look_for_earlier();
        if self.files.why_no_earlier().is_some() {
            return false;
        }
        let dated = |version: &Version| (*version, fq_platform::date::text(version.saved()));
        let earlier = self.files.earlier().iter().map(dated).collect();
        self.open_box(Some(earlier), text)
    }

    fn open_box(&mut self, earlier: Option<Vec<(Version, String)>>, text: &mut TextSystem) -> bool {
        if self.tree.is_dragging() {
            return false;
        }
        self.finding.back = if self.finish_renaming(true) {
            let [name, ..] = self.tracks.list.controls(self.chosen_place());
            Some(name)
        } else {
            self.tree.focused()
        };
        self.stop_asking();
        self.finding.earlier = earlier;
        if self.finding.earlier.is_some() {
            *self.finder() = earlier_finder();
            self.finding.rows.clear();
            self.show_earlier();
        } else {
            *self.finder() = finder();
            self.show_found();
        }
        self.bring_main();
        self.shell().set_finder_open(true);
        self.tracks.to_focus = Some(self.ids.finder);
        self.move_keyboard(text);
        true
    }

    pub(super) fn close_finder(&mut self, text: &mut TextSystem) {
        self.stop_asking();
        self.shell().set_finder_open(false);
        // If it no longer shows, the panel gets the keyboard.
        let back = self.finding.back.take();
        // It may have been opened from the Mixer's own window, which is behind now.
        self.tracks.to_focus = back.filter(|id| self.tree.window_of_widget(*id) == 0.0);
        self.move_keyboard(text);
    }

    /// Straight away, because another key can come before the next frame.
    pub(super) fn move_keyboard(&mut self, text: &mut TextSystem) {
        let Rect { w, h, .. } = self.tree.rect(self.tree.root());
        self.layout(Size::new(w, h), text);
    }

    pub(super) fn finder(&mut self) -> &mut Finder {
        let finder = self.tree.get_mut(self.ids.finder);
        finder.expect("this widget is the finder")
    }

    /// The earlier saves whose dates have every word in the box.
    fn matching_earlier(&mut self) -> Vec<(Version, String)> {
        let typed = self.finder().text().to_lowercase();
        let all = self.finding.earlier.iter().flatten();
        let matches = |name: &str| {
            let name = name.to_lowercase();
            typed.split_whitespace().all(|word| name.contains(word))
        };
        all.filter(|(_, name)| matches(name)).cloned().collect()
    }

    fn show_earlier(&mut self) {
        let rows = self.matching_earlier().into_iter().map(|(_, name)| Row {
            name,
            group: String::new(),
            note: String::new(),
            keys: None,
            can_change: false,
            enabled: true,
        });
        let rows = rows.collect();
        self.finder().set_rows(rows);
    }

    fn choose_earlier(&mut self, row: usize, text: &mut TextSystem) {
        let Some(&(version, _)) = self.matching_earlier().get(row) else {
            return;
        };
        self.close_finder(text);
        self.finish_typing_length(false);
        self.settle_playing(text);
        let song = self.files.open_earlier(version, self.history.song());
        self.replace_song(song, text);
    }

    /// The box must not offer a place in the list that now means another song.
    pub(super) fn show_recent_in_finder(&mut self) {
        let lists_actions = self.finding.earlier.is_none() && !self.is_asking();
        if self.shell().is_finder_open() && lists_actions {
            self.show_found();
        }
    }

    /// Lists what matches the text in the box.
    fn show_found(&mut self) {
        let entries = self.entries();
        self.show_matches(&entries);
    }

    /// Lists everything again after a change, and highlights this if it still matches.
    pub(super) fn show_again(&mut self, action: ActionId) {
        let entries = self.entries();
        let rows = self.matches(&entries);
        let place = self.finding.rows.iter().position(|row| *row == action);
        self.finder().update_rows(rows, place.unwrap_or(0));
    }

    pub(super) fn show_matches(&mut self, entries: &[Entry]) {
        let rows = self.matches(entries);
        self.finder().set_rows(rows);
    }

    /// The rows for what matches the text in the box.
    fn matches(&mut self, entries: &[Entry]) -> Vec<Row> {
        let typed = self.finder().text().to_owned();
        let found = find(&typed, entries, &self.finding.recent);
        let found = found.into_iter().map(|place| &entries[place]);
        let rows = found.clone().map(|entry| Row {
            name: entry.name.clone(),
            group: entry.action.group().into(),
            note: entry.reason.unwrap_or_default().into(),
            keys: self.shortcuts.keys(entry.action).map(Keys::shown),
            can_change: entry.action.can_change_keys(),
            enabled: entry.reason.is_none(),
        });
        let rows = rows.collect();
        self.finding.rows = found.map(|entry| entry.action).collect();
        rows
    }

    /// Does what the box asked for.
    pub(super) fn follow_finder(&mut self, action: &Action, text: &mut TextSystem) {
        match *action {
            Action::TextChanged if self.finding.earlier.is_some() => self.show_earlier(),
            Action::TextChanged => self.show_found(),
            // Someone clicked elsewhere, which is no answer.
            Action::Closed if self.is_asking() => self.stop_asking(),
            Action::Closed => self.close_finder(text),
            Action::Selected(button) => self.press_answer(button),
            Action::ChangeKeys(row) => {
                if let Some(&action) = self.finding.rows.get(row) {
                    self.change_keys(action);
                }
            }
            Action::Chosen(row) if self.finding.earlier.is_some() => {
                self.choose_earlier(row, text);
            }
            Action::Chosen(row) => self.choose_found(row, text),
            _ => {}
        }
    }

    fn choose_found(&mut self, row: usize, text: &mut TextSystem) {
        let Some(&action) = self.finding.rows.get(row) else {
            return;
        };
        // Something may have changed since it was listed, such as the end of an export.
        if let Some(reason) = self.refusal(action) {
            return self.finder().refuse(row, reason);
        }
        if action == ActionId::RestoreShortcuts {
            // It asks in the box.
            self.run(action, false, text);
            return;
        }
        self.close_finder(text);
        // A place in the list of songs means another song later.
        if !matches!(action, ActionId::OpenRecent(_)) {
            let recent = &mut self.finding.recent;
            recent.retain(|other| *other != action);
            recent.insert(0, action);
            recent.truncate(RECENT);
        }
        // People should see what changes.
        let panel = match action {
            ActionId::Preset(_) | ActionId::AddPanel(_) | ActionId::AddWave => Some(SOUND),
            _ if self.zooms_song(action) => None,
            _ if action.group() == "Effects" || action.group() == "Drum pads" => Some(SOUND),
            _ if action.is_for_grid() || action.group() == "Notes" => Some(NOTES),
            _ => None,
        };
        if let Some(panel) = panel.filter(|panel| !self.shows(*panel)) {
            self.show_panel(panel, false);
            // What scrolls or zooms must know its size.
            let Rect { w, h, .. } = self.tree.rect(self.tree.root());
            self.tree.layout(Size::new(w, h), text);
        }
        // Its own window comes to the front, so that the change is seen.
        if let Some(panel) = panel.filter(|panel| self.windows.is_out(*panel)) {
            self.reveal_panel(panel, false);
        }
        self.run(action, false, text);
    }
}

/// The key.
impl<O: Output> Studio<O> {
    pub(super) fn key_name(&mut self, choice: KeyChoice) -> String {
        match choice {
            KeyChoice::None => "Key: none".into(),
            KeyChoice::Root(root) => {
                let (key, _) = self.shown_key();
                let scale = key.map_or(Scale::Major, |key| key.scale);
                format!("Key: {}", Key::new(root, scale).note_name(root))
            }
            KeyChoice::Scale(scale) => format!("Scale: {}", scale.name()),
            KeyChoice::Keep => "Keep notes in key".into(),
            KeyChoice::Only => "Show only the key's notes".into(),
            KeyChoice::Move => "Move notes with the key".into(),
            KeyChoice::Part => "Key only for this clip".into(),
            KeyChoice::Find => "Find the key from my notes".into(),
            KeyChoice::InKey => "Play in key".into(),
            KeyChoice::Chords => "One key plays a chord".into(),
            KeyChoice::Size(size) => format!("Chords of {size} notes"),
            KeyChoice::Spread => "Spread chords out".into(),
            KeyChoice::Smooth => "Move smoothly between chords".into(),
            KeyChoice::Next => "Show what fits next".into(),
        }
    }

    /// Each change of key is one step.
    pub(super) fn change_key(&mut self, command: &Command) {
        // One that is refused changes nothing.
        let commands = std::slice::from_ref(command);
        if self.history.apply_to(None, commands).is_ok() {
            self.show_song();
            self.show_key();
        }
    }

    pub(super) fn choose_key(&mut self, choice: KeyChoice) {
        let (key, own) = self.shown_key();
        let new = match choice {
            KeyChoice::None => None,
            KeyChoice::Root(root) => {
                Some(Key::new(root, key.map_or(Scale::Major, |key| key.scale)))
            }
            KeyChoice::Scale(scale) => Some(Key::new(key.map_or(0, Key::root), scale)),
            KeyChoice::Keep => {
                let keep = !self.roll().keeps_in_key();
                self.roll().set_keep_in_key(keep);
                self.show_key();
                return;
            }
            KeyChoice::Only => {
                let only = !self.roll().shows_only_key();
                self.roll().set_only_key(only);
                self.show_song();
                self.show_key();
                return;
            }
            KeyChoice::Move => {
                self.moves_with_key = !self.moves_with_key;
                self.show_key();
                return;
            }
            KeyChoice::Part => {
                if let Some(clip) = self.tracks.clip {
                    let own = (!own).then_some(key);
                    self.change_key(&Command::SetPartKey(clip, own));
                }
                return;
            }
            KeyChoice::Find => return self.find_the_key(),
            KeyChoice::InKey => return self.choose_play(PlayMode::Notes),
            KeyChoice::Chords => return self.choose_play(PlayMode::Chords),
            KeyChoice::Size(size) => return self.change_playing(|p| p.chords.size = size),
            KeyChoice::Spread => {
                return self.change_playing(|playing| {
                    playing.chords.spread = match playing.chords.spread {
                        Spread::Close => Spread::Open,
                        Spread::Open => Spread::Close,
                    };
                });
            }
            KeyChoice::Smooth => {
                return self.change_playing(|p| p.chords.smooth = !p.chords.smooth);
            }
            KeyChoice::Next => return self.change_playing(|p| p.next = !p.next),
        };
        let only = self.tracks.clip.filter(|_| own);
        if self.moves_with_key {
            if self.live.is_recording() {
                let why = "Stop recording first, then change the key.";
                self.note_message = Some(why.into());
                return;
            }
            if let (Some(from), Some(to)) = (key, new) {
                return self.move_to_key(only, from, to);
            }
            let why = "Choose the song's key first. The next change moves the notes.";
            self.note_message = Some(why.into());
        }
        match only {
            Some(clip) => self.change_key(&Command::SetPartKey(clip, Some(new))),
            None => self.change_key(&Command::SetKey(new)),
        }
    }

    /// Changes the key of the song, or of one clip, and moves its notes with it, as one
    /// step.
    fn move_to_key(&mut self, only: Option<ClipId>, from: SongKey, to: SongKey) {
        if from == to {
            return;
        }
        let song = self.song();
        let stays = |id| song.track(id).is_some_and(stays_put);
        let commands = match change_key(song, only, to, stays) {
            Ok(commands) => commands,
            Err(OutOfRange { track }) => {
                let name = song.track(track).map(|track| track.info().name.clone());
                self.note_message = Some(format!(
                    "Nothing changed: a note on “{}” would go past the highest or lowest pitch.",
                    name.unwrap_or_default()
                ));
                return;
            }
        };
        let clips = commands.iter().filter_map(|command| match command {
            Command::AddNote(clip, ..) | Command::AddMovingNote(clip, ..) => Some(*clip),
            _ => None,
        });
        let clips = clips.collect::<BTreeSet<_>>().len();
        if let Err(error) = self.history.apply_to(None, &commands) {
            self.note_message = Some(format!("That was not done, because {error}."));
            return;
        }
        self.show_song();
        self.show_key();
        if clips > 0 {
            self.note_message = Some(moved_to_key(clips, from, to));
        }
    }
}
