use std::path::PathBuf;

use fq_master::{Aim, Finished, LIMITER, Song, Source, UTILITY, finish, render};

use super::*;
use crate::sound::Sound;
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

/// Plays a second, sends these after a quarter of it, and gives back what came out.
fn changed_while_playing(made: &Made, commands: impl FnOnce(&Spec) -> Vec<Command>) -> Rig {
    let mut rig = Rig::new();
    rig.send(Command::Load(made.spec.deck(), 0));
    rig.send(Command::Play);
    rig.play(12_000, 256);
    for command in commands(&made.spec) {
        rig.send(command);
    }
    rig.play(FRAMES - 12_000, 256);
    rig
}

#[test]
fn turning_a_control_is_heard_within_50_ms_without_a_click() {
    use fq_devices::{limiter, utility};
    let made = made(220.0, 0.3, Aim::Balanced);
    let quieter = |_: &Spec| {
        vec![Command::Set {
            effect: LIMITER,
            control: limiter::CEILING.0,
            value: -12.0,
        }]
    };
    let rig = changed_while_playing(&made, quieter);
    let after = 12_000 + 2_400;
    let most = rig.left[after..]
        .iter()
        .fold(0.0_f32, |m, s| m.max(s.abs()));
    assert!(most <= 10_f32.powf(-11.9 / 20.0), "{most}");
    assert!(step(&rig.left) <= step(&made.rendered[0]) * 1.1);

    let narrow = |_: &Spec| {
        vec![Command::Set {
            effect: UTILITY,
            control: utility::WIDTH.0,
            value: 0.0,
        }]
    };
    let rig = changed_while_playing(&made, narrow);
    assert!(rig.left[after..] == rig.right[after..]);
    assert!(step(&rig.left) <= step(&made.rendered[0]) * 1.2);
}

#[test]
fn a_new_loudness_glides_in_without_a_click() {
    let made = made(220.0, 0.05, Aim::Loud);
    let rig = changed_while_playing(&made, |spec| {
        vec![Command::Loudness {
            trim_db: 0.0,
            louder_db: spec.louder_db - 6.0,
        }]
    });
    let peak = |from: usize| {
        let part = &rig.left[from..from + 4_800];
        part.iter().fold(0.0_f32, |m, s| m.max(s.abs()))
    };
    let down = 20.0 * (peak(24_000) / peak(4_800)).log10();
    assert!(down < -3.0, "{down}");
    assert!(step(&rig.left) <= step(&made.rendered[0]) * 1.1);
}

#[test]
fn turning_an_effect_off_fades_across_to_the_sound_without_it() {
    let made = made(220.0, 0.05, Aim::Loud);
    let mut without = made.spec.clone();
    without.song.effects[LIMITER].on = false;
    (without.trim_db, without.louder_db) = (0.0, 0.0);
    let rig = changed_while_playing(&made, |_| vec![Command::Swap(without.deck())]);
    // Faded across within 50 ms, and from then on exactly the sound without it.
    let mix = [&without.sound.left[..], &without.sound.right];
    let finished = Finished {
        trim_db: 0.0,
        louder_db: 0.0,
        ..made.finished
    };
    let rendered = render(&without.song, &finished, mix, RATE, &mut |_| true).unwrap();
    let after = 12_000 + 2_400;
    let off = rig.left[after..].iter().zip(&rendered[0][after..]);
    let off = off.fold(0.0_f32, |m, (a, b)| m.max((a - b).abs()));
    assert!(off < 0.002, "{off}");
    let most = step(&made.rendered[0]).max(step(&rendered[0]));
    assert!(step(&rig.left) <= most * 1.1, "{} {most}", step(&rig.left));
    // The old one came back to be freed.
    let mut rig = rig;
    assert!(rig.link.old.pop().is_some());
}

#[test]
fn several_swaps_at_once_end_with_the_last() {
    let made = made(220.0, 0.3, Aim::Balanced);
    let mut last = made.spec.clone();
    last.song.effects[UTILITY].values.insert(2, 0.0);
    let rig = changed_while_playing(&made, |spec| {
        vec![
            Command::Swap(spec.deck()),
            Command::Swap(spec.deck()),
            Command::Swap(last.deck()),
        ]
    });
    assert!(rig.left[16_000..] == rig.right[16_000..]);
}

