//! Playing with the letters and the on-screen keys, and recording what is played.

use std::{
    collections::VecDeque,
    ops::Range,
    time::{Duration, Instant},
};

use fq_engine::player::{LiveAction, LiveKey, LiveNote, Played};
use fq_model::{ClipId, Player, StepId, TrackId};
use fq_platform::{
    clock::now_nanos,
    midi::{MidiError, MidiFn, MidiInput},
};

mod opening;
mod set_take;

use opening::Opening;
use set_take::SetTake;

use super::*;
use crate::{
    click_loudness,
    keys::{Keys, Letter, Press},
    memory::{Kept, Memory},
    midi::{self, Change, MIDI_KEYS},
    piano_roll,
    recorder::{self, Recorded, RecordedMoves, RecordedNote, Recorder},
    sound::LiveNews,
    studio::rubbing::Rub,
};

/// How often to look for what was played while a key is down or recording is on.
pub const FOLLOW_PLAYING: Duration = Duration::from_millis(100);
pub(super) const FULL: &str = "The song has no room for more notes, so recording stopped.";
pub(super) const NO_ROOM_FOR_MOVES: &str =
    "The song has no room for more pedal or wheel movements.";
const FULL_CLIPS: &str = "The song has no room for more clips, so recording stopped.";

/// A key on the computer's keyboard went down or came up.
#[derive(Clone, Copy, Debug)]
pub struct KeyChange {
    /// What it plays, if it plays anything.
    pub letter: Option<Letter>,
    pub down: bool,
    pub repeat: bool,
    /// Command, Control or Option is held, so this is not for playing.
    pub modified: bool,
}

/// What is holding a note.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Letter(Letter),
    Pointer,
    /// A note that the pointer holds in the note view.
    Roll,
    /// The pointer on a pad, while rubbing out.
    Pad,
}

/// A note held for less than this is a tap, which gets the short preview instead, because it
/// would hardly be heard.
const TAP: Duration = Duration::from_millis(30);

/// Marks the keys of notes that are held in the note view. Like other previews, they are not
/// remembered or recorded, and no note device or rubbing out takes them.
const ROLL_KEYS: u64 = LiveKey::DIRECT;

struct Held {
    source: Source,
    key: LiveKey,
    pitch: u8,
}

/// A pass round the loop. Passes are counted from 0 again each time that the loop or
/// recording starts, and `run` counts those.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Pass {
    run: u64,
    pass: i64,
}

#[derive(Default)]
pub struct Live {
    /// The on-screen keys are showing.
    shown: bool,
    /// The window is not in front.
    inactive: bool,
    /// When the input now being handled happened.
    pub(super) input_time: u64,
    /// A widget used the key or text now being handled.
    used: bool,
    held: Vec<Held>,
    /// The letters that are down after changing the octave, and whether each went up. The
    /// last one lights its arrow.
    octaves: Vec<bool>,
    /// The notes that MIDI keyboards hold, as far as the engine has said, and their pitch.
    midi_held: Vec<(LiveKey, u8)>,
    /// When the hold in the note view began, if there is one.
    roll_held: Option<Instant>,
    /// What the note view asked to hear while a note was held.
    pub(super) roll_heard: Option<(u8, u8)>,
    /// What rubbing out is doing.
    pub(super) rub: Rub,
    /// The first notes of a recording that waited for them.
    opening: Option<Opening>,
    /// A recording of a set number of bars, while there is one.
    set: Option<SetTake>,
    /// The take that has ended, while its last notes are added to the song.
    ending: Option<SetTake>,
    /// For the next note.
    next_key: u64,
    /// Turns keys into notes, for letters and the pointer.
    player: Player,
    recorder: Recorder,
    /// What was played while nothing recorded it.
    memory: Memory,
    run: u64,
    /// The undo step that holds the latest pass.
    step: Option<(Pass, StepId)>,
    /// Finished notes that are not in the song yet.
    finished: VecDeque<(Pass, Recorded)>,
    /// What the pedal and the wheels did where there was no clip. A later note of the same
    /// pass can add one, or make one longer.
    waiting: Vec<(Pass, RecordedMoves)>,
    /// Recording stopped for lack of room, in this clip if it is one, and what to say.
    full: Option<(Option<ClipId>, &'static str)>,
    /// Movements were left out for lack of room since recording last started.
    lost_moves: bool,
    /// The clips that this recording has added, one for each track at most.
    added: Vec<(TrackId, ClipId)>,
    /// The clip that showed when recording started, or the one that it added and showed since.
    showing: Option<ClipId>,
}

impl Live {
    pub fn is_recording(&self) -> bool {
        self.set.is_some() || self.recorder.is_recording()
    }

    /// Whether there is anything for Keep.
    pub fn can_keep(&self) -> bool {
        !self.memory.is_empty()
    }

