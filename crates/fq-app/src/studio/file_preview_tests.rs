//! Hears files in the Files tab, by mouse and by keyboard.

use std::{fs, thread};

use fq_ui::tree::Key;

use super::{
    browser_tests::{Sounds, WIDE},
    drop_tests::write,
    tests::Test,
    *,
};
use crate::{
    file_browser::Part,
    file_strip::{self, IN_TIME, ON_TRACK, Playing},
    instruments::INSTRUMENTS_TAB,
};

/// One way to stop a file.
type Stop = fn(&mut Test);

/// Two seconds, long enough to still be heard when a test looks.
fn long(level: f32) -> Vec<f32> {
    vec![level; 96_000]
}

/// The folder of the browser's tests, with files that play for long enough.
fn sounds() -> Sounds {
    let sounds = Sounds::new();
    write(&sounds.path("Samples/Kicks/Kick 2.wav"), &long(0.5));
    write(&sounds.path("Samples/Kicks/Kick 10.wav"), &long(0.25));
    fs::write(sounds.path("Samples/Kicks/Broken.wav"), "no sound").unwrap();
    sounds
}

fn opened(sounds: &Sounds) -> Test {
    let mut t = sounds.with_folder();
    t.click_name("Kicks");
    t
}

impl Test {
    /// Lets the studio follow until the file that was asked for has been read.
    fn settle_preview(&mut self) {
        let started = Instant::now();
        while self.studio.is_reading_preview() {
            assert!(started.elapsed().as_secs() < 60, "it never ends");
            thread::sleep(Duration::from_millis(1));
            self.studio.update();
        }
        self.studio.update();
        self.studio.layout(self.size, &mut self.text);
        self.wait_for_files();
    }

    fn hear_name(&mut self, name: &str) {
        self.click_name(name);
        self.settle_preview();
    }

    /// The loudest of what comes out next, after the last fade.
    fn loudness(&mut self) -> f32 {
        for _ in 0..4 {
            self.studio.update();
            self.device.record(4_096);
        }
        let (left, _) = self.device.record(512);
        left.iter()
            .fold(0.0_f32, |peak, sample| peak.max(sample.abs()))
    }

    fn click_part(&mut self, name: &str, part: Part) {
        let id = self.studio.instruments.files();
        let area = self.studio.tree.rect(id);
        let [x, y] = self
            .studio
            .listed()
            .point_of(self.place(name), part, area.w);
        self.click_point([area.x + x, area.y + y]);
        self.settle_preview();
    }

    /// Lets what Return and ＋ used go in, and its short note end.
    fn finish_dropping(&mut self) {
        let started = Instant::now();
        while self.studio.loader.is_busy() {
            assert!(started.elapsed().as_secs() < 60, "it never ends");
            thread::sleep(Duration::from_millis(1));
            self.studio.update();
        }
        for _ in 0..24 {
            self.studio.update();
            self.device.record(4_096);
        }
    }

    fn heard_about(&self) -> String {
        self.studio.instruments.heard_words(&self.studio.tree).about
    }
}

/// -6 dB, which it starts at.
const HALF: f32 = 0.501_187_2;

fn near(loudness: f32, level: f32) -> bool {
    (loudness - level * HALF).abs() < 1e-3
}

#[test]
fn a_click_plays_a_file_and_the_bottom_says_what_it_is() {
    let sounds = sounds();
    let mut t = opened(&sounds);
    let edits = t.studio.history.can_undo();
    assert_eq!(t.loudness(), 0.0);
    t.hear_name("Kick 2.wav");
    assert!(near(t.loudness(), 0.5));
    assert_eq!(t.heard_about(), "2.0 s · mono");
    assert_eq!(t.studio.history.can_undo(), edits, "the song is as it was");
}

