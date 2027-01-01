//! Measures whether our interface stays smooth with a very large song.
//!
//! ```text
//! cargo run --release -p ui-stress                 scroll and zoom for 60 seconds
//! cargo run --release -p ui-stress -- alternate    20 minutes, blank every other minute
//! cargo run --release -p ui-stress -- idle         do nothing for 30 seconds
//! ```
//!
//! Options: `--seconds N`; `--stall` adds deliberate hitches, which must make
//! the test fail; `--blank` draws only one moving line, to show how many frames
//! are late for reasons outside our drawing. Keep the window visible.
//!
//! It needs macOS, which reports when each frame reached the screen.

mod display;
mod report;
mod song;
mod view;

use std::{
    process::{Command, ExitCode},
    sync::Arc,
    time::{Duration, Instant},
};

use fq_gfx::{Color, Frame, Rect, Scene, WindowRenderer};
use winit::{
    application::ApplicationHandler,
    event::{StartCause, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::{Window, WindowId},
};

use display::Recorder;
use report::Frame as Measured;
use song::Song;
use view::View;

/// Frames to ignore while the window opens and settles.
const WARM_UP: Duration = Duration::from_secs(2);

const COVERED: &str = "the window was covered, so the result would be meaningless";

struct Test {
    idle: bool,
    stall: bool,
    blank: bool,
    /// Swap between the timeline and a blank window every minute.
    alternate: bool,
    covered: bool,
    length: Duration,
    song: Song,
    view: View,
    scene: Scene,
    gpu: Option<WindowRenderer>,
    window: Option<Arc<Window>>,
    opened: Instant,
    /// Set once warm-up ends.
    measuring: Option<Instant>,
    last_frame: Option<Instant>,
    cpu_at_start: f32,
    idle_frames: u32,
    recorder: Arc<Recorder>,
    frames: Vec<Measured>,
    outcome: Result<bool, String>,
}

impl Test {
    fn open(&mut self, event_loop: &ActiveEventLoop) -> Result<(), String> {
        let attributes = Window::default_attributes()
            .with_title("Freequency timeline test")
            .with_maximized(true);
        let window = event_loop
            .create_window(attributes)
            .map_err(|e| e.to_string())?;
        let window = Arc::new(window);
        display::watch(&window, &self.recorder)?;
        let size = window.inner_size();
        self.gpu = Some(WindowRenderer::with_gpu_times(
            window.clone(),
            size.width,
            size.height,
        )?);
        window.request_redraw();
        self.window = Some(window);
        self.opened = Instant::now();
        event_loop.set_control_flow(ControlFlow::WaitUntil(self.opened + WARM_UP));
        Ok(())
    }

    fn stop(&mut self, event_loop: &ActiveEventLoop, outcome: Result<bool, String>) {
        self.outcome = outcome;
        self.gpu = None;
        event_loop.set_control_flow(ControlFlow::Wait);
        event_loop.exit();
    }

    fn finish(&mut self, event_loop: &ActiveEventLoop) {
        let window = self.window.as_ref().expect("the window is open");
        let size = window.inner_size();
        println!("window {} x {} pixels", size.width, size.height);
        let passed = if self.idle {
            let used = cpu_seconds() - self.cpu_at_start;
            let percent = 100.0 * used / self.length.as_secs_f32();
            println!("{} frames drawn, {percent:.2}% CPU", self.idle_frames);
            let passed = self.idle_frames == 0 && percent < 1.0;
            println!("{} idle", if passed { "PASS" } else { "FAIL" });
            passed
        } else {
            let refresh = window
                .current_monitor()
                .and_then(|m| m.refresh_rate_millihertz());
            let Some(refresh) = refresh else {
                return self.stop(event_loop, Err("unknown display refresh rate".into()));
            };
            let gaps = report::display_gaps(self.frames.len(), &self.recorder.shown());
            match report::judge(&self.frames, &gaps, refresh as f32 / 1000.0) {
                Ok(passed) => passed,
                Err(error) => return self.stop(event_loop, Err(error)),
            }
        };
        self.stop(event_loop, Ok(passed));
    }

    fn draw(&mut self, event_loop: &ActiveEventLoop) {
        let (Some(window), Some(gpu)) = (&self.window, &mut self.gpu) else {
            return;
        };
        let now = Instant::now();
        if self.idle {
            self.idle_frames += u32::from(self.measuring.is_some());
        } else if self.measuring.is_none() && self.opened.elapsed() >= WARM_UP {
            if self.covered {
                return self.stop(event_loop, Err(COVERED.into()));
            }
            self.measuring = Some(now);
        }
        let seconds = match (self.idle, self.measuring) {
            (false, Some(start)) => (now - start).as_secs_f32(),
            _ => 0.0,
        };
        if !self.idle && seconds >= self.length.as_secs_f32() {
            return self.finish(event_loop);
        }
        if self.stall && self.frames.len() % 200 == 199 {
            std::thread::sleep(Duration::from_millis(50));
        }

        let scale = window.scale_factor();
        let size = window.inner_size().to_logical::<f32>(scale);
        let area = (size.width, size.height);
        let camera = view::camera_at(seconds, &self.song, area);
        self.scene.clear();
        let blank = self.blank || self.alternate && (seconds / 60.0) as u32 % 2 == 1;
        if blank {
            let x = seconds.fract() * area.0;
            self.scene
                .fill(Rect::new(x, 0.0, 2.0, area.1), 0.0, Color::hex(0xFFFFFF));
        } else {
            self.view
                .draw(&mut self.scene, &self.song, camera, area, seconds);
        }
        let built = Instant::now();

        // Counted from 1, because 0 means warm-up.
        let frame = self.measuring.map_or(0, |_| self.frames.len() as u32 + 1);
        self.recorder.begin(frame);
        match gpu.draw(&self.scene, scale as f32, Color::hex(0x16181D)) {
            Ok(Frame::Drawn(stats)) => {
                let shown = Instant::now();
                let last = self.last_frame.replace(shown);
                if let (Some(_), Some(last)) = (self.measuring, last) {
                    let ms = |from: Instant, to: Instant| (to - from).as_secs_f32() * 1000.0;
                    self.frames.push(Measured {
                        at: seconds,
                        blank,
                        asleep: ms(last, now),
                        build: ms(now, built),
                        wait: ms(built, shown) - stats.cpu_ms,
                        render: stats.cpu_ms,
                        gpu: stats.gpu_ms,
                        shapes: stats.instances,
                    });
                }
            }
            Ok(Frame::Retry) => {}
            Ok(Frame::Hidden) if self.measuring.is_some() => {
                return self.stop(event_loop, Err(COVERED.into()));
            }
            Ok(Frame::Hidden) => {}
            Err(error) => return self.stop(event_loop, Err(error)),
        }
        if !self.idle {
            window.request_redraw();
        }
    }
}

impl ApplicationHandler for Test {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_none()
            && let Err(error) = self.open(event_loop)
        {
            self.stop(event_loop, Err(error));
        }
    }

    fn new_events(&mut self, event_loop: &ActiveEventLoop, cause: StartCause) {
        if !self.idle
            || self.gpu.is_none()
            || !matches!(cause, StartCause::ResumeTimeReached { .. })
        {
            return;
        }
        if self.measuring.is_some() {
            return self.finish(event_loop);
        }
        if self.covered {
            return self.stop(event_loop, Err(COVERED.into()));
        }
        let now = Instant::now();
        self.measuring = Some(now);
        self.cpu_at_start = cpu_seconds();
        event_loop.set_control_flow(ControlFlow::WaitUntil(now + self.length));
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                self.stop(event_loop, Err("the window was closed early".into()));
            }
            WindowEvent::Resized(size) => {
                if let (Some(gpu), Some(window)) = (&mut self.gpu, &self.window) {
                    gpu.resize(size.width, size.height);
                    window.request_redraw();
                }
            }
            WindowEvent::Occluded(covered) => {
                self.covered = covered;
                if covered && self.measuring.is_some() {
                    self.stop(event_loop, Err(COVERED.into()));
                }
            }
            WindowEvent::ScaleFactorChanged { .. } if self.measuring.is_some() => {
                let error = "the window moved to a different display";
                self.stop(event_loop, Err(error.into()));
            }
            WindowEvent::RedrawRequested => self.draw(event_loop),
            _ => {}
        }
    }
}

