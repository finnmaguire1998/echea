//! Decides which voice plays which note, for any instrument.
//!
//! It makes no sound itself. It says what to do with a voice as a [`Change`], and
//! the instrument says how loud each voice is, and when it has gone silent. All
//! of it is real-time safe.

use fq_engine::device::NoteKey;

/// How many notes can sound at once, including those that are fading after release.
pub const NOTES: usize = 16;
/// Places for voices. The extra ones finish the short fade of a voice that was reused.
pub const PLACES: usize = 32;
/// The most keys to remember while they are down.
pub(crate) const KEYS: usize = 256;

/// What the instrument must do to one of its voices. `place` is below [`PLACES`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    /// Start a new note here, with fresh envelopes. If something is still fading
    /// here, drop it. `glide_from` is an earlier pitch.
    Start {
        place: usize,
        pitch: u8,
        velocity: u8,
        glide_from: Option<u8>,
    },
    /// Glide to another pitch, that of this key. The note carries on, without a new attack.
    Move {
        place: usize,
        key: NoteKey,
        pitch: u8,
    },
    /// The key came up.
    Release { place: usize },
    /// Fade out over 3 ms, because the voice is needed elsewhere or every note is cut.
    /// Always comes before the `Start` that needs it.
    Cut { place: usize },
}

/// A key that is down.
#[derive(Clone, Copy, Debug)]
struct Key {
    key: NoteKey,
    pitch: u8,
    /// Counts up with each note, so a higher number is a later note.
    order: u64,
}

#[derive(Clone, Copy, Debug)]
enum Place {
    Free,
    Held(Key),
    /// The key came up, and the sound is fading.
    Released(Key),
    /// Making way for another note.
    Cut,
}

#[derive(Debug)]
pub struct Voices {
    places: [Place; PLACES],
    /// The first `down` are the keys that are down, in the order they were pressed.
    keys: [Key; KEYS],
    down: usize,
    /// How many notes there have been.
    notes: u64,
    one_at_a_time: bool,
    /// Whether the held voice moves between keys. After one at a time is switched
    /// off, it still does until the next note.
    follows_keys: bool,
    always_glide: bool,
    last_pitch: Option<u8>,
}

impl Default for Voices {
    fn default() -> Self {
        Self::new()
    }
}

impl Voices {
    pub fn new() -> Self {
        Self {
            places: [Place::Free; PLACES],
            keys: [Key {
                key: NoteKey(0),
                pitch: 0,
                order: 0,
            }; KEYS],
            down: 0,
            notes: 0,
            one_at_a_time: false,
            follows_keys: false,
            always_glide: false,
            last_pitch: None,
        }
    }

    /// `loudness` is how loud each place is now. When 16 notes already sound, it
    /// decides which one makes way.
    ///
    /// After a [`Change::Cut`], `apply` returns whether that place is already
    /// silent, and so free. What it returns for other changes is ignored.
    pub fn note_on(
        &mut self,
        key: NoteKey,
        pitch: u8,
        velocity: u8,
        loudness: &[f32; PLACES],
        mut apply: impl FnMut(Change) -> bool,
    ) {
        self.notes += 1;
        let key = Key {
            key,
            pitch,
            order: self.notes,
        };
        self.press(key);
        self.follows_keys = self.one_at_a_time;
        let last_pitch = self.last_pitch.replace(pitch);
        let mut glide_from = None;
        if self.one_at_a_time {
            if let Some(place) = self.latest_held() {
                self.places[place] = Place::Held(key);
                apply(Change::Move {
                    place,
                    key: key.key,
                    pitch,
                });
                return;
            }
            for place in 0..PLACES {
                if matches!(self.places[place], Place::Released(_)) {
                    self.cut(place, &mut apply);
                }
            }
            glide_from = last_pitch.filter(|_| self.always_glide);
        } else if self.sounding() >= NOTES
            && let Some(place) = self.least_needed(loudness)
        {
            self.cut(place, &mut apply);
        }
        if let Some(place) = self.free_place(loudness) {
            self.places[place] = Place::Held(key);
            apply(Change::Start {
                place,
                pitch,
                velocity,
                glide_from,
            });
        }
    }

