//! Packs of recorded instruments: a zip file without compression, with a folder for each
//! instrument that holds its recordings and a `map.json`.
//!
//! Packs can come from anyone, so everything in one is checked, and a pack is added whole or
//! not at all.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, TryLockError},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

use serde::{Deserialize, Serialize};

use crate::safe_file;

/// How the id of a pack starts if someone made it with the instrument maker.
pub const OWN: &str = "my-";
/// The largest pack, in bytes.
pub const MOST_BYTES: u64 = 500 << 20;
/// The most files in a pack.
const MOST_FILES: usize = 10_000;
/// The largest `map.json`, list of packs or index.
const MOST_TEXT: u64 = 4 << 20;
/// What is written about each added pack, beside its instruments.
const INDEX: &str = "index.json";
/// A pack may say what it is in this file.
const ABOUT: &str = "pack.json";
/// The file whose lock says that an app is changing the packs.
const LOCK: &str = ".lock";
/// How the names of what is only there while the packs are changed begin.
const LEFT_OVER: [&str; 5] = [".adding-", ".old-", ".gone-", ".download-", ".packs.json"];

/// An added pack.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pack {
    /// The name of its folder.
    pub id: String,
    /// The fingerprint of the file that it came from.
    pub sha256: String,
    /// What the pack calls itself, if its `pack.json` says.
    #[serde(default)]
    pub name: Option<String>,
    /// What its recordings may be used for, if its `pack.json` says.
    #[serde(default)]
    pub licence: Option<String>,
    pub instruments: Vec<Instrument>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Instrument {
    /// The name of its folder. Permanent.
    pub id: String,
    pub name: String,
    pub group: String,
    /// Two words that say what it is like.
    pub about: Option<String>,
    /// Whether notes play to their end, if the map says.
    pub plays_on: Option<bool>,
    /// How long a note fades, in seconds, if the map says.
    pub release: Option<f32>,
    pub zones: Vec<Zone>,
}

/// One recording of an instrument.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Zone {
    /// Its file, in the instrument's folder.
    pub file: String,
    pub key: u8,
    pub soft: bool,
    pub cents: f32,
    pub gain: f32,
    pub sample_rate: u32,
    pub frames: u64,
    pub repeat: Option<(u64, u64)>,
}

/// One pack of the list that is kept beside the packs.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Listed {
    pub id: String,
    pub name: String,
    /// What is in it.
    pub about: String,
    /// In bytes.
    pub size: u64,
    pub version: u32,
    pub url: String,
    pub sha256: String,
    /// The oldest version of the app that can play it.
    pub needs: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum PackError {
    /// It is not a pack, or only part of one.
    Damaged,
    /// It could not be written.
    NotKept(io::ErrorKind),
}

impl From<io::Error> for PackError {
    fn from(error: io::Error) -> Self {
        Self::NotKept(error.kind())
    }
}

/// `None` if it is no list of packs.
pub fn read_list(bytes: &[u8]) -> Option<Vec<Listed>> {
    #[derive(Deserialize)]
    struct List {
        packs: Vec<Listed>,
    }
    if bytes.len() as u64 > MOST_TEXT {
        return None;
    }
    let list: List = serde_json::from_slice(bytes).ok()?;
    let good = |one: &Listed| {
        is_good_name(&one.id)
            && one.size <= MOST_BYTES
            && one.sha256.len() == 64
            && one.sha256.bytes().all(|b| b.is_ascii_hexdigit())
    };
    list.packs.iter().all(good).then_some(list.packs)
}

/// Whether an app of version `ours` can play a pack that needs `needs`.
pub fn plays(needs: &str, ours: &str) -> bool {
    let numbers = |version: &str| -> Vec<u32> {
        let part = |part: &str| part.parse().unwrap_or(u32::MAX);
        version.split('.').map(part).collect()
    };
    numbers(needs) <= numbers(ours)
}

/// A name for a folder or a file that cannot lead anywhere else.
pub fn is_good_name(name: &str) -> bool {
    (1..=100).contains(&name.len())
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" -_.".contains(&b))
}

/// Where a file is in a zip.
struct Entry {
    name: String,
    at: u64,
    size: u64,
    crc: u32,
}

fn word(bytes: &[u8], at: usize) -> u32 {
    let four = bytes.get(at..at + 4).and_then(|b| b.try_into().ok());
    u32::from_le_bytes(four.unwrap_or_default())
}

fn half(bytes: &[u8], at: usize) -> u16 {
    let two = bytes.get(at..at + 2).and_then(|b| b.try_into().ok());
    u16::from_le_bytes(two.unwrap_or_default())
}

fn read_at(file: &mut (impl Read + Seek), at: u64, length: usize) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(at)).ok()?;
    let mut bytes = vec![0; length];
    file.read_exact(&mut bytes).ok()?;
    Some(bytes)
}

