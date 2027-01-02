//! Plays the chosen song, as it came or finished.
//!
//! [`Node`] is what the audio thread runs. The window's thread builds everything for it, sends
//! it over a queue that never waits, and gets back what is no longer needed, to free it there.

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
    time::{Duration, Instant},
};

use fq_devices::limiter;
use fq_engine::spsc::{self, Consumer, Producer};
use fq_master::{Chain, LIMITER, Song};
use fq_platform::{
    audio::{AudioError, AudioEvent, StreamConfig},
    control::{ControlEvent, MakeRender, OutputControl},
};

use crate::sound::{RATE, Sound};

#[cfg(test)]
mod tests;

const BUFFER: u32 = 256;
/// How long the sound takes to fade out or back in around a jump.
const FADE_SECONDS: f32 = 0.005;
/// How long it takes to go from the original to the finished sound.
const SWITCH_SECONDS: f32 = 0.01;
/// How long it takes to fade from one set of effects to another.
const CROSS_SECONDS: f32 = 0.02;
/// The most controls that are turned one by one. More make a new set of effects.
const MOST_TURNED: usize = 16;
/// How long to keep the device open while nothing plays.
const KEEP_OPEN: Duration = Duration::from_secs(30);
/// How often to look while the device is open and stopped.
const IDLE: Duration = Duration::from_millis(100);
const SOON: Duration = Duration::from_millis(10);
const BLOCK: usize = 256;
/// More than are ever waiting: each change of the window sends a few.
const QUEUE: usize = 256;
/// The most commands carried out for one block.
const MOST_COMMANDS: usize = 32;

const DEVICE_LOST: &str = "The sound device was disconnected. Sound returns when you connect one.";

/// A song that is ready to be played.
pub struct Deck {
    sound: Arc<Sound>,
    chain: Chain,
}

/// What a [`Deck`] is made from.
#[derive(Clone)]
pub struct Spec {
    /// At `rate`.
    pub sound: Arc<Sound>,
    pub rate: u32,
    pub song: Song,
    pub trim_db: f32,
    pub louder_db: f32,
}

impl Spec {
    fn deck(&self) -> Box<Deck> {
        Box::new(Deck {
            sound: Arc::clone(&self.sound),
            chain: Chain::new(&self.song, self.trim_db, self.louder_db, self.rate, BLOCK),
        })
    }
}

/// How each of the two sounds is listened to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Listen {
    /// The finished sound, and not the original.
    pub finished: bool,
    /// How many times louder each is made, only for the ears.
    pub original_gain: f32,
    pub finished_gain: f32,
}

impl Default for Listen {
    fn default() -> Self {
        Self {
            finished: true,
            original_gain: 1.0,
            finished_gain: 1.0,
        }
    }
}

pub enum Command {
    /// Plays this song from now on, from this sample.
    Load(Box<Deck>, usize),
    /// Fades across to the same song with other effects, where it is.
    Swap(Box<Deck>),
    /// Puts the song away.
    Unload,
    /// Turns one control of one effect, which glides there.
    Set {
        effect: usize,
        control: u32,
        value: f32,
    },
    /// Takes up a new loudness, which glides there.
    Loudness {
        trim_db: f32,
        louder_db: f32,
    },
    Play,
    Pause,
    Seek(usize),
    Listen(Listen),
}

impl Command {
    /// Whether the sound has to fade out first.
    fn jumps(&self) -> bool {
        matches!(
            self,
            Self::Load(..) | Self::Unload | Self::Pause | Self::Seek(_)
        )
    }

    /// Whether it puts other effects in the place of these.
    fn replaces(&self) -> bool {
        matches!(self, Self::Load(..) | Self::Swap(_) | Self::Unload)
    }
}

/// What the audio thread tells the window's.
#[derive(Default)]
pub struct Shared {
    position: AtomicUsize,
    playing: AtomicBool,
    /// The number of the last command that has been carried out.
    done: AtomicU64,
}

