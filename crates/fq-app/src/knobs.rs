//! Which knobs on a MIDI keyboard turn which controls, and when a turn takes hold.
//!
//! A knob is linked to what a control means, such as "the volume of the chosen track", and not
//! to one widget, so the same knob moves the same control on whichever track is chosen. The
//! links are kept for this computer, in a small file of their own.

use std::{fs, path::Path};

use fq_platform::midi::{MidiEvent, MidiMessage, MidiSourceId};

/// Holds the links, one on each line.
const FILE: &str = "knobs.txt";
/// The modulation wheel and the sustain pedal have jobs of their own.
const TAKEN: [u8; 2] = [1, 64];
/// Numbers from here up are not knobs. MIDI uses them to tell instruments to stop.
const FIRST_COMMAND: u8 = 120;
/// A knob this close to a control's place has reached it.
const NEAR: f64 = 1.0 / 127.0;
/// A control this close to where a knob left it is still held by that knob.
const SAME: f64 = 1e-3;

/// A knob of a keyboard. The system gives a keyboard the same source each time it connects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Knob {
    pub source: MidiSourceId,
    pub channel: u8,
    pub controller: u8,
}

/// A knob moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Turned {
    pub knob: Knob,
    /// From 0 to 127.
    pub value: u8,
}

/// `None` for anything that cannot be linked. Real-time safe.
pub fn turned(event: MidiEvent) -> Option<Turned> {
    let MidiMessage::ControlChange {
        channel,
        controller,
        value,
    } = event.message
    else {
        return None;
    };
    (!TAKEN.contains(&controller) && controller < FIRST_COMMAND).then_some(Turned {
        knob: Knob {
            source: event.source,
            channel,
            controller,
        },
        value,
    })
}

/// How far along a control a knob's value is, from 0 to 1. The middle of the knob, 64, is
/// exactly the middle of the control, so that pan can come back to the middle.
pub fn place(value: u8) -> f64 {
    let value = f64::from(value.min(127));
    if value <= 64.0 {
        value / 128.0
    } else {
        0.5 + (value - 64.0) / 126.0
    }
}

/// What a knob moves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// A control of this type of instrument, by its permanent number.
    Instrument {
        kind: String,
        control: u32,
    },
    /// A control of this type of effect.
    Effect {
        kind: String,
        control: u32,
    },
    PadVolume,
    PadPan,
    TrackVolume,
    TrackPan,
    MainVolume,
    /// How loud files are when they are tried.
    PreviewVolume,
    /// A slider of the Reshape panel, by its name.
    Reshape(String),
}

impl Target {
    /// As in the file. Only a slider's name has spaces, so it comes last.
    fn write(&self) -> String {
        match self {
            Self::Instrument { kind, control } => format!("instrument {kind} {control}"),
            Self::Effect { kind, control } => format!("effect {kind} {control}"),
            Self::PadVolume => "pad_volume".into(),
            Self::PadPan => "pad_pan".into(),
            Self::TrackVolume => "track_volume".into(),
            Self::TrackPan => "track_pan".into(),
            Self::MainVolume => "main_volume".into(),
            Self::PreviewVolume => "preview_volume".into(),
            Self::Reshape(name) => format!("reshape {name}"),
        }
    }

    fn read(text: &str) -> Option<Self> {
        let (what, rest) = text.split_once(' ').unwrap_or((text, ""));
        let device = || {
            let (kind, control) = rest.split_once(' ')?;
            Some((kind.to_owned(), control.parse().ok()?))
        };
        Some(match what {
            "instrument" => device().map(|(kind, control)| Self::Instrument { kind, control })?,
            "effect" => device().map(|(kind, control)| Self::Effect { kind, control })?,
            "reshape" if !rest.is_empty() => Self::Reshape(rest.into()),
            "pad_volume" if rest.is_empty() => Self::PadVolume,
            "pad_pan" if rest.is_empty() => Self::PadPan,
            "track_volume" if rest.is_empty() => Self::TrackVolume,
            "track_pan" if rest.is_empty() => Self::TrackPan,
            "main_volume" if rest.is_empty() => Self::MainVolume,
            "preview_volume" if rest.is_empty() => Self::PreviewVolume,
            _ => return None,
        })
    }
}

struct Link {
    knob: Knob,
    target: Target,
    /// Where the knob was last heard from.
    last: Option<f64>,
    /// Where its latest turn left the control.
    left: Option<f64>,
}

/// Every link. A knob moves one control, and a control has one knob.
#[derive(Default)]
pub struct Links {
    links: Vec<Link>,
}

impl Links {
    /// Links this knob, which was just heard at `value`. Any other link of the knob or of
    /// the control goes.
    pub fn connect(&mut self, turned: Turned, target: Target) {
        self.links
            .retain(|link| link.knob != turned.knob && link.target != target);
        self.links.push(Link {
            knob: turned.knob,
            target,
            last: Some(place(turned.value)),
            left: None,
        });
    }

