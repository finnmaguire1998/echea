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
            name: "a.wav".into(),
            heard: one.heard.clone(),
            named: one.named,
            sound: one.sound.clone(),
            sample_rate: one.sample_rate,
            frames: one.frames,
            picture: Vec::new(),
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
    assert_eq!(instrument.song(None).recordings().count(), 0);
    instrument.add(vec![
        item(1, "C4.wav", 60, 0.5),
        item(2, "C4 again.wav", 60, 0.5),
    ]);
    let order = |chosen| {
        let song = instrument.song(chosen);
        let names: Vec<_> = song.recordings().map(|r| r.sound.name.clone()).collect();
        names
    };
    assert_eq!(order(None), ["C4.wav", "C4 again.wav"]);
    assert_eq!(order(Some(2)), ["C4 again.wav", "C4.wav"]);
    let sounds = instrument.sounds();
    let song = instrument.song(None);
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
    let played = |notes: &[(u8, u8)], chosen| instrument.played_by(notes, chosen);
    assert_eq!(played(&[(60, LOUD)], None), [1].into());
    assert_eq!(played(&[(60, LOUD)], Some(3)), [3].into());
    assert_eq!(played(&[(62, SOFT)], None), [2].into());
    assert_eq!(played(&[], None), [].into());
}
