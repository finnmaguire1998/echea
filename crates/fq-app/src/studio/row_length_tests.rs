//! Drum rows that repeat after their own length, on the step grid.

use fq_devices::drum_kit;
use fq_time::TICKS_PER_SIXTEENTH as STEP;

use super::tests::Test;
use super::*;
use crate::piano_roll::RowChoice;

const HAT: u8 = 42;

fn hats() -> Test {
    let mut t = Test::new();
    t.studio.add_track(drum_kit::ID, &mut t.text);
    t.studio.refresh();
    t.studio.layout(t.size, &mut t.text);
    t
}

impl Test {
    fn hit_steps(&self) -> Vec<i64> {
        let clip = self.studio.tracks.clip.unwrap();
        let clip = self.studio.song().clip(clip).unwrap();
        let mut starts: Vec<_> = clip.notes().map(|(_, note)| note.start / STEP).collect();
        starts.sort_unstable();
        starts
    }

    fn hat_length(&self) -> Option<i64> {
        let clip = self.studio.tracks.clip.unwrap();
        let clip = self.studio.song().clip(clip).unwrap();
        clip.row_length(HAT).map(|length| length / STEP)
    }

    fn choose_row(&mut self, choice: RowChoice) {
        self.studio.roll().change_row(HAT, choice);
        self.studio.edit_notes();
        self.studio.refresh();
    }
}

#[test]
fn a_row_can_be_cut_short_written_out_and_undone() {
    let mut t = hats();
    t.click(HAT, 0);
    assert_eq!(t.hit_steps(), [0]);
    let length = Command::SetRowLength(t.studio.tracks.clip.unwrap(), HAT, Some(7 * STEP));
    t.studio.apply(length);
    t.studio.refresh();
    assert_eq!(t.hat_length(), Some(7));
    t.choose_row(RowChoice::WriteOut);
    assert_eq!(t.hit_steps(), [0, 7, 14, 21, 28]);
    assert_eq!(t.hat_length(), None);
    assert!(t.undo(), "writing out is one step");
    assert_eq!((t.hit_steps(), t.hat_length()), (vec![0], Some(7)));
    t.choose_row(RowChoice::Whole);
    assert_eq!(t.hat_length(), None);
}