    /// Returns whether there was a link.
    pub fn disconnect(&mut self, target: &Target) -> bool {
        let before = self.links.len();
        self.links.retain(|link| link.target != *target);
        self.links.len() != before
    }

    pub fn is_linked(&self, target: &Target) -> bool {
        self.links.iter().any(|link| link.target == *target)
    }

    pub fn is_empty(&self) -> bool {
        self.links.is_empty()
    }

    pub fn target(&self, knob: Knob) -> Option<&Target> {
        let link = self.links.iter().find(|link| link.knob == knob)?;
        Some(&link.target)
    }

    /// Takes in where a knob is now, while its control is at `at`. Returns where the control
    /// should go, or `None` while the knob has not reached it, so that nothing jumps.
    pub fn turn(&mut self, turned: Turned, at: f64) -> Option<f64> {
        let link = self
            .links
            .iter_mut()
            .find(|link| link.knob == turned.knob)?;
        let to = place(turned.value);
        let held = link.left.is_some_and(|left| (left - at).abs() < SAME);
        let reached = (to - at).abs() <= NEAR;
        let passed = link.last.is_some_and(|last| (last - at) * (to - at) <= 0.0);
        link.last = Some(to);
        if !(held || reached || passed) {
            // The knob has moved away from where it left a control, so it holds none.
            link.left = None;
            return None;
        }
        Some(to)
    }

    /// Takes in where a knob is now, when it is not to move anything. It has let go of the
    /// control that it held.
    pub fn ignored(&mut self, turned: Turned) {
        if let Some(link) = self.links.iter_mut().find(|link| link.knob == turned.knob) {
            link.last = Some(place(turned.value));
            link.left = None;
        }
    }

    /// A keyboard has been unplugged. Where its knobs are when it comes back is not known.
    pub fn unplugged(&mut self, source: MidiSourceId) {
        let links = self.links.iter_mut();
        for link in links.filter(|link| link.knob.source == source) {
            (link.left, link.last) = (None, None);
        }
    }

    /// Notes where a turn left the control, which may not be exactly where it asked.
    pub fn left(&mut self, knob: Knob, at: f64) {
        if let Some(link) = self.links.iter_mut().find(|link| link.knob == knob) {
            link.left = Some(at);
        }
    }

    /// No links if there is no file, and lines that cannot be understood are left out.
    pub fn load(folder: Option<&Path>) -> Self {
        let text = folder.and_then(|folder| fs::read_to_string(folder.join(FILE)).ok());
        let mut links = Self::default();
        for line in text.unwrap_or_default().lines() {
            let mut parts = line.splitn(4, ' ');
            let mut number = || parts.next()?.parse::<i64>().ok();
            let (Some(source), Some(channel), Some(controller)) = (number(), number(), number())
            else {
                continue;
            };
            let knob = (
                i32::try_from(source),
                u8::try_from(channel),
                u8::try_from(controller),
            );
            let (Ok(source), Ok(channel), Ok(controller)) = knob else {
                continue;
            };
            let Some(target) = parts.next().and_then(Target::read) else {
                continue;
            };
            let knob = Knob {
                source: MidiSourceId(source),
                channel,
                controller,
            };
            links
                .links
                .retain(|link| link.knob != knob && link.target != target);
            links.links.push(Link {
                knob,
                target,
                last: None,
                left: None,
            });
        }
        links
    }