    /// The song starts or stops, or another track is chosen.
    pub fn interrupt_memory(&mut self) {
        self.memory.interrupt();
    }

    /// The keys that are down, one bit for each pitch.
    pub fn lit(&self) -> u128 {
        // A note held in the note view is not a key that is played.
        let held = self.held.iter();
        let held = held.filter(|held| !matches!(held.source, Source::Roll));
        let held = held.map(|held| held.pitch);
        let midi = self.midi_held.iter().map(|(_, pitch)| *pitch);
        held.chain(midi)
            .fold(0, |lit, pitch| lit | 1 << (pitch & 127))
    }

    /// Whether there may soon be news of what was played.
    pub fn is_busy(&self) -> bool {
        !self.held.is_empty()
            || self.holds_midi()
            || self.is_recording()
            || self.recorder.is_holding()
            || self.rub.is_busy()
    }

    pub fn holds_midi(&self) -> bool {
        !self.midi_held.is_empty()
    }

    /// Whether the on-screen keys can be seen by whoever is playing.
    pub fn shows_keys(&self) -> bool {
        self.shown && !self.inactive
    }

    /// Follows which notes MIDI keyboards hold.
    fn follow_midi_note(&mut self, note: LiveNote) {
        if let LiveAction::Move(_) | LiveAction::Press(_) = note.action {
            // No key goes up or down. That of a movement only says which keyboard it came from.
            return;
        }
        self.midi_held.retain(|(key, _)| *key != note.key);
        if let LiveAction::Start { pitch, .. } = note.action {
            self.midi_held.push((note.key, pitch));
        }
    }

    /// Forgets that a clip was full, once it has room or is gone.
    pub fn check_room(&mut self, song: &Song) {
        let still_full = |(clip, _): &(Option<ClipId>, _)| {
            clip.is_none_or(|id| song.clip(id).is_some() && song.room_in(id) == 0)
        };
        self.full = self.full.filter(still_full);
    }

    fn forget_messages(&mut self) {
        self.full = None;
        self.lost_moves = false;
    }

    pub fn is_set_take(&self) -> bool {
        self.set.is_some()
    }

    /// The song is about to be stopped, or moved while it plays.
    pub fn song_stops(&mut self) {
        self.memory.interrupt();
        self.recorder.song_stops(self.input_time);
    }

    pub fn message(&self) -> Option<&'static str> {
        let moves = self.lost_moves.then_some(NO_ROOM_FOR_MOVES);
        self.full.map(|(_, message)| message).or(moves)
    }

    /// What to say when nothing is wrong. `keys` are the first and last pitch shown.
    /// `counts` means that the count-in goes on.
    /// `waits` means that the song starts with the first note.
    pub fn hint(
        &self,
        rack: bool,
        drums: bool,
        keys: (u8, u8),
        counts: bool,
        waits: bool,
    ) -> Option<String> {
        if waits {
            Some("Waiting for you to play.".into())
        } else if self.rub.is_on() {
            Some("Rubbing out. Hold a key or pad to remove its notes.".into())
        } else if self.is_recording() && counts {
            Some("Recording starts after the count.".into())
        } else if self.set.is_some() {
            Some("Recording. It stops by itself, and the bars go round.".into())
        } else if self.is_recording() {
            Some("Recording. Each time round adds notes.".into())
        } else if self.shown && rack {
            Some("Play the pads with 1 2 3 4, Q W E R, A S D F and Z X C V.".into())
        } else if self.shown && drums {
            Some("Play the drums with A S D F G H.".into())
        } else if self.shown {
            let [first, last] = [keys.0, keys.1].map(piano_roll::name);
            Some(format!(
                "Playing {first} to {last}. Z and X change the octave."
            ))
        } else {
            None
        }
    }

    /// Remembers whether a widget used what a key did.
    pub fn note_use(&mut self, event: &Event, used: bool) {
        match event {
            Event::KeyDown { .. } => self.used = used,
            // This comes after the same key's `KeyDown`.
            Event::Text(_) => self.used |= used,
            _ => {}
        }
    }
}

/// Said when someone plays or records on a track of sound.
pub const NO_NOTES_HERE: &str =
    "This track plays sound files. Choose a track with an instrument to record notes.";

impl<O: Output> Studio<O> {
    /// Call this before passing on any input, with the time at which it happened.
    pub fn set_input_time(&mut self, nanos: u64) {
        self.live.input_time = nanos;
    }

