//! The four cards below the picture.

use fq_master::{COMPRESSOR, EQUALISER, LIMITER, UTILITY};
use fq_ui::{dial::Dial, graph::Graph};

use super::*;

impl App {
    fn cards(&self) -> &Cards {
        self.screen.cards().unwrap()
    }

    fn song_now(&self) -> &Song {
        self.screen.doc.song(self.screen.chosen.unwrap()).unwrap()
    }

    fn value(&self, effect: usize, control: fq_engine::device::ParameterId) -> f32 {
        self.song_now().effects[effect].values[&control.0]
    }

    /// Does what a widget would ask for, as a turn of a dial does.
    fn act(&mut self, id: WidgetId, action: Action) {
        self.screen.act(id, action);
        self.screen.follow_release();
        self.draw();
    }

    fn graph(&self) -> &Graph {
        self.screen.tree.get::<Graph>(self.cards().graph).unwrap()
    }

    /// Where a place in the picture of the equaliser is in the window.
    fn on_picture(&self, at: [f32; 2]) -> [f32; 2] {
        let rect = self.screen.tree.rect(self.cards().graph);
        self.graph().on_screen(rect, at)
    }

    fn double_click(&mut self, point: [f32; 2]) {
        for clicks in [1, 2] {
            self.send(Event::PointerDown {
                point,
                clicks,
                modifiers: Modifiers::default(),
            });
            self.send(Event::PointerUp { point });
        }
    }

    fn drag(&mut self, from: [f32; 2], to: [f32; 2]) {
        self.send(Event::PointerDown {
            point: from,
            clicks: 1,
            modifiers: Modifiers::default(),
        });
        for i in 1..=4 {
            let at = i as f32 / 4.0;
            let point = [0, 1].map(|side| from[side] + (to[side] - from[side]) * at);
            self.send(Event::PointerMove { point });
        }
        self.send(Event::PointerUp { point: to });
    }

    fn points(&self) -> usize {
        let graph = self.graph();
        (0..8).filter(|point| graph.is_there(*point)).count()
    }

    fn words(&self) -> &cards::Words {
        &self.cards().words
    }
}

fn one(folder: &Folder) -> App {
    let mut app = App::new(None);
    app.add(&[folder.song("Paper lanterns.wav", 220.0, 0.3)]);
    app
}

#[test]
fn the_cards_show_whole_at_the_smallest_window_in_every_theme() {
    let folder = Folder::new("cards-whole");
    let mut app = one(&folder);
    for size in [SMALLEST, WINDOW] {
        app.size = size;
        for theme in Theme::ALL {
            app.screen.choose(Choice::Theme(theme));
            app.draw();
            let cards = app.cards();
            let dials = [
                cards.starts,
                cards.strength,
                cards.width,
                cards.this_song,
                cards.ceiling,
            ];
            let mut ids = cards.dots.to_vec();
            ids.extend([cards.graph, cards.bass]);
            ids.extend(dials);
            let rects: Vec<_> = ids.iter().map(|id| app.screen.tree.rect(*id)).collect();
            for (i, rect) in rects.iter().enumerate() {
                assert!(rect.w > 0.0 && rect.h > 0.0, "{i} {theme:?}");
                assert!(rect.x >= 236.0 && rect.x + rect.w <= size.w, "{i} {rect:?}");
                assert!(rect.y + rect.h <= size.h - 32.0, "{i} {rect:?}");
                for (j, other) in rects.iter().enumerate().skip(i + 1) {
                    let apart = rect.x + rect.w <= other.x
                        || other.x + other.w <= rect.x
                        || rect.y + rect.h <= other.y
                        || other.y + other.h <= rect.y;
                    assert!(apart, "{i} {j} {rect:?} {other:?}");
                }
            }
            let picture = app.screen.tree.rect(app.screen.ids.picture);
            assert!(picture.h >= 150.0, "{}", picture.h);
        }
    }
}

