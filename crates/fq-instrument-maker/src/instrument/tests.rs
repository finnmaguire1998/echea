use super::*;
use crate::testing::item;

fn ids(instrument: &Instrument) -> Vec<u64> {
    instrument.rows().iter().map(|row| row.item.id).collect()
}

#[test]
fn recordings_are_placed_in_the_order_of_their_keys_and_the_loud_before_the_soft() {
    let mut instrument = Instrument::default();
    instrument.add(vec![
        item(1, "high.wav", 72, 0.5),
        item(2, "C4 quiet.wav", 60, 0.05),
        item(3, "C4.wav", 60, 0.5),
    ]);
    let found: Vec<_> = instrument
        .rows()
        .iter()
        .map(|row| (row.item.id, row.placed.key, row.placed.soft))
        .collect();
    assert_eq!(found, [(3, 60, false), (2, 60, true), (1, 72, false)]);
}

#[test]
fn adding_and_removing_can_be_undone() {
    let mut instrument = Instrument::default();
    assert!(!instrument.can_undo() && !instrument.undo());
    instrument.add(vec![item(1, "a.wav", 60, 0.5)]);
    instrument.add(vec![item(2, "b.wav", 64, 0.5), item(3, "c.wav", 67, 0.5)]);
    assert!(instrument.remove(2));
    assert!(!instrument.remove(2));
    assert_eq!(ids(&instrument), [1, 3]);
    assert!(instrument.undo());
    assert_eq!(ids(&instrument), [1, 2, 3]);
    assert!(instrument.undo());
    assert_eq!(ids(&instrument), [1]);
    assert!(instrument.redo());
    assert_eq!(ids(&instrument), [1, 2, 3]);
    assert!(instrument.undo() && instrument.undo() && !instrument.undo());
    assert!(instrument.is_empty());
    // Something new ends what could be done again.
    instrument.add(vec![item(4, "d.wav", 72, 0.5)]);
    assert!(!instrument.can_redo());
}

#[test]
fn no_more_fit_than_an_instrument_can_have() {
    let mut instrument = Instrument::default();
    let one = item(1, "a.wav", 60, 0.5);
    let many = (0..MOST_RECORDINGS as u64 + 2).map(|id| {
        Arc::new(Item {
            id,
            ..Item::clone(&one)
        })
    });
    assert_eq!(instrument.add(many.collect()).len(), 2);
    assert_eq!(instrument.len(), MOST_RECORDINGS);
}

/// The keys that each block covers, with its key.
fn blocks(instrument: &Instrument) -> Vec<(u8, bool, u8, u8)> {
    let spans = instrument.spans();
    let rows = instrument.rows().iter().zip(spans);
    rows.filter_map(|(row, span)| span.map(|span| (row.placed.key, span.soft, span.low, span.high)))
        .collect()
}

#[test]
fn each_block_covers_the_keys_that_play_it() {
    let mut instrument = Instrument::default();
    instrument.add(vec![item(1, "C4.wav", 60, 0.5), item(2, "C5.wav", 72, 0.5)]);
    // Halfway goes to the higher one, as in Echea.
    assert_eq!(
        blocks(&instrument),
        [(60, false, 0, 65), (72, false, 66, 127)]
    );
}

#[test]
fn a_soft_recording_does_not_cover_keys_far_from_it() {
    let mut instrument = Instrument::default();
    instrument.add(vec![
        item(1, "C4.wav", 60, 0.5),
        item(2, "C4 soft.wav", 60, 0.05),
        item(3, "C5.wav", 72, 0.5),
    ]);
    // Where the loud C5 is 6 keys nearer than the soft C4, it plays soft notes too.
    assert_eq!(
        blocks(&instrument),
        [(60, false, 0, 65), (60, true, 0, 68), (72, false, 66, 127)]
    );
}