/// What runs on the audio thread: the song, its effects and the switch.
pub struct Node {
    commands: Consumer<(u64, Command)>,
    old: Producer<Box<Deck>>,
    shared: Arc<Shared>,
    deck: Option<Box<Deck>>,
    /// A command that waits for the sound to have faded out.
    waiting: Option<(u64, Command)>,
    /// A song that is done with, until there is room to send it back.
    retired: Option<Box<Deck>>,
    /// The effects that are being faded out, while `deck` fades in.
    leaving: Option<Box<Deck>>,
    /// How far that has come, from 0 to 1.
    crossed: f32,
    cross_step: f32,
    done: u64,
    /// The next sample of the song that will be heard.
    position: usize,
    playing: bool,
    fade: f32,
    fade_step: f32,
    listen: Listen,
    /// How much of the finished sound is heard, from 0 to 1.
    mix: f32,
    switch_step: f32,
    gains: [f32; 2],
    block: [[f32; BLOCK]; 2],
    /// The same for the effects that are leaving.
    old_block: [[f32; BLOCK]; 2],
    /// The effects are to be got ready before the song is next heard.
    cold: bool,
    /// How many commands have been carried out for the block that is being filled.
    carried_out: usize,
    /// How often the effects have been got ready.
    #[cfg(test)]
    warm_ups: usize,
}

/// The other end of a [`Node`]'s queues.
pub struct Link {
    commands: Producer<(u64, Command)>,
    old: Consumer<Box<Deck>>,
    shared: Arc<Shared>,
    rate: u32,
}

/// A node for a device that runs at this rate. Not for the audio thread.
pub fn node(rate: u32) -> (Node, Link) {
    let (commands, received) = spsc::channel(QUEUE);
    let (old, returned) = spsc::channel(QUEUE);
    let shared = Arc::new(Shared::default());
    let node = Node {
        commands: received,
        old,
        shared: Arc::clone(&shared),
        deck: None,
        waiting: None,
        retired: None,
        leaving: None,
        crossed: 0.0,
        cross_step: 1.0 / (CROSS_SECONDS * rate as f32),
        done: 0,
        position: 0,
        playing: false,
        fade: 1.0,
        fade_step: 1.0 / (FADE_SECONDS * rate as f32),
        listen: Listen::default(),
        mix: 1.0,
        switch_step: 1.0 / (SWITCH_SECONDS * rate as f32),
        gains: [1.0; 2],
        block: [[0.0; BLOCK]; 2],
        old_block: [[0.0; BLOCK]; 2],
        cold: false,
        carried_out: 0,
        #[cfg(test)]
        warm_ups: 0,
    };
    let link = Link {
        commands,
        old: returned,
        shared,
        rate,
    };
    (node, link)
}

