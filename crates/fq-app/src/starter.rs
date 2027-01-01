//! The loop that is ready to play the first time someone opens the app.

use fq_model::Song;

/// The loop that a newcomer hears first. It is original, and released under CC0 1.0.
pub fn song() -> Song {
    fq_format::built_in_song(include_bytes!("starter.json")).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_in_the_loop_can_be_seen_and_used() {
        let song = song();
        assert_eq!(song.notes().count(), 21);
        assert_eq!(song.tempo().bpm(), 112.0);
        assert!(song.notes().any(|(_, note)| note.start == 0));
        assert!(
            song.notes()
                .any(|(_, note)| note.start >= song.loop_length() / 2)
        );
        for (_, note) in song.notes() {
            assert!((48..=71).contains(&note.pitch), "{note:?} is out of sight");
        }
        // A new song's sound can play several notes at once. If it could not, a note
        // added over the loop would cut it off.
        let sound = |song: &Song| song.tracks().next().unwrap().1.instrument().1.clone();
        assert_eq!(sound(&song), sound(&Song::default()));
    }
}
