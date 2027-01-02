//! Says which track is the heaviest when the Mac can't keep up, and offers to freeze it.

use super::*;

/// How long the tracks are timed before the heaviest is named. With the time it takes to
/// notice, this is well within two seconds.
const TIMED_FOR: Duration = Duration::from_millis(500);

/// How long the offer stays.
const OFFERED_FOR: Duration = Duration::from_secs(15);

#[derive(Default)]
pub(super) struct Overload {
    /// How much trouble the sound had had when last looked.
    seen: u64,
    /// When the tracks started to be timed, and the trouble then.
    timing: Option<(Instant, u64)>,
    /// The track that can be frozen, and the news that says so.
    offer: Option<(TrackId, String)>,
    /// The track that the status line's button freezes, while it says "Freeze".
    pub button: Option<TrackId>,
}

impl<O: Output> Studio<O> {
    /// Looks for gaps in the sound. One alone could come from anywhere, so the tracks
    /// are only named if there are more while they are being timed.
    pub(super) fn follow_overload(&mut self, now: Instant) {
        let stats = self.sound.stats();
        let trouble = stats.overloads + stats.late_callbacks + stats.skipped_samples;
        let more = trouble > self.overload.seen;
        self.overload.seen = trouble;
        match self.overload.timing {
            None if more && self.is_playing() && self.sound.set_timing(true) => {
                // Forgets whatever was timed before.
                self.sound.take_costs();
                self.overload.timing = Some((now, trouble));
            }
            Some((since, before)) if now.duration_since(since) >= TIMED_FOR => {
                self.overload.timing = None;
                let costs = self.sound.take_costs();
                self.sound.set_timing(false);
                if trouble > before {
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

    /// The track to freeze, if this was a press of the "Freeze" button.
    pub(super) fn freeze_pressed(&self, id: WidgetId, action: &Action) -> Option<TrackId> {
        let pressed = id == self.ids.share && matches!(action, Action::Pressed);
        self.overload.button.filter(|_| pressed)
    }

    /// The track to freeze, if the status line, which says this, has the Freeze button.
    pub(super) fn offers_freeze(&self, status: &str) -> Option<TrackId> {
        let (id, news) = self.overload.offer.as_ref()?;
        let track = self.history.song().track(*id)?;
        (self.exported.is_some() && news == status && track.frozen().is_none()).then_some(*id)
    }
}