    /// Takes in a key that went down or came up, after [`event`](Self::event) had the
    /// events that it makes. Returns whether to draw again.
    pub fn key_changed(&mut self, change: KeyChange) -> bool {
        let used = std::mem::take(&mut self.live.used);
        let Some(letter) = change.letter else {
            return false;
        };
        let mut redraw = false;
        if !change.down {
            if let Letter::OctaveDown | Letter::OctaveUp = letter {
                redraw = self.lift_octave(letter == Letter::OctaveUp);
            }
            // This always counts, whatever used the press.
            self.end_live(Source::Letter(letter), self.live.input_time);
        } else if self.waits_for_answer() {
            // Nothing is played into a song that may be about to close.
        } else if self.live.shown && !change.repeat && !change.modified && !used {
            match letter {
                // These come first, because a rack takes every other key.
                Letter::Softer | Letter::Harder => {
                    redraw = self.keys().change_touch(letter == Letter::Harder);
                }
                _ if self.keys().rack_pitch(letter).is_some() => {
                    if let Some(pitch) = self.keys().rack_pitch(letter).flatten() {
                        self.start_live(Source::Letter(letter), pitch, None);
                    }
                }
                Letter::Other(_) => {}
                Letter::Note(semitones) => {
                    if let Some(pitch) = self.keys().pitch(semitones) {
                        self.start_live(Source::Letter(letter), pitch, None);
                    }
                }
                Letter::OctaveDown => redraw = self.press_octave(false),
                Letter::OctaveUp => redraw = self.press_octave(true),
            }
        }
        self.refresh() || redraw
    }

    /// Moves the keys, and lights the arrow until the letter comes up. Returns whether
    /// anything changed.
    fn press_octave(&mut self, up: bool) -> bool {
        // Its last release may have been lost.
        let was_lit = self.lift_octave(up);
        let moved = self.keys().move_octave(up);
        if moved {
            self.live.octaves.push(up);
            self.keys().press_arrow(Some(up));
        }
        moved || was_lit
    }

    /// Returns whether an arrow went out or lit.
    fn lift_octave(&mut self, up: bool) -> bool {
        self.live.octaves.retain(|other| *other != up);
        let last = self.live.octaves.last().copied();
        self.keys().press_arrow(last)
    }

    /// What the MIDI thread should call. `None` after the first time.
    pub fn take_midi_receiver(&mut self) -> Option<MidiFn> {
        let plays = self.plays();
        let sender = self.sound.take_midi_sender()?;
        Some(self.from_keyboard.receiver(sender, plays))
    }

    /// MIDI input has started, or could not. Returns whether to draw again.
    pub fn midi_started(&mut self, input: Result<Box<dyn MidiInput>, MidiError>) -> bool {
        self.keyboards.started(input);
        self.follow_keyboards();
        self.refresh()
    }

    /// Takes in which MIDI keyboards came and went.
    pub(super) fn follow_keyboards(&mut self) {
        while let Some(change) = self.keyboards.next_change() {
            match change {
                Change::Connected => self.sound.stay_ready(self.history.song()),
                Change::Disconnected(id) => {
                    self.sound.end_midi(midi::keys_of(id), now_nanos());
                    self.from_keyboard.unplugged(id);
                }
            }
            self.send_routes();
            self.keep_ready();
        }
    }

    /// Ends every note that was played on a MIDI keyboard, held or not.
    pub(super) fn end_midi(&mut self) {
        self.sound.end_midi(MIDI_KEYS, now_nanos());
    }

    /// Ends every live note that is held here, for example because the window will not hear
    /// about keys that come up from now on. MIDI keyboards can always be heard, so this
    /// leaves their notes alone.
    pub fn release_keys(&mut self) -> bool {
        // This may not come from an event, so the time of the last one is no use.
        let went_out = self.end_held(now_nanos());
        self.refresh() || went_out
    }

    /// Ends every live note that is held, because of the input that is being handled.
    pub(super) fn end_held_now(&mut self) {
        self.end_held(self.live.input_time);
    }

    /// Returns whether an arrow beside the keys went out.
    fn end_held(&mut self, time_nanos: u64) -> bool {
        while let Some(held) = self.live.held.first() {
            self.end_live(held.source, time_nanos);
        }
        self.live.octaves.clear();
        self.keys().press_arrow(None)
    }

    pub(super) fn window_changed(&mut self, active: bool) {
        self.live.inactive = !active;
        if !active {
            self.release_keys();
        }
        self.keep_ready();
    }

    /// Opens the sound device before the first note, for as long as one can be played.
    fn keep_ready(&mut self) {
        let may_play = self.live.shown || self.keyboards.any_connected();
        let ready = may_play && !self.live.inactive;
        self.sound.set_ready(ready, self.history.song());
    }