#[test]
fn a_newer_mix_fades_in_where_the_old_one_was() {
    for finished in [true, false] {
        let old = made(220.0, 0.3, Aim::Balanced);
        let new = made(330.0, 0.3, Aim::Balanced);
        let mut rig = Rig::new();
        rig.send(Command::Listen(Listen {
            finished,
            ..Listen::default()
        }));
        rig.send(Command::Load(old.spec.deck(), 0));
        rig.send(Command::Play);
        rig.play(12_000, 256);
        rig.send(Command::Swap(new.spec.deck()));
        rig.play(12_000, 256);

        // It carried on from there, and is the new mix once it has faded across.
        assert_eq!(rig.link.shared.position.load(Ordering::Relaxed), 24_000);
        let wanted = if finished {
            &new.rendered[0]
        } else {
            &new.spec.sound.left
        };
        let off = rig.left[18_000..].iter().zip(&wanted[18_000..24_000]);
        let off = off.fold(0.0_f32, |m, (a, b)| m.max((a - b).abs()));
        assert!(off < 0.002, "{off}");
        let before = if finished {
            step(&old.rendered[0]).max(step(&new.rendered[0]))
        } else {
            step(&old.spec.sound.left).max(step(&new.spec.sound.left))
        };
        assert!(
            step(&rig.left) <= before * 1.2,
            "a click: {}",
            step(&rig.left)
        );
    }
}

#[test]
fn a_newer_mix_that_ends_before_here_stops_at_the_start() {
    let old = made(220.0, 0.3, Aim::Balanced);
    let mut short = old.spec.clone();
    short.sound = Arc::new(song(330.0, 0.3, 0.1));
    let mut rig = Rig::new();
    rig.send(Command::Load(old.spec.deck(), 0));
    rig.send(Command::Play);
    rig.play(12_000, 256);

    rig.send(Command::Swap(short.deck()));
    rig.play(512, 256);

    assert!(!rig.link.shared.playing.load(Ordering::Relaxed));
    assert_eq!(rig.link.shared.position.load(Ordering::Relaxed), 0);
    assert!(rig.left[12_000..].iter().all(|sample| *sample == 0.0));
}

#[test]
fn every_card_control_is_heard_within_50_ms_without_a_click() {
    use fq_devices::{compressor, equaliser, utility};
    use fq_master::{COMPRESSOR, EQUALISER};

    let made = made(220.0, 0.3, Aim::Balanced);
    let mut start = made.spec.clone();
    // A point at the tone, for the equaliser, and a compressor that has work to do.
    start.song.effects[EQUALISER]
        .values
        .insert(equaliser::frequency(0).0, 220.0);
    start.song.effects[EQUALISER]
        .values
        .insert(equaliser::on(0).0, 1.0);
    start.song.effects[COMPRESSOR]
        .values
        .insert(compressor::STARTS_AT.0, -24.0);
    let changes: [(&str, usize, fq_engine::device::ParameterId, f32); 5] = [
        ("a point", EQUALISER, equaliser::gain(0), 9.0),
        ("Starts at", COMPRESSOR, compressor::STARTS_AT, -40.0),
        ("Strength", COMPRESSOR, compressor::STRENGTH, 8.0),
        ("Bass in middle", UTILITY, utility::BASS_IN_MIDDLE, 1.0),
        ("Width", UTILITY, utility::WIDTH, 2.0),
    ];
    for (name, effect, control, value) in changes {
        let mut changed = start.clone();
        changed.song.effects[effect].values.insert(control.0, value);
        // Low bass that is opposite on the two sides, for bringing it to the middle.
        let mut start = start.clone();
        if name == "Bass in middle" {
            let low = song(60.0, 0.3, 1.0);
            let sound = Sound {
                right: low.left.iter().map(|sample| -sample).collect(),
                left: low.left.clone(),
            };
            start.sound = Arc::new(sound);
            changed.sound = start.sound.clone();
        }
        let commands = turns(&start, &changed).expect(name);

        let mut rig = Rig::new();
        rig.send(Command::Load(start.deck(), 0));
        rig.send(Command::Play);
        rig.play(12_000, 256);
        for command in commands {
            rig.send(command);
        }
        rig.play(12_000, 256);
        let mut as_it_was = Rig::new();
        as_it_was.send(Command::Load(start.deck(), 0));
        as_it_was.send(Command::Play);
        as_it_was.play(24_000, 256);

        let sides = [(&rig.left, &as_it_was.left), (&rig.right, &as_it_was.right)];
        let differs = sides.iter().any(|(a, b)| {
            let part = a[14_400..].iter().zip(&b[14_400..]);
            part.fold(0.0_f32, |m, (a, b)| m.max((a - b).abs())) > 0.001
        });
        assert!(differs, "{name} is not heard");
        let most = step(&as_it_was.left).max(step(&rig.left[18_000..]));
        assert!(step(&rig.left) <= most * 1.2, "{name} clicks");
    }
}