impl Node {
    /// Fills both sides, which are as long as each other. Real-time safe.
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let frames = left.len().min(right.len());
        let (left, right) = (&mut left[..frames], &mut right[..frames]);
        let mut at = 0;
        self.carried_out = 0;
        loop {
            self.follow_commands();
            if at == frames {
                break;
            }
            at += self.play(&mut left[at..], &mut right[at..]);
        }
        let shared = &*self.shared;
        shared.position.store(self.position, Ordering::Relaxed);
        shared.playing.store(self.playing, Ordering::Relaxed);
        shared.done.store(self.done, Ordering::Release);
    }

    fn sounding(&self) -> bool {
        let frames = self.deck.as_ref().map_or(0, |deck| deck.sound.frames());
        self.playing && self.position < frames
    }

    fn follow_commands(&mut self) {
        // The rest wait for the next block.
        while self.carried_out < MOST_COMMANDS {
            if self.crossed >= 1.0 && self.retired.is_none() {
                self.retired = self.leaving.take();
            }
            if let Some(deck) = self.retired.take()
                && let Err(deck) = self.old.push(deck)
            {
                self.retired = Some(deck);
                return;
            }
            let next = match self.waiting.take() {
                Some(waiting) => waiting,
                None => match self.commands.pop() {
                    Some(next) => next,
                    None => return,
                },
            };
            // A jump in the middle of the sound would click.
            if next.1.jumps() && self.sounding() && self.fade > 0.0 {
                self.waiting = Some(next);
                return;
            }
            // One fade at a time.
            if next.1.replaces() && self.leaving.is_some() {
                self.waiting = Some(next);
                if self.sounding() && self.crossed < 1.0 {
                    return;
                }
                self.crossed = 1.0;
                continue;
            }
            let (number, command) = next;
            self.carry_out(command);
            self.done = number;
            self.carried_out += 1;
        }
    }

    fn carry_out(&mut self, command: Command) {
        match command {
            Command::Load(deck, from) => {
                // There is room, as `follow_commands` has just seen to it.
                self.retired = self.deck.replace(deck);
                self.position = from;
                self.start_again();
            }
            Command::Unload => {
                self.retired = self.deck.take();
                self.position = 0;
            }
            Command::Swap(deck) => {
                // A newer mix of the song can end before where this one is.
                let past = self.position >= deck.sound.frames();
                if past {
                    (self.playing, self.position) = (false, 0);
                }
                let old = self.deck.replace(deck);
                if !past && self.sounding() && !self.cold && old.is_some() {
                    self.leaving = old;
                    self.crossed = 0.0;
                    self.warm_up();
                } else {
                    self.retired = old;
                    self.cold = true;
                }
            }
            Command::Set {
                effect,
                control,
                value,
            } => {
                if let Some(deck) = &mut self.deck {
                    deck.chain.set(effect, control, value);
                }
            }
            Command::Loudness { trim_db, louder_db } => {
                if let Some(deck) = &mut self.deck {
                    deck.chain.set_trim(trim_db);
                    deck.chain.set(LIMITER, limiter::LOUDER.0, louder_db);
                }
            }
            Command::Play => {
                if !self.playing {
                    self.playing = true;
                    self.start_again();
                }
            }
            Command::Pause => self.playing = false,
            Command::Seek(position) => {
                self.position = position;
                self.start_again();
            }
            Command::Listen(listen) => {
                self.listen = listen;
                // Nothing is heard, so there is nothing to glide.
                if !self.sounding() {
                    self.mix = f32::from(listen.finished);
                    self.gains = [listen.original_gain, listen.finished_gain];
                }
            }
        }
    }

    /// Gets ready to carry on from `position`. Cheap, as many of these can be waiting.
    fn start_again(&mut self) {
        // A jump is no place to fade between two sets of effects.
        if self.leaving.is_some() {
            self.crossed = 1.0;
        }
        let Some(deck) = &mut self.deck else { return };
        // There is nothing to play at the very end, so it stops, at the start.
        if self.position >= deck.sound.frames() {
            self.playing = false;
            self.position = 0;
        }
        self.mix = f32::from(self.listen.finished);
        self.gains = [self.listen.original_gain, self.listen.finished_gain];
        // From its start the song is heard exactly. Elsewhere it fades in.
        self.fade = if self.position == 0 { 1.0 } else { 0.0 };
        self.cold = true;
    }

    /// Gets the effects ready at `position`, once however many jumps led there.
    fn warm_up(&mut self) {
        let Some(deck) = &mut self.deck else { return };
        self.cold = false;
        deck.chain.reset();
        #[cfg(test)]
        {
            self.warm_ups += 1;
        }
        // The effects hold back this much, so they are given it first.
        let mut late = deck.chain.latency_samples();
        let mut from = self.position;
        while late > 0 {
            let length = late.min(BLOCK);
            let [left, right] = &mut self.block;
            let (left, right) = (&mut left[..length], &mut right[..length]);
            take(&deck.sound, from, left, right);
            deck.chain.process(left, right);
            (late, from) = (late - length, from + length);
        }
    }

    /// Plays some of what is asked for, and returns how much.
    fn play(&mut self, left: &mut [f32], right: &mut [f32]) -> usize {
        if !self.sounding() {
            left.fill(0.0);
            right.fill(0.0);
            return left.len();
        }
        if self.cold {
            self.warm_up();
        }
        let leaving = self.waiting.as_ref().is_some_and(|(_, c)| c.jumps());
        let crossing = self.leaving.is_some() && self.crossed < 1.0;
        let Some(deck) = &mut self.deck else {
            return left.len();
        };
        let frames = deck.sound.frames();
        let mut length = left.len().min(BLOCK).min(frames - self.position);
        if leaving {
            // No further than where it has faded out, so that the jump is there.
            length = length.min((self.fade / self.fade_step).ceil().max(1.0) as usize);
        }
        if crossing {
            let rest = (1.0 - self.crossed) / self.cross_step;
            length = length.min(rest.ceil().max(1.0) as usize);
        }
        let late = deck.chain.latency_samples();
        if crossing && let Some(old) = &mut self.leaving {
            let [left, right] = &mut self.old_block;
            let (left, right) = (&mut left[..length], &mut right[..length]);
            let from = self.position + old.chain.latency_samples();
            take(&old.sound, from, left, right);
            old.chain.process(left, right);
        }
        let [block_left, block_right] = &mut self.block;
        let (block_left, block_right) = (&mut block_left[..length], &mut block_right[..length]);
        take(&deck.sound, self.position + late, block_left, block_right);
        deck.chain.process(block_left, block_right);
        let target = f32::from(self.listen.finished);
        let gains = [self.listen.original_gain, self.listen.finished_gain];
        for i in 0..length {
            self.mix = toward(self.mix, target, self.switch_step);
            for (gain, wanted) in self.gains.iter_mut().zip(gains) {
                *gain = toward(*gain, wanted, self.switch_step);
            }
            self.fade = toward(self.fade, f32::from(!leaving), self.fade_step);
            let mut original = [
                deck.sound.left[self.position + i],
                deck.sound.right[self.position + i],
            ];
            let mut finished = [block_left[i], block_right[i]];
            if crossing {
                self.crossed = toward(self.crossed, 1.0, self.cross_step);
                // A newer mix fades in on both sides of the comparison.
                if let Some(old) = &self.leaving {
                    for (sample, side) in
                        original.iter_mut().zip([&old.sound.left, &old.sound.right])
                    {
                        let before = side.get(self.position + i).copied().unwrap_or(0.0);
                        *sample = before + (*sample - before) * self.crossed;
                    }
                }
                for (side, sample) in finished.iter_mut().enumerate() {
                    let old = self.old_block[side][i];
                    *sample = old + (*sample - old) * self.crossed;
                }
            }
            let [a, b] = [0, 1].map(|side| {
                let original = original[side] * self.gains[0];
                let finished = finished[side] * self.gains[1];
                let heard = if self.mix >= 1.0 {
                    finished
                } else {
                    original + (finished - original) * self.mix
                };
                // Samples past full level are cut here, and only here.
                (heard * self.fade).clamp(-1.0, 1.0)
            });
            (left[i], right[i]) = (a, b);
        }
        self.position += length;
        if self.position >= frames {
            (self.playing, self.position) = (false, 0);
        }
        length
    }
}