/// The files of a zip without compression, from its directory at the end.
fn entries(file: &mut (impl Read + Seek)) -> Option<Vec<Entry>> {
    let length = file.seek(SeekFrom::End(0)).ok()?;
    if length > MOST_BYTES {
        return None;
    }
    // The end record is 22 bytes, and a comment of up to 65,535 may follow it.
    let tail = length.min(22 + 65_535);
    let tail = read_at(file, length - tail, usize::try_from(tail).ok()?)?;
    let end = (0..=tail.len().checked_sub(22)?)
        .rev()
        .find(|at| word(&tail, *at) == 0x0605_4B50)?;
    let count = usize::from(half(&tail, end + 10));
    let (size, start) = (word(&tail, end + 12), word(&tail, end + 16));
    if count > MOST_FILES || u64::from(size) + u64::from(start) > length {
        return None;
    }
    let directory = read_at(file, start.into(), usize::try_from(size).ok()?)?;
    let (mut at, mut total) = (0, 0);
    let mut all = Vec::with_capacity(count);
    let mut names = BTreeSet::new();
    for _ in 0..count {
        let fixed = directory.get(at..at + 46)?;
        let (packed, size) = (word(fixed, 20), word(fixed, 24));
        let plain = word(fixed, 0) == 0x0201_4B50 && half(fixed, 10) == 0;
        // Bit 0 says that it is locked with a password.
        if !plain || half(fixed, 8) & 1 != 0 || packed != size {
            return None;
        }
        let lengths = [28, 30, 32].map(|place| usize::from(half(fixed, place)));
        let name = directory.get(at + 46..at + 46 + lengths[0])?;
        let name = std::str::from_utf8(name).ok()?.to_owned();
        at += 46 + lengths.iter().sum::<usize>();
        total += u64::from(size);
        if total > MOST_BYTES {
            return None;
        }
        let local_at = u64::from(word(fixed, 42));
        let local = read_at(file, local_at, 30)?;
        if word(&local, 0) != 0x0403_4B50 {
            return None;
        }
        let skip = u64::from(half(&local, 26)) + u64::from(half(&local, 28));
        let data = local_at + 30 + skip;
        if data + u64::from(size) > length || !names.insert(name.to_ascii_lowercase()) {
            return None;
        }
        all.push(Entry {
            name,
            at: data,
            size: size.into(),
            crc: word(fixed, 16),
        });
    }
    Some(all)
}

fn content(file: &mut (impl Read + Seek), entry: &Entry) -> Option<Vec<u8>> {
    let bytes = read_at(file, entry.at, usize::try_from(entry.size).ok()?)?;
    (crc32(&bytes) == entry.crc).then_some(bytes)
}

fn crc32(bytes: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0; 256];
        let mut i = 0;
        while i < 256 {
            let mut value = i as u32;
            let mut bit = 0;
            while bit < 8 {
                value = (value >> 1) ^ (0xEDB8_8320 * (value & 1));
                bit += 1;
            }
            table[i] = value;
            i += 1;
        }
        table
    };
    !bytes.iter().fold(!0, |crc, byte| {
        (crc >> 8) ^ TABLE[usize::from(crc as u8 ^ byte)]
    })
}

/// The SHA-256 of everything that is left to read, in hexadecimal.
pub fn sha256(from: &mut impl Read) -> io::Result<String> {
    let mut state: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let (mut buffer, mut total) = (Vec::new(), 0_u64);
    let mut piece = vec![0; 1 << 16];
    loop {
        let read = match from.read(&mut piece) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            read => read?,
        };
        if read == 0 {
            break;
        }
        total += read as u64;
        buffer.extend_from_slice(&piece[..read]);
        let (blocks, _) = buffer.as_chunks::<64>();
        blocks.iter().for_each(|block| mix(&mut state, block));
        let whole = blocks.len() * 64;
        buffer.drain(..whole);
    }
    buffer.push(0x80);
    while buffer.len() % 64 != 56 {
        buffer.push(0);
    }
    buffer.extend_from_slice(&(total * 8).to_be_bytes());
    let (blocks, _) = buffer.as_chunks::<64>();
    blocks.iter().for_each(|block| mix(&mut state, block));
    Ok(state.iter().map(|word| format!("{word:08x}")).collect())
}

/// One block of 64 bytes, as FIPS 180-4 says.
fn mix(state: &mut [u32; 8], block: &[u8; 64]) {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut w = [0_u32; 64];
    for (place, four) in block.as_chunks::<4>().0.iter().enumerate() {
        w[place] = u32::from_be_bytes(*four);
    }
    for i in 16..64 {
        let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
        let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
        w[i] = w[i - 16]
            .wrapping_add(s0)
            .wrapping_add(w[i - 7])
            .wrapping_add(s1);
    }
    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
    for i in 0..64 {
        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let choice = (e & f) ^ (!e & g);
        let first = h
            .wrapping_add(s1)
            .wrapping_add(choice)
            .wrapping_add(K[i])
            .wrapping_add(w[i]);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let most = (a & b) ^ (a & c) ^ (b & c);
        (h, g, f, e) = (g, f, e, d.wrapping_add(first));
        (d, c, b, a) = (c, b, a, first.wrapping_add(s0.wrapping_add(most)));
    }
    for (word, new) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
        *word = word.wrapping_add(new);
    }
}

/// `map.json`.
#[derive(Deserialize)]
struct Map {
    name: String,
    group: String,
    about: Option<String>,
    plays_on: Option<bool>,
    release: Option<f32>,
    zones: Vec<MapZone>,
}

#[derive(Deserialize)]
struct MapZone {
    file: String,
    key: u8,
    w: String,
    cents: f32,
    gain: f32,
    #[serde(rename = "loop")]
    repeat: Option<(u64, u64)>,
}

/// The id that the pack gives itself, if it does.
pub fn own_id(file: &mut (impl Read + Seek)) -> Option<String> {
    #[derive(Deserialize)]
    struct About {
        id: String,
    }
    let all = entries(file)?;
    let about = all.iter().find(|entry| entry.name == ABOUT)?;
    let about: About = serde_json::from_slice(&content(file, about)?).ok()?;
    is_good_name(&about.id).then_some(about.id)
}

