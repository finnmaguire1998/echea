//! Score: a slow drawing of the song's notes as it plays, to leave open while listening.
//!
//! [`Heard`] remembers which stretches of the song were played, one after the other. Every
//! place and strength is worked out from that and the playhead, so the drawing rests by
//! itself when the song stops, and no note remembers how far it has faded.

use std::{
    collections::{BTreeSet, VecDeque},
    ops::Range,
    time::{Duration, Instant},
};

use fq_devices::drum_kit;
use fq_gfx::{Primitive, Rect, Scene, TextLayout};
use fq_model::{ClipTimes, LoopRange, Note, Song, Track, TrackId};
use fq_time::{TICKS_PER_SIXTEENTH, Tempo};
use fq_ui::{
    accesskit,
    look::{self, Theme},
    tree::{Event, EventCtx, Handled, LayoutCtx, Motion, PaintCtx, Size, Widget},
};

/// How many seconds of music the width shows, at any tempo.
const WIDTH: f64 = 10.0;
/// What sounds now is this far across, unless the drawing stands still.
const NOW: f64 = 0.72;
/// How far along the width the lines have all of their strength again after the left edge.
const EDGE: f32 = 0.25;
/// The fade at the left edge is drawn as this many bands.
const BANDS: u8 = 32;
/// How much of its track's colour a line has before it is heard, and long after.
const REST: f32 = 0.15;
/// The same while it sounds. Less than the faintest loud note in the grid.
const FIRM: f32 = 0.75;
/// Seconds until a line is firm. A shorter note still gets there.
const RISE: f64 = 0.3;
/// Seconds from firm back to resting, once the note has ended.
const FALL: f64 = 6.0;
/// The lines of a track that is muted are gone in this long.
const MUTE: Duration = Duration::from_millis(160);
/// How thick the line of the softest and the loudest note is.
const THICK: [f32; 2] = [1.25, 3.0];
/// A line ends this much before its note, so that repeated notes stay apart.
const APART: f32 = 2.0;
/// The empty part above the highest line and below the lowest, as a part of the height.
const MARGIN: f32 = 0.1;
/// The height shows at least this many semitones.
const LEAST_SPAN: f32 = 24.0;
/// Stretches that ended longer ago than this many seconds are forgotten.
const KEPT: f64 = 15.0;
/// A playhead this many seconds ahead of the time that has passed has jumped.
const JUMP: f64 = 0.25;
/// A playhead this much earlier than in the last frame is not quite steady, and has not
/// jumped.
const WOBBLE: i64 = TICKS_PER_SIXTEENTH / 2;
/// A note that is under way where playing, a clip or a repeat starts is heard if this much of
/// it is left.
const LEAST_LEFT: i64 = TICKS_PER_SIXTEENTH;
/// Longer than any song.
const NO_END: i64 = Song::LONGEST * 2;

const EMPTY: &str = "Score draws the notes of your song. Drums and sound files are not drawn.";

/// A stretch of the song that was played without a jump.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stretch {
    /// Notes are drawn from here.
    from: i64,
    /// It was heard from here. Notes that ended before this were not.
    heard: i64,
    to: i64,
}

/// A stretch of the song, and where it is in the time that has been played.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Section {
    song: Range<i64>,
    heard: i64,
    /// Where it starts. The playhead is at [`Heard::played`].
    at: i64,
}

/// What was heard, in order. The last stretch goes on until now.
#[derive(Debug)]
struct Heard {
    stretches: VecDeque<Stretch>,
    /// When the playhead was last seen. `None` while stopped.
    last: Option<Instant>,
    /// Nothing has been played since the song was opened.
    unplayed: bool,
    /// How many ticks have been played in all.
    played: i64,
    /// `played` when the page that shows now began, for a drawing that stands still.
    page: i64,
}

impl Heard {
    /// Nothing yet. The playhead will start from here.
    fn nothing(at: i64) -> Self {
        Self {
            stretches: VecDeque::from([Stretch {
                from: 0,
                heard: at,
                to: at,
            }]),
            last: None,
            unplayed: true,
            played: 0,
            page: 0,
        }
    }

    /// Where the playhead is or stopped.
    fn now(&self) -> i64 {
        self.stretches.back().map_or(0, |stretch| stretch.to)
    }