/// Copies the song from this sample on. Silence follows it.
fn take(sound: &Sound, from: usize, left: &mut [f32], right: &mut [f32]) {
    for (block, side) in [(left, &sound.left), (right, &sound.right)] {
        let from = from.min(side.len());
        let have = block.len().min(side.len() - from);
        block[..have].copy_from_slice(&side[from..from + have]);
        block[have..].fill(0.0);
    }
}

fn toward(value: f32, target: f32, step: f32) -> f32 {
    if value < target {
        (value + step).min(target)
    } else {
        (value - step).max(target)
    }
}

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

/// The window's side of the sound. It opens the device when something is to be played.
pub struct Player {
    output: Box<dyn Output>,
    link: Option<Link>,
    opening: Option<Receiver<Link>>,
    spec: Option<Spec>,
    listen: Listen,
    playing: bool,
    /// In seconds, so that it holds for any rate.
    position: f64,
    /// The number of the last command that was sent.
    sent: u64,
    /// The rate of the speakers, as far as it is known.
    rate: u32,
    idle_since: Instant,
    problem: Option<String>,
}

impl Player {
    pub fn new(output: Box<dyn Output>) -> Self {
        Self {
            output,
            link: None,
            opening: None,
            spec: None,
            listen: Listen::default(),
            playing: false,
            position: 0.0,
            sent: 0,
            rate: RATE,
            idle_since: Instant::now(),
            problem: None,
        }
    }

