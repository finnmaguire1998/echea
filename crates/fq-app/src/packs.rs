//! Packs of recorded instruments: what is added, what can be fetched, and the window that
//! shows both.
//!
//! The folder is shared by every app of the suite, and holds one folder for each pack.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver},
    },
    thread,
};

use fq_devices::presets::{Category, PresetId};
use fq_format::pack::{self, Changes, Listed, Pack, PackError};
use fq_model::{Recorded, Recording, SoundFile, Track};
use fq_platform::download::{self, DownloadError};

use crate::awake::{self, Keeper};
use crate::{drop::short, instruments::Item, song_sounds::Origin};

/// The list of packs, which is kept beside them.
const LIST_ADDRESS: &str =
    "https://github.com/finnmaguire1998/echea-sounds/releases/download/packs-1/packs.json";
/// The most instruments whose numbers have this bit come from packs.
const FROM_A_PACK: u32 = 1 << 31;
/// What a recorded instrument's two words are, unless its map says.
const RECORDED: &str = "Recorded";
/// What every recorded instrument is also found by.
const ALSO: &str = "recorded instrument";
/// And every texture, in the list of sounds and in "Find".
const TEXTURE_ALSO: &str = "recorded instrument preset texture textures ambient atmosphere rain";

pub const NEEDS_CONNECTION: &str = "The list of packs needs a connection to the internet.";
pub const NOT_AVAILABLE: &str = "Not available yet.";
pub const NOT_A_PACK: &str = "This is not a whole sound pack. Nothing changed.";
pub const WRONG_FILE: &str = "What arrived was not the right file, so it was thrown away.";
pub const LOST: &str = "The connection was lost. Nothing was added.";
pub const FULL_DISK: &str = "The disk is full. Nothing was added.";
pub const NO_FOLDER: &str = "There is nowhere to keep sound packs.";

/// The packs that are known without a list, in the order that they show, with their names
/// and the first of their instruments, which tells a dropped file apart.
const KNOWN: [(&str, &str, &str); 5] = [
    ("orchestra", "Orchestra", "violins-long"),
    ("pianos-and-organs", "Pianos and organs", "grand-bright"),
    ("guitars-and-basses", "Guitars and basses", "guitar-nylon"),
    ("classic-synths", "Classic synths", "mini-bass"),
    ("textures", "Textures", "long-tide"),
];

/// The whole sections of the orchestra. Each plays a part of the keyboard with one of the
/// instruments, from the lowest up.
const SECTIONS: [(&str, &str, [&str; 4], [u8; 4]); 6] = [
    (
        "Whole string section, long",
        "Strings",
        ["bass-long", "cellos-long", "violas-long", "violins-long"],
        [40, 54, 66, 127],
    ),
    (
        "Whole string section, short",
        "Strings",
        [
            "bass-short",
            "cellos-short",
            "violas-short",
            "violins-short",
        ],
        [40, 54, 66, 127],
    ),
    (
        "Whole string section, plucked",
        "Strings",
        [
            "bass-plucked",
            "cellos-plucked",
            "violas-plucked",
            "violins-plucked",
        ],
        [40, 54, 66, 127],
    ),
    (
        "Whole string section, trembling",
        "Strings",
        ["bass-trem", "cellos-trem", "violas-trem", "violins-trem"],
        [40, 54, 66, 127],
    ),
    (
        "Whole brass section, long",
        "Brass",
        ["tuba-long", "trombone-long", "horn-long", "trumpet-long"],
        [40, 52, 65, 127],
    ),
    (
        "Whole brass section, short",
        "Brass",
        [
            "tuba-short",
            "trombone-short",
            "horn-short",
            "trumpet-short",
        ],
        [40, 52, 65, 127],
    ),
];

