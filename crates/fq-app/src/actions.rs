//! Everything the app can do, the keys that do it, and the search that finds it.
//!
//! This knows nothing about widgets. Buttons, menus, shortcuts and the box that searches
//! all mean one of these.

use crate::export_choice::Which;
use std::collections::BTreeMap;

use crate::auto_grid::Auto;
use fq_devices::{
    arpeggiator, cloud, compressor, crush, drive,
    drum::DrumKind,
    drum_kit, echo, equaliser, filter, halo, limiter, one_drum,
    presets::{Category, KITS, PRESETS, PresetId},
    reverb, smear, soften_s, tone, utility,
};
use fq_model::Scale;
use fq_model::{DeviceId, Track as SongTrack, TrackId};
use fq_time::grid::GridSize;
use fq_ui::{
    look::{self, Theme},
    tree::{Key, Modifiers},
};

use crate::{
    effect_row,
    knobs::Does,
    move_lane::Lane,
    pads::{Choice as PadChoice, Way},
    part_length,
    piano_roll::{NoteAction, RowChoice},
    reshape::ToolKind,
    row_height::Height,
    swing,
    synth_panels::Panel,
    touch::Touch,
    track_list::Choice,
};

/// How many of the latest actions from the box come first.
pub const RECENT: usize = 5;

/// What the menu of the key offers, in its order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyChoice {
    None,
    /// The first note, in semitones above C.
    Root(u8),
    Scale(Scale),
    /// Suggests keys from the notes of the song.
    Find,
    /// Whether new and dragged notes land on the key's notes.
    Keep,
    /// Whether only the key's rows show.
    Only,
    /// Whether choosing another key also moves the notes.
    Move,
    /// Whether the chosen clip has a key of its own.
    Part,
    /// Whether every key that is played gives a note of the key.
    InKey,
    /// Whether every key that is played gives a chord.
    Chords,
    /// How many notes those chords have.
    Size(u8),
    /// Whether they are spread out.
    Spread,
    /// Whether each moves as little as it can from the one before.
    Smooth,
    /// Whether the keys of the chords that often come next are marked.
    Next,
}

impl KeyChoice {
    pub fn all() -> impl Iterator<Item = Self> {
        let roots = (0..12).map(Self::Root);
        let scales = Scale::ALL.into_iter().map(Self::Scale);
        let rest = [
            Self::Find,
            Self::Keep,
            Self::Only,
            Self::Move,
            Self::Part,
            Self::InKey,
            Self::Chords,
            Self::Size(3),
            Self::Size(4),
            Self::Size(5),
            Self::Spread,
            Self::Smooth,
            Self::Next,
        ];
        [Self::None]
            .into_iter()
            .chain(roots)
            .chain(scales)
            .chain(rest)
    }

    fn id(self) -> String {
        match self {
            Self::None => "key.none".into(),
            Self::Root(root) => format!("key.root.{root}"),
            Self::Scale(scale) => format!("key.scale.{}", scale.name().to_lowercase()),
            Self::Keep => "key.keep".into(),
            Self::Only => "key.only".into(),
            Self::Move => "key.move".into(),
            Self::Part => "key.part".into(),
            Self::Find => "key.find".into(),
            Self::InKey => "key.play".into(),
            Self::Chords => "key.chords".into(),
            Self::Size(size) => format!("key.chords.{size}"),
            Self::Spread => "key.chords.spread".into(),
            Self::Smooth => "key.chords.smooth".into(),
            Self::Next => "key.chords.next".into(),
        }
    }
}

/// How the loop moves or changes length, without the mouse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoopEdit {
    /// On by its own length.
    Later,
    /// Back by its own length.
    Earlier,
    /// Twice as long, from its start.
    Longer,
    /// Half as long, from its start.
    Shorter,
    /// Start at the place that is playing, or at the cursor.
    StartHere,
    /// End there.
    EndHere,
}

impl LoopEdit {
    pub const ALL: [Self; 6] = [
        Self::Later,
        Self::Earlier,
        Self::Longer,
        Self::Shorter,
        Self::StartHere,
        Self::EndHere,
    ];
}