    /// Moves on to here. `at` is `None` while the song is stopped, and then it will play from
    /// `cursor`. `since` is how far the song has played since Play or since it was moved,
    /// because it is a little further on by the time that it is first seen. Returns whether
    /// anything changed.
    fn follow(
        &mut self,
        at: Option<i64>,
        since: i64,
        cursor: i64,
        around: LoopRange,
        tempo: Tempo,
        now: Instant,
    ) -> bool {
        let Some(at) = at else {
            self.last = None;
            let moved = self.unplayed && cursor != self.now();
            if moved {
                *self = Self::nothing(cursor);
            }
            return moved;
        };
        let last = self.last.replace(now);
        if self.unplayed {
            *self = Self {
                last: self.last,
                unplayed: false,
                ..Self::nothing((at - since).max(0))
            };
            self.advance(at - self.now());
            return true;
        }
        let Some(last) = last else {
            self.jump((at - since).max(0));
            self.advance(at - self.now());
            return true;
        };
        let old = self.now();
        if at == old {
            return false;
        }
        let passed = now.saturating_duration_since(last).as_secs_f64();
        let reach = tempo.ticks(passed + JUMP);
        let end = end_of(around);
        let goes_round = around.on && old <= end && (around.start..end).contains(&at);
        if at > old && at - old <= reach {
            self.advance(at - old);
        } else if at < old && goes_round && end - old + at - around.start <= reach {
            self.advance(end - old);
            self.jump(around.start);
            self.advance(at - around.start);
        } else if at < old && old - at < WOBBLE {
            return false;
        } else {
            // More than this is not from a jump that was made after the last frame.
            let since = if since <= reach { since } else { 0 };
            self.jump((at - since).max(0));
            self.advance(at - self.now());
        }
        let kept = tempo.ticks(KEPT);
        let mut ago: i64 = self.stretches.iter().map(|s| s.to - s.from).sum();
        while self.stretches.len() > 1 {
            ago -= self.stretches[0].to - self.stretches[0].from;
            if ago < kept {
                break;
            }
            self.stretches.pop_front();
        }
        if self.played - self.page >= tempo.ticks(WIDTH) {
            self.page = self.played;
        }
        true
    }

    fn advance(&mut self, by: i64) {
        if let Some(stretch) = self.stretches.back_mut() {
            stretch.to += by;
        }
        self.played += by;
    }

    fn jump(&mut self, to: i64) {
        self.stretches.push_back(Stretch {
            from: to,
            heard: to,
            to,
        });
    }

    /// What to draw between these two places in the time played: what was heard, and after
    /// it what comes next.
    fn sections(&self, view: Range<i64>, around: LoopRange) -> Vec<Section> {
        let mut sections = Vec::new();
        let mut end = self.played;
        for (i, stretch) in self.stretches.iter().rev().enumerate() {
            let at = end - (stretch.to - stretch.from);
            let loop_end = end_of(around);
            let to = match i {
                0 if around.on && stretch.to < loop_end => loop_end,
                0 => NO_END,
                _ => stretch.to,
            };
            sections.push(Section {
                song: stretch.from..to,
                heard: stretch.heard,
                at,
            });
            end = at;
            if end <= view.start {
                break;
            }
        }
        // The loop, for as often as it is in sight.
        let current = &sections[0].song;
        if current.end < NO_END {
            let mut at = sections[0].at + (current.end - current.start);
            while at < view.end {
                sections.push(Section {
                    song: around.start..end_of(around),
                    heard: around.start,
                    at,
                });
                at += around.length;
            }
        }
        sections
    }
}

/// Where the loop ends.
fn end_of(around: LoopRange) -> i64 {
    around.start.saturating_add(around.length)
}

/// How much of its track's colour a line has, this many seconds after its note began. `lasts`
/// is how long the note sounds.
fn strength(since: f64, lasts: f64, fades: bool) -> f32 {
    if since < 0.0 {
        return REST;
    }
    let firm = if !fades {
        f64::from(u8::from(since < lasts))
    } else if since < RISE {
        since / RISE
    } else {
        // Fast at first, and ever slower.
        let gone = (since - lasts.max(RISE)).max(0.0) / FALL;
        (1.0 - gone).max(0.0).powi(2)
    };
    REST + (FIRM - REST) * firm as f32
}

/// Calls `draw` for the faintest of these lines first. Lines that are about as strong keep
/// their order. It counts how many there are of each strength, which is several times faster
/// than sorting thousands of them.
fn draw_by_strength(lines: &[Line], mut draw: impl FnMut(&Line)) {
    let level = |line: &Line| usize::from((line.0 * 255.0) as u8);
    let mut places = [0; 257];
    for line in lines {
        places[level(line) + 1] += 1;
    }
    for i in 1..places.len() {
        places[i] += places[i - 1];
    }
    let mut order = vec![0_u32; lines.len()];
    for (i, line) in lines.iter().enumerate() {
        let place = &mut places[level(line)];
        order[*place] = i as u32;
        *place += 1;
    }
    for i in order {
        draw(&lines[i as usize]);
    }
}

/// How strong a line is, its track, its ends, its height and how thick it is.
type Line = (f32, u8, [f32; 2], f32, f32);

/// The notes of one clip.
#[derive(Debug)]
struct Part {
    /// The place of its track in [`Score::tracks`].
    track: u8,
    times: ClipTimes,
    /// As they sound, by where they start in the content.
    notes: Vec<Note>,
    longest: i64,
}

