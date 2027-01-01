//! A pretend MIDI keyboard, for trying the app without a real one. The Mac shows it to
//! every program.
//!
//! ```text
//! cargo run --release -p fq-platform --example keyboard -- --scale
//! ```
//!
//! - `--scale` plays one octave from C3, each note louder than the last, then goes.
//! - `--drop` holds a note, and goes offline and back with no gap.
//! - `--vanish` holds a note, and quits.
//!
//! The held note must stop by itself, because nothing ever says that it ended.
//! `--name` and a name can follow, to see how the app shows it.

use std::process::ExitCode;

fn main() -> ExitCode {
    let (mode, name) = match parse(std::env::args().skip(1)) {
        Ok(options) => options,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    match play(mode, &name) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

#[derive(Clone, Copy)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
enum Mode {
    Scale,
    Drop,
    Vanish,
}

/// What to do, and the keyboard's name.
fn parse(mut arguments: impl Iterator<Item = String>) -> Result<(Mode, String), String> {
    let mut mode = None;
    let mut name = "Pretend keyboard".to_owned();
    while let Some(option) = arguments.next() {
        let chosen = match option.as_str() {
            "--scale" => Mode::Scale,
            "--drop" => Mode::Drop,
            "--vanish" => Mode::Vanish,
            "--name" => {
                name = arguments.next().ok_or("--name needs a name")?;
                continue;
            }
            _ => return Err(format!("unknown option {option}")),
        };
        mode = Some(chosen);
    }
    let mode = mode.ok_or("say --scale, --drop or --vanish")?;
    Ok((mode, name))
}

#[cfg(not(target_os = "macos"))]
fn play(_: Mode, _: &str) -> Result<(), String> {
    Err("This needs a Mac.".into())
}

#[cfg(target_os = "macos")]
fn play(mode: Mode, name: &str) -> Result<(), String> {
    mac::play(mode, name)
}

#[cfg(target_os = "macos")]
mod mac {
    use std::ptr::{self, NonNull};
    use std::thread;
    use std::time::Duration;

    use objc2_core_foundation::CFString;
    use objc2_core_midi::*;

    use super::Mode;

    /// Long enough for the app to hear of the keyboard, and to open the sound device.
    const SETTLE: Duration = Duration::from_secs(2);
    const HOLD: Duration = Duration::from_secs(2);
    const STEP: Duration = Duration::from_millis(300);
    const C3: u8 = 48;
    /// The major scale, in semitones.
    const SCALE: [u8; 8] = [0, 2, 4, 5, 7, 9, 11, 12];

    pub fn play(mode: Mode, name: &str) -> Result<(), String> {
        let source = plug_in(name)?;
        println!("{name} is connected.");
        thread::sleep(SETTLE);
        match mode {
            Mode::Scale => {
                for (pitch, velocity) in SCALE.into_iter().zip((15..).step_by(16)) {
                    println!("Note {}, velocity {velocity}", C3 + pitch);
                    send(source, 0x90, C3 + pitch, velocity)?;
                    thread::sleep(STEP);
                    send(source, 0x80, C3 + pitch, 0)?;
                }
            }
            Mode::Drop => {
                send(source, 0x90, C3, 100)?;
                println!("Holding a note.");
                thread::sleep(HOLD);
                set_offline(source, 1)?;
                set_offline(source, 0)?;
                println!("Went offline and came back. The note must stop now.");
                thread::sleep(HOLD);
                send(source, 0x90, C3 + 12, 100)?;
                thread::sleep(STEP);
                send(source, 0x80, C3 + 12, 0)?;
                println!("Played another note, which must be heard.");
            }
            Mode::Vanish => {
                send(source, 0x90, C3, 100)?;
                println!("Holding a note.");
                thread::sleep(HOLD);
                println!("Gone. The note must stop now.");
                // The system removes the source.
                return Ok(());
            }
        }
        thread::sleep(SETTLE);
        // SAFETY: this has no requirements.
        check("remove the keyboard", unsafe {
            MIDIEndpointDispose(source)
        })
    }

    /// Makes a virtual source, which lasts as long as this program.
    fn plug_in(name: &str) -> Result<MIDIEndpointRef, String> {
        let name = CFString::from_str(name);
        let mut client = 0;
        // SAFETY: `client` is a valid place for the result, and there is no callback.
        let status =
            unsafe { MIDIClientCreate(&name, None, ptr::null_mut(), NonNull::from(&mut client)) };
        check("connect to the MIDI system", status)?;
        let mut source = 0;
        // SAFETY: `source` is a valid place for the result.
        let status = unsafe {
            MIDISourceCreateWithProtocol(
                client,
                &name,
                MIDIProtocolID::Protocol_1_0,
                NonNull::from(&mut source),
            )
        };
        check("make a keyboard", status)?;
        Ok(source)
    }

    /// Sends one MIDI message, with the time now.
    fn send(source: MIDIEndpointRef, status: u8, note: u8, velocity: u8) -> Result<(), String> {
        let word = u32::from_be_bytes([0x20, status, note, velocity]);
        let time = clock_ticks();
        // As CoreMIDI lays out a list: the protocol, the number of packets, and then one
        // packet with its time, its number of words and the words.
        let mut list = [1, 1, time as u32, (time >> 32) as u32, 1, word];
        let list = NonNull::from(&mut list).cast();
        // SAFETY: the list is laid out as described above.
        check("send a note", unsafe {
            MIDIReceivedEventList(source, list)
        })
    }

    /// Now, in the unit that CoreMIDI uses.
    fn clock_ticks() -> u64 {
        unsafe extern "C" {
            fn mach_absolute_time() -> u64;
        }
        // SAFETY: this reads a clock and has no requirements.
        unsafe { mach_absolute_time() }
    }

    fn set_offline(source: MIDIEndpointRef, offline: i32) -> Result<(), String> {
        // SAFETY: the name is a constant.
        let status = unsafe { MIDIObjectSetIntegerProperty(source, kMIDIPropertyOffline, offline) };
        check("go offline", status)
    }

    fn check(operation: &str, status: i32) -> Result<(), String> {
        match status {
            0 => Ok(()),
            status => Err(format!("could not {operation} (system error {status})")),
        }
    }
}