/// The longest name or licence that a pack can give.
const MOST_WORDS: usize = 200;

/// The name and the licence in `pack.json`. One that is missing, too long or not plain text is
/// `None`, which does not spoil the pack.
fn own_words(file: &mut (impl Read + Seek), all: &[Entry]) -> (Option<String>, Option<String>) {
    let about = all.iter().find(|entry| entry.name == ABOUT);
    let about = about.filter(|entry| entry.size <= MOST_TEXT);
    let about = about.and_then(|entry| content(file, entry));
    let about: Option<serde_json::Value> = about.and_then(|b| serde_json::from_slice(&b).ok());
    let word = |key| {
        let text = about.as_ref()?.get(key)?.as_str()?.trim();
        let good =
            (1..=MOST_WORDS).contains(&text.chars().count()) && !text.chars().any(char::is_control);
        good.then(|| text.to_owned())
    };
    (word("name"), word("licence"))
}

/// The folders of a pack's instruments, without reading their files.
pub fn instrument_ids(file: &mut (impl Read + Seek)) -> Option<Vec<String>> {
    let all = entries(file)?;
    let ids = all.iter().filter_map(|e| e.name.strip_suffix("/map.json"));
    Some(ids.map(str::to_owned).collect())
}

/// The right to change the packs in one folder, which one app has at a time. The system takes
/// it back if that app stops, so a lock is never left behind.
pub struct Changes {
    folder: PathBuf,
    /// Whether the folder was made for this. It goes again if nothing was put in it.
    made: bool,
    _lock: File,
}

