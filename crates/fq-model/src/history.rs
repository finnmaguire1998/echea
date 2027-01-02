//! Undo and redo, without limit.

use crate::{Command, EditError, Refused, Song};

/// Identifies one undo step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StepId(u64);

/// A song and every change made to it, so that changes can be taken back.
///
/// Changes are grouped into steps. Changes join the latest step until
/// [`end_step`](Self::end_step), so that one drag is undone at once.
#[derive(Debug, Default)]
pub struct History {
    song: Song,
    /// The commands that take back each step, in the order they were made.
    pub(crate) undo: Vec<Vec<Command>>,
    redo: Vec<Vec<Command>>,
    /// The next change joins the latest step.
    open: bool,
    /// The last step that [`apply_to`](Self::apply_to) made, and how many steps there
    /// were with it. It is the latest one while there are still that many.
    joinable: Option<(StepId, usize)>,
    /// The steps that [`remove_in`](Self::remove_in) made, with their places in `undo`. Any
    /// other change forgets them.
    removals: Vec<(StepId, usize)>,
    /// The step that [`apply_beneath`](Self::apply_beneath) last put changes under, and
    /// the step that holds them.
    beneath: Option<(StepId, StepId)>,
    /// For the next [`StepId`].
    next_step: u64,
    /// What was done to the song since it was last asked about.
    changes: Vec<Command>,
    /// The latest change that a lock stopped, until it is asked about.
    refused: Option<Refused>,
}

impl History {
    pub fn new(song: Song) -> Self {
        Self {
            song,
            ..Self::default()
        }
    }

    pub fn song(&self) -> &Song {
        &self.song
    }

    /// Every command that changed the song since the last call, including those
    /// that undo and redo used. Making them again gives the same song.
    pub fn take_changes(&mut self) -> Vec<Command> {
        std::mem::take(&mut self.changes)
    }

    /// What a lock stopped since the last call, if it stopped anything.
    pub fn take_refused(&mut self) -> Option<Refused> {
        self.refused.take()
    }

    /// Refuses a change to what is locked. Undo and redo do not ask.
    fn check_locks(&mut self, command: &Command) -> Result<(), EditError> {
        match self.song.lock_on(command) {
            Some(refused) => {
                self.refused = Some(refused);
                Err(EditError::Locked)
            }
            None => Ok(()),
        }
    }

    /// Makes a change, and returns the command that takes it back. Refuses one that a lock
    /// stops.
    pub fn apply(&mut self, command: Command) -> Result<Command, EditError> {
        let was_so = self.is_so(&command);
        if !was_so {
            self.check_locks(&command)?;
        }
        let inverse = self.song.apply(command.clone())?;
        if was_so {
            // It was so already, and there is nothing to take back.
            return Ok(inverse);
        }
        self.changes.push(command);
        self.redo.clear();
        self.removals.clear();
        if !self.open {
            self.open = true;
            self.undo.push(Vec::new());
        }
        if let Some(step) = self.undo.last_mut() {
            add_inverse(step, inverse.clone());
        }
        Ok(inverse)
    }

    /// Makes changes that join `step`, if it is still the latest one. Otherwise they
    /// start a new step. Ends any other open step first. Returns the step they are in.
    /// If one is refused, none are made.
    pub fn apply_to(
        &mut self,
        step: Option<StepId>,
        commands: &[Command],
    ) -> Result<StepId, EditError> {
        self.end_step();
        let mut made = Vec::with_capacity(commands.len());
        for command in commands {
            let was_so = self.is_so(command);
            let allowed = if was_so {
                Ok(())
            } else {
                self.check_locks(command)
            };
            match allowed.and_then(|()| self.song.apply(command.clone())) {
                // There is nothing to take back.
                Ok(_) if was_so => {}
                Ok(inverse) => made.push((command.clone(), inverse)),
                Err(error) => {
                    for (_, inverse) in made.into_iter().rev() {
                        let undone = self.song.apply(inverse.clone());
                        debug_assert!(undone.is_ok(), "{inverse:?} was refused: {undone:?}");
                    }
                    return Err(error);
                }
            }
        }
        let latest = self
            .joinable
            .filter(|(_, steps)| *steps == self.undo.len())
            .map(|(id, _)| id);
        let id = match step {
            Some(step) if latest == Some(step) => step,
            _ => {
                let id = StepId(self.next_step);
                self.next_step += 1;
                if !made.is_empty() {
                    self.undo.push(Vec::new());
                    self.joinable = Some((id, self.undo.len()));
                }
                id
            }
        };
        if !made.is_empty() {
            self.redo.clear();
            self.removals.clear();
        }
        for (command, inverse) in made {
            self.changes.push(command);
            if let Some(step) = self.undo.last_mut() {
                add_inverse(step, inverse);
            }
        }
        Ok(id)
    }

    /// Removes notes in `step`, if nothing but such removals has changed the song since it
    /// was made, and otherwise in a new step. Returns the step they are in. Unlike
    /// [`apply_to`](Self::apply_to), other steps made this way may lie on top of it, because
    /// removals of different notes can be taken back in any order. Only for
    /// [`Command::RemoveNote`]. If one is refused, none are made.
    pub fn remove_in(
        &mut self,
        step: Option<StepId>,
        commands: &[Command],
    ) -> Result<StepId, EditError> {
        debug_assert!(
            commands
                .iter()
                .all(|command| matches!(command, Command::RemoveNote(_)))
        );
        let mut removals = std::mem::take(&mut self.removals);
        let below = removals.iter().find(|(id, _)| Some(*id) == step).copied();
        let Some((id, place)) = below else {
            let made = self.apply_to(None, commands);
            if let Ok(id) = made {
                removals.push((id, self.undo.len().saturating_sub(1)));
            }
            self.removals = removals;
            return made;
        };
        let before = self.undo.len();
        let made = self.apply_to(None, commands);
        if made.is_ok() && self.undo.len() > before {
            // Move what was just made down into its step.
            let new = self.undo.pop().unwrap_or_default();
            if let Some(into) = self.undo.get_mut(place) {
                into.extend(new);
            }
        }
        // The latest step is whichever it was before.
        self.joinable = None;
        self.removals = removals;
        made.map(|_| id)
    }

