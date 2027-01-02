//! Sounds, files and a pretend sound device that tests make. Nothing here is a real song.

use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    collections::VecDeque,
    f32::consts::TAU,
    fs,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use fq_platform::{
    audio::{RenderFn, StreamConfig},
    control::{ControlEvent, MakeRender},
};

use crate::{player::Output, sound::Sound};

thread_local! {
    static MEMORY_USES: Cell<usize> = const { Cell::new(0) };
}

/// Counts, for each thread, how often it takes or frees memory.
struct Counting;

// SAFETY: Every call goes to the system's allocator, which keeps the rules.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        MEMORY_USES.set(MEMORY_USES.get() + 1);
        // SAFETY: The caller keeps the rules of `alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        MEMORY_USES.set(MEMORY_USES.get() + 1);
        // SAFETY: The caller keeps the rules of `dealloc`.
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// How often this thread has taken or freed memory.
pub fn memory_uses() -> usize {
    MEMORY_USES.get()
}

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

/// Renders this many samples from the device, in blocks of 256, and gives back both sides.
pub fn play(device: &Device, frames: usize) -> [Vec<f32>; 2] {
    let mut out = [vec![0.0; frames], vec![0.0; frames]];
    let mut device = device.lock().unwrap();
    let render = device.as_mut().expect("the device is open");
    let [left, right] = &mut out;
    for (left, right) in left.chunks_mut(256).zip(right.chunks_mut(256)) {
        render(left, right, 0);
    }
    out
}

/// A tone that is not the same on both sides.
pub fn song(hertz: f32, level: f32, seconds: f32) -> Sound {
    let frames = (seconds * 48_000.0) as usize;
    let side = |hertz: f32| {
        (0..frames)
            .map(|i| level * (TAU * hertz * i as f32 / 48_000.0).sin())
            .collect()
    };
    Sound {
        left: side(hertz),
        right: side(hertz * 1.5),
    }
}

/// A 16-bit WAV file of both sides.
pub fn wav(sound: &Sound, rate: u32) -> Vec<u8> {
    let data = sound.frames() as u32 * 4;
    let mut file = b"RIFF".to_vec();
    file.extend((36 + data).to_le_bytes());
    file.extend(b"WAVEfmt ");
    file.extend(16_u32.to_le_bytes());
    for half in [1_u16, 2] {
        file.extend(half.to_le_bytes());
    }
    file.extend(rate.to_le_bytes());
    file.extend((rate * 4).to_le_bytes());
    for half in [4_u16, 16] {
        file.extend(half.to_le_bytes());
    }
    file.extend(b"data");
    file.extend(data.to_le_bytes());
    for (left, right) in sound.left.iter().zip(&sound.right) {
        for sample in [left, right] {
            file.extend(((sample * 32_767.0) as i16).to_le_bytes());
        }
    }
    file
}

/// An empty folder that is removed again.
pub struct Folder(PathBuf);

impl Folder {
    pub fn new(name: &str) -> Self {
        let name = format!("fq-mastering-{name}-{}", std::process::id());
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

    /// A short song in a file of this name.
    pub fn song(&self, name: &str, hertz: f32, level: f32) -> PathBuf {
        self.write(name, &wav(&song(hertz, level, 2.0), 48_000))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