impl Changes {
    /// Waits until no other app is changing the packs, and makes the folder if it is not
    /// there. `None` if `cancel` is set first. Not for the thread that draws the window.
    pub fn wait(folder: &Path, cancel: &AtomicBool) -> io::Result<Option<Self>> {
        let mut made = false;
        loop {
            made |= !folder.exists();
            fs::create_dir_all(folder)?;
            match Self::now(folder) {
                Ok(Some(mut changes)) => {
                    changes.made = made;
                    return Ok(Some(changes));
                }
                Ok(None) => {}
                // Another app took the empty folder away in that moment.
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
            if cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    /// Without waiting: `None` if another app has it.
    fn now(folder: &Path) -> io::Result<Option<Self>> {
        let path = folder.join(LOCK);
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Ok(None),
            // Some network drives have no locks. The packs still work there.
            Err(TryLockError::Error(error)) if error.kind() == io::ErrorKind::Unsupported => {}
            Err(TryLockError::Error(error)) => return Err(error),
        }
        // Whoever had it may have taken the file away with an empty folder.
        Ok(path.exists().then(|| Self {
            folder: folder.to_owned(),
            made: false,
            _lock: lock,
        }))
    }

    /// As [`install`], while this is held.
    pub fn install(
        &self,
        file: &mut (impl Read + Seek),
        id: &str,
        check: impl Fn(&[u8]) -> Option<(u32, u64)>,
    ) -> Result<Pack, PackError> {
        let (sha256, all) = look(file, id)?;
        let words = own_words(file, &all);
        let new = self.folder.join(format!(".adding-{id}"));
        let _ = fs::remove_dir_all(&new);
        let added = unpack(file, &all, &new, check).and_then(|instruments| {
            let pack = Pack {
                id: id.to_owned(),
                sha256,
                name: words.0,
                licence: words.1,
                instruments,
            };
            let index = serde_json::to_vec(&pack).map_err(|_| PackError::Damaged)?;
            write(&new.join(INDEX), &index)?;
            replace(&new, &self.folder, id)?;
            Ok(pack)
        });
        if added.is_err() {
            let _ = fs::remove_dir_all(&new);
        }
        added
    }
}

impl Drop for Changes {
    fn drop(&mut self) {
        let lock_only = || {
            let all = fs::read_dir(&self.folder).into_iter().flatten().flatten();
            all.into_iter().all(|one| one.file_name() == LOCK)
        };
        if self.made && lock_only() {
            let _ = fs::remove_file(self.folder.join(LOCK));
            let _ = fs::remove_dir(&self.folder);
        }
    }
}

/// What a pack file holds, before anything is made or changed for it.
fn look(file: &mut (impl Read + Seek), id: &str) -> Result<(String, Vec<Entry>), PackError> {
    if !is_good_name(id) {
        return Err(PackError::Damaged);
    }
    file.seek(SeekFrom::Start(0))?;
    let sha256 = sha256(file)?;
    let all = entries(file).ok_or(PackError::Damaged)?;
    Ok((sha256, all))
}

/// Adds the pack to `folder` under `id`, in the place of any that had that id. `check` reads
/// a recording, and returns its sample rate and length, or `None` if it cannot. Waits while
/// another app changes the packs.
pub fn install(
    file: &mut (impl Read + Seek),
    id: &str,
    folder: &Path,
    check: impl Fn(&[u8]) -> Option<(u32, u64)>,
) -> Result<Pack, PackError> {
    look(file, id)?;
    let changes = Changes::wait(folder, &AtomicBool::new(false))?;
    let changes = changes.ok_or(PackError::NotKept(io::ErrorKind::Interrupted))?;
    changes.install(file, id, check)
}

/// Whether the folder holds any pack, even one that only a newer app can read.
pub fn holds_packs(folder: &Path) -> bool {
    let all = fs::read_dir(folder).into_iter().flatten().flatten();
    all.into_iter()
        .any(|one| !one.file_name().to_string_lossy().starts_with('.') && one.path().is_dir())
}

/// Runs `act` if no app is changing the packs in `folder`, which is there, and keeps others
/// out until it has finished. `None` if one is, or if that cannot be told. Never waits.
pub fn while_unchanged<T>(folder: &Path, act: impl FnOnce() -> T) -> Option<T> {
    let _changes = Changes::now(folder).ok()??;
    Some(act())
}

/// Clears what an app that stopped halfway left in `folder`. Never waits: while another app
/// is changing the packs, what is there may be its work, so all of it is left.
pub fn clear_leftovers(folder: &Path) {
    let leftovers = || {
        let all = fs::read_dir(folder).into_iter().flatten().flatten();
        all.filter(|one| {
            let name = one.file_name();
            let name = name.to_string_lossy();
            LEFT_OVER.iter().any(|start| name.starts_with(start))
        })
    };
    // Nothing is made in a folder that has nothing to clear.
    if leftovers().next().is_none() {
        return;
    }
    let Ok(Some(_changes)) = Changes::now(folder) else {
        return;
    };
    for one in leftovers() {
        let name = one.file_name();
        if let Some(id) = name.to_str().and_then(|name| name.strip_prefix(".old-")) {
            recover(folder, id);
        }
    }
    for one in leftovers() {
        let _ = fs::remove_dir_all(one.path()).or_else(|_| fs::remove_file(one.path()));
    }
}

/// Puts back the earlier version of a pack, if an app stopped after moving it aside and
/// before the new one was in its place.
fn recover(folder: &Path, id: &str) {
    let (place, old) = (folder.join(id), folder.join(format!(".old-{id}")));
    // Only a whole pack has its index.
    if is_good_name(id) && !place.exists() && old.join(INDEX).is_file() {
        let _ = fs::rename(old, place);
    }
}

/// One recording of an instrument that someone made.
pub struct OwnZone {
    /// A WAV file.
    pub sound: Vec<u8>,
    pub key: u8,
    pub soft: bool,
    pub cents: f32,
    pub gain: f32,
}

/// The folder of the instrument inside its pack.
const OWN_INSTRUMENT: &str = "instrument";
/// How long a note of one fades, in seconds, which is what a new recorded instrument has.
const OWN_RELEASE: f32 = 0.35;

/// Adds an instrument that someone made, as a pack of its own under `id`, in the place of
/// its earlier version. `check` is as for [`install`]. Waits while another app changes the
/// packs.
pub fn install_own(
    folder: &Path,
    id: &str,
    name: &str,
    group: &str,
    zones: Vec<OwnZone>,
    check: impl Fn(&[u8]) -> Option<(u32, u64)>,
) -> Result<Pack, PackError> {
    #[derive(Serialize)]
    struct Line {
        file: String,
        key: u8,
        w: &'static str,
        cents: f32,
        gain: f32,
    }
    #[derive(Serialize)]
    struct OwnMap<'a> {
        name: &'a str,
        group: &'a str,
        plays_on: bool,
        release: f32,
        zones: Vec<Line>,
    }
    let mut files = Vec::with_capacity(zones.len() + 1);
    let mut lines = Vec::with_capacity(zones.len());
    for (number, zone) in zones.into_iter().enumerate() {
        let file = format!("{number:03}.wav");
        files.push((format!("{OWN_INSTRUMENT}/{file}"), zone.sound));
        lines.push(Line {
            file,
            key: zone.key,
            w: if zone.soft { "soft" } else { "loud" },
            cents: zone.cents,
            gain: zone.gain,
        });
    }
    let map = OwnMap {
        name,
        group,
        plays_on: false,
        release: OWN_RELEASE,
        zones: lines,
    };
    let map = serde_json::to_vec(&map).map_err(|_| PackError::Damaged)?;
    files.push((format!("{OWN_INSTRUMENT}/map.json"), map));
    let files: Vec<_> = files.iter().map(|(n, b)| (n.as_str(), &b[..])).collect();
    install(&mut io::Cursor::new(zip(&files)), id, folder, check)
}

/// What tells whether the packs in a folder have changed: for each, its name, and when and
/// how long its index was written. It only looks, so it takes very little time.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stamp(Vec<(std::ffi::OsString, Option<std::time::SystemTime>, u64)>);

pub fn stamp(folder: &Path) -> Stamp {
    let all = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut all: Vec<_> = all
        .filter_map(|one| {
            let about = fs::metadata(one.path().join(INDEX)).ok()?;
            let name = one.file_name();
            let hidden = name.to_string_lossy().starts_with('.');
            (!hidden).then(|| (name, about.modified().ok(), about.len()))
        })
        .collect();
    all.sort();
    Stamp(all)
}

fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::create(path)?;
    file.write_all(bytes)?;
    file.sync_data()
}

/// Puts the new folder where the pack goes. The old one stays if that fails.
fn replace(new: &Path, folder: &Path, id: &str) -> io::Result<()> {
    let (place, old) = (folder.join(id), folder.join(format!(".old-{id}")));
    recover(folder, id);
    let _ = fs::remove_dir_all(&old);
    let had = place.exists();
    if had {
        fs::rename(&place, &old)?;
    }
    if let Err(error) = fs::rename(new, &place) {
        if had {
            let _ = fs::rename(&old, &place);
        }
        return Err(error);
    }
    let _ = fs::remove_dir_all(&old);
    Ok(())
}

