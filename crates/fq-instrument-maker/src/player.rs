//! Plays the instrument, with the same engine and the same instrument as Echea, so that it
//! sounds the same there.
//!
//! The device opens when there is something to play, and closes when nobody has played for a
//! long time.

use std::{
    collections::VecDeque,
    ops::RangeInclusive,
    sync::mpsc::{Receiver, Sender, channel},
    time::{Duration, Instant},
};

use fq_compiler::{Band, Playback, Sounds, playback};
use fq_devices::silent::Silent;
use fq_engine::{
    live::{LiveKeeper, LiveSender, live_queue},
    player::{LiveAction, LiveKey, LiveNote, Played},
    sample::free_unused,
};
use fq_model::{Song, TrackId};
use fq_platform::{
    audio::{AudioError, AudioEvent, StreamConfig},
    clock::now_nanos,
    control::{ControlEvent, MakeRender, OutputControl},
};
use fq_shell::midi::MIDI_KEYS;

#[cfg(test)]
mod tests;

const CONFIG: StreamConfig = StreamConfig {
    sample_rate: 48_000,
    buffer_frames: 256,
};
/// How long to keep the device open with nothing played. Opening it again can spoil the
/// first note.
const KEEP_OPEN: Duration = Duration::from_secs(10 * 60);
/// How often to look while the device is being opened or something is still to be sent.
const SOON: Duration = Duration::from_millis(10);
/// How often to look while it is open, and the same if a keyboard lights the keys.
const OPEN: Duration = Duration::from_millis(100);
const LIGHTS: Duration = Duration::from_millis(30);

const DEVICE_LOST: &str = "The sound device was disconnected. Sound returns when you connect one.";
const FAULT: &str = "The sound stopped because of a fault. Play a key to try again.";

/// What opens and closes the sound device. Nothing here waits for it, except `shutdown`.
pub trait Output {
    fn start(&mut self, config: StreamConfig, render: MakeRender);
    fn stop(&mut self);
    fn next_event(&mut self) -> Option<ControlEvent>;
    fn shutdown(&mut self);
}

impl Output for OutputControl {
    fn start(&mut self, config: StreamConfig, render: MakeRender) {
        OutputControl::start(self, config, render);
    }

    fn stop(&mut self) {
        OutputControl::stop(self);
    }

    fn next_event(&mut self) -> Option<ControlEvent> {
        OutputControl::next_event(self)
    }

    fn shutdown(&mut self) {
        OutputControl::shutdown(self);
    }
}

/// The connection to a running engine.
struct Link {
    band: Band,
    /// The engine does not have everything of the latest instrument yet.
    unsent: bool,
    /// It has had none yet, so it cannot take notes.
    fresh: bool,
    /// It has the queue of MIDI notes.
    listens: bool,
}

pub struct Player {
    output: Box<dyn Output>,
    link: Option<Link>,
    /// What controls the engine, sent each time that one is made. Only the last is used.
    opening: Option<Receiver<Band>>,
    /// A song with one track, which plays the instrument.
    song: Song,
    sounds: Sounds,
    /// Notes that the engine could not take yet, in order.
    waiting: VecDeque<LiveNote>,
    midi: LiveKeeper,
    /// The other end of it, until the MIDI thread takes it.
    midi_sender: Option<LiveSender>,
    /// The notes that MIDI keyboards hold, with their pitch and velocity.
    midi_held: Vec<(LiveKey, u8, u8)>,
    problem: Option<&'static str>,
    /// Why there is no sound at all.
    failure: Option<String>,
    last_use: Instant,
    quitting: bool,
}

impl Player {
    pub fn new(output: Box<dyn Output>) -> Self {
        let (midi_sender, midi) = live_queue();
        Self {
            output,
            link: None,
            opening: None,
            song: Song::default(),
            sounds: Sounds::default(),
            waiting: VecDeque::new(),
            midi,
            midi_sender: Some(midi_sender),
            midi_held: Vec::new(),
            problem: None,
            failure: None,
            last_use: Instant::now(),
            quitting: false,
        }
    }

    /// Where MIDI notes go. `None` after the first time.
    pub fn take_midi_sender(&mut self) -> Option<LiveSender> {
        self.midi_sender.take()
    }

