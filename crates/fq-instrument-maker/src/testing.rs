//! Sounds and files that tests make. Nothing here is a real recording.

use std::{
    collections::VecDeque,
    fs,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use fq_platform::{
    audio::{RenderFn, StreamConfig},
    control::{ControlEvent, MakeRender},
};

use crate::{instrument::Item, player::Output};

/// The render function of a pretend device, while it is open.
pub type Device = Arc<Mutex<Option<RenderFn>>>;

/// A sound device that opens at once, and that a test renders by hand.
#[derive(Default)]
pub struct Pretend {
    device: Device,
    events: VecDeque<ControlEvent>,
}

impl Pretend {
    pub fn new() -> (Self, Device) {
        let output = Self::default();
        let device = Arc::clone(&output.device);
        (output, device)
    }
}

impl Output for Pretend {
    fn start(&mut self, config: StreamConfig, mut render: MakeRender) {
        *self.device.lock().unwrap() = Some(render(config));
        self.events.push_back(ControlEvent::Ready(config));
    }

    fn stop(&mut self) {
        *self.device.lock().unwrap() = None;
    }

    fn next_event(&mut self) -> Option<ControlEvent> {
        self.events.pop_front()
    }

    fn shutdown(&mut self) {}
}

const RATE: u32 = 48_000;

/// A tone at this key, this many seconds long.
pub fn sine(key: u8, seconds: f32) -> Vec<f32> {
    tone(key, seconds, 0.5)
}

pub fn tone(key: u8, seconds: f32, level: f32) -> Vec<f32> {
    let hertz = 440.0 * 2.0_f32.powf((f32::from(key) - 69.0) / 12.0);
    let step = std::f32::consts::TAU * hertz / RATE as f32;
    let frames = (seconds * RATE as f32) as usize;
    (0..frames)
        .map(|i| level * (i as f32 * step).sin())
        .collect()
}

/// A WAV file with one channel at 48,000 samples a second.
pub fn wav(samples: &[f32]) -> Vec<u8> {
    let data = samples.len() as u32 * 2;
    let mut file = b"RIFF".to_vec();
    file.extend((36 + data).to_le_bytes());
    file.extend(b"WAVEfmt ");
    file.extend(16_u32.to_le_bytes());
    for half in [1_u16, 1] {
        file.extend(half.to_le_bytes());
    }
    file.extend(RATE.to_le_bytes());
    file.extend((RATE * 2).to_le_bytes());
    for half in [2_u16, 16] {
        file.extend(half.to_le_bytes());
    }
    file.extend(b"data");
    file.extend(data.to_le_bytes());
    for sample in samples {
        file.extend(((sample * 32_767.0) as i16).to_le_bytes());
    }
    file
}

/// A recording of a tone, as if it had been read from a file of this name.
pub fn item(id: u64, name: &str, key: u8, level: f32) -> Arc<Item> {
    let samples = tone(key, 0.5, level);
    let audio = fq_media::read(&wav(&samples)).unwrap();
    let heard = fq_maker::hear(&audio).unwrap();
    let frames = audio.left.len() as u64;
    let sound = fq_devices::recorded::prepare(RATE, audio.left, None, None).unwrap();
    Arc::new(Item {
        id,
        name: name.into(),
        named: fq_maker::Named::read(name),
        heard,
        sound,
        sample_rate: RATE,
        frames,
        picture: vec![0.5; 64],
    })
}

/// An empty folder that is removed again.
pub struct Folder(PathBuf);

impl Folder {
    pub fn new(name: &str) -> Self {
        let name = format!("fq-maker-app-{name}-{}", std::process::id());
        let path = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    pub fn path(&self) -> PathBuf {
        self.0.clone()
    }

    pub fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        path
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