/// Whether notes play to their end, and how long one fades in seconds, for the instruments
/// of the first packs, whose maps do not say.
fn manner(id: &str) -> (bool, f32) {
    let ring = [
        "harp-concert",
        "harp-folk",
        "timpani",
        "marimba",
        "xylophone",
        "glockenspiel",
        "tubular",
    ];
    let short = (id.ends_with("-short") || id.ends_with("-plucked")) && id != "bass-plucked";
    let release = match id {
        "harp-concert" | "harp-folk" => 1.2,
        "timpani" | "tubular" => 2.0,
        "glockenspiel" => 1.5,
        "church-full" | "church-quiet" => 0.9,
        "timpani-roll" | "marimba" | "vibes-soft" | "vibes-bright" => 0.8,
        "xylophone" => 0.6,
        "chamber-full" | "chamber-flute" => 0.4,
        "harpsichord" | "harpsichord-lute" | "guitar-drive" | "guitar-heavy" | "ebass-finger"
        | "ebass-pick" => 0.15,
        "organ-mellow" | "organ-gospel" | "organ-knock" => 0.05,
        // The classic synths: pads and strings fade slowly, and basses fast.
        "solina" | "polysix" | "juno-pad" | "jupiter-pad" | "d50-pad" | "p5-pad" | "ob-strings"
        | "ppg-pad" => 0.875,
        "mini-bass" | "taurus" | "2600-bass" | "ms20-bass" | "303-saw" | "303-square"
        | "101-bass" | "juno-bass" | "dx-bass" => 0.175,
        _ if short => 0.4,
        _ => 0.35,
    };
    (short || ring.contains(&id), release)
}

fn group_of(id: &str, group: &str) -> Category {
    if id.starts_with("ebass-") {
        return Category::Bass;
    }
    match group {
        "Bass" => Category::Bass,
        "Keys" | "Pianos" => Category::Keys,
        "Organ" | "Organs" => Category::Organ,
        "Guitar" | "Guitars" => Category::Guitar,
        "Lead" => Category::Lead,
        "Pad" => Category::Pad,
        "Strings" => Category::Strings,
        "Brass" => Category::Brass,
        "Woodwind" => Category::Woodwind,
        "Pluck" => Category::Pluck,
        "Bells" | "Mallets and bells" => Category::Bells,
        "Texture" => Category::Texture,
        _ => Category::Effects,
    }
}

/// Songs keep an instrument's name, so its number comes from that.
pub fn id_of(name: &str) -> PresetId {
    let hash = name.bytes().fold(0x811C_9DC5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    PresetId(hash | FROM_A_PACK)
}

/// Keeps one copy of each name for as long as the app runs.
fn keep(text: &str) -> &'static str {
    static KEPT: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(found) = kept.get(text) {
        return found;
    }
    let new: &'static str = Box::leak(text.into());
    kept.insert(new);
    new
}

/// Every instrument from a pack that this run has seen, for the box that finds actions.
static SEEN: Mutex<BTreeMap<u32, Item>> = Mutex::new(BTreeMap::new());

pub fn seen(id: PresetId) -> Option<Item> {
    let seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
    seen.get(&id.0).copied()
}

/// One instrument that can be used.
pub struct Playable {
    pub item: Item,
    /// Its recordings, whose `sound.file` is empty until the song has a copy.
    recordings: Vec<(PathBuf, Recording)>,
    /// In milliseconds.
    pub release_ms: f32,
}

impl Playable {
    /// The files to copy into the song, in the order of [`recorded`](Self::recorded).
    pub fn files(&self) -> Vec<PathBuf> {
        self.recordings
            .iter()
            .map(|(path, _)| path.clone())
            .collect()
    }

    /// The instrument, once the song has the files under these names.
    pub fn recorded(&self, files: Vec<String>) -> Recorded {
        let recordings = self.recordings.iter().zip(files);
        let recordings = recordings.map(|((_, recording), file)| {
            let mut recording = recording.clone();
            recording.sound.file = file;
            recording
        });
        Recorded {
            name: self.item.name.into(),
            recordings: recordings.collect(),
        }
    }
}

fn recordings_of(
    folder: &Path,
    instrument: &pack::Instrument,
    keys: (u8, u8),
    plays_on: bool,
) -> impl Iterator<Item = (PathBuf, Recording)> {
    let inner = folder.join(&instrument.id);
    instrument.zones.iter().filter_map(move |zone| {
        let recording = Recording {
            sound: SoundFile {
                file: String::new(),
                name: format!("{} {}", instrument.id, zone.file),
                sample_rate: zone.sample_rate,
                frames: zone.frames,
            },
            key: zone.key,
            keys,
            soft: zone.soft,
            cents: zone.cents,
            gain_db: zone.gain,
            // A sound that plays to its end has no loop.
            repeat: zone.repeat.filter(|_| !plays_on),
            plays_on,
        };
        // One that the song would refuse is left out.
        let mut named = recording.clone();
        named.sound.file = "0000000000000000.ogg".into();
        (named.is_good() && pack::is_good_name(&zone.file))
            .then(|| (inner.join(&zone.file), recording))
    })
}