    /// Like [`apply_to`](Self::apply_to), but leaves `over` as the latest step, if it still
    /// is, and puts these changes in a step beneath it. This is for changes that arrive
    /// while something else is being done, and must not split it, such as notes that are
    /// recorded while a knob turns. The two must not change the same things.
    pub fn apply_beneath(
        &mut self,
        over: StepId,
        step: Option<StepId>,
        commands: &[Command],
    ) -> Result<StepId, EditError> {
        self.end_step();
        if !self.is_latest(over) {
            return self.apply_to(step, commands);
        }
        let Some(top) = self.undo.pop() else {
            return self.apply_to(step, commands);
        };
        let under = self.beneath.filter(|(other, _)| *other == over);
        self.joinable = under.map(|(_, id)| (id, self.undo.len()));
        let made = self.apply_to(step, commands);
        self.undo.push(top);
        self.joinable = Some((over, self.undo.len()));
        let id = made?;
        self.beneath = Some((over, id));
        Ok(id)
    }

    /// Takes back `step`, if it is still the latest one, and makes these changes in its place.
    /// Otherwise starts a new step. With no commands, no step is left. If one is refused,
    /// everything stays as it was.
    pub fn replace_step(
        &mut self,
        step: Option<StepId>,
        commands: &[Command],
    ) -> Result<StepId, EditError> {
        self.end_step();
        let replaced = step.filter(|step| self.is_latest(*step));
        let forward = replaced.and_then(|_| self.undo.pop()).map(|old| {
            self.joinable = None;
            self.take_back(old)
        });
        let made = self.apply_to(None, commands);
        if made.is_err()
            && let (Some(forward), Some(step)) = (forward, replaced)
        {
            let old = self.take_back(forward);
            self.undo.push(old);
            self.joinable = Some((step, self.undo.len()));
        }
        made
    }

    /// Ends any open step, and returns the latest one, however it was made.
    pub fn latest_step(&mut self) -> Option<StepId> {
        self.end_step();
        if self.undo.is_empty() {
            return None;
        }
        if let Some((id, steps)) = self.joinable
            && steps == self.undo.len()
        {
            return Some(id);
        }
        let id = StepId(self.next_step);
        self.next_step += 1;
        self.joinable = Some((id, self.undo.len()));
        Some(id)
    }

    /// Whether `step` is the latest one, so that more changes can join it.
    pub fn is_latest(&self, step: StepId) -> bool {
        !self.open && self.joinable == Some((step, self.undo.len()))
    }

    /// Lets the next changes join `step` again, if it is still the latest one. This is for
    /// changes that belong together but arrive apart, with others in between, such as the
    /// turning of a knob.
    pub fn reopen(&mut self, step: StepId) {
        if self.is_latest(step) {
            self.open = true;
        }
    }

    /// Makes the next change start a new step.
    pub fn end_step(&mut self) {
        if self.ends_in_nothing() {
            self.undo.pop();
        }
        self.open = false;
    }

    /// Whether the open step has come back to where it began. For example, a note was
    /// dragged away and back again.
    fn ends_in_nothing(&self) -> bool {
        let step = self.undo.last();
        self.open && step.is_some_and(|step| step.iter().all(|command| self.is_so(command)))
    }

    /// Whether a command would change nothing.
    fn is_so(&self, command: &Command) -> bool {
        match command {
            Command::ChangeNote(id, note) => self.song.note(*id) == Some(*note),
            Command::SetNoteMoves(id, kind, points) => {
                let now = self.song.note_moves(*id);
                self.song.note(*id).is_some()
                    && now.map_or(&[][..], |moves| moves.points(*kind)) == points
            }
            Command::SwitchNote(id, on) => {
                self.song.note(*id).is_some() && self.song.is_on(*id) == *on
            }
            Command::ChangeClip(id, track, times) => {
                let clip = self.song.clip(*id);
                clip.is_some_and(|clip| clip.times() == *times)
                    && self.song.track_of(*id) == Some(*track)
            }
            Command::ChangeSoundClip(id, track, times) => {
                let clip = self.song.sound_clip(*id);
                clip.is_some_and(|clip| clip.times == *times)
                    && self.song.track_of(*id) == Some(*track)
            }
            Command::SetMoves(id, kind, range, moves) => {
                let clip = self.song.clip(*id);
                clip.is_some_and(|clip| clip.has_moves(*kind, range, moves))
            }
            Command::SetTiming(id, timing) => {
                let clip = self.song.clip(*id);
                clip.is_some_and(|clip| clip.timing() == *timing)
            }
            Command::SetKey(key) => self.song.key() == *key,
            Command::LockTrack(id, locked) => {
                let track = self.song.track(*id);
                track.is_some_and(|track| track.is_locked() == *locked)
            }
            Command::LockClip(id, locked) => {
                let clip = self.song.clip(*id);
                clip.is_some_and(|clip| clip.is_locked() == *locked)
            }
            Command::SpliceWords(splice) => {
                let end = splice.at.saturating_add(splice.remove);
                let now = self.song.words().get(splice.at..end);
                now.is_some_and(|now| now == splice.insert)
            }
            Command::Jot(change) => {
                let end = change.at.saturating_add(change.remove);
                let now = self.song.jot(change.of).get(change.at..end);
                now == Some(change.insert.as_str())
            }
            Command::SetPartKey(id, key) => {
                let clip = self.song.clip(*id);
                clip.is_some_and(|clip| clip.own_key() == *key)
            }
            Command::SetTempo(tempo) => self.song.tempo() == *tempo,
            Command::SetSwing(swing) => self.song.swing() == *swing,
            Command::SetMainVolume(volume_db) => self.song.main_volume_db() == *volume_db,
            Command::SetLoop(range) => self.song.loop_range() == *range,
            Command::SetControl(device, id, value) => {
                let sound = self.song.sound(*device);
                sound.is_some_and(|sound| sound.control(*id) == *value)
            }
            Command::SetPreset(device, preset) => {
                let sound = self.song.sound(*device);
                sound.is_some_and(|sound| sound.preset() == *preset)
            }
            Command::SetZone(device, zone) => self.song.zone(*device) == zone.as_deref(),
            Command::ChangeTrack(id, info) => {
                self.song.track(*id).is_some_and(|now| now.info() == info)
            }
            Command::MoveTrack(id, to) => {
                let last = self.song.tracks().count() - 1;
                let at = self.song.tracks().nth(*to.min(&last));
                at.is_some_and(|(at, _)| at == *id)
            }
            Command::SwitchEffect(id, on) => {
                let effect = self.song.effect(*id);
                effect.is_some_and(|effect| effect.is_on() == *on)
            }
            Command::MoveEffect(id, to) => self.song.rows().any(|(_, row)| {
                let at = row.get(*to.min(&row.len().saturating_sub(1)));
                at.is_some_and(|(at, _)| at == id)
            }),
            Command::ChangePad(id, info) => {
                self.song.pad(*id).is_some_and(|pad| pad.info() == info)
            }
            Command::SetKitDials(id, dials) => {
                self.song.track(*id).is_some_and(|now| now.kit() == *dials)
            }
            Command::AddEffect(..)
            | Command::RemoveEffect(_)
            | Command::AddNote(..)
            | Command::AddMovingNote(..)
            | Command::RemoveNote(_)
            | Command::AddClip(..)
            | Command::AddSoundClip(..)
            | Command::RemoveClip(_)
            | Command::AddTrack(..)
            | Command::RemoveTrack(_)
            // It always brings a new id, or an old one back.
            | Command::SetInstrument(..)
            | Command::AddPad(..)
            | Command::RemovePad(_) => false,
        }
    }