#[test]
fn recordings_of_one_key_and_strength_share_its_keys() {
    let mut instrument = Instrument::default();
    instrument.add(vec![
        item(1, "C4.wav", 60, 0.5),
        item(2, "C4 again.wav", 60, 0.5),
    ]);
    let spans = instrument.spans();
    let shares: Vec<_> = spans.iter().map(|span| span.unwrap().share).collect();
    assert_eq!(shares, [(0, 2), (1, 2)]);
}

#[test]
fn the_song_holds_what_echea_holds_and_the_chosen_one_plays_first() {
    let mut instrument = Instrument::default();
    assert_eq!(instrument.song().recordings().count(), 0);
    instrument.add(vec![
        item(1, "C4.wav", 60, 0.5),
        item(2, "C4 again.wav", 60, 0.5),
    ]);
    let order = |instrument: &Instrument| {
        let song = instrument.song();
        let names: Vec<_> = song.recordings().map(|r| r.sound.name.clone()).collect();
        names
    };
    assert_eq!(order(&instrument), ["C4.wav", "C4 again.wav"]);
    instrument.prefer(2);
    assert_eq!(order(&instrument), ["C4 again.wav", "C4.wav"]);
    instrument.prefer(1);
    assert_eq!(order(&instrument), ["C4.wav", "C4 again.wav"]);
    // Choosing is not a step of its own to undo.
    assert!(instrument.undo());
    assert!(!instrument.can_undo());
    assert!(instrument.redo());
    // Nor does undoing something else change it back.
    instrument.change(1, Change::Gain(2.0));
    instrument.prefer(2);
    assert!(instrument.undo());
    assert_eq!(order(&instrument), ["C4 again.wav", "C4.wav"]);
    instrument.prefer(1);
    let sounds = instrument.sounds();
    let song = instrument.song();
    for recording in song.recordings() {
        assert!(sounds.recording(&recording.sound.file, None).is_some());
    }
}

#[test]
fn a_note_says_which_recording_plays_it() {
    let mut instrument = Instrument::default();
    instrument.add(vec![
        item(1, "C4.wav", 60, 0.5),
        item(2, "C4 soft.wav", 60, 0.05),
        item(3, "C4 again.wav", 60, 0.5),
    ]);
    assert_eq!(instrument.played_by(&[(60, LOUD)]), [1].into());
    assert_eq!(instrument.played_by(&[(62, SOFT)]), [2].into());
    assert_eq!(instrument.played_by(&[]), [].into());
    instrument.prefer(3);
    assert_eq!(instrument.played_by(&[(60, LOUD)]), [3].into());
}

/// What Echea would be given for each row.
fn played(instrument: &Instrument) -> Vec<(u8, bool, f32, f32, u64)> {
    let song = instrument.song();
    song.recordings()
        .map(|r| (r.key, r.soft, r.cents, r.gain_db, r.sound.frames))
        .collect()
}

fn two() -> Instrument {
    let mut instrument = Instrument::default();
    instrument.add(vec![item(1, "C4.wav", 60, 0.5), item(2, "E4.wav", 64, 0.1)]);
    instrument
}

#[test]
fn a_recording_is_moved_by_key_strength_tuning_and_loudness() {
    let mut instrument = two();
    let found = played(&instrument);
    assert!(instrument.change(1, Change::Key(61)));
    assert!(instrument.change(1, Change::Soft(true)));
    assert!(instrument.change(1, Change::Tuning(10.0)));
    assert!(instrument.change(1, Change::Gain(-3.0)));
    let (key, soft, cents, gain, _) = played(&instrument)[0];
    assert_eq!((key, soft, gain), (61, true, -3.0));
    // Higher tuning is less "too high" to take away.
    assert!((cents - (found[0].2 - 10.0)).abs() < 1e-3, "{cents}");
    // A value that is there already is no step.
    assert!(!instrument.change(1, Change::Gain(-3.0)));
    assert!(!instrument.change(9, Change::Gain(1.0)));
    for _ in 0..4 {
        assert!(instrument.undo());
    }
    assert_eq!(played(&instrument), found);
    for _ in 0..4 {
        assert!(instrument.redo());
    }
    assert_eq!(instrument.row(1).unwrap().placed.key, 61);
}

