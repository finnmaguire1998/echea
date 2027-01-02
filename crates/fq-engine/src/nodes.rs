//! Simple nodes for proving that the engine works. Real instruments and effects
//! come later.

use std::f64::consts::TAU;
use std::fmt;
use std::sync::Arc;

use crate::device::{
    Device, DeviceDescriptor, DeviceEvent, DeviceKind, NoteKey, ProcessConfig, ProcessContext,
    Tail, TimedEvent,
};
use crate::plan::{Node, Stereo, StereoMut};
use crate::spsc::{Consumer, Producer, channel};

/// A plain tone.
pub struct Sine {
    /// Position in the cycle, from 0 up to 1.
    phase: f64,
    /// How far the phase moves for each sample.
    increment: f64,
    gain: f32,
}

impl Sine {
    /// Creates a tone. The sample rate and frequency are in hertz.
    ///
    /// # Panics
    ///
    /// Panics unless the sample rate is a positive number and the frequency is
    /// between 0 and half of it.
    pub fn new(sample_rate: f64, frequency: f64, gain: f32) -> Self {
        check_sample_rate(sample_rate);
        assert!(
            (0.0..=sample_rate / 2.0).contains(&frequency),
            "the frequency must be between 0 and half the sample rate"
        );
        Self {
            phase: 0.0,
            increment: frequency / sample_rate,
            gain,
        }
    }
}

impl Node for Sine {
    fn process(&mut self, _inputs: &[Stereo<'_>], output: StereoMut<'_>) {
        output.both(|output| {
            for sample in output {
                *sample = (self.phase * TAU).sin() as f32 * self.gain;
                self.phase = advance(self.phase, self.increment);
            }
        });
    }
}

/// Adds its inputs together, then multiplies by a gain.
pub struct Mix {
    gain: f32,
}

impl Mix {
    pub fn new(gain: f32) -> Self {
        Self { gain }
    }
}

impl Node for Mix {
    fn process(&mut self, inputs: &[Stereo<'_>], output: StereoMut<'_>) {
        output.left.fill(0.0);
        output.right.fill(0.0);
        for input in inputs {
            for (sample, input) in output.left.iter_mut().zip(input.left) {
                *sample += input * self.gain;
            }
            for (sample, input) in output.right.iter_mut().zip(input.right) {
                *sample += input * self.gain;
            }
        }
    }
}

/// How many notes a synth can play at once.
const VOICES: usize = 8;
/// How many note changes can wait for the next block.
const NOTE_QUEUE: usize = 64;
/// Keeps every voice at full volume within the range -1 to 1. One voice's waveform
/// peaks just below 1.4.
const VOICE_GAIN: f32 = 1.0 / (VOICES as f32 * 1.4);
const ATTACK_SECONDS: f64 = 0.005;
const RELEASE_SECONDS: f64 = 0.1;

/// A basic synth, played through its [`SynthKeys`].
///
/// It plays up to 8 notes at once. After that, a new note takes over the voice of
/// an older one. Volume and pitch change without jumps, so nothing clicks.
pub struct Synth {
    notes: Consumer<NoteEvent>,
    voices: [Voice; VOICES],
    sample_rate: f64,
    /// How far a voice's level can rise and fall for each sample.
    attack: f32,
    release: f32,
    /// How many notes have started, to tell which voice is oldest.
    started: u64,
}

/// Plays the notes of a [`Synth`] from another thread.
///
/// Notes take effect at the start of the synth's next block.
pub struct SynthKeys {
    notes: Producer<NoteEvent>,
}

/// Too many notes are waiting for the synth. Try again after it has rendered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoteQueueFull;

impl fmt::Display for NoteQueueFull {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "too many notes are waiting for the synth")
    }
}

impl std::error::Error for NoteQueueFull {}

enum NoteEvent {
    On { note: u8, velocity: u8 },
    Off { note: u8 },
}

#[derive(Clone, Copy, Default)]
struct Voice {
    note: u8,
    /// The note's key, if an event started it.
    key: Option<NoteKey>,
    /// Whether the key is still down.
    held: bool,
    /// Whether it fades as fast as it can start.
    cut: bool,
    started: u64,
    phase: f64,
    increment: f64,
    /// The current volume, which moves towards `target` in small steps. It reaches
    /// it exactly, so a finished note leaves no tiny values that slow things down.
    level: f32,
    target: f32,
}