impl Part {
    /// Calls `draw` for every note that is heard in this stretch of the song, with where it
    /// starts and ends there. It may start before the stretch.
    fn notes_in(&self, song: Range<i64>, mut draw: impl FnMut(&Note, i64, i64)) {
        let times = &self.times;
        let (content_end, end) = (times.content_end(), times.end().min(song.end));
        let first = content_end - times.offset;
        let mut pass = |at: i64, content: Range<i64>| {
            // From the content to the song.
            let away = at - content.start;
            let stop = (at + (content.end - content.start)).min(times.end());
            let from = content.start.max(song.start - away) - self.longest;
            let to = content.end.min(end - away);
            let notes = &self.notes;
            let from = notes.partition_point(|note| note.start < from);
            let to = notes.partition_point(|note| note.start < to);
            for note in notes.get(from..to).unwrap_or_default() {
                let (start, end) = ((note.start + away).max(at), (note.end() + away).min(stop));
                // One that began before this pass is heard from its edge, if enough is left.
                let least = if note.start < content.start {
                    LEAST_LEFT
                } else {
                    1
                };
                if end > song.start && end - start >= least {
                    draw(note, start, end);
                }
            }
        };
        if times.start < end && times.start + first > song.start {
            pass(times.start, times.offset..content_end);
        }
        // Straight to the first repeat in sight.
        let repeats = times.start.saturating_add(first);
        let skipped = ((song.start - repeats) / times.loop_length).max(0);
        let mut at = repeats.saturating_add(skipped * times.loop_length);
        while at < end {
            pass(at, times.loop_start..content_end);
            at += times.loop_length;
        }
    }
}

struct Drawn {
    id: TrackId,
    /// Tells its fade apart from those of the other tracks, for as long as it is here.
    slot: u8,
    color: u8,
}

/// The widget. It fills its tab.
pub struct Score {
    heard: Heard,
    tracks: Vec<Drawn>,
    parts: Vec<Part>,
    /// The lowest and highest pitch of all the parts.
    pitches: [u8; 2],
    tempo: Tempo,
    around: LoopRange,
    /// The tracks that are not heard, because of mute or solo.
    silent: BTreeSet<TrackId>,
    motion: Motion,
    empty: Option<TextLayout>,
}

impl Score {
    pub fn new(song: &Song) -> Self {
        let mut score = Self {
            heard: Heard::nothing(0),
            tracks: Vec::new(),
            parts: Vec::new(),
            pitches: [0; 2],
            tempo: song.tempo(),
            around: song.loop_range(),
            silent: BTreeSet::new(),
            motion: Motion::Off,
            empty: None,
        };
        score.show(song);
        score
    }

    /// Takes the notes of the song as it is now.
    pub fn show(&mut self, song: &Song) {
        self.tempo = song.tempo();
        self.around = song.loop_range();
        let old = std::mem::take(&mut self.tracks);
        self.parts.clear();
        for (id, track) in song.tracks() {
            if [Track::RACK, drum_kit::ID].contains(&track.kind()) {
                continue;
            }
            for (_, clip) in track.clips() {
                let times = clip.times();
                let notes = clip.heard_notes().into_iter().map(|(_, note)| note);
                let mut notes: Vec<_> = notes
                    .filter(|note| note.start < times.content_end())
                    .collect();
                notes.sort_by_key(|note| note.start);
                self.parts.push(Part {
                    track: self.tracks.len() as u8,
                    times,
                    longest: notes.iter().map(|note| note.length).max().unwrap_or(0),
                    notes,
                });
            }
            let kept = old.iter().find(|track| track.id == id);
            let slot = kept.map(|track| track.slot).or_else(|| {
                let used = old.iter().chain(&self.tracks);
                (0..=u8::MAX).find(|slot| used.clone().all(|track| track.slot != *slot))
            });
            self.tracks.push(Drawn {
                id,
                slot: slot.unwrap_or(u8::MAX),
                color: track.info().color,
            });
        }
        self.parts.retain(|part| !part.notes.is_empty());
        let pitches = || self.parts.iter().flat_map(|part| &part.notes);
        let pitches = pitches().map(|note| note.pitch);
        self.pitches = [
            pitches.clone().min().unwrap_or(0),
            pitches.max().unwrap_or(0),
        ];
    }

    /// Which tracks are muted, or left out by a solo.
    pub fn set_silent(&mut self, silent: BTreeSet<TrackId>) {
        self.silent = silent;
    }

    /// Another song was opened.
    pub fn restart(&mut self) {
        self.heard = Heard::nothing(0);
    }

    pub fn set_motion(&mut self, motion: Motion) {
        self.motion = motion;
    }

    /// Moves on to the playhead, which is `None` while the song is stopped. Call this even
    /// while another tab shows. `since` is how far it has played since Play or since it was
    /// moved. Returns whether the drawing changed.
    pub fn follow(
        &mut self,
        at: Option<i64>,
        since: i64,
        cursor: i64,
        around: LoopRange,
        tempo: Tempo,
        now: Instant,
    ) -> bool {
        self.heard.follow(at, since, cursor, around, tempo, now)
    }