    /// Starts what a pressed key plays: its note, or with playing in key a note or a chord.
    /// `loudness` is that of a click, if it has its own.
    fn start_live(&mut self, source: Source, pressed: u8, loudness: Option<u8>) {
        // Its last release may have been lost.
        self.end_live(source, self.live.input_time);
        if self.holds_sound() {
            self.note_message = Some(NO_NOTES_HERE.into());
            return;
        }
        let play = self.play();
        let velocity = loudness.unwrap_or_else(|| self.keys().velocity());
        // With Shift, the note joins or leaves an arpeggio that keeps going. While keys give
        // pitches to notes, Shift is for that.
        let pitches = self.roll().takes_pitches() && self.roll().has_chosen();
        let mark = if self.shift && !pitches {
            LiveKey::JOINS
        } else {
            0
        };
        let mut first = None;
        for &pitch in self.live.player.press(play, pressed).pitches() {
            first.get_or_insert(pitch);
            self.sound_live(source, pitch, velocity, mark);
        }
        self.played(play, pressed);
        if let Some(pitch) = first {
            self.pitch_from_key(pitch);
        }
    }

    /// Starts one live note, with these marks on its key.
    fn sound_live(&mut self, source: Source, pitch: u8, velocity: u8, mark: u64) {
        let key = LiveKey(self.live.next_key | mark);
        self.live.next_key = self.live.next_key.wrapping_add(1);
        let action = LiveAction::Start { pitch, velocity };
        let note = LiveNote {
            key,
            time_nanos: self.live.input_time,
            action,
        };
        if self.sound.play_live(note, self.history.song()) {
            self.live.held.push(Held { source, key, pitch });
            self.show_played(pitch);
        }
    }

    /// Whether something is being dragged. Playing the on-screen keys does not count.
    pub(super) fn is_dragging(&mut self) -> bool {
        // A held pad is not a drag: rubbing out goes on under it.
        let on_a_pad = self.live.held.iter().any(|held| held.source == Source::Pad);
        self.pressed && !on_a_pad && !self.keys().is_pressed()
    }

    /// Scrolls the grid if a note that was played is out of sight.
    fn show_played(&mut self, pitch: u8) {
        if !self.is_dragging() {
            self.roll().show_pitch(pitch);
        }
    }

    /// Ends every note that a key started, whatever keys play now.
    fn end_live(&mut self, source: Source, time_nanos: u64) {
        while let Some(index) = self.live.held.iter().position(|held| held.source == source) {
            let note = LiveNote {
                key: self.live.held.remove(index).key,
                time_nanos,
                action: LiveAction::End,
            };
            self.sound.play_live(note, self.history.song());
        }
    }

    /// Holds the note that the pointer holds in the note view, for as long as it does. While
    /// recording, it only gets the short preview, so that it is not taken down. Returns whether
    /// a note is held.
    pub(super) fn follow_held_note(&mut self) -> bool {
        let recording = self.live.is_recording();
        let wanted = self.roll().held_note().filter(|_| !recording);
        let held = self.live.held.iter();
        let mut held = held.filter(|held| matches!(held.source, Source::Roll));
        let now = held.next().map(|held| held.pitch);
        if now != wanted.map(|(pitch, _)| pitch) {
            match wanted {
                Some((pitch, velocity)) => {
                    // A drag to another pitch carries on one hold.
                    if now.is_none() {
                        self.live.roll_held = Some(Instant::now());
                        self.live.roll_heard = None;
                    }
                    // Its last release may have been lost.
                    self.end_live(Source::Roll, self.live.input_time);
                    self.sound_live(Source::Roll, pitch, velocity, ROLL_KEYS);
                }
                None => {
                    self.end_live(Source::Roll, self.live.input_time);
                    let since = self.live.roll_held.take();
                    let tap = since.is_some_and(|since| since.elapsed() < TAP);
                    let heard = self.live.roll_heard.take().filter(|_| tap);
                    if let Some((pitch, velocity)) = heard {
                        self.sound.preview(pitch, velocity, self.history.song());
                    }
                }
            }
        }
        wanted.is_some()
    }

    /// Holds or lets go of a pad's note, which only rubbing out does.
    pub(super) fn hold_pad(&mut self, pitch: Option<u8>) {
        match pitch {
            Some(pitch) if self.live.rub.is_on() => self.start_live(Source::Pad, pitch, None),
            Some(_) => {}
            None => self.end_live(Source::Pad, self.live.input_time),
        }
    }

    /// Plays what the pointer did to the on-screen keys.
    pub(super) fn play_presses(&mut self) {
        for press in self.keys().take_presses() {
            match press {
                Press::Down { pitch, loudness } => {
                    self.start_live(Source::Pointer, pitch, loudness);
                }
                Press::Up => self.end_live(Source::Pointer, self.live.input_time),
            }
        }
    }

    /// Switches between clicks that go by their height and clicks that are all alike.
    pub(super) fn toggle_click_loudness(&mut self) {
        let keys = self.keys();
        let on = !keys.goes_by_place();
        keys.go_by_place(on);
        click_loudness::save(self.folder.as_deref(), on);
        self.note_message = Some(
            if on {
                "A click is loud low on a key or pad, and soft high up."
            } else {
                "Every click is as loud as the letters."
            }
            .into(),
        );
    }