    /// If this fails, the links still work, but are not remembered.
    pub fn save(&self, folder: Option<&Path>) {
        let Some(folder) = folder else { return };
        let file = folder.join(FILE);
        let text: String = self
            .links
            .iter()
            .map(|Link { knob, target, .. }| {
                let Knob {
                    source,
                    channel,
                    controller,
                } = knob;
                format!("{} {channel} {controller} {}\n", source.0, target.write())
            })
            .collect();
        // A crash leaves the old links or the new ones, and never half of them.
        let new = file.with_extension("txt.new");
        let _ = fs::create_dir_all(folder)
            .and_then(|()| fs::write(&new, text))
            .and_then(|()| fs::rename(&new, &file));
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    const KNOB: Knob = Knob {
        source: MidiSourceId(-5),
        channel: 2,
        controller: 74,
    };

    fn at(value: u8) -> Turned {
        Turned { knob: KNOB, value }
    }

    fn cutoff() -> Target {
        Target::Instrument {
            kind: "synth".into(),
            control: 12,
        }
    }

    #[test]
    fn the_pedal_the_modulation_wheel_and_commands_cannot_be_linked() {
        let event = |controller| MidiEvent {
            source: MidiSourceId(1),
            time_nanos: 0,
            message: MidiMessage::ControlChange {
                channel: 0,
                controller,
                value: 9,
            },
        };
        let found: Vec<u8> = (0..=127)
            .filter(|controller| turned(event(*controller)).is_some())
            .collect();
        let expected: Vec<u8> = (0..120).filter(|c| *c != 1 && *c != 64).collect();
        assert_eq!(found, expected);
        let note = MidiEvent {
            message: MidiMessage::NoteOff {
                channel: 0,
                note: 1,
            },
            ..event(7)
        };
        assert_eq!(turned(note), None);
    }

    #[test]
    fn the_ends_and_the_middle_of_a_knob_are_those_of_a_control() {
        assert_eq!([place(0), place(64), place(127)], [0.0, 0.5, 1.0]);
        let places: Vec<f64> = (0..=127).map(place).collect();
        assert!(places.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn nothing_moves_until_the_knob_passes_the_control() {
        for (first, then) in [(10, [30, 60, 70]), (120, [100, 70, 50])] {
            let mut links = Links::default();
            links.connect(at(first), cutoff());
            assert_eq!(links.turn(at(then[0]), 0.5), None);
            assert_eq!(links.turn(at(then[1]), 0.5), None);
            // It went past the middle, so it has hold.
            assert_eq!(links.turn(at(then[2]), 0.5), Some(place(then[2])));
            links.left(KNOB, place(then[2]));
            // And keeps hold, wherever it goes.
            assert_eq!(links.turn(at(0), place(then[2])), Some(0.0));
        }
    }

    #[test]
    fn a_knob_at_the_control_moves_it_at_once_and_loses_it_when_it_is_moved_otherwise() {
        let mut links = Links::default();
        links.connect(at(64), cutoff());
        assert_eq!(links.turn(at(64), 0.5), Some(0.5));
        links.left(KNOB, 0.5);
        // The mouse moved it, or another track is chosen.
        assert_eq!(links.turn(at(66), 0.9), None);
        assert_eq!(links.turn(at(127), 0.9), Some(1.0));
        let other = Knob {
            controller: 75,
            ..KNOB
        };
        assert_eq!(
            links.turn(
                Turned {
                    knob: other,
                    value: 1
                },
                0.0
            ),
            None
        );
    }

    #[test]
    fn a_knob_that_did_not_take_hold_of_another_control_has_let_go_of_the_first() {
        let mut links = Links::default();
        links.connect(at(64), cutoff());
        assert_eq!(links.turn(at(64), 0.5), Some(0.5));
        links.left(KNOB, 0.5);
        // On another track, where it does not reach the control.
        assert_eq!(links.turn(at(20), 0.9), None);
        // Back on the first, it must pass the value again.
        assert_eq!(links.turn(at(10), 0.5), None);
    }

    #[test]
    fn a_knob_moves_one_control_and_a_control_has_one_knob() {
        let other = Knob {
            controller: 75,
            ..KNOB
        };
        let mut links = Links::default();
        links.connect(at(0), cutoff());
        links.connect(at(0), Target::TrackVolume);
        assert_eq!(links.target(KNOB), Some(&Target::TrackVolume));
        assert!(!links.is_linked(&cutoff()));
        links.connect(
            Turned {
                knob: other,
                value: 0,
            },
            Target::TrackVolume,
        );
        assert_eq!(links.target(KNOB), None);
        assert_eq!(links.target(other), Some(&Target::TrackVolume));
        assert!(links.disconnect(&Target::TrackVolume));
        assert!(!links.disconnect(&Target::TrackVolume));
        assert!(links.is_empty());
    }

    fn folder(name: &str) -> PathBuf {
        let name = format!("fq-knobs-{name}-{}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    #[test]
    fn every_kind_of_link_comes_back() {
        let targets = [
            cutoff(),
            Target::Effect {
                kind: "filter".into(),
                control: 2,
            },
            Target::PadVolume,
            Target::PadPan,
            Target::TrackVolume,
            Target::TrackPan,
            Target::MainVolume,
            Target::PreviewVolume,
            Target::Reshape("How many".into()),
        ];
        let folder = folder("saved");
        let mut links = Links::default();
        for (controller, target) in (2..).zip(&targets) {
            let knob = Knob { controller, ..KNOB };
            links.connect(Turned { knob, value: 0 }, target.clone());
        }
        links.save(Some(&folder));
        let back = Links::load(Some(&folder));
        for (controller, target) in (2..).zip(&targets) {
            let knob = Knob { controller, ..KNOB };
            assert_eq!(back.target(knob), Some(target));
        }
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn lines_that_cannot_be_understood_are_left_out() {
        assert!(Links::load(None).is_empty());
        let folder = folder("other");
        assert!(Links::load(Some(&folder)).is_empty());
        fs::create_dir_all(&folder).unwrap();
        let text = "nonsense\n1 2 3\n1 2 3 sideways\n9999999999 0 7 pad_pan\n\
                    1 0 7 instrument synth\n-5 2 74 pad_pan\n";
        fs::write(folder.join(FILE), text).unwrap();
        let links = Links::load(Some(&folder));
        assert_eq!(links.links.len(), 1);
        assert_eq!(links.target(KNOB), Some(&Target::PadPan));
        fs::remove_dir_all(&folder).unwrap();
    }
}
