use super::*;
use crate::testing::Folder;

fn saved(files: &[&str]) -> Saved {
    let recordings = files.iter().enumerate().map(|(id, file)| Kept {
        id: id as u64,
        file: (*file).into(),
        name: "C4.wav".into(),
        key: Some(61),
        soft: None,
        sure: true,
        tuning: -3.0,
        picked: 0,
        gain_db: 1.5,
        start: 10,
        end: 900,
    });
    Saved {
        name: "Neat upright".into(),
        group: "Keys".into(),
        next_id: 9,
        recordings: recordings.collect(),
    }
}

#[test]
fn what_is_saved_comes_back_and_is_the_open_one() {
    let folder = Folder::new("project");
    let app = folder.path();
    let project = Project::new(&app);
    assert_eq!(project.load().unwrap(), None);
    project.save(&saved(&["0.wav"])).unwrap();
    assert_eq!(Project::last(&app), project);
    assert_eq!(project.load().unwrap(), Some(saved(&["0.wav"])));
    assert_eq!(
        Project::all(&app, |_| false),
        [(project.id.clone(), "Neat upright".into())]
    );
}

#[test]
fn an_empty_one_leaves_no_folder() {
    let folder = Folder::new("project-empty");
    let app = folder.path();
    Project::new(&app).save(&saved(&[])).unwrap();
    assert!(Project::all(&app, |_| false).is_empty());
    assert!(!app.join(INSTRUMENTS).exists());
}

#[test]
fn names_cannot_lead_elsewhere() {
    let folder = Folder::new("project-names");
    let app = folder.path();
    let project = Project::new(&app);
    project
        .save(&saved(&["../../secret.wav", "1.wav"]))
        .unwrap();
    let files: Vec<_> = project.load().unwrap().unwrap().recordings;
    assert_eq!(files.len(), 1);
    assert!(Project::open(&app, "../x").is_none());
    assert!(Project::open(&app, "orchestra").is_none());
}

#[test]
fn a_damaged_list_is_an_error_and_not_an_empty_instrument() {
    let folder = Folder::new("project-damaged");
    let app = folder.path();
    let project = Project::new(&app);
    project.save(&saved(&["0.wav"])).unwrap();
    fs::write(project.folder().join(LIST), b"{").unwrap();
    assert!(project.load().is_err());
}

#[test]
fn copies_that_are_not_named_are_cleared() {
    let folder = Folder::new("project-unused");
    let project = Project::new(&folder.path());
    fs::create_dir_all(project.sounds()).unwrap();
    for name in ["0.wav", "1.wav", "2.wav.new"] {
        fs::write(project.sounds().join(name), b"x").unwrap();
    }
    project.clear_unused(&saved(&["1.wav"]));
    let left: Vec<_> = fs::read_dir(project.sounds())
        .unwrap()
        .map(|one| one.unwrap().file_name())
        .collect();
    assert_eq!(left, ["1.wav"]);
}
