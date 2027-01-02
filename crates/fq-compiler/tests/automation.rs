//! Checks that the lines of a song are heard, whatever they belong to.

use fq_compiler::automation::{Hands, Scale, mix_scale};
use fq_compiler::{Playback, Sides, Sounds, playback, render_offline, render_to_end};
use fq_devices::{
    arpeggiator, cloud, compressor, crush, drive, drum_kit, echo, equaliser, filter, halo, limiter,
    one_drum, reverb, sampler, smear, soften_s, synth, tone, utility,
};
use fq_engine::device::{Device, ParameterKind};
use fq_model::automation::{Owner, PAN, Point, Target, VOLUME};
use fq_model::{
    Chain, Clip, ClipTimes, Command, ControlId, DeviceId, Effect, LoopRange, Note, Pad, PadId,
    PadInfo, Song, Track, TrackId,
};
use fq_time::{TICKS_PER_QUARTER, TICKS_PER_SIXTEENTH, bar_start};

const RATE: u32 = 48_000;
/// The samples in a quarter note, at the tempo that a new song has.
const QUARTER: usize = 24_000;
const EFFECTS: [&str; 14] = [
    cloud::ID,
    compressor::ID,
    crush::ID,
    drive::ID,
    echo::ID,
    equaliser::ID,
    filter::ID,
    halo::ID,
    limiter::ID,
    reverb::ID,
    smear::ID,
    soften_s::ID,
    tone::ID,
    utility::ID,
];

/// A track with this instrument, and two notes in every eighth of its two bars.
fn song(kind: &str) -> (Song, TrackId) {
    let mut song = Song::default();
    let first = song.tracks().next().unwrap().0;
    let (track, clip) = (song.new_track_id(), song.new_clip_id());
    let new = Track::new(song.new_track_info(), song.new_device_id())
        .with_kind(kind)
        .with_clip(clip, Clip::new(ClipTimes::new(0, bar_start(2))));
    song.apply(Command::AddTrack(track, 1, Box::new(new)))
        .unwrap();
    song.apply(Command::RemoveTrack(first)).unwrap();
    for step in 0..16 {
        for pitch in [48, 55] {
            let note = Note {
                pitch,
                velocity: 100,
                start: 2 * step * TICKS_PER_SIXTEENTH,
                length: TICKS_PER_SIXTEENTH,
            };
            song.apply(Command::AddNote(clip, song.new_note_id(), note))
                .unwrap();
        }
    }
    (song, track)
}

fn add_effect(song: &mut Song, chain: Chain, kind: &str) -> DeviceId {
    let id = song.new_device_id();
    let effect = Box::new(Effect::new(kind));
    song.apply(Command::AddEffect(chain, id, 0, effect))
        .unwrap();
    id
}

fn add_pad(song: &mut Song, track: TrackId, kind: &str) -> (PadId, DeviceId) {
    let (pad, device) = (song.new_pad_id(), song.new_device_id());
    let info = PadInfo {
        note: 48,
        name: "Pad".into(),
        color: 1,
        volume_db: 0.0,
        pan: 0.0,
        muted: false,
        cut_by: Default::default(),
    };
    let new = Box::new(Pad::new(info, device).with_kind(kind));
    song.apply(Command::AddPad(track, pad, new)).unwrap();
    (pad, device)
}

/// Gives a control these points and no others.
fn draw(song: &mut Song, target: Target, points: &[Point]) {
    let all = 0..Song::LONGEST + 1;
    song.apply(Command::SetPoints(target, all, points.to_vec()))
        .unwrap();
}

fn make(_: TrackId, track: &Track) -> Box<dyn Device> {
    fq_devices::create(track.kind()).unwrap()
}

fn render(song: &Song, block: usize, frames: usize) -> Sides {
    render_offline(song, &Sounds::default(), 0, make, RATE, block, frames).unwrap()
}

fn step(playback: &mut Playback, frames: usize) -> Vec<f32> {
    let (mut left, mut right) = (vec![0.0; frames], vec![0.0; frames]);
    playback.engine.render(&mut left, &mut right);
    playback.band.collect_garbage();
    left
}

/// Updates and plays until the engine has everything.
fn settle(playback: &mut Playback, song: &Song) {
    for _ in 0..1_000 {
        if playback.band.update(song, &Sounds::default()).unwrap() {
            return;
        }
        step(playback, 64);
    }
    panic!("the engine never had everything");
}

fn loudest(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0, |high, s| high.max(s.abs()))
}