/// Processor time used by this program so far.
fn cpu_seconds() -> f32 {
    let id = std::process::id().to_string();
    let output = Command::new("ps").args(["-o", "time=", "-p", &id]).output();
    let text = String::from_utf8(output.expect("ps is available").stdout).unwrap();
    // Hours, minutes and seconds, largest first.
    text.trim().split(':').fold(0.0, |total, part| {
        total * 60.0 + part.parse().unwrap_or(0.0)
    })
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |name: &str| args.iter().any(|a| a == name);
    let seconds = args.iter().position(|a| a == "--seconds");
    let seconds = seconds.and_then(|i| args.get(i + 1)?.parse().ok());
    let idle = has("idle");
    let alternate = has("alternate");
    let default = match (idle, alternate) {
        (true, _) => 30,
        (_, true) => 20 * 60,
        _ => 60,
    };
    let song = song::generate();
    let mut test = Test {
        idle,
        stall: has("--stall"),
        blank: has("--blank"),
        alternate,
        covered: false,
        length: Duration::from_secs(seconds.unwrap_or(default)),
        view: View::new(&song),
        song,
        scene: Scene::default(),
        gpu: None,
        window: None,
        opened: Instant::now(),
        measuring: None,
        last_frame: None,
        cpu_at_start: 0.0,
        idle_frames: 0,
        recorder: Arc::default(),
        frames: Vec::new(),
        outcome: Err("the test did not start".into()),
    };
    let clips: usize = test.song.tracks.iter().map(|t| t.clips.len()).sum();
    println!("{} tracks, {clips} clips", test.song.tracks.len());
    let ran = EventLoop::new().and_then(|event_loop| event_loop.run_app(&mut test));
    if let Err(error) = ran {
        test.outcome = Err(error.to_string());
    }
    match test.outcome {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            println!("INVALID: {error}");
            ExitCode::from(2)
        }
    }
}