    /// The rate that a song's [`Spec`] should have.
    pub fn rate(&self) -> u32 {
        self.rate
    }

    pub fn playing(&self) -> bool {
        self.playing
    }

    /// Where the song is, in seconds.
    pub fn position(&self) -> f64 {
        self.position
    }

    /// Whether there is a song to play.
    pub fn loaded(&self) -> bool {
        self.spec.is_some()
    }

    /// Something the user should know.
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// Gives it the song to play. It carries on from where it is. The same song with other
    /// settings changes without a gap: its controls are turned, or it fades across to a new
    /// set of effects.
    pub fn load(&mut self, spec: Spec) {
        if spec.rate != self.rate {
            return;
        }
        if self.link.is_some() {
            let same = self
                .spec
                .as_ref()
                .filter(|old| Arc::ptr_eq(&old.sound, &spec.sound) && old.rate == spec.rate);
            match same.map(|old| turns(old, &spec)) {
                Some(Some(commands)) => {
                    for command in commands {
                        self.send(command);
                    }
                }
                Some(None) => self.send(Command::Swap(spec.deck())),
                // A newer mix of the same song carries on where this one is.
                None if self
                    .spec
                    .as_ref()
                    .is_some_and(|old| old.song.id == spec.song.id && old.rate == spec.rate) =>
                {
                    self.send(Command::Swap(spec.deck()));
                }
                None => {
                    let from = (self.position * f64::from(self.rate)).round() as usize;
                    self.send(Command::Load(spec.deck(), from));
                }
            }
        }
        self.spec = Some(spec);
    }

    /// Puts the song away, for another one. If it plays, the next one plays from its start.
    pub fn unload(&mut self) {
        self.position = 0.0;
        if self.spec.take().is_some() {
            self.send(Command::Unload);
        }
    }

    pub fn listen(&mut self, listen: Listen) {
        if listen != self.listen {
            self.listen = listen;
            self.send(Command::Listen(listen));
        }
    }

    pub fn play(&mut self) {
        if self.playing || self.spec.is_none() {
            return;
        }
        self.playing = true;
        self.send(Command::Play);
        self.open();
    }

    pub fn pause(&mut self) {
        if self.playing {
            self.playing = false;
            self.idle_since = Instant::now();
            self.send(Command::Pause);
        }
    }

    /// Goes to this many seconds into the song.
    pub fn seek(&mut self, seconds: f64) {
        self.position = seconds.max(0.0);
        let sample = (self.position * f64::from(self.rate)).round() as usize;
        self.send(Command::Seek(sample));
    }

    fn send(&mut self, command: Command) {
        if let Some(link) = &mut self.link {
            self.sent += 1;
            // The queue holds far more than the window can send before it is emptied.
            let _ = link.commands.push((self.sent, command));
        }
    }

    fn open(&mut self) {
        if self.link.is_none() && self.opening.is_none() {
            self.start_output(self.rate);
        }
    }

    fn start_output(&mut self, rate: u32) {
        let (sender, links) = channel();
        self.opening = Some(links);
        let config = StreamConfig {
            sample_rate: rate,
            buffer_frames: BUFFER,
        };
        self.output.start(config, make_render(sender));
        // An output that has nothing to wait for is ready now.
        self.follow_output();
    }

    fn opened(&mut self, link: Link) {
        self.problem = None;
        self.rate = link.rate;
        self.link = Some(link);
        self.sent = 0;
        self.send(Command::Listen(self.listen));
        if let Some(spec) = self.spec.take() {
            // At another rate, the song has to be made again first.
            if spec.rate == self.rate {
                let from = (self.position * f64::from(self.rate)).round() as usize;
                self.send(Command::Load(spec.deck(), from));
                self.spec = Some(spec);
            }
        }
        if self.playing {
            self.send(Command::Play);
        }
    }

