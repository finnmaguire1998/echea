//! Echea's own effects as plain functions, for a web page's audio thread to call.
//!
//! The website runs these on its demo song, so what a visitor hears is what the app does.
//! There is no function to free an effect: closing the page frees all its memory.

use fq_devices::{crush, drive, echo, filter, reverb, tone};
use fq_engine::device::{
    Device, DeviceEvent, EventBuffer, ParameterId, ProcessConfig, ProcessContext, TimedEvent,
    Transport,
};
use fq_engine::plan::{Stereo, StereoMut};

/// How many samples a browser asks for at a time.
pub const FRAMES: usize = 128;
/// How many changes of its controls an effect takes in one block.
const MOST_CHANGES: usize = 16;

pub struct Effect {
    device: Box<dyn Device>,
    input: [[f32; FRAMES]; 2],
    output: [[f32; FRAMES]; 2],
    changes: EventBuffer,
    sent: EventBuffer,
}

/// Creates an effect with its usual settings, or returns null if there is none with this
/// number. This allocates, so call it before the sound goes through it.
// SAFETY: no other function in the program has this name.
#[unsafe(no_mangle)]
pub extern "C" fn effect_create(kind: u32, sample_rate: f64) -> *mut Effect {
    let mut device: Box<dyn Device> = match kind {
        0 => Box::new(echo::Echo::new()),
        1 => Box::new(reverb::Reverb::new()),
        2 => Box::new(drive::Drive::new()),
        3 => Box::new(crush::Crush::new()),
        4 => Box::new(filter::Filter::new()),
        5 => Box::new(tone::Tone::new()),
        _ => return std::ptr::null_mut(),
    };
    device.prepare(&ProcessConfig {
        sample_rate,
        max_frames: FRAMES,
    });
    Box::into_raw(Box::new(Effect {
        device,
        input: [[0.0; FRAMES]; 2],
        output: [[0.0; FRAMES]; 2],
        changes: EventBuffer::new(MOST_CHANGES),
        sent: EventBuffer::new(0),
    }))
}

/// Where to put the [`FRAMES`] samples of the left side, followed by those of the right.
/// This never changes.
///
/// # Safety
///
/// `effect` must come from [`effect_create`].
// SAFETY: no other function in the program has this name.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn effect_input(effect: *mut Effect) -> *mut f32 {
    // SAFETY: the caller promises that `effect` is valid, and effects are never freed.
    unsafe { (&raw mut (*effect).input).cast() }
}

/// Where [`effect_process`] puts its samples, in the same order. This never changes.
///
/// # Safety
///
/// `effect` must come from [`effect_create`].
// SAFETY: no other function in the program has this name.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn effect_output(effect: *const Effect) -> *const f32 {
    // SAFETY: the caller promises that `effect` is valid, and effects are never freed.
    unsafe { (&raw const (*effect).output).cast() }
}

/// Moves a control from the next block. Returns whether there was room for the change.
///
/// # Safety
///
/// `effect` must come from [`effect_create`], and nothing else may be using it.
// SAFETY: no other function in the program has this name.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn effect_set(effect: *mut Effect, control: u32, value: f32) -> bool {
    // SAFETY: the caller promises that `effect` is valid and not in use.
    let effect = unsafe { &mut *effect };
    let id = ParameterId(control);
    let event = DeviceEvent::SetParameter { id, value };
    effect.changes.push(TimedEvent { frame: 0, event }).is_ok()
}

/// Forgets every sound it still holds.
///
/// # Safety
///
/// `effect` must come from [`effect_create`], and nothing else may be using it.
// SAFETY: no other function in the program has this name.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn effect_reset(effect: *mut Effect) {
    // SAFETY: the caller promises that `effect` is valid and not in use.
    unsafe { &mut *effect }.device.reset();
}

/// Puts the next [`FRAMES`] samples through the effect. `position` is in quarter notes from
/// the start of the song.
///
/// # Safety
///
/// `effect` must come from [`effect_create`], and nothing else may be using it, its input or
/// its output.
// SAFETY: no other function in the program has this name.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn effect_process(effect: *mut Effect, bpm: f64, position: f64) {
    // SAFETY: the caller promises that `effect` is valid and not in use.
    let effect = unsafe { &mut *effect };
    let [left, right] = &effect.input;
    let [out_left, out_right] = &mut effect.output;
    effect.device.process(ProcessContext {
        inputs: &[Stereo { left, right }],
        output: StereoMut {
            left: out_left,
            right: out_right,
        },
        events: effect.changes.events(),
        sent: &mut effect.sent,
        transport: Transport {
            playing: true,
            bpm,
            position,
        },
    });
    effect.changes.clear();
}