#[test]
fn a_drag_is_one_step() {
    let mut instrument = two();
    for gain in [1.0, 2.0, 3.0] {
        instrument.change_joined(1, Change::Gain(gain));
    }
    instrument.end_step();
    instrument.change_joined(1, Change::Gain(4.0));
    assert_eq!(instrument.row(1).unwrap().edit.gain_db, 4.0);
    instrument.undo();
    assert_eq!(instrument.row(1).unwrap().edit.gain_db, 3.0);
    instrument.undo();
    assert_eq!(instrument.row(1).unwrap().edit.gain_db, 0.0);
}

#[test]
fn saying_yes_removes_the_mark_and_keeps_the_key() {
    let mut instrument = Instrument::default();
    instrument.add(vec![item(1, "G4.wav", 69, 0.5)]);
    let row = instrument.row(1).unwrap();
    assert!(!row.placed.sure);
    let key = row.placed.key;
    assert!(instrument.change(1, Change::Confirm));
    let row = instrument.row(1).unwrap();
    assert!(row.placed.sure);
    assert_eq!(row.placed.key, key);
    instrument.undo();
    assert!(!instrument.row(1).unwrap().placed.sure);
}

#[test]
fn cutting_the_ends_off_shortens_what_is_played_and_undo_puts_it_back() {
    let mut instrument = two();
    let found = played(&instrument);
    let frames = instrument.row(1).unwrap().item.frames;
    assert!(instrument.change(1, Change::Trim(1_000, 9_000)));
    assert_eq!(played(&instrument)[0].4, 8_000);
    let file = instrument
        .song()
        .recordings()
        .next()
        .unwrap()
        .sound
        .file
        .clone();
    assert!(instrument.sounds().recording(&file, None).is_some());
    // The ends cannot cross, or leave the recording.
    instrument.change(1, Change::Trim(9_000, 100));
    let cut = &instrument.row(1).unwrap().cut;
    assert!(
        cut.start < cut.end && cut.end <= frames,
        "{} {}",
        cut.start,
        cut.end
    );
    assert!(instrument.undo() && instrument.undo());
    assert_eq!(played(&instrument), found);
}

/// How loud each row of one strength plays, in dB.
fn levels(instrument: &Instrument, soft: bool) -> Vec<f32> {
    let rows = instrument.rows().iter().filter(|r| r.placed.soft == soft);
    rows.map(Row::loudness_db).collect()
}

fn spread(levels: &[f32]) -> f32 {
    let highest = levels.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    highest - levels.iter().copied().fold(f32::INFINITY, f32::min)
}

#[test]
fn evening_out_levels_each_row_by_itself_in_one_step() {
    let mut instrument = Instrument::default();
    instrument.add(vec![
        item(1, "C4.wav", 60, 0.8),
        item(2, "E4.wav", 64, 0.2),
        item(3, "G4.wav", 67, 0.4),
        item(4, "C4 soft.wav", 60, 0.05),
        item(5, "E4 soft.wav", 64, 0.02),
    ]);
    assert_eq!(instrument.even_out(), Evened::All);
    for soft in [false, true] {
        assert!(spread(&levels(&instrument, soft)) <= 1.0);
    }
    assert!(levels(&instrument, false)[0] > levels(&instrument, true)[0] + 10.0);
    assert_eq!(instrument.even_out(), Evened::Nothing);
    instrument.undo();
    assert!(instrument.rows().iter().all(|r| r.edit.gain_db == 0.0));
}

#[test]
fn evening_out_says_when_the_limit_stops_it() {
    let mut instrument = Instrument::default();
    instrument.add(vec![
        item(1, "C4 loud.wav", 60, 0.9),
        item(2, "E4 loud.wav", 64, 0.01),
    ]);
    assert_eq!(instrument.even_out(), Evened::Limited);
    let rows = instrument.rows();
    assert!(rows.iter().all(|r| r.edit.gain_db.abs() <= MOST_GAIN));
}