#[test]
fn the_square_and_escape_stop_it_and_the_triangle_plays_it_again() {
    let sounds = sounds();
    let mut t = opened(&sounds);
    t.hear_name("Kick 2.wav");
    t.click_part("Kick 2.wav", Part::Hear);
    assert_eq!(t.loudness(), 0.0);
    t.click_part("Kick 2.wav", Part::Hear);
    assert!(near(t.loudness(), 0.5));
    t.press_key_and_wait(Key::Escape);
    assert_eq!(t.loudness(), 0.0);
    assert_eq!(t.heard_about(), "2.0 s · mono", "it is still chosen");
}

#[test]
fn the_arrows_play_each_file_that_they_reach_and_another_takes_its_place() {
    let sounds = sounds();
    let mut t = opened(&sounds);
    t.hear_name("Kick 2.wav");
    // The two files do not look the same.
    let first = t.strip_says().picture.expect("it has been read");
    assert!(first.iter().all(|pair| *pair == [0.0, 0.5]));
    t.press_key_and_wait(Key::Down);
    t.settle_preview();
    assert!(near(t.loudness(), 0.25));
    t.press_key_and_wait(Key::Up);
    t.settle_preview();
    assert!(near(t.loudness(), 0.5));
}

#[test]
fn using_or_dragging_searching_changing_tabs_and_hiding_the_panel_stop_it() {
    let sounds = sounds();
    let mut t = opened(&sounds);
    let stops: [(&str, Stop); 6] = [
        ("Return", |t| t.press_key_and_wait(Key::Enter)),
        ("＋", |t| t.click_part("Kick 2.wav", Part::Add)),
        ("a drag", |t| {
            let from = t.file_row_point(t.place("Kick 2.wav"), false);
            t.down(from);
            t.send(Event::PointerMove {
                point: [from[0] + 500.0, from[1]],
            });
        }),
        ("searching", |t| t.search_files("kick")),
        ("another tab", |t| t.click_tab(INSTRUMENTS_TAB)),
        ("hiding", |t| {
            t.studio.run(ActionId::Instruments, false, &mut t.text);
            t.studio.layout(t.size, &mut t.text);
        }),
    ];
    for (what, stop) in stops {
        t.finish_dropping();
        t.hear_name("Kick 2.wav");
        assert!(near(t.loudness(), 0.5), "before {what}");
        // Return and ＋ put the file on a new track, which then plays it once. The loader
        // waits until the file has been looked at, so that only its preview could be heard.
        let gate = t.studio.loader.gate.clone();
        let held = gate.lock().unwrap();
        stop(&mut t);
        assert_eq!(t.loudness(), 0.0, "{what}");
        assert!(!t.studio.sound.is_playing_file(), "{what}");
        drop(held);
        t.send(Event::PointerCancel);
        t.studio.show_your_files();
        t.studio.layout(t.size, &mut t.text);
        if what == "searching" {
            t.press_key_and_wait(Key::Escape);
        }
        t.wait_for_files();
    }
}

#[test]
fn another_song_stops_it_even_while_it_is_being_read() {
    let sounds = sounds();
    let mut t = opened(&sounds);
    t.hear_name("Kick 2.wav");
    t.studio.run(ActionId::New, false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.loudness(), 0.0);
    t.click_name("Kick 10.wav");
    t.studio.run(ActionId::New, false, &mut t.text);
    t.settle_preview();
    assert_eq!(t.loudness(), 0.0);
}

#[test]
fn space_still_plays_the_song_and_the_file_goes_on() {
    let sounds = sounds();
    let mut t = opened(&sounds);
    t.hear_name("Kick 2.wav");
    t.press_key_and_wait(Key::Space);
    assert!(t.studio.is_playing());
    assert!(near(t.loudness(), 0.5));
    t.press_key_and_wait(Key::Space);
    assert!(!t.studio.is_playing());
}

#[test]
fn a_file_that_is_chosen_without_a_click_or_a_key_does_not_play() {
    let sounds = sounds();
    let mut t = opened(&sounds);
    t.search_files("kick");
    assert_eq!(t.loudness(), 0.0);
    t.press_key_and_wait(Key::Down);
    t.settle_preview();
    assert!(t.loudness() > 0.0, "Down is a key");
}