    pub(super) fn keys(&mut self) -> &mut Keys {
        let keys = self.tree.get_mut(self.ids.keys);
        keys.expect("this widget is the on-screen keys")
    }

    /// The piano keys are below the notes.
    pub(super) fn has_keys_below(&self) -> bool {
        self.live.shown
    }

    pub(super) fn toggle_keys(&mut self) {
        self.live.shown = !self.live.shown;
        if !self.live.shown {
            self.release_keys();
        }
        let shown = self.live.shown;
        let panel = self.tree.get_mut::<NotesPanel>(self.ids.notes);
        panel.expect("this widget is the notes panel").show_keys = shown;
        self.keep_ready();
    }

    /// Shows the on-screen keys where `A` plays the first C.
    pub(super) fn start_keys(&mut self) {
        if !self.live.shown {
            self.toggle_keys();
        }
        self.keys().go_home();
    }

    pub(super) fn toggle_recording(&mut self) {
        if self.sound.count_left().is_some() {
            // Nothing has begun yet, so this is Stop.
            return self.toggle_playing();
        }
        if self.sound.is_waiting() {
            // Nor here. Before the next check, as this one counts as recording.
            return self.toggle_playing();
        }
        if self.live.is_recording() {
            return self.stop_recording();
        }
        if self.say_if_locked(self.tracks.chosen) {
            return;
        }
        if self.holds_sound() {
            self.note_message = Some(NO_NOTES_HERE.into());
            return;
        }
        self.stop_rubbing();
        // Before anything is recorded, so that it is heard where it was asked for.
        self.take_back_output();
        // Recording goes on past the chosen notes, with everything to be heard.
        self.end_chosen();
        self.live.forget_messages();
        self.new_run();
        self.live.added.clear();
        self.live.showing = self.tracks.clip;
        let bars = self.record_bars;
        let from = if bars > 0 {
            Some(self.start_set_take(bars))
        } else {
            self.live.recorder.start(self.live.input_time);
            None
        };
        // If the view was moved, it goes back to where the notes will land.
        self.roll().follow();
        self.tracks.list.timeline().follow();
        self.sound.set_open_ended(true, self.history.song());
        if !self.sound.is_playing() {
            // Anywhere, even past the end.
            let from = from.unwrap_or_else(|| self.tracks.list.timeline().cursor());
            let heard = self.heard_from(from);
            if self.sound.clicks().start_on_note {
                self.pulse_began = Instant::now();
                self.live.opening = Some(Opening::new(heard));
                self.sound.wait_for_note(heard, self.history.song());
            } else {
                self.sound.count_in(heard, self.history.song());
            }
        }
        if !self.sound.is_playing() {
            // The app is closing, or it is already known that there is no sound.
            self.stop_recording();
        }
        self.stop_pitching_to_record();
    }

    pub(super) fn stop_recording(&mut self) {
        self.live.opening = None;
        // One of set length that is stopped here.
        self.follow_set_take();
        self.end_full_set_take();
        self.end_set_take(false);
        self.live.recorder.stop(self.live.input_time);
        // Past the end, it stops at the next bar line.
        self.sound.set_open_ended(false, self.history.song());
        // Without its recording, there is nothing to wait for.
        if self.sound.is_waiting() {
            self.sound.set_playing(None, self.history.song());
        }
    }

    /// The song reached its end, so this does what Stop does.
    pub(super) fn song_ended(&mut self) {
        self.follow_set_take();
        self.end_full_set_take();
        self.end_set_take(false);
        // The last input may have been long ago, and what was played since then counts.
        self.live.recorder.stop(now_nanos());
        self.stop_rubbing();
        self.end_midi();
    }

    /// Gives notes that finish from now on a new undo step. Those that have finished but
    /// are not in the song yet still join the old one.
    pub(super) fn new_run(&mut self) {
        self.live.run += 1;
    }