    fn has_instrument(&self) -> bool {
        self.song.recordings().next().is_some()
    }

    /// Plays this from now on. A note that is down goes on as it was.
    pub fn set_instrument(&mut self, song: Song, sounds: Sounds) {
        self.song = song;
        self.sounds = sounds;
        if let Some(link) = &mut self.link {
            link.unsent = true;
        }
        if self.has_instrument() {
            self.open();
        }
        self.send();
    }

    /// Opens the device if there is something to play. Call this when someone does something.
    pub fn stay_ready(&mut self) {
        self.last_use = Instant::now();
        if self.has_instrument() {
            self.open();
        }
    }

    fn open(&mut self) {
        self.last_use = Instant::now();
        if self.link.is_none() && self.opening.is_none() && !self.quitting {
            self.start_output(CONFIG);
        }
    }

    fn start_output(&mut self, config: StreamConfig) {
        // What was played while nobody listened must not be heard late.
        self.midi.discard();
        let (sender, bands) = channel();
        self.opening = Some(bands);
        self.output.start(config, make_render(sender));
        // An output that has nothing to wait for is ready now.
        self.follow_output();
    }

    /// Starts a note. `key` must not be one of [`MIDI_KEYS`].
    pub fn start(&mut self, key: LiveKey, pitch: u8, velocity: u8) {
        if !self.has_instrument() {
            return;
        }
        self.open();
        self.play(key, LiveAction::Start { pitch, velocity });
    }

    /// Lets a note go. Nothing happens if it did not start.
    pub fn end(&mut self, key: LiveKey) {
        self.play(key, LiveAction::End);
    }

    fn play(&mut self, key: LiveKey, action: LiveAction) {
        if self.link.is_none() && self.opening.is_none() {
            return;
        }
        self.waiting.push_back(LiveNote {
            key,
            time_nanos: now_nanos(),
            action,
        });
        self.send();
    }

    /// Sends the engine what it does not have yet.
    fn send(&mut self) {
        let Some(link) = &mut self.link else { return };
        if link.unsent {
            link.unsent = link.band.update(&self.song, &self.sounds) == Ok(false);
            free_unused();
        }
        // A new engine needs the instrument before it can play notes.
        link.fresh &= link.unsent;
        if link.fresh {
            return;
        }
        let Some(track) = track_of(&self.song) else {
            return;
        };
        while let Some(note) = self.waiting.front() {
            if link.band.play_live(track, *note).is_err() {
                return;
            }
            self.waiting.pop_front();
        }
        if !link.listens
            && let Some(notes) = self.midi.lend()
        {
            link.listens = link.band.listen(track, notes).is_ok();
        }
    }

    /// Deals with news from the sound device and the engine. Call this when
    /// [`wake`](Self::wake) says so.
    pub fn update(&mut self) {
        self.follow_output();
        if self.midi.lost_an_end() {
            // Nobody knows which, so this ends them all.
            self.end_midi(MIDI_KEYS);
        }
        if self.link.is_none() && self.opening.is_none() && self.midi.discard() {
            // These notes are lost, but the next one is not.
            self.stay_ready();
        }
        let mut failed = false;
        if let Some(link) = &mut self.link {
            link.band.collect_garbage();
            while let Some((_, played)) = link.band.next_played() {
                follow(&mut self.midi_held, played);
            }
            failed = link.band.fault().is_some();
        }
        if !self.midi_held.is_empty() {
            self.last_use = Instant::now();
        }
        if failed {
            self.close();
            self.problem = Some(FAULT);
        } else if self.link.is_some() && self.last_use.elapsed() > KEEP_OPEN {
            self.close();
        }
        self.send();
    }

    fn follow_output(&mut self) {
        while let Some(event) = self.output.next_event() {
            match event {
                ControlEvent::Opening => {}
                ControlEvent::Ready(_) => self.opened(),
                ControlEvent::Failed(error) => self.failed(&error),
                ControlEvent::Stream(event) => self.follow_stream(event),
            }
        }
    }

    fn opened(&mut self) {
        // Earlier ones were for a sample rate that the device refused.
        let Some(opening) = self.opening.take() else {
            return;
        };
        let Some(band) = opening.try_iter().last() else {
            return;
        };
        (self.problem, self.failure) = (None, None);
        self.link = Some(Link {
            band,
            unsent: true,
            fresh: true,
            listens: false,
        });
        self.send();
    }