#[cfg(test)]
mod tests {
    use std::slice;

    use super::*;

    const RATE: f64 = 48_000.0;

    /// A rough, rising tone, different on each side.
    fn tone(from: usize, side: usize) -> [f32; FRAMES] {
        std::array::from_fn(|i| {
            let at = (from + i) as f32;
            ((at / (160.0 + 20.0 * side as f32)).fract() - 0.5) * (at / 20_000.0).min(0.8)
        })
    }

    /// The last of `blocks` blocks of the tone, after the effect.
    fn run(effect: *mut Effect, blocks: usize) -> [[f32; FRAMES]; 2] {
        for block in 0..blocks {
            let heard = [0, 1].map(|side| tone(block * FRAMES, side));
            // SAFETY: `effect` came from `effect_create`, only this thread uses it, and its
            // input has room for both sides.
            unsafe {
                slice::from_raw_parts_mut(effect_input(effect), 2 * FRAMES)
                    .copy_from_slice(heard.as_flattened());
                effect_process(effect, 158.0, (block * FRAMES) as f64 / RATE * 158.0 / 60.0);
            }
        }
        // SAFETY: as above, and the output is as long as the input.
        let made = unsafe { slice::from_raw_parts(effect_output(effect), 2 * FRAMES) };
        [0, 1].map(|side| std::array::from_fn(|i| made[side * FRAMES + i]))
    }

    fn create(kind: u32) -> *mut Effect {
        let effect = effect_create(kind, RATE);
        assert!(!effect.is_null());
        effect
    }

    #[test]
    fn each_number_makes_the_effect_that_the_website_expects() {
        let names = [0, 1, 2, 3, 4, 5].map(|kind| {
            // SAFETY: `effect` came from `effect_create`, and only this thread uses it.
            unsafe { &*create(kind) }.device.descriptor().id.to_string()
        });
        let expected = [
            echo::ID,
            reverb::ID,
            drive::ID,
            crush::ID,
            filter::ID,
            tone::ID,
        ];
        assert_eq!(names, expected);
        assert!(effect_create(6, RATE).is_null());
    }

    #[test]
    fn it_sounds_exactly_like_the_effect_in_the_app() {
        let blocks = 200;
        let effect = create(4);
        // SAFETY: `effect` came from `effect_create`, and only this thread uses it.
        assert!(unsafe { effect_set(effect, filter::CUTOFF.0, 620.0) });
        let made = run(effect, blocks);

        let mut device = filter::Filter::new();
        device.prepare(&ProcessConfig {
            sample_rate: RATE,
            max_frames: FRAMES,
        });
        let mut expected = [[0.0; FRAMES]; 2];
        for block in 0..blocks {
            let [left, right] = [0, 1].map(|side| tone(block * FRAMES, side));
            let [out_left, out_right] = &mut expected;
            let change = [TimedEvent {
                frame: 0,
                event: DeviceEvent::SetParameter {
                    id: filter::CUTOFF,
                    value: 620.0,
                },
            }];
            device.process(ProcessContext {
                inputs: &[Stereo {
                    left: &left,
                    right: &right,
                }],
                output: StereoMut {
                    left: out_left,
                    right: out_right,
                },
                events: if block == 0 { &change } else { &[] },
                sent: &mut EventBuffer::new(0),
                transport: Transport {
                    playing: true,
                    bpm: 158.0,
                    position: (block * FRAMES) as f64 / RATE * 158.0 / 60.0,
                },
            });
        }
        assert_eq!(made, expected);
        assert_ne!(made, [0, 1].map(|side| tone((blocks - 1) * FRAMES, side)));
    }

    #[test]
    fn a_reset_forgets_the_echoes() {
        let effect = create(0);
        run(effect, 400);
        // SAFETY: `effect` came from `effect_create`, only this thread uses it, and its input
        // has room for both sides.
        unsafe {
            effect_reset(effect);
            slice::from_raw_parts_mut(effect_input(effect), 2 * FRAMES).fill(0.0);
            for _ in 0..400 {
                effect_process(effect, 158.0, 0.0);
                let made = slice::from_raw_parts(effect_output(effect), 2 * FRAMES);
                assert!(made.iter().all(|sample| *sample == 0.0));
            }
        }
    }
}