/// A value that is far from the one that a control starts with.
fn other_value(kind: &ParameterKind) -> f32 {
    match kind {
        ParameterKind::Number { default, .. } => {
            let scale = Scale::of(kind);
            let far = if scale.along(*default) < 0.5 {
                0.9
            } else {
                0.1
            };
            scale.value(far)
        }
        ParameterKind::Switch { default } => f32::from(u8::from(!default)),
        ParameterKind::Choice { names, default } => ((default + 1) % names.len()) as f32,
    }
}

/// Compares a line that stays at one value with a knob that was left there, for every control
/// of a device. Returns how many of them can be heard.
fn lines_sound_like_knobs(song: &Song, device: DeviceId, kind: &str) -> usize {
    let plain = render(song, 256, QUARTER);
    let descriptor = fq_devices::create(kind).unwrap().descriptor();
    let mut heard = 0;
    for parameter in &descriptor.parameters {
        let id = ControlId(parameter.id.0);
        let value = other_value(&parameter.kind);
        let mut turned = song.clone();
        turned
            .apply(Command::SetControl(device, id, Some(value)))
            .unwrap();
        let mut drawn = song.clone();
        draw(
            &mut drawn,
            Target::device(device, id),
            &[Point::new(0, value)],
        );
        let turned = render(&turned, 256, QUARTER);
        assert!(
            turned == render(&drawn, 256, QUARTER),
            "{kind}: {} at {value}",
            parameter.name
        );
        heard += usize::from(turned != plain);
    }
    heard
}

#[test]
fn every_control_of_every_built_in_device_follows_a_line() {
    let mut heard = 0;
    for kind in [synth::ID, drum_kit::ID]
        .into_iter()
        .chain(one_drum::IDS.iter().map(|(_, id)| *id))
    {
        let (song, track) = song(kind);
        let device = song.track(track).unwrap().instrument().0;
        heard += lines_sound_like_knobs(&song, device, kind);
    }
    for kind in EFFECTS.into_iter().chain([arpeggiator::ID]) {
        let (mut song, track) = song(synth::ID);
        let device = add_effect(&mut song, Chain::Track(track), kind);
        heard += lines_sound_like_knobs(&song, device, kind);
    }
    let (mut song, track) = song(Track::RACK);
    let (pad, device) = add_pad(&mut song, track, synth::ID);
    heard += lines_sound_like_knobs(&song, device, synth::ID);
    let device = add_effect(&mut song, Chain::Pad(pad), filter::ID);
    heard += lines_sound_like_knobs(&song, device, filter::ID);
    // Some do nothing while another control is off.
    assert!(heard > 100, "{heard}");
    // This has no sound of its own, but must at least take lines.
    let descriptor = fq_devices::create(sampler::ID).unwrap().descriptor();
    assert!(!descriptor.parameters.is_empty());
}

#[test]
fn the_volume_and_the_pan_of_tracks_and_pads_follow_lines() {
    let (mut song, track) = song(Track::RACK);
    let (pad, _) = add_pad(&mut song, track, synth::ID);
    for owner in [Owner::Track(track), Owner::Pad(pad)] {
        for (control, value) in [(VOLUME, -20.0), (PAN, 0.7)] {
            let mut turned = song.clone();
            let (volume, pan) = match control {
                VOLUME => (value, 0.0),
                _ => (0.0, value),
            };
            let command = match owner {
                Owner::Pad(_) => {
                    let mut info = song.pad(pad).unwrap().info().clone();
                    (info.volume_db, info.pan) = (volume, pan);
                    Command::ChangePad(pad, info)
                }
                _ => {
                    let mut info = song.track(track).unwrap().info().clone();
                    (info.volume_db, info.pan) = (volume, pan);
                    Command::ChangeTrack(track, info)
                }
            };
            turned.apply(command).unwrap();
            let mut drawn = song.clone();
            let target = Target::new(owner, control);
            draw(&mut drawn, target, &[Point::new(0, value)]);
            let (drawn, turned) = (render(&drawn, 256, QUARTER), render(&turned, 256, QUARTER));
            assert!(drawn == turned, "{target:?}");
            assert!(turned != render(&song, 256, QUARTER));
        }
    }
    assert!(mix_scale(ControlId(3)).is_none());
}