impl Synth {
    /// Creates a synth and the keys to play it with.
    ///
    /// # Panics
    ///
    /// Panics unless the sample rate is a positive number.
    // A synth without its keys could never play.
    #[allow(clippy::new_ret_no_self)]
    pub fn new(sample_rate: f64) -> (Synth, SynthKeys) {
        check_sample_rate(sample_rate);
        let (tx, rx) = channel(NOTE_QUEUE);
        let synth = Synth {
            notes: rx,
            voices: [Voice::default(); VOICES],
            sample_rate,
            attack: level_step(ATTACK_SECONDS, sample_rate),
            release: level_step(RELEASE_SECONDS, sample_rate),
            started: 0,
        };
        (synth, SynthKeys { notes: tx })
    }

    /// Plays a note from the next sample. Real-time safe.
    pub(crate) fn start(&mut self, note: u8, velocity: u8) {
        // The best voice is one already playing this note, then a silent one, then
        // one that is fading out, then the oldest.
        let voice = self.voices.iter_mut().min_by_key(|voice| {
            let playing = voice.held || voice.level > 0.0;
            let same = playing && voice.note == note;
            (!same, playing, voice.held, voice.started)
        });
        if let Some(voice) = voice {
            self.started = self.started.wrapping_add(1);
            voice.press(None, note, velocity, self.started, self.sample_rate);
        }
    }

    /// Plays the note with this key from the next sample. Real-time safe.
    fn start_key(&mut self, key: NoteKey, note: u8, velocity: u8) {
        // The best voice is one where this pitch is fading out, then a silent one,
        // then any other that is fading out, then a held one.
        let voice = self.voices.iter_mut().min_by_key(|voice| {
            let rank = match (voice.held, voice.level > 0.0) {
                (false, true) if voice.note == note => 0,
                (false, false) => 1,
                (false, true) => 2,
                (true, _) => 3,
            };
            (rank, voice.started)
        });
        if let Some(voice) = voice {
            self.started = self.started.wrapping_add(1);
            voice.press(Some(key), note, velocity, self.started, self.sample_rate);
        }
    }

    /// Releases the note with this key from the next sample. Real-time safe.
    fn stop_key(&mut self, key: NoteKey) {
        for voice in &mut self.voices {
            if voice.held && voice.key == Some(key) {
                voice.release();
            }
        }
    }

    /// Releases a note from the next sample. Real-time safe.
    pub(crate) fn stop(&mut self, note: u8) {
        for voice in &mut self.voices {
            if voice.held && voice.note == note {
                voice.release();
            }
        }
    }

    /// Fades every note out over 5 ms, from the next sample. Real-time safe.
    fn cut(&mut self) {
        for voice in &mut self.voices {
            voice.release();
            voice.cut = true;
        }
    }

    /// Fills `output` with the notes now playing. Real-time safe.
    pub(crate) fn render(&mut self, output: &mut [f32]) {
        output.fill(0.0);
        for voice in &mut self.voices {
            if voice.held || voice.level > 0.0 {
                let release = if voice.cut { self.attack } else { self.release };
                voice.add_to(output, self.attack, release);
            }
        }
    }
}

impl SynthKeys {
    /// Presses a key. Notes and velocities use the MIDI range of 0 to 127, and
    /// higher values count as 127. Note 69 is the A at 440 Hz.
    ///
    /// As in MIDI, a velocity of 0 releases the key.
    pub fn note_on(&mut self, note: u8, velocity: u8) -> Result<(), NoteQueueFull> {
        if velocity == 0 {
            return self.note_off(note);
        }
        self.send(NoteEvent::On {
            note: note.min(127),
            velocity: velocity.min(127),
        })
    }

    /// Releases a key, and the note fades out.
    pub fn note_off(&mut self, note: u8) -> Result<(), NoteQueueFull> {
        self.send(NoteEvent::Off {
            note: note.min(127),
        })
    }

    fn send(&mut self, event: NoteEvent) -> Result<(), NoteQueueFull> {
        self.notes.push(event).map_err(|_| NoteQueueFull)
    }
}