    /// The time played at the left edge.
    fn left(&self) -> i64 {
        if self.motion == Motion::Full {
            self.heard.played - self.tempo.ticks(WIDTH * NOW)
        } else {
            self.heard.page
        }
    }

    /// From the top to the bottom of the area, for a pitch.
    fn height(&self, pitch: u8) -> f32 {
        let [low, high] = self.pitches.map(f32::from);
        let span = (high - low).max(LEAST_SPAN);
        let top = (low + high + span) / 2.0;
        MARGIN + (1.0 - 2.0 * MARGIN) * (top - f32::from(pitch)) / span
    }

    /// Calls `draw` for every line in sight, the faintest first. `shown` is how much there is
    /// of each track.
    fn lines(&self, area: Rect, shown: &[f32], mut draw: impl FnMut(&Line)) {
        let left = self.left();
        let right = left + self.tempo.ticks(WIDTH);
        let second = self.tempo.seconds(1);
        let scale = second / WIDTH * f64::from(area.w);
        let heights: [f32; 128] =
            std::array::from_fn(|pitch| area.y + area.h * self.height(pitch as u8));
        let x = |at: i64| area.x + ((at - left) as f64 * scale) as f32;
        let fades = self.motion != Motion::Off;
        let mut heard = Vec::new();
        for section in self.heard.sections(left..right, self.around) {
            // From the song to the time played.
            let away = section.at - section.song.start;
            let seen = section.song.start.max(left - away)..section.song.end.min(right - away);
            if seen.is_empty() {
                continue;
            }
            for part in &self.parts {
                let shown = shown[usize::from(part.track)];
                if shown <= 0.0 {
                    continue;
                }
                part.notes_in(seen.clone(), |note, start, end| {
                    let end = end.min(section.song.end);
                    let strength = if start < section.heard && end - section.heard < LEAST_LEFT {
                        REST
                    } else {
                        let began = start.max(section.heard);
                        let since = (self.heard.played - away - began) as f64 * second;
                        strength(since, (end - began) as f64 * second, fades)
                    };
                    let loud = f32::from(note.velocity.saturating_sub(1)) / 126.0;
                    let thick = THICK[0] + (THICK[1] - THICK[0]) * loud;
                    let from = x(start.max(section.song.start) + away) + thick / 2.0;
                    let to = (x(end + away) - APART - thick / 2.0).max(from);
                    let y = heights[usize::from(note.pitch & 127)];
                    let line = (strength * shown, part.track, [from, to], y, thick);
                    if strength > REST {
                        heard.push(line);
                    } else {
                        draw(&line);
                    }
                });
            }
        }
        // So that no faint line covers a firm one.
        draw_by_strength(&heard, draw);
    }

    /// Draws the song, with this much of each track.
    pub fn draw(&self, area: Rect, shown: &[f32], theme: Theme, scene: &mut Scene) {
        // Worked out once, because there can be thousands of lines.
        let whole = self.tracks.iter().map(|track| theme.track(track.color));
        let whole: Vec<_> = whole.collect();
        let gone = theme.panel();
        self.lines(area, shown, |&(strength, track, [from, to], y, width)| {
            scene.push(Primitive::Line {
                from: [from, y],
                to: [to, y],
                width,
                // Solid, so that lines on top of each other are no stronger than one.
                color: gone.mix(whole[usize::from(track)], strength),
            });
        });
        if self.motion == Motion::Full {
            Self::paint_edge(area, theme, scene);
        }
    }

    /// Lets the lines fade into the panel near the left edge. They are drawn first.
    fn paint_edge(area: Rect, theme: Theme, scene: &mut Scene) {
        let width = area.w * EDGE / f32::from(BANDS);
        for band in 0..BANDS {
            let part = 1.0 - f32::from(band) / f32::from(BANDS);
            let rect = Rect::new(area.x + f32::from(band) * width, area.y, width, area.h);
            scene.fill(rect, 0.0, theme.panel().with_opacity(part));
        }
    }
}

impl Widget for Score {
    fn layout(&mut self, ctx: &mut LayoutCtx, max: Size) -> Size {
        ctx.accept_focus();
        let empty = &mut self.empty;
        empty.get_or_insert_with(|| ctx.text.layout(EMPTY, look::SMALL_TEXT, None));
        max
    }

    fn event(&mut self, ctx: &mut EventCtx, event: &Event) -> Handled {
        if let Event::PointerDown { .. } = event {
            ctx.request_focus();
            return Handled::Yes;
        }
        Handled::No
    }

