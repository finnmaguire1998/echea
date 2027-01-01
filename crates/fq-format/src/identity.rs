//! Which song this is, apart from what is in it.

use std::{
    fmt,
    hash::{BuildHasher, Hash, RandomState},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::Serialize;
use serde_json::Value;

use crate::song_file::LARGEST_ID;

/// Tells songs apart. Two folders with the same one hold the same song.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SongId(u128);

impl SongId {
    /// Rust seeds this from the system, so no other song has the same one. It could be
    /// guessed, but it is not a secret. `mix` helps where the system has no such seeds,
    /// such as in a browser.
    fn random(mix: impl Hash + Copy) -> Self {
        let half = || u128::from(RandomState::new().hash_one(mix));
        Self(half() << 64 | half())
    }

    fn parse(text: &str) -> Option<Self> {
        let is_whole = text.len() == 32 && text.bytes().all(|c| c.is_ascii_hexdigit());
        let number = is_whole.then(|| u128::from_str_radix(text, 16).ok());
        number.flatten().map(Self)
    }
}

/// 32 digits, from 0 to 9 and a to f.
impl fmt::Display for SongId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:032x}", self.0)
    }
}

/// What stays the same about a song, whatever is done to its music.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Identity {
    pub id: SongId,
    /// When the song was first made, in seconds since the start of 1970, UTC.
    /// `None` if nobody knows.
    pub created: Option<u64>,
    /// The song that this one was copied from with Save As.
    pub made_from: Option<SongId>,
}

impl Identity {
    /// For a new song.
    pub fn new(now: SystemTime) -> Self {
        let since = now.duration_since(UNIX_EPOCH).ok();
        Self {
            id: SongId::random(now),
            created: since.map(|since| since.as_secs()),
            made_from: None,
        }
    }

    /// For a copy: a new ID, the same creation time, and where it came from.
    pub fn copy(&self, now: SystemTime) -> Self {
        Self {
            id: SongId::random(now),
            created: self.created,
            made_from: Some(self.id),
        }
    }

    /// Reads what [`IdentityData`] wrote. Anything missing or damaged is left out, except
    /// that a song always has an ID, so it gets a new one.
    pub(crate) fn read(get: impl Fn(&str) -> Option<Value>) -> Self {
        let id = |name| SongId::parse(get(name)?.as_str()?);
        let created = get("created").and_then(|created| created.as_u64());
        Self {
            id: id("song_id").unwrap_or_else(|| SongId::random(())),
            created: created.filter(|created| *created < LARGEST_ID),
            made_from: id("made_from"),
        }
    }
}

/// How the project file and the journal store an [`Identity`].
#[derive(Serialize)]
pub(crate) struct IdentityData {
    song_id: String,
    created: Option<u64>,
    made_from: Option<String>,
}

impl IdentityData {
    pub fn new(identity: &Identity) -> Self {
        Self {
            song_id: identity.id.to_string(),
            created: identity.created.filter(|created| *created < LARGEST_ID),
            made_from: identity.made_from.map(|id| id.to_string()),
        }
    }
}
