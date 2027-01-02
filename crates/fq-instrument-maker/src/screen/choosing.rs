//! What the list and the map both let someone do with a recording.

use fq_ui::tree::Key;

/// Something done to a recording, which is told apart by its id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    /// Choose it and play it.
    Play(u64),
}

/// The recording to go to with an arrow or a key that jumps, from `chosen` among these.
pub fn step(all: &[u64], chosen: Option<u64>, key: Key, back: Key, forward: Key) -> Option<u64> {
    let at = all.iter().position(|id| Some(*id) == chosen);
    let last = all.len().checked_sub(1)?;
    let next = match key {
        Key::Home => 0,
        Key::End => last,
        Key::Space | Key::Enter => at.unwrap_or(0),
        key if key == back => at.map_or(0, |at| at.saturating_sub(1)),
        key if key == forward => at.map_or(0, |at| (at + 1).min(last)),
        _ => return None,
    };
    all.get(next).copied()
}
