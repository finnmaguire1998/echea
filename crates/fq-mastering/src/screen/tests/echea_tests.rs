//! Songs from Echea, with this test standing for Echea in the folder that the two share.

use fq_format::handover::{self, App as Other, Request};

use super::*;

const ID: &str = "0123456789abcdef0123456789abcdef";

struct Shared(Folder);

impl Shared {
    fn new(name: &str) -> Self {
        let folder = Folder::new(&format!("echea-{name}"));
        fs::create_dir_all(folder.path().join("Low tide.echea")).unwrap();
        Self(folder)
    }

    fn folder(&self) -> PathBuf {
        self.0.path().join("shared")
    }

    fn echea_song(&self) -> PathBuf {
        self.0.path().join("Low tide.echea")
    }

    fn send(&self, level: f32, seconds: f32) {
        let mix = song(220.0, level, seconds);
        let sides = [&mix.left[..], &mix.right];
        let place = self.echea_song();
        handover::send(&self.folder(), ID, &place, "Low tide", sides, &mut || true).unwrap();
    }

    /// As "Finish this song" does.
    fn finish_in_echea(&self) {
        let request = Request {
            id: ID.into(),
            song: self.echea_song(),
            seconds: 0.0,
        };
        handover::ask(&self.folder(), Other::Mastering, &request).unwrap();
    }

    fn app(&self) -> App {
        let data = self.0.path().join("data");
        let mut app = App::new(Some(&data));
        app.screen.set_handover(Some(self.folder()));
        app
    }
}

impl App {
    /// Looks at the shared folder, as a second later.
    fn look(&mut self) {
        self.screen.look_now();
        self.draw();
        self.settle();
    }

    fn line(&self) -> String {
        let id = self.screen.chosen.unwrap();
        self.screen.echea.line(id)
    }

    fn mix_loudness(&self) -> f32 {
        self.known().loudness.unwrap()
    }
}

#[test]
fn a_request_adds_the_song_and_chooses_it() {
    let shared = Shared::new("add");
    shared.send(0.2, 2.0);
    let mut app = shared.app();
    shared.finish_in_echea();

    app.look();

    assert_eq!(app.names(), ["Low tide"]);
    assert_eq!(app.chosen(), "Low tide");
    assert_eq!(app.line(), "From Echea");
    assert!(app.known().worked_out.is_some());
    // Asked again, it is not added twice.
    shared.finish_in_echea();
    app.look();
    assert_eq!(app.names(), ["Low tide"]);
}

#[test]
fn a_new_mix_takes_the_place_of_the_old_one_and_keeps_the_settings() {
    let shared = Shared::new("newer");
    shared.send(0.05, 2.0);
    let mut app = shared.app();
    shared.finish_in_echea();
    app.look();
    let before = app.mix_loudness();
    let mut set = app.screen.doc.release().songs[0].clone();
    set.beside_db = -3.0;
    app.screen.doc.edit(set, false);

    shared.send(0.4, 2.0);
    app.look();

    assert!(
        app.mix_loudness() > before + 12.0,
        "{before} {}",
        app.mix_loudness()
    );
    assert_eq!(app.screen.doc.release().songs[0].beside_db, -3.0);
    assert!(
        app.line().starts_with("From Echea · new mix, "),
        "{}",
        app.line()
    );
}

#[test]
fn a_playing_song_carries_on_with_the_new_mix() {
    let shared = Shared::new("playing");
    shared.send(0.2, 20.0);
    let mut app = shared.app();
    shared.finish_in_echea();
    app.look();
    app.key(Key::Space, Modifiers::default());
    play(&app.device, 48_000);
    app.draw();
    let before = app.screen.player.position();
    assert!(before > 0.5);

    shared.send(0.3, 20.0);
    app.look();
    play(&app.device, 4_800);
    app.draw();

    assert!(app.screen.player.playing());
    assert!(app.screen.player.position() > before);
}

#[test]
fn a_song_without_its_mix_says_so_until_one_comes() {
    let shared = Shared::new("missing");
    shared.send(0.2, 2.0);
    let mut app = shared.app();
    shared.finish_in_echea();
    app.look();
    handover::remove(&shared.folder(), ID);
    drop(app);
    let mut app = shared.app();
    app.settle();
    assert!(app.status().contains("can't be found"), "{}", app.status());

    shared.send(0.2, 2.0);
    app.look();

    assert!(app.known().problem.is_none());
    assert!(app.known().worked_out.is_some());
}

