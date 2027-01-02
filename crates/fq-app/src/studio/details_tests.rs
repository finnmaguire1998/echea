//! Song details as a person fills them in, with real files.

use std::{fs, path::PathBuf};

use fq_model::Details;
use fq_ui::tree::Key;

use crate::{
    actions::ActionId,
    cover::{self, fake},
    details_box::Part,
};

use super::{file_tests::Folder, tests::Test, *};

/// The app with one note, at the highest tempo so that exports are quick, and with the
/// stand-in that reads pictures.
fn start(folder: &Folder) -> Test {
    let mut t = folder.start();
    t.studio.codec = fake::CODEC;
    t.studio
        .apply(Command::SetTempo(Tempo::new(300.0).unwrap()));
    t.click(60, 0);
    t
}

impl Test {
    fn open_song_details(&mut self) {
        self.studio
            .run(ActionId::SongDetails, false, &mut self.text);
        self.studio.layout(self.size, &mut self.text);
        assert!(self.studio.shell().is_details_open());
    }

    fn details_open(&mut self) -> bool {
        self.studio.shell().is_details_open()
    }

    fn press_part(&mut self, part: Part) {
        let area = self.studio.details_box().area(part);
        let point = [area.x + area.w / 2.0, area.y + area.h / 2.0];
        self.drag(point, point);
    }

    fn type_here(&mut self, text: &str) {
        self.send(Event::Text(text.into()));
    }

    /// Replaces what a field holds.
    fn fill_field(&mut self, field: usize, text: &str) {
        self.press_part(Part::Field(field));
        self.command('a', false);
        self.type_here(text);
    }

    fn details(&self) -> &Details {
        self.studio.song().details()
    }

    fn export_file(&mut self, place: PathBuf) -> Vec<u8> {
        self.export();
        self.export_to(place.clone());
        self.finish();
        fs::read(place).unwrap()
    }

    fn choose_picture(&mut self, path: PathBuf) {
        self.press_part(Part::Choose);
        assert_eq!(self.studio.next_request(), Some(Request::ChoosePicture));
        self.reply(Reply::Paths(vec![path]));
        self.studio.layout(self.size, &mut self.text);
    }
}

/// Whether the bytes are somewhere in the file.
fn holds(file: &[u8], part: &[u8]) -> bool {
    file.windows(part.len()).any(|found| found == part)
}

#[test]
fn what_is_filled_in_is_kept_as_one_step_and_goes_into_the_export() {
    let folder = Folder::new();
    let mut t = start(&folder);
    let plain = t.export_file(folder.join("Plain.wav"));
    t.open_song_details();
    // A song that was never saved has no name to offer.
    assert_eq!(t.studio.details_box().details(), Details::default());
    t.type_here("Évening");
    t.fill_field(1, "Zoë");
    t.fill_field(2, "First");
    t.fill_field(3, "in 2027!");
    t.press_part(Part::Done);
    assert!(!t.details_open());
    let filled = Details {
        title: "Évening".into(),
        artist: "Zoë".into(),
        album: "First".into(),
        year: "2027".into(),
        cover: None,
    };
    assert_eq!(*t.details(), filled);

    let tagged = t.export_file(folder.join("Tagged.wav"));
    // The sound is the same, sample for sample.
    assert_eq!(tagged[8..plain.len()], plain[8..]);
    assert!(holds(&tagged[plain.len()..], "Évening\0".as_bytes()));
    assert!(holds(&tagged[plain.len()..], "Zoë\0".as_bytes()));
    // Nothing about this computer.
    let place = folder.join("");
    assert!(!holds(
        &tagged,
        place.to_string_lossy().trim_end_matches('/').as_bytes()
    ));

    t.command_z(false);
    assert!(t.details().is_empty());
    assert!(t.export_file(folder.join("Undone.wav")) == plain);
}

#[test]
fn the_song_s_name_and_the_last_artist_are_offered() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.save_as(folder.join("Tune.echea"));
    t.open_song_details();
    assert_eq!(t.studio.details_box().details().title, "Tune");
    t.fill_field(1, "Zoë");
    t.press_part(Part::Done);

    t.command('s', false);
    t.command('n', false);
    t.nothing_asked();
    assert!(t.details().is_empty());
    t.open_song_details();
    let offered = t.studio.details_box().details();
    assert_eq!(
        (offered.title.as_str(), offered.artist.as_str()),
        ("", "Zoë")
    );
    // Only offered: leaving the box changes nothing.
    t.key(Key::Escape);
    assert!(!t.details_open());
    assert!(t.details().is_empty());
}

