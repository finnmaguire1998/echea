//! Opening and closing the box of Song details, and what comes of it.

use std::path::Path;

use fq_model::Details;

use fq_ui::tree::Services;

use super::*;
use crate::{
    cover,
    details_box::{DetailsBox, Shown},
};

const NOWHERE_FOR_IT: &str = "The picture could not be kept with the song.";

impl<O: Output> Studio<O> {
    /// Returns whether it opened.
    pub(super) fn open_details(&mut self, text: &mut TextSystem) -> bool {
        if self.tree.is_dragging() || self.is_box_open() {
            return false;
        }
        self.box_back = if self.finish_renaming(true) {
            let [name, ..] = self.tracks.list.controls(self.chosen_place());
            Some(name)
        } else {
            self.tree.focused()
        };
        let mut details = self.song().details().clone();
        // Nothing has been filled in yet, so the usual texts are offered.
        if details.is_empty() {
            if self.files.is_named() {
                details.title = self.files.name();
            }
            let saved = self.settings.as_ref().map(|file| file.last().artist());
            details.artist = saved.unwrap_or_default().to_owned();
        }
        let shown = details.cover.as_ref().and_then(|cover| {
            let bytes = self.files.media()?.read(&cover.file).ok()?;
            let image = self.codec.shown(&bytes)?;
            Some(Shown {
                file: cover.file.clone(),
                image,
            })
        });
        let lost = details.cover.is_some() && shown.is_none();
        let box_id = self.ids.details;
        let mut services = Services {
            text,
            clipboard: &mut *self.clipboard,
        };
        self.tree
            .change::<DetailsBox>(box_id, &mut services, |widget, ctx| {
                widget.open(&details, shown, ctx);
                if lost {
                    widget.say("The cover picture is missing or damaged. Choose it again.");
                }
            });
        self.shell().set_details_open(true);
        self.tracks.to_focus = Some(box_id);
        self.move_keyboard(text);
        true
    }

    /// Does what the box asked for.
    pub(super) fn follow_details(&mut self, action: &Action, text: &mut TextSystem) {
        match action {
            Action::Pressed => self.files.ask_for_picture(),
            Action::Submitted => {
                let details = self.details_box().details();
                self.keep_details(details);
                self.close_details(text);
            }
            Action::Closed => self.close_details(text),
            _ => {}
        }
    }

    fn close_details(&mut self, text: &mut TextSystem) {
        self.shell().set_details_open(false);
        self.tracks.to_focus = self.box_back.take();
        self.move_keyboard(text);
    }

    /// One step to undo. The artist is also offered in the next new song.
    fn keep_details(&mut self, details: Details) {
        if !details.artist.is_empty()
            && let Some(settings) = &mut self.settings
            && settings.last().artist() != details.artist
        {
            let result = settings.change(|settings| settings.set_artist(&details.artist));
            if let Err(error) = result {
                self.note_message = Some(format!("The artist could not be remembered: {error}."));
            }
        }
        if *self.song().details() != details {
            self.keep_typed_names();
            self.apply(Command::SetDetails(Box::new(details)));
        }
    }

    /// Takes a picture that was chosen or dropped, while the box is open.
    pub(super) fn use_picture(&mut self, path: &Path) {
        if !self.shell().is_details_open() {
            return;
        }
        let shown = self.codec.import(path).and_then(|jpeg| {
            let media = self.files.media().ok_or(NOWHERE_FOR_IT)?;
            let file = media.add(&jpeg, cover::EXTENSION);
            let file = file.map_err(|_| NOWHERE_FOR_IT)?;
            let image = self.codec.shown(&jpeg).ok_or(cover::DAMAGED)?;
            Ok(Shown { file, image })
        });
        match shown {
            Ok(shown) => self.details_box().set_picture(shown),
            Err(why) => self.details_box().say(why),
        }
    }

    pub(super) fn details_box(&mut self) -> &mut DetailsBox {
        let widget = self.tree.get_mut(self.ids.details);
        widget.expect("this widget is the details box")
    }
}