    fn failed(&mut self, error: &AudioError) {
        self.forget_engine();
        // Otherwise it would try again at once.
        self.midi.discard();
        self.failure = Some(format!("No sound: {error}."));
    }

    fn follow_stream(&mut self, event: AudioEvent) {
        match event {
            AudioEvent::DeviceChanged { .. } => self.problem = None,
            AudioEvent::DeviceLost => self.problem = Some(DEVICE_LOST),
            AudioEvent::Stalled => {
                self.problem = Some("The sound device stopped responding. Trying again.");
            }
            // Makes the engine again at the new rate.
            AudioEvent::SampleRateChanged(sample_rate) => {
                self.close();
                self.start_output(StreamConfig {
                    sample_rate,
                    ..CONFIG
                });
            }
            AudioEvent::RenderPanicked => {
                self.close();
                self.problem = Some(FAULT);
            }
            AudioEvent::DeviceRateSet(_) | AudioEvent::OutputMissing(_) => {}
        }
    }

    fn forget_engine(&mut self) {
        self.link = None;
        self.opening = None;
        self.waiting.clear();
        self.midi_held.clear();
        free_unused();
    }

    fn close(&mut self) {
        if self.link.is_some() || self.opening.is_some() {
            self.output.stop();
        }
        self.forget_engine();
    }

    /// Stops the sound and gives the device back, which can take a few seconds.
    pub fn shutdown(&mut self) {
        self.quitting = true;
        self.close();
        self.output.shutdown();
    }

    /// Something the user should know.
    pub fn message(&self) -> Option<&str> {
        self.failure.as_deref().or(self.problem)
    }

    /// The pitch and velocity of each note that MIDI keyboards hold.
    pub fn midi_notes(&self) -> impl Iterator<Item = (u8, u8)> {
        self.midi_held
            .iter()
            .map(|(_, pitch, velocity)| (*pitch, *velocity))
    }

    /// Ends every note of the keyboards with these keys, held or not.
    pub fn end_midi(&mut self, keys: RangeInclusive<u64>) {
        if let (Some(link), Some(track)) = (&mut self.link, track_of(&self.song)) {
            let _ = link.band.end_live(track, keys.clone(), now_nanos());
        }
        self.midi_held.retain(|(key, _, _)| !keys.contains(&key.0));
    }

    /// How soon to call [`update`](Self::update). `keyboard` is whether one is connected.
    pub fn wake(&self, keyboard: bool) -> Option<Duration> {
        match &self.link {
            None => self.opening.as_ref().map(|_| SOON),
            Some(link) if link.unsent || !self.waiting.is_empty() => Some(SOON),
            Some(_) => Some(if keyboard { LIGHTS } else { OPEN }),
        }
    }
}

fn track_of(song: &Song) -> Option<TrackId> {
    song.tracks().next().map(|(id, _)| id)
}

/// Keeps which keys of MIDI keyboards are down.
fn follow(held: &mut Vec<(LiveKey, u8, u8)>, played: Played) {
    match played {
        Played::Note { note, .. } if MIDI_KEYS.contains(&note.key.0) => match note.action {
            LiveAction::Start { pitch, velocity } => {
                held.retain(|(key, _, _)| *key != note.key);
                held.push((note.key, pitch, velocity));
            }
            LiveAction::End => held.retain(|(key, _, _)| *key != note.key),
            LiveAction::Press(_) | LiveAction::Move(_) => {}
        },
        Played::Note { .. } => {}
        Played::Stopped { .. } => held.clear(),
    }
}

fn make_render(bands: Sender<Band>) -> MakeRender {
    Box::new(move |config| {
        let Playback {
            mut engine,
            band,
            clock,
        } = playback(
            config.sample_rate,
            config.buffer_frames as usize,
            |_, track| {
                let device = fq_devices::create(track.kind());
                device.unwrap_or_else(|| Box::new(Silent::new()))
            },
        );
        // Nobody wants it if the device is not needed any more.
        let _ = bands.send(band);
        Box::new(move |left, right, time| {
            clock.set(time);
            engine.render(left, right);
        })
    })
}