    /// Takes in what was played, and adds finished notes to the song. Returns whether
    /// the song changed.
    pub(super) fn follow_playing(&mut self) -> bool {
        let loop_range = self.song().loop_range();
        let repeat = loop_range.start..loop_range.start + loop_range.length;
        let repeat = loop_range.on.then_some(repeat);
        let nanos_per_tick = self.heard_nanos_per_tick();
        self.live.recorder.set_speed(nanos_per_tick, now_nanos());
        self.follow_set_take();
        while let Some(news) = self.sound.next_live_news() {
            let ends_run = match news {
                LiveNews::Played(track, mut played) => {
                    if let Played::Note { note, place } = &mut played
                        && let Some(opening) = &mut self.live.opening
                    {
                        *place = opening.place(*note, *place, nanos_per_tick);
                    }
                    if let Played::Note { note, .. } = played
                        && note.key.0 & ROLL_KEYS != 0
                        && !MIDI_KEYS.contains(&note.key.0)
                    {
                        continue;
                    }
                    if let Played::Note { note, .. } = played
                        && MIDI_KEYS.contains(&note.key.0)
                    {
                        self.live.follow_midi_note(note);
                        self.sound.midi_used();
                        if self.holds_sound() {
                            self.note_message = Some(NO_NOTES_HERE.into());
                        } else if let LiveAction::Start { pitch, .. } = note.action {
                            self.pitch_from_key(pitch);
                        }
                    }
                    // A track of sound has no notes to record, rub out or keep.
                    if !self.song().track(track).is_some_and(Track::is_sound) {
                        let rubs = match played {
                            Played::Note { note, place } => {
                                self.live.rub.played(track, note, place)
                            }
                            Played::Stopped { place } => {
                                self.rubbing_stopped_at(place.total);
                                false
                            }
                        };
                        if !rubs {
                            self.remember(track, played, repeat.clone());
                        }
                        if let Played::Note { note, place } = played {
                            self.play_into_set_take(track, note, place);
                        }
                        let recorder = &mut self.live.recorder;
                        recorder.played(track, played, repeat.clone(), now_nanos());
                    }
                    matches!(played, Played::Stopped { .. })
                }
                LiveNews::Restarted => {
                    self.live.recorder.finish_held();
                    self.live.recorder.release_controls();
                    self.live.memory.restarted(now_nanos(), nanos_per_tick);
                    self.live.held.clear();
                    self.live.midi_held.clear();
                    self.forget_rubbing();
                    if !self.sound.is_playing() {
                        self.end_set_take(false);
                        self.live.recorder.stop(now_nanos());
                    }
                    true
                }
            };
            self.take_finished();
            if ends_run {
                self.new_run();
            }
        }
        self.follow_set_take();
        self.end_full_set_take();
        self.live.recorder.catch_up(now_nanos());
        self.take_finished();
        let rubbed = self.rub_out();
        let changed = self.add_finished();
        // Once its notes are in, a take that has ended is done with.
        if self.live.finished.is_empty() {
            self.live.ending = None;
        }
        changed || rubbed
    }

    /// Keeps what was played for Keep, unless Record takes it.
    fn remember(&mut self, track: TrackId, played: Played, repeat: Option<Range<i64>>) {
        let starts_in_take = match played {
            Played::Note { note, place } => match self.live.set {
                Some(_) => self.live.set_takes(place),
                None => self.live.recorder.takes(note.time_nanos, place),
            },
            Played::Stopped { .. } => false,
        };
        let memory = &mut self.live.memory;
        match played {
            // The count-in ended before the song began, so no note of the song did.
            Played::Stopped { place } if place.total < 0 => memory.interrupt(),
            Played::Stopped { .. } => memory.played(track, played, repeat),
            Played::Note { note, place } => {
                let starts = matches!(note.action, LiveAction::Start { .. });
                // A start that Record takes is in the song already.
                if !starts || !starts_in_take {
                    // During the count-in, the song is still stopped.
                    let place = place.filter(|place| place.total >= 0);
                    memory.played(track, Played::Note { note, place }, repeat);
                }
            }
        }
    }

    fn take_finished(&mut self) {
        // A take of set length keeps its own notes, and its movements until it ends.
        if self.live.set.is_some() {
            return;
        }
        let run = self.live.run;
        while let Some(recorded) = self.live.recorder.next_recorded() {
            let pass = recorded.pass();
            self.live.finished.push_back((Pass { run, pass }, recorded));
        }
    }

    /// Adds finished notes and movements to the song, unless something is being dragged. Returns
    /// whether the song changed.
    fn add_finished(&mut self) -> bool {
        if self.live.finished.is_empty() || self.is_dragging() {
            return false;
        }
        let mut changed = false;
        let swing = self.song().swing();
        while let Some((pass, recorded)) = self.live.finished.pop_front() {
            self.live.waiting.retain(|(other, _)| *other == pass);
            changed |= match recorded.written(swing) {
                Recorded::Note(note) => self.add_note(pass, note),
                Recorded::Moves(moves) => self.add_moves(pass, &moves),
            };
        }
        if changed {
            // Unlike other new notes, these were just heard, so they need no preview.
            self.roll().expect(Cause::Still);
            self.show_notes();
        }
        changed
    }

