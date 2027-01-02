//! Marking low notes that crowd each other, and opening them up.

use fq_devices::{
    controls::{LEVEL_3, TUNING_2, WAVE_2_ON, WAVE_3_STATE, WAVE_OFF, WAVE_ON},
    drum_kit, sampler,
};
use fq_model::{Clip, ClipId, ClipTimes, Command, ControlId, Note, NoteId, Timing, Track, TrackId};
use fq_time::{TICKS_PER_SIXTEENTH as S, grid::GridSize};

use super::{tests::Test, *};
use crate::actions::find;
use crate::piano_roll::NoteAction;

const NEAR: &str = "Low notes this near can sound muddy.";
const NONE: [u8; 0] = [];

/// A note as pitch, first tick and the tick after it.
type Played = (u8, i64, i64);

/// A song with these notes on its first track, in a clip of two bars.
fn with(notes: &[Played]) -> Test {
    Test::with_notes(notes)
}

impl Test {
    fn open_low(&mut self, action: NoteAction) {
        self.crowd_action(ActionId::Note(action));
    }

    fn crowd_action(&mut self, action: ActionId) {
        self.studio.run(action, false, &mut self.text);
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    fn alter(&mut self, command: Command) {
        self.studio.apply(command);
        self.studio.record();
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    /// Adds a track of this kind below the others, with these notes. Returns it.
    fn add_beside(&mut self, name: &str, kind: &str, notes: &[Played]) -> TrackId {
        let song = self.studio.song();
        let mut info = song.new_track_info();
        info.name = name.into();
        let (track, clip) = (song.new_track_id(), song.new_clip_id());
        let place = song.tracks().count();
        let new = Track::new(info, song.new_device_id())
            .with_kind(kind)
            .with_clip(clip, Clip::new(ClipTimes::new(0, 32 * S)));
        self.alter(Command::AddTrack(track, place, Box::new(new)));
        for &(pitch, start, end) in notes {
            let id = self.studio.song().new_note_id();
            let note = Note {
                pitch,
                start,
                length: end - start,
                velocity: 80,
            };
            self.alter(Command::AddNote(clip, id, note));
        }
        track
    }

    fn alter_track(&mut self, place: usize, change: impl FnOnce(&mut fq_model::TrackInfo)) {
        let (id, track) = self.studio.song().tracks().nth(place).unwrap();
        let mut info = track.info().clone();
        change(&mut info);
        self.alter(Command::ChangeTrack(id, info));
    }

    /// The pitches of the marked notes of the open part, from the lowest.
    fn marked_pitches(&mut self) -> Vec<u8> {
        let ids = self.studio.roll().marked().clone();
        let mut pitches: Vec<_> = ids
            .iter()
            .map(|id| self.studio.song().note(*id).unwrap().pitch)
            .collect();
        pitches.sort_unstable();
        pitches
    }

    fn marks_drawn(&mut self) -> Vec<Rect> {
        let area = self.studio.tree.rect(self.studio.ids.roll);
        self.studio.roll().crowding_lines(area)
    }

    /// Rests the pointer on the start of a note.
    fn point_at_note(&mut self, pitch: u8, step: i64) {
        let point = self.point(pitch, step, 0.5);
        self.send(Event::PointerMove { point });
    }

    /// The open part's pitches, from the lowest.
    fn part_pitches(&self) -> Vec<u8> {
        let clip = self.studio.tracks.clip.unwrap();
        let clip = self.studio.song().clip(clip).unwrap();
        let mut pitches: Vec<_> = clip.notes().map(|(_, note)| note.pitch).collect();
        pitches.sort_unstable();
        pitches
    }

    fn pick_pitch(&mut self, pitch: u8) {
        let mut notes = self.studio.song().notes();
        let (id, _) = notes.find(|(_, note)| note.pitch == pitch).unwrap();
        drop(notes);
        self.studio
            .roll()
            .set_chosen(&[id].into_iter().collect::<BTreeSet<NoteId>>());
        self.studio.refresh();
    }
}

#[test]
fn a_pair_in_one_part_is_marked_and_explained() {
    let mut t = with(&[(36, 0, 4 * S), (40, 0, 4 * S), (48, 0, 4 * S)]);
    assert_eq!(t.marked_pitches(), [36, 40]);
    assert_eq!(t.marks_drawn().len(), 2);
    t.point_at_note(40, 1);
    assert_eq!(t.status(), format!("Close to C2 below. {NEAR}"));
    t.point_at_note(36, 1);
    assert_eq!(t.status(), format!("Close to E2 above. {NEAR}"));
    t.point_at_note(48, 1);
    assert!(!t.status().starts_with("Close to"), "{}", t.status());
    t.point_at_note(36, 1);
    t.send(Event::PointerLeave);
    assert!(!t.status().starts_with("Close to"), "{}", t.status());
}

#[test]
fn a_pair_on_two_tracks_names_the_other() {
    let mut t = with(&[(40, 0, 4 * S)]);
    assert_eq!(t.marked_pitches(), NONE);
    t.add_beside("Bass", Track::SYNTH, &[(36, 0, 4 * S)]);
    assert_eq!(t.marked_pitches(), [40]);
    t.point_at_note(40, 1);
    assert_eq!(t.status(), "Close to C2 on Bass.");
}

#[test]
fn a_repeated_clip_is_checked_each_time_it_plays() {
    let mut t = with(&[(40, 0, 4 * S)]);
    // Only in the second bar.
    t.add_beside("Bass", Track::SYNTH, &[(36, 16 * S, 20 * S)]);
    assert_eq!(t.marked_pitches(), NONE);
    let clip = ClipId::new(0);
    let track = t.studio.song().track_of(clip).unwrap();
    let times = ClipTimes {
        loop_length: 16 * S,
        ..ClipTimes::new(0, 32 * S)
    };
    t.alter(Command::ChangeClip(clip, track, times));
    assert_eq!(t.marked_pitches(), [40]);
}

#[test]
fn timing_moves_what_is_checked() {
    let mut t = with(&[(36, 0, 2 * S), (40, S + S / 4, 4 * S)]);
    assert_eq!(t.marked_pitches(), NONE, "together for less than a 16th");
    let timing = Timing {
        grid: GridSize::Sixteenth,
        strength: 100,
    };
    t.alter(Command::SetTiming(ClipId::new(0), Some(timing)));
    assert_eq!(t.marked_pitches(), [36, 40]);
}

#[test]
fn a_muted_track_is_silent() {
    let mut t = with(&[(40, 0, 4 * S)]);
    t.add_beside("Bass", Track::SYNTH, &[(36, 0, 4 * S)]);
    t.alter_track(1, |info| info.muted = true);
    assert_eq!(t.marked_pitches(), NONE);
    t.alter_track(1, |info| info.muted = false);
    assert_eq!(t.marked_pitches(), [40]);
    t.alter_track(0, |info| info.muted = true);
    assert_eq!(t.marked_pitches(), NONE);
}

#[test]
fn drums_and_sounds_from_files_give_no_marks() {
    let mut t = with(&[(40, 0, 4 * S)]);
    t.add_beside("Drums", drum_kit::ID, &[(36, 0, 4 * S), (38, 0, 4 * S)]);
    let sampled = t.add_beside("File", sampler::ID, &[(36, 0, 4 * S), (38, 0, 4 * S)]);
    assert_eq!(t.marked_pitches(), NONE);
    for place in [1, 2] {
        t.studio.choose_place(place, &mut t.text);
        t.studio.refresh();
        assert_eq!(t.marked_pitches(), NONE, "{sampled:?} {place}");
        assert!(!t.studio.roll().can(NoteAction::OpenUp));
    }
}

#[test]
fn a_wave_that_is_off_is_not_counted() {
    let mut t = with(&[(55, 0, 4 * S), (59, 0, 4 * S)]);
    let synth = t.studio.song().tracks().next().unwrap().1.instrument().0;
    let set = |t: &mut Test, id: fq_engine::device::ParameterId, value| {
        t.alter(Command::SetControl(synth, ControlId(id.0), Some(value)));
    };
    set(&mut t, TUNING_2, -12.0);
    assert_eq!(t.marked_pitches(), [55, 59]);
    set(&mut t, WAVE_2_ON, 0.0);
    assert_eq!(t.marked_pitches(), NONE);
}

#[test]
fn every_wave_that_is_on_is_counted() {
    let mut t = with(&[(55, 0, 4 * S), (59, 0, 4 * S)]);
    let synth = t.studio.song().tracks().next().unwrap().1.instrument().0;
    let set = |t: &mut Test, id: fq_engine::device::ParameterId, value| {
        t.alter(Command::SetControl(synth, ControlId(id.0), Some(value)));
    };
    assert_eq!(t.marked_pitches(), NONE);
    // It starts an octave down.
    set(&mut t, WAVE_3_STATE, WAVE_ON);
    assert_eq!(t.marked_pitches(), [55, 59]);
    // More than 12 dB quieter than the loudest.
    set(&mut t, LEVEL_3, -12.5);
    assert_eq!(t.marked_pitches(), NONE);
    set(&mut t, LEVEL_3, -11.5);
    assert_eq!(t.marked_pitches(), [55, 59]);
    set(&mut t, WAVE_3_STATE, WAVE_OFF);
    assert_eq!(t.marked_pitches(), NONE);
}

#[test]
fn the_synths_tuning_is_counted_and_followed() {
    // C3 and E3, which are clear as written.
    let mut t = with(&[(48, 0, 4 * S), (52, 0, 4 * S)]);
    assert_eq!(t.marked_pitches(), NONE);
    let (_, track) = t.studio.song().tracks().next().unwrap();
    let synth = track.instrument().0;
    let tune = |t: &mut Test, id: u32, value| {
        t.alter(Command::SetControl(synth, ControlId(id), Some(value)));
    };
    // The first tone is now the lower one, an octave down, so it is what counts.
    tune(&mut t, fq_devices::controls::TUNING_1.0, -12.0);
    assert_eq!(t.marked_pitches(), [48, 52]);
    // Much quieter than the other, which is then what is heard.
    tune(&mut t, fq_devices::controls::LEVEL_1.0, -30.0);
    assert_eq!(t.marked_pitches(), NONE);
    // Both tones down.
    tune(&mut t, fq_devices::controls::TUNING_2.0, -12.0);
    assert_eq!(t.marked_pitches(), [48, 52]);
}

#[test]
fn a_chord_opens_no_more_than_it_must_and_undo_puts_it_back() {
    let mut t = with(&[(36, 0, 4 * S), (40, 0, 4 * S), (43, 0, 4 * S)]);
    assert!(t.studio.roll().can(NoteAction::OpenUp));
    t.open_low(NoteAction::OpenUp);
    assert_eq!(t.part_pitches(), [36, 43, 52]);
    assert_eq!(t.marked_pitches(), NONE);
    assert!(!t.studio.roll().can(NoteAction::OpenUp));
    t.undo();
    assert_eq!(t.part_pitches(), [36, 40, 43]);
    assert_eq!(t.marked_pitches(), [36, 40, 43]);
}

#[test]
fn only_chosen_notes_move() {
    let mut t = with(&[(36, 0, 4 * S), (40, 0, 4 * S)]);
    t.pick_pitch(36);
    t.open_low(NoteAction::OpenUp);
    assert_eq!(t.part_pitches(), [36, 40]);
    t.pick_pitch(40);
    t.open_low(NoteAction::OpenUp);
    assert_eq!(t.part_pitches(), [36, 52]);
}

#[test]
fn a_note_stays_where_the_place_above_is_taken() {
    let mut t = with(&[(36, 0, 4 * S), (40, 0, 4 * S), (52, 2 * S, 6 * S)]);
    t.open_low(NoteAction::OpenUp);
    assert_eq!(t.part_pitches(), [36, 40, 52]);
    assert_eq!(
        t.status(),
        "1 note stayed, because the place an octave up is taken."
    );
    assert_eq!(t.studio.song().notes().count(), 3);
}

#[test]
fn a_higher_note_on_another_track_stays() {
    let mut t = with(&[(36, 0, 4 * S)]);
    t.add_beside("Keys", Track::SYNTH, &[(40, 0, 4 * S)]);
    t.open_low(NoteAction::OpenUp);
    assert_eq!(t.part_pitches(), [36]);
    assert_eq!(
        t.status(),
        "The higher note is on Keys. Open that clip to move it."
    );
}

#[test]
fn the_marks_can_be_hidden_and_stay_so() {
    let folder = std::env::temp_dir().join(format!("fq-crowded-studio-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let notes = [(36, 0, 4 * S), (40, 0, 4 * S)];
    let mut t = Test::with_folder(Some(&folder));
    let song = with(&notes).studio.song().clone();
    t.studio.replace_song(Some(song.clone()), &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.marks_drawn().len(), 2);
    t.open_low(NoteAction::MarkCrowded);
    assert_eq!(t.marks_drawn(), Vec::<Rect>::new());
    t.point_at_note(40, 1);
    assert!(!t.status().starts_with("Close to"), "{}", t.status());
    assert!(t.studio.roll().can(NoteAction::OpenUp), "it still works");
    drop(t);
    let mut t = Test::with_folder(Some(&folder));
    t.studio.replace_song(Some(song), &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.marks_drawn(), Vec::<Rect>::new());
    t.open_low(NoteAction::MarkCrowded);
    assert_eq!(t.marks_drawn().len(), 2);
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn the_marks_stay_until_a_drag_ends() {
    let mut t = with(&[(36, 0, 4 * S), (40, 0, 4 * S)]);
    let (from, to) = (t.point(40, 1, 0.5), t.point(48, 1, 0.5));
    t.down(from);
    t.send(Event::PointerMove { point: to });
    assert_eq!(t.studio.roll().marked().len(), 2);
    t.send(Event::PointerUp { point: to });
    assert_eq!(t.marked_pitches(), NONE);
}

#[test]
fn nothing_is_drawn_again_while_nothing_changes() {
    let mut t = with(&[(36, 0, 4 * S), (40, 0, 4 * S)]);
    t.studio.refresh();
    assert!(!t.studio.refresh());
}

#[test]
fn both_are_found_by_other_words() {
    let mut t = with(&[(36, 0, 4 * S), (40, 0, 4 * S)]);
    let entries = t.studio.entries();
    for words in ["muddy", "voicing", "low interval"] {
        let found = find(words, &entries, &[]);
        let found: Vec<_> = found.iter().map(|i| entries[*i].action).collect();
        for action in [NoteAction::OpenUp, NoteAction::MarkCrowded] {
            assert!(found.contains(&ActionId::Note(action)), "{words}");
        }
    }
}