#[test]
fn a_file_that_cannot_be_read_says_why_turns_faint_and_down_goes_on() {
    let sounds = sounds();
    let mut t = opened(&sounds);
    t.hear_name("Broken.wav");
    assert_eq!(
        t.heard_about(),
        fq_media::read(b"no sound").err().unwrap().to_string()
    );
    assert!(
        t.studio
            .listed()
            .shows()
            .failed
            .contains(&sounds.path("Samples/Kicks/Broken.wav"))
    );
    assert_eq!(t.loudness(), 0.0);
    t.press_key_and_wait(Key::Down);
    t.settle_preview();
    assert!(t.loudness() > 0.0);
    let gone = sounds.path("Samples/Kicks/Kick 10.wav");
    fs::remove_file(gone).unwrap();
    t.hear_name("Kick 10.wav");
    assert_eq!(t.heard_about(), "This file is not there any more.");
}

#[test]
fn the_slider_changes_how_loud_it_is_and_is_remembered() {
    let sounds = sounds();
    let mut t = opened(&sounds);
    t.hear_name("Kick 2.wav");
    let slider = t.studio.instruments.volume();
    t.click_on(slider);
    t.press_key_and_wait(Key::End);
    assert!((t.loudness() - 0.5).abs() < 1e-3, "0 dB");
    t.press_key_and_wait(Key::Home);
    assert_eq!(t.loudness(), 0.0, "silent");
    for _ in 0..50 {
        t.press_key_and_wait(Key::Right);
    }
    drop(t);
    let t = sounds.0.launch();
    assert_eq!(t.studio.sound.file_volume(), -10.0);
}

#[test]
fn the_longest_words_fit_at_both_sizes() {
    let sounds = sounds();
    let mut t = opened(&sounds);
    for size in [(960.0, 800.0), WIDE] {
        t.resize(size);
        t.hear_name("Broken.wav");
        let list = t.studio.tree.rect(t.studio.instruments.files());
        let slider = t.studio.tree.rect(t.studio.instruments.volume());
        let panel = t.studio.tree.rect(t.studio.instruments.panel());
        assert!(list.y + list.h <= slider.y, "{size:?}");
        assert!(slider.w >= 60.0 && slider.x + slider.w <= panel.x + panel.w);
        assert!(slider.y + slider.h <= panel.y + panel.h);
    }
}

#[test]
fn down_held_through_200_files_plays_the_last_and_leaves_the_song_as_it_was() {
    let sounds = sounds();
    let many = sounds.path("Many");
    fs::create_dir_all(&many).unwrap();
    for i in 0..200 {
        write(
            &many.join(format!("{i}.wav")),
            &long(if i == 199 { 0.25 } else { 0.5 }),
        );
    }
    let mut t = sounds.open();
    t.add_folder(&many);
    let song = t.studio.song().clone();
    t.click_row(1);
    for _ in 0..199 {
        t.key(Key::Down);
    }
    t.settle_preview();
    assert!(near(t.loudness(), 0.25));
    assert!(*t.studio.song() == song);
    assert!(!t.studio.history.can_undo());
    t.press_key_and_wait(Key::Escape);
    assert_eq!(t.loudness(), 0.0);
    fs::remove_dir_all(many).unwrap();
}

