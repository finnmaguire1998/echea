//! Saves and recovers the effects on the whole song.

mod common;

use common::{Folder, create};
use fq_format::Project;
use fq_model::{Chain, Command, Effect, Song};

#[test]
fn edits_to_them_come_back_after_a_crash() {
    let folder = Folder::new();
    let path = folder.join("Song.echea");
    let mut song = Song::default();
    let mut project = create(&path, &song).unwrap();
    let id = song.new_device_id();
    let effect = Box::new(Effect::new("freequency.filter"));
    let edits = [
        Command::AddEffect(Chain::Main, id, 0, effect),
        Command::SwitchEffect(id, false),
        Command::SwitchMainEffects(false),
    ];
    // As in a crash, nothing is saved after this.
    project.record(&edits).unwrap();
    drop(project);
    let opened = Project::open(&path).unwrap();
    for edit in edits {
        song.apply(edit).unwrap();
    }
    assert_eq!(opened.problems, [""; 0]);
    assert_eq!(opened.unsaved, Some(song));
}
