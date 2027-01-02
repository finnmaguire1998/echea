//! Lines that move controls during the song: how people edit and see them.
//!
//! [`edits`] works out what an edit does to the points of a line, and [`lanes`] shows lines
//! below the tracks. The studio has the rest, in `studio/automation.rs`.

use self::{
    area::{Edit, View},
    edits::{Cycle, Shape},
};

pub mod area;
pub mod edits;
pub mod lanes;

/// Everything about lines that has a name and can have a shortcut.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Do {
    /// Show or hide the lines.
    Toggle,
    /// Show the line of the control that has the keyboard.
    ShowControl,
    /// Keep the chosen line in view, or stop that.
    Pin,
    /// Every line that waits goes on.
    Resume,
    /// Whether a line goes on as soon as its control is let go.
    LetGo,
    View(View),
    Shape(Shape),
    Cycle(Cycle),
    Edit(Edit),
}

impl Do {
    pub fn all() -> impl Iterator<Item = Self> {
        [
            Self::Toggle,
            Self::ShowControl,
            Self::Resume,
            Self::LetGo,
            Self::Pin,
        ]
        .into_iter()
        .chain(View::ALL.map(Self::View))
        .chain(Shape::ALL.map(Self::Shape))
        .chain(Cycle::ALL.map(Self::Cycle))
        .chain(Edit::ALL.map(Self::Edit))
    }

    /// Permanent. See [`ActionId::id`](crate::actions::ActionId::id).
    pub fn id(self) -> &'static str {
        match self {
            Self::Toggle => "automation.toggle",
            Self::ShowControl => "automation.show_control",
            Self::Pin => "automation.pin",
            Self::Resume => "automation.resume",
            Self::LetGo => "automation.resume_when_let_go",
            Self::View(View::Touched) => "automation.view_touched",
            Self::View(View::All) => "automation.view_all",
            Self::View(View::Moving) => "automation.view_moving",
            Self::Shape(Shape::Sine) => "automation.sine",
            Self::Shape(Shape::Triangle) => "automation.triangle",
            Self::Shape(Shape::Saw) => "automation.saw",
            Self::Shape(Shape::Square) => "automation.square",
            Self::Shape(Shape::Ramp) => "automation.ramp",
            Self::Cycle(Cycle::Beat) => "automation.each_beat",
            Self::Cycle(Cycle::HalfBar) => "automation.each_half_bar",
            Self::Cycle(Cycle::Bar) => "automation.each_bar",
            Self::Cycle(Cycle::Once) => "automation.once",
            Self::Edit(Edit::Copy) => "automation.copy",
            Self::Edit(Edit::Paste) => "automation.paste",
            Self::Edit(Edit::SelectAll) => "automation.select_all",
            Self::Edit(Edit::Hold) => "automation.hold",
            Self::Edit(Edit::Longer) => "automation.longer",
            Self::Edit(Edit::Shorter) => "automation.shorter",
            Self::Edit(Edit::Clear) => "automation.remove",
        }
    }

    pub fn other_names(self) -> &'static str {
        match self {
            Self::Toggle | Self::View(_) => "lanes envelope curve line sweep",
            Self::ShowControl => "lane envelope curve line sweep",
            Self::Pin => "automation lane keep",
            Self::Resume => "automation back re-enable override paused",
            Self::LetGo => "automation touch latch preference",
            Self::Shape(_) | Self::Cycle(_) => "automation fill draw wave",
            Self::Edit(_) => "automation envelope curve points",
        }
    }
}
