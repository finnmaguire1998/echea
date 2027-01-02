//! Real-time audio engine. It has no dependencies and also builds for WebAssembly.

pub mod align;
pub mod channel;
pub mod conductor;
pub mod cue;
pub mod dealer;
pub mod device;
pub mod effect;
pub mod engine;
pub mod input;
pub mod live;
pub mod meter;
pub mod nodes;
pub mod note_stage;
pub mod phrase;
pub mod plan;
pub mod player;
pub mod record;
pub mod sample;
mod slides;
pub mod song_time;
mod sound_ring;
pub mod spsc;
pub mod workers;
