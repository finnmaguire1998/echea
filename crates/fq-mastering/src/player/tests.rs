use std::path::PathBuf;

use fq_master::{Aim, Finished, Song, Source, finish, render};

use super::*;
use crate::testing::{memory_uses, song};

const FRAMES: usize = 48_000;

struct Made {
    spec: Spec,
    finished: Finished,
    /// What `fq_master::render` gives.
    rendered: [Vec<f32>; 2],
}

fn made(hertz: f32, level: f32, aim: Aim) -> Made {
    let sound = Arc::new(song(hertz, level, 1.0));
    let settings = Song::new(1, "Test", Source::File(PathBuf::from("test.wav")));
    let mix = [&sound.left[..], &sound.right];
    let finished = finish(&settings, aim, mix, RATE, &mut |_| true).unwrap();
    let rendered = render(&settings, &finished, mix, RATE, &mut |_| true).unwrap();
    let spec = Spec {
        sound,
        rate: RATE,
        song: settings,
        trim_db: finished.trim_db,
        louder_db: finished.louder_db,
    };
    Made {
        spec,
        finished,
        rendered,
    }
}

struct Rig {
    node: Node,
    link: Link,
    number: u64,
    left: Vec<f32>,
    right: Vec<f32>,
}

impl Rig {
    fn new() -> Self {
        let (node, link) = node(RATE);
        Self {
            node,
            link,
            number: 0,
            left: Vec::new(),
            right: Vec::new(),
        }
    }

    fn send(&mut self, command: Command) {
        self.number += 1;
        assert!(self.link.commands.push((self.number, command)).is_ok());
    }

    /// Plays this many samples in blocks of this length, and keeps what comes out.
    fn play(&mut self, frames: usize, block: usize) {
        let mut done = 0;
        while done < frames {
            let length = block.min(frames - done);
            let (mut left, mut right) = (vec![0.5; length], vec![0.5; length]);
            let before = memory_uses();
            self.node.process(&mut left, &mut right);
            assert_eq!(memory_uses(), before, "the audio thread used memory");
            self.left.extend(left);
            self.right.extend(right);
            done += length;
        }
    }
}

/// The largest step from one sample to the next.
fn step(samples: &[f32]) -> f32 {
    let steps = samples.windows(2).map(|pair| (pair[1] - pair[0]).abs());
    steps.fold(0.0, f32::max)
}

#[test]
fn what_plays_as_finished_is_what_is_rendered_sample_for_sample() {
    let made = made(220.0, 0.3, Aim::Loud);
    assert!(made.finished.louder_db > 0.0, "the limiter has work to do");
    for block in [256, 97, 4_096] {
        let mut rig = Rig::new();
        rig.send(Command::Load(made.spec.deck(), 0));
        rig.send(Command::Play);
        rig.play(FRAMES, block);
        assert!(rig.left == made.rendered[0], "left, in blocks of {block}");
        assert!(rig.right == made.rendered[1], "right, in blocks of {block}");
        // It played once, stopped, and went back to the start.
        rig.play(256, block);
        assert!(rig.left[FRAMES..].iter().all(|sample| *sample == 0.0));
        assert!(!rig.link.shared.playing.load(Ordering::Relaxed));
        assert_eq!(rig.link.shared.position.load(Ordering::Relaxed), 0);
    }
}

#[test]
fn original_is_the_song_as_it_came() {
    let made = made(220.0, 0.3, Aim::Loud);
    let mut rig = Rig::new();
    rig.send(Command::Listen(Listen {
        finished: false,
        ..Listen::default()
    }));
    rig.send(Command::Load(made.spec.deck(), 0));
    rig.send(Command::Play);
    rig.play(FRAMES, 256);
    assert!(rig.left == made.spec.sound.left);
    assert!(rig.right == made.spec.sound.right);
}

