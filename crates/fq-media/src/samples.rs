//! Turns stored numbers into samples.

use std::ops::RangeInclusive;

use crate::{LongAudio, Most, Refused, long::Samples};

pub(crate) const SAMPLE_RATES: RangeInclusive<u32> = 8_000..=192_000;

/// How a file stores its sound.
pub struct Format {
    pub sample_rate: u32,
    pub channels: u16,
    pub numbers: Numbers,
    /// Whether the largest byte of each number comes first.
    pub largest_first: bool,
}

#[derive(Clone, Copy)]
pub enum Numbers {
    /// 8 bits without a sign: silence is 128.
    Unsigned8,
    Whole8,
    Whole16,
    Whole24,
    Whole32,
    Decimal32,
    Decimal64,
}

impl Numbers {
    /// Whole numbers with a sign.
    pub fn whole(bits: u16) -> Result<Self, Refused> {
        match bits {
            8 => Ok(Self::Whole8),
            16 => Ok(Self::Whole16),
            24 => Ok(Self::Whole24),
            32 => Ok(Self::Whole32),
            0 => Err(Refused::Damaged),
            _ => Err(Refused::Unsupported(format!("{bits}-bit numbers"))),
        }
    }

    pub fn decimal(bits: u16) -> Result<Self, Refused> {
        match bits {
            32 => Ok(Self::Decimal32),
            64 => Ok(Self::Decimal64),
            0 => Err(Refused::Damaged),
            _ => Err(Refused::Unsupported(format!("{bits}-bit decimals"))),
        }
    }
}

impl Format {
    /// How many bytes one frame takes: a sample for each channel.
    pub fn frame(&self) -> usize {
        let bytes = match self.numbers {
            Numbers::Unsigned8 | Numbers::Whole8 => 1,
            Numbers::Whole16 => 2,
            Numbers::Whole24 => 3,
            Numbers::Whole32 | Numbers::Decimal32 => 4,
            Numbers::Decimal64 => 8,
        };
        bytes * usize::from(self.channels)
    }

    /// Reads all the samples, of which each side can have `most`. Leaves out what is not a whole
    /// frame at the end.
    pub(crate) fn read(&self, sound: &[u8], most: Most) -> Result<LongAudio, Refused> {
        if self.channels > 2 {
            return Err(Refused::TooManyChannels(self.channels));
        }
        if self.channels == 0 || !SAMPLE_RATES.contains(&self.sample_rate) {
            return Err(Refused::Damaged);
        }
        let most = most.at(self.sample_rate);
        let frames = sound.len() / self.frame();
        if frames == 0 {
            return Err(Refused::Empty);
        }
        if frames > most {
            // Rounded so that `seconds` is always more than `most`.
            let rate = self.sample_rate as usize;
            return Err(Refused::TooLong {
                seconds: u32::try_from(frames.div_ceil(rate)).unwrap_or(u32::MAX),
                most: (most / rate) as u32,
            });
        }
        // Multiplying and dividing by a power of two loses nothing.
        Ok(match self.numbers {
            Numbers::Unsigned8 => self.convert(sound, |[b]| (i16::from(b) - 128) * 256),
            Numbers::Whole8 => self.convert(sound, |b| i16::from(i8::from_le_bytes(b)) * 256),
            Numbers::Whole16 => self.convert(sound, i16::from_le_bytes),
            Numbers::Whole24 => self.convert(sound, |[a, b, c]| {
                // At the top of 32 bits, so that the sign is in the right place.
                i32::from_le_bytes([0, a, b, c]) as f32 / 2_147_483_648.0
            }),
            Numbers::Whole32 => {
                self.convert(sound, |b| i32::from_le_bytes(b) as f32 / 2_147_483_648.0)
            }
            Numbers::Decimal32 => self.convert(sound, |b| finite(f32::from_le_bytes(b))),
            Numbers::Decimal64 => self.convert(sound, |b| finite(f64::from_le_bytes(b) as f32)),
        })
    }

    /// `sample` takes the smallest byte first.
    fn convert<const BYTES: usize, S>(
        &self,
        sound: &[u8],
        sample: impl Fn([u8; BYTES]) -> S,
    ) -> LongAudio
    where
        Samples: From<Vec<S>>,
    {
        let sample = |mut bytes: [u8; BYTES]| {
            if self.largest_first {
                bytes.reverse();
            }
            sample(bytes)
        };
        let samples = sound.as_chunks().0;
        let (left, right): (Vec<S>, Option<Vec<S>>) = if self.channels == 1 {
            (samples.iter().map(|s| sample(*s)).collect(), None)
        } else {
            let frames: &[[_; 2]] = samples.as_chunks().0;
            let left = frames.iter().map(|[left, _]| sample(*left)).collect();
            let right = frames.iter().map(|[_, right]| sample(*right)).collect();
            (left, Some(right))
        };
        LongAudio {
            sample_rate: self.sample_rate,
            left: left.into(),
            right: right.map(Samples::from),
        }
    }
}

fn finite(sample: f32) -> f32 {
    if sample.is_finite() { sample } else { 0.0 }
}