    fn paint(&self, ctx: &mut PaintCtx, scene: &mut Scene) {
        let (theme, area) = (ctx.theme(), ctx.rect());
        scene.fill(area, 0.0, theme.panel());
        let shown: Vec<f32> = self
            .tracks
            .iter()
            .map(|track| {
                let target = if self.silent.contains(&track.id) {
                    0.0
                } else {
                    1.0
                };
                ctx.ease(track.slot, target, MUTE)
            })
            .collect();
        scene.push_clip(area);
        if self.parts.is_empty() {
            if let Some(text) = &self.empty {
                let origin = [
                    area.x + (area.w - text.width()) / 2.0,
                    area.y + (area.h - text.height()) / 2.0,
                ];
                scene.push(Primitive::Text {
                    layout: text.clone(),
                    origin,
                    color: theme.faint_text(),
                });
            }
        } else {
            self.draw(area, &shown, theme, scene);
        }
        scene.pop_clip();
        // Nothing but the lines shows while the song plays.
        if ctx.shows_ring() && self.heard.last.is_none() {
            let reach = look::RING_REACH;
            let inside = Rect::new(
                area.x + reach,
                area.y + reach,
                area.w - 2.0 * reach,
                area.h - 2.0 * reach,
            );
            look::ring(scene, theme, inside, look::RADIUS);
        }
    }

    fn access(&self, node: &mut accesskit::Node) {
        node.set_role(accesskit::Role::Image);
        node.set_label("The song's notes, drawn as slow lines");
    }
}

#[cfg(test)]
mod tests {
    use fq_model::{Clip, ClipId, DeviceId, NoteId};
    use fq_time::TICKS_PER_QUARTER as BEAT;

    use super::*;

    const AREA: Rect = Rect::new(0.0, 0.0, 1000.0, 100.0);
    const OFF: LoopRange = LoopRange {
        start: 0,
        length: 4 * BEAT,
        on: false,
    };
    const ON: LoopRange = LoopRange { on: true, ..OFF };

    fn tempo(bpm: f64) -> Tempo {
        Tempo::new(bpm).unwrap()
    }

    fn note(pitch: u8, start: i64, length: i64) -> Note {
        Note {
            pitch,
            start,
            length,
            velocity: 127,
        }
    }

    fn part(times: ClipTimes, notes: &[Note]) -> Part {
        Part {
            track: 0,
            times,
            notes: notes.to_vec(),
            longest: notes.iter().map(|note| note.length).max().unwrap_or(0),
        }
    }

    /// Plays at 60 beats a minute, so that a beat is a second, with frames 50 ms apart.
    struct Fake {
        score: Score,
        around: LoopRange,
        now: Instant,
    }

    impl Fake {
        fn new(around: LoopRange, notes: &[Note]) -> Self {
            let mut score = Score::new(&Song::default());
            score.motion = Motion::Full;
            score.tempo = tempo(60.0);
            score.around = around;
            score.tracks = vec![Drawn {
                id: TrackId::new(1),
                slot: 0,
                color: 0,
            }];
            score.parts = vec![part(ClipTimes::new(0, 400 * BEAT), notes)];
            score.pitches = [60, 72];
            Self {
                score,
                around,
                now: Instant::now(),
            }
        }

        fn frame(&mut self, at: Option<i64>, ms: u64) -> bool {
            self.now += Duration::from_millis(ms);
            let tempo = self.score.tempo;
            self.score.follow(at, 0, 0, self.around, tempo, self.now)
        }

        /// Plays this stretch, going round the loop if it is on.
        fn play(&mut self, from: i64, seconds: f64) {
            let frames = (seconds * 20.0).round() as i64;
            for i in 0..=frames {
                let mut at = from + i * BEAT / 20;
                let end = end_of(self.around);
                if self.around.on && at >= end {
                    at = self.around.start + (at - end) % self.around.length;
                }
                self.frame(Some(at), 50);
            }
        }

        /// The strength and ends of each line, from left to right.
        fn lines(&self) -> Vec<(f32, [f32; 2])> {
            let mut lines = Vec::new();
            self.score
                .lines(AREA, &[1.0], |line| lines.push((line.0, line.2)));
            lines.sort_by(|a, b| a.1[0].total_cmp(&b.1[0]));
            lines
        }

        /// How strong the only line is.
        fn strength(&self) -> f32 {
            let lines = self.lines();
            assert_eq!(lines.len(), 1, "{lines:?}");
            lines[0].0
        }
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1.6
    }

    #[test]
    fn a_line_firms_up_holds_and_fades_slowly() {
        let at = |since| strength(since, 2.0, true);
        assert_eq!(at(-0.01), REST);
        assert!((at(0.15) - 0.45).abs() < 1e-5);
        assert_eq!([at(0.3), at(2.0)], [FIRM; 2]);
        assert!(at(3.0) < FIRM && at(3.0) > at(5.0) && at(5.0) > REST);
        assert_eq!(at(8.01), REST);
    }

    #[test]
    fn a_short_note_gets_firm_too() {
        assert!((strength(0.2999, 0.01, true) - FIRM).abs() < 0.01);
        assert!((strength(0.31, 0.01, true) - FIRM).abs() < 0.01);
    }

    #[test]
    fn with_no_movement_a_line_is_firm_or_resting() {
        let at = |since| strength(since, 2.0, false);
        assert_eq!(
            [at(-1.0), at(0.0), at(1.9), at(2.0)],
            [REST, FIRM, FIRM, REST]
        );
    }