fn unpack(
    file: &mut (impl Read + Seek),
    all: &[Entry],
    new: &Path,
    check: impl Fn(&[u8]) -> Option<(u32, u64)>,
) -> Result<Vec<Instrument>, PackError> {
    let mut maps = Vec::new();
    let mut sounds = BTreeMap::new();
    fs::create_dir(new)?;
    for entry in all {
        if entry.name == ABOUT {
            continue;
        }
        let (instrument, name) = entry.name.split_once('/').ok_or(PackError::Damaged)?;
        if !is_good_name(instrument) || !is_good_name(name) {
            return Err(PackError::Damaged);
        }
        let bytes = content(file, entry).ok_or(PackError::Damaged)?;
        if name == "map.json" {
            if entry.size > MOST_TEXT {
                return Err(PackError::Damaged);
            }
            let map: Map = serde_json::from_slice(&bytes).map_err(|_| PackError::Damaged)?;
            maps.push((instrument.to_owned(), map));
            continue;
        }
        let read = check(&bytes).ok_or(PackError::Damaged)?;
        sounds.insert((instrument.to_owned(), name.to_owned()), read);
        let inner: PathBuf = new.join(instrument);
        fs::create_dir_all(&inner)?;
        write(&inner.join(name), &bytes)?;
    }
    let instruments = maps.into_iter().map(|(id, map)| {
        let zones = map.zones.into_iter().map(|zone| {
            let found = sounds.get(&(id.clone(), zone.file.clone()));
            let (sample_rate, frames) = *found.ok_or(PackError::Damaged)?;
            Ok(Zone {
                // A loop that goes past the end is cut to it.
                repeat: zone.repeat.map(|(start, end)| (start, end.min(frames))),
                file: zone.file,
                key: zone.key,
                soft: zone.w == "soft",
                cents: zone.cents,
                gain: zone.gain,
                sample_rate,
                frames,
            })
        });
        let zones: Vec<_> = zones.collect::<Result<_, PackError>>()?;
        if zones.is_empty() {
            return Err(PackError::Damaged);
        }
        Ok(Instrument {
            id,
            name: map.name,
            group: map.group,
            about: map.about,
            plays_on: map.plays_on,
            release: map.release,
            zones,
        })
    });
    let instruments: Vec<_> = instruments.collect::<Result<_, PackError>>()?;
    if instruments.is_empty() {
        return Err(PackError::Damaged);
    }
    Ok(instruments)
}

/// Every pack in the folder that can be read, in the order of their ids.
pub fn installed(folder: &Path) -> Vec<Pack> {
    let Ok(all) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let read = |path: PathBuf| {
        let id = path.file_name()?.to_str()?.to_owned();
        let mut bytes = Vec::new();
        let index = File::open(path.join(INDEX)).ok()?;
        index.take(MOST_TEXT).read_to_end(&mut bytes).ok()?;
        let pack: Pack = serde_json::from_slice(&bytes).ok()?;
        // Anyone can change what is in this folder, so its names are checked again: none
        // may lead out of the pack.
        let zones_are_good = |one: &Instrument| one.zones.iter().all(|z| is_good_name(&z.file));
        let stays_inside = |one: &Instrument| is_good_name(&one.id) && zones_are_good(one);
        // Folders that were being added or removed are not packs.
        (is_good_name(&id) && pack.id == id && pack.instruments.iter().all(stays_inside))
            .then_some(pack)
    };
    let mut packs: Vec<_> = all.filter_map(|one| read(one.ok()?.path())).collect();
    packs.sort_by(|a, b| a.id.cmp(&b.id));
    packs
}

/// Reads a recording of an added pack, at `<packs>/<pack>/<instrument>/<file>`, unless it is
/// larger than `most` bytes. The folder of packs is one that people can see and change, so
/// only an ordinary file in two real folders is read, never a link to somewhere else.
pub fn read_recording(path: &Path, most: u64) -> io::Result<Vec<u8>> {
    let not_in_a_pack = || io::Error::from(io::ErrorKind::InvalidInput);
    let instrument = path.parent().ok_or_else(not_in_a_pack)?;
    let pack = instrument.parent().ok_or_else(not_in_a_pack)?;
    for folder in [pack, instrument] {
        if !fs::symlink_metadata(folder)?.is_dir() {
            return Err(not_in_a_pack());
        }
    }
    let mut file = safe_file::open(File::options().read(true), path)?;
    safe_file::read(&mut file, most, path)
}

/// Takes a pack away. Songs have copies of what they use. Waits while another app changes
/// the packs.
pub fn remove(folder: &Path, id: &str) -> io::Result<()> {
    if !is_good_name(id) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let Some(_changes) = Changes::wait(folder, &AtomicBool::new(false))? else {
        return Err(io::ErrorKind::Interrupted.into());
    };
    // Not ".old-", which would be put back if this stopped halfway.
    let old = folder.join(format!(".gone-{id}"));
    let _ = fs::remove_dir_all(&old);
    match fs::rename(folder.join(id), &old) {
        // Another app has already taken it away.
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        renamed => renamed.and_then(|()| fs::remove_dir_all(old)),
    }
}