    /// Whether there is a step for [`undo`](Self::undo) to take back.
    pub fn can_undo(&self) -> bool {
        self.undo.len() > usize::from(self.ends_in_nothing())
    }

    /// Whether there is a step for [`redo`](Self::redo) to make again.
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Takes back the latest step. Returns whether there was one.
    pub fn undo(&mut self) -> bool {
        self.end_step();
        let Some(step) = self.undo.pop() else {
            return false;
        };
        self.joinable = None;
        self.removals.clear();
        let step = self.take_back(step);
        self.redo.push(step);
        true
    }

    /// Makes the step again that was last taken back. Returns whether there was
    /// one. A new change forgets such steps.
    pub fn redo(&mut self) -> bool {
        self.end_step();
        let Some(step) = self.redo.pop() else {
            return false;
        };
        self.joinable = None;
        self.removals.clear();
        let step = self.take_back(step);
        self.undo.push(step);
        true
    }

    /// Takes back a step, and returns the commands that take back doing so.
    fn take_back(&mut self, step: Vec<Command>) -> Vec<Command> {
        let mut inverses = Vec::with_capacity(step.len());
        for command in step.into_iter().rev() {
            let inverse = self.song.apply(command.clone());
            debug_assert!(inverse.is_ok(), "{command:?} was refused: {inverse:?}");
            if let Ok(inverse) = inverse {
                self.changes.push(command);
                inverses.push(inverse);
            }
        }
        inverses
    }
}

/// Adds a command that takes back the latest change to its step.
fn add_inverse(step: &mut Vec<Command>, inverse: Command) {
    // One drag can change several pads in turn, so an earlier change of the same one can
    // stand behind changes of others. Those between have nothing to do with it.
    let behind = step
        .iter()
        .rev()
        .take_while(|earlier| stands_alone(earlier));
    let covered = if stands_alone(&inverse) {
        behind.into_iter().any(|earlier| covers(earlier, &inverse))
    } else {
        step.last().is_some_and(|last| covers(last, &inverse))
    };
    // A pad's note must be free, so a change of it has to keep its place.
    let moves = matches!(&inverse, Command::ChangePad(id, info)
        if step.iter().rev().any(|earlier| matches!(earlier,
            Command::ChangePad(other, before) if other == id && before.note != info.note)));
    if !covered || moves {
        step.push(inverse);
    }
}

/// Whether a command changes only how one thing is set, so that it can be made before or
/// after a change of another.
fn stands_alone(command: &Command) -> bool {
    matches!(command, Command::ChangePad(..) | Command::SetControl(..))
}