/// Only those that some key of the range would take: the nearest one, played softly and
/// loudly. A section would else hold much that can never be heard.
fn heard(
    all: Vec<(PathBuf, Recording)>,
    (low, top): (u8, u8),
) -> impl Iterator<Item = (PathBuf, Recording)> {
    let mut used = BTreeSet::new();
    for soft in [false, true] {
        for key in low..=top {
            let far = |(_, (_, one)): &(usize, &(PathBuf, Recording))| {
                (one.key.abs_diff(key), one.key < key)
            };
            let of_this = all
                .iter()
                .enumerate()
                .filter(|(_, (_, one))| one.soft == soft);
            used.extend(of_this.min_by_key(far).map(|(place, _)| place));
        }
    }
    let all = all.into_iter().enumerate();
    all.filter_map(move |(place, one)| used.contains(&place).then_some(one))
}

fn playable(
    name: &str,
    category: Category,
    about: &str,
    release: f32,
    recordings: Vec<(PathBuf, Recording)>,
) -> Option<Playable> {
    let named = SoundFile::is_good_name(name);
    let few = (1..=Recorded::MOST).contains(&recordings.len());
    (named && few).then(|| {
        let item = Item {
            kind: Track::RECORDED,
            id: id_of(name),
            name: keep(name),
            category,
            about: keep(about),
            also: match category {
                Category::Texture => TEXTURE_ALSO,
                _ => ALSO,
            },
        };
        let mut seen = SEEN.lock().unwrap_or_else(PoisonError::into_inner);
        seen.insert(item.id.0, item);
        Playable {
            item,
            recordings,
            release_ms: (release * 1_000.0).clamp(5.0, 5_000.0),
        }
    })
}

/// Every instrument of these packs, which are in `folder`.
fn instruments(folder: &Path, packs: &[Pack]) -> Vec<Playable> {
    let place = |pack: &&Pack| {
        let known = KNOWN.iter().position(|(id, _, _)| *id == pack.id);
        (known.unwrap_or(KNOWN.len()), pack.id.clone())
    };
    let mut packs: Vec<_> = packs.iter().collect();
    packs.sort_by_key(place);
    let mut all = Vec::new();
    for pack in packs {
        let inner = folder.join(&pack.id);
        let find = |id: &str| pack.instruments.iter().find(|one| one.id == id);
        for (name, group, members, tops) in SECTIONS {
            if !members.iter().all(|id| find(id).is_some()) {
                continue;
            }
            let mut recordings = Vec::new();
            let (mut low, mut release) = (0, 0.0_f32);
            for (member, top) in members.iter().zip(tops) {
                let Some(member) = find(member) else { continue };
                let (on, fade) = manner(&member.id);
                release = release.max(fade);
                let all = recordings_of(&inner, member, (low, top), on).collect();
                recordings.extend(heard(all, (low, top)));
                low = top.saturating_add(1).min(127);
            }
            let category = group_of("", group);
            all.extend(playable(name, category, RECORDED, release, recordings));
        }
        for one in &pack.instruments {
            let (on, fade) = manner(&one.id);
            let plays_on = one.plays_on.unwrap_or(on);
            let recordings = recordings_of(&inner, one, (0, 127), plays_on).collect();
            let category = group_of(&one.id, &one.group);
            let about = one.about.as_deref().unwrap_or(RECORDED);
            let release = one.release.unwrap_or(fade);
            all.extend(playable(&one.name, category, about, release, recordings));
        }
    }
    all
}

/// Fetches files.
pub trait Fetch: Send + Sync {
    fn fetch(
        &self,
        url: &str,
        to: &Path,
        progress: &AtomicU64,
        cancel: &AtomicBool,
    ) -> Result<(), DownloadError>;
}

/// From GitHub, and nowhere else.
pub struct Github;

impl Fetch for Github {
    fn fetch(
        &self,
        url: &str,
        to: &Path,
        progress: &AtomicU64,
        cancel: &AtomicBool,
    ) -> Result<(), DownloadError> {
        download::download(url, to, download::is_github, progress, cancel)
    }
}