/// A song whose volume, filter and synth all move.
fn moving() -> Song {
    let (mut song, track) = song(synth::ID);
    let filter = add_effect(&mut song, Chain::Track(track), filter::ID);
    let bar = bar_start(1);
    let volume = Target::new(Owner::Track(track), VOLUME);
    let points = [
        Point::new(0, -30.0).bent(0.5),
        Point::new(bar, 0.0),
        Point::new(bar + 1, -12.0).held(),
    ];
    draw(&mut song, volume, &points);
    let descriptor = fq_devices::create(filter::ID).unwrap().descriptor();
    let slides = |kind: &ParameterKind| matches!(kind, ParameterKind::Number { .. });
    let sweep = (descriptor.parameters.iter()).find(|parameter| slides(&parameter.kind));
    let sweep = sweep.unwrap();
    let scale = Scale::of(&sweep.kind);
    let target = Target::device(filter, ControlId(sweep.id.0));
    let points = [
        Point::new(0, scale.value(0.9)),
        Point::new(bar / 3, scale.value(0.3)),
        Point::new(bar, scale.value(0.8)),
    ];
    draw(&mut song, target, &points);
    song
}

#[test]
fn a_moving_song_hardly_depends_on_the_size_of_the_blocks() {
    let song = moving();
    let frames = 5 * QUARTER;
    let expected = render(&song, 256, frames);
    assert!(loudest(&expected.0) > 0.05);
    for block in [64, 333, 4_096] {
        let heard = render(&song, block, frames);
        let pairs = expected.0.iter().zip(&heard.0);
        let most = pairs.fold(0.0_f32, |most, (a, b)| most.max((a - b).abs()));
        assert!(most < 1e-4, "{block}: {most}");
    }
}

#[test]
fn an_exported_song_has_its_lines() {
    let song = moving();
    let played = render(&song, 256, 8 * QUARTER);
    let exported = render_to_end(&song, &Sounds::default(), make, RATE, &mut |_| true);
    let exported = exported.unwrap().unwrap();
    assert!(exported.0[..8 * QUARTER] == played.0[..]);
}

/// How loud each quarter note is, once the volume has got there from the one before.
fn quarters(sound: &[f32]) -> Vec<f32> {
    let quarters = sound.chunks(QUARTER);
    quarters.map(|quarter| loudest(&quarter[960..])).collect()
}

#[test]
fn a_loop_and_a_jump_take_the_value_of_the_new_place() {
    let (mut song, track) = song(synth::ID);
    let volume = Target::new(Owner::Track(track), VOLUME);
    let points = [Point::new(0, 0.0).held(), Point::new(bar_start(1), -40.0)];
    draw(&mut song, volume, &points);
    let range = LoopRange {
        on: true,
        start: bar_start(1) - TICKS_PER_QUARTER,
        length: 2 * TICKS_PER_QUARTER,
    };
    song.apply(Command::SetLoop(range)).unwrap();
    let mut playback = playback(RATE, 256, make);
    playback.band.play_from(range.start);
    settle(&mut playback, &song);
    let sound: Vec<_> = (0..4 * QUARTER / 240)
        .flat_map(|_| step(&mut playback, 240))
        .collect();
    let loud = quarters(&sound);
    for quarter in [0, 2] {
        // A synth's notes are not all equally loud.
        assert!(loud[quarter] > 20.0 * loud[quarter + 1], "{loud:?}");
    }
    playback.band.play_from(bar_start(1) + TICKS_PER_QUARTER);
    settle(&mut playback, &song);
    step(&mut playback, 2_400);
    assert!(loudest(&step(&mut playback, 4_800)) < loud[0] / 20.0);
}

#[test]
fn a_hand_set_value_wins_until_the_line_goes_on() {
    let (mut song, track) = song(synth::ID);
    let volume = Target::new(Owner::Track(track), VOLUME);
    draw(&mut song, volume, &[Point::new(0, -40.0)]);
    let range = LoopRange {
        on: true,
        start: 0,
        length: bar_start(1),
    };
    song.apply(Command::SetLoop(range)).unwrap();
    let mut playback = playback(RATE, 256, make);
    playback.band.play_from(0);
    let mut heard = |song: &Song, hand: Option<f32>, another: bool| {
        if another {
            playback.band.start_another_song();
        } else {
            let hands = hand.into_iter().map(|value| (volume, value));
            playback.band.set_hands(hands.collect::<Hands>());
        }
        settle(&mut playback, song);
        for _ in 0..40 {
            step(&mut playback, 240);
        }
        let all = (0..100).flat_map(|_| step(&mut playback, 240));
        20.0 * loudest(&all.collect::<Vec<_>>()).log10()
    };
    let near = |a: f32, b: f32| (a - b).abs() < 1.0;
    let quiet = heard(&song, None, false);
    let loud = heard(&song, Some(-3.0), false);
    assert!(near(loud - quiet, 37.0), "{loud} {quiet}");
    // It stays through a loop, and a change to the line makes no difference.
    draw(&mut song, volume, &[Point::new(0, -50.0)]);
    for _ in 0..5 {
        assert!(near(heard(&song, Some(-3.0), false), loud));
    }
    assert!(near(heard(&song, None, false), quiet - 10.0));
    // Another song starts with every line active.
    assert!(near(heard(&song, Some(-3.0), false), loud));
    assert!(near(heard(&song, None, true), quiet - 10.0));
    // Without its line, the track has the stored volume, whatever was set by hand.
    draw(&mut song, volume, &[]);
    assert!(near(heard(&song, Some(-20.0), false), quiet + 40.0));
}