#[test]
fn switching_is_done_within_20_ms_at_the_same_place_without_a_click() {
    // Quiet, so that the finished sound is far louder than the original.
    let made = made(220.0, 0.05, Aim::Loud);
    let mut rig = Rig::new();
    rig.send(Command::Load(made.spec.deck(), 0));
    rig.send(Command::Play);
    // A quarter of the way through a wave, where the two sounds are furthest apart.
    rig.play(4_855, 256);
    rig.send(Command::Listen(Listen {
        finished: false,
        ..Listen::default()
    }));
    rig.play(4_800, 256);
    let after = 4_855 + 960;
    assert!(rig.left[after..] == made.spec.sound.left[after..9_655]);
    // No larger than the steps of the two sounds themselves, and a little for the switch.
    let most = step(&made.rendered[0]).max(step(&made.spec.sound.left));
    assert!(step(&rig.left) < most * 1.1, "{} {most}", step(&rig.left));
}

#[test]
fn moving_changing_the_song_and_stopping_never_click() {
    let loud = made(220.0, 0.3, Aim::Loud);
    let other = made(331.0, 0.2, Aim::Gentle);
    let mut rig = Rig::new();
    rig.send(Command::Load(loud.spec.deck(), 0));
    rig.send(Command::Play);
    rig.play(4_800, 256);
    // Each of these would jump by a good part of full level.
    rig.send(Command::Seek(30_017));
    rig.play(4_800, 256);
    rig.send(Command::Load(other.spec.deck(), 12_345));
    rig.play(4_800, 97);
    rig.send(Command::Pause);
    rig.play(2_400, 256);
    rig.send(Command::Play);
    rig.play(2_400, 256);
    rig.send(Command::Unload);
    rig.play(2_400, 256);
    let most = step(&loud.rendered[0]).max(step(&other.rendered[0]));
    let fade = 1.0 / (FADE_SECONDS * RATE as f32);
    assert!(step(&rig.left) <= most + fade, "{} {most}", step(&rig.left));
    // Old songs came back to be freed here.
    assert!(rig.link.old.pop().is_some());
    assert!(rig.link.old.pop().is_some());
}

#[test]
fn after_a_jump_it_carries_on_from_the_place_that_was_asked_for() {
    let made = made(220.0, 0.3, Aim::Balanced);
    let mut rig = Rig::new();
    rig.send(Command::Listen(Listen {
        finished: false,
        ..Listen::default()
    }));
    rig.send(Command::Load(made.spec.deck(), 0));
    rig.send(Command::Play);
    rig.send(Command::Seek(24_000));
    rig.play(1_000, 256);
    // 5 ms to fade out and 5 ms to fade back in at the new place, to within a sample.
    let at = rig.link.shared.position.load(Ordering::Relaxed);
    assert!((24_758..=24_760).contains(&at), "{at}");
    assert!(rig.left[482..] == made.spec.sound.left[at - 518..at]);
}

#[test]
fn a_jump_to_the_very_end_stops() {
    let made = made(220.0, 0.3, Aim::Balanced);
    let mut rig = Rig::new();
    rig.send(Command::Load(made.spec.deck(), 0));
    rig.send(Command::Play);
    rig.play(1_000, 256);
    rig.send(Command::Seek(FRAMES));
    rig.play(1_000, 256);
    assert!(!rig.link.shared.playing.load(Ordering::Relaxed));
    assert_eq!(rig.link.shared.position.load(Ordering::Relaxed), 0);
}

#[test]
fn gains_for_the_ears_turn_each_sound_down() {
    let made = made(220.0, 0.3, Aim::Loud);
    let mut rig = Rig::new();
    rig.send(Command::Listen(Listen {
        finished: true,
        original_gain: 1.0,
        finished_gain: 0.5,
    }));
    rig.send(Command::Load(made.spec.deck(), 0));
    rig.send(Command::Play);
    rig.play(2_000, 256);
    assert!((0..2_000).all(|i| rig.left[i] == made.rendered[0][i] * 0.5));
}

#[test]
fn a_backlog_of_jumps_gets_the_effects_ready_at_most_once_a_block() {
    let made = made(220.0, 0.3, Aim::Loud);
    let mut rig = Rig::new();
    rig.send(Command::Load(made.spec.deck(), 0));
    rig.send(Command::Play);
    rig.play(1_000, 256);
    for jump in 1..=200 {
        rig.send(Command::Seek(jump * 100));
    }
    for _ in 0..32 {
        let before = rig.node.warm_ups;
        rig.play(256, 256);
        assert!(rig.node.warm_ups - before <= 1);
    }
    assert_eq!(rig.link.shared.done.load(Ordering::Relaxed), rig.number);
}