#[test]
fn a_dot_turns_its_card_off_and_on_and_is_one_step_to_undo() {
    let folder = Folder::new("cards-dots");
    let mut app = one(&folder);
    for (place, dot) in app.cards().dots.into_iter().enumerate() {
        app.click_middle(dot);
        assert!(!app.song_now().effects[place].on, "{place}");
        app.key(Key::Character('z'), COMMAND);
        assert!(app.song_now().effects[place].on, "{place}");
        // With the keyboard too.
        app.click_middle(dot);
        app.key(Key::Enter, Modifiers::default());
        assert!(app.song_now().effects[place].on, "{place}");
    }
}

#[test]
fn loudness_off_leaves_the_loudness_as_it_is() {
    let folder = Folder::new("cards-loudness-off");
    let mut app = one(&folder);
    app.click_middle(app.cards().dots[LIMITER]);
    app.settle();
    let finished = app.known().worked_out.as_ref().unwrap().finished;
    assert_eq!((finished.trim_db, finished.louder_db), (0.0, 0.0));
    assert_eq!(app.words().loudness, "The loudness is left as it is.");
}

#[test]
fn a_dial_is_heard_at_once_and_the_loudness_follows_when_it_is_left_alone() {
    let folder = Folder::new("cards-dial");
    let mut app = one(&folder);
    let before = app.loudness();
    let this_song = app.cards().this_song;
    app.act(this_song, Action::ValueChanged(-4.0));
    // The song already plays 4 dB quieter, before anything is worked out.
    let given = app.screen.given.as_ref().unwrap();
    let gain = f32::from_bits(given.2) + f32::from_bits(given.3);
    let finished = app.known().worked_out.as_ref().unwrap().finished;
    let was = finished.trim_db + finished.louder_db;
    assert!((gain - (was - 4.0)).abs() < 0.001, "{gain} {was}");
    assert!(app.screen.quiet.is_some());
    assert!(app.screen.running.is_none());
    app.settle();
    assert!((app.loudness() - (before - 4.0)).abs() < 0.3);
    assert!((app.value(LIMITER, fq_devices::limiter::CEILING) + 1.0).abs() < 0.001);
}

#[test]
fn a_newer_change_stops_the_work_on_an_older_one() {
    let folder = Folder::new("cards-newer");
    let mut app = one(&folder);
    app.settle();
    let width = app.cards().width;
    app.act(width, Action::ValueChanged(150.0));
    app.screen.quiet = None;
    app.screen.schedule();
    let first = app.screen.running.as_ref().unwrap().ticket;
    app.act(width, Action::ValueChanged(160.0));
    assert!(
        app.screen
            .running
            .as_ref()
            .is_none_or(|running| running.ticket != first)
    );
    app.settle();
    let worked_out = app.known().worked_out.as_ref().unwrap();
    assert!(worked_out.settings == Settings::of(app.song_now()));
}

#[test]
fn both_ends_of_each_dial_are_kept_and_worked_out() {
    use fq_devices::{compressor, limiter, utility};
    let folder = Folder::new("cards-ends");
    let mut app = one(&folder);
    let cards = app.cards();
    let dials = [
        (cards.starts, COMPRESSOR, Some(compressor::STARTS_AT)),
        (cards.strength, COMPRESSOR, Some(compressor::STRENGTH)),
        (cards.width, UTILITY, Some(utility::WIDTH)),
        (cards.ceiling, LIMITER, Some(limiter::CEILING)),
        (cards.this_song, LIMITER, None),
    ];
    for (id, effect, control) in dials {
        for key in [Key::End, Key::Home] {
            app.click_middle(id);
            app.key(key, Modifiers::default());
            let dial = app.screen.tree.get::<Dial>(id).unwrap();
            let now = dial.value() as f32;
            match control {
                Some(control) => assert_eq!(app.value(effect, control), now),
                None => {
                    assert_eq!(app.song_now().beside_db, now);
                    assert!(now == -6.0 || now == 3.0, "{now}");
                }
            }
            app.settle();
            assert!(app.known().worked_out.is_some());
        }
    }
}