    fn follow_output(&mut self) {
        while let Some(event) = self.output.next_event() {
            match event {
                ControlEvent::Opening => {}
                ControlEvent::Ready(_) => {
                    let link = self
                        .opening
                        .take()
                        .and_then(|links| links.try_iter().last());
                    if let Some(link) = link {
                        self.opened(link);
                    }
                }
                ControlEvent::Failed(error) => self.failed(&error),
                ControlEvent::Stream(event) => self.follow_stream(event),
            }
        }
    }

    fn failed(&mut self, error: &AudioError) {
        self.forget();
        self.playing = false;
        self.problem = Some(format!("No sound: {error}."));
    }

    fn follow_stream(&mut self, event: AudioEvent) {
        match event {
            AudioEvent::DeviceChanged { .. } => self.problem = None,
            AudioEvent::DeviceLost => self.problem = Some(DEVICE_LOST.into()),
            AudioEvent::Stalled => {
                self.problem = Some("The sound device stopped responding. Trying again.".into());
            }
            AudioEvent::SampleRateChanged(rate) => {
                self.close();
                self.rate = rate;
                if self.playing {
                    self.start_output(rate);
                }
            }
            AudioEvent::RenderPanicked => {
                self.close();
                self.playing = false;
                self.problem = Some("The sound stopped because of a fault.".into());
            }
            AudioEvent::DeviceRateSet(_) | AudioEvent::OutputMissing(_) => {}
        }
    }

    fn forget(&mut self) {
        self.link = None;
        self.opening = None;
    }

    fn close(&mut self) {
        if self.link.is_some() || self.opening.is_some() {
            self.output.stop();
        }
        self.forget();
    }

    /// Takes in news of the device and of the song. Call it when [`wake`](Self::wake) says.
    pub fn update(&mut self) {
        self.follow_output();
        if let Some(link) = &mut self.link {
            // Freed here, and not on the audio thread.
            while link.old.pop().is_some() {}
            // Older news would take back what was just asked for.
            if link.shared.done.load(Ordering::Acquire) >= self.sent && self.spec.is_some() {
                let position = link.shared.position.load(Ordering::Relaxed);
                self.position = position as f64 / f64::from(self.rate);
                if self.playing && !link.shared.playing.load(Ordering::Relaxed) {
                    self.playing = false;
                    self.idle_since = Instant::now();
                }
            }
        }
        if !self.playing && self.link.is_some() && self.idle_since.elapsed() > KEEP_OPEN {
            self.close();
        }
    }

    /// How soon to call [`update`](Self::update) again.
    pub fn wake(&self) -> Option<Duration> {
        match &self.link {
            None => self.opening.as_ref().map(|_| SOON),
            Some(_) if self.playing => Some(SOON),
            Some(_) => Some(IDLE),
        }
    }

    /// Stops the sound and gives the device back, which can take a few seconds.
    pub fn shutdown(&mut self) {
        self.close();
        self.output.shutdown();
    }
}

/// The controls to turn to get from one set of effects to another, or `None` if a new set
/// has to be made.
fn turns(old: &Spec, new: &Spec) -> Option<Vec<Command>> {
    let mut commands = Vec::new();
    let effects = old.song.effects.iter().zip(&new.song.effects);
    for (effect, (old, new)) in effects.enumerate() {
        // An effect that is taken out or put in, or a control that goes back to its default.
        let gone = old.values.keys().any(|id| !new.values.contains_key(id));
        if old.on != new.on || old.kind != new.kind || gone {
            return None;
        }
        for (&control, &value) in &new.values {
            if old.values.get(&control) != Some(&value) {
                commands.push(Command::Set {
                    effect,
                    control,
                    value,
                });
            }
        }
    }
    if commands.len() > MOST_TURNED {
        return None;
    }
    if (old.trim_db, old.louder_db) != (new.trim_db, new.louder_db) {
        commands.push(Command::Loudness {
            trim_db: new.trim_db,
            louder_db: new.louder_db,
        });
    }
    Some(commands)
}

fn make_render(links: Sender<Link>) -> MakeRender {
    Box::new(move |config| {
        let (mut node, link) = node(config.sample_rate);
        // Nobody wants it if the device is not needed any more.
        let _ = links.send(link);
        Box::new(move |left, right, _| node.process(left, right))
    })
}