    #[test]
    fn no_line_is_as_strong_as_the_notes_in_the_grid() {
        // The strongest that Theme::track_note makes the loudest note.
        const { assert!(FIRM < 0.88) };
        assert_eq!([REST, FIRM], [0.15, 0.75]);
    }

    #[test]
    fn lines_drift_to_the_left_as_the_song_plays() {
        let mut fake = Fake::new(OFF, &[note(60, 2 * BEAT, BEAT)]);
        fake.frame(Some(0), 50);
        let [from, to] = fake.lines()[0].1;
        // Two seconds after the place that sounds now, and a second long.
        assert!(near(from, 920.0) && near(to, 1020.0 - APART), "{from} {to}");
        assert_eq!(fake.strength(), REST);
        fake.play(0, 2.5);
        let [from, _] = fake.lines()[0].1;
        assert!(near(from, 670.0), "{from}");
        assert_eq!(fake.strength(), FIRM);
    }

    #[test]
    fn the_pace_is_the_same_at_any_tempo() {
        for bpm in [60.0, 180.0] {
            let mut fake = Fake::new(OFF, &[note(60, 0, BEAT)]);
            fake.score.tempo = tempo(bpm);
            for frame in 0..=40 {
                let at = fake.score.tempo.ticks(f64::from(frame) * 0.05);
                fake.frame(Some(at), 50);
            }
            // Two seconds of a width that is ten seconds.
            let [from, _] = fake.lines()[0].1;
            assert!(near(from, 520.0), "{from} at {bpm}");
        }
    }

    #[test]
    fn stop_leaves_everything_where_it_is() {
        let mut fake = Fake::new(OFF, &[note(60, 0, BEAT), note(62, 2 * BEAT, BEAT)]);
        fake.play(0, 2.5);
        let before = fake.lines();
        assert!(!fake.frame(None, 50));
        assert!(!fake.frame(None, 60_000));
        assert_eq!(fake.lines(), before);
    }

    #[test]
    fn playing_from_another_place_keeps_what_was_heard() {
        let mut fake = Fake::new(OFF, &[note(60, 0, BEAT), note(62, 40 * BEAT, BEAT)]);
        fake.play(0, 1.0);
        fake.frame(None, 50);
        fake.play(40 * BEAT, 1.0);
        let lines = fake.lines();
        // The first a second before the second one, though they are 40 apart in the song.
        assert_eq!(lines.len(), 2);
        assert!(
            near(lines[0].1[0], 520.0) && near(lines[1].1[0], 620.0),
            "{lines:?}"
        );
        assert!(lines[0].0 < lines[1].0);
        // The same if the playhead is moved while it plays.
        fake.play(100 * BEAT, 1.0);
        let moved = fake.lines();
        assert!(near(moved[1].1[0], 520.0), "{moved:?}");
    }

    #[test]
    fn a_playhead_that_wobbles_has_not_jumped() {
        let mut fake = Fake::new(OFF, &[note(60, 0, 4 * BEAT)]);
        fake.play(0, 1.0);
        assert!(!fake.frame(Some(BEAT - 10), 10));
        // After a late frame too.
        fake.frame(Some(3 * BEAT), 2_000);
        assert_eq!(fake.score.heard.stretches.len(), 1);
    }

    #[test]
    fn the_loop_drifts_on_and_shows_what_comes_next() {
        let mut fake = Fake::new(ON, &[note(60, 0, BEAT), note(62, 20 * BEAT, BEAT)]);
        fake.play(0, 6.0);
        // Four seconds apart: two that were heard, and one to come.
        let starts: Vec<_> = fake.lines().iter().map(|(_, ends)| ends[0]).collect();
        assert_eq!(starts.len(), 3, "{starts:?}");
        for (start, expected) in starts.iter().zip([120.0, 520.0, 920.0]) {
            assert!(near(*start, expected), "{starts:?}");
        }
        assert_eq!(fake.lines()[2].0, REST);
        assert!(fake.lines()[0].0 < fake.lines()[1].0);
    }

    #[test]
    fn what_comes_after_the_loop_shows_once_it_is_off() {
        let mut fake = Fake::new(OFF, &[note(62, 5 * BEAT, BEAT)]);
        fake.play(0, 3.0);
        assert_eq!(fake.lines().len(), 1);
        (fake.around, fake.score.around) = (ON, ON);
        assert_eq!(fake.lines().len(), 0);
    }

    #[test]
    fn a_note_under_way_where_playing_starts_is_heard_if_enough_is_left() {
        for (length, firm) in [(4 * BEAT, true), (BEAT + LEAST_LEFT - 1, false)] {
            let mut fake = Fake::new(OFF, &[note(60, 0, length)]);
            fake.play(BEAT, 0.5);
            assert_eq!(fake.strength() > REST, firm, "{length}");
        }
    }