/// A zip without compression.
#[doc(hidden)]
pub fn zip<B: AsRef<[u8]>>(files: &[(&str, B)]) -> Vec<u8> {
    let (mut out, mut directory) = (Vec::new(), Vec::new());
    for (name, bytes) in files {
        let bytes = bytes.as_ref();
        let at = out.len() as u32;
        let (crc, size) = (crc32(bytes), bytes.len() as u32);
        let lengths = [crc, size, size].map(u32::to_le_bytes).concat();
        let name_length = (name.len() as u16).to_le_bytes();
        out.extend([0x50, 0x4B, 3, 4, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        out.extend(&lengths);
        out.extend(name_length);
        out.extend([0, 0]);
        out.extend(name.as_bytes());
        out.extend(bytes);
        directory.extend([0x50, 0x4B, 1, 2, 20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        directory.extend(&lengths);
        directory.extend(name_length);
        directory.extend([0; 12]);
        directory.extend(at.to_le_bytes());
        directory.extend(name.as_bytes());
    }
    let (start, size) = (out.len() as u32, directory.len() as u32);
    let count = (files.len() as u16).to_le_bytes();
    out.extend(directory);
    out.extend([0x50, 0x4B, 5, 6, 0, 0, 0, 0]);
    out.extend(count);
    out.extend(count);
    out.extend(size.to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend([0, 0]);
    out
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            static COUNT: AtomicU32 = AtomicU32::new(0);
            let number = COUNT.fetch_add(1, Ordering::Relaxed);
            let name = format!("fq-pack-{}-{number}", std::process::id());
            let path = std::env::temp_dir().join(name);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn names(&self) -> Vec<String> {
            let all = fs::read_dir(&self.0).unwrap();
            let mut names: Vec<_> = all
                .map(|one| one.unwrap().file_name().into_string().unwrap())
                .filter(|name| name != LOCK)
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const MAP: &str = r#"{"name":"Flute, plain","group":"Woodwind","zones":[
        {"file":"060.ogg","key":60,"w":"loud","cents":-3.5,"gain":1.5,"sr":44100,"loop":[10,90],"sec":1}]}"#;

    fn good() -> Vec<(&'static str, Vec<u8>)> {
        vec![
            ("flute/060.ogg", b"sound".to_vec()),
            ("flute/map.json", MAP.as_bytes().to_vec()),
        ]
    }

    fn check(_: &[u8]) -> Option<(u32, u64)> {
        Some((44_100, 100))
    }

    fn add(folder: &Folder, zip: &[u8]) -> Result<Pack, PackError> {
        install(&mut io::Cursor::new(zip), "orchestra", &folder.0, check)
    }

    /// The index of the added pack, with one piece of text put for another.
    fn rewrite_index(folder: &Folder, from: &str, to: &str) {
        let index = folder.0.join("orchestra").join(INDEX);
        let text = fs::read_to_string(&index).unwrap();
        assert!(text.contains(from), "{text}");
        fs::write(&index, text.replace(from, to)).unwrap();
    }

    #[test]
    fn an_added_pack_whose_names_lead_elsewhere_is_left_out() {
        for (from, to) in [
            (r#""id":"flute""#, r#""id":"../flute""#),
            (r#""id":"flute""#, r#""id":"/tmp""#),
            (r#""file":"060.ogg""#, r#""file":"../060.ogg""#),
            (r#""file":"060.ogg""#, r#""file":".hidden""#),
        ] {
            let folder = Folder::new();
            add(&folder, &zip(&good())).unwrap();
            assert_eq!(installed(&folder.0).len(), 1);
            rewrite_index(&folder, from, to);
            assert!(installed(&folder.0).is_empty(), "{to}");
        }
    }

    #[test]
    fn a_recording_is_read_only_from_an_ordinary_file_in_real_folders() {
        let folder = Folder::new();
        add(&folder, &zip(&good())).unwrap();
        let flute = folder.0.join("orchestra").join("flute");
        let sound = flute.join("060.ogg");
        assert_eq!(read_recording(&sound, 100).unwrap(), b"sound");
        // Larger than the caller allows.
        let too_big = read_recording(&sound, 4).unwrap_err();
        assert_eq!(too_big.kind(), io::ErrorKind::InvalidData);
        let missing = read_recording(&flute.join("061.ogg"), 100).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let outside = Folder::new();
            fs::write(outside.0.join("private"), b"secret").unwrap();
            // A link in the place of a recording.
            symlink(outside.0.join("private"), flute.join("linked.ogg")).unwrap();
            assert!(read_recording(&flute.join("linked.ogg"), 100).is_err());
            // A link in the place of an instrument's folder.
            symlink(&outside.0, folder.0.join("orchestra").join("oboe")).unwrap();
            let through = folder.0.join("orchestra").join("oboe").join("private");
            assert!(read_recording(&through, 100).is_err());
            // A link in the place of the pack's folder.
            symlink(folder.0.join("orchestra"), folder.0.join("other")).unwrap();
            let through = folder.0.join("other").join("flute").join("060.ogg");
            assert!(read_recording(&through, 100).is_err());
        }
    }

    #[test]
    fn a_pack_may_say_its_name_and_licence() {
        let words = |about: &str| {
            let bytes = zip(&[(ABOUT, about.as_bytes().to_vec())]);
            let mut file = io::Cursor::new(bytes);
            let all = entries(&mut file).unwrap();
            own_words(&mut file, &all)
        };
        let both = words(r#"{"id":"a","name":"Old pianos","licence":"CC0"}"#);
        assert_eq!(both, (Some("Old pianos".into()), Some("CC0".into())));
        assert_eq!(words(r#"{"id":"a"}"#), (None, None));
        assert_eq!(words(r#"{"name":"","licence":"a\nb"}"#), (None, None));
        assert_eq!(words("not json"), (None, None));
    }

    #[test]
    fn the_fingerprint_is_sha_256() {
        let hex = |bytes: &[u8]| sha256(&mut io::Cursor::new(bytes)).unwrap();
        assert_eq!(
            hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hex(&[b'a'; 1_000_000]),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }

    #[test]
    fn a_pack_is_added_and_read_back_and_removed() {
        let folder = Folder::new();
        let pack = add(&folder, &zip(&good())).unwrap();
        assert_eq!(folder.names(), ["orchestra"]);
        assert_eq!(installed(&folder.0), std::slice::from_ref(&pack));
        let flute = &pack.instruments[0];
        assert_eq!(
            (flute.id.as_str(), flute.name.as_str()),
            ("flute", "Flute, plain")
        );
        let zone = &flute.zones[0];
        assert_eq!(
            (zone.key, zone.frames, zone.repeat),
            (60, 100, Some((10, 90)))
        );
        assert_eq!((zone.cents, zone.gain, zone.soft), (-3.5, 1.5, false));
        assert_eq!(
            fs::read(folder.0.join("orchestra/flute/060.ogg")).unwrap(),
            b"sound"
        );
        // Adding it again replaces it.
        add(&folder, &zip(&good())).unwrap();
        assert_eq!(folder.names(), ["orchestra"]);
        remove(&folder.0, "orchestra").unwrap();
        assert!(installed(&folder.0).is_empty() && folder.names().is_empty());
    }

    #[test]
    fn a_damaged_or_half_pack_changes_nothing() {
        let folder = Folder::new();
        add(&folder, &zip(&good())).unwrap();
        let before = installed(&folder.0);
        let whole = zip(&good());
        let mut bad = vec![
            whole[..whole.len() / 2].to_vec(),
            Vec::new(),
            b"PK".to_vec(),
        ];
        let mut flipped = whole.clone();
        let at = flipped.windows(5).position(|w| w == b"sound").unwrap();
        flipped[at] ^= 1;
        bad.push(flipped);
        for name in [
            "../x/060.ogg",
            "/x/060.ogg",
            "a/b/060.ogg",
            "x\\060.ogg",
            "x/.060.ogg",
        ] {
            let mut files = good();
            files.push((name, b"x".to_vec()));
            bad.push(zip(&files));
        }
        // A map that names a file which is not there, and a pack without a map.
        bad.push(zip(&good()[1..]));
        bad.push(zip(&good()[..1]));
        for bad in bad {
            assert_eq!(add(&folder, &bad), Err(PackError::Damaged));
            assert_eq!(installed(&folder.0), before);
            assert_eq!(folder.names(), ["orchestra"]);
        }
        let silent = install(&mut io::Cursor::new(&whole), "orchestra", &folder.0, |_| {
            None
        });
        assert_eq!(silent, Err(PackError::Damaged));
        assert_eq!(installed(&folder.0), before);
    }

    /// Bytes changed or cut at random never get a file out of the folder, and never stop the
    /// program.
    #[test]
    fn a_pack_from_a_stranger_cannot_do_harm() {
        let outer = Folder::new();
        let folder = Folder(outer.0.join("inner"));
        fs::create_dir_all(&folder.0).unwrap();
        let whole = zip(&good());
        let mut seed = 0x2545_F491_4F6C_DD1D_u64;
        let mut random = move |below: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % below as u64) as usize
        };
        for _ in 0..3_000 {
            let mut changed = whole.clone();
            for _ in 0..1 + random(4) {
                let at = random(changed.len());
                changed[at] = random(256) as u8;
            }
            changed.truncate(changed.len() - random(8));
            let _ = add(&folder, &changed);
            assert_eq!(outer.names(), ["inner"]);
        }
    }

    #[test]
    fn a_pack_above_the_limit_is_refused() {
        let mut zip = zip(&good());
        // Says that its first file is huge.
        let at = zip.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
        zip[at + 20..at + 28].copy_from_slice(&[0xF0; 8]);
        assert_eq!(add(&Folder::new(), &zip), Err(PackError::Damaged));
    }

    #[test]
    fn a_disk_that_cannot_be_written_leaves_nothing() {
        let folder = Folder::new();
        let blocked = folder.0.join("file");
        fs::write(&blocked, b"").unwrap();
        let found = install(
            &mut io::Cursor::new(zip(&good())),
            "orchestra",
            &blocked,
            check,
        );
        assert!(matches!(found, Err(PackError::NotKept(_))), "{found:?}");
        assert_eq!(folder.names(), ["file"]);
    }

    /// The lock is free again once this returns.
    fn held(folder: &Path) -> Changes {
        Changes::wait(folder, &AtomicBool::new(false))
            .unwrap()
            .unwrap()
    }

    #[test]
    fn a_second_change_waits_for_the_first_to_finish() {
        let folder = Folder::new();
        add(&folder, &zip(&good())).unwrap();
        let first = held(&folder.0);
        let path = folder.0.clone();
        let adding = thread::spawn(move || {
            install(&mut io::Cursor::new(zip(&good())), "second", &path, check)
        });
        let path = folder.0.clone();
        let removing = thread::spawn(move || remove(&path, "orchestra"));
        thread::sleep(Duration::from_millis(200));
        assert_eq!(folder.names(), ["orchestra"]);
        assert!(!adding.is_finished() && !removing.is_finished());
        drop(first);
        adding.join().unwrap().unwrap();
        removing.join().unwrap().unwrap();
        assert_eq!(folder.names(), ["second"]);
    }

    #[test]
    fn packs_added_at_once_are_both_added_whole() {
        let folder = Folder::new();
        for _ in 0..20 {
            let adding = ["first", "second"].map(|id| {
                let path = folder.0.clone();
                thread::spawn(move || install(&mut io::Cursor::new(zip(&good())), id, &path, check))
            });
            for one in adding {
                one.join().unwrap().unwrap();
            }
            assert_eq!(installed(&folder.0).len(), 2);
            assert_eq!(folder.names(), ["first", "second"]);
        }
    }

    #[test]
    fn a_wait_can_be_given_up() {
        let folder = Folder::new();
        let _first = held(&folder.0);
        let second = Changes::wait(&folder.0, &AtomicBool::new(true)).unwrap();
        assert!(second.is_none());
    }

    #[test]
    fn leftovers_are_cleared_only_when_no_app_is_changing_the_packs() {
        let folder = Folder::new();
        let theirs = [".adding-a", ".download-a.zip", ".old-a", ".packs.json"];
        // A lock file that an app which stopped left behind does not block.
        fs::write(folder.0.join(LOCK), b"").unwrap();
        let busy = held(&folder.0);
        fs::create_dir(folder.0.join(theirs[0])).unwrap();
        for file in &theirs[1..] {
            fs::write(folder.0.join(file), b"half").unwrap();
        }
        clear_leftovers(&folder.0);
        assert_eq!(folder.names(), theirs);
        drop(busy);
        clear_leftovers(&folder.0);
        assert!(folder.names().is_empty());
    }

    #[test]
    fn no_folder_is_made_until_a_pack_is_added() {
        let outer = Folder::new();
        let path = outer.0.join("Packs");
        clear_leftovers(&path);
        assert!(!path.exists());
        let bad = install(&mut io::Cursor::new(b"PK"), "a", &path, check);
        assert!(bad.is_err() && !path.exists());
        let silent = install(&mut io::Cursor::new(zip(&good())), "a", &path, |_| None);
        assert!(silent.is_err() && !path.exists());
        install(&mut io::Cursor::new(zip(&good())), "a", &path, check).unwrap();
        assert_eq!(installed(&path).len(), 1);
    }

    #[test]
    fn removing_what_another_app_removed_is_no_fault() {
        let folder = Folder::new();
        assert!(remove(&folder.0, "orchestra").is_ok());
    }

    #[test]
    fn the_list_of_packs_is_read_and_checked() {
        let hash = "a".repeat(64);
        let text = format!(
            r#"{{"packs":[{{"id":"orchestra","name":"Orchestra","about":"Strings","size":80,
            "version":2,"url":"https://github.com/a/b.zip","sha256":"{hash}","needs":"0.0.0",
            "new":1}}]}}"#
        );
        let list = read_list(text.as_bytes()).unwrap();
        assert_eq!(
            (list[0].id.as_str(), list[0].size, list[0].version),
            ("orchestra", 80, 2)
        );
        assert_eq!(read_list(b"<html>"), None);
        assert_eq!(
            read_list(text.replace("\"orchestra\"", "\"../x\"").as_bytes()),
            None
        );
        assert!(plays("0.0.0", "0.0.0") && plays("0.1.0", "0.2.0") && !plays("0.10.0", "0.9.0"));
    }

    fn own(folder: &Folder, cents: f32) -> Result<Pack, PackError> {
        let zone = OwnZone {
            sound: b"sound".to_vec(),
            key: 61,
            soft: true,
            cents,
            gain: -1.5,
        };
        install_own(&folder.0, "my-1", "Neat upright", "Keys", vec![zone], check)
    }

    #[test]
    fn an_own_instrument_is_updated_and_never_added_twice() {
        let folder = Folder::new();
        own(&folder, 1.0).unwrap();
        let before = stamp(&folder.0);
        assert_eq!(before, stamp(&folder.0));
        own(&folder, 2.5).unwrap();
        assert_ne!(before, stamp(&folder.0));
        let all = installed(&folder.0);
        assert_eq!(all.len(), 1);
        let one = &all[0].instruments[0];
        assert_eq!(
            (one.name.as_str(), one.group.as_str()),
            ("Neat upright", "Keys")
        );
        assert_eq!((one.plays_on, one.release), (Some(false), Some(0.35)));
        let zone = &one.zones[0];
        assert_eq!(
            (zone.key, zone.soft, zone.cents, zone.gain),
            (61, true, 2.5, -1.5)
        );
    }

    #[test]
    fn an_app_that_stops_halfway_leaves_the_earlier_version() {
        let folder = Folder::new();
        own(&folder, 1.0).unwrap();
        // As if it stopped between the two moves.
        fs::rename(folder.0.join("my-1"), folder.0.join(".old-my-1")).unwrap();
        fs::create_dir(folder.0.join(".adding-my-1")).unwrap();
        clear_leftovers(&folder.0);
        assert_eq!(folder.names(), ["my-1"]);
        assert_eq!(installed(&folder.0)[0].instruments[0].zones[0].cents, 1.0);
        // The next version does not delete it first either.
        fs::rename(folder.0.join("my-1"), folder.0.join(".old-my-1")).unwrap();
        let failed = install_own(&folder.0, "my-1", "x", "Keys", Vec::new(), check);
        assert!(failed.is_err());
        own(&folder, 3.0).unwrap();
        assert_eq!(folder.names(), ["my-1"]);
    }

    #[test]
    fn a_removed_pack_is_not_put_back() {
        let folder = Folder::new();
        own(&folder, 1.0).unwrap();
        fs::rename(folder.0.join("my-1"), folder.0.join(".gone-my-1")).unwrap();
        clear_leftovers(&folder.0);
        assert!(folder.names().is_empty());
    }
}