impl Node for Synth {
    fn process(&mut self, _inputs: &[Stereo<'_>], output: StereoMut<'_>) {
        // The limit stops a busy sender from holding up the sound.
        for _ in 0..NOTE_QUEUE {
            match self.notes.pop() {
                Some(NoteEvent::On { note, velocity }) => self.start(note, velocity),
                Some(NoteEvent::Off { note }) => self.stop(note),
                None => break,
            }
        }
        output.both(|output| self.render(output));
    }

    fn silence(&mut self) {
        self.reset();
    }
}

/// As a device, it is played by events and ignores its [`SynthKeys`].
impl Device for Synth {
    fn descriptor(&self) -> Arc<DeviceDescriptor> {
        Arc::new(DeviceDescriptor {
            id: "freequency.test-synth".into(),
            name: "Test synth".into(),
            kind: DeviceKind::Instrument,
            parameters: Vec::new(),
        })
    }

    /// # Panics
    ///
    /// Panics unless the sample rate is a positive number.
    fn prepare(&mut self, config: &ProcessConfig) {
        check_sample_rate(config.sample_rate);
        self.sample_rate = config.sample_rate;
        self.attack = level_step(ATTACK_SECONDS, config.sample_rate);
        self.release = level_step(RELEASE_SECONDS, config.sample_rate);
    }

    fn process(&mut self, context: ProcessContext<'_>) {
        let events = context.events;
        context.output.both(|output| {
            let mut rest = output;
            let mut done = 0;
            for TimedEvent { frame, event } in events {
                // The limit means that this cannot panic, whatever the frame is.
                let frames = frame.saturating_sub(done).min(rest.len());
                let (now, later) = rest.split_at_mut(frames);
                self.render(now);
                rest = later;
                done += frames;
                match *event {
                    DeviceEvent::NoteOn {
                        key,
                        pitch,
                        velocity,
                    } => self.start_key(key, pitch, velocity),
                    DeviceEvent::NoteOff { key } => self.stop_key(key),
                    // It has no parameters, and ignores both wheels.
                    DeviceEvent::SetParameter { .. }
                    | DeviceEvent::Join { .. }
                    | DeviceEvent::LetGoKept
                    | DeviceEvent::Bend { .. }
                    | DeviceEvent::Wheel { .. }
                    | DeviceEvent::Pressure { .. }
                    | DeviceEvent::MoveNote { .. } => {}
                    DeviceEvent::Cut => self.cut(),
                }
            }
            self.render(rest);
        });
    }

    fn reset(&mut self) {
        self.voices = [Voice::default(); VOICES];
        self.started = 0;
    }

    fn latency_samples(&self) -> u32 {
        0
    }

    fn tail(&self) -> Tail {
        let samples = RELEASE_SECONDS * self.sample_rate;
        // Each step of the fade is rounded, by up to half of an `f32`'s smallest
        // step below 1, which is 2^-25. This allows for twice as much, every time.
        let rounding = samples * samples * f64::from(f32::EPSILON) / 2.0;
        Tail::Samples((samples + rounding).ceil() as u64 + 1)
    }
}

impl Voice {
    fn press(
        &mut self,
        key: Option<NoteKey>,
        note: u8,
        velocity: u8,
        started: u64,
        sample_rate: f64,
    ) {
        let frequency = 440.0 * ((f64::from(note) - 69.0) / 12.0).exp2();
        self.key = key;
        self.note = note;
        self.held = true;
        self.cut = false;
        self.started = started;
        // The limit only matters at very low sample rates.
        self.increment = (frequency / sample_rate).min(0.5);
        self.target = f32::from(velocity) / 127.0;
    }

    fn release(&mut self) {
        self.held = false;
        self.target = 0.0;
    }