    #[test]
    fn before_playing_it_shows_the_notes_around_the_cursor() {
        let mut fake = Fake::new(OFF, &[note(60, 0, BEAT), note(62, 9 * BEAT, BEAT)]);
        let (now, tempo) = (fake.now, fake.score.tempo);
        assert!(fake.score.follow(None, 0, 7 * BEAT, OFF, tempo, now));
        assert!(!fake.score.follow(None, 0, 7 * BEAT, OFF, tempo, now));
        let lines = fake.lines();
        assert_eq!(lines.iter().map(|(s, _)| *s).collect::<Vec<_>>(), [REST; 2]);
        assert!(near(lines[0].1[0], 20.0) && near(lines[1].1[0], 920.0));
        // Afterwards, moving the cursor leaves the drawing alone.
        fake.play(7 * BEAT, 0.5);
        let before = fake.lines();
        assert!(!fake.score.follow(None, 0, 90 * BEAT, OFF, tempo, now));
        assert_eq!(fake.lines(), before);
    }

    #[test]
    fn with_reduced_motion_nothing_moves_until_the_next_ten_seconds() {
        let mut fake = Fake::new(OFF, &[note(60, 2 * BEAT, BEAT), note(62, 12 * BEAT, BEAT)]);
        fake.score.motion = Motion::FadesOnly;
        fake.play(0, 1.0);
        let places = |fake: &Fake| fake.lines().iter().map(|l| l.1).collect::<Vec<_>>();
        let first = places(&fake);
        assert!(near(first[0][0], 200.0), "{first:?}");
        fake.play(BEAT, 4.0);
        assert_eq!(places(&fake), first);
        let strong = fake.strength();
        assert!(REST < strong && strong < FIRM, "it still fades");
        fake.play(5 * BEAT, 4.9);
        assert_eq!(places(&fake), first);
        fake.play(99 * BEAT / 10, 0.2);
        let next = places(&fake);
        assert!(next.len() == 1 && near(next[0][0], 200.0), "{next:?}");
    }

    #[test]
    fn old_stretches_are_forgotten() {
        let short = LoopRange { length: BEAT, ..ON };
        let mut fake = Fake::new(short, &[note(60, 0, BEAT)]);
        fake.play(0, 60.0);
        assert!(fake.score.heard.stretches.len() < 20);
        // The left edge still has its lines.
        assert!(fake.lines()[0].1[0] < 100.0);
    }

    #[test]
    fn a_repeating_clip_draws_each_repeat_where_it_is_heard() {
        let times = ClipTimes {
            start: 2 * BEAT,
            length: 1_000 * BEAT,
            offset: BEAT,
            loop_start: 0,
            loop_length: 4 * BEAT,
        };
        let part = part(times, &[note(60, 0, BEAT), note(62, 3 * BEAT, 2 * BEAT)]);
        let drawn = |song: Range<i64>| {
            let mut drawn = Vec::new();
            part.notes_in(song, |note, from, to| {
                drawn.push((
                    note.pitch,
                    from as f64 / BEAT as f64,
                    to as f64 / BEAT as f64,
                ));
            });
            drawn
        };
        // The clip begins one beat into its content. A note ends with the repeat it is in.
        assert_eq!(
            drawn(0..10 * BEAT),
            [
                (62, 4.0, 5.0),
                (60, 5.0, 6.0),
                (62, 8.0, 9.0),
                (60, 9.0, 10.0)
            ]
        );
        // Far along, and one that is already sounding.
        assert_eq!(
            drawn(400 * BEAT + BEAT / 2..401 * BEAT + BEAT / 2),
            [(62, 400.0, 401.0), (60, 401.0, 402.0)]
        );
    }

    #[test]
    fn notes_that_a_clip_or_a_repeat_cuts_are_drawn_as_the_engine_plays_them() {
        let left = TICKS_PER_SIXTEENTH;
        let notes = [
            note(60, 0, 4 * BEAT),
            note(62, 0, BEAT + left - 1),
            note(64, 0, BEAT + left),
            note(65, 3 * BEAT, 2 * BEAT),
        ];
        for (offset, loop_start) in [(BEAT, 0), (0, BEAT), (BEAT, 2 * BEAT)] {
            let times = ClipTimes {
                start: 2 * BEAT,
                length: 20 * BEAT + left / 2,
                offset,
                loop_start,
                loop_length: 4 * BEAT - loop_start,
            };
            let ids = (1..).map(NoteId::new);
            let clip = Clip::new(times).with_notes(ids.zip(notes));
            let track = Track::new(Song::default().new_track_info(), DeviceId::new(1))
                .with_clip(ClipId::new(1), clip);
            let song = Song::with_track(TrackId::new(1), track).unwrap();
            let played = fq_compiler::track_notes(&song, TrackId::new(1));
            let mut played: Vec<_> = played
                .iter()
                .map(|n| (n.start, n.pitch, n.start + n.length))
                .collect();
            let mut drawn = Vec::new();
            Score::new(&song).parts[0].notes_in(0..100 * BEAT, |note, from, to| {
                drawn.push((from, note.pitch, to));
            });
            played.sort_unstable();
            drawn.sort_unstable();
            assert_eq!(drawn, played, "{offset} {loop_start}");
        }
    }