#[test]
fn mute_wins_over_a_line_and_a_line_over_a_silent_fader() {
    let (mut song, track) = song(synth::ID);
    let volume = Target::new(Owner::Track(track), VOLUME);
    draw(&mut song, volume, &[Point::new(0, -6.0)]);
    let level = |song: &Song| loudest(&render(song, 256, QUARTER).0);
    let wanted = level(&song);
    assert!(wanted > 0.01);
    let mut info = song.track(track).unwrap().info().clone();
    info.volume_db = -60.0;
    song.apply(Command::ChangeTrack(track, info.clone()))
        .unwrap();
    assert_eq!(level(&song), wanted);
    info.muted = true;
    song.apply(Command::ChangeTrack(track, info)).unwrap();
    assert_eq!(level(&song), 0.0);
}

#[test]
fn a_stopped_song_has_the_values_of_the_place_to_play_from() {
    let (mut song, track) = song(synth::ID);
    let volume = Target::new(Owner::Track(track), VOLUME);
    let points = [Point::new(0, 0.0).held(), Point::new(bar_start(1), -40.0)];
    draw(&mut song, volume, &points);
    let mut playback = playback(RATE, 256, make);
    let mut note = |tick: i64| {
        playback.band.set_rest(tick);
        settle(&mut playback, &song);
        step(&mut playback, 2_400);
        playback.band.preview(track, 48, 100).unwrap();
        let sound: Vec<_> = (0..200).flat_map(|_| step(&mut playback, 240)).collect();
        loudest(&sound)
    };
    let loud = note(0);
    let quiet = note(bar_start(1));
    assert!(loud > 0.01 && (loud / quiet - 100.0).abs() < 5.0);
    assert!((note(0) - loud).abs() < 0.05 * loud);
}

/// A song whose reverb is held by a line from the second quarter note to the fifth.
fn with_a_held_tail() -> (Song, TrackId) {
    let (mut song, track) = song(synth::ID);
    let reverb = add_effect(&mut song, Chain::Track(track), reverb::ID);
    let hold = Target::device(reverb, ControlId(reverb::HOLD.0));
    let at = |quarter| quarter * TICKS_PER_QUARTER;
    draw(
        &mut song,
        hold,
        &[
            Point::new(0, 0.0),
            Point::new(at(1), 1.0),
            Point::new(at(5), 0.0),
        ],
    );
    song.apply(Command::SetControl(
        reverb,
        ControlId(reverb::AMOUNT.0),
        Some(100.0),
    ))
    .unwrap();
    (song, track)
}

#[test]
fn a_tail_can_be_held_by_a_line() {
    let (song, _) = with_a_held_tail();
    let out = render(&song, 256, 5 * QUARTER).0;
    // The notes go on, but nothing new comes in, so each quarter sounds as loud as the last.
    let levels: Vec<f32> = (2..5)
        .map(|quarter| {
            let part = &out[quarter * QUARTER..(quarter + 1) * QUARTER];
            part.iter().map(|sample| sample * sample).sum::<f32>()
        })
        .collect();
    assert!(levels[0] > 0.01, "{levels:?}");
    assert!((levels[2] / levels[0] - 1.0).abs() < 0.3, "{levels:?}");
}

/// Otherwise it would sound for ever, with nothing left to turn off.
#[test]
fn a_held_tail_ends_with_its_track() {
    let (mut song, track) = with_a_held_tail();
    let mut playback = playback(RATE, 256, make);
    playback.band.play_from(0);
    settle(&mut playback, &song);
    step(&mut playback, 3 * QUARTER);
    playback.band.stop();
    playback.band.update(&song, &Sounds::default()).unwrap();
    assert!(loudest(&step(&mut playback, QUARTER)) > 0.001, "it is held");
    let other = song.new_track_id();
    let new = Track::new(song.new_track_info(), song.new_device_id());
    song.apply(Command::AddTrack(other, 1, Box::new(new)))
        .unwrap();
    song.apply(Command::RemoveTrack(track)).unwrap();
    for _ in 0..40 {
        playback.band.update(&song, &Sounds::default()).unwrap();
        step(&mut playback, QUARTER / 10);
    }
    assert!(loudest(&step(&mut playback, QUARTER)) < 1e-4);
}