#[test]
fn open_in_echea_asks_for_the_song_where_it_was_heard() {
    let shared = Shared::new("open");
    shared.send(0.2, 2.0);
    let mut app = shared.app();
    shared.finish_in_echea();
    app.look();
    app.screen.player.seek(1.0);

    app.click_middle(app.screen.ids.open_in_echea);

    let request = handover::take(&shared.folder(), Other::Echea).unwrap();
    assert_eq!(
        (request.id.as_str(), request.song),
        (ID, shared.echea_song())
    );
    assert!((request.seconds - 1.0).abs() < 0.01, "{}", request.seconds);
    assert!(app.screen.take_wants_echea());
    // The song is gone in Echea, and the last mix is still there.
    fs::remove_dir(shared.echea_song()).unwrap();
    app.click_middle(app.screen.ids.open_in_echea);
    assert_eq!(app.status(), "The song can't be found.");
    assert!(!app.screen.take_wants_echea());
    assert!(app.known().worked_out.is_some());
}

#[test]
fn removing_the_song_deletes_its_mix_once_undo_cannot_bring_it_back() {
    let shared = Shared::new("remove");
    shared.send(0.2, 2.0);
    let mut app = shared.app();
    shared.finish_in_echea();
    app.look();

    app.key(Key::Delete, Modifiers::default());
    assert!(handover::sent(&shared.folder(), ID));

    app.screen.shutdown();
    assert!(!handover::sent(&shared.folder(), ID));
}

#[test]
fn a_mix_that_another_release_uses_stays() {
    let shared = Shared::new("two-releases");
    shared.send(0.2, 2.0);
    let mut app = shared.app();
    shared.finish_in_echea();
    app.look();
    app.screen.choose(Choice::NewRelease);
    shared.finish_in_echea();
    app.look();

    app.key(Key::Delete, Modifiers::default());
    app.screen.shutdown();

    assert!(handover::sent(&shared.folder(), ID));
}

fn written(out: &Path) -> Vec<u8> {
    let release = fs::read_dir(out).unwrap().next().unwrap().unwrap().path();
    fs::read(release.join("1 Low tide.wav")).unwrap()
}

impl App {
    fn export_into(&mut self, out: &Path) {
        fs::create_dir(out).unwrap();
        self.screen.choose(Choice::Export);
        self.screen.export_to(Some(out.to_owned()));
    }

    fn wait_for_export(&mut self) {
        for _ in 0..6_000 {
            self.draw();
            if self.screen.export.is_none() {
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("it never finished");
    }
}

#[test]
fn an_export_just_after_a_new_mix_is_as_loud_as_it_should_be() {
    // Noticed or not, by the time Export is pressed.
    for noticed in [false, true] {
        let shared = Shared::new(if noticed { "late-a" } else { "late-b" });
        shared.send(0.05, 2.0);
        let mut app = shared.app();
        shared.finish_in_echea();
        app.look();

        shared.send(0.4, 2.0);
        if noticed {
            app.screen.look_now();
            app.screen.update(Instant::now());
        }
        let out = shared.0.path().join("out");
        app.export_into(&out);
        app.wait_for_export();

        // 24-bit samples after a 44-byte header. The aim is a tone of about this height.
        let highest = written(&out)[44..]
            .chunks(3)
            .map(|b| (i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8).abs())
            .max()
            .unwrap();
        let highest = highest as f32 / 8_388_608.0;
        assert!((0.1..0.45).contains(&highest), "{highest}");
    }
}

#[test]
fn a_save_in_echea_during_an_export_does_not_take_the_song_away() {
    let shared = Shared::new("during");
    shared.send(0.2, 2.0);
    let mut app = shared.app();
    // A long song ahead of it, so that the mix has not been read when the saves arrive.
    let long = shared.0.path().join("long.wav");
    fs::write(&long, wav(&song(200.0, 0.2, 60.0), 48_000)).unwrap();
    app.add(&[long]);
    shared.finish_in_echea();
    app.look();
    app.key(Key::Space, Modifiers::default());

    let out = shared.0.path().join("out");
    app.export_into(&out);
    shared.send(0.3, 2.0);
    shared.send(0.4, 2.0);
    app.wait_for_export();

    let release = fs::read_dir(&out).unwrap().next().unwrap().unwrap().path();
    let songs = fs::read_dir(release).unwrap().count();
    assert_eq!(songs, 2, "{}", app.status());
    // Playing went on, and nothing that was held is left.
    assert!(app.screen.player.playing());
    let left = fs::read_dir(shared.folder().join(ID)).unwrap().count();
    assert_eq!(left, 2);
}

#[test]
fn a_damaged_mix_is_refused_in_words() {
    let shared = Shared::new("damaged");
    shared.send(0.2, 2.0);
    fs::write(shared.folder().join(ID).join("mix.json"), b"{ not").unwrap();
    let mut app = shared.app();
    shared.finish_in_echea();

    app.look();

    assert!(app.names().is_empty());
    assert_eq!(
        app.status(),
        "Couldn't open the song from Echea: its description is damaged."
    );
}