/// What a recording is, if it can be read.
fn check(bytes: &[u8]) -> Option<(u32, u64)> {
    let audio = fq_media::read(bytes).ok()?;
    let frames = audio.left.len() as u64;
    (frames > 0 && audio.sample_rate > 0).then_some((audio.sample_rate, frames))
}

fn why_not_kept(kind: std::io::ErrorKind) -> String {
    match kind {
        std::io::ErrorKind::StorageFull => FULL_DISK.into(),
        kind => format!("The pack could not be saved: {kind}. Nothing was added."),
    }
}

/// Adds a pack file. `id` is what the list calls it, if it came from there.
fn add_file(path: &Path, id: Option<&str>, changes: &Changes) -> Result<(), String> {
    let mut file = File::open(path).map_err(|_| NOT_A_PACK.to_owned())?;
    let id = id.map(str::to_owned).unwrap_or_else(|| {
        if let Some(own) = pack::own_id(&mut file) {
            return own;
        }
        let ids = pack::instrument_ids(&mut file).unwrap_or_default();
        let known = KNOWN
            .iter()
            .find(|(_, _, first)| ids.iter().any(|id| id == first));
        let stem = || {
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            let stem: String = stem
                .chars()
                .filter(char::is_ascii_alphanumeric)
                .take(100)
                .collect();
            if stem.is_empty() {
                "pack".into()
            } else {
                stem.to_lowercase()
            }
        };
        known.map_or_else(stem, |(id, _, _)| (*id).to_owned())
    });
    let added = changes.install(&mut file, &id, check);
    added.map(drop).map_err(|error| match error {
        PackError::Damaged => NOT_A_PACK.into(),
        PackError::NotKept(kind) => why_not_kept(kind),
    })
}

/// Adds a file that someone chose or dropped.
fn open(path: &Path, folder: &Path) -> Result<(), String> {
    // Nothing is made or waited for if it is plainly no pack.
    let file = File::open(path).ok();
    if file
        .and_then(|mut file| pack::instrument_ids(&mut file))
        .is_none()
    {
        return Err(NOT_A_PACK.into());
    }
    match Changes::wait(folder, &AtomicBool::new(false)) {
        Ok(Some(changes)) => add_file(path, None, &changes),
        Ok(None) => Ok(()),
        Err(error) => Err(why_not_kept(error.kind())),
    }
}

/// What a pack is being done to.
enum Work {
    /// Fetch it from the list.
    Get(Listed),
    /// Add a file that someone chose or dropped.
    Open(PathBuf),
    Remove(String),
}

struct Running {
    /// Of the pack, if it is known.
    id: Option<String>,
    size: u64,
    progress: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
    /// Whether it has arrived and is being unpacked.
    adding: Arc<AtomicBool>,
    done: Receiver<Result<(), String>>,
}

