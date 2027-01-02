//! How long things take to move. Movement is calm: short, and without bouncing.

use std::time::Duration;

use fq_ui::AT_ONCE;

/// A muted track sinks back, or returns.
pub const MUTE: Duration = Duration::from_millis(200);
/// What is outside the loop dims, or returns.
pub const LOOP: Duration = Duration::from_millis(220);
/// The playhead fades when the song stops.
const LEAVE: Duration = Duration::from_millis(250);

/// The view zooms to show everything.
pub const FIT: Duration = Duration::from_millis(280);
/// The next bars slide in.
pub const TURN: Duration = Duration::from_millis(260);

/// Notes slide to their new place.
pub const MOVE: Duration = Duration::from_millis(200);
/// A new note grows, or fades in.
pub const GROW: Duration = Duration::from_millis(140);
/// A removed note fades.
pub const REMOVE: Duration = Duration::from_millis(180);
/// A copy comes out from its original.
pub const COPY: Duration = Duration::from_millis(220);
/// The line around what Undo changed, and how much of that time it takes to fade.
pub const OUTLINE: Duration = Duration::from_millis(1_000);
pub const OUTLINE_FADE: Duration = Duration::from_millis(300);

/// A held clip rises, and settles when let go.
pub const RISE: Duration = Duration::from_millis(140);
pub const SETTLE: Duration = Duration::from_millis(200);

/// How much what is outside the loop is covered while it is on.
pub const OUTSIDE_LOOP: f32 = 0.5;

/// Where the playhead's strength should be, and how long it takes to get there. It comes
/// at once and leaves gently.
pub fn playhead(shows: bool) -> (f32, Duration) {
    if shows { (1.0, AT_ONCE) } else { (0.0, LEAVE) }
}
