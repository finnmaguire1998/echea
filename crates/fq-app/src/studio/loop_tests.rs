//! Moving and resizing the loop without the mouse.

use fq_devices::controls::{WAVE_1, WAVE_2};
use fq_model::{Clip, ClipTimes, Command, ControlId, LoopRange, Note, Song};
use fq_time::{TICKS_PER_SIXTEENTH, bar_start};
use fq_ui::tree::Key;

use super::tests::Test;
use crate::actions::{ActionId, LoopEdit, all};

const BAR: i64 = 16 * TICKS_PER_SIXTEENTH;

fn range(start: i64, length: i64) -> LoopRange {
    LoopRange {
        start,
        length,
        on: true,
    }
}

impl Test {
    fn looping(&mut self, loop_range: LoopRange) {
        self.studio.apply(Command::SetLoop(loop_range));
        self.studio.history.end_step();
    }

    fn edit(&mut self, edit: LoopEdit) {
        self.studio
            .run(ActionId::LoopEdit(edit), false, &mut self.text);
        self.studio.layout(self.size, &mut self.text);
    }

    fn looped(&self) -> LoopRange {
        self.studio.song().loop_range()
    }

    fn cursor_to(&mut self, at: i64) {
        self.studio.tracks.list.timeline().set_cursor(at);
    }
}

#[test]
fn the_six_are_listed_named_and_can_be_given_shortcuts() {
    let mut t = Test::new();
    let names = [
        "Move the loop on",
        "Move the loop back",
        "Loop twice as long",
        "Loop half as long",
        "Loop starts here",
        "Loop ends here",
    ];
    for (edit, name) in LoopEdit::ALL.into_iter().zip(names) {
        let action = ActionId::LoopEdit(edit);
        assert!(all().contains(&action), "{name}");
        assert_eq!(t.studio.name_of(action), name);
        assert!(action.can_change_keys(), "{name}");
        assert_eq!(action.default_keys(), None, "{name}");
    }
}

#[test]
fn the_loop_moves_by_its_own_length_and_back_again() {
    let mut t = Test::new();
    t.looping(range(BAR, 2 * BAR));
    t.edit(LoopEdit::Later);
    assert_eq!(t.looped(), range(3 * BAR, 2 * BAR));
    t.edit(LoopEdit::Earlier);
    assert_eq!(t.looped(), range(BAR, 2 * BAR));
}

#[test]
fn the_loop_never_moves_before_the_start_or_past_the_end() {
    let mut t = Test::new();
    t.looping(range(BAR, 2 * BAR));
    t.edit(LoopEdit::Earlier);
    assert_eq!(t.looped(), range(0, 2 * BAR));
    let back = ActionId::LoopEdit(LoopEdit::Earlier);
    assert_eq!(
        t.studio.refusal(back),
        Some("The loop is at the start of the song.")
    );
    let last = range(Song::LONGEST - 2 * BAR, 2 * BAR);
    t.looping(last);
    t.edit(LoopEdit::Later);
    assert_eq!(t.looped(), last);
    let on = ActionId::LoopEdit(LoopEdit::Later);
    assert_eq!(
        t.studio.refusal(on),
        Some("The loop is at the end of the song.")
    );
}

#[test]
fn the_loop_doubles_and_halves_from_its_start_down_to_a_sixteenth() {
    let mut t = Test::new();
    t.looping(range(BAR, BAR));
    t.edit(LoopEdit::Longer);
    assert_eq!(t.looped(), range(BAR, 2 * BAR));
    for _ in 0..5 {
        t.edit(LoopEdit::Shorter);
    }
    assert_eq!(t.looped(), range(BAR, TICKS_PER_SIXTEENTH));
    t.edit(LoopEdit::Shorter);
    assert_eq!(t.looped(), range(BAR, TICKS_PER_SIXTEENTH));
    assert_eq!(
        t.studio.refusal(ActionId::LoopEdit(LoopEdit::Shorter)),
        Some("The loop is as short as it can be.")
    );
    t.looping(range(Song::LONGEST - BAR, BAR));
    assert_eq!(
        t.studio.refusal(ActionId::LoopEdit(LoopEdit::Longer)),
        Some("The loop cannot be any longer.")
    );
}

#[test]
fn start_and_end_go_to_the_grid_line_nearest_the_cursor() {
    let mut t = Test::new();
    t.looping(range(0, 4 * BAR));
    t.cursor_to(BAR + 1);
    t.edit(LoopEdit::StartHere);
    assert_eq!(t.looped(), range(BAR, 3 * BAR));
    t.cursor_to(3 * BAR - 1);
    t.edit(LoopEdit::EndHere);
    assert_eq!(t.looped(), range(BAR, 2 * BAR));
}