#[test]
fn cancel_changes_nothing_and_the_box_keeps_the_keyboard() {
    let folder = Folder::new();
    let mut t = start(&folder);
    let notes = t.studio.song().clone();
    t.open_song_details();
    t.type_here("No");
    // Keys that act in the studio do nothing here.
    t.command('e', false);
    t.nothing_asked();
    t.command('n', false);
    t.nothing_asked();
    t.key(Key::Backspace);
    assert_eq!(t.studio.details_box().details().title, "N");
    t.press_part(Part::Cancel);
    assert!(!t.details_open());
    assert_eq!(*t.studio.song(), notes);

    // By keys alone: type, Tab, type, Return.
    t.open_song_details();
    t.type_here("One");
    t.key(Key::Tab);
    t.type_here("Two");
    t.key(Key::Enter);
    assert!(!t.details_open());
    assert_eq!(t.details().title, "One");
    assert_eq!(t.details().artist, "Two");
}

#[test]
fn a_picture_is_kept_with_the_song_cut_and_exported() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.save_as(folder.join("Tune.echea"));
    let picture = folder.join("wide.PNG.jpg");
    fs::write(&picture, fake::file(3, 2)).unwrap();
    t.open_song_details();
    t.choose_picture(picture.clone());
    assert_eq!(t.studio.details_box().cut(), 0.5);
    // Left as far as it goes, by keys.
    t.press_part(Part::Picture);
    for _ in 0..30 {
        t.key(Key::Left);
    }
    assert_eq!(t.studio.details_box().cut(), 0.0);
    // And right by the pointer: the picture follows it, so it is pulled to the left.
    let area = t.studio.details_box().area(Part::Picture);
    let middle = [area.x + area.w / 2.0, area.y + area.h / 2.0];
    t.drag(middle, [middle[0] - area.w, middle[1]]);
    assert_eq!(t.studio.details_box().cut(), 1.0);
    t.press_part(Part::Done);

    let cover = t.details().cover.clone().unwrap();
    let kept = folder.join("Tune.echea").join("media").join(&cover.file);
    assert!(kept.exists(), "{kept:?}");
    let file = t.export_file(folder.join("Tune.wav"));
    let square = fake::CODEC.square_jpeg(&fake::file(3, 2), 1.0).unwrap();
    assert!(holds(
        &file,
        &[b"image/jpeg\0\x03\0".as_slice(), &square].concat()
    ));

    // It shows again, and can be taken out.
    t.open_song_details();
    assert!(t.studio.details_box().picture().is_some());
    t.press_part(Part::Remove);
    t.press_part(Part::Done);
    assert_eq!(t.details().cover, None);

    // A picture that has gone is said, and nothing is written.
    t.command_z(false);
    t.command('s', false);
    t.command('n', false);
    fs::remove_file(&kept).unwrap();
    t.open(folder.join("Tune.echea"));
    assert!(t.details().cover.is_some());
    t.studio.layout(t.size, &mut t.text);
    t.export();
    t.choose_place(Some(folder.join("Lost.wav")));
    t.studio.update();
    t.studio.layout(t.size, &mut t.text);
    let detail = t.press("could not be exported", "OK");
    assert!(detail.contains("cover picture"), "{detail}");
    assert!(!folder.join("Lost.wav").exists());
}

#[test]
fn a_dropped_picture_is_taken_and_other_files_are_not() {
    let folder = Folder::new();
    let mut t = start(&folder);
    let tracks = t.studio.song().tracks().count();
    let good = folder.join("good.jpeg");
    fs::write(&good, fake::file(2, 2)).unwrap();
    let bad = folder.join("bad.png");
    fs::write(&bad, b"words").unwrap();
    t.open_song_details();
    t.studio.drop_files(vec![bad], None);
    assert_eq!(t.studio.details_box().status(), cover::NOT_A_PICTURE);
    assert!(t.studio.details_box().picture().is_none());
    t.studio
        .drop_files(vec![folder.join("beat.wav"), good], None);
    assert!(t.studio.details_box().picture().is_some());
    assert_eq!(t.studio.details_box().status(), "");
    assert_eq!(t.studio.song().tracks().count(), tracks);
}

#[test]
fn the_box_fits_the_smallest_window() {
    let folder = Folder::new();
    let mut t = start(&folder);
    t.size = Size::new(640.0, 420.0);
    t.studio.layout(t.size, &mut t.text);
    t.open_song_details();
    let parts = [
        Part::Field(0),
        Part::Field(1),
        Part::Field(2),
        Part::Field(3),
        Part::Picture,
        Part::Choose,
        Part::Remove,
        Part::Cancel,
        Part::Done,
    ];
    let areas = parts.map(|part| t.studio.details_box().area(part));
    for (i, area) in areas.iter().enumerate() {
        assert!(area.w > 40.0 && area.h > 20.0, "{:?} {area:?}", parts[i]);
        assert!(area.x >= 0.0 && area.x + area.w <= 640.0, "{area:?}");
        assert!(area.y >= 0.0 && area.y + area.h <= 420.0, "{area:?}");
        for other in &areas[i + 1..] {
            assert!(area.intersect(*other).is_empty(), "{area:?} {other:?}");
        }
    }
}
