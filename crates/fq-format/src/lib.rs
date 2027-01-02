//! Project folders: saving, opening and crash recovery. Also the app's settings file.
//!
//! ```text
//! MySong.echea/
//!   project.json   the song as it was last saved
//!   journal.log    edits since then, while the project is open or after a crash
//!   media/         the sound files that the song uses
//!   recordings/    what is being recorded, or was when the app crashed
//!   versions/      the song file as it was before each of the latest saves
//! ```
//!
//! No crash may damage a project. A save writes a new file and then renames it
//! over the old one. The journal says exactly which file its edits follow, so
//! edits are never made twice, or to the wrong version.

mod identity;
mod journal;
mod layout;
mod media;
pub mod midi_file;
pub mod pack;
mod project;
pub mod recording_file;
mod recordings;
mod safe_file;
mod settings;
mod song_file;
mod take_data;
mod versions;
pub mod wav;

use std::fmt;

use fq_model::Song;

pub use identity::{Identity, SongId};
pub use media::Media;
pub use project::{OpenError, Opened, Project};
pub use recordings::{RecordingInfo, RecordingLog, SavedRecording, Unfinished};
pub use settings::{Settings, SettingsFile};
pub use versions::{Version, versions};

/// The ending of a project folder's name.
pub const EXTENSION: &str = "echea";

/// Reads a song that comes with the app, from the contents of its `project.json`.
/// `None` if any of it cannot be used.
pub fn built_in_song(file: &[u8]) -> Option<Song> {
    let loaded = song_file::read(file).ok()?;
    loaded.problems.is_empty().then_some(loaded.song)
}

/// Names a file's contents, to tell versions of a file apart. This is the
/// 64-bit FNV-1a hash. It is no protection against deliberate changes.
pub fn fingerprint(bytes: &[u8]) -> String {
    let mut fingerprint = Fingerprint::default();
    fingerprint.add(bytes);
    fingerprint.to_string()
}

/// Works out a [`fingerprint`] piece by piece.
struct Fingerprint(u64);

impl Default for Fingerprint {
    fn default() -> Self {
        Self(0xCBF2_9CE4_8422_2325)
    }
}

impl Fingerprint {
    fn add(&mut self, bytes: &[u8]) {
        self.0 = bytes.iter().fold(self.0, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01B3)
        });
    }
}

impl fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:016x}", self.0)
    }
}

#[test]
fn different_files_have_different_fingerprints() {
    // Published values, so that other programs can work them out too.
    assert_eq!(fingerprint(b""), "cbf29ce484222325");
    assert_eq!(fingerprint(b"foobar"), "85944171f73967e8");
}

#[test]
fn a_built_in_song_is_used_whole_or_not_at_all() {
    let identity = Identity::new(std::time::SystemTime::now());
    let file = song_file::write(&Song::default(), &identity);
    assert_eq!(built_in_song(file.as_bytes()), Some(Song::default()));
    let damaged = file.replace("120.0", "0.0");
    assert_ne!(damaged, file);
    assert_eq!(built_in_song(damaged.as_bytes()), None);
    assert_eq!(built_in_song(b""), None);
}
