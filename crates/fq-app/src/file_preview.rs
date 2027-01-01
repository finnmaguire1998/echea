//! Reads the file that someone wants to hear, on a thread of its own.
//!
//! Only the newest choice counts. While Down is held, the files that nobody waits for are
//! not read, and one that is ready late is thrown away.

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant},
};

use fq_devices::sampler;
use fq_engine::sample::SoundData;
use fq_media::Refused;

use crate::{
    file_scan::Wake,
    file_strip::{Picture, picture},
    loader::{other_side, read_file},
};

/// How long reading may take before the panel says so, so that the words do not flash.
const SAY_AFTER: Duration = Duration::from_millis(200);

/// What the file that was chosen is like.
#[derive(Clone)]
pub enum About {
    /// The sound, and the picture of it.
    Ready(SoundData, Picture),
    /// Why it cannot be read.
    Refused(String),
}

struct Current {
    path: PathBuf,
    number: u64,
    since: Instant,
    /// It is to be played once it is ready.
    wanted: bool,
    about: Option<About>,
}

/// The two ends of the thread that reads.
struct Reader {
    jobs: Sender<(u64, PathBuf)>,
    results: Receiver<(u64, About)>,
}

/// The file that was last chosen to be heard.
pub struct Preview {
    current: Option<Current>,
    /// The number of the only job that still matters.
    newest: Arc<AtomicU64>,
    wake: Arc<Mutex<Option<Wake>>>,
    /// `None` until something is chosen.
    reader: Option<Reader>,
}

impl Preview {
    /// Calls what is in `wake` once a file has been read.
    pub fn new(wake: Arc<Mutex<Option<Wake>>>) -> Self {
        Self {
            current: None,
            newest: Arc::default(),
            wake,
            reader: None,
        }
    }

    /// Reads this file, to play it. It takes the place of any other.
    pub fn ask(&mut self, path: PathBuf) {
        // Relaxed: the number only says which work is not needed.
        let number = self.newest.fetch_add(1, Ordering::Relaxed) + 1;
        let sent = self
            .reader()
            .is_some_and(|jobs| jobs.send((number, path.clone())).is_ok());
        let about = (!sent).then(|| About::Refused(Refused::Damaged.to_string()));
        self.current = Some(Current {
            path,
            number,
            since: Instant::now(),
            wanted: true,
            about,
        });
    }

    /// The sound of the file that was last asked for, if it is that file and it is ready.
    pub fn ready(&self, path: &Path) -> Option<SoundData> {
        let current = self
            .current
            .as_ref()
            .filter(|current| current.path == path)?;
        match &current.about {
            Some(About::Ready(data, _)) => Some(data.clone()),
            _ => None,
        }
    }

    /// Whatever is being read must not play.
    pub fn stop(&mut self) {
        if let Some(current) = &mut self.current {
            current.wanted = false;
        }
    }

    /// Forgets the file, such as when another song is opened.
    pub fn forget(&mut self) {
        self.newest.fetch_add(1, Ordering::Relaxed);
        self.current = None;
    }

    pub fn path(&self) -> Option<&Path> {
        self.current.as_ref().map(|current| current.path.as_path())
    }

    pub fn about(&self) -> Option<&About> {
        self.current.as_ref()?.about.as_ref()
    }

    /// Whether a file is still to be read, and played.
    pub fn is_coming(&self) -> bool {
        let current = self.current.as_ref();
        current.is_some_and(|current| current.wanted && current.about.is_none())
    }

    /// Whether reading has taken long enough to say so.
    pub fn is_slow(&self) -> bool {
        let current = self.current.as_ref();
        current.is_some_and(|c| c.about.is_none() && c.since.elapsed() >= SAY_AFTER)
    }

    /// As if the file were still being read, and had been for a second.
    #[cfg(test)]
    pub fn pretend_to_be_reading(&mut self) {
        if let Some(current) = &mut self.current {
            current.about = None;
            current.since = Instant::now() - Duration::from_secs(1);
        }
    }

    /// When [`is_slow`](Self::is_slow) will be true, if a file is being read.
    pub fn slow_in(&self) -> Option<Duration> {
        let current = self.current.as_ref().filter(|c| c.about.is_none())?;
        let time = SAY_AFTER.checked_sub(current.since.elapsed())?;
        (!time.is_zero()).then_some(time)
    }

    /// Takes in what was read. Returns the file and whether to play it, once it arrives.
    pub fn poll(&mut self) -> Option<(PathBuf, bool)> {
        let results = &self.reader.as_ref()?.results;
        let arrived: Vec<_> = results.try_iter().collect();
        let current = self.current.as_mut()?;
        let (_, about) = arrived
            .into_iter()
            .find(|(number, _)| *number == current.number)?;
        current.about = Some(about);
        Some((current.path.clone(), std::mem::take(&mut current.wanted)))
    }

    fn reader(&mut self) -> Option<&Sender<(u64, PathBuf)>> {
        if self.reader.is_none() {
            let (jobs, theirs) = mpsc::channel::<(u64, PathBuf)>();
            let (sender, results) = mpsc::channel();
            let newest = Arc::clone(&self.newest);
            let wake = Arc::clone(&self.wake);
            let work = move || {
                // This ends when the app does.
                while let Ok(mut job) = theirs.recv() {
                    while let Ok(later) = theirs.try_recv() {
                        job = later;
                    }
                    let (number, path) = job;
                    if number != newest.load(Ordering::Relaxed) {
                        continue;
                    }
                    if sender.send((number, read(&path))).is_err() {
                        break;
                    }
                    if let Ok(wake) = wake.lock()
                        && let Some(wake) = &*wake
                    {
                        wake();
                    }
                }
            };
            let name = "fq-preview".into();
            if thread::Builder::new().name(name).spawn(work).is_ok() {
                self.reader = Some(Reader { jobs, results });
            }
        }
        self.reader.as_ref().map(|reader| &reader.jobs)
    }
}