#[test]
fn the_cards_say_what_the_effects_do() {
    use fq_devices::utility;
    let folder = Folder::new("cards-words");
    let mut app = App::new(None);
    app.add(&[folder.song("Quiet.wav", 220.0, 0.1)]);
    assert_eq!(app.words().width, "As wide as it came.");
    assert!(app.words().loudness.starts_with("Turned up by "));
    let starts = app.cards().starts;
    app.act(starts, Action::ValueChanged(-30.0));
    app.settle();
    assert!(app.words().compressor.starts_with("Evens out by up to "));
    let width = app.cards().width;
    for (percent, words) in [
        (110.0, "A little wider than it came."),
        (90.0, "Narrower than it came."),
        (140.0, "A little wider than it came."),
        (141.0, "Very wide. Check it on one speaker."),
    ] {
        app.act(width, Action::ValueChanged(percent));
        assert_eq!(app.words().width, words, "{percent}");
    }
    assert_eq!(app.value(UTILITY, utility::WIDTH), 141.0);
    // A compressor that starts above everything changes nothing.
    app.act(starts, Action::ValueChanged(0.0));
    app.settle();
    assert_eq!(app.words().compressor, "Changes nothing here.");
    app.click_middle(app.cards().dots[COMPRESSOR]);
    assert_eq!(app.words().compressor, "Changes nothing here.");
}

#[test]
fn a_song_held_back_hard_is_said_on_the_loudness_card() {
    let folder = Folder::new("cards-squashed");
    let mut app = App::new(None);
    // Quiet with a few loud clicks, which the limiter has to hold back hard.
    let mut sound = song(220.0, 0.03, 2.0);
    for i in (0..sound.left.len()).step_by(4_800) {
        (sound.left[i], sound.right[i]) = (0.9, 0.9);
    }
    app.add(&[folder.write("clicks.wav", &wav(&sound, 48_000))]);
    app.click_middle(app.cards().dots[COMPRESSOR]);
    app.settle();
    assert_eq!(
        app.words().loudness,
        "This may sound squashed. Try a gentler aim."
    );
}

#[test]
fn a_point_is_added_dragged_and_taken_away() {
    let folder = Folder::new("cards-points");
    let mut app = one(&folder);
    assert_eq!(app.points(), 4);
    let empty = app.on_picture([0.15, 0.85]);
    app.double_click(empty);
    assert_eq!(app.points(), 5);
    assert_eq!(
        app.song_now().effects[EQUALISER].values[&equaliser_on(4)],
        1.0
    );
    // Left and right is where, up and down is how much, and the card names both.
    let from = app.on_picture(app.graph().points()[4].at);
    let to = app.on_picture([0.5, 0.35]);
    app.drag(from, to);
    let frequency = app.value(EQUALISER, fq_devices::equaliser::frequency(4));
    let gain = app.value(EQUALISER, fq_devices::equaliser::gain(4));
    assert!((frequency - 632.0).abs() < 20.0, "{frequency}");
    assert!((gain + 6.0).abs() < 0.3, "{gain}");
    assert!(
        app.words().equaliser.contains("Hz, −"),
        "{}",
        app.words().equaliser
    );
    // One drag is one step.
    app.key(Key::Character('z'), COMMAND);
    let undone = app.value(EQUALISER, fq_devices::equaliser::gain(4));
    assert!(undone > 5.0, "{undone}");
    app.key(Key::Character('z'), COMMAND);
    assert_eq!(app.points(), 4);
    // Removed with a double click, and with the Delete key, which leaves the song.
    let at = app.on_picture(app.graph().points()[1].at);
    app.double_click(at);
    assert_eq!(app.points(), 3);
    let at = app.on_picture(app.graph().points()[2].at);
    app.click(at);
    app.key(Key::Backspace, Modifiers::default());
    assert_eq!(app.points(), 2);
    assert_eq!(app.names().len(), 1);
}

