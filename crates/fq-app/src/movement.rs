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

/// How much what is outside the loop is covered while it is on.
pub const OUTSIDE_LOOP: f32 = 0.5;

/// Where the playhead's strength should be, and how long it takes to get there. It comes
/// at once and leaves gently.
pub fn playhead(shows: bool) -> (f32, Duration) {
    if shows { (1.0, AT_ONCE) } else { (0.0, LEAVE) }
}
