//! Says which track is the heaviest when the Mac can't keep up, and offers to freeze it.

use super::*;

/// How long the tracks are timed before the heaviest is named. With the time it takes to
/// notice, this is well within two seconds.
const TIMED_FOR: Duration = Duration::from_millis(500);

/// How long it keeps timing while it waits for a second gap. Any longer, and the name would
/// come more than two seconds after the first.
const WAIT_FOR_MORE: Duration = Duration::from_millis(1500);

/// A gap this soon after another one is not alone, even if that one's timing is over.
const NOT_ALONE: Duration = Duration::from_secs(10);

/// How long the offer stays.
const OFFERED_FOR: Duration = Duration::from_secs(15);

#[derive(Default)]
pub(super) struct Overload {
    /// How much trouble the sound had had when last looked.
    seen: u64,
    /// When the tracks started to be timed, the trouble then, and whether there had been
    /// a gap not long before.
    timing: Option<(Instant, u64, bool)>,
    /// When the last gap was.
    last: Option<Instant>,
    /// The track that can be frozen, and the news that says so.
    offer: Option<(TrackId, String)>,
    /// What the status line's button does, while it is not "Share".
    pub button: Option<StatusButton>,
}

#[derive(Clone, Copy)]
pub(super) enum StatusButton {
    Freeze(TrackId),
    CancelRender,
}

impl<O: Output> Studio<O> {
    /// Looks for gaps in the sound. One alone could come from anywhere, so the tracks
    /// are only named if there are more while they are being timed.
    pub(super) fn follow_overload(&mut self, now: Instant) {
        let stats = self.sound.stats();
        let trouble = stats.overloads + stats.late_callbacks + stats.skipped_samples;
        let more = trouble > self.overload.seen;
        self.overload.seen = trouble;
        let before_this = self.overload.last;
        if more {
            self.overload.last = Some(now);
        }
        match self.overload.timing {
            None if more && self.sound.set_timing(true) => {
                // Forgets whatever was timed before.
                self.sound.take_costs();
                let not_alone =
                    before_this.is_some_and(|last| now.duration_since(last) < NOT_ALONE);
                self.overload.timing = Some((now, trouble, not_alone));
            }
            Some((since, before, not_alone)) if now.duration_since(since) >= TIMED_FOR => {
                let again = not_alone || trouble > before;
                if !again && now.duration_since(since) < WAIT_FOR_MORE {
                    return;
                }
                self.overload.timing = None;
                let costs = self.sound.take_costs();
                self.sound.set_timing(false);
                if again {
                    self.offer_freeze(costs, now);
                }
            }
            _ => {}
        }
    }

    /// Names the heaviest of the tracks that can be frozen.
    fn offer_freeze(&mut self, costs: Vec<(TrackId, u64)>, now: Instant) {
        let song = self.history.song();
        let can_freeze = |(id, cost): &(TrackId, u64)| {
            let track = song.track(*id);
            *cost > 0 && track.is_some_and(|t| t.frozen().is_none() && t.kind() != Track::SOUND)
        };
        let heaviest = costs.into_iter().filter(can_freeze);
        let Some((id, _)) = heaviest.max_by_key(|(_, cost)| *cost) else {
            return;
        };
        let Some(track) = song.track(id) else { return };
        let name = crate::drop::shorter(&track.info().name);
        let news = format!("Overloaded. “{name}” is the heaviest track.");
        self.overload.offer = Some((id, news.clone()));
        self.exported = Some((news, now + OFFERED_FOR));
    }

    /// What the status line's button should do, while the status line says this.
    pub(super) fn status_button(&self, status: &str) -> Option<StatusButton> {
        if self.render_status().as_deref() == Some(status) {
            return Some(StatusButton::CancelRender);
        }
        self.offers_freeze(status).map(StatusButton::Freeze)
    }

    /// Does what the status line's button says, if this was a press of it and it is not
    /// "Share".
    pub(super) fn press_status_button(&mut self, id: WidgetId, action: &Action) -> bool {
        let pressed = id == self.ids.share && matches!(action, Action::Pressed);
        match self.overload.button.filter(|_| pressed) {
            Some(StatusButton::Freeze(track)) => self.freeze(track),
            Some(StatusButton::CancelRender) => self.cancel_render(),
            None => return false,
        }
        true
    }

    /// The track to freeze, if the status line, which says this, has the Freeze button.
    fn offers_freeze(&self, status: &str) -> Option<TrackId> {
        let (id, news) = self.overload.offer.as_ref()?;
        let track = self.history.song().track(*id)?;
        (self.exported.is_some() && news == status && track.frozen().is_none()).then_some(*id)
    }
}