enum List {
    Unasked,
    Asking(Receiver<Result<Vec<Listed>, &'static str>>),
    Got(Vec<Listed>),
    Failed(&'static str),
}

/// What a button of a pack's row does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    /// Also "Update".
    Get,
    Cancel,
    /// Asks first.
    Remove,
    /// The answer to that.
    Removed,
    Keep,
}

/// One pack, as the window shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    pub name: String,
    pub detail: String,
    pub status: String,
    pub buttons: Vec<(Act, &'static str)>,
}

/// The packs that are added, the list of those that can be, and the one being worked on.
pub struct Library {
    folder: Option<PathBuf>,
    /// The packs as they were when they were last read.
    stamp: pack::Stamp,
    fetch: Arc<dyn Fetch>,
    packs: Vec<Pack>,
    pub instruments: Vec<Playable>,
    list: List,
    running: Option<Running>,
    /// Files to add after the one being added.
    waiting: Vec<Work>,
    /// The pack whose removal is being asked about.
    removing: Option<String>,
    /// Why the last thing did not work.
    pub message: String,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Library {
    pub fn new() -> Self {
        Self {
            folder: None,
            stamp: pack::Stamp::default(),
            fetch: Arc::new(Github),
            packs: Vec::new(),
            instruments: Vec::new(),
            list: List::Unasked,
            running: None,
            waiting: Vec::new(),
            removing: None,
            message: String::new(),
            wake: Arc::new(|| {}),
        }
    }

    pub fn set_waker(&mut self, wake: Arc<dyn Fn() + Send + Sync>) {
        self.wake = wake;
    }

    #[cfg(test)]
    pub fn set_fetch(&mut self, fetch: Arc<dyn Fetch>) {
        self.fetch = fetch;
    }

    /// Where packs are kept. Reads what is there.
    pub fn open(&mut self, folder: &Path) {
        self.folder = Some(folder.to_owned());
        // What a crash left behind.
        pack::clear_leftovers(folder);
        self.read();
    }

    fn read(&mut self) {
        let Some(folder) = &self.folder else { return };
        // Before reading, so that a change in the meantime is seen the next time.
        self.stamp = pack::stamp(folder);
        self.packs = pack::installed(folder);
        self.instruments = instruments(folder, &self.packs);
    }

    /// Reads the packs again if another app has changed them. Returns whether it did.
    pub fn look_again(&mut self) -> bool {
        // Its own work reads them when it is done.
        let (Some(folder), None) = (&self.folder, &self.running) else {
            return false;
        };
        pack::clear_leftovers(folder);
        let changed = pack::stamp(folder) != self.stamp;
        if changed {
            self.read();
        }
        changed
    }

    pub fn items(&self) -> Vec<Item> {
        self.instruments.iter().map(|one| one.item).collect()
    }

    pub fn find(&self, id: PresetId) -> Option<&Playable> {
        self.instruments.iter().find(|one| one.item.id == id)
    }

    /// Fetches the list again. It sends nothing but the address.
    pub fn ask_for_list(&mut self) {
        self.message.clear();
        self.removing = None;
        let (Some(_), false) = (&self.folder, matches!(self.list, List::Asking(_))) else {
            return;
        };
        let (sender, result) = mpsc::channel();
        let (fetch, wake) = (self.fetch.clone(), self.wake.clone());
        // Not into the folder of packs, which is only made when a pack is added.
        static ASKED: AtomicU64 = AtomicU64::new(0);
        let number = ASKED.fetch_add(1, Ordering::Relaxed);
        let name = format!("echea-packs-{}-{number}.json", std::process::id());
        let to = std::env::temp_dir().join(name);
        let work = move || {
            let (progress, cancel) = (AtomicU64::new(0), AtomicBool::new(false));
            let fetched = fetch.fetch(LIST_ADDRESS, &to, &progress, &cancel);
            let found = fetched
                .map_err(|error| match error {
                    DownloadError::NotFound => NOT_AVAILABLE,
                    _ => NEEDS_CONNECTION,
                })
                .and_then(|()| {
                    let list = fs::read(&to).ok().and_then(|bytes| pack::read_list(&bytes));
                    list.ok_or(NOT_AVAILABLE)
                });
            let _ = fs::remove_file(&to);
            let _ = sender.send(found);
            wake();
        };
        self.list = match thread::Builder::new().name("fq-packs".into()).spawn(work) {
            Ok(_) => List::Asking(result),
            Err(_) => List::Failed(NEEDS_CONNECTION),
        };
    }

    fn listed(&self) -> &[Listed] {
        match &self.list {
            List::Got(list) => list,
            _ => &[],
        }
    }

    pub fn press(&mut self, id: &str, act: Act) {
        match act {
            Act::Get => {
                let listed = self.listed().iter().find(|one| one.id == id);
                if let Some(listed) = listed.cloned() {
                    self.start(Work::Get(listed));
                }
            }
            Act::Cancel => {
                if let Some(running) = &self.running {
                    running.cancel.store(true, Ordering::Relaxed);
                }
            }
            Act::Remove => self.removing = Some(id.to_owned()),
            Act::Keep => self.removing = None,
            Act::Removed => {
                self.removing = None;
                self.start(Work::Remove(id.to_owned()));
            }
        }
    }

    /// Adds a pack file that someone chose or dropped.
    pub fn add(&mut self, path: PathBuf) {
        self.start(Work::Open(path));
    }

    pub fn is_busy(&self) -> bool {
        self.running.is_some() || matches!(self.list, List::Asking(_))
    }

    fn start(&mut self, work: Work) {
        if self.running.is_some() {
            // Files wait for their turn. The buttons do not show meanwhile.
            if matches!(work, Work::Open(_)) {
                self.waiting.push(work);
            }
            return;
        }
        self.message.clear();
        let Some(folder) = self.folder.clone() else {
            self.message = NO_FOLDER.into();
            return;
        };
        let (sender, done) = mpsc::channel();
        let progress = Arc::new(AtomicU64::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let adding = Arc::new(AtomicBool::new(!matches!(work, Work::Get(_))));
        let (id, size) = match &work {
            Work::Get(listed) => (Some(listed.id.clone()), listed.size),
            Work::Open(_) => (None, 0),
            Work::Remove(id) => (Some(id.clone()), 0),
        };
        let (fetch, wake) = (self.fetch.clone(), self.wake.clone());
        let (theirs, stop, unpacks) = (progress.clone(), cancel.clone(), adding.clone());
        let keeper = Keeper::current();
        let job = move || {
            // Only a download takes long enough to sleep in. The Mac is let go before anyone
            // hears that it is done.
            let result = {
                let _awake =
                    matches!(work, Work::Get(_)).then(|| keeper.hold(awake::Work::Download));
                match work {
                    Work::Get(listed) => get(&*fetch, &listed, &folder, &theirs, &stop, &unpacks),
                    Work::Open(path) => open(&path, &folder),
                    Work::Remove(id) => pack::remove(&folder, &id)
                        .map_err(|error| format!("It could not be removed: {error}.")),
                }
            };
            let _ = sender.send(result);
            wake();
        };
        match thread::Builder::new().name("fq-packs".into()).spawn(job) {
            Ok(_) => {
                self.running = Some(Running {
                    id,
                    size,
                    progress,
                    cancel,
                    adding,
                    done,
                });
            }
            Err(error) => self.message = why_not_kept(error.kind()),
        }
    }

    /// Takes in what has happened. Returns whether the instruments changed.
    pub fn poll(&mut self) -> bool {
        if let List::Asking(result) = &self.list
            && let Ok(found) = result.try_recv()
        {
            self.list = match found {
                Ok(list) => List::Got(list),
                Err(why) => List::Failed(why),
            };
        }
        let Some(running) = &self.running else {
            return false;
        };
        let result = match running.done.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => Err(NOT_A_PACK.into()),
        };
        self.running = None;
        if let Err(why) = result {
            self.message = why;
        }
        self.read();
        if !self.waiting.is_empty() {
            let next = self.waiting.remove(0);
            let message = std::mem::take(&mut self.message);
            self.start(next);
            self.message = message;
        }
        true
    }

    /// The pack that a recorded instrument came from: one whose recordings include all of its
    /// own. A whole section is made of several instruments of one pack.
    pub fn origin(&self, recorded: &Recorded) -> Option<Origin> {
        let mark =
            |key: u8, cents: f32, rate: u32, frames: u64| (key, cents.to_bits(), rate, frames);
        let pack = self.packs.iter().find(|pack| {
            let zones = pack.instruments.iter().flat_map(|one| &one.zones);
            let there: BTreeSet<_> = zones
                .map(|z| mark(z.key, z.cents, z.sample_rate, z.frames))
                .collect();
            recorded.recordings.iter().all(|one| {
                let sound = &one.sound;
                there.contains(&mark(one.key, one.cents, sound.sample_rate, sound.frames))
            })
        })?;
        let known = KNOWN.iter().find(|(known, _, _)| *known == pack.id);
        let name = pack.name.as_deref();
        let name = name.or(known.map(|(_, name, _)| *name)).unwrap_or(&pack.id);
        Some(Origin {
            pack: name.to_owned(),
            licence: pack.licence.clone(),
        })
    }

    /// The line under the packs.
    pub fn note(&self) -> String {
        match &self.list {
            _ if self.folder.is_none() => NO_FOLDER.into(),
            _ if !self.message.is_empty() => self.message.clone(),
            List::Failed(why) => (*why).into(),
            List::Asking(_) => "Looking for packs…".into(),
            _ => String::new(),
        }
    }

    pub fn rows(&self) -> Vec<Row> {
        let ids: BTreeSet<&str> = (self.listed().iter().map(|one| one.id.as_str()))
            .chain(self.packs.iter().map(|one| one.id.as_str()))
            .collect();
        // What someone made with the instrument maker is changed and removed there.
        let mut ids: Vec<_> = ids
            .into_iter()
            .filter(|id| !id.starts_with(pack::OWN))
            .collect();
        ids.sort_by_key(|id| {
            let known = KNOWN.iter().position(|(known, _, _)| known == id);
            (known.unwrap_or(KNOWN.len()), *id)
        });
        ids.into_iter().map(|id| self.row(id)).collect()
    }

    fn row(&self, id: &str) -> Row {
        let listed = self.listed().iter().find(|one| one.id == id);
        let added = self.packs.iter().find(|one| one.id == id);
        let known = KNOWN.iter().find(|(known, _, _)| *known == id);
        let name = listed.map(|one| one.name.as_str());
        let name = short(name.or(known.map(|(_, name, _)| *name)).unwrap_or(id));
        let detail = listed.map_or_else(
            || {
                added.map_or_else(String::new, |pack| {
                    format!("{} instruments", pack.instruments.len())
                })
            },
            |one| format!("{} · {} MB", short_about(&one.about), megabytes(one.size)),
        );
        let (mut status, mut buttons) = (String::new(), Vec::new());
        let running = self.running.as_ref();
        if let Some(running) = running.filter(|running| running.id.as_deref() == Some(id)) {
            if running.adding.load(Ordering::Relaxed) {
                status = "Working…".into();
            } else {
                let got = running.progress.load(Ordering::Relaxed);
                let percent = (got.saturating_mul(100) / running.size.max(1)).min(99);
                status = format!("Downloading, {percent}%");
                buttons.push((Act::Cancel, "Cancel"));
            }
        } else if self.removing.as_deref() == Some(id) {
            status = "Songs keep the instruments they use.".into();
            buttons.extend([(Act::Removed, "Remove"), (Act::Keep, "Keep")]);
        } else {
            let idle = running.is_none();
            let newer = listed.filter(|one| {
                added.is_none_or(|pack| !pack.sha256.eq_ignore_ascii_case(&one.sha256))
            });
            if added.is_some() {
                status = "Added".into();
            }
            if let Some(newer) = newer {
                if !pack::plays(&newer.needs, env!("CARGO_PKG_VERSION")) {
                    status = "Needs a newer version of the app".into();
                } else if idle {
                    let word = if added.is_some() { "Update" } else { "Get" };
                    buttons.push((Act::Get, word));
                }
            }
            if added.is_some() && idle {
                buttons.push((Act::Remove, "Remove"));
            }
        }
        Row {
            id: id.to_owned(),
            name,
            detail,
            status,
            buttons,
        }
    }
}

fn short_about(about: &str) -> String {
    about
        .chars()
        .filter(|c| !c.is_control())
        .take(200)
        .collect()
}

/// As the ticket and the shop windows count them, rounded to the nearest.
fn megabytes(bytes: u64) -> u64 {
    (bytes + 500_000) / 1_000_000
}

fn get(
    fetch: &dyn Fetch,
    listed: &Listed,
    folder: &Path,
    progress: &AtomicU64,
    cancel: &AtomicBool,
    adding: &AtomicBool,
) -> Result<(), String> {
    // Held from the start, so that no other app clears the half that has arrived.
    let changes = Changes::wait(folder, cancel).map_err(|error| why_not_kept(error.kind()))?;
    let Some(changes) = changes else {
        return Ok(());
    };
    let to = folder.join(format!(".download-{}.zip", listed.id));
    let _ = fs::remove_file(&to);
    let result = match fetch.fetch(&listed.url, &to, progress, cancel) {
        Ok(()) => {
            adding.store(true, Ordering::Relaxed);
            let hash = File::open(&to).and_then(|mut file| pack::sha256(&mut file));
            match hash {
                Ok(hash) if hash.eq_ignore_ascii_case(&listed.sha256) => {
                    add_file(&to, Some(&listed.id), &changes)
                }
                _ => Err(WRONG_FILE.into()),
            }
        }
        Err(DownloadError::Cancelled) => Ok(()),
        Err(DownloadError::NotFound | DownloadError::Refused) => Err(NOT_AVAILABLE.into()),
        Err(DownloadError::Offline) => Err(LOST.into()),
        Err(DownloadError::NotKept(kind)) => Err(why_not_kept(kind)),
    };
    let _ = fs::remove_file(to);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_texture_goes_to_textures_and_the_other_groups_stay() {
        for (id, group, category) in [
            ("wet-window", "Texture", Category::Texture),
            ("long-tide", "Pad", Category::Pad),
            ("siren", "Effects", Category::Effects),
            ("riser", "Something new", Category::Effects),
            ("ebass-finger", "Guitar", Category::Bass),
            ("harp-folk", "Pluck", Category::Pluck),
        ] {
            assert_eq!(group_of(id, group), category, "{id} {group}");
        }
    }
}