/// Reads a file, as when it is dropped. A fault in what reads it counts as damage.
fn read(path: &Path) -> About {
    let read = || {
        let bytes = read_file(path)?;
        let audio = fq_media::read(&bytes).map_err(|why| why.to_string())?;
        let right = other_side(&audio.left, audio.right);
        let (left, right) = within_full_scale(audio.left, right);
        let data = sampler::prepare(audio.sample_rate, left, right);
        let data = data.ok_or_else(|| Refused::Empty.to_string())?;
        let sides = &data.levels()[0];
        let shape = picture(&sides.left, sides.right.as_deref());
        Ok::<_, String>((data, shape))
    };
    match catch_unwind(AssertUnwindSafe(read)) {
        Ok(Ok((data, picture))) => About::Ready(data, picture),
        Ok(Err(why)) => About::Refused(why),
        Err(_) => About::Refused(Refused::Damaged.to_string()),
    }
}

/// A file that is louder than full scale, which decimal files can be, is turned down to it.
fn within_full_scale(
    mut left: Vec<f32>,
    mut right: Option<Vec<f32>>,
) -> (Vec<f32>, Option<Vec<f32>>) {
    let sides = left.iter().chain(right.iter().flatten());
    let peak = sides.fold(1.0_f32, |peak, sample| {
        if sample.is_finite() {
            peak.max(sample.abs())
        } else {
            peak
        }
    });
    if peak > 1.0 {
        for side in [Some(&mut left), right.as_mut()].into_iter().flatten() {
            side.iter_mut().for_each(|sample| *sample /= peak);
        }
    }
    (left, right)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A WAV with this format tag, this many channels and these bytes of sound.
    fn wav(format: u16, channels: u16, sound: &[u8]) -> Vec<u8> {
        let (rate, bits): (u32, u16) = (8_000, 16);
        let block = channels * bits / 8;
        let mut bytes = b"RIFF".to_vec();
        bytes.extend((36 + sound.len() as u32).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16_u32.to_le_bytes());
        bytes.extend(format.to_le_bytes());
        bytes.extend(channels.to_le_bytes());
        bytes.extend(rate.to_le_bytes());
        bytes.extend((rate * u32::from(block)).to_le_bytes());
        bytes.extend(block.to_le_bytes());
        bytes.extend(bits.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend((sound.len() as u32).to_le_bytes());
        bytes.extend(sound);
        bytes
    }

    #[test]
    fn each_kind_of_refused_file_says_why() {
        let folder = std::env::temp_dir().join(format!("fq-refused-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        for (name, bytes, start) in [
            (
                "unknown.wav",
                b"no sound".to_vec(),
                "Echea cannot read this kind",
            ),
            (
                "unsupported.wav",
                wav(2, 1, &[0; 64]),
                "This sound is stored as",
            ),
            (
                "damaged.wav",
                wav(1, 1, &[0; 64])[..30].to_vec(),
                "This sound file is damaged",
            ),
            ("empty.wav", wav(1, 1, &[]), "There is no sound"),
            (
                "channels.wav",
                wav(1, 6, &[0; 120]),
                "This sound has 6 channels",
            ),
        ] {
            let path = folder.join(name);
            std::fs::write(&path, bytes).unwrap();
            match read(&path) {
                About::Refused(why) => assert!(why.starts_with(start), "{name}: {why}"),
                About::Ready(..) => panic!("{name} was read"),
            }
        }
        // Only its length is set, so it takes no room on the disk.
        let large = folder.join("large.wav");
        let file = std::fs::File::create(&large).unwrap();
        file.set_len(fq_media::MOST_BYTES + 1).unwrap();
        match read(&large) {
            About::Refused(why) => assert!(why.starts_with("This file is too large"), "{why}"),
            About::Ready(..) => panic!("it was read"),
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_file_that_is_the_same_on_both_sides_is_kept_once() {
        let folder = std::env::temp_dir().join(format!("fq-same-sides-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        for (name, frame, is_stereo) in [
            ("same.wav", [0, 16, 0, 16], false),
            ("different.wav", [0, 16, 0, 32], true),
        ] {
            let path = folder.join(name);
            std::fs::write(&path, wav(1, 2, &frame.repeat(16))).unwrap();
            let About::Ready(data, _) = read(&path) else {
                panic!("{name} was not read");
            };
            let levels = data.levels();
            assert!(!levels.is_empty());
            assert!(
                levels
                    .iter()
                    .all(|level| level.right.is_some() == is_stereo),
                "{name}"
            );
        }
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_slow_read_says_so_after_a_moment() {
        let mut preview = Preview::new(Arc::default());
        preview.current = Some(Current {
            path: "slow.wav".into(),
            number: 1,
            since: Instant::now(),
            wanted: true,
            about: None,
        });
        assert!(!preview.is_slow());
        assert!(preview.slow_in().is_some_and(|time| time <= SAY_AFTER));
        preview.current.as_mut().unwrap().since = Instant::now() - SAY_AFTER;
        assert!(preview.is_slow());
        assert_eq!(preview.slow_in(), None);
    }

    #[test]
    fn a_file_that_is_too_loud_is_turned_down_to_full_scale() {
        let (left, right) = within_full_scale(vec![0.5, -4.0, f32::NAN], Some(vec![2.0, 0.0, 1.0]));
        assert_eq!(&left[..2], [0.125, -1.0]);
        assert_eq!(right, Some(vec![0.5, 0.0, 0.25]));
        let quiet = within_full_scale(vec![0.5, -1.0], None);
        assert_eq!(quiet, (vec![0.5, -1.0], None));
    }
}