/// Everything the app can do, whether from a button, a menu, a shortcut or the box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionId {
    Play,
    /// Play from the place where the song last stopped.
    PlayOn,
    /// Stop the song and everything that still rings.
    StopAll,
    Record,
    /// How many bars Record goes on for, or 0 for until it is pressed again.
    RecordFor(u8),
    /// While it is on, held keys remove notes instead of playing.
    RubOut,
    /// Add what was played while Record was off.
    Keep,
    Undo,
    Redo,
    New,
    Open,
    /// Open the song at this place of the list of recent ones.
    OpenRecent(u8),
    /// Empty that list.
    #[cfg_attr(
        not(any(target_os = "macos", test)),
        expect(dead_code, reason = "only the Mac's menu has it")
    )]
    ClearRecent,
    Save,
    SaveAs,
    /// Open a copy of the song from before an earlier save.
    EarlierSaves,
    /// Keep a copy of this song for New to copy.
    UseAsStart,
    /// Give that copy up.
    StartBlank,
    /// Choose where a second copy of every song goes.
    SecondCopy,
    ImportMidi,
    SaveClipMidi,
    SaveSongMidi,
    /// Open the window of the sounds that the song uses.
    SongSounds,
    Export,
    /// Opens the menu of ways to share the last export.
    ShareLast,
    /// Repeats the last export, with the next number on its name.
    ExportAgain,
    /// Chooses which part of the song Export writes.
    ExportPart(Which),
    /// Whether to let the last sounds of a part fade.
    ExportFade,
    SongDetails,
    /// List what may be wrong with the song, without exporting it.
    CheckSong,
    StartEmpty,
    Find,
    SendFeedback,
    /// Whether shortcuts show while Command is held.
    HeldShortcuts,
    /// The tour of the window.
    ShowTour,
    ShowNotes,
    ShowSound,
    ShowMixer,
    /// The slow drawing of the song.
    ShowScore,
    /// Show the words of the song, with the keyboard in them.
    ShowWords,
    /// Show the words over the whole window.
    WordsFull,
    /// Start the caret's line of the words at the bar that is playing.
    MarkLine,
    /// Type the bar of the caret's line of the words.
    LineBar,
    /// Give the Mixer a window of its own, or put it back in its tab.
    MixerWindow,
    /// The same for the notes.
    NotesWindow,
    /// The same for the sound.
    SoundWindow,
    Expand,
    ShowKeys,
    ClickLoudness,
    /// Whether the status line names the chords that are played.
    NameChords,
    /// Show or hide the Instruments panel.
    Instruments,
    /// Show the panel's tab of the user's own files.
    ShowFiles,
    /// Show the panel and type in its search box.
    SearchPanel,
    /// Zooms the song or the note grid.
    ZoomIn,
    ZoomOut,
    /// Makes everything in the window bigger.
    WindowZoomIn,
    WindowZoomOut,
    /// Back to the screen's own size.
    WindowZoomReset,
    /// The colours of the whole window.
    Theme(Theme),
    /// Light when the Mac is light, and dark when it is dark.
    MatchMac,
    RestoreShortcuts,
    Louder,
    Quieter,
    /// Boxes to click a beat together, on a drum track.
    Steps,
    /// Shows only the note rows in use, or all of them.
    Rows(bool),
    /// A row above those in use, or below.
    AddRow(bool),
    /// Whether one click adds a note.
    Draw,
    Snap,
    /// Shows how loud notes are, the pedal or a wheel below them.
    ShowLane(Lane),
    Metronome,
    /// Click for this many bars before a recording.
    CountIn(u8),
    /// Whether the metronome is silent unless something records.
    ClickOnlyRecording,
    /// Whether a recording waits for the first note, with no count-in.
    StartOnNote,
    /// Click this many times to a beat.
    ClickParts(u8),
    /// Play the song at this share of its tempo, in percent.
    Speed(u8),
    /// Opens a field in the top bar to type where to go.
    GoToBar,
    /// Plays every second step of the song late, or none.
    Swing(swing::Choice),
    /// Turn the loop on or off.
    Loop,
    /// Put the loop around the chosen clip.
    LoopClip,
    /// Move or resize the loop.
    LoopEdit(LoopEdit),
    DeleteClip,
    SplitClips,
    /// Locks the chosen clips, or unlocks them.
    LockClips,
    /// Choose the file of a clip of sound that is missing or damaged.
    FindSound,
    /// With this type of instrument.
    AddTrack(&'static str),
    /// Choose sound files, and put each in the song on a sound track.
    AddSound,
    /// Choose sound files, and make a track for each, which notes play.
    AddPlayed,
    /// Choose another file for the sampler on the chosen track, or for the chosen pad.
    ReplaceSound,
    MuteTrack,
    /// Hear only the tracks that have this on. It is the chosen track here.
    Solo,
    ClearSolo,
    ClearMutes,
    /// Forget the highest level in the Mixer.
    ClearPeak,
    AllEffects,
    /// Rename, move up, move down or delete the chosen track.
    Track(Choice),
    /// How tall the chosen track's row is.
    Height(Height),
    /// How tall every track's row is.
    AllHeights(Height),
    ChooseTrack(TrackId),
    /// Including `Fit` and `Quantise`.
    Note(NoteAction),
    /// Plays the chosen clip this much closer to the grid than it was played, in percent of
    /// the way. `None` is as played.
    Timing(Option<u8>),
    /// How hard a MIDI keyboard's keys have to be hit.
    Touch(Touch),
    /// Link a knob of a MIDI keyboard to the dial or slider that has the keyboard.
    ConnectKnob,
    DisconnectKnob,
    /// Put the dial or slider that has the keyboard back to its usual value.
    UsualValue,
    /// Whether scrolling over a dial or a slider turns it.
    ScrollTurnsDials,
    ConnectButton(Does),
    ConnectedList,
    Grid(GridSize),
    /// Makes the grid's size go by the zoom.
    AutoGrid(Auto),
    FinerGrid,
    CoarserGrid,
    /// Something in the menu of the key.
    Key(KeyChoice),
    /// Uses a tool of the Reshape panel.
    Reshape(ToolKind),
    /// Makes the chosen clip's part this many bars long.
    PartLength(i64),
    /// Opens a field to type any length for the chosen clip's part.
    PartLengthOther,
    /// Makes the chosen clip's part twice as long, with a copy of it in the new half.
    DoublePart,
    /// Of this type, to the chosen track.
    AddEffect(&'static str),
    /// What was copied, to the chosen track.
    PasteEffect,
    /// To the synth of the chosen track.
    AddPanel(Panel),
    /// To the synth of the chosen track.
    AddWave,
    /// Switch, move or remove the effect whose controls show.
    Effect(effect_row::Choice),
    /// Show the controls of the instrument, or of an effect.
    ShowInstrument,
    /// Open the window of sound packs.
    MoreInstruments,
    ShowEffect(DeviceId),
    Preset(PresetId),
    /// Put the drum at this place of the kit on an empty pad.
    AddDrum(u8),
    /// Do this to the pad that shows.
    Pad(PadChoice),
    /// Move the pad that shows one pad over, or swap the two.
    MovePad(Way),
}

/// Every action that is the same in every song, in the order to list them.
pub fn all() -> Vec<ActionId> {
    use crate::row_height::Height as Row;
    use ActionId::*;
    let mut all = vec![
        Play,
        PlayOn,
        StopAll,
        Record,
        RecordFor(0),
        RecordFor(1),
        RecordFor(2),
        RecordFor(4),
        RecordFor(8),
        RubOut,
        Keep,
        Undo,
        Redo,
        New,
        Open,
        Save,
        SaveAs,
        EarlierSaves,
        UseAsStart,
        StartBlank,
        SecondCopy,
        ImportMidi,
        SaveClipMidi,
        SaveSongMidi,
        SongSounds,
        Metronome,
        CountIn(0),
        CountIn(1),
        CountIn(2),
        ClickOnlyRecording,
        StartOnNote,
        ClickParts(1),
        ClickParts(2),
        ClickParts(3),
        ClickParts(4),
        Speed(100),
        Speed(90),
        Speed(75),
        Speed(50),
        GoToBar,
        Loop,
        LoopClip,
        DeleteClip,
        SplitClips,
        LockClips,
        FindSound,
        Export,
        ShareLast,
        ExportAgain,
        ExportPart(Which::Whole),
        ExportPart(Which::Loop),
        ExportPart(Which::Bars),
        ExportFade,
        SongDetails,
        CheckSong,
        StartEmpty,
        Find,
        SendFeedback,
        HeldShortcuts,
        ShowTour,
        ShowNotes,
        ShowSound,
        ShowMixer,
        ShowScore,
        ShowWords,
        WordsFull,
        MarkLine,
        LineBar,
        MixerWindow,
        NotesWindow,
        SoundWindow,
        ClearPeak,
        AllEffects,
        Expand,
        ShowKeys,
        NameChords,
        Instruments,
        ShowFiles,
        SearchPanel,
        Note(NoteAction::Fit),
        ZoomIn,
        ZoomOut,
        WindowZoomIn,
        WindowZoomOut,
        WindowZoomReset,
        Theme(look::Theme::Charcoal),
        Theme(look::Theme::Black),
        Theme(look::Theme::Light),
        MatchMac,
        RestoreShortcuts,
        Note(NoteAction::ChooseAll),
        Note(NoteAction::Choose),
        Note(NoteAction::ChooseRow),
        Note(NoteAction::AddRow),
        Note(NoteAction::Cut),
        Note(NoteAction::Copy),
        Note(NoteAction::Paste),
        Note(NoteAction::Duplicate),
        Note(NoteAction::Delete),
        Note(NoteAction::SwitchOff),
        Note(NoteAction::Join),
        Note(NoteAction::ClearMoves),
        Note(NoteAction::OctaveUp),
        Note(NoteAction::OctaveDown),
        Note(NoteAction::StretchLonger),
        Note(NoteAction::StretchShorter),
        Note(NoteAction::EditLane),
        Note(NoteAction::ToKey),
        Note(NoteAction::PlayChosen),
        Note(NoteAction::ShowOthers),
        Note(NoteAction::SwitchPart),
        Note(NoteAction::PitchFromKeys),
        Note(NoteAction::OpenUp),
        Note(NoteAction::MarkCrowded),
        Note(NoteAction::Tidy),
        Note(NoteAction::Chords),
        Note(NoteAction::ChordSize),
        Note(NoteAction::ChordTurn),
        Note(NoteAction::ChordSpread),
        Note(NoteAction::ChordTry),
        Note(NoteAction::ChangeChord),
        Louder,
        Quieter,
        ClickLoudness,
        Note(NoteAction::Quantise),
        Note(NoteAction::Row(RowChoice::Earlier)),
        Note(NoteAction::Row(RowChoice::Later)),
        Note(NoteAction::Row(RowChoice::Fill(2))),
        Note(NoteAction::Row(RowChoice::Fill(4))),
        Note(NoteAction::Row(RowChoice::Fill(8))),
        Note(NoteAction::Row(RowChoice::Clear)),
        Timing(None),
        Timing(Some(50)),
        Timing(Some(75)),
        Timing(Some(100)),
        Note(NoteAction::Reshape),
        Steps,
        Rows(false),
        Rows(true),
        AddRow(true),
        AddRow(false),
        Draw,
        Snap,
    ];
    let after = all.iter().position(|action| *action == LoopClip);
    let after = after.map_or(all.len(), |place| place + 1);
    all.splice(after..after, self::LoopEdit::ALL.map(ActionId::LoopEdit));
    let after = all.iter().position(|action| *action == Steps);
    let after = after.unwrap_or(all.len());
    all.splice(after..after, ToolKind::ALL.map(Reshape));
    all.extend(Lane::ALL.map(ShowLane));
    all.extend(GridSize::ALL.map(Grid));
    all.extend(Auto::ALL.map(AutoGrid));
    all.extend([FinerGrid, CoarserGrid]);
    // After the grid, so that "1/16" still finds the grid first.
    all.extend(swing::Choice::all().map(ActionId::Swing));
    all.extend(KeyChoice::all().map(Key));
    all.extend(part_length::BARS.map(PartLength));
    all.push(PartLengthOther);
    all.push(DoublePart);
    all.extend([
        AddTrack(SongTrack::SYNTH),
        AddTrack(drum_kit::ID),
        AddSound,
        AddPlayed,
        ReplaceSound,
        Track(Choice::Rename),
        MuteTrack,
        Solo,
        ClearSolo,
        ClearMutes,
        Track(Choice::Duplicate),
        Track(Choice::DuplicateEmpty),
        Track(Choice::Lock),
        Track(Choice::Up),
        Track(Choice::Down),
        Track(Choice::Delete),
        Track(Choice::PlayedBy),
        Height(Row::Folded),
        Height(Row::Normal),
        Height(Row::Tall),
        AllHeights(Row::Folded),
        AllHeights(Row::Normal),
        AllHeights(Row::Tall),
        AddEffect(echo::ID),
        AddEffect(filter::ID),
        AddEffect(utility::ID),
        AddEffect(tone::ID),
        AddEffect(reverb::ID),
        AddEffect(crush::ID),
        AddEffect(drive::ID),
        AddEffect(compressor::ID),
        AddEffect(limiter::ID),
        AddEffect(equaliser::ID),
        AddEffect(soften_s::ID),
        AddEffect(cloud::ID),
        AddEffect(halo::ID),
        AddEffect(smear::ID),
        AddEffect(arpeggiator::ID),
        PasteEffect,
        ShowInstrument,
        MoreInstruments,
    ]);
    all.extend(crate::touch::Touch::ALL.map(Touch));
    all.extend([ConnectKnob, DisconnectKnob]);
    all.extend([UsualValue, ScrollTurnsDials]);
    all.extend(Does::ALL.map(ConnectButton));
    all.push(ConnectedList);
    all.extend(Panel::ALL.map(AddPanel));
    all.push(AddWave);
    all.extend(effect_row::Choice::ALL.map(Effect));
    all.extend(PRESETS.iter().chain(KITS).map(|preset| Preset(preset.id)));
    all.extend((0..one_drum::DRUMS.len() as u8).map(AddDrum));
    let pad = [
        PadChoice::Copy,
        PadChoice::Paste,
        PadChoice::Color,
        PadChoice::Mute,
        PadChoice::Solo,
        PadChoice::MoveOut,
        PadChoice::CopyOut,
        PadChoice::Remove,
    ];
    all.extend(pad.map(Pad));
    all.extend(Way::ALL.map(MovePad));
    all
}

impl ActionId {
    /// Permanent, such as "notes.duplicate". `None` if it belongs to one song. Never change
    /// or reuse one, because people's own shortcuts are saved with it.
    pub fn id(self) -> Option<String> {
        let id = match self {
            Self::Play => "song.play",
            Self::PlayOn => "song.play_on",
            Self::StopAll => "song.stop_all",
            Self::Record => "song.record",
            Self::RecordFor(bars) => return Some(format!("song.record_for_{bars}")),
            Self::RubOut => "song.rub_out",
            Self::Keep => "song.keep",
            Self::Undo => "song.undo",
            Self::Redo => "song.redo",
            Self::New => "song.new",
            Self::Open => "song.open",
            // The list changes, and only the menu clears it.
            Self::OpenRecent(_) | Self::ClearRecent => return None,
            Self::Save => "song.save",
            Self::SaveAs => "song.save_as",
            Self::EarlierSaves => "song.earlier_saves",
            Self::UseAsStart => "song.use_as_start",
            Self::StartBlank => "song.start_blank",
            Self::SecondCopy => "song.second_copy",
            Self::ImportMidi => "song.import_midi",
            Self::SaveClipMidi => "song.save_clip_midi",
            Self::SaveSongMidi => "song.save_song_midi",
            Self::SongSounds => "song.sounds",
            Self::Metronome => "song.metronome",
            Self::CountIn(bars) => return Some(format!("song.count_in_{bars}")),
            Self::ClickOnlyRecording => "song.click_only_recording",
            Self::StartOnNote => "song.start_on_note",
            Self::ClickParts(parts) => return Some(format!("song.click_parts_{parts}")),
            Self::Speed(percent) => return Some(format!("song.speed_{percent}")),
            Self::GoToBar => "song.go_to",
            Self::Swing(choice) => return Some(format!("song.swing_{}", choice.id())),
            Self::Loop => "song.loop",
            Self::LoopClip => "song.loop_clip",
            Self::LoopEdit(edit) => match edit {
                LoopEdit::Later => "song.loop_later",
                LoopEdit::Earlier => "song.loop_earlier",
                LoopEdit::Longer => "song.loop_longer",
                LoopEdit::Shorter => "song.loop_shorter",
                LoopEdit::StartHere => "song.loop_start",
                LoopEdit::EndHere => "song.loop_end",
            },
            Self::DeleteClip => "clip.delete",
            Self::SplitClips => "clip.split",
            Self::LockClips => "clip.lock",
            Self::FindSound => "clip.find_file",
            Self::Export => "song.export",
            Self::ShareLast => "song.share_last",
            Self::ExportAgain => "song.export_again",
            Self::ExportPart(Which::Whole) => "song.export_whole",
            Self::ExportPart(Which::Loop) => "song.export_loop",
            Self::ExportPart(Which::Bars) => "song.export_bars",
            Self::ExportFade => "song.export_fade",
            Self::SongDetails => "song.details",
            Self::CheckSong => "song.check",
            Self::StartEmpty => "song.start_empty",
            Self::Find => "view.find",
            Self::SendFeedback => "help.feedback",
            Self::HeldShortcuts => "help.held_shortcuts",
            Self::ShowTour => "help.tour",
            Self::ShowNotes => "view.notes",
            Self::ShowSound => "view.sound",
            Self::ShowMixer => "view.mixer",
            Self::ShowScore => "view.score",
            Self::ShowWords => "view.words",
            Self::WordsFull => "view.words_full",
            Self::MarkLine => "words.mark_line",
            Self::LineBar => "words.line_bar",
            Self::MixerWindow => "view.mixer_window",
            Self::NotesWindow => "view.notes_window",
            Self::SoundWindow => "view.sound_window",
            Self::ClearPeak => "view.clear_peak",
            Self::AllEffects => "view.all_effects",
            Self::Expand => "view.expand",
            Self::ShowKeys => "view.keys",
            Self::ClickLoudness => "notes.click_loudness",
            Self::NameChords => "view.chord_names",
            Self::Instruments => "view.instruments",
            Self::ShowFiles => "view.files",
            Self::SearchPanel => "view.search_panel",
            Self::ZoomIn => "view.zoom_in",
            Self::ZoomOut => "view.zoom_out",
            Self::WindowZoomIn => "view.window_zoom_in",
            Self::WindowZoomOut => "view.window_zoom_out",
            Self::WindowZoomReset => "view.window_zoom_reset",
            Self::Theme(Theme::Charcoal) => "theme.charcoal",
            Self::Theme(Theme::Black) => "theme.black",
            Self::Theme(Theme::Light) => "theme.light",
            Self::MatchMac => "theme.match",
            Self::RestoreShortcuts => "view.restore_shortcuts",
            Self::Louder => "notes.louder",
            Self::Quieter => "notes.quieter",
            Self::Steps => "notes.steps",
            Self::Rows(false) => "notes.all_rows",
            Self::Rows(true) => "notes.used_rows",
            Self::AddRow(true) => "notes.add_row_above",
            Self::AddRow(false) => "notes.add_row_below",
            Self::Draw => "notes.draw",
            Self::Snap => "notes.snap",
            Self::ShowLane(lane) => match lane {
                Lane::Loudness => "notes.show_loudness",
                Lane::Pedal => "notes.show_pedal",
                Lane::Bend => "notes.show_bend",
                Lane::Wheel => "notes.show_wheel",
                Lane::Pressure => "notes.show_pressure",
                Lane::Swell => "notes.show_swell",
            },
            Self::Note(action) => match action {
                NoteAction::Fit => "view.fit",
                NoteAction::ChooseAll => "notes.choose_all",
                NoteAction::Cut => "notes.cut",
                NoteAction::Copy => "notes.copy",
                NoteAction::Paste => "notes.paste",
                NoteAction::Duplicate => "notes.duplicate",
                NoteAction::Delete => "notes.delete",
                NoteAction::SwitchOff => "notes.switch_off",
                NoteAction::Join => "notes.join",
                NoteAction::ToKey => "notes.to_key",
                NoteAction::PitchFromKeys => "notes.pitch_from_keys",
                NoteAction::OpenUp => "notes.open_up",
                NoteAction::MarkCrowded => "notes.mark_crowded",
                NoteAction::Tidy => "notes.tidy",
                NoteAction::Chords => "notes.chords",
                NoteAction::ChordSize => "notes.chord_size",
                NoteAction::ChordTurn => "notes.chord_turn",
                NoteAction::ChordSpread => "notes.chord_spread",
                NoteAction::ChordTry => "notes.try_chord",
                NoteAction::ChangeChord => "notes.change_chord",
                NoteAction::ClearMoves => "notes.clear_movements",
                NoteAction::OctaveUp => "notes.octave_up",
                NoteAction::OctaveDown => "notes.octave_down",
                NoteAction::StretchLonger => "notes.stretch_longer",
                NoteAction::StretchShorter => "notes.stretch_shorter",
                NoteAction::EditLane => "notes.edit_lane",
                NoteAction::Quantise => "notes.quantise",
                NoteAction::Row(choice) => match choice {
                    RowChoice::Earlier => "notes.row_earlier",
                    RowChoice::Later => "notes.row_later",
                    RowChoice::Fill(2) => "notes.row_fill_2",
                    RowChoice::Fill(4) => "notes.row_fill_4",
                    RowChoice::Fill(_) => "notes.row_fill_8",
                    RowChoice::Clear => "notes.row_clear",
                },
                NoteAction::Reshape => "notes.reshape",
                NoteAction::Choose => "notes.choose",
                NoteAction::ChooseRow => "notes.choose_row",
                NoteAction::AddRow => "notes.add_row",
                NoteAction::PlayChosen => "notes.play_chosen",
                NoteAction::ShowOthers => "notes.show_other_tracks",
                NoteAction::SwitchPart => "notes.switch_track",
            },
            Self::Timing(None) => "notes.timing_off",
            Self::Timing(Some(strength)) => return Some(format!("notes.timing_{strength}")),
            Self::Reshape(kind) => kind.id(),
            Self::Touch(touch) => return Some(format!("keyboard.{}", touch.id())),
            Self::ConnectKnob => "keyboard.connect_knob",
            Self::DisconnectKnob => "keyboard.disconnect_knob",
            Self::UsualValue => "dial.usual_value",
            Self::ScrollTurnsDials => "view.scroll_turns_dials",
            Self::ConnectButton(Does::Play) => "keyboard.connect_play",
            Self::ConnectButton(Does::Record) => "keyboard.connect_record",
            Self::ConnectButton(Does::Loop) => "keyboard.connect_loop",
            Self::ConnectedList => "keyboard.connected",
            Self::AddTrack(kind) if kind == SongTrack::SYNTH => "track.add_synth",
            Self::AddTrack(kind) if kind == drum_kit::ID => "track.add_drums",
            // It needs a permanent id of its own here.
            Self::AddTrack(_) => return None,
            Self::AddSound => "track.add_sound",
            Self::AddPlayed => "track.add_played_sound",
            Self::ReplaceSound => "track.replace_sound",
            Self::MuteTrack => "track.mute",
            Self::Solo => "track.solo",
            Self::ClearSolo => "track.clear_solo",
            Self::ClearMutes => "track.clear_mutes",
            Self::Track(choice) => match choice {
                Choice::Rename => "track.rename",
                Choice::Duplicate => "track.duplicate",
                Choice::DuplicateEmpty => "track.duplicate_empty",
                Choice::Lock => "track.lock",
                Choice::Up => "track.up",
                Choice::Down => "track.down",
                Choice::Delete => "track.delete",
                Choice::PlayedBy => "track.played_by",
            },
            Self::Height(Height::Folded) => "track.fold",
            Self::Height(Height::Normal) => "track.normal_height",
            Self::Height(Height::Tall) => "track.tall",
            Self::AllHeights(Height::Folded) => "track.fold_all",
            Self::AllHeights(Height::Normal) => "track.normal_height_all",
            Self::AllHeights(Height::Tall) => "track.tall_all",
            Self::AddEffect(kind) if kind == echo::ID => "effects.add_echo",
            Self::AddEffect(kind) if kind == filter::ID => "effects.add_filter",
            Self::AddEffect(kind) if kind == utility::ID => "effects.add_utility",
            Self::AddEffect(kind) if kind == tone::ID => "effects.add_tone",
            Self::AddEffect(kind) if kind == reverb::ID => "effects.add_reverb",
            Self::AddEffect(kind) if kind == crush::ID => "effects.add_crush",
            Self::AddEffect(kind) if kind == drive::ID => "effects.add_drive",
            Self::AddEffect(kind) if kind == compressor::ID => "effects.add_compressor",
            Self::AddEffect(kind) if kind == limiter::ID => "effects.add_limiter",
            Self::AddEffect(kind) if kind == equaliser::ID => "effects.add_equaliser",
            Self::AddEffect(kind) if kind == soften_s::ID => "effects.add_soften_s",
            Self::AddEffect(kind) if kind == cloud::ID => "effects.add_cloud",
            Self::AddEffect(kind) if kind == halo::ID => "effects.add_halo",
            Self::AddEffect(kind) if kind == smear::ID => "effects.add_smear",
            // It needs a permanent id of its own here.
            Self::AddEffect(kind) if kind == arpeggiator::ID => "effects.add_arpeggiator",
            // It needs a permanent id of its own here.
            Self::AddEffect(_) => return None,
            Self::AddPanel(Panel::Movement) => "sound.add_movement",
            Self::AddPanel(Panel::Filter) => "sound.add_filter",
            Self::AddPanel(Panel::Spread) => "sound.add_spread",
            Self::AddPanel(Panel::Slide) => "sound.add_slide",
            Self::AddWave => "sound.add_wave",
            Self::Effect(choice) => match choice {
                effect_row::Choice::Switch => "effects.switch",
                effect_row::Choice::HearChange => "effects.hear_change",
                effect_row::Choice::Duplicate => "effects.duplicate",
                effect_row::Choice::Copy => "effects.copy",
                effect_row::Choice::CopyAll => "effects.copy_all",
                effect_row::Choice::Earlier => "effects.earlier",
                effect_row::Choice::Later => "effects.later",
                effect_row::Choice::Remove => "effects.remove",
            },
            Self::PasteEffect => "effects.paste",
            Self::ShowInstrument => "effects.show_instrument",
            Self::MoreInstruments => "sound.more_instruments",
            Self::AddDrum(drum) => {
                let place = one_drum::DRUMS.get(usize::from(drum))?;
                let name = place.name.to_lowercase().replace(' ', "_");
                return Some(format!("pads.add.{name}"));
            }
            Self::Pad(choice) => match choice {
                PadChoice::Copy => "pads.copy",
                PadChoice::Paste => "pads.paste",
                PadChoice::Color => "pads.colour",
                PadChoice::Mute => "pads.mute",
                PadChoice::Solo => "pads.solo",
                PadChoice::MoveOut => "pads.to_track",
                PadChoice::CopyOut => "pads.copy_to_track",
                PadChoice::Remove => "pads.remove",
                // It is the same as `ReplaceSound`.
                PadChoice::Rename | PadChoice::Replace => return None,
            },
            Self::MovePad(way) => match way {
                Way::Left => "pads.move_left",
                Way::Right => "pads.move_right",
                Way::Up => "pads.move_up",
                Way::Down => "pads.move_down",
            },
            Self::ChooseTrack(_) | Self::ShowEffect(_) => return None,
            Self::Grid(size) => return Some(format!("grid.{}", size.name())),
            Self::AutoGrid(Auto::Straight) => "grid.auto",
            Self::AutoGrid(Auto::Triplets) => "grid.auto triplets",
            Self::FinerGrid => "grid.finer",
            Self::CoarserGrid => "grid.coarser",
            Self::Key(choice) => return Some(choice.id()),
            Self::PartLength(bars) => return Some(format!("clip.bars_{bars}")),
            Self::PartLengthOther => "clip.length",
            Self::DoublePart => "clip.double",
            Self::Preset(id) => return Some(format!("sound.{}", id.0)),
        };
        Some(id.into())
    }

    /// The heading that it belongs to.
    pub fn group(self) -> &'static str {
        match self {
            Self::Play
            | Self::PlayOn
            | Self::StopAll
            | Self::Record
            | Self::RecordFor(_)
            | Self::RubOut
            | Self::Keep
            | Self::Undo
            | Self::Redo
            | Self::New
            | Self::Open
            | Self::OpenRecent(_)
            | Self::ClearRecent
            | Self::Save
            | Self::SaveAs
            | Self::EarlierSaves
            | Self::UseAsStart
            | Self::StartBlank
            | Self::SecondCopy
            | Self::ImportMidi
            | Self::SaveClipMidi
            | Self::SaveSongMidi
            | Self::SongSounds
            | Self::Metronome
            | Self::CountIn(_)
            | Self::ClickOnlyRecording
            | Self::StartOnNote
            | Self::ClickParts(_)
            | Self::Speed(_)
            | Self::GoToBar
            | Self::Swing(_)
            | Self::Loop
            | Self::LoopClip
            | Self::LoopEdit(_)
            | Self::DeleteClip
            | Self::SplitClips
            | Self::LockClips
            | Self::FindSound
            | Self::Export
            | Self::ShareLast
            | Self::ExportAgain
            | Self::ExportPart(_)
            | Self::ExportFade
            | Self::SongDetails
            | Self::CheckSong
            | Self::StartEmpty
            | Self::Key(_) => "Song",
            Self::Find
            | Self::ShowNotes
            | Self::ShowSound
            | Self::ShowMixer
            | Self::ShowScore
            | Self::ShowWords
            | Self::WordsFull
            | Self::MarkLine
            | Self::LineBar
            | Self::MixerWindow
            | Self::NotesWindow
            | Self::SoundWindow
            | Self::ClearPeak
            | Self::AllEffects
            | Self::Expand
            | Self::ShowKeys
            | Self::NameChords
            | Self::Instruments
            | Self::ShowFiles
            | Self::SearchPanel
            | Self::Note(NoteAction::Fit)
            | Self::ZoomIn
            | Self::ZoomOut
            | Self::WindowZoomIn
            | Self::WindowZoomOut
            | Self::WindowZoomReset
            | Self::Theme(_)
            | Self::MatchMac
            | Self::ScrollTurnsDials
            | Self::RestoreShortcuts => "View",
            Self::UsualValue => "Dials",
            Self::SendFeedback | Self::HeldShortcuts | Self::ShowTour => "Help",
            Self::Note(_)
            | Self::Louder
            | Self::ClickLoudness
            | Self::Quieter
            | Self::Steps
            | Self::Rows(_)
            | Self::AddRow(_)
            | Self::Draw
            | Self::Snap
            | Self::ShowLane(_)
            | Self::Grid(_)
            | Self::Timing(_)
            | Self::AutoGrid(_)
            | Self::FinerGrid
            | Self::CoarserGrid
            | Self::PartLength(_)
            | Self::PartLengthOther
            | Self::DoublePart
            | Self::Reshape(_) => "Notes",
            Self::AddDrum(_) | Self::Pad(_) | Self::MovePad(_) => "Drum pads",
            Self::AddTrack(_)
            | Self::AddSound
            | Self::AddPlayed
            | Self::ReplaceSound
            | Self::MuteTrack
            | Self::Solo
            | Self::ClearSolo
            | Self::ClearMutes
            | Self::Track(_)
            | Self::Height(_)
            | Self::AllHeights(_)
            | Self::ChooseTrack(_) => "Tracks",
            Self::AddEffect(_)
            | Self::Effect(_)
            | Self::PasteEffect
            | Self::ShowInstrument
            | Self::ShowEffect(_) => "Effects",
            Self::Preset(_) | Self::AddPanel(_) | Self::AddWave | Self::MoreInstruments => "Sounds",
            Self::Touch(_)
            | Self::ConnectKnob
            | Self::DisconnectKnob
            | Self::ConnectButton(_)
            | Self::ConnectedList => "MIDI keyboard",
        }
    }

    /// Whether people may choose its keys.
    pub fn can_change_keys(self) -> bool {
        // An instrument from a pack is not in `all()`, so `Shortcuts` could not keep its keys,
        // and giving it some would only take them from something else.
        if let Self::Preset(id) = self
            && !PRESETS.iter().chain(KITS).any(|preset| preset.id == id)
        {
            return false;
        }
        self.id().is_some() && !matches!(self.default_keys(), Some(Keys::Fixed(_)))
    }

    /// Other words that find it.
    pub fn search_words(self) -> &'static str {
        match self {
            Self::Play => "start pause",
            Self::PlayOn => "carry on resume continue",
            Self::StopAll => "panic silence quiet hang stuck howl echo reverb ring",
            Self::Record => "capture",
            Self::RecordFor(_) => "record length loop",
            Self::RubOut => "erase delete remove notes hits",
            Self::Keep => "capture before missed retrospective",
            Self::Undo => "back mistake",
            Self::Redo => "again",
            Self::New => "create project",
            Self::Open => "load project",
            Self::OpenRecent(_) => "recent song project load",
            Self::ClearRecent => "forget recent songs",
            Self::Save => "keep",
            Self::SaveAs => "copy rename",
            Self::EarlierSaves => "versions history backup restore revert previous",
            Self::UseAsStart => "template default set up new",
            Self::StartBlank => "template default empty new",
            Self::SecondCopy => "backup disk drive usb folder safe",
            Self::ImportMidi => "open bring in mid loop tune",
            Self::SaveClipMidi => "export mid part",
            Self::SaveSongMidi => "export mid",
            Self::SongSounds => "recordings samples licence source files credits release",
            Self::Metronome => "click beat count",
            Self::CountIn(_) => "metronome precount before recording",
            Self::ClickOnlyRecording => "metronome beat silent",
            Self::StartOnNote => "record wait first note count-in cue",
            Self::ClickParts(_) => "metronome subdivision halves thirds quarters shuffle",
            Self::Speed(_) => "practise slow down half speed",
            Self::GoToBar => "jump position time seek minutes seconds",
            Self::Swing(_) => "shuffle groove feel triplet late",
            Self::Loop => "repeat cycle",
            Self::LoopClip => "repeat cycle around",
            Self::LoopEdit(edit) => match edit {
                LoopEdit::Later => "repeat cycle forward next later",
                LoopEdit::Earlier => "repeat cycle previous earlier",
                LoopEdit::Longer => "repeat cycle double longer",
                LoopEdit::Shorter => "repeat cycle halve shorter",
                LoopEdit::StartHere => "repeat cycle set in point",
                LoopEdit::EndHere => "repeat cycle set out point",
            },
            Self::DeleteClip => "remove erase",
            Self::SplitClips => "cut divide",
            Self::LockClips => "unlock protect padlock part",
            Self::FindSound => "missing damaged relink wave",
            Self::Export => "wav bounce render mixdown",
            Self::ShareLast => "send upload soundcloud airdrop mail finder",
            Self::ExportAgain => "repeat same next wav bounce render",
            Self::ExportPart(_) => "wav bounce render range section",
            Self::ExportFade => "wav tail echoes ring out",
            Self::SongDetails => "title artist album year cover art picture tags metadata",
            Self::CheckSong => "export problems mistakes muted solo missing",
            Self::StartEmpty => "clear blank",
            Self::Find => "search help shortcuts",
            Self::ShowTour => "tour guide walk through getting started onboarding help new",
            Self::SendFeedback => "help bug report broken idea question contact email",
            Self::HeldShortcuts => "help command key panel hint cheat sheet",
            Self::ShowNotes => "piano roll grid",
            Self::ShowSound => "synth instrument",
            Self::ShowMixer => "levels volume pan faders meters balance",
            Self::ShowScore => "watch listen drawing picture lines visual calm",
            Self::ShowWords => "lyrics sing text type",
            Self::WordsFull => "lyrics sing large big screen karaoke",
            Self::MarkLine => "lyrics tap time bar",
            Self::LineBar => "lyrics move time number",
            Self::MixerWindow | Self::NotesWindow | Self::SoundWindow => {
                "separate second screen pop out detach float dock"
            }
            Self::ClearPeak => "meter reset loud clip",
            Self::AllEffects => "list every plug-in find echo reverb",
            Self::Expand => "bigger full",
            Self::ShowKeys => "piano keyboard",
            Self::ClickLoudness => "velocity touch mouse soft hard keys pads",
            Self::NameChords => "notes interval harmony status line",
            Self::Instruments => "panel browser sounds library presets",
            Self::ShowFiles => "folders samples browser",
            Self::SearchPanel => "find sounds samples folders",
            Self::ZoomIn => "closer",
            Self::ZoomOut => "further",
            Self::WindowZoomIn => "bigger larger scale interface text size",
            Self::WindowZoomOut => "smaller scale interface text size",
            Self::WindowZoomReset => "usual 100% scale interface text size",
            Self::Theme(theme) if theme.is_dark() => "colours colors appearance dark mode",
            Self::Theme(_) => "colours colors appearance bright mode",
            Self::MatchMac => "colours colors appearance system automatic light dark mode",
            Self::RestoreShortcuts => "reset default",
            Self::Louder | Self::Quieter => "velocity volume",
            Self::Steps => "step sequencer drums beat pattern boxes melody bass",
            Self::Rows(_) => "hide unused empty note rows fold",
            Self::AddRow(_) => "pitch note row",
            Self::Draw => "pencil click add notes mode",
            Self::Snap => "grid magnet",
            Self::ShowLane(lane) => match lane {
                Lane::Loudness => "velocity volume lane",
                Lane::Pedal => "sustain hold lane",
                Lane::Bend => "pitch wheel lane",
                Lane::Wheel => "modulation vibrato lane",
                Lane::Pressure => "aftertouch press lane",
                Lane::Swell => "expression volume pedal lane",
            },
            Self::Note(action) => match action {
                NoteAction::Fit => "zoom everything",
                NoteAction::ChooseAll => "select",
                NoteAction::Cut | NoteAction::Copy | NoteAction::Paste => "",
                NoteAction::Duplicate => "repeat copy",
                NoteAction::Delete => "remove erase",
                NoteAction::SwitchOff => "switch on mute unmute deactivate",
                NoteAction::Join => "merge glue one",
                NoteAction::ToKey => "scale fit in tune",
                NoteAction::PitchFromKeys => "keyboard midi retune transpose play",
                NoteAction::ClearMoves => "remove slide wobble vibrato",
                NoteAction::OctaveUp => "higher transpose",
                NoteAction::OctaveDown => "lower transpose",
                NoteAction::StretchLonger => "slower spread scale double time",
                NoteAction::StretchShorter => "faster squeeze scale half time",
                NoteAction::EditLane => "sustain bend modulation move timing keyboard",
                NoteAction::Quantise => "quantize timing tidy",
                NoteAction::Tidy => "clean doubled double short stray mistakes",
                NoteAction::Row(_) => "drum turn rotate shift repeat empty pattern",
                NoteAction::Reshape => "transform change tools",
                NoteAction::Choose => "select alike similar every loudness length",
                NoteAction::ChooseRow => "select pitch note name drum",
                NoteAction::AddRow => "select also more",
                NoteAction::PlayChosen => "hear listen selection preview",
                NoteAction::ShowOthers => "ghost faint tracks behind",
                NoteAction::SwitchPart => "ghost faint go to track",
                NoteAction::OpenUp | NoteAction::MarkCrowded => "muddy voicing low interval",
                NoteAction::Chords | NoteAction::ChordSize => "chord harmony triad seventh",
                NoteAction::ChordTurn => "chord inversion",
                NoteAction::ChordTry => "chord preview hear progression",
                NoteAction::ChordSpread => "chord voicing open wide",
                NoteAction::ChangeChord => "chord type inversion spread major minor",
            },
            Self::Timing(_) => "quantize quantise loose tight groove",
            Self::Touch(_) => "velocity sensitivity curve loudness",
            Self::ConnectKnob => "midi learn map controller link",
            Self::UsualValue => "default reset dial slider",
            Self::ScrollTurnsDials => "mouse wheel trackpad slider knob",
            Self::DisconnectKnob => "midi learn unmap unlink",
            Self::ConnectButton(_) => "midi learn transport map controller link",
            Self::ConnectedList => "midi knobs buttons links list map",
            Self::Reshape(kind) => kind.other_names(),
            Self::Grid(GridSize::Five) => "snap step quintuplet fives five or seven",
            Self::Grid(GridSize::Seven) => "snap step septuplet sevens five or seven",
            Self::Grid(
                GridSize::QuarterDotted | GridSize::EighthDotted | GridSize::SixteenthDotted,
            ) => "snap step dot",
            Self::Grid(_) => "snap step",
            Self::AutoGrid(_) => "snap step zoom adaptive",
            Self::FinerGrid => "snap step smaller",
            Self::CoarserGrid => "snap step bigger wider",
            Self::Key(KeyChoice::Part) => "key scale tune notes fit part",
            Self::Key(KeyChoice::Find) => "guess detect work out which key scale",
            Self::Key(KeyChoice::InKey) => "play in key scale no wrong notes letters",
            Self::Key(KeyChoice::Chords) => "chords one finger key play harmony",
            Self::Key(KeyChoice::Move) => "key scale transpose shift capo",
            Self::Key(_) => "key scale tune notes fit",
            Self::PartLength(_) | Self::PartLengthOther => {
                "bars part clip loop longer shorter repeat"
            }
            Self::DoublePart => "copy repeat twice bars longer part",
            Self::AddTrack(_) => "new instrument",
            Self::AddSound => "import sample audio wav load new track timeline",
            Self::AddPlayed => "import sample audio wav load new sampler keys",
            Self::ReplaceSound => "change swap sample audio wav load",
            Self::MuteTrack => "silence quiet",
            Self::Solo => "hear only alone",
            Self::ClearSolo => "stop soloing all hear everything",
            Self::ClearMutes => "unmute all",
            Self::Track(choice) => match choice {
                Choice::Rename => "name",
                Choice::Duplicate => "copy double clone",
                Choice::DuplicateEmpty => "copy double clone empty sound parts",
                Choice::Lock => "unlock protect padlock",
                Choice::Up | Choice::Down => "order",
                Choice::Delete => "remove erase",
                Choice::PlayedBy => "midi keyboard channel two players split",
            },
            Self::Height(Height::Folded) | Self::AllHeights(Height::Folded) => {
                "collapse smaller row height"
            }
            Self::Height(Height::Normal) | Self::AllHeights(Height::Normal) => {
                "unfold reset row size"
            }
            Self::Height(Height::Tall) | Self::AllHeights(Height::Tall) => {
                "grow bigger expand row height"
            }
            Self::ChooseTrack(_) => "choose instrument",
            Self::AddEffect(kind) if kind == filter::ID => "cutoff low pass high pass sweep fx",
            Self::AddEffect(kind) if kind == utility::ID => "gain volume width stereo mono bass fx",
            Self::AddEffect(kind) if kind == tone::ID => "eq equaliser bass treble mids rumble fx",
            Self::AddEffect(kind) if kind == reverb::ID => "room hall space ambience fx",
            Self::AddEffect(kind) if kind == crush::ID => "bitcrusher lo-fi crunch grit sampler fx",
            Self::AddEffect(kind) if kind == equaliser::ID => {
                "eq bass treble mud harsh air notch bell shelf fx"
            }
            Self::AddEffect(kind) if kind == drive::ID => {
                "distortion saturation overdrive fuzz grit warm fx"
            }
            Self::AddEffect(kind) if kind == compressor::ID => {
                "squash punch glue even loud dynamics fx"
            }
            Self::AddEffect(kind) if kind == limiter::ID => {
                "loud louder maximise peak ceiling master dynamics fx"
            }
            Self::AddEffect(kind) if kind == soften_s::ID => {
                "de-esser deesser sibilance harsh sharp voice vocal fx"
            }
            Self::AddEffect(kind) if kind == cloud::ID => {
                "granular grains texture pad ambient scatter fx"
            }
            Self::AddEffect(kind) if kind == halo::ID => {
                "shimmer reverb octave space ambient texture fx"
            }
            Self::AddEffect(kind) if kind == smear::ID => {
                "diffusion blur soft wash ambient texture fx"
            }
            Self::AddEffect(kind) if kind == arpeggiator::ID => "arp arpeggio chord notes synth",
            Self::AddEffect(_) => "new delay fx",
            Self::AddPanel(Panel::Movement) => "vibrato waver lfo synth",
            Self::AddPanel(Panel::Filter) => "cutoff brightness resonance sweep synth",
            Self::AddPanel(Panel::Spread) => "wide stereo thick unison synth",
            Self::AddPanel(Panel::Slide) => "glide portamento mono legato synth",
            Self::AddWave => "new oscillator layer thicker synth",
            Self::Effect(choice) => match choice {
                effect_row::Choice::Switch => "bypass fx",
                effect_row::Choice::HearChange => "delta difference removed listen fx",
                effect_row::Choice::Duplicate => "copy double clone fx",
                effect_row::Choice::Copy | effect_row::Choice::CopyAll => "clipboard fx",
                effect_row::Choice::Earlier | effect_row::Choice::Later => "order fx",
                effect_row::Choice::Remove => "delete erase fx",
            },
            Self::PasteEffect => "clipboard fx",
            Self::ShowInstrument => "synth drums envelope adsr lfo oscillator portamento",
            Self::MoreInstruments => "download packs orchestra piano guitar recorded",
            Self::ShowEffect(_) => "show fx",
            Self::AddDrum(drum) => match one_drum::DRUMS.get(usize::from(drum)).map(|d| d.kind) {
                Some(DrumKind::Rim) => "new pad sound percussion side stick",
                Some(DrumKind::Shaker) => "new pad sound percussion maraca",
                Some(DrumKind::Cowbell) => "new pad sound percussion",
                Some(DrumKind::Crash | DrumKind::Ride) => "new pad sound cymbal",
                Some(DrumKind::HandDrum) => "new pad sound percussion conga bongo",
                _ => "new pad sound",
            },
            Self::Pad(PadChoice::Color) => "drum color",
            Self::Pad(_) => "drum",
            Self::MovePad(_) => "drum swap rearrange reorder",
            Self::Preset(id) if let Some(item) = crate::packs::seen(id) => match item.category {
                Category::Texture => item.also,
                _ => "recorded instrument preset",
            },
            Self::Preset(id) => {
                let preset = PRESETS.iter().chain(KITS).find(|preset| preset.id == id);
                match preset.map(|preset| preset.category) {
                    Some(Category::Drums) => "drum kit preset",
                    Some(Category::Bass) => "bass preset",
                    Some(Category::Lead) => "lead preset",
                    Some(Category::Pluck) => "pluck preset",
                    Some(Category::Keys) => "keys preset",
                    Some(Category::Pad) => "pad preset",
                    Some(Category::Organ) => "organ preset",
                    Some(Category::Strings) => "strings preset",
                    Some(Category::Brass) => "brass preset",
                    Some(Category::Bells) => "bells preset",
                    Some(Category::Effects) => "effects preset",
                    Some(Category::Guitar) => "guitar preset",
                    Some(Category::Woodwind) => "woodwind preset",
                    Some(Category::Texture) => "textures preset",
                    None => "preset",
                }
            }
        }
    }

    pub fn default_keys(self) -> Option<Keys> {
        let command = |key| Keys::Command { key, shift: false };
        let letter = |letter| command(Key::Character(letter));
        let shifted = |letter| Keys::Command {
            key: Key::Character(letter),
            shift: true,
        };
        Some(match self {
            Self::Play => Keys::Fixed("Space"),
            // A pad that has the keyboard handles these.
            Self::MovePad(way) => Keys::Fixed(match way {
                Way::Left => "⌥ ←",
                Way::Right => "⌥ →",
                Way::Up => "⌥ ↑",
                Way::Down => "⌥ ↓",
            }),
            Self::PlayOn => Keys::Fixed("⇧ Space"),
            // What a Mac uses to call something off.
            Self::StopAll => letter('.'),
            Self::Record => letter('r'),
            Self::Keep => shifted('r'),
            Self::Undo => letter('z'),
            Self::Redo => shifted('z'),
            Self::New => letter('n'),
            Self::Open => letter('o'),
            Self::Save => letter('s'),
            Self::SaveAs => shifted('s'),
            Self::Export => letter('e'),
            Self::Loop => letter('l'),
            Self::LoopClip => shifted('l'),
            Self::SplitClips => letter('t'),
            Self::Find => letter('k'),
            Self::SearchPanel => letter('f'),
            Self::ShowNotes => letter('1'),
            Self::ShowSound => letter('2'),
            Self::ShowMixer => letter('3'),
            Self::ShowScore => letter('4'),
            Self::MarkLine => command(Key::Enter),
            Self::ShowKeys => shifted('k'),
            Self::ZoomIn => letter(']'),
            Self::ZoomOut => letter('['),
            // As in a browser.
            Self::WindowZoomIn => letter('='),
            Self::WindowZoomOut => letter('-'),
            Self::WindowZoomReset => letter('0'),
            Self::Draw => letter('b'),
            Self::Louder => command(Key::Up),
            Self::Quieter => command(Key::Down),
            Self::Note(action) => match action {
                NoteAction::Fit => letter('9'),
                NoteAction::ChooseAll => letter('a'),
                NoteAction::Cut => letter('x'),
                NoteAction::Copy => letter('c'),
                NoteAction::Paste => letter('v'),
                NoteAction::Duplicate => letter('d'),
                NoteAction::SwitchOff => shifted('d'),
                NoteAction::Delete => Keys::Fixed("⌫"),
                NoteAction::OctaveUp => Keys::Fixed("⇧ ↑"),
                NoteAction::OctaveDown => Keys::Fixed("⇧ ↓"),
                NoteAction::Quantise => letter('u'),
                NoteAction::Join
                | NoteAction::StretchLonger
                | NoteAction::StretchShorter
                | NoteAction::EditLane
                | NoteAction::ToKey
                | NoteAction::PitchFromKeys
                | NoteAction::ClearMoves
                | NoteAction::Reshape
                | NoteAction::Choose
                | NoteAction::ChooseRow
                | NoteAction::AddRow
                | NoteAction::PlayChosen
                | NoteAction::ShowOthers
                | NoteAction::SwitchPart
                | NoteAction::OpenUp
                | NoteAction::MarkCrowded
                | NoteAction::Tidy
                | NoteAction::Row(_)
                | NoteAction::Chords
                | NoteAction::ChordSize
                | NoteAction::ChordTurn
                | NoteAction::ChordSpread
                | NoteAction::ChordTry
                | NoteAction::ChangeChord => {
                    return None;
                }
            },
            _ => return None,
        })
    }

    /// Whether holding its keys down does it again.
    pub fn repeats(self) -> bool {
        matches!(
            self,
            Self::Undo
                | Self::Redo
                | Self::ZoomIn
                | Self::ZoomOut
                | Self::WindowZoomIn
                | Self::WindowZoomOut
                | Self::Louder
                | Self::ClickLoudness
                | Self::Quieter
        )
    }

    /// Whether its shortcut is for the grid, so that it needs the Notes tab to be showing
    /// and means something else while text is being typed.
    pub fn is_for_grid(self) -> bool {
        matches!(
            self,
            Self::Note(_)
                | Self::ZoomIn
                | Self::ZoomOut
                | Self::Louder
                | Self::ClickLoudness
                | Self::Quieter
                | Self::Draw
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keys {
    /// Held with Command. Shift counts only with letters and named keys,
    /// because a symbol already says whether Shift was held.
    Command { key: Key, shift: bool },
    /// The widgets handle these themselves. This is the text to show.
    Fixed(&'static str),
}

/// The keys with a name in the settings file.
const NAMED: [(&str, Key); 11] = [
    ("up", Key::Up),
    ("down", Key::Down),
    ("left", Key::Left),
    ("right", Key::Right),
    ("home", Key::Home),
    ("end", Key::End),
    ("pageup", Key::PageUp),
    ("pagedown", Key::PageDown),
    ("enter", Key::Enter),
    ("backspace", Key::Backspace),
    ("delete", Key::Delete),
];

pub const NEEDS_COMMAND: &str = "Hold ⌘ as well. Letters on their own play notes.";
pub const ONLY_COMMAND: &str = "Use only ⌘, or ⇧ and ⌘.";
pub const FOR_THE_MAC: &str = "Your Mac uses this one.";

impl Keys {
    /// The keys that someone pressed for an action, or why they cannot be used. There is
    /// nothing to say about keys that are not meant as an answer.
    pub fn chosen(key: Key, modifiers: Modifiers) -> Result<Self, Option<&'static str>> {
        if !modifiers.command {
            return Err(Some(NEEDS_COMMAND));
        }
        if modifiers.word || modifiers.control {
            return Err(Some(ONLY_COMMAND));
        }
        let keys = Self::pressed(key, modifiers).ok_or(None)?;
        if let Self::Command {
            key: Key::Character('q' | 'h'),
            shift: false,
        } = keys
        {
            return Err(Some(FOR_THE_MAC));
        }
        // Whatever can be written can be used.
        keys.write().map(|_| keys).ok_or(None)
    }

    /// As in the settings file. `None` if it is not allowed.
    pub fn read(text: &str) -> Option<Self> {
        let rest = text.strip_prefix("cmd+")?;
        let (shift, name) = match rest.strip_prefix("shift+") {
            Some(name) => (true, name),
            None => (false, rest),
        };
        let named = NAMED.iter().find(|(other, _)| *other == name);
        let mut letters = name.chars();
        let key = match (named, letters.next(), letters.next()) {
            (Some((_, key)), ..) => *key,
            (None, Some(letter), None) => Key::Character(letter),
            _ => return None,
        };
        let keys = Self::Command { key, shift };
        // There is only one way to write each.
        (keys.write()? == text).then_some(keys)
    }

    /// `None` if it is not allowed.
    pub fn write(self) -> Option<String> {
        let Self::Command { key, shift } = self else {
            return None;
        };
        let held = Modifiers {
            command: true,
            shift,
            ..Modifiers::default()
        };
        // Such as Shift with a symbol, which no press can mean.
        if Self::pressed(key, held) != Some(self) {
            return None;
        }
        let name = match key {
            Key::Character('q' | 'h') if !shift => return None,
            Key::Character(letter) if letter.is_whitespace() || letter.is_control() => return None,
            Key::Character(letter) => letter.to_string(),
            _ => NAMED.iter().find(|(_, other)| *other == key)?.0.into(),
        };
        Some(format!("cmd+{}{name}", if shift { "shift+" } else { "" }))
    }

    /// What a key press means, if it could be a shortcut.
    pub fn pressed(key: Key, modifiers: Modifiers) -> Option<Self> {
        if !modifiers.command || modifiers.control {
            return None;
        }
        let (key, shift) = match key {
            // The same key on many keyboards.
            Key::Character('+') => (Key::Character('='), false),
            Key::Character(symbol) if !symbol.is_alphabetic() => (key, false),
            Key::Character(letter) => {
                let mut small = letter.to_lowercase();
                // A few letters have no single small one.
                let small = small.next().filter(|_| small.next().is_none());
                (Key::Character(small.unwrap_or(letter)), modifiers.shift)
            }
            _ => (key, modifiers.shift),
        };
        Some(Self::Command { key, shift })
    }

    /// As menus show it, such as "⇧⌘Z".
    pub fn shown(self) -> String {
        let (key, shift) = match self {
            Self::Fixed(text) => return text.into(),
            Self::Command { key, shift } => (key, shift),
        };
        let name = match key {
            Key::Left => "←",
            Key::Right => "→",
            Key::Up => "↑",
            Key::Down => "↓",
            Key::Home => " Home",
            Key::End => " End",
            Key::PageUp => " Page Up",
            Key::PageDown => " Page Down",
            Key::Tab => " Tab",
            Key::Enter => " Enter",
            Key::Space => " Space",
            Key::Escape => " Esc",
            Key::Backspace => "⌫",
            Key::Delete => "⌦",
            Key::F10 => " F10",
            Key::Character(letter) => &letter.to_uppercase().to_string(),
        };
        format!("{}⌘{name}", if shift { "⇧" } else { "" })
    }
}

/// Which keys do what.
pub struct Shortcuts {
    /// Whatever has keys. No two have the same.
    keys: Vec<(ActionId, Keys)>,
    /// What the settings file says, by action id, including what cannot be used.
    changes: BTreeMap<String, Option<String>>,
}

/// A change to one line of the settings file.
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Set(Option<String>),
    Remove,
}

impl Change {
    pub fn make(self, id: String, shortcuts: &mut BTreeMap<String, Option<String>>) {
        match self {
            Self::Set(keys) => _ = shortcuts.insert(id, keys),
            Self::Remove => _ = shortcuts.remove(&id),
        }
    }
}

impl Default for Shortcuts {
    /// The default keys.
    fn default() -> Self {
        Self::with(&BTreeMap::new())
    }
}

/// What a line of the settings file says about an action, if this version can use it.
fn change_to(action: ActionId, changes: &BTreeMap<String, Option<String>>) -> Option<Option<Keys>> {
    if !action.can_change_keys() {
        return None;
    }
    match changes.get(&action.id()?)? {
        None => Some(None),
        Some(text) => Keys::read(text).map(Some),
    }
}

impl Shortcuts {
    /// The default keys, apart from these changes. What people chose wins over a default,
    /// and the first in the list wins if two of their choices are the same.
    pub fn with(changes: &BTreeMap<String, Option<String>>) -> Self {
        let all = all();
        let mut keys: Vec<(ActionId, Keys)> = Vec::new();
        for chosen in [true, false] {
            for action in &all {
                let change = change_to(*action, changes);
                let wanted = match change {
                    Some(wanted) if chosen => wanted,
                    None if !chosen => action.default_keys(),
                    _ => None,
                };
                if let Some(wanted) = wanted
                    && keys.iter().all(|(_, other)| *other != wanted)
                {
                    keys.push((*action, wanted));
                }
            }
        }
        Self {
            keys,
            changes: changes.clone(),
        }
    }

    /// Gives an action these keys, and takes them from whatever had them.
    /// Returns what to write in the file.
    pub fn set(&mut self, action: ActionId, keys: Option<Keys>) -> Vec<(String, Change)> {
        if !action.can_change_keys() {
            return Vec::new();
        }
        let line = |action: ActionId, keys: Option<Keys>| {
            let change = if keys == action.default_keys() {
                Change::Remove
            } else {
                Change::Set(keys.and_then(Keys::write))
            };
            Some((action.id()?, change))
        };
        let mut lines = Vec::new();
        for other in all().into_iter().filter(|other| *other != action) {
            // The file may also have given them to an action that did not get them.
            let had = self.keys(other).filter(|_| other.can_change_keys());
            let wanted = change_to(other, &self.changes).flatten();
            if keys.is_some() && [had, wanted].contains(&keys) {
                lines.extend(line(other, None));
            }
        }
        lines.extend(line(action, keys));
        self.make(&lines);
        lines
    }

    /// Goes back to the default keys. Returns what to write in the file.
    pub fn restore(&mut self) -> Vec<(String, Change)> {
        let ids = all().into_iter().filter_map(ActionId::id);
        let ids = ids.filter(|id| self.changes.contains_key(id));
        let lines: Vec<_> = ids.map(|id| (id, Change::Remove)).collect();
        self.make(&lines);
        lines
    }

    /// Makes these changes just as they will be read back the next time.
    fn make(&mut self, lines: &[(String, Change)]) {
        for (id, change) in lines {
            change.clone().make(id.clone(), &mut self.changes);
        }
        *self = Self::with(&self.changes);
    }

    pub fn is_default(&self, action: ActionId) -> bool {
        self.keys(action) == action.default_keys()
    }

    pub fn are_default(&self) -> bool {
        all().into_iter().all(|action| self.is_default(action))
    }

    pub fn keys(&self, action: ActionId) -> Option<Keys> {
        let mut keys = self.keys.iter();
        keys.find(|(other, _)| *other == action)
            .map(|(_, keys)| *keys)
    }

    pub fn action(&self, keys: Keys) -> Option<ActionId> {
        let mut all = self.keys.iter();
        all.find(|(_, other)| *other == keys)
            .map(|(action, _)| *action)
    }
}

/// Something that can be done now, or the reason why not.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub action: ActionId,
    pub name: String,
    pub reason: Option<&'static str>,
}

