//! How loud a level in decibels is, and limits on the samples that come out.

/// The lowest setting of a level, which is silent.
pub(crate) const SILENT_DB: f32 = -60.0;

/// How many times louder a sound gets at this many dB.
pub(crate) fn from_db(db: f32) -> f32 {
    10_f32.powf(db / 20.0)
}

/// Like [`from_db`], but the lowest setting of a level is silent.
pub(crate) fn amplitude(db: f32) -> f32 {
    if db <= SILENT_DB { 0.0 } else { from_db(db) }
}

/// Limits the sample to what fits.
pub(crate) fn narrowed(sample: f64) -> f32 {
    sample.max(f64::from(f32::MIN)).min(f64::from(f32::MAX)) as f32
}
