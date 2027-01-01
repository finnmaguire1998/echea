//! How single notes of a pattern bend, brighten and swell by themselves.

use crate::device::{DeviceEvent, NoteControl, NoteKey};

/// A straight line along which one control of one note moves. Ticks are from the start of the
/// song.
///
/// Each kind of movement of a note is a list of these. Between two, and after the last, the
/// value stays where it is. Before the first it is at rest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PatternSlide {
    /// Of the note. There is only one of each pitch at a time.
    pub pitch: u8,
    pub control: NoteControl,
    pub tick: i64,
    /// Where it gets to `to`. If this is `tick`, it goes there at once.
    pub until: i64,
    /// In the units of `control`.
    pub from: f32,
    pub to: f32,
    /// Where the note ends.
    pub note_end: i64,
}

impl PatternSlide {
    /// Whether a song of this length could have it.
    pub(crate) fn fits(&self, end: i64) -> bool {
        let values = self.control.values();
        self.pitch <= 127
            && 0 <= self.tick
            && self.tick <= self.until
            && self.until <= self.note_end
            && self.note_end <= end
            && values.contains(&self.from)
            && values.contains(&self.to)
    }

    fn order(&self) -> (u8, NoteControl, i64) {
        (self.pitch, self.control, self.tick)
    }

    /// What the device is told at this place in the song, which is during the slide or after it.
    /// Real-time safe.
    pub(crate) fn event(&self, key: NoteKey, tick: f64, samples_per_tick: f64) -> DeviceEvent {
        let length = self.until.saturating_sub(self.tick) as f64;
        let left = (self.until as f64 - tick).max(0.0);
        let is_over = length <= 0.0 || left <= 0.0;
        // It is on the nearest sample, which may be just before the tick.
        let done = if is_over {
            1.0
        } else {
            ((tick - self.tick as f64) / length).clamp(0.0, 1.0)
        };
        let from = f64::from(self.from);
        let now = from + (f64::from(self.to) - from) * done;
        DeviceEvent::MoveNote {
            key,
            control: self.control,
            from: if is_over { self.to } else { now as f32 },
            to: self.to,
            samples: if is_over {
                0.0
            } else {
                (left * samples_per_tick) as f32
            },
        }
    }
}

/// The slides of a pattern, in order of pitch, then control, then time.
#[derive(Debug, Default)]
pub(crate) struct Slides(Vec<PatternSlide>);

impl Slides {
    pub fn new(slides: &[PatternSlide]) -> Self {
        let mut slides = slides.to_vec();
        slides.sort_by_key(PatternSlide::order);
        Self(slides)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &PatternSlide> {
        self.0.iter()
    }

    /// Real-time safe.
    pub fn get(&self, place: u32) -> Option<&PatternSlide> {
        self.0.get(place as usize)
    }

    /// The next one of the same control of the same note, after the one at this place. Real-time
    /// safe.
    pub fn after(&self, place: u32) -> Option<&PatternSlide> {
        let this = self.get(place)?;
        let next = self.get(place.checked_add(1)?)?;
        let of = |slide: &PatternSlide| (slide.pitch, slide.control, slide.note_end);
        (of(this) == of(next)).then_some(next)
    }

    /// The one that decides where a control of the note is that sounds here. `None` if nothing
    /// has moved it yet. Real-time safe.
    pub fn at(&self, pitch: u8, control: NoteControl, tick: f64) -> Option<&PatternSlide> {
        let is_earlier = |slide: &PatternSlide| {
            (slide.pitch, slide.control) < (pitch, control)
                || (slide.pitch, slide.control) == (pitch, control) && slide.tick as f64 <= tick
        };
        let next = self.0.partition_point(is_earlier);
        let last = self.0.get(next.checked_sub(1)?)?;
        // An earlier note of the same pitch says nothing about this one.
        let is_of_note = last.pitch == pitch && last.control == control;
        (is_of_note && tick < last.note_end as f64).then_some(last)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slide(pitch: u8, tick: i64, until: i64) -> PatternSlide {
        PatternSlide {
            pitch,
            control: NoteControl::Pitch,
            tick,
            until,
            from: 1.0,
            to: 3.0,
            note_end: 100,
        }
    }

    #[test]
    fn a_slide_can_be_joined_anywhere() {
        let event = |slide: PatternSlide, tick| {
            let DeviceEvent::MoveNote {
                from, to, samples, ..
            } = slide.event(NoteKey(1), tick, 4.0)
            else {
                panic!("another event");
            };
            (from, to, samples)
        };
        let long = slide(60, 10, 20);
        for (tick, expected) in [
            // Rounded to the sample just before.
            (9.9, (1.0, 3.0, 40.4)),
            (10.0, (1.0, 3.0, 40.0)),
            (15.0, (2.0, 3.0, 20.0)),
            (20.0, (3.0, 3.0, 0.0)),
            (55.0, (3.0, 3.0, 0.0)),
        ] {
            assert_eq!(event(long, tick), expected, "{tick}");
        }
        assert_eq!(event(slide(60, 10, 10), 9.9), (3.0, 3.0, 0.0));
    }

    #[test]
    fn the_last_slide_of_the_same_note_decides() {
        let all = [slide(61, 0, 5), slide(60, 30, 40), slide(60, 10, 20)];
        let brighter = PatternSlide {
            control: NoteControl::Brightness,
            ..slide(60, 35, 36)
        };
        let later = PatternSlide {
            note_end: 200,
            ..slide(60, 150, 160)
        };
        let slides = Slides::new(&[&all[..], &[brighter, later]].concat());
        let at = |pitch, tick| {
            let slide = slides.at(pitch, NoteControl::Pitch, tick);
            slide.map(|slide| slide.tick)
        };
        for (pitch, tick, expected) in [
            (60, 9.9, None),
            (60, 10.0, Some(10)),
            (60, 29.0, Some(10)),
            (60, 99.0, Some(30)),
            // The first note is over.
            (60, 100.0, None),
            (60, 149.0, None),
            (60, 170.0, Some(150)),
            (61, 50.0, Some(0)),
            (62, 50.0, None),
            (59, 50.0, None),
        ] {
            assert_eq!(at(pitch, tick), expected, "{pitch} at {tick}");
        }
        let bright = slides.at(60, NoteControl::Brightness, 50.0);
        assert_eq!(bright.map(|slide| slide.tick), Some(35));
        assert_eq!(slides.at(60, NoteControl::Loudness, 50.0), None);
    }
}
