//! Long sounds, which take half the memory if their samples fit in 16 bits.

/// What a whole number of 16 bits is divided by to give a sample.
const WHOLE: f32 = 32_768.0;

/// A sound in memory, at the sample rate of its file.
#[derive(Clone, Debug, PartialEq)]
pub struct LongAudio {
    pub sample_rate: u32,
    pub left: Samples,
    /// `None` if the file has one channel. Otherwise as long as `left`, and stored in the same way.
    pub right: Option<Samples>,
}

/// One side of a sound.
#[derive(Clone, Debug, PartialEq)]
pub enum Samples {
    /// 32,768 is full level.
    Whole(Vec<i16>),
    /// 1 is full level.
    Decimal(Vec<f32>),
}

impl From<Vec<i16>> for Samples {
    fn from(samples: Vec<i16>) -> Self {
        Self::Whole(samples)
    }
}

impl From<Vec<f32>> for Samples {
    fn from(samples: Vec<f32>) -> Self {
        Self::Decimal(samples)
    }
}

impl Samples {
    pub fn len(&self) -> usize {
        match self {
            Self::Whole(samples) => samples.len(),
            Self::Decimal(samples) => samples.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The same samples, where 1 is full level.
    pub fn into_decimals(self) -> Vec<f32> {
        match self {
            // Dividing by a power of two loses nothing.
            Self::Whole(samples) => samples.iter().map(|s| f32::from(*s) / WHOLE).collect(),
            Self::Decimal(samples) => samples,
        }
    }

    fn fits_16_bits(&self) -> bool {
        match self {
            Self::Whole(_) => true,
            Self::Decimal(samples) => samples.iter().all(|sample| {
                let whole = sample * WHOLE;
                // The cast stops at the ends, so what is beyond them does not come back the same.
                f32::from(whole as i16) == whole
            }),
        }
    }

    fn into_16_bits(self) -> Self {
        match self {
            Self::Decimal(samples) => {
                Self::Whole(samples.iter().map(|s| (s * WHOLE) as i16).collect())
            }
            whole => whole,
        }
    }
}

impl LongAudio {
    /// The same sound in less memory, if there is a way: one side if both are the same, and
    /// 16 bits if no sample has more.
    pub(crate) fn smaller(self) -> Self {
        let Self {
            sample_rate,
            left,
            right,
        } = self;
        let right = right.filter(|right| *right != left);
        let fits = left.fits_16_bits() && right.as_ref().is_none_or(Samples::fits_16_bits);
        if !fits {
            return Self {
                sample_rate,
                left,
                right,
            };
        }
        Self {
            sample_rate,
            left: left.into_16_bits(),
            right: right.map(Samples::into_16_bits),
        }
    }
}