fn equaliser_on(point: usize) -> u32 {
    fq_devices::equaliser::on(point).0
}

#[test]
fn there_are_at_most_eight_points() {
    let folder = Folder::new("cards-eight");
    let mut app = one(&folder);
    for i in 0..6 {
        let at = app.on_picture([0.1 + 0.13 * i as f32, 0.9]);
        app.double_click(at);
    }
    assert_eq!(app.points(), 8);
}

#[test]
fn the_picture_has_the_tone_of_the_song_and_dashes_for_the_others() {
    let folder = Folder::new("cards-tone");
    let mut app = one(&folder);
    let tone = |app: &App| {
        let (tone, dashed) = app.graph().behind();
        (tone.len(), dashed.len())
    };
    assert_eq!(tone(&app), (64, 0));
    assert_eq!(app.words().equaliser, "");
    app.add(&[folder.song("Low tide.wav", 330.0, 0.2)]);
    assert_eq!(tone(&app), (64, 64));
    assert_eq!(app.words().equaliser, "Dashed: others");
}

#[test]
fn settings_are_copied_to_one_song_or_to_all() {
    let folder = Folder::new("cards-copy");
    let mut app = App::new(None);
    app.add(&three(&folder));
    let width = app.cards().width;
    app.act(width, Action::ValueChanged(130.0));
    let widths = |app: &App| -> Vec<f32> {
        let songs = &app.screen.doc.release().songs;
        songs
            .iter()
            .map(|s| s.effects[UTILITY].values[&2])
            .collect()
    };
    let menu = |app: &mut App| {
        app.send(Event::SecondaryDown {
            point: app.row(0),
            modifiers: Modifiers::default(),
        });
    };
    menu(&mut app);
    let context = app.screen.ids.context;
    app.act(context, Action::Chosen(2));
    app.key(Key::Escape, Modifiers::default());
    assert_eq!(widths(&app), [130.0, 100.0, 130.0]);
    menu(&mut app);
    app.act(context, Action::Chosen(0));
    app.key(Key::Escape, Modifiers::default());
    assert_eq!(widths(&app), [130.0, 130.0, 130.0]);
    assert!(app.status().starts_with("Copied the settings to 1 song."));
    app.key(Key::Character('z'), COMMAND);
    assert_eq!(widths(&app), [130.0, 100.0, 130.0]);
    // Enter on the list opens the same menu.
    app.click(app.row(0));
    app.key(Key::Enter, Modifiers::default());
    assert!(app.screen.tree.popup().is_some());
}

#[test]
fn thirty_songs_are_worked_out() {
    let folder = Folder::new("cards-thirty");
    let files: Vec<_> = (0..30)
        .map(|i| {
            folder.write(
                &format!("{i:02}.wav"),
                &wav(&song(200.0 + 10.0 * i as f32, 0.2, 0.5), 48_000),
            )
        })
        .collect();
    let mut app = App::new(None);
    app.add(&files);
    assert_eq!(app.screen.known.len(), 30);
    assert!(app.screen.known.values().all(|k| k.worked_out.is_some()));
    assert_eq!(app.words().equaliser, "Dashed: others");
}

#[test]
fn bass_in_the_middle_is_ticked_by_mouse_and_by_keyboard() {
    let folder = Folder::new("cards-bass");
    let mut app = one(&folder);
    let bass = app.screen.cards().unwrap().bass;
    let ticked = |app: &App| {
        let song = &app.screen.doc.release().songs[0];
        let id = fq_devices::utility::BASS_IN_MIDDLE.0;
        song.effects[UTILITY]
            .values
            .get(&id)
            .copied()
            .unwrap_or(0.0)
            > 0.0
    };
    assert!(!ticked(&app));

    app.click_middle(bass);
    assert!(ticked(&app));

    app.key(Key::Enter, Modifiers::default());
    assert!(!ticked(&app));
}