    pub fn note_off(&mut self, key: NoteKey, mut apply: impl FnMut(Change)) {
        self.lift(key);
        let held = |place: &Place| matches!(place, Place::Held(held) if held.key == key);
        let Some(place) = self.places.iter().position(held) else {
            return;
        };
        let latest = self.keys[..self.down].last().copied();
        if let Some(latest) = latest.filter(|_| self.follows_keys) {
            self.places[place] = Place::Held(latest);
            self.last_pitch = Some(latest.pitch);
            apply(Change::Move {
                place,
                key: latest.key,
                pitch: latest.pitch,
            });
        } else {
            self.release(place, &mut apply);
        }
    }

    /// Cuts every note that sounds. The end of their keys no longer matters. `apply` returns
    /// the same as in [`note_on`](Self::note_on).
    pub fn cut_all(&mut self, mut apply: impl FnMut(Change) -> bool) {
        self.down = 0;
        for place in 0..PLACES {
            if matches!(self.places[place], Place::Held(_) | Place::Released(_)) {
                self.cut(place, &mut apply);
            }
        }
    }

    /// Whether this key is down.
    pub fn is_down(&self, key: NoteKey) -> bool {
        self.keys[..self.down].iter().any(|down| down.key == key)
    }

    /// The voice that plays this key while it is down.
    pub fn place_of(&self, key: NoteKey) -> Option<usize> {
        let held = self.held().find(|(_, held)| held.key == key);
        held.map(|(place, _)| place)
    }

    /// Switching it on keeps the latest note, and releases the others.
    pub fn set_one_at_a_time(&mut self, on: bool, mut apply: impl FnMut(Change)) {
        self.one_at_a_time = on;
        if on {
            self.follows_keys = true;
            let latest = self.latest_held();
            for place in 0..PLACES {
                if Some(place) != latest {
                    self.release(place, &mut apply);
                }
            }
        }
    }

    /// Whether notes glide even if they do not overlap. Only matters with one at a time.
    pub fn set_always_glide(&mut self, on: bool) {
        self.always_glide = on;
    }

    /// The voice here has become silent after `Release` or `Cut`, so the place is free.
    pub fn finished(&mut self, place: usize) {
        if let Some(place) = self.places.get_mut(place)
            && !matches!(place, Place::Held(_))
        {
            *place = Place::Free;
        }
    }

    /// Forgets every note and the last pitch, but keeps both switches.
    pub fn reset(&mut self) {
        self.places = [Place::Free; PLACES];
        self.down = 0;
        self.last_pitch = None;
    }

    /// Remembers a key. If there is no room, it forgets the oldest.
    fn press(&mut self, key: Key) {
        if self.down == KEYS {
            self.keys.copy_within(1.., 0);
            self.down -= 1;
        }
        self.keys[self.down] = key;
        self.down += 1;
    }

    fn lift(&mut self, key: NoteKey) {
        let down = &self.keys[..self.down];
        if let Some(i) = down.iter().position(|down| down.key == key) {
            self.keys.copy_within(i + 1..self.down, i);
            self.down -= 1;
        }
    }

    fn cut(&mut self, place: usize, apply: &mut impl FnMut(Change) -> bool) {
        let silent = apply(Change::Cut { place });
        self.places[place] = if silent { Place::Free } else { Place::Cut };
    }

    /// Does nothing unless the voice is held.
    fn release(&mut self, place: usize, apply: &mut impl FnMut(Change)) {
        if let Place::Held(key) = self.places[place] {
            self.places[place] = Place::Released(key);
            apply(Change::Release { place });
        }
    }

    /// How many notes sound, apart from those being cut.
    fn sounding(&self) -> usize {
        let sounds = |place: &&Place| matches!(place, Place::Held(_) | Place::Released(_));
        self.places.iter().filter(sounds).count()
    }

    fn held(&self) -> impl Iterator<Item = (usize, Key)> {
        let places = self.places.iter().enumerate();
        places.filter_map(|(i, place)| match place {
            Place::Held(key) => Some((i, *key)),
            _ => None,
        })
    }