/// Places in `entries`, best first. `recent` has the latest first.
pub fn find(typed: &str, entries: &[Entry], recent: &[ActionId]) -> Vec<usize> {
    let typed = typed.to_lowercase();
    let typed: Vec<_> = typed.split_whitespace().collect();
    let recent = &recent[..recent.len().min(RECENT)];
    let mut found: Vec<_> = entries
        .iter()
        .enumerate()
        .filter_map(|(place, entry)| {
            let starts = |text: &str, typed: &str| {
                text.split_whitespace().any(|word| word.starts_with(typed))
            };
            let name = entry.name.to_lowercase();
            let mut only_name = true;
            for word in &typed {
                if starts(&name, word) {
                    continue;
                }
                only_name = false;
                let group = entry.action.group().to_lowercase();
                if !starts(&group, word) && !starts(entry.action.search_words(), word) {
                    return None;
                }
            }
            let used = recent.iter().position(|action| *action == entry.action);
            let used = used.unwrap_or(RECENT);
            Some((!only_name, entry.reason.is_some(), used, place))
        })
        .collect();
    found.sort_unstable();
    found.into_iter().map(|(.., place)| place).collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    const NONE: Modifiers = Modifiers {
        shift: false,
        command: false,
        word: false,
        control: false,
    };
    const COMMAND: Modifiers = Modifiers {
        command: true,
        ..NONE
    };

    fn entry(action: ActionId, name: &str) -> Entry {
        Entry {
            action,
            name: name.into(),
            reason: None,
        }
    }

    #[test]
    fn a_pack_instrument_takes_no_keys_from_anything() {
        // A number that no built-in sound has, as the instruments from packs have.
        let pack = ActionId::Preset(PresetId(3_388_150_939));
        let mut shortcuts = Shortcuts::default();
        let export = shortcuts.keys(ActionId::Export);
        assert!(export.is_some());
        assert!(!pack.can_change_keys());
        assert!(shortcuts.set(pack, export).is_empty());
        assert_eq!(shortcuts.keys(ActionId::Export), export);
        assert!(ActionId::Preset(PRESETS[0].id).can_change_keys());
    }

    fn some() -> Vec<Entry> {
        let mut entries = vec![
            entry(ActionId::Undo, "Undo"),
            entry(ActionId::Note(NoteAction::Copy), "Copy"),
            entry(ActionId::Note(NoteAction::Duplicate), "Duplicate"),
            entry(ActionId::Note(NoteAction::OctaveUp), "Octave up"),
            entry(ActionId::Track(Choice::Up), "Move the track up"),
            entry(ActionId::Louder, "Louder"),
            entry(ActionId::Grid(GridSize::Sixteenth), "Grid: 1/16"),
        ];
        entries[4].reason = Some("This is the first track.");
        entries
    }

    fn found(typed: &str, recent: &[ActionId]) -> Vec<String> {
        let entries = some();
        let places = find(typed, &entries, recent).into_iter();
        places.map(|place| entries[place].name.clone()).collect()
    }

    #[test]
    fn every_id_is_different_and_only_a_songs_own_tracks_have_none() {
        let ids: Vec<_> = all().iter().map(|action| action.id().unwrap()).collect();
        let different: BTreeSet<_> = ids.iter().collect();
        assert_eq!(different.len(), ids.len());
        assert_eq!(ActionId::ChooseTrack(TrackId::new(1)).id(), None);
        for id in ["song.play", "view.fit", "grid.1/16", "sound.2"] {
            assert!(ids.iter().any(|other| other == id), "{id}");
        }
    }

    /// People's own shortcuts are saved with these. Add new ones, but never change one.
    #[test]
    fn no_id_ever_changes() {
        let mut ids: Vec<_> = [
            "song.play",
            "song.play_on",
            "song.stop_all",
            "song.record",
            "song.record_for_0",
            "song.record_for_1",
            "song.record_for_2",
            "song.record_for_4",
            "song.record_for_8",
            "song.rub_out",
            "song.keep",
            "song.undo",
            "song.redo",
            "song.new",
            "song.open",
            "song.save",
            "song.save_as",
            "song.earlier_saves",
            "song.use_as_start",
            "song.start_blank",
            "song.second_copy",
            "song.import_midi",
            "song.save_clip_midi",
            "song.save_song_midi",
            "song.sounds",
            "song.metronome",
            "song.count_in_0",
            "song.count_in_1",
            "song.count_in_2",
            "song.click_only_recording",
            "song.start_on_note",
            "song.click_parts_1",
            "song.click_parts_2",
            "song.click_parts_3",
            "song.click_parts_4",
            "song.speed_100",
            "song.speed_90",
            "song.speed_75",
            "song.speed_50",
            "song.go_to",
            "song.loop",
            "song.loop_clip",
            "song.loop_later",
            "song.loop_earlier",
            "song.loop_longer",
            "song.loop_shorter",
            "song.loop_start",
            "song.loop_end",
            "clip.delete",
            "clip.split",
            "clip.lock",
            "clip.find_file",
            "song.export",
            "song.share_last",
            "song.export_again",
            "song.export_whole",
            "song.export_loop",
            "song.export_bars",
            "song.export_fade",
            "song.details",
            "song.check",
            "song.start_empty",
            "view.find",
            "help.feedback",
            "help.held_shortcuts",
            "help.tour",
            "view.notes",
            "view.sound",
            "view.mixer",
            "view.score",
            "view.words",
            "view.words_full",
            "words.mark_line",
            "words.line_bar",
            "view.mixer_window",
            "view.notes_window",
            "view.sound_window",
            "view.clear_peak",
            "view.all_effects",
            "view.expand",
            "view.keys",
            "view.chord_names",
            "view.instruments",
            "view.files",
            "view.search_panel",
            "view.fit",
            "view.zoom_in",
            "view.zoom_out",
            "view.window_zoom_in",
            "view.window_zoom_out",
            "view.window_zoom_reset",
            "theme.charcoal",
            "theme.black",
            "theme.light",
            "theme.match",
            "view.restore_shortcuts",
            "notes.choose_all",
            "notes.choose",
            "notes.choose_row",
            "notes.add_row",
            "notes.cut",
            "notes.copy",
            "notes.paste",
            "notes.duplicate",
            "notes.delete",
            "notes.switch_off",
            "notes.join",
            "notes.clear_movements",
            "notes.octave_up",
            "notes.octave_down",
            "notes.stretch_longer",
            "notes.stretch_shorter",
            "notes.edit_lane",
            "notes.to_key",
            "notes.play_chosen",
            "notes.show_other_tracks",
            "notes.switch_track",
            "notes.pitch_from_keys",
            "notes.open_up",
            "notes.mark_crowded",
            "notes.tidy",
            "notes.chords",
            "notes.chord_size",
            "notes.chord_turn",
            "notes.chord_spread",
            "notes.try_chord",
            "notes.change_chord",
            "notes.louder",
            "notes.quieter",
            "notes.click_loudness",
            "notes.quantise",
            "notes.row_earlier",
            "notes.row_later",
            "notes.row_fill_2",
            "notes.row_fill_4",
            "notes.row_fill_8",
            "notes.row_clear",
            "notes.timing_off",
            "notes.timing_50",
            "notes.timing_75",
            "notes.timing_100",
            "notes.reshape",
            "reshape.line_up",
            "reshape.lengths",
            "reshape.loosen",
            "reshape.speed",
            "reshape.backwards",
            "reshape.upside_down",
            "reshape.strum",
            "reshape.bend_time",
            "reshape.shape_loudness",
            "reshape.pattern",
            "reshape.split",
            "reshape.grace_notes",
            "reshape.fill_gaps",
            "reshape.swap_round",
            "reshape.slide",
            "reshape.wobble",
            "reshape.new_melody",
            "reshape.spread",
            "reshape.vary",
            "reshape.add_notes",
            "reshape.drum_fill",
            "notes.steps",
            "notes.all_rows",
            "notes.used_rows",
            "notes.add_row_above",
            "notes.add_row_below",
            "notes.draw",
            "notes.snap",
            "notes.show_loudness",
            "notes.show_pedal",
            "notes.show_bend",
            "notes.show_wheel",
            "notes.show_pressure",
            "notes.show_swell",
            "grid.1 bar",
            "grid.1/2",
            "grid.1/4",
            "grid.1/8",
            "grid.1/16",
            "grid.1/32",
            "grid.1/64",
            "grid.1/4 triplet",
            "grid.1/8 triplet",
            "grid.1/16 triplet",
            "grid.1/4 dotted",
            "grid.1/8 dotted",
            "grid.1/16 dotted",
            "grid.5 to a beat",
            "grid.7 to a beat",
            "grid.auto",
            "grid.auto triplets",
            "grid.finer",
            "grid.coarser",
            "song.swing_straight",
            "song.swing_16_light",
            "song.swing_16_medium",
            "song.swing_16_strong",
            "song.swing_16_triplet",
            "song.swing_8_light",
            "song.swing_8_medium",
            "song.swing_8_strong",
            "song.swing_8_triplet",
            "key.none",
            "key.root.0",
            "key.root.1",
            "key.root.2",
            "key.root.3",
            "key.root.4",
            "key.root.5",
            "key.root.6",
            "key.root.7",
            "key.root.8",
            "key.root.9",
            "key.root.10",
            "key.root.11",
            "key.scale.major",
            "key.scale.minor",
            "key.scale.harmonic minor",
            "key.scale.dorian",
            "key.scale.mixolydian",
            "key.scale.major pentatonic",
            "key.scale.minor pentatonic",
            "key.scale.blues",
            "key.find",
            "key.keep",
            "key.only",
            "key.move",
            "key.part",
            "key.play",
            "key.chords",
            "key.chords.3",
            "key.chords.4",
            "key.chords.5",
            "key.chords.spread",
            "key.chords.smooth",
            "key.chords.next",
            "clip.bars_1",
            "clip.bars_2",
            "clip.bars_3",
            "clip.bars_4",
            "clip.bars_6",
            "clip.bars_8",
            "clip.bars_12",
            "clip.bars_16",
            "clip.length",
            "clip.double",
            "track.add_synth",
            "track.add_drums",
            "track.add_sound",
            "track.add_played_sound",
            "track.replace_sound",
            "track.rename",
            "track.mute",
            "track.solo",
            "track.clear_solo",
            "track.clear_mutes",
            "track.duplicate",
            "track.duplicate_empty",
            "track.lock",
            "track.up",
            "track.down",
            "track.delete",
            "track.played_by",
            "track.fold",
            "track.normal_height",
            "track.tall",
            "track.fold_all",
            "track.normal_height_all",
            "track.tall_all",
            "effects.add_echo",
            "effects.add_filter",
            "effects.add_utility",
            "effects.add_tone",
            "effects.add_reverb",
            "effects.add_crush",
            "effects.add_drive",
            "effects.add_compressor",
            "effects.add_limiter",
            "effects.add_equaliser",
            "effects.add_soften_s",
            "effects.add_cloud",
            "effects.add_halo",
            "effects.add_smear",
            "effects.add_arpeggiator",
            "effects.paste",
            "effects.show_instrument",
            "sound.more_instruments",
            "keyboard.as_played",
            "keyboard.light",
            "keyboard.heavy",
            "keyboard.same",
            "keyboard.connect_knob",
            "keyboard.disconnect_knob",
            "dial.usual_value",
            "view.scroll_turns_dials",
            "keyboard.connect_play",
            "keyboard.connect_record",
            "keyboard.connect_loop",
            "keyboard.connected",
            "sound.add_movement",
            "sound.add_filter",
            "sound.add_spread",
            "sound.add_slide",
            "sound.add_wave",
            "effects.switch",
            "effects.hear_change",
            "effects.duplicate",
            "effects.copy",
            "effects.copy_all",
            "effects.earlier",
            "effects.later",
            "effects.remove",
        ]
        .map(String::from)
        .into();
        // The synth's sounds in the order of its list, and then the kits.
        let synth = [
            1, 2, 4, 5, 6, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 201, 202, 203, 204, 205,
            224, 7, 8, 9, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 206, 207, 208, 209, 10, 12,
            74, 75, 76, 77, 78, 79, 80, 81, 82, 83, 219, 220, 11, 84, 85, 86, 87, 88, 89, 90, 91,
            221, 14, 29, 30, 31, 32, 33, 34, 35, 36, 222, 223, 13, 37, 38, 39, 40, 41, 3, 15, 16,
            53, 54, 55, 56, 57, 58, 59, 60, 61, 62, 210, 211, 212, 213, 225, 63, 64, 65, 66, 67,
            68, 214, 215, 69, 70, 71, 72, 73, 216, 217, 218, 92, 93, 94, 95, 96, 97, 98, 99,
        ];
        ids.extend(
            synth
                .into_iter()
                .chain(101..=116)
                .map(|preset| format!("sound.{preset}")),
        );
        ids.extend(
            [
                "add.kick",
                "add.snare",
                "add.clap",
                "add.closed_hat",
                "add.open_hat",
                "add.tom",
                "add.rim",
                "add.shaker",
                "add.cowbell",
                "add.crash",
                "add.ride",
                "add.hand_drum",
                "copy",
                "paste",
                "colour",
                "mute",
                "solo",
                "to_track",
                "copy_to_track",
                "remove",
                "move_left",
                "move_right",
                "move_up",
                "move_down",
            ]
            .map(|pad| format!("pads.{pad}")),
        );
        // In the order of the list, so that no two can be swapped either.
        let now = all().into_iter().map(|action| action.id().unwrap());
        assert_eq!(now.collect::<Vec<_>>(), ids);
    }

    #[test]
    fn no_two_actions_share_keys_and_none_is_a_bare_letter() {
        let keys = all().into_iter().filter_map(ActionId::default_keys);
        let keys: Vec<_> = keys.collect();
        for (i, one) in keys.iter().enumerate() {
            assert!(!keys[..i].contains(one), "{one:?}");
            assert!(one.shown().chars().count() > 1 || one.shown() == "⌫");
            if let Keys::Command { key, shift } = *one {
                let held = Modifiers { shift, ..COMMAND };
                assert_eq!(Keys::pressed(key, held), Some(*one), "it can be pressed");
                assert_eq!(Keys::pressed(key, NONE), None);
            }
        }
    }

    #[test]
    fn a_press_means_a_shortcut_only_with_command() {
        let shortcuts = Shortcuts::default();
        let action = |key, modifiers| shortcuts.action(Keys::pressed(key, modifiers)?);
        let shift = Modifiers {
            shift: true,
            ..COMMAND
        };
        let control = Modifiers {
            control: true,
            ..COMMAND
        };
        let option = Modifiers {
            word: true,
            ..COMMAND
        };
        let z = Key::Character('z');
        assert_eq!(action(z, COMMAND), Some(ActionId::Undo));
        assert_eq!(action(z, option), Some(ActionId::Undo));
        assert_eq!(action(z, shift), Some(ActionId::Redo));
        assert_eq!(action(z, NONE), None);
        assert_eq!(action(z, control), None);
        assert_eq!(action(Key::Up, COMMAND), Some(ActionId::Louder));
        assert_eq!(action(Key::Up, shift), None);
        // Shift is how many keyboards type these.
        for key in ['=', '+'].map(Key::Character) {
            for held in [COMMAND, shift] {
                assert_eq!(action(key, held), Some(ActionId::WindowZoomIn));
            }
        }
        assert_eq!(action(Key::Space, COMMAND), None);
    }

    #[test]
    fn keys_are_shown_as_in_a_menu() {
        let shown = |action: ActionId| action.default_keys().unwrap().shown();
        assert_eq!(shown(ActionId::Redo), "⇧⌘Z");
        assert_eq!(shown(ActionId::Find), "⌘K");
        assert_eq!(shown(ActionId::Louder), "⌘↑");
        assert_eq!(shown(ActionId::ZoomIn), "⌘]");
        assert_eq!(shown(ActionId::Play), "Space");
        assert_eq!(Shortcuts::default().keys(ActionId::Snap), None);
    }

    #[test]
    fn with_nothing_typed_everything_is_found() {
        let all = [
            "Undo",
            "Copy",
            "Duplicate",
            "Octave up",
            "Louder",
            "Grid: 1/16",
            "Move the track up",
        ];
        assert_eq!(found("", &[]), all);
        assert_eq!(found("  ", &[]), all);
    }

    #[test]
    fn usual_words_find_the_instrument_and_old_words_still_work() {
        let actions = all();
        let entries: Vec<_> = actions.iter().map(|action| entry(*action, "")).collect();
        let found = |typed| {
            let places = find(typed, &entries, &[]).into_iter();
            places
                .map(|place| entries[place].action)
                .collect::<Vec<_>>()
        };
        let instrument = ActionId::ShowInstrument;
        for word in ["envelope", "ADSR", "oscillator"] {
            assert_eq!(found(word).first(), Some(&instrument), "{word}");
        }
        // These found a note tool already, which stays first. A panel has them too.
        for (word, tool, panel) in [
            ("LFO", ToolKind::Wobble, Panel::Movement),
            ("portamento", ToolKind::Slide, Panel::Slide),
        ] {
            let all = [
                ActionId::Reshape(tool),
                instrument,
                ActionId::AddPanel(panel),
            ];
            assert_eq!(found(word), all, "{word}");
        }
        for word in ["synth", "drums"] {
            assert!(found(word).contains(&instrument), "{word}");
        }
        // "Part" was in the names of these, so it still finds them.
        for (word, action) in [
            ("part", ActionId::DoublePart),
            ("part", ActionId::Key(KeyChoice::Part)),
            ("clip", ActionId::PartLengthOther),
        ] {
            let found = find(word, &entries, &[]);
            let found = found.iter().any(|place| entries[*place].action == action);
            assert!(found, "{word} {action:?}");
        }
    }

    #[test]
    fn the_newer_groups_have_their_words() {
        let words = |name: &str| {
            let preset = PRESETS.iter().find(|preset| preset.name == name);
            ActionId::Preset(preset.expect("there is one").id).search_words()
        };
        assert_eq!(words("Stone Chapel"), "organ preset");
        assert_eq!(words("Thin Air"), "strings preset");
        assert_eq!(words("Town Band"), "brass preset");
        assert_eq!(words("Winding Key"), "bells preset");
        assert_eq!(words("Slow Lift"), "effects preset");
    }

    #[test]
    fn grids_are_found_by_everyday_and_usual_names() {
        for (size, word) in [
            (GridSize::Five, "quintuplet"),
            (GridSize::Seven, "septuplet"),
            (GridSize::EighthDotted, "dot"),
        ] {
            assert!(ActionId::Grid(size).search_words().contains(word));
        }
    }

    #[test]
    fn words_match_from_their_start_in_any_order() {
        assert_eq!(found("o", &[]), ["Octave up", "Move the track up"]);
        assert_eq!(found("up oct", &[]), ["Octave up"]);
        assert_eq!(found("OCT Up", &[]), ["Octave up"]);
        assert_eq!(found("1/16", &[]), ["Grid: 1/16"]);
        assert_eq!(found("velo", &[]), ["Louder"]);
        assert_eq!(found("ouder", &[]), [""; 0]);
        assert_eq!(found("octave zebra", &[]), [""; 0]);
    }

    #[test]
    fn a_name_comes_before_other_words_and_what_can_run_before_what_cannot() {
        // "Duplicate" is also found by "copy".
        assert_eq!(found("copy", &[]), ["Copy", "Duplicate"]);
        let recent = [ActionId::Note(NoteAction::Duplicate)];
        assert_eq!(found("copy", &recent), ["Copy", "Duplicate"]);
        assert_eq!(found("up", &[]), ["Octave up", "Move the track up"]);
        let recent = [ActionId::Track(Choice::Up)];
        assert_eq!(found("up", &recent), ["Octave up", "Move the track up"]);
        // One word in the name is not enough.
        assert_eq!(found("notes d", &[]), ["Duplicate"]);
    }

    #[test]
    fn the_last_five_that_were_used_come_first() {
        let recent = [ActionId::Louder, ActionId::Note(NoteAction::Copy)];
        assert_eq!(found("", &recent)[..3], ["Louder", "Copy", "Undo"]);
        let mut many = vec![ActionId::Play; RECENT];
        many.push(ActionId::Louder);
        assert_eq!(found("", &many)[0], "Undo");
    }

    const SHIFT: Modifiers = Modifiers {
        shift: true,
        ..COMMAND
    };

    /// Everything that may be chosen on an ordinary keyboard.
    fn allowed() -> Vec<Keys> {
        let characters = "abcdefghijklmnopqrstuvwxyz0123456789-=[];',./\\`!?é";
        let keys = characters.chars().map(Key::Character);
        let keys = keys.chain(NAMED.map(|(_, key)| key));
        let keys = keys.flat_map(|key| [COMMAND, SHIFT].map(|held| Keys::chosen(key, held)));
        let mut allowed = Vec::new();
        for keys in keys.flatten() {
            // Shift changes nothing for a symbol.
            if !allowed.contains(&keys) {
                allowed.push(keys);
            }
        }
        allowed
    }

    fn keys(text: &str) -> Keys {
        Keys::read(text).unwrap_or_else(|| panic!("{text} is not allowed"))
    }

    fn changes(lines: &[(&str, Option<&str>)]) -> BTreeMap<String, Option<String>> {
        let lines = lines.iter();
        lines
            .map(|(id, keys)| (id.to_string(), keys.map(String::from)))
            .collect()
    }

    #[test]
    fn keys_are_read_as_they_were_written() {
        let allowed = allowed();
        assert!(allowed.len() > 90, "{}", allowed.len());
        for keys in allowed {
            let text = keys.write().unwrap();
            assert_eq!(Keys::read(&text), Some(keys), "{text}");
        }
        for (text, shown) in [
            ("cmd+e", "⌘E"),
            ("cmd+shift+e", "⇧⌘E"),
            ("cmd+=", "⌘="),
            ("cmd+-", "⌘-"),
            ("cmd+shift+pageup", "⇧⌘ Page Up"),
        ] {
            assert_eq!(keys(text).shown(), shown);
        }
        for text in [
            "",
            "e",
            "cmd",
            "cmd+",
            "cmd+shift+",
            "shift+cmd+e",
            "cmd+E",
            "cmd+ee",
            "cmd+shift+1",
            "cmd++",
            "cmd+ ",
            "cmd+space",
            "cmd+tab",
            "cmd+escape",
            "cmd+q",
            "cmd+h",
            "alt+cmd+e",
            "cmd+e ",
        ] {
            assert_eq!(Keys::read(text), None, "{text}");
        }
        assert_eq!(Keys::Fixed("Space").write(), None);
    }

    #[test]
    fn keys_that_cannot_be_used_say_why() {
        let e = Key::Character('e');
        let with = |word, control| Modifiers {
            word,
            control,
            ..COMMAND
        };
        assert_eq!(Keys::chosen(e, COMMAND), Ok(keys("cmd+e")));
        assert_eq!(
            Keys::chosen(Key::Character('É'), SHIFT),
            Ok(keys("cmd+shift+é"))
        );
        for (key, held, reason) in [
            (e, NONE, Some(NEEDS_COMMAND)),
            (Key::Space, NONE, Some(NEEDS_COMMAND)),
            (e, with(true, false), Some(ONLY_COMMAND)),
            (e, with(false, true), Some(ONLY_COMMAND)),
            (Key::Character('q'), COMMAND, Some(FOR_THE_MAC)),
            (Key::Character('h'), COMMAND, Some(FOR_THE_MAC)),
            (Key::Tab, COMMAND, None),
            (Key::Space, COMMAND, None),
        ] {
            assert_eq!(Keys::chosen(key, held), Err(reason), "{key:?} {held:?}");
        }
    }

    #[test]
    fn what_people_chose_wins_over_a_default() {
        let duplicate = ActionId::Note(NoteAction::Duplicate);
        // As if ⌘E became the default of Export after someone chose it.
        let shortcuts = Shortcuts::with(&changes(&[("notes.duplicate", Some("cmd+e"))]));
        assert_eq!(shortcuts.action(keys("cmd+e")), Some(duplicate));
        assert_eq!(shortcuts.keys(ActionId::Export), None);
        assert_eq!(shortcuts.action(keys("cmd+d")), None);
        // The first in the list keeps keys that two were given.
        let same = changes(&[
            ("notes.duplicate", Some("cmd+j")),
            ("song.record", Some("cmd+j")),
        ]);
        let shortcuts = Shortcuts::with(&same);
        assert_eq!(shortcuts.action(keys("cmd+j")), Some(ActionId::Record));
        assert_eq!(shortcuts.keys(duplicate), None);
    }

    #[test]
    fn lines_that_cannot_be_used_change_nothing_and_stay() {
        let odd = changes(&[
            ("future.action", Some("cmd+j")),
            ("song.play", Some("cmd+j")),
            ("song.save", Some("fn+s")),
        ]);
        let mut shortcuts = Shortcuts::with(&odd);
        assert!(shortcuts.are_default());
        let lines = shortcuts.set(ActionId::Snap, Some(keys("cmd+j")));
        let set = Change::Set(Some("cmd+j".into()));
        assert_eq!(lines, [("notes.snap".into(), set)]);
        assert_eq!(shortcuts.changes.len(), 4);
    }

    #[test]
    fn taking_keys_changes_two_lines_and_putting_them_back_removes_them() {
        let duplicate = ActionId::Note(NoteAction::Duplicate);
        let mut shortcuts = Shortcuts::default();
        let line = |id: &str, change| (id.to_owned(), change);
        assert_eq!(
            shortcuts.set(duplicate, Some(keys("cmd+e"))),
            [
                line("song.export", Change::Set(None)),
                line("notes.duplicate", Change::Set(Some("cmd+e".into()))),
            ]
        );
        assert_eq!(shortcuts.keys(ActionId::Export), None);
        assert!(!shortcuts.is_default(duplicate) && !shortcuts.are_default());
        assert_eq!(
            shortcuts.set(duplicate, Some(keys("cmd+d"))),
            [line("notes.duplicate", Change::Remove)]
        );
        // It was told that Export has none.
        assert_eq!(shortcuts.keys(ActionId::Export), None);
        assert_eq!(shortcuts.restore(), [line("song.export", Change::Remove)]);
        assert!(shortcuts.are_default());
        assert_eq!(shortcuts.restore(), []);
        // Neither has a default, so there is nothing to say about the one that loses them.
        shortcuts.set(ActionId::Snap, Some(keys("cmd+j")));
        assert_eq!(
            shortcuts.set(ActionId::Metronome, Some(keys("cmd+j")))[0],
            line("notes.snap", Change::Remove)
        );
        assert_eq!(shortcuts.set(ActionId::Play, Some(keys("cmd+j"))), []);
        assert_eq!(shortcuts.keys(ActionId::Play), Some(Keys::Fixed("Space")));
    }

    #[test]
    fn after_any_changes_no_two_share_keys_and_the_file_says_the_same() {
        let mut seed = 7_u64;
        let mut below = move |limit: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) as usize % limit
        };
        let can_change = |action: &ActionId| action.can_change_keys();
        let actions: Vec<_> = all().into_iter().filter(can_change).collect();
        // Few enough keys that they are often taken.
        let allowed = &allowed()[..40];
        // Some things that only a file edited by hand can say.
        let mut file = changes(&[
            ("notes.snap", Some("cmd+e")),
            ("song.new", Some("cmd+e")),
            ("song.open", Some("not keys")),
        ]);
        let mut shortcuts = Shortcuts::with(&file);
        for step in 0..1_000 {
            let action = actions[below(actions.len())];
            let wanted = match below(5) {
                0 => None,
                1 => action.default_keys(),
                _ => Some(allowed[below(allowed.len())]),
            };
            let lines = if below(100) == 0 {
                shortcuts.restore()
            } else {
                let lines = shortcuts.set(action, wanted);
                assert_eq!(shortcuts.keys(action), wanted, "step {step}: {action:?}");
                lines
            };
            for (id, change) in lines {
                change.make(id, &mut file);
            }
            let again = Shortcuts::with(&file);
            for (i, (action, keys)) in shortcuts.keys.iter().enumerate() {
                assert!(shortcuts.keys[..i].iter().all(|(_, other)| other != keys));
                assert_eq!(again.keys(*action), Some(*keys), "step {step}");
            }
            assert_eq!(again.keys.len(), shortcuts.keys.len());
        }
    }
}
