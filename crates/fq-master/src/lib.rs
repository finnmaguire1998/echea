//! Works out finished songs for the mastering app, without a window.
//!
//! A [`Release`] is a list of songs with one aim for their loudness. [`finish`] finds how far
//! to turn one of them up or down to reach it, and [`render`] gives the finished sound. Both
//! send the sound through a [`Chain`] of four effects, which also plays live, so that what
//! people hear is what they get.
//!
//! Nothing here reads or writes files. A release turns into bytes and back.

mod chain;
mod finish;
mod release;
mod tone;

pub use chain::Chain;
pub use finish::{Finished, finish, finish_from, render};
pub use release::{
    Aim, COMPRESSOR, EFFECTS, EQUALISER, EffectSettings, LIMITER, MOST_SONGS, Release, Song,
    Source, UTILITY, Unreadable,
};
pub use tone::{BANDS, average_tone, band_hertz};