    /// Returns whether the song changed.
    fn add_note(&mut self, pass: Pass, note: RecordedNote) -> bool {
        self.add_take_clip(pass, &note);
        let song = self.history.song();
        let mut added = self.live.added.iter();
        let own = added.find(|(track, _)| *track == note.track);
        let own = own.map(|(_, clip)| *clip);
        let commands = recorder::commands(song, note.track, &note, own);
        if commands.is_empty() {
            return false;
        }
        let added = commands.iter().find_map(|command| match command {
            Command::AddClip(_, id, _) => Some(*id),
            _ => None,
        });
        let makes_room = added.is_some()
            || commands
                .iter()
                .any(|command| matches!(command, Command::ChangeClip(..)));
        let into = recorder::clip_at(song, &note).map(|(id, _)| id);
        match self.apply_recorded(pass, &commands) {
            Ok(()) => {
                if let Some(clip) = added {
                    self.follow_added_clip(note.track, clip);
                }
                if makes_room {
                    for (pass, moves) in std::mem::take(&mut self.live.waiting) {
                        self.add_moves(pass, &moves);
                    }
                }
                // It may have been played during a drag, or scrolled away since.
                if note.track == self.tracks.chosen {
                    self.show_played(note.pitch);
                }
                true
            }
            Err(
                error @ (EditError::TooManyNotes
                | EditError::TooMuchToPlay
                | EditError::TooManyClips),
            ) => {
                let message = if error == EditError::TooManyClips {
                    FULL_CLIPS
                } else {
                    FULL
                };
                self.live.full = Some((into, message));
                self.live.set = None;
                self.live.recorder.clear();
                self.live.finished.clear();
                false
            }
            // The note matters more than how hard its key was pressed.
            Err(EditError::TooManyMoves | EditError::TooManyMovesToPlay)
                if !note.pressure.is_empty() =>
            {
                self.live.lost_moves = true;
                let pressure = Vec::new();
                self.add_note(pass, RecordedNote { pressure, ..note })
            }
            // A lock, which the status line says, or what cannot happen. Only the one note goes.
            Err(_) => false,
        }
    }

    /// Adds what a control did to the clips that are there, and keeps the rest until there is
    /// one. Returns whether the song changed.
    fn add_moves(&mut self, pass: Pass, moves: &RecordedMoves) -> bool {
        let song = self.history.song();
        let rest = recorder::without_clip(song, moves);
        let mut added = self.live.added.iter();
        let added = added.find(|(track, _)| *track == moves.track);
        // A locked clip is left alone, and does not stop the others from getting theirs.
        let (locked, commands): (Vec<_>, Vec<_>) =
            recorder::move_commands(song, moves, added.map(|(_, clip)| *clip))
                .into_iter()
                .partition(|command| song.lock_on(command).is_some());
        let refused = locked.first().and_then(|command| song.lock_on(command));
        let rest = rest.into_iter().map(|moves| (pass, moves));
        self.live.waiting.extend(rest);
        if let Some(refused) = refused {
            self.note_message = self.locked_message(refused);
        }
        if commands.is_empty() {
            return false;
        }
        match self.apply_recorded(pass, &commands) {
            Ok(()) => true,
            Err(error) => {
                let full = [EditError::TooManyMoves, EditError::TooManyMovesToPlay];
                self.live.lost_moves |= full.contains(&error);
                false
            }
        }
    }

    /// Makes these changes in the undo step of this pass.
    fn apply_recorded(&mut self, pass: Pass, commands: &[Command]) -> Result<(), EditError> {
        let step = self.live.step.filter(|(other, _)| *other == pass);
        let step = step.map(|(_, id)| id);
        // What a knob has turned stays one step, with these beneath it.
        let id = match self.knob_step() {
            Some(turn) => self.history.apply_beneath(turn, step, commands)?,
            None => self.history.apply_to(step, commands)?,
        };
        self.live.step = Some((pass, id));
        for command in commands {
            if let Command::AddNote(clip, ..)
            | Command::AddMovingNote(clip, ..)
            | Command::SetMoves(clip, ..)
            | Command::ChangeClip(clip, ..) = command
            {
                let song = self.history.song();
                self.tracks.list.timeline().recorded(song, *clip);
            }
        }
        Ok(())
    }

    /// Remembers a clip that recording added, and shows its notes unless someone has chosen
    /// something else meanwhile.
    fn follow_added_clip(&mut self, track: TrackId, clip: ClipId) {
        self.live.added.retain(|(other, _)| *other != track);
        self.live.added.push((track, clip));
        let chosen = self.tracks.clip;
        if track == self.tracks.chosen && (chosen.is_none() || chosen == self.live.showing) {
            self.tracks.clip = Some(clip);
            self.live.showing = Some(clip);
        }
    }

    /// Adds what has been recorded to the song, before the song is saved or replaced.
    pub(super) fn settle_playing(&mut self, text: &mut TextSystem) {
        self.finish_renaming(true);
        self.release_keys();
        if self.pressed {
            self.cancel_drag(text);
            self.history.end_step();
        }
        self.follow_playing();
        self.keep_reshape();
        self.record();
    }

