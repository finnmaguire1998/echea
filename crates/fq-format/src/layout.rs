//! How the text of a song is laid out.

use std::io::{Result, Write};

use serde::Serialize;
use serde_json::ser::{Formatter, PrettyFormatter, Serializer};

/// Like [`serde_json::to_string_pretty`], but a list within a list stays on one line. Those are
/// the points of a note, which would otherwise take four lines each.
pub fn to_string(data: &impl Serialize) -> serde_json::Result<String> {
    let mut text = Vec::new();
    data.serialize(&mut Serializer::with_formatter(
        &mut text,
        Layout::default(),
    ))?;
    Ok(String::from_utf8(text).expect("JSON is always UTF-8"))
}

#[derive(Default)]
struct Layout {
    pretty: PrettyFormatter<'static>,
    /// Whether an item of a list comes next.
    in_list: bool,
    /// Whether this is within a list that stays on one line. Those hold only numbers.
    is_short: bool,
}

impl Formatter for Layout {
    fn begin_array<W: ?Sized + Write>(&mut self, writer: &mut W) -> Result<()> {
        self.is_short = self.in_list;
        self.in_list = false;
        if self.is_short {
            return writer.write_all(b"[");
        }
        self.pretty.begin_array(writer)
    }

    fn end_array<W: ?Sized + Write>(&mut self, writer: &mut W) -> Result<()> {
        if self.is_short {
            self.is_short = false;
            return writer.write_all(b"]");
        }
        self.pretty.end_array(writer)
    }

    fn begin_array_value<W: ?Sized + Write>(&mut self, writer: &mut W, first: bool) -> Result<()> {
        if self.is_short {
            return writer.write_all(if first { b"" } else { b", " });
        }
        self.in_list = true;
        self.pretty.begin_array_value(writer, first)
    }

    fn end_array_value<W: ?Sized + Write>(&mut self, writer: &mut W) -> Result<()> {
        self.in_list = false;
        if self.is_short {
            return Ok(());
        }
        self.pretty.end_array_value(writer)
    }

    fn begin_object<W: ?Sized + Write>(&mut self, writer: &mut W) -> Result<()> {
        self.in_list = false;
        self.pretty.begin_object(writer)
    }

    fn end_object<W: ?Sized + Write>(&mut self, writer: &mut W) -> Result<()> {
        self.pretty.end_object(writer)
    }

    fn begin_object_key<W: ?Sized + Write>(&mut self, writer: &mut W, first: bool) -> Result<()> {
        self.pretty.begin_object_key(writer, first)
    }

    fn begin_object_value<W: ?Sized + Write>(&mut self, writer: &mut W) -> Result<()> {
        self.pretty.begin_object_value(writer)
    }

    fn end_object_value<W: ?Sized + Write>(&mut self, writer: &mut W) -> Result<()> {
        self.pretty.end_object_value(writer)
    }
}