/// Whether taking back a change with `earlier` makes `later`, which comes from
/// the change after it, unnecessary. This keeps long drags small.
fn covers(earlier: &Command, later: &Command) -> bool {
    match (earlier, later) {
        (Command::ChangeNote(a, _) | Command::RemoveNote(a), Command::ChangeNote(b, _)) => a == b,
        (Command::SetNoteMoves(a, x, _), Command::SetNoteMoves(b, y, _)) => (a, x) == (b, y),
        (Command::RemoveNote(a), Command::SetNoteMoves(b, ..)) => a == b,
        (Command::SwitchNote(a, _) | Command::RemoveNote(a), Command::SwitchNote(b, _)) => a == b,
        (Command::ChangeClip(a, ..) | Command::RemoveClip(a), Command::ChangeClip(b, ..)) => a == b,
        (
            Command::ChangeSoundClip(a, ..) | Command::RemoveClip(a),
            Command::ChangeSoundClip(b, ..),
        ) => a == b,
        (Command::SetMoves(a, x, whole, _), Command::SetMoves(b, y, part, _)) => {
            (a, x) == (b, y) && whole.start <= part.start && part.end <= whole.end
        }
        (Command::RemoveClip(a), Command::SetMoves(b, ..))
        | (Command::SetTiming(a, _) | Command::RemoveClip(a), Command::SetTiming(b, _)) => a == b,
        (Command::ChangeTrack(a, _) | Command::RemoveTrack(a), Command::ChangeTrack(b, _))
        | (Command::MoveTrack(a, _) | Command::RemoveTrack(a), Command::MoveTrack(b, _)) => a == b,
        (Command::SetControl(a, x, _), Command::SetControl(b, y, _)) => (a, x) == (b, y),
        (Command::SetPreset(a, _), Command::SetPreset(b, _))
        | (Command::SetZone(a, _), Command::SetZone(b, _))
        | (Command::SwitchEffect(a, _) | Command::RemoveEffect(a), Command::SwitchEffect(b, _))
        | (Command::MoveEffect(a, _) | Command::RemoveEffect(a), Command::MoveEffect(b, _)) => {
            a == b
        }
        (Command::ChangePad(a, _) | Command::RemovePad(a), Command::ChangePad(b, _)) => a == b,
        (Command::SetKitDials(a, _) | Command::RemoveTrack(a), Command::SetKitDials(b, _)) => {
            a == b
        }
        (Command::SetTempo(_), Command::SetTempo(_))
        | (Command::SetSwing(_), Command::SetSwing(_))
        | (Command::SetMainVolume(_), Command::SetMainVolume(_))
        | (Command::SetLoop(_), Command::SetLoop(_)) => true,
        // The same line, typed in again.
        (Command::SpliceWords(a), Command::SpliceWords(b)) => {
            let one =
                |splice: &crate::words::Splice| (splice.remove, splice.insert.len()) == (1, 1);
            one(a) && one(b) && a.at == b.at
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use fq_time::{TICKS_PER_SIXTEENTH as STEP, Tempo, grid::GridSize};

    use super::*;
    use crate::tests::{random_command, random_numbers};
    use crate::{
        Chain, Clip, ClipId, ClipTimes, ControlId, DeviceId, Effect, LoopRange, MoveKind, Note,
        NoteId, PresetId, Timing, Track, TrackId, TrackInfo, Zone,
    };

    /// The clip in the first track.
    fn first_clip() -> ClipId {
        ClipId::new(0)
    }

    fn note(pitch: u8, start: i64, length: i64) -> Note {
        Note {
            pitch,
            start: start * STEP,
            length: length * STEP,
            velocity: 100,
        }
    }

    fn add(history: &mut History, note: Note) -> NoteId {
        let id = history.song().new_note_id();
        history
            .apply(Command::AddNote(first_clip(), id, note))
            .unwrap();
        id
    }

    fn tempo(bpm: f64) -> Command {
        Command::SetTempo(Tempo::new(bpm).unwrap())
    }

    /// Notes are rubbed out key by key, and two keys can be down at once.
    #[test]
    fn notes_can_be_removed_into_a_step_below_others_of_the_same_kind() {
        let mut history = History::default();
        let notes: Vec<_> = (0..4)
            .map(|i| add(&mut history, note(60 + i, 0, 1)))
            .collect();
        history.end_step();
        let full = history.song().clone();
        let remove = |history: &mut History, step, place: usize| {
            let command = [Command::RemoveNote(notes[place])];
            history.remove_in(step, &command).unwrap()
        };
        let snare = remove(&mut history, None, 0);
        let hat = remove(&mut history, None, 1);
        assert_ne!(snare, hat);
        assert_eq!(remove(&mut history, Some(snare), 2), snare);
        assert_eq!(remove(&mut history, Some(hat), 3), hat);
        assert_eq!(history.song().notes().count(), 0);
        assert!(history.undo());
        let left: Vec<_> = history.song().notes().map(|(id, _)| id).collect();
        assert_eq!(left, [notes[1], notes[3]], "the later key comes back first");
        assert!(history.undo());
        assert_eq!(history.song(), &full);
    }

    #[test]
    fn after_another_change_a_removal_starts_a_new_step() {
        let mut history = History::default();
        let notes: Vec<_> = (0..3)
            .map(|i| add(&mut history, note(60 + i, 0, 1)))
            .collect();
        history.end_step();
        let remove = |history: &mut History, step, place: usize| {
            let command = [Command::RemoveNote(notes[place])];
            history.remove_in(step, &command).unwrap()
        };
        let first = remove(&mut history, None, 0);
        history.apply(tempo(100.0)).unwrap();
        history.end_step();
        let second = remove(&mut history, Some(first), 1);
        assert_ne!(first, second);
        // Nor does it join across an undo.
        history.undo();
        assert_ne!(remove(&mut history, Some(second), 2), second);
    }

    #[test]
    fn the_latest_step_can_be_replaced_however_it_was_made() {
        let mut history = History::default();
        assert_eq!(history.latest_step(), None);
        history.apply(tempo(100.0)).unwrap();
        let step = history.latest_step().unwrap();
        assert!(history.is_latest(step));
        assert_eq!(history.latest_step(), Some(step));
        history.replace_step(Some(step), &[]).unwrap();
        assert_eq!(history.song(), &Song::default());
        assert!(!history.can_undo());
    }

    #[test]
    fn it_says_whether_there_is_something_to_undo_or_redo() {
        let mut history = History::default();
        let can = |history: &History| (history.can_undo(), history.can_redo());
        assert_eq!(can(&history), (false, false));
        add(&mut history, note(60, 0, 1));
        assert_eq!(can(&history), (true, false));
        history.undo();
        assert_eq!(can(&history), (false, true));
        history.redo();
        assert_eq!(can(&history), (true, false));
        // A step that has come back to where it began is not one.
        let mut history = History::default();
        history
            .apply(Command::SetTempo(Tempo::new(90.0).unwrap()))
            .unwrap();
        let first = Tempo::new(120.0).unwrap();
        history.apply(Command::SetTempo(first)).unwrap();
        assert_eq!(history.song().tempo(), Song::default().tempo());
        assert!(!history.can_undo());
        assert!(!history.undo());
    }

    #[test]
    fn each_step_is_undone_and_redone_at_once() {
        let mut history = History::default();
        let empty = history.song().clone();
        assert!(!history.undo());
        assert!(!history.redo());
        let id = add(&mut history, note(60, 0, 1));
        // A drag makes many small changes.
        for length in 2..9 {
            let longer = Command::ChangeNote(id, note(60, 0, length));
            history.apply(longer).unwrap();
        }
        let first = history.song().clone();
        history.end_step();
        history.end_step();
        history.apply(tempo(90.0)).unwrap();
        history.apply(tempo(80.0)).unwrap();
        let second = history.song().clone();

        assert!(history.undo());
        assert_eq!(history.song(), &first);
        assert!(history.undo());
        assert_eq!(history.song(), &empty);
        assert!(!history.undo());
        assert!(history.redo());
        assert_eq!(history.song(), &first);
        assert!(history.redo());
        assert_eq!(history.song(), &second);
        assert!(!history.redo());
    }

    #[test]
    fn a_new_change_forgets_what_was_undone() {
        let mut history = History::default();
        add(&mut history, note(60, 0, 1));
        assert!(history.undo());
        let id = add(&mut history, note(62, 0, 1));
        assert!(!history.redo());
        // It is a step of its own, and refused changes forget nothing.
        assert!(history.undo());
        assert!(history.apply(Command::RemoveNote(id)).is_err());
        assert!(history.redo());
        assert_eq!(history.song().note(id), Some(note(62, 0, 1)));
    }

    #[test]
    fn changes_made_beneath_a_step_do_not_split_it() {
        // The tempo stands for a knob, and new notes for recorded ones.
        let add = |history: &History, pitch| {
            let id = history.song().new_note_id();
            [Command::AddNote(first_clip(), id, note(pitch, 0, 1))]
        };
        let mut history = History::default();
        let before = history.song().notes().count();
        history.apply(tempo(100.0)).unwrap();
        let turn = history.latest_step().unwrap();
        let commands = add(&history, 60);
        let first = history.apply_beneath(turn, None, &commands).unwrap();
        assert!(history.is_latest(turn));
        history.reopen(turn);
        history.apply(tempo(90.0)).unwrap();
        history.end_step();
        let commands = add(&history, 62);
        let second = history.apply_beneath(turn, Some(first), &commands);
        assert_eq!(second, Ok(first), "they join one another");
        assert!(history.undo());
        assert_eq!(history.song().tempo(), Song::default().tempo());
        assert_eq!(history.song().notes().count(), before + 2);
        assert!(history.undo());
        assert_eq!(history.song(), &Song::default());
        assert!(!history.undo());
        assert!(history.redo() && history.redo());
        assert_eq!(history.song().notes().count(), before + 2);
        assert_eq!(history.song().tempo(), Tempo::new(90.0).unwrap());
    }

    #[test]
    fn a_step_can_be_reopened_while_it_is_the_latest() {
        let mut history = History::default();
        history.apply(tempo(100.0)).unwrap();
        let step = history.latest_step().unwrap();
        history.reopen(step);
        history.apply(tempo(90.0)).unwrap();
        history.end_step();
        assert!(history.is_latest(step), "it is still the same one");
        assert!(history.undo());
        assert_eq!(history.song(), &Song::default());
        assert!(!history.undo());
        // Once another step follows it, it stays shut.
        history.apply(tempo(100.0)).unwrap();
        let step = history.latest_step().unwrap();
        history.apply(tempo(90.0)).unwrap();
        history.end_step();
        history.reopen(step);
        history.apply(tempo(80.0)).unwrap();
        assert!(history.undo());
        assert_eq!(history.song().tempo(), Tempo::new(90.0).unwrap());
        // One that comes back to where it began is not kept.
        let mut history = History::default();
        history.apply(tempo(100.0)).unwrap();
        let step = history.latest_step().unwrap();
        history.reopen(step);
        history.apply(tempo(120.0)).unwrap();
        history.end_step();
        assert!(!history.is_latest(step));
        assert!(!history.can_undo());
    }

    #[test]
    fn a_step_that_changes_nothing_is_not_kept() {
        let mut history = History::default();
        let id = add(&mut history, note(60, 0, 1));
        history.end_step();
        // Dragged away and back again.
        for start in [1, 2, 1, 0] {
            let moved = Command::ChangeNote(id, note(60, start, 1));
            history.apply(moved).unwrap();
        }
        history.end_step();
        for bpm in [90.0, 120.0] {
            history.apply(tempo(bpm)).unwrap();
        }
        history.end_step();
        history.apply(tempo(120.0)).unwrap();
        assert!(history.undo());
        assert_eq!(history.song().note(id), None);
        // Asking for what is already so does not forget what was undone.
        history.apply(tempo(120.0)).unwrap();
        assert!(history.redo());
    }

    #[test]
    fn a_long_drag_takes_little_room() {
        let mut history = History::default();
        let id = add(&mut history, note(60, 0, 1));
        history.end_step();
        for i in 0..1000 {
            let moved = Command::ChangeNote(id, note(60, 1 + i % 20, 1));
            history.apply(moved).unwrap();
        }
        history.end_step();
        assert_eq!(history.undo.iter().map(Vec::len).sum::<usize>(), 2);
    }

    #[test]
    fn dragging_an_edge_of_a_sound_is_one_step() {
        let mut history = History::default();
        let device = DeviceId::new(0);
        let zone = Zone::whole(crate::zone::tests::sound(1, 5_000));
        let set = |zone: Zone| Command::SetZone(device, Some(Box::new(zone)));
        history.apply(set(zone.clone())).unwrap();
        history.end_step();
        let before = history.song().clone();
        let edge = |start| Zone {
            start,
            ..zone.clone()
        };
        for start in 1..1_000 {
            history.apply(set(edge(start))).unwrap();
        }
        history.end_step();
        assert_eq!(history.undo.iter().map(Vec::len).sum::<usize>(), 2);
        assert!(history.undo());
        assert_eq!(history.song(), &before);
        assert!(history.redo());
        assert_eq!(history.song().zone(device), Some(&edge(999)));
        history.undo();
        // Dragged away and back again.
        for start in [10, 20, 0] {
            history.apply(set(edge(start))).unwrap();
        }
        history.end_step();
        assert!(history.undo());
        assert_eq!(history.song(), &Song::default());
    }

    #[test]
    fn each_clip_keeps_its_own_timing_in_a_step() {
        let mut history = History::default();
        let new = history.song().new_clip_id();
        let clip = Box::new(Clip::new(ClipTimes::new(100 * STEP, STEP)));
        let add = Command::AddClip(TrackId::new(0), new, clip);
        history.apply(add).unwrap();
        history.end_step();
        let before = history.song().clone();
        let set = |id, strength| {
            let grid = GridSize::Sixteenth;
            Command::SetTiming(id, Some(Timing { grid, strength }))
        };
        for strength in 1..=100 {
            history.apply(set(new, strength)).unwrap();
        }
        history.apply(set(first_clip(), 50)).unwrap();
        history.end_step();
        assert_eq!(history.undo.last().map(Vec::len), Some(2));
        // What is so already is not a step.
        history.apply(set(new, 100)).unwrap();
        history.end_step();
        assert!(history.undo());
        assert_eq!(history.song(), &before);
        assert!(history.redo());
        let timing = |id| history.song().clip(id).unwrap().timing().unwrap().strength;
        assert_eq!((timing(new), timing(first_clip())), (100, 50));
    }

    #[test]
    fn changes_can_join_the_latest_step() {
        let mut history = History::default();
        let empty = history.song().clone();
        let join = |history: &mut History, step, note| {
            let command = Command::AddNote(first_clip(), history.song().new_note_id(), note);
            history.apply_to(step, &[command]).unwrap()
        };
        // They join even after the step was ended.
        let first = join(&mut history, None, note(60, 0, 1));
        history.end_step();
        assert_eq!(join(&mut history, Some(first), note(60, 1, 1)), first);
        let before = history.song().clone();
        // An ordinary change starts a new step, which nothing else joins.
        history.apply(tempo(90.0)).unwrap();
        let edited = history.song().clone();
        let third = join(&mut history, Some(first), note(60, 2, 1));
        assert_ne!(third, first);
        assert_eq!(history.song().notes().count(), 3);
        for expected in [&edited, &before, &empty] {
            assert!(history.undo());
            assert_eq!(history.song(), expected);
        }
        assert!(!history.undo());

        // Without a step to join, each call is one of its own.
        let first = join(&mut history, None, note(60, 0, 1));
        assert_ne!(join(&mut history, None, note(60, 1, 1)), first);
        assert!(!history.redo());
        assert!(history.undo());
        assert!(history.undo());
        assert_eq!(history.song(), &empty);
    }

    #[test]
    fn nothing_joins_a_step_that_was_undone() {
        let add = |history: &History, start| {
            [Command::AddNote(
                first_clip(),
                history.song().new_note_id(),
                note(60, start, 1),
            )]
        };
        let mut history = History::default();
        let commands = add(&history, 0);
        let step = history.apply_to(None, &commands).unwrap();
        assert!(history.undo());
        assert!(history.redo());
        let commands = add(&history, 1);
        let second = history.apply_to(Some(step), &commands).unwrap();
        assert_ne!(second, step);
        // Nor the step below one that was undone.
        assert!(history.undo());
        let commands = add(&history, 2);
        let third = history.apply_to(Some(step), &commands).unwrap();
        assert!(third != step && third != second);
        assert_eq!(history.undo.len(), 2);
    }

    #[test]
    fn joining_a_step_ends_a_drag_first() {
        let mut history = History::default();
        let id = add(&mut history, note(60, 0, 1));
        // The drag goes on, so its step is open.
        let command = Command::AddNote(first_clip(), history.song().new_note_id(), note(62, 0, 1));
        let step = history.apply_to(None, &[command]).unwrap();
        history
            .apply(Command::ChangeNote(id, note(60, 4, 1)))
            .unwrap();
        assert_eq!(history.undo.len(), 3);
        // A drag that comes to nothing leaves the step as the latest.
        history.end_step();
        assert!(history.undo());
        let command = Command::AddNote(first_clip(), history.song().new_note_id(), note(64, 0, 1));
        let step = history.apply_to(Some(step), &[command]).unwrap();
        for bpm in [90.0, 120.0] {
            history.apply(tempo(bpm)).unwrap();
        }
        let command = Command::AddNote(first_clip(), history.song().new_note_id(), note(65, 0, 1));
        assert_eq!(history.apply_to(Some(step), &[command]), Ok(step));
    }

    #[test]
    fn if_one_command_is_refused_none_are_made() {
        let mut history = History::default();
        let id = add(&mut history, note(60, 0, 4));
        history.end_step();
        history.apply(tempo(90.0)).unwrap();
        assert!(history.undo());
        history.take_changes();
        let before = history.song().clone();
        let new = history.song().new_note_id();
        let commands = [
            Command::ChangeNote(id, note(60, 0, 2)),
            Command::AddNote(first_clip(), new, note(60, 2, 1)),
            Command::AddNote(first_clip(), NoteId::new(new.number() + 1), note(60, 0, 1)),
            Command::SetTempo(Tempo::new(70.0).unwrap()),
        ];
        let refused = history.apply_to(None, &commands);
        assert_eq!(refused, Err(EditError::Overlap));
        assert_eq!(history.song(), &before);
        // Nothing is left behind to undo, save or forget.
        assert_eq!(history.take_changes(), []);
        assert_eq!(history.undo.len(), 1);
        assert!(history.redo());
        history.take_changes();

        // Those that are made are all saved.
        let step = history.apply_to(None, &commands[..2]).unwrap();
        assert_eq!(history.take_changes(), &commands[..2]);
        // Doing nothing keeps the step.
        assert_eq!(history.apply_to(Some(step), &[]), Ok(step));
        assert_eq!(history.take_changes(), []);
        assert!(history.undo());
        assert_eq!(history.song().note(id), Some(note(60, 0, 4)));
    }

    #[test]
    fn dragging_a_movement_is_one_small_step() {
        let mut history = History::default();
        let set = |range: std::ops::Range<i64>, moves: &[(i64, i16)]| {
            Command::SetMoves(first_clip(), MoveKind::Bend, range, moves.to_vec())
        };
        history.apply(set(0..100, &[(10, 5), (40, 9)])).unwrap();
        history.end_step();
        let before = history.song().clone();
        for i in 0..1_000 {
            history
                .apply(set(20..50, &[(20 + i % 7, 1 + i as i16)]))
                .unwrap();
            history.apply(set(30..50, &[(30, 3)])).unwrap();
        }
        assert_eq!(history.undo.last().unwrap().len(), 1);
        // One that reaches further is not covered.
        history.apply(set(5..50, &[])).unwrap();
        assert_eq!(history.undo.last().unwrap().len(), 2);
        let after = history.song().clone();
        history.undo();
        assert_eq!(*history.song(), before);
        history.redo();
        assert_eq!(*history.song(), after);
        history.undo();
        // Nor is there anything to undo if nothing changes.
        let steps = history.undo.len();
        history.apply(set(0..30, &[(10, 5), (12, 5)])).unwrap();
        assert_eq!(history.undo.len(), steps);
    }

    #[test]
    fn dragging_a_volume_is_one_small_step() {
        let mut history = History::default();
        let volume = |volume_db| {
            let info = TrackInfo {
                volume_db,
                ..TrackInfo::first()
            };
            Command::ChangeTrack(TrackId::new(0), info)
        };
        for i in 1..1000 {
            history.apply(volume(-(i % 50) as f32)).unwrap();
        }
        history.end_step();
        assert_eq!(history.undo.iter().map(Vec::len).sum::<usize>(), 1);
        assert!(history.undo());
        assert_eq!(history.song(), &Song::default());

        // Dragged away and back again.
        for volume_db in [-1.0, -2.0, 0.0] {
            history.apply(volume(volume_db)).unwrap();
        }
        assert!(!history.undo(), "nothing has changed");
    }

    #[test]
    fn dragging_the_main_volume_is_one_small_step() {
        let mut history = History::default();
        for i in 1..1000 {
            let volume = Command::SetMainVolume(-(i % 50) as f32);
            history.apply(volume).unwrap();
        }
        history.end_step();
        assert_eq!(history.undo.iter().map(Vec::len).sum::<usize>(), 1);
        // Setting what it already is adds no step.
        history.take_changes();
        let same = Command::SetMainVolume(history.song().main_volume_db());
        history.apply(same).unwrap();
        history.end_step();
        assert_eq!(history.take_changes(), []);
        assert!(history.undo());
        assert_eq!(history.song(), &Song::default());
        assert!(history.redo());
        assert_eq!(history.song().main_volume_db(), -49.0);
    }

    #[test]
    fn turning_a_dial_is_one_small_step() {
        let mut history = History::default();
        let turn = |history: &mut History, value| {
            let command = Command::SetControl(DeviceId::new(0), ControlId(30), value);
            history.apply(command).unwrap();
        };
        for i in 1..1000 {
            turn(&mut history, Some(i as f32));
        }
        history.end_step();
        assert_eq!(history.undo.iter().map(Vec::len).sum::<usize>(), 1);
        assert!(history.undo());
        assert_eq!(history.song(), &Song::default());
        assert!(history.redo());
        assert!(history.undo());

        // Turned away and back again.
        for value in [Some(1.0), Some(2.0), None] {
            turn(&mut history, value);
        }
        assert!(!history.undo(), "nothing has changed");
    }

    #[test]
    fn dragging_a_clip_or_the_loop_is_one_small_step() {
        let mut history = History::default();
        let before = history.song().clone();
        let track = TrackId::new(0);
        let drag = |start: i64| {
            Command::ChangeClip(first_clip(), track, ClipTimes::new(start * STEP, 4 * STEP))
        };
        let range = |start: i64| {
            Command::SetLoop(LoopRange {
                start: start * STEP,
                length: STEP,
                on: true,
            })
        };
        for command in [&drag as &dyn Fn(i64) -> Command, &range] {
            for start in 0..1000 {
                history.apply(command(start)).unwrap();
            }
            history.end_step();
            assert_eq!(history.undo.last().unwrap().len(), 1);
            history.take_changes();
            history.apply(command(999)).unwrap();
            assert_eq!(history.take_changes(), [], "it was there already");
            // Dragged away and back again.
            history.apply(command(5)).unwrap();
            history.apply(command(999)).unwrap();
            assert!(history.undo());
            assert_eq!(history.song(), &before);
        }

        // A new clip that is then dragged is one thing to take back.
        let id = history.song().new_clip_id();
        let clip = Box::new(Clip::new(ClipTimes::new(100 * STEP, STEP)));
        history.apply(Command::AddClip(track, id, clip)).unwrap();
        for start in 101..200 {
            let times = ClipTimes::new(start * STEP, STEP);
            history
                .apply(Command::ChangeClip(id, track, times))
                .unwrap();
        }
        history.end_step();
        assert_eq!(history.undo.last().unwrap().len(), 1);
        assert!(history.undo());
        assert_eq!(history.song(), &before);
    }

    #[test]
    fn choosing_a_preset_is_one_step() {
        let mut history = History::default();
        let synth = DeviceId::new(0);
        let old = Command::SetControl(synth, ControlId(1), Some(5.0));
        history.apply(old).unwrap();
        history.end_step();
        let before = history.song().clone();
        let preset = [
            Command::SetControl(synth, ControlId(1), None),
            Command::SetControl(synth, ControlId(2), Some(1.0)),
            Command::SetControl(synth, ControlId(3), Some(2.0)),
            Command::SetPreset(synth, Some(PresetId(2))),
        ];
        for command in &preset {
            history.apply(command.clone()).unwrap();
        }
        history.end_step();
        let after = history.song().clone();
        assert_eq!(after.sound(synth).unwrap().controls().count(), 2);
        // Choosing it again changes nothing.
        for command in preset {
            history.apply(command).unwrap();
        }
        history.end_step();
        assert!(history.undo());
        assert_eq!(history.song(), &before);
        assert!(history.redo());
        assert_eq!(history.song(), &after);
    }

    #[test]
    fn moving_a_track_to_its_own_place_changes_nothing() {
        let mut history = History::default();
        let (id, clip) = (history.song().new_track_id(), history.song().new_clip_id());
        let synth = history.song().new_device_id();
        let track = Track::new(history.song().new_track_info(), synth)
            .with_clip(clip, Clip::new(ClipTimes::new(0, 4 * STEP)));
        history
            .apply(Command::AddTrack(id, 1, Box::new(track)))
            .unwrap();
        assert!(history.undo());
        assert!(history.redo());
        assert!(history.undo());
        // The only track is already last, so this keeps what was undone.
        history
            .apply(Command::MoveTrack(TrackId::new(0), 9))
            .unwrap();
        assert!(history.redo());
        history.end_step();
        history.take_changes();
        history.apply(Command::MoveTrack(id, 5)).unwrap();
        assert_eq!(history.take_changes(), []);
        history.apply(Command::MoveTrack(id, 0)).unwrap();
        history.apply(Command::MoveTrack(id, 1)).unwrap();
        history.end_step();
        assert!(history.undo(), "this removes the track");
        assert_eq!(history.song(), &Song::default());
    }

    #[test]
    fn dragging_or_switching_an_effect_is_one_small_step() {
        let mut history = History::default();
        let track = TrackId::new(0);
        let mut ids = Vec::new();
        for _ in 0..3 {
            let id = history.song().new_device_id();
            let effect = Box::new(Effect::new("freequency.echo"));
            let add = Command::AddEffect(Chain::Track(track), id, 9, effect);
            history.apply(add).unwrap();
            history.end_step();
            ids.push(id);
        }
        let before = history.song().clone();
        history.take_changes();
        for command in [
            Command::MoveEffect(ids[2], 9),
            Command::MoveEffect(ids[0], 0),
            Command::SwitchEffect(ids[1], true),
        ] {
            history.apply(command).unwrap();
        }
        assert_eq!(history.take_changes(), [], "it was so already");
        for i in 1..100 {
            history.apply(Command::MoveEffect(ids[0], i % 3)).unwrap();
        }
        history.apply(Command::MoveEffect(ids[0], 2)).unwrap();
        history.end_step();
        assert_eq!(history.undo.last().unwrap().len(), 1);
        for on in [false, true, false] {
            history.apply(Command::SwitchEffect(ids[1], on)).unwrap();
        }
        history.end_step();
        assert_eq!(history.undo.last().unwrap().len(), 1);
        // Moved and switched there and back again.
        history.apply(Command::MoveEffect(ids[0], 0)).unwrap();
        history.apply(Command::MoveEffect(ids[0], 2)).unwrap();
        history.end_step();
        assert!(history.undo() && history.undo());
        assert_eq!(history.song(), &before);
    }

    #[test]
    fn random_edits_are_all_undone_and_redone() {
        let mut below = random_numbers(0x9E37_79B9_7F4A_7C15);
        for _ in 0..50 {
            let mut history = History::default();
            add(&mut history, note(60, 0, 4));
            let original = history.song().clone();
            history = History::new(original.clone());
            let mut accepted = 0;
            let mut step = None;
            let mut copy = original.clone();
            for _ in 0..300 {
                let command = random_command(history.song(), &mut below);
                let done = if below(4) == 0 {
                    let result = history.apply_to(step, &[command]);
                    step = result.ok().or(step);
                    result.is_ok()
                } else {
                    history.apply(command).is_ok()
                };
                accepted += usize::from(done);
                match below(10) {
                    0..4 => history.end_step(),
                    4 => drop(history.undo()),
                    5 => drop(history.redo()),
                    _ => {}
                }
            }
            assert!(accepted > 50, "too few edits to mean much");
            // A journal of the changes leads to the same song.
            for command in history.take_changes() {
                copy.apply(command).unwrap();
            }
            assert_eq!(&copy, history.song());
            assert_eq!(history.take_changes(), []);
            while history.redo() {}
            let last = history.song().clone();
            let mut steps = 0;
            while history.undo() {
                steps += 1;
            }
            assert!(steps > 5, "{steps}");
            assert_eq!(history.song(), &original);
            while history.redo() {
                steps -= 1;
            }
            assert_eq!(steps, 0);
            assert_eq!(history.song(), &last);
        }
    }

    #[test]
    fn replacing_a_step_takes_it_back_first() {
        let mut history = History::new(Song::default());
        let a = add(&mut history, note(60, 0, 1));
        history.end_step();
        let before = history.song().clone();
        let to = |start| [Command::ChangeNote(a, note(60, start, 1))];
        let mut step = history.replace_step(None, &to(1)).unwrap();
        for turn in 2..1_000 {
            step = history.replace_step(Some(step), &to(turn % 7 + 1)).unwrap();
            assert!(history.is_latest(step));
        }
        assert_eq!(history.undo.len(), 2);
        assert_eq!(history.undo.last().map(Vec::len), Some(1));
        assert!(history.undo());
        assert!(*history.song() == before);

        // With no commands, no step is left.
        let step = history.replace_step(None, &to(3)).unwrap();
        let empty = history.replace_step(Some(step), &[]).unwrap();
        assert!(*history.song() == before);
        assert_eq!(history.undo.len(), 1);
        assert!(!history.is_latest(step) && !history.is_latest(empty));
    }

    #[test]
    fn replacing_a_step_that_is_not_the_latest_starts_another() {
        let mut history = History::new(Song::default());
        let a = add(&mut history, note(60, 0, 1));
        history.end_step();
        let change = |start| [Command::ChangeNote(a, note(60, start, 1))];
        let step = history.replace_step(None, &change(2)).unwrap();
        history
            .apply(Command::SetTempo(Tempo::new(90.0).unwrap()))
            .unwrap();
        history.end_step();
        history.replace_step(Some(step), &change(4)).unwrap();
        assert_eq!(history.undo.len(), 4);
        assert!(history.undo());
        assert_eq!(history.song().note(a), Some(note(60, 2, 1)));
    }

    #[test]
    fn a_refused_replacement_changes_nothing() {
        let mut history = History::new(Song::default());
        let a = add(&mut history, note(60, 0, 1));
        history.end_step();
        let step = history
            .replace_step(None, &[Command::ChangeNote(a, note(60, 2, 1))])
            .unwrap();
        let before = history.song().clone();
        let gone = Command::RemoveNote(NoteId::new(99));
        assert!(history.replace_step(Some(step), &[gone]).is_err());
        assert!(*history.song() == before);
        assert!(history.is_latest(step));
        assert!(history.undo());
        assert_eq!(history.song().note(a), Some(note(60, 0, 1)));
    }

    #[test]
    fn replacing_keeps_the_changes_true() {
        let mut history = History::new(Song::default());
        let a = add(&mut history, note(60, 0, 1));
        history.end_step();
        let mut copy = history.song().clone();
        history.take_changes();
        let change = |start| [Command::ChangeNote(a, note(60, start, 1))];
        let step = history.replace_step(None, &change(2)).unwrap();
        let step = history.replace_step(Some(step), &change(4)).unwrap();
        let gone = Command::RemoveNote(NoteId::new(99));
        assert!(history.replace_step(Some(step), &[gone]).is_err());
        for command in history.take_changes() {
            copy.apply(command).unwrap();
        }
        assert!(copy == *history.song());
    }
}