    /// Stops recording and forgets everything that was played, so that none of it
    /// reaches another song.
    pub(super) fn forget_playing(&mut self) {
        self.release_keys();
        self.end_midi();
        while self.sound.next_live_news().is_some() {}
        self.live.midi_held.clear();
        self.forget_rubbing();
        self.live.set = None;
        self.live.ending = None;
        self.live.recorder.clear();
        self.live.recorder.forget_controls();
        self.live.memory.clear();
        self.live.finished.clear();
        self.live.waiting.clear();
        self.live.added.clear();
        self.live.forget_messages();
        self.new_run();
    }

    /// Adds the latest playing to the song, as if Record had been on. Returns whether to draw
    /// again.
    pub(super) fn keep(&mut self, text: &mut TextSystem) -> bool {
        // A click on the button still counts as pressed here, so this asks what drags.
        if self.roll().is_dragging() || self.tracks.list.timeline().is_dragging() {
            return false;
        }
        let from = self.heard_from(self.start_place());
        let song = self.history.song();
        let loop_range = song.loop_range();
        let repeat = loop_range.start..loop_range.start + loop_range.length;
        let repeat = loop_range.on.then_some(repeat);
        // Changed only if it all goes well.
        let mut memory = self.live.memory.clone();
        let nanos_per_tick = self.heard_nanos_per_tick();
        let song = self.history.song();
        let kept = loop {
            let now = self.live.input_time;
            let Some(kept) = memory.take(now, from, repeat.clone(), nanos_per_tick) else {
                // All of it was on tracks that are gone.
                self.live.memory = memory;
                return true;
            };
            if song.track(kept.track).is_some() {
                break kept;
            }
        };
        let added = match into_song(song, &kept) {
            Ok(added) => added,
            Err(error) => {
                // The notes stay to be kept once it is unlocked.
                if error != EditError::Locked || !self.say_if_locked(kept.track) {
                    self.note_message = Some(match error {
                        EditError::Locked => "A locked clip is in the way of these notes.".into(),
                        _ => "The song has no room for these notes.".into(),
                    });
                }
                return true;
            }
        };
        self.history.end_step();
        let made = match added.commands.is_empty() {
            true => Ok(()),
            false => self
                .history
                .apply_to(None, &added.commands)
                .map(|_| self.history.end_step()),
        };
        if made.is_err() {
            self.note_message = Some("The song has no room for these notes.".into());
            return true;
        }
        self.live.memory = memory;
        let Some((clip, pitch)) = added.last else {
            self.note_message = Some("Those notes are in the song already.".into());
            return true;
        };
        let mut message = match added.notes {
            1 => "Kept 1 note.".to_owned(),
            count => format!("Kept {count} notes."),
        };
        if self.live.can_keep() {
            message += " Press Keep again for what you played before that.";
        }
        if (kept.track, Some(clip)) != (self.tracks.chosen, self.tracks.clip) {
            self.choose_clip(kept.track, Some(clip), text);
        }
        self.roll().follow();
        self.tracks.list.timeline().follow();
        self.roll().expect(Cause::Still);
        self.show_notes();
        self.show_played(pitch);
        self.note_message = Some(message);
        true
    }
}

/// What a Keep changes.
struct Added {
    commands: Vec<Command>,
    notes: usize,
    /// The clip that the last note went into, and its pitch.
    last: Option<(ClipId, u8)>,
}

/// Works out the edits on a copy of the song, so that all of them are made or none.
fn into_song(song: &Song, kept: &Kept) -> Result<Added, EditError> {
    let mut copy = History::new(song.clone());
    let mut added = Added {
        commands: Vec::new(),
        notes: 0,
        last: None,
    };
    let swing = song.swing();
    let recorded = kept.recorded.iter().cloned();
    let recorded: Vec<_> = recorded.map(|new| new.written(swing)).collect();
    let mut own = None;
    for recorded in &recorded {
        let Recorded::Note(note) = recorded else {
            continue;
        };
        let commands = recorder::commands(copy.song(), note.track, note, own);
        if commands.is_empty() {
            continue;
        }
        own = commands
            .iter()
            .find_map(|command| match command {
                Command::AddClip(_, id, _) => Some(*id),
                _ => None,
            })
            .or(own);
        copy.apply_to(None, &commands)?;
        added.commands.extend(commands);
        added.notes += 1;
        added.last = recorder::clip_at(copy.song(), note).map(|(id, _)| (id, note.pitch));
    }
    // After the notes, which may have added the clips that these go into.
    for recorded in &recorded {
        let Recorded::Moves(moves) = recorded else {
            continue;
        };
        let commands = recorder::move_commands(copy.song(), moves, own);
        if !commands.is_empty() {
            copy.apply_to(None, &commands)?;
            added.commands.extend(commands);
        }
    }
    Ok(added)
}
