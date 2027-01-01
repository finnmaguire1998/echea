//! WAV and AIFF files are both a list of parts, each with a name and a length.

/// Goes through the parts of a file. Ends early if the file does.
pub struct Parts<'a> {
    file: &'a [u8],
    at: usize,
    number: fn([u8; 4]) -> u32,
    /// How long the file says it is, without its first 8 bytes.
    whole: u32,
}

pub struct Part<'a> {
    pub name: [u8; 4],
    /// What the part contains, as far as the file goes.
    pub contents: &'a [u8],
    /// Everything from its contents to the end of the file.
    rest: &'a [u8],
    length: u32,
    /// Where its contents start in the file.
    start: usize,
    whole: u32,
}

impl<'a> Parts<'a> {
    /// `number` reads a length. `None` if the file is too short to have any parts.
    pub fn new(file: &'a [u8], number: fn([u8; 4]) -> u32) -> Option<Self> {
        let whole = number(*file.get(4..)?.first_chunk()?);
        // The names of the file and its kind, with the length between them.
        let at = 12;
        Some(Self {
            file,
            at,
            number,
            whole,
        })
    }
}

impl<'a> Iterator for Parts<'a> {
    type Item = Part<'a>;

    fn next(&mut self) -> Option<Part<'a>> {
        let (name, after) = self.file.get(self.at..)?.split_first_chunk()?;
        let (length, rest) = after.split_first_chunk()?;
        let length = (self.number)(*length);
        let contents = &rest[..rest.len().min(length as usize)];
        let start = self.at + 8;
        // A part of an odd length is followed by a spare byte.
        self.at = start + contents.len() + contents.len() % 2;
        Some(Part {
            name: *name,
            contents,
            rest,
            length,
            start,
            whole: self.whole,
        })
    }
}

impl<'a> Part<'a> {
    /// The contents of the part with the sound. `silent` is its length without any sound.
    ///
    /// Some recorders write the lengths before they start and never return to fill them in.
    /// Then the file says that it ends where the sound starts, and all the rest is sound.
    pub fn sound(&self, silent: u32) -> &'a [u8] {
        let says_it_ends_here =
            self.whole == u32::MAX || self.whole as usize <= self.start - 8 + silent as usize;
        if self.length <= silent && says_it_ends_here {
            self.rest
        } else {
            self.contents
        }
    }
}