#[test]
fn a_start_after_the_end_or_an_end_before_the_start_moves_the_whole_loop() {
    let mut t = Test::new();
    t.looping(range(2 * BAR, 2 * BAR));
    t.cursor_to(6 * BAR);
    t.edit(LoopEdit::StartHere);
    assert_eq!(t.looped(), range(6 * BAR, 2 * BAR));
    t.cursor_to(4 * BAR);
    t.edit(LoopEdit::EndHere);
    assert_eq!(t.looped(), range(2 * BAR, 2 * BAR));
    // On the end or the start itself, nothing would be left.
    t.cursor_to(4 * BAR);
    t.edit(LoopEdit::StartHere);
    assert_eq!(t.looped(), range(4 * BAR, 2 * BAR));
    t.cursor_to(4 * BAR);
    t.edit(LoopEdit::EndHere);
    assert_eq!(t.looped(), range(2 * BAR, 2 * BAR));
    // There is no room before the song starts, so it stays as long.
    t.cursor_to(BAR);
    t.edit(LoopEdit::EndHere);
    assert_eq!(t.looped(), range(0, 2 * BAR));
}

#[test]
fn while_playing_they_use_the_place_that_is_playing() {
    let mut t = Test::new();
    t.looping(range(0, 4 * BAR));
    t.key(Key::Space);
    // A bar and a little at 120 beats a minute.
    t.listen(100_000);
    t.studio.update();
    assert_eq!(t.studio.tracks.list.timeline().cursor(), 0);
    t.edit(LoopEdit::StartHere);
    assert_eq!(t.looped(), range(BAR, 3 * BAR));
    t.listen(96_000);
    t.studio.update();
    t.edit(LoopEdit::EndHere);
    assert_eq!(t.looped(), range(BAR, BAR));
}

#[test]
fn each_is_one_step_to_undo_and_leaves_the_loop_off_if_it_was() {
    let mut t = Test::new();
    let before = LoopRange {
        on: false,
        ..range(2 * BAR, 2 * BAR)
    };
    for edit in LoopEdit::ALL {
        t.looping(before);
        t.cursor_to(3 * BAR);
        t.edit(edit);
        assert_ne!(t.looped(), before, "{edit:?}");
        assert!(!t.looped().on, "{edit:?}");
        assert!(t.undo());
        assert_eq!(t.looped(), before, "{edit:?}");
    }
}

/// The largest step from one sample to the next in the next blocks. A click is a large one.
fn roughest(t: &mut Test, last: &mut f32, blocks: usize) -> (f32, f32) {
    let (mut step, mut peak) = (0.0_f32, 0.0_f32);
    for _ in 0..blocks {
        let (left, _) = t.device.record(256);
        for sample in left {
            step = step.max((sample - *last).abs());
            peak = peak.max(sample.abs());
            *last = sample;
        }
        t.studio.update();
    }
    (step, peak)
}

#[test]
fn none_of_them_clicks_or_leaves_a_note_sounding_while_the_song_plays() {
    let mut t = Test::new();
    // A pure tone has no steep edges of its own. It is held for the first four bars.
    let (track, sound) = {
        let (id, track) = t.studio.song().tracks().next().unwrap();
        (id, track.instrument().0)
    };
    for wave in [WAVE_1, WAVE_2] {
        t.studio
            .apply(Command::SetControl(sound, ControlId(wave.0), Some(0.0)));
    }
    let song = t.studio.song();
    let (old, _) = song.first_clip(track).unwrap();
    let note = Note {
        pitch: 60,
        velocity: 100,
        start: 0,
        length: bar_start(4),
    };
    let id = song.new_clip_id();
    let clip = Clip::new(ClipTimes::new(0, bar_start(4))).with_notes([(song.new_note_id(), note)]);
    t.studio.apply(Command::RemoveClip(old));
    t.studio.apply(Command::AddClip(track, id, Box::new(clip)));
    t.looping(range(0, 2 * BAR));
    t.key(Key::Space);
    let mut last = 0.0;
    // The steepest part of this sine is 3.4% of its height, however loud it is then. A cut
    // or a jump is a far bigger step.
    let mut smooth = |t: &mut Test, edit: Option<LoopEdit>| {
        let (step, peak) = roughest(t, &mut last, 60);
        assert!(step <= peak * 0.04, "{edit:?}: a step of {step} in {peak}");
        peak
    };
    assert!(smooth(&mut t, None) > 0.01, "the note is heard");
    for edit in [
        LoopEdit::Longer,
        LoopEdit::Shorter,
        LoopEdit::Shorter,
        LoopEdit::StartHere,
        LoopEdit::EndHere,
        LoopEdit::Earlier,
        // Away from the place that is playing, and from the note.
        LoopEdit::Later,
        LoopEdit::Later,
        LoopEdit::Later,
        LoopEdit::Later,
    ] {
        t.edit(edit);
        smooth(&mut t, Some(edit));
    }
    // The song plays on to the end of the note, which then stops as usual.
    for _ in 0..30 {
        smooth(&mut t, None);
    }
    assert_eq!(smooth(&mut t, None), 0.0, "a note is stuck");
}