    fn latest_held(&self) -> Option<usize> {
        self.held().max_by_key(|(_, key)| key.order).map(|(i, _)| i)
    }

    /// The voice to cut when there are too many: the quietest released one. If there
    /// is none, the quietest held one, but not the lowest note.
    fn least_needed(&self, loudness: &[f32; PLACES]) -> Option<usize> {
        let quietest = |a: &(usize, Key), b: &(usize, Key)| {
            let by_loudness = loudness[a.0].total_cmp(&loudness[b.0]);
            by_loudness.then(a.1.order.cmp(&b.1.order))
        };
        let places = self.places.iter().enumerate();
        let released = places.filter_map(|(i, place)| match place {
            Place::Released(key) => Some((i, *key)),
            _ => None,
        });
        // Of two equally low notes, the later one counts as the lowest.
        let lowest = self
            .held()
            .min_by_key(|(_, key)| (key.pitch, u64::MAX - key.order));
        let lowest = lowest.map(|(i, _)| i);
        released
            .min_by(quietest)
            .or_else(|| {
                let others = self.held().filter(|(i, _)| Some(*i) != lowest);
                others.min_by(quietest)
            })
            .map(|(i, _)| i)
            .or(lowest)
    }

    /// If every place is in use, the quietest of those being cut.
    fn free_place(&self, loudness: &[f32; PLACES]) -> Option<usize> {
        let free = |place: &Place| matches!(place, Place::Free);
        self.places.iter().position(free).or_else(|| {
            let cut = (0..PLACES).filter(|i| matches!(self.places[*i], Place::Cut));
            cut.min_by(|a, b| loudness[*a].total_cmp(&loudness[*b]))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pretend instrument. It checks every change against what its places do.
    struct Rig {
        voices: Voices,
        /// The pitch in each place, and whether it is held.
        playing: [Option<(u8, bool)>; PLACES],
        cut: [bool; PLACES],
        loudness: [f32; PLACES],
        next: u32,
    }

    impl Rig {
        fn new() -> Self {
            Self {
                voices: Voices::new(),
                playing: [None; PLACES],
                cut: [false; PLACES],
                loudness: [0.0; PLACES],
                next: 0,
            }
        }

        /// Makes the changes, and returns them. A cut voice is free at once only if
        /// its loudness is 0.
        fn change(
            &mut self,
            act: impl FnOnce(&mut Voices, &[f32; PLACES], &mut dyn FnMut(Change) -> bool),
        ) -> Vec<Change> {
            let mut changes = Vec::new();
            let before = self.loudness;
            let Self {
                voices,
                playing,
                cut,
                loudness,
                ..
            } = self;
            act(voices, &before, &mut |change| {
                changes.push(change);
                match change {
                    Change::Start { place, pitch, .. } => {
                        assert!(playing[place].is_none(), "{place} is in use");
                        playing[place] = Some((pitch, true));
                        // Nothing has been rendered yet.
                        loudness[place] = 0.0;
                    }
                    Change::Move { place, pitch, .. } => {
                        assert!(playing[place].is_some_and(|(_, held)| held));
                        playing[place] = Some((pitch, true));
                    }
                    Change::Release { place } => {
                        let (_, held) = playing[place].as_mut().expect("it plays");
                        assert!(std::mem::take(held), "released twice");
                    }
                    Change::Cut { place } => {
                        assert!(playing[place].is_some() && !cut[place]);
                        cut[place] = loudness[place] > 0.0;
                        if !cut[place] {
                            playing[place] = None;
                        }
                        return !cut[place];
                    }
                }
                false
            });
            changes
        }

        fn on(&mut self, pitch: u8) -> (NoteKey, Vec<Change>) {
            let key = NoteKey(self.next);
            self.next += 1;
            let changes = self.change(|voices, loudness, apply| {
                voices.note_on(key, pitch, 100, loudness, apply);
            });
            (key, changes)
        }

        fn off(&mut self, key: NoteKey) -> Vec<Change> {
            self.change(|voices, _, apply| voices.note_off(key, |c| _ = apply(c)))
        }

        fn one(&mut self, on: bool) -> Vec<Change> {
            self.change(|voices, _, apply| voices.set_one_at_a_time(on, |c| _ = apply(c)))
        }

        /// Time passes, so that every voice that plays can be heard.
        fn sound(&mut self) {
            for (place, playing) in self.playing.iter().enumerate() {
                self.loudness[place] = if playing.is_some() { 0.5 } else { 0.0 };
            }
        }

        /// Everything that is released or cut goes silent.
        fn fade(&mut self) {
            for place in 0..PLACES {
                if self.cut[place] || self.playing[place].is_some_and(|(_, held)| !held) {
                    self.playing[place] = None;
                    self.cut[place] = false;
                    self.loudness[place] = 0.0;
                    self.voices.finished(place);
                }
            }
        }

        fn place_of(&self, pitch: u8) -> usize {
            let found = self.playing.iter().zip(self.cut);
            let mut found = found.map(|(p, cut)| p.filter(|_| !cut).map(|(pitch, _)| pitch));
            found.position(|p| p == Some(pitch)).expect("it plays")
        }

        /// The pitches that are held, from the lowest.
        fn held(&self) -> Vec<u8> {
            let playing = self.playing.iter().zip(self.cut);
            let held = playing.filter_map(|(p, cut)| p.filter(|(_, held)| *held && !cut));
            let mut held: Vec<_> = held.map(|(pitch, _)| pitch).collect();
            held.sort_unstable();
            held
        }
    }

    #[test]
    fn a_released_voice_is_used_before_a_held_one() {
        let mut rig = Rig::new();
        let keys: Vec<_> = (0..16).map(|i| rig.on(40 + i).0).collect();
        rig.sound();
        rig.off(keys[5]);
        rig.off(keys[9]);
        let (loud, quiet) = (rig.place_of(45), rig.place_of(49));
        rig.loudness[loud] = 0.9;
        rig.loudness[quiet] = 0.8;
        assert_eq!(rig.on(70).1[0], Change::Cut { place: quiet });
        assert_eq!(rig.on(71).1[0], Change::Cut { place: loud });
        assert_eq!(rig.held().len(), 16);
    }

    #[test]
    fn then_the_quietest_then_the_oldest_but_never_the_lowest() {
        let mut rig = Rig::new();
        for i in 0..16 {
            rig.on(40 + i);
        }
        rig.sound();
        let (lowest, quiet) = (rig.place_of(40), rig.place_of(50));
        rig.loudness[lowest] = 0.1;
        rig.loudness[quiet] = 0.2;
        assert_eq!(rig.on(70).1[0], Change::Cut { place: quiet });
        rig.sound();
        // The oldest is the lowest, so the next one goes.
        let next = rig.place_of(41);
        assert_eq!(rig.on(71).1[0], Change::Cut { place: next });
    }

    #[test]
    fn many_notes_on_one_sample_always_find_a_place() {
        let mut rig = Rig::new();
        // `Rig` checks that no place is given to two notes.
        let first: Vec<_> = (0..24).map(|i| rig.on(40 + i).0).collect();
        assert_eq!(rig.held().len(), NOTES);
        rig.sound();
        for key in first {
            rig.off(key);
        }
        for i in 0..24 {
            rig.on(40 + i);
        }
        assert_eq!(rig.held().len(), NOTES);
        assert_eq!(rig.held()[0], 40);
    }

    #[test]
    fn when_every_place_is_in_use_the_quietest_fade_ends() {
        let mut voices = Voices::new();
        let mut loudness = [0.5; PLACES];
        // Nothing ever goes silent.
        for i in 0..NOTES + PLACES {
            loudness[7] = 0.1;
            let mut start = None;
            voices.note_on(NoteKey(i as u32), 60, 100, &loudness, |change| {
                if let Change::Start { place, .. } = change {
                    start = Some(place);
                }
                false
            });
            let place = start.expect("every note starts");
            assert!(place < PLACES);
            if i == PLACES {
                assert_eq!(place, 7);
            }
        }
    }

    #[test]
    fn one_at_a_time_returns_to_the_latest_key_still_held() {
        let mut rig = Rig::new();
        rig.one(true);
        let (c, started) = rig.on(60);
        let place = rig.place_of(60);
        let start = |place, pitch, glide_from| Change::Start {
            place,
            pitch,
            velocity: 100,
            glide_from,
        };
        assert_eq!(started, [start(place, 60, None)]);
        let moved = |key, pitch| [Change::Move { place, key, pitch }];
        let (e, change) = rig.on(64);
        assert_eq!(change, moved(e, 64));
        let (g, change) = rig.on(67);
        assert_eq!(change, moved(g, 67));
        assert_eq!(rig.off(g), moved(e, 64));
        assert_eq!(rig.off(c), []);
        assert_eq!(rig.off(e), [Change::Release { place }]);

        // Without overlap, the old note is cut and the new one starts afresh.
        rig.sound();
        let (key, change) = rig.on(62);
        assert_eq!(change[0], Change::Cut { place });
        assert_eq!(change[1], start(rig.place_of(62), 62, None));
        rig.off(key);
        rig.voices.set_always_glide(true);
        let (_, change) = rig.on(65);
        assert_eq!(change[1], start(rig.place_of(65), 65, Some(62)));
    }

    #[test]
    fn switching_to_one_at_a_time_and_back_keeps_the_latest() {
        let mut rig = Rig::new();
        let (c, _) = rig.on(60);
        let (e, _) = rig.on(64);
        let (g, _) = rig.on(67);
        rig.sound();
        assert_eq!(rig.one(true).len(), 2);
        assert_eq!(rig.held(), [67]);
        rig.off(g);
        assert_eq!(rig.held(), [64], "E is still down");
        rig.one(false);
        rig.off(e);
        assert_eq!(rig.held(), [60], "no other note has started yet");
        let (a, _) = rig.on(69);
        assert_eq!(rig.held(), [60, 69]);
        rig.off(a);
        assert_eq!(rig.held(), [60], "and now each note is its own");
        rig.off(c);
        assert_eq!(rig.held(), []);
    }

    #[test]
    fn reset_forgets_notes_but_not_switches() {
        let mut rig = Rig::new();
        rig.one(true);
        rig.voices.set_always_glide(true);
        rig.on(60);
        rig.voices.reset();
        rig.playing = [None; PLACES];
        let glide = |change: &Change| match change {
            Change::Start { glide_from, .. } => *glide_from,
            _ => panic!("{change:?}"),
        };
        assert_eq!(glide(&rig.on(64).1[0]), None);
        assert!(matches!(rig.on(65).1[..], [Change::Move { .. }]));
    }

    #[test]
    fn random_notes_never_stick() {
        let mut random = 1_u32;
        let mut below = |limit: usize| {
            random ^= random << 13;
            random ^= random >> 17;
            random ^= random << 5;
            random as usize % limit
        };
        let mut rig = Rig::new();
        let mut down = Vec::new();
        let mut one = false;
        for _ in 0..100_000 {
            match below(40) {
                0 => {
                    one = !one;
                    rig.one(one);
                }
                1 => rig.voices.set_always_glide(below(2) == 0),
                2..=6 => rig.fade(),
                7..=11 => rig.sound(),
                12..=25 if down.len() < 40 => down.push(rig.on(below(128) as u8).0),
                _ if !down.is_empty() => {
                    let key = down.swap_remove(below(down.len()));
                    rig.off(key);
                }
                _ => {}
            }
            assert!(rig.held().len() <= NOTES);
            if below(500) == 0 {
                for key in down.drain(..) {
                    rig.off(key);
                }
                assert_eq!(rig.held(), []);
                rig.fade();
                assert!(rig.playing.iter().all(Option::is_none));
            }
        }
    }

    #[test]
    fn too_many_keys_forget_the_oldest() {
        let mut rig = Rig::new();
        rig.one(true);
        let keys: Vec<_> = (0..KEYS + 1).map(|i| rig.on((i % 100) as u8).0).collect();
        for key in keys[1..].iter().rev() {
            rig.off(*key);
        }
        assert_eq!(rig.held(), []);
        assert_eq!(rig.off(keys[0]), []);
    }
}