#[test]
fn a_file_is_heard_while_recording_and_is_not_recorded() {
    let sounds = sounds();
    let mut t = opened(&sounds);
    let notes = t.studio.song().clone();
    t.studio.run(ActionId::Record, false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    assert!(t.studio.live.is_recording());
    t.hear_name("Kick 2.wav");
    assert!(t.loudness() > 0.0);
    t.studio.run(ActionId::Record, false, &mut t.text);
    t.studio.update();
    let track = |song: &Song| {
        song.tracks()
            .next()
            .unwrap()
            .1
            .clips()
            .flat_map(|c| c.1.notes())
            .count()
    };
    assert_eq!(track(t.studio.song()), track(&notes));
}

/// `cargo test --release -p fq-app reading_five_minutes -- --ignored --nocapture`
#[test]
#[ignore = "a measurement"]
fn reading_five_minutes_takes() {
    let folder = super::file_tests::Folder::new();
    let time = |path: &std::path::Path| {
        let started = Instant::now();
        let mut preview = crate::file_preview::Preview::new(Default::default());
        preview.ask(path.to_owned());
        while preview.poll().is_none() {
            thread::sleep(Duration::from_millis(1));
        }
        assert!(matches!(
            preview.about(),
            Some(crate::file_preview::About::Ready(..))
        ));
        started.elapsed()
    };
    let second = write(&folder.join("second.wav"), &vec![0.1; 48_000]);
    let five = write(&folder.join("five.wav"), &vec![0.1; 48_000 * 300]);
    eprintln!("1 s WAV {:?}, 5 min WAV {:?}", time(&second), time(&five));
    if let Ok(mp3) = std::env::var("FQ_MP3") {
        eprintln!("MP3 {:?}", time(std::path::Path::new(&mp3)));
    }
}

impl Test {
    /// Opens the "⋯" menu and chooses the item at this place.
    fn choose_in_menu(&mut self, place: usize) {
        self.click_on(self.studio.instruments.strip.menu());
        for _ in 0..=place {
            self.key(Key::Down);
        }
        self.key(Key::Enter);
        self.studio.layout(self.size, &mut self.text);
        self.settle_preview();
    }

    fn set_tempo(&mut self, bpm: f64) {
        let tempo = Tempo::new(bpm).unwrap();
        let set = self.studio.history.apply(Command::SetTempo(tempo));
        assert!(set.is_ok());
        self.studio.refresh();
        self.studio.layout(self.size, &mut self.text);
    }

    fn tempo_words(&self) -> String {
        let heard = self.studio.instruments.heard_words(&self.studio.tree);
        heard.tempo
    }

    /// Lets this much be heard.
    fn play_on(&mut self, frames: usize) {
        for _ in 0..frames.div_ceil(4_096) {
            self.studio.update();
            self.device.record(4_096);
        }
        self.studio.update();
        self.studio.layout(self.size, &mut self.text);
    }
}

/// The folder with a loop of one bar at 120 beats a minute, which lasts two seconds.
fn with_loop() -> (Sounds, Test) {
    let sounds = sounds();
    write(&sounds.path("Samples/Kicks/Loop 120.wav"), &long(0.5));
    let mut t = opened(&sounds);
    // Only files are heard.
    t.studio.run(ActionId::MuteTrack, false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    (sounds, t)
}

#[test]
fn a_loop_waits_for_the_bar_and_repeats_until_the_song_stops() {
    let (_sounds, mut t) = with_loop();
    t.set_tempo(120.0);
    t.studio.run(ActionId::Play, false, &mut t.text);
    t.play_on(10_000);
    t.hear_name("Loop 120.wav");
    assert!(t.studio.listed().waits(), "it shows …");
    assert_eq!(
        t.studio.instruments.heard_words(&t.studio.tree).playing,
        Playing::Waits
    );
    assert_eq!(t.loudness(), 0.0);
    // A bar lasts 96,000 samples.
    t.play_on(96_000);
    assert!(!t.studio.listed().waits(), "it shows ■");
    assert!(near(t.loudness(), 0.5));
    t.play_on(96_000 * 3);
    assert!(near(t.loudness(), 0.5), "it repeats");
    t.studio.run(ActionId::Play, false, &mut t.text);
    assert_eq!(t.loudness(), 0.0);
    assert!(!t.studio.is_previewing());
}

#[test]
fn a_loop_repeats_while_the_song_is_stopped_and_another_file_ends() {
    let (_sounds, mut t) = with_loop();
    t.hear_name("Loop 120.wav");
    assert!(!t.studio.listed().waits());
    t.play_on(96_000 * 3);
    assert!(near(t.loudness(), 0.5));
    t.hear_name("Kick 2.wav");
    t.play_on(96_000 * 2);
    assert_eq!(t.loudness(), 0.0);
}

#[test]
fn a_file_that_waits_does_not_play_after_the_song_stops() {
    let (_sounds, mut t) = with_loop();
    t.set_tempo(120.0);
    t.studio.run(ActionId::Play, false, &mut t.text);
    t.play_on(10_000);
    t.hear_name("Kick 2.wav");
    t.studio.run(ActionId::Play, false, &mut t.text);
    assert!(!t.studio.is_previewing());
    t.play_on(96_000);
    assert_eq!(t.loudness(), 0.0);
    // Nor does one that is still being read.
    t.studio.run(ActionId::Play, false, &mut t.text);
    t.play_on(10_000);
    t.click_name("Kick 10.wav");
    t.studio.run(ActionId::Play, false, &mut t.text);
    t.settle_preview();
    t.play_on(96_000);
    assert_eq!(t.loudness(), 0.0);
}

#[test]
fn the_bottom_says_how_a_loop_changes() {
    let (_sounds, mut t) = with_loop();
    t.set_tempo(90.0);
    t.hear_name("Loop 120.wav");
    assert_eq!(t.heard_about(), "2.0 s · mono");
    assert_eq!(t.tempo_words(), "120 → 90 bpm, pitch −5.0");
    t.set_tempo(120.0);
    assert_eq!(t.tempo_words(), "120 → 120 bpm, same pitch");
    t.choose_in_menu(IN_TIME);
    assert_eq!(t.tempo_words(), "Loop, 120 bpm");
    t.hear_name("Kick 2.wav");
    assert_eq!(t.tempo_words(), "");
}

#[test]
fn with_in_time_off_a_loop_starts_at_once_and_plays_once() {
    let (_sounds, mut t) = with_loop();
    t.set_tempo(90.0);
    t.hear_name("Loop 120.wav");
    t.choose_in_menu(IN_TIME);
    t.studio.run(ActionId::Play, false, &mut t.text);
    t.play_on(10_000);
    t.hear_name("Loop 120.wav");
    assert!(!t.studio.listed().waits());
    assert!(near(t.loudness(), 0.5));
    t.play_on(96_000 * 2);
    assert_eq!(t.loudness(), 0.0);
}

#[test]
fn a_file_goes_through_the_chosen_track_and_a_muted_one_says_so() {
    let (_sounds, mut t) = with_loop();
    t.hear_name("Loop 120.wav");
    assert!(near(t.loudness(), 0.5));
    t.choose_in_menu(ON_TRACK);
    assert_eq!(t.loudness(), 0.0, "the track is muted");
    let heard = t.studio.instruments.heard_words(&t.studio.tree);
    assert_eq!(heard.muted.as_deref(), Some(t.name_of_chosen()));
    // An undo hears the track again.
    assert!(t.undo());
    t.studio.layout(t.size, &mut t.text);
    assert!(near(t.loudness(), 0.5));
    let heard = t.studio.instruments.heard_words(&t.studio.tree);
    assert_eq!(heard.muted, None);
}

#[test]
fn a_track_silenced_by_another_ones_solo_says_so_too() {
    let (_sounds, mut t) = with_loop();
    t.studio
        .run(ActionId::AddTrack(Track::SYNTH), false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    t.hear_name("Loop 120.wav");
    t.choose_in_menu(ON_TRACK);
    // The new track is the chosen one. Solo the first, so that the new one is silent.
    let chosen = t.studio.tracks.chosen;
    let name = t.name_of_chosen().to_owned();
    t.studio.toggle_solo(0);
    t.studio.update();
    assert_eq!(t.loudness(), 0.0, "another track is soloed");
    let heard = t.studio.instruments.heard_words(&t.studio.tree);
    assert_eq!(heard.muted.as_deref(), Some(name.as_str()));
    // A solo wins over mute, so a muted track that is soloed is heard.
    let mut info = t.studio.song().track(chosen).unwrap().info().clone();
    info.muted = true;
    t.studio.apply(Command::ChangeTrack(chosen, info));
    t.studio.toggle_solo(1);
    t.studio.update();
    let heard = t.studio.instruments.heard_words(&t.studio.tree);
    assert_eq!(heard.muted, None);
}

#[test]
fn a_file_stops_with_the_track_that_it_goes_through() {
    let (_sounds, mut t) = with_loop();
    t.studio
        .run(ActionId::AddTrack(Track::SYNTH), false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    t.hear_name("Loop 120.wav");
    t.choose_in_menu(ON_TRACK);
    assert!(near(t.loudness(), 0.5));
    t.studio.run(
        ActionId::Track(crate::track_list::Choice::Delete),
        false,
        &mut t.text,
    );
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(t.loudness(), 0.0);
    assert!(!t.studio.is_previewing());
}

#[test]
fn both_buttons_are_remembered() {
    let sounds = sounds();
    let mut t = opened(&sounds);
    assert!(
        t.studio.browser.in_time && !t.studio.browser.on_track,
        "at first"
    );
    t.hear_name("Kick 2.wav");
    t.choose_in_menu(IN_TIME);
    t.choose_in_menu(ON_TRACK);
    drop(t);
    let t = sounds.0.launch();
    assert!(!t.studio.browser.in_time && t.studio.browser.on_track);
}

#[test]
fn the_longest_words_fit_with_a_very_long_track_name() {
    let (_sounds, mut t) = with_loop();
    let id = t.studio.tracks.chosen;
    for name in ["W".repeat(fq_model::TrackInfo::MOST_NAME), "B".into()] {
        let mut info = t.studio.song().track(id).unwrap().info().clone();
        info.name = name.clone();
        t.studio.apply(Command::ChangeTrack(id, info));
        t.studio.refresh();
        for (size, width) in [
            ((960.0, 800.0), crate::instruments::LEAST_WIDTH),
            ((960.0, 800.0), crate::instruments::WIDTH),
            (WIDE, crate::instruments::WIDTH),
            (WIDE, crate::instruments::MOST_WIDTH),
        ] {
            t.studio.shell().set_instruments_width(width);
            t.resize(size);
            t.hear_name("Loop 120.wav");
            for muted_words in [true, false] {
                t.choose_in_menu(ON_TRACK);
                let (tree, panel) = (&t.studio.tree, &t.studio.instruments);
                let on = t.studio.browser.on_track;
                assert_eq!(on, muted_words);
                let what = format!("{size:?} {width} {on}");
                assert!(panel.strip.words_fit(tree), "{what}");
                let area = tree.rect(panel.strip.id());
                let [volume, menu] = [panel.volume(), panel.strip.menu()].map(|id| tree.rect(id));
                assert!(volume.x + volume.w <= menu.x, "{what}");
                assert!(menu.x + menu.w <= area.x + area.w, "{what}");
            }
        }
    }
}

/// The strip's height, wherever it shows.
fn strip_height(t: &Test) -> f32 {
    t.studio.tree.rect(t.studio.instruments.strip.id()).h
}

impl Test {
    fn strip_says(&self) -> file_strip::Heard {
        self.studio.instruments.heard_words(&self.studio.tree)
    }

    /// Clicks this far into the strip.
    fn click_strip(&mut self, x: f32, y: f32) {
        let area = self.studio.tree.rect(self.studio.instruments.strip.id());
        self.click_point([area.x + x, area.y + y]);
        self.settle_preview();
    }
}

#[test]
fn there_is_no_strip_until_a_file_is_chosen_and_then_it_is_always_as_high() {
    let sounds = sounds();
    let mut t = opened(&sounds);
    assert!(!t.is_visible(t.studio.instruments.strip.id()));
    for name in ["Kick 2.wav", "Broken.wav", "Kick 10.wav"] {
        t.hear_name(name);
        assert_eq!(strip_height(&t), 132.0, "{name}");
    }
    t.choose_in_menu(ON_TRACK);
    t.studio.run(ActionId::MuteTrack, false, &mut t.text);
    t.studio.layout(t.size, &mut t.text);
    assert_eq!(strip_height(&t), 132.0);
    assert!(t.strip_says().muted.is_some());
}

#[test]
fn the_strip_names_the_file_and_draws_its_sound() {
    let sounds = sounds();
    let mut t = opened(&sounds);
    t.hear_name("Kick 10.wav");
    let heard = t.strip_says();
    assert_eq!(heard.name, "Kick 10");
    assert_eq!(heard.about, "2.0 s · mono");
    assert!(heard.returns.starts_with("Return: "), "{}", heard.returns);
    assert_eq!(heard.playing, Playing::Yes);
    let picture = heard.picture.expect("it has been read");
    assert!(picture.iter().all(|pair| *pair == [0.0, 0.25]));
}

#[test]
fn the_square_and_the_picture_stop_it_and_play_it_again() {
    let sounds = sounds();
    let mut t = opened(&sounds);
    t.hear_name("Kick 2.wav");
    // ■, then ▸, then the picture.
    for (x, plays) in [(22.0, false), (22.0, true), (100.0, false), (100.0, true)] {
        t.click_strip(x, 46.0);
        assert_eq!(t.studio.is_previewing(), plays, "{x}");
        let now = if plays { Playing::Yes } else { Playing::No };
        assert_eq!(t.strip_says().playing, now);
    }
}

#[test]
fn a_file_that_cannot_be_read_has_nothing_to_play() {
    let sounds = sounds();
    let mut t = opened(&sounds);
    t.hear_name("Broken.wav");
    let heard = t.strip_says();
    assert!(heard.refused);
    assert!(heard.about.starts_with("Echea cannot read"));
    assert_eq!(heard.picture, None);
    t.click_strip(22.0, 46.0);
    assert!(!t.studio.is_previewing());
}

#[test]
fn the_menu_has_a_tick_for_each_thing_that_is_on() {
    let sounds = sounds();
    let mut t = opened(&sounds);
    t.hear_name("Kick 2.wav");
    let items = |t: &Test| {
        let menu = t.studio.instruments.strip.menu();
        let menu = t.studio.tree.get::<fq_ui::menu::MenuButton>(menu).unwrap();
        menu.items().to_vec()
    };
    let item = |label: &str, on| fq_ui::menu::MenuItem::new(label).ticked(on);
    let start = "Start in time with the song";
    let name = t
        .studio
        .song()
        .tracks()
        .next()
        .unwrap()
        .1
        .info()
        .name
        .clone();
    let through = format!("Through “{name}”");
    assert_eq!(items(&t), [item(start, true), item(&through, false)]);
    t.choose_in_menu(IN_TIME);
    t.choose_in_menu(ON_TRACK);
    assert_eq!(items(&t), [item(start, false), item(&through, true)]);
}

#[test]
fn down_never_shows_the_picture_of_another_file() {
    let sounds = sounds();
    let mut t = opened(&sounds);
    t.hear_name("Kick 2.wav");
    // The two files do not look the same.
    let first = t.strip_says().picture.expect("it has been read");
    assert!(first.iter().all(|pair| *pair == [0.0, 0.5]));
    t.press_key_and_wait(Key::Down);
    // Before it has been read, unless that was very quick.
    let heard = t.strip_says();
    assert_eq!(heard.name, "Kick 10");
    if let Some(picture) = heard.picture {
        assert!(picture.iter().all(|pair| *pair == [0.0, 0.25]));
    }
}

#[test]
fn pointing_at_the_volume_says_what_it_is() {
    let sounds = sounds();
    let mut t = opened(&sounds);
    t.hear_name("Kick 2.wav");
    let volume = t.middle(t.studio.instruments.volume());
    t.move_to(volume);
    t.rest();
    assert_eq!(t.help().as_deref(), Some("Preview volume: -6 dB"));
}

#[test]
fn the_strips_parts_that_can_be_pressed_show_it() {
    use fq_ui::tree::PointerShape::{self, Hand, Sideways, Usual};
    let sounds = sounds();
    let mut t = opened(&sounds);
    t.hear_name("Kick 2.wav");
    let area = t.studio.tree.rect(t.studio.instruments.strip.id());
    let shape = |t: &mut Test, point: [f32; 2]| -> PointerShape {
        t.move_to(point);
        t.studio.tree.pointer_shape()
    };
    // ▸, the picture, the name and the line about what Return does.
    for (x, y, expected) in [
        (22.0, 46.0, Hand),
        (100.0, 46.0, Hand),
        (30.0, 18.0, Usual),
        (30.0, 110.0, Usual),
    ] {
        let point = [area.x + x, area.y + y];
        assert_eq!(shape(&mut t, point), expected, "{x} {y}");
    }
    let volume = t.middle(t.studio.instruments.volume());
    assert_eq!(shape(&mut t, volume), Sideways);
    let menu = t.middle(t.studio.instruments.strip.menu());
    assert_eq!(shape(&mut t, menu), Hand);
    // A file that cannot be read has nothing to press there.
    t.hear_name("Broken.wav");
    let area = t.studio.tree.rect(t.studio.instruments.strip.id());
    assert_eq!(shape(&mut t, [area.x + 22.0, area.y + 46.0]), Usual);
}

#[test]
fn a_file_that_takes_long_to_read_says_so_and_has_no_picture() {
    let sounds = sounds();
    let mut t = opened(&sounds);
    t.hear_name("Kick 2.wav");
    assert!(t.strip_says().picture.is_some());
    t.studio.pretend_to_be_reading();
    t.studio.update();
    let heard = t.strip_says();
    assert_eq!(heard.about, "Reading…");
    assert_eq!(heard.picture, None);
    assert!(!heard.refused);
}

#[test]
fn a_very_long_file_name_fits_at_every_width_and_a_cut_line_says_all_when_pointed_at() {
    let sounds = sounds();
    let name = format!("{} 120", "Long loop ".repeat(12));
    write(
        &sounds.path(&format!("Samples/Kicks/{name}.wav")),
        &long(0.5),
    );
    let mut t = opened(&sounds);
    for width in [
        crate::instruments::LEAST_WIDTH,
        crate::instruments::WIDTH,
        crate::instruments::MOST_WIDTH,
    ] {
        t.studio.shell().set_instruments_width(width);
        t.resize(WIDE);
        t.hear_name(&format!("{name}.wav"));
        let (tree, panel) = (&t.studio.tree, &t.studio.instruments);
        assert!(panel.strip.words_fit(tree), "{width}");
        let returns = t.strip_says().returns;
        assert!(returns.contains("Long loop"), "{returns}");
        // Over the line about what Return does, which cannot hold so long a name.
        let area = t.studio.tree.rect(t.studio.instruments.strip.id());
        t.move_to([area.x + 30.0, area.y + 116.0]);
        t.rest();
        assert_eq!(t.help(), Some(returns), "{width}");
    }
}

#[test]
fn the_preview_volume_can_be_typed_from_its_menu() {
    let sounds = sounds();
    let mut t = opened(&sounds);
    t.hear_name("Kick 2.wav");
    let area = t.studio.tree.rect(t.studio.instruments.volume());
    t.send(Event::SecondaryDown {
        point: [area.x + area.w / 2.0, area.y + area.h / 2.0],
        modifiers: Modifiers::default(),
    });
    // "Type a value…" comes first.
    t.key(Key::Down);
    t.key(Key::Enter);
    t.send(Event::Text("-20".into()));
    t.key(Key::Enter);
    assert_eq!(t.studio.sound.file_volume(), -20.0);
}