    #[test]
    fn a_short_note_where_playing_starts_is_heard() {
        let notes = [note(60, 0, LEAST_LEFT), note(60, 20 * BEAT, LEAST_LEFT)];
        let mut fake = Fake::new(OFF, &notes);
        let (tempo, late) = (fake.score.tempo, LEAST_LEFT / 4);
        // The playhead is first seen after the first block of sound.
        for (i, at) in [Some(0), Some(20 * BEAT), None, Some(0)].iter().enumerate() {
            fake.now += Duration::from_millis(50);
            let (seen, now) = (at.map(|at| at + late), fake.now);
            fake.score.follow(seen, late, 0, OFF, tempo, now);
            fake.now += Duration::from_millis(300);
            let (seen, now) = (seen.map(|at| at + tempo.ticks(0.3)), fake.now);
            fake.score
                .follow(seen, late + tempo.ticks(0.3), 0, OFF, tempo, now);
            let heard = fake.lines().iter().filter(|l| l.0 > REST).count();
            assert_eq!(heard, [1, 2, 2, 3][i], "{:?}", fake.lines());
        }
    }

    #[test]
    fn each_track_keeps_a_fade_of_its_own() {
        let song = |ids: &[u64]| {
            let info = || Song::default().new_track_info();
            let track = |id: u64| {
                let clip = Clip::new(ClipTimes::new(0, 4 * BEAT));
                Track::new(info(), DeviceId::new(id)).with_clip(ClipId::new(id), clip)
            };
            let mut song = Song::with_track(TrackId::new(ids[0]), track(ids[0])).unwrap();
            for id in &ids[1..] {
                let add = fq_model::Command::AddTrack(
                    TrackId::new(*id),
                    song.tracks().count(),
                    track(*id).into(),
                );
                song.apply(add).unwrap();
            }
            song
        };
        let mut score = Score::new(&song(&[1, 257, 3]));
        let slots = |score: &Score| score.tracks.iter().map(|t| t.slot).collect::<Vec<_>>();
        assert_eq!(slots(&score), [0, 1, 2]);
        // The others keep theirs, and a new track does not take over from one that has gone.
        score.show(&song(&[257, 3, 4]));
        assert_eq!(slots(&score), [1, 2, 3]);
        score.show(&song(&[3, 257, 5]));
        assert_eq!(slots(&score), [2, 1, 0]);
    }

    #[test]
    fn heights_fit_the_song_with_room_for_two_octaves() {
        let mut fake = Fake::new(OFF, &[]);
        fake.score.pitches = [36, 96];
        assert!((fake.score.height(96) - MARGIN).abs() < 1e-5);
        assert!((fake.score.height(36) - (1.0 - MARGIN)).abs() < 1e-5);
        fake.score.pitches = [60, 60];
        assert!((fake.score.height(60) - 0.5).abs() < 1e-5);
    }

    #[test]
    fn louder_notes_are_thicker_and_firm_lines_are_on_top() {
        let soft = Note {
            velocity: 1,
            ..note(72, 0, BEAT)
        };
        let mut fake = Fake::new(OFF, &[note(60, 0, BEAT), soft, note(64, 2 * BEAT, BEAT)]);
        fake.play(0, 0.5);
        let mut lines = Vec::new();
        fake.score.lines(AREA, &[1.0], |line| lines.push(*line));
        assert!(lines.is_sorted_by(|a, b| a.0 <= b.0));
        assert_eq!(lines[0].0, REST);
        let thick = |high: bool| {
            let side = lines.iter().filter(move |l| (l.3 < 40.0) == high);
            side.map(|l| l.4)
        };
        assert!(thick(true).any(|t| t == THICK[0]) && thick(false).any(|t| t == THICK[1]));
    }

    #[test]
    fn drums_are_left_out_and_other_notes_are_drawn_as_they_sound() {
        let song = || {
            let clip = Clip::new(ClipTimes::new(0, 4 * BEAT))
                .with_notes([(NoteId::new(1), note(60, 30, BEAT))])
                .with_timing(Some(fq_model::Timing {
                    grid: fq_time::grid::GridSize::default(),
                    strength: 100,
                }));
            Track::new(Song::default().new_track_info(), DeviceId::new(1))
                .with_clip(ClipId::new(1), clip)
        };
        let with = |track| Score::new(&Song::with_track(TrackId::new(1), track).unwrap());
        let score = with(song());
        assert_eq!(score.parts.len(), 1);
        assert_eq!(score.parts[0].notes[0].start, 0, "with its Timing");
        for kind in [drum_kit::ID, Track::RACK] {
            assert!(with(song().with_kind(kind)).parts.is_empty(), "{kind}");
        }
    }
}
