//! Gives a song the number that chance is worked out from, with its first note that does not
//! always play. Each song gets its own, so that two songs do not leave out the same passes.

use std::hash::{BuildHasher, RandomState};

use fq_model::{Command, NoteMoves, Song};

/// Adds the command that sets the number, if these commands give the song its first chance.
pub fn give(song: &Song, commands: &mut Vec<Command>) {
    let chancy = |command: &Command| match command {
        Command::SetChance(_, percent) => *percent < NoteMoves::ALWAYS,
        _ => false,
    };
    if !song.has_chances() && commands.iter().any(chancy) {
        // The standard library seeds this from the system, not from the clock.
        let seed = RandomState::new().hash_one("chance") as u32;
        commands.insert(0, Command::SetChanceSeed(seed));
    }
}

#[cfg(test)]
mod tests {
    use fq_model::NoteId;

    use super::*;

    fn given(commands: &[Command]) -> Vec<Command> {
        let mut commands = commands.to_vec();
        give(&Song::default(), &mut commands);
        commands
    }

    #[test]
    fn the_first_chance_brings_a_number_with_it() {
        let set = Command::SetChance(NoteId::new(0), 40);
        let given = given(std::slice::from_ref(&set));
        assert!(matches!(given[0], Command::SetChanceSeed(_)));
        assert_eq!(given[1], set);
    }

    #[test]
    fn a_note_that_always_plays_brings_none() {
        let set = Command::SetChance(NoteId::new(0), 100);
        assert_eq!(given(std::slice::from_ref(&set)), [set]);
    }
}