    fn add_to(&mut self, output: &mut [f32], attack: f32, release: f32) {
        for sample in output {
            self.level = if self.level < self.target {
                (self.level + attack).min(self.target)
            } else {
                (self.level - release).max(self.target)
            };
            // The first three harmonics, at levels of 1, 1/2 and 1/4. This is
            // sin x + sin 2x / 2 + sin 3x / 4, rearranged to need one sine.
            let (sin, cos) = (self.phase * TAU).sin_cos();
            let wave = sin * (1.75 + cos - sin * sin);
            *sample += wave as f32 * self.level * VOICE_GAIN;
            self.phase = advance(self.phase, self.increment);
        }
    }
}

/// Moves a phase on, keeping it from 0 up to 1. `increment` is at most 0.5.
fn advance(phase: f64, increment: f64) -> f64 {
    let next = phase + increment;
    if next >= 1.0 { next - 1.0 } else { next }
}

/// How far a level moves for each sample, to go from 0 to 1 in this time.
fn level_step(seconds: f64, sample_rate: f64) -> f32 {
    (1.0 / (seconds * sample_rate)) as f32
}

pub(crate) fn check_sample_rate(sample_rate: f64) {
    assert!(
        sample_rate > 0.0 && sample_rate.is_finite(),
        "the sample rate must be a positive number"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::{EventBuffer, Transport};
    use crate::engine::tests::heap_calls;

    const RATE: f64 = 48_000.0;

    fn run(node: &mut impl Node, frames: usize) -> Vec<f32> {
        let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
        let out = StereoMut {
            left: &mut left,
            right: &mut right,
        };
        node.process(&[], out);
        assert_eq!(left, right);
        left
    }

    fn peak(samples: &[f32]) -> f32 {
        samples.iter().fold(0.0, |peak, s| peak.max(s.abs()))
    }

    /// The largest jump between neighbouring samples.
    fn largest_step(samples: &[f32]) -> f32 {
        samples
            .windows(2)
            .fold(0.0, |step, pair| step.max((pair[1] - pair[0]).abs()))
    }

    #[test]
    fn sine_has_the_right_pitch_and_level() {
        // One cycle takes four samples.
        let out = run(&mut Sine::new(RATE, RATE / 4.0, 0.5), 8);
        for (sample, expected) in out.iter().zip([0.0, 0.5, 0.0, -0.5, 0.0, 0.5, 0.0, -0.5]) {
            assert!((sample - expected).abs() < 1e-6, "{out:?}");
        }
    }

    #[test]
    fn sine_does_not_depend_on_block_size() {
        let whole = run(&mut Sine::new(RATE, 440.0, 1.0), 96);
        let mut sine = Sine::new(RATE, 440.0, 1.0);
        let parts: Vec<_> = (0..3).flat_map(|_| run(&mut sine, 32)).collect();
        assert_eq!(whole, parts);
    }

    #[test]
    fn mix_adds_its_inputs() {
        let (mut left, mut right) = ([9.0; 2], [9.0; 2]);
        let mut out = StereoMut {
            left: &mut left,
            right: &mut right,
        };
        let inputs = [
            Stereo {
                left: &[1.0, 2.0],
                right: &[10.0, 20.0],
            },
            Stereo {
                left: &[3.0, 4.0],
                right: &[30.0, 40.0],
            },
        ];
        Mix::new(0.5).process(&inputs, out.reborrow());
        assert_eq!(
            (&*out.left, &*out.right),
            (&[2.0, 3.0][..], &[20.0, 30.0][..])
        );
        Mix::new(0.5).process(&[], out);
        assert_eq!((left, right), ([0.0; 2], [0.0; 2]));
    }

    #[test]
    fn synth_plays_a_note_until_it_is_released() {
        let (mut synth, mut keys) = Synth::new(RATE);
        assert_eq!(peak(&run(&mut synth, 1_000)), 0.0);
        keys.note_on(69, 127).unwrap();
        assert!(peak(&run(&mut synth, 4_800)) > 0.1);
        // It holds for as long as the key is down.
        assert!(peak(&run(&mut synth, 4_800)) > 0.1);
        keys.note_off(69).unwrap();
        run(&mut synth, 24_000);
        assert_eq!(peak(&run(&mut synth, 1_000)), 0.0);
    }

    #[test]
    fn a_velocity_of_0_releases_the_key() {
        let (mut synth, mut keys) = Synth::new(RATE);
        keys.note_on(69, 127).unwrap();
        run(&mut synth, 1_000);
        assert!(synth.voices.iter().any(|voice| voice.held));
        keys.note_on(69, 0).unwrap();
        // A key that was never pressed must not take a voice either.
        keys.note_on(70, 0).unwrap();
        run(&mut synth, 24_000);
        assert!(synth.voices.iter().all(|voice| !voice.held));
        assert_eq!(peak(&run(&mut synth, 1_000)), 0.0);
    }

    #[test]
    fn synth_plays_the_right_pitch() {
        let (mut synth, mut keys) = Synth::new(RATE);
        keys.note_on(69, 127).unwrap();
        let out = run(&mut synth, 48_000);
        let rises = out.windows(2).filter(|p| p[0] < 0.0 && p[1] >= 0.0).count();
        assert!((439..=441).contains(&rises), "{rises} cycles");
    }

    #[test]
    fn synth_never_clicks_or_gets_too_loud() {
        // A low note, so its own waveform moves slowly between samples.
        let (mut synth, mut keys) = Synth::new(RATE);
        keys.note_on(24, 127).unwrap();
        let mut out = run(&mut synth, 1_000);
        let before = largest_step(&out);
        keys.note_off(24).unwrap();
        out.extend(run(&mut synth, 100));
        // Playing it again while it fades, more quietly, must not jump.
        keys.note_on(24, 60).unwrap();
        out.extend(run(&mut synth, 1_000));
        assert!(largest_step(&out) <= before + 0.01);
        // More notes than voices, so some voices are reused.
        for note in 24..36 {
            keys.note_on(note, 127).unwrap();
        }
        assert!(peak(&run(&mut synth, 48_000)) <= 1.0);
    }

    /// Plays a synth as a device, and checks that it never uses the heap.
    fn play(synth: &mut Synth, events: &[TimedEvent], frames: usize) -> Vec<f32> {
        let (mut left, mut right) = (vec![9.0; frames], vec![9.0; frames]);
        let mut sent = EventBuffer::new(0);
        let context = ProcessContext {
            inputs: &[],
            output: StereoMut {
                left: &mut left,
                right: &mut right,
            },
            events,
            sent: &mut sent,
            transport: Transport {
                playing: false,
                bpm: 120.0,
                position: 0.0,
            },
        };
        assert_eq!(heap_calls(|| Device::process(synth, context)), 0);
        assert_eq!(left, right);
        left
    }

    fn on(frame: usize, key: u32, pitch: u8) -> TimedEvent {
        let event = DeviceEvent::NoteOn {
            key: NoteKey(key),
            pitch,
            velocity: 100,
        };
        TimedEvent { frame, event }
    }

    fn off(frame: usize, key: u32) -> TimedEvent {
        let event = DeviceEvent::NoteOff { key: NoteKey(key) };
        TimedEvent { frame, event }
    }

    #[test]
    fn events_after_the_last_sample_and_in_empty_blocks_still_apply() {
        let synth = || Synth::new(RATE).0;
        let expected = play(&mut synth(), &[on(0, 1, 60)], 100);
        assert!(peak(&expected) > 0.0);
        let mut late = synth();
        assert_eq!(peak(&play(&mut late, &[on(10, 1, 60)], 10)), 0.0);
        assert_eq!(play(&mut late, &[], 100), expected);
        let mut empty = synth();
        play(&mut empty, &[on(0, 1, 60)], 0);
        assert_eq!(play(&mut empty, &[], 100), expected);
    }

    #[test]
    fn a_device_note_ends_only_with_its_own_key() {
        let (mut synth, _) = Synth::new(RATE);
        // The same pitch twice.
        play(&mut synth, &[on(0, 1, 60), on(0, 2, 60)], 1_000);
        let held = |synth: &Synth| synth.voices.iter().filter(|voice| voice.held).count();
        assert_eq!(held(&synth), 2);
        play(&mut synth, &[off(0, 3), off(0, 1), off(0, 1)], 10_000);
        assert_eq!(held(&synth), 1);
        assert!(peak(&play(&mut synth, &[], 1_000)) > 0.05);
        // More notes than voices. The oldest loses its voice, so its end is ignored.
        let notes: Vec<_> = (3..11).map(|key| on(0, key, 60 + key as u8)).collect();
        play(&mut synth, &notes, 10);
        play(&mut synth, &[off(0, 2)], 10);
        assert_eq!(held(&synth), VOICES);
    }

    #[test]
    fn a_device_note_takes_the_best_voice() {
        // Each voice: the pitch, whether it is held, its level and when it started.
        let choose = |voices: &[(u8, bool, f32, u64)]| {
            let (mut synth, _) = Synth::new(RATE);
            // The rest are held and newer.
            for voice in &mut synth.voices {
                (voice.held, voice.started) = (true, 100);
            }
            for (voice, &(note, held, level, started)) in synth.voices.iter_mut().zip(voices) {
                (voice.note, voice.held) = (note, held);
                (voice.level, voice.started) = (level, started);
            }
            synth.started = 100;
            play(&mut synth, &[on(0, 7, 60)], 0);
            let new = |voice: &Voice| voice.key == Some(NoteKey(7));
            synth.voices.iter().position(new).unwrap()
        };
        let (fading_same, silent) = ((60, false, 0.5, 9), (60, false, 0.0, 8));
        let (fading, held) = ((61, false, 0.5, 7), (60, true, 0.5, 6));
        assert_eq!(choose(&[held, fading, silent, fading_same]), 3);
        assert_eq!(choose(&[held, fading, silent]), 2);
        assert_eq!(choose(&[held, fading]), 1);
        assert_eq!(choose(&[(61, true, 0.5, 7), held]), 1);
        // The one that started longest ago, then the first.
        for kind in [fading_same, silent, fading, held] {
            let at = |started| (kind.0, kind.1, kind.2, started);
            assert_eq!(choose(&[at(5), at(3), at(3), at(4)]), 1);
        }
    }

    #[test]
    fn reset_silences_a_synth_at_once() {
        let (mut synth, _) = Synth::new(RATE);
        let first = play(&mut synth, &[on(0, 1, 60), on(9, 2, 64)], 1_000);
        assert!(peak(&first) > 0.05);
        synth.reset();
        assert_eq!(peak(&play(&mut synth, &[], 1_000)), 0.0);
        assert_eq!(
            play(&mut synth, &[on(0, 1, 60), on(9, 2, 64)], 1_000),
            first
        );
    }

    #[test]
    fn preparing_a_synth_changes_its_sample_rate() {
        let (mut prepared, _) = Synth::new(8_000.0);
        prepared.prepare(&ProcessConfig {
            sample_rate: RATE,
            max_frames: 64,
        });
        let events = [on(0, 1, 60), off(900, 1)];
        let expected = play(&mut Synth::new(RATE).0, &events, 2_000);
        assert!(peak(&expected) > 0.05);
        assert_eq!(play(&mut prepared, &events, 2_000), expected);
        assert_eq!(prepared.latency_samples(), 0);
    }

    #[test]
    fn a_synth_is_silent_after_its_tail() {
        let rates = [8_000.0, 44_100.0, 48_000.0, 96_000.0, 192_000.0, 768_000.0];
        for rate in rates.into_iter().take(if cfg!(miri) { 1 } else { 6 }) {
            let (mut synth, _) = Synth::new(rate);
            let Tail::Samples(tail) = synth.tail() else {
                panic!("a synth fades out");
            };
            let mut loudest = on(0, 1, 60);
            if let DeviceEvent::NoteOn { velocity, .. } = &mut loudest.event {
                *velocity = 127;
            }
            // The attack takes 5 ms.
            play(&mut synth, &[loudest], (rate * 0.01) as usize);
            assert!(synth.voices.iter().any(|voice| voice.level == 1.0));
            play(&mut synth, &[off(0, 1)], tail as usize);
            assert!(
                synth.voices.iter().all(|voice| voice.level == 0.0),
                "{rate}"
            );
            assert_eq!(peak(&play(&mut synth, &[], 100)), 0.0);
            // It is not far too long either.
            assert!(
                tail as f64 <= rate * RELEASE_SECONDS * 1.01 + 2.0,
                "{rate}: {tail}"
            );
        }
    }

    #[test]
    fn synth_reports_when_notes_arrive_too_fast() {
        let (mut synth, mut keys) = Synth::new(RATE);
        let accepted = (0..1_000)
            .take_while(|_| keys.note_on(60, 100).is_ok())
            .count();
        assert!((1..1_000).contains(&accepted));
        run(&mut synth, 1);
        assert_eq!(keys.note_off(60), Ok(()));
    }
}
