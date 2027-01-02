//! MP3, AAC, Ogg and FLAC files. The library `symphonia` unpacks them.
//!
//! A small file can hold hours of silence, so each file is gone through twice. The first time
//! only adds up how long its pieces are, and the second time unpacks them.

use std::io::Cursor;
use std::ops::{ControlFlow, Range};
use std::panic::{AssertUnwindSafe, catch_unwind};

use symphonia::core::codecs::CodecParameters;
use symphonia::core::codecs::audio::well_known::{
    CODEC_ID_AAC, CODEC_ID_ALAC, CODEC_ID_FLAC, CODEC_ID_MP3, CODEC_ID_OPUS, CODEC_ID_VORBIS,
};
use symphonia::core::codecs::audio::{AudioCodecParameters, AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error;
use symphonia::core::formats::{FormatReader, SeekMode, SeekTo, Track};
use symphonia::core::io::{MediaSource, MediaSourceStream, ReadBytes, ReadOnlySource};
use symphonia::core::packet::Packet;
use symphonia::core::units::{Duration, TimeBase};
use symphonia::default::formats::{FlacReader, IsoMp4Reader, MpaReader, OggReader};

use crate::{LongAudio, Most, Refused, long::Samples, samples::SAMPLE_RATES};

/// Every piece of AAC that this reads has this many frames.
const AAC_FRAMES: u64 = 1_024;
/// No piece has fewer frames, other than the last.
const FEWEST_FRAMES: usize = 16;
/// The most pieces of anything else, such as pictures, between those of the sound.
const MOST_OTHERS: usize = 20_000;
/// The most lines in an MP4's lists of how long its pieces are, for all its tracks together.
/// The library goes through them again for every piece, and 5 minutes of sound have fewer
/// pieces than this.
const MOST_LENGTHS: usize = 20_000;
/// The largest list, in bytes, of what is in one part of an MP4 that was written in parts. The
/// library goes through that again for every piece too.
const MOST_IN_A_LIST: usize = 200_000;
/// The most parts of such an MP4, times its tracks. The library keeps something about every
/// track for every part, and can go through all of them again for each new one. 5 minutes of
/// sound have fewer pieces than this, so each could even be a part of its own.
const MOST_PARTS: usize = 20_000;
/// The largest size, in numbers, of all the tables for unpacking an Ogg file, for all the sounds
/// joined in it together. They can take a thousand times more memory than they do in the file.
/// Real sounds have fewer than 200,000 each, and this many take 64 MB.
const MOST_IN_TABLES: usize = 16_000_000;
/// The most streams in an Ogg file, for all the sounds joined in it together. The library looks
/// through up to 64 kB at the end of the file for each, so this many take 65 MB of that.
const MOST_STREAMS: usize = 1_000;
/// The most bytes of an Ogg file that its pages claim again after an earlier page has. In a sound
/// file, each page starts where the last one ends. The library reads a page to its end before it
/// finds that it is false, and then goes back to look for the next. This is about four of the
/// largest pages, which leaves room for real damage.
const MOST_OVERLAP: usize = 250_000;
/// After this many errors between the pieces, the rest of the file is given up.
const MOST_ERRORS: usize = 1_000;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Mp3,
    /// AAC in an `.m4a` file.
    Mp4,
    Ogg,
    Flac,
}

/// Each side can have `most` frames.
pub(crate) fn read(file: &[u8], most: Most) -> Result<LongAudio, Refused> {
    let (kind, file) = kind(file).ok_or(Refused::Unknown)?;
    // `unpack` changes nothing outside itself, so a panic leaves nothing half done.
    catch_unwind(AssertUnwindSafe(|| unpack(kind, file, most))).unwrap_or(Err(Refused::Damaged))
}

/// What kind of file this is, and the part of it to read.
fn kind(file: &[u8]) -> Option<(Kind, &[u8])> {
    if file.get(4..8) == Some(b"ftyp") {
        return Some((Kind::Mp4, file));
    }
    match file.first_chunk()? {
        b"OggS" => Some((Kind::Ogg, file)),
        b"fLaC" => Some((Kind::Flac, file)),
        // A name and pictures, which may come before the sound. Each byte of their length
        // holds 7 bits.
        [b'I', b'D', b'3', _] => {
            // Some repeat the first 10 bytes at the end.
            let ends = if file.get(5)? & 0x10 == 0 { 10 } else { 20 };
            let length = file.get(6..10)?.iter();
            let length = length.fold(0, |sum, byte| (sum << 7) | usize::from(byte & 0x7F));
            let rest = file.get(ends + length..)?;
            let flac = rest.starts_with(b"fLaC");
            Some((if flac { Kind::Flac } else { Kind::Mp3 }, rest))
        }
        // An MP3 starts with eleven bits that are 1, then its version and the number of its
        // kind, "layer 3".
        [0xFF, second, ..] if second & 0xE6 == 0xE2 => Some((Kind::Mp3, file)),
        // Some have nothing but zeros first.
        [0, ..] => {
            let start = file.iter().position(|byte| *byte != 0)?;
            kind(&file[start..]).filter(|(kind, _)| *kind == Kind::Mp3)
        }
        _ => None,
    }
}

fn unpack(kind: Kind, file: &[u8], most: Most) -> Result<LongAudio, Refused> {
    if kind == Kind::Ogg && !ogg_starts_fit(file) {
        return Err(Refused::Damaged);
    }
    let first = Pieces::new(kind, file, most)?.count()?;
    let mut pieces = Pieces::new(kind, file, most)?;
    pieces.keep = first.keep;
    let (sample_rate, channels) = (pieces.rate, pieces.channels);
    let most = pieces.most;
    let mut sound: Vec<Vec<f32>> = Vec::new();
    sound.resize_with(channels, || Vec::with_capacity(first.frames));

    let mut sides: Vec<Vec<f32>> = Vec::new();
    let mut lost = 0;
    let mut too_long = false;
    let read_all = pieces.each(|decoder, piece| {
        let Some(keep) = decode(decoder, kind, &piece, sample_rate, channels, &mut sides) else {
            lost += piece.dur.get();
            return ControlFlow::Continue(());
        };
        // `count` has checked this, unless a piece is longer than it says.
        if sound[0].len() + keep.len() > most {
            too_long = true;
            return ControlFlow::Break(());
        }
        for (all, side) in sound.iter_mut().zip(&sides) {
            let finite = |sample: &f32| if sample.is_finite() { *sample } else { 0.0 };
            all.extend(side[keep.clone()].iter().map(finite));
        }
        ControlFlow::Continue(())
    });
    read_all?;
    if too_long {
        return Err(refuse_length(most as u64 + 1, sample_rate, most));
    }

    let read = sound[0].len() as u64;
    let whole = first.claimed.unwrap_or(0).max(read + lost);
    if whole == 0 {
        return Err(Refused::Empty);
    }
    // Damaged pieces are left out, but at least nine tenths must be there.
    if read == 0 || u128::from(read) * 10 < u128::from(whole) * 9 {
        return Err(Refused::Damaged);
    }
    let mut sound = sound.into_iter().map(Samples::from);
    Ok(LongAudio {
        sample_rate,
        left: sound.next().ok_or(Refused::Empty)?,
        right: sound.next(),
    })
}

/// Unpacks one piece into `sides`. Gives the part of it to keep, or `None` if it is damaged.
fn decode(
    decoder: &mut dyn AudioDecoder,
    kind: Kind,
    piece: &Packet,
    rate: u32,
    channels: usize,
    sides: &mut Vec<Vec<f32>>,
) -> Option<Range<usize>> {
    let sound = decoder.decode(piece).ok()?;
    if sound.spec().rate() != rate || sound.num_planes() != channels {
        return None;
    }
    sound.copy_to_vecs_planar(sides);
    let frames = sound.frames();
    if matches!(kind, Kind::Ogg | Kind::Flac) {
        // The library has left out the silence at the edges.
        return Some(0..frames);
    }
    let end = frames.saturating_sub(piece.trim_end.get() as usize);
    Some(end.min(piece.trim_start.get() as usize)..end)
}

fn refuse_length(frames: u64, rate: u32, most: usize) -> Refused {
    Refused::TooLong {
        // Rounded so that `seconds` is always more than `most`.
        seconds: u32::try_from(frames.div_ceil(rate.into())).unwrap_or(u32::MAX),
        most: (most / rate as usize) as u32,
    }
}

/// The compressed pieces of the sound in a file, one after another.
struct Pieces<'a> {
    kind: Kind,
    reader: Box<dyn FormatReader + 'a>,
    decoder: Box<dyn AudioDecoder>,
    track: u32,
    rate: u32,
    channels: usize,
    /// The most frames that it can have.
    most: usize,
    /// How many frames the file says it has, without the silence at the edges.
    claimed: Option<u64>,
    /// Which frames of an MP3 or AAC file are between the silence at its edges. The library
    /// does this for the others.
    keep: Range<u64>,
    /// The most bytes to go through, in pieces of any track. The library copies each piece, and
    /// an MP4 can use the same bytes for many. This allows for a little damage.
    most_bytes: usize,
    /// How large the tables of an Ogg file are so far, as `MOST_IN_TABLES` counts them.
    in_tables: usize,
}

/// What going through a file without unpacking it finds.
struct Count {
    frames: usize,
    claimed: Option<u64>,
    keep: Range<u64>,
}

impl<'a> Pieces<'a> {
    fn new(kind: Kind, file: &'a [u8], most: Most) -> Result<Self, Refused> {
        let reader = open(kind, file).map_err(|_| Refused::Damaged)?;
        let (at, track, sound) = find_sound(kind, &*reader)?;
        let in_tables = check_tables(kind, sound, 0)?;
        let (decoder, rate, channels) = make_decoder(kind, sound)?;
        let most = most.at(rate);
        let mut claimed = claimed(track);
        let keep = match kind {
            Kind::Mp3 => {
                let start = track.delay.unwrap_or(0).into();
                start..claimed.map_or(u64::MAX, |frames| frames.saturating_add(start))
            }
            Kind::Mp4 => {
                let length = track.duration.map_or(0, Duration::get);
                let keep = mp4_edges(file, at, length, rate)?;
                claimed = (keep.end < u64::MAX).then_some(keep.end - keep.start);
                keep
            }
            Kind::Ogg | Kind::Flac => 0..u64::MAX,
        };
        Ok(Self {
            kind,
            track: track.id,
            rate,
            channels,
            claimed,
            keep,
            most_bytes: file.len().saturating_mul(2),
            in_tables,
            most,
            decoder,
            reader,
        })
    }

    /// Adds up how long the pieces are, without unpacking any.
    fn count(mut self) -> Result<Count, Refused> {
        let most = self.most as u64;
        let mut keep = self.keep.clone();
        if self.kind == Kind::Mp3 {
            // To see if there is more than it says.
            self.keep.end = u64::MAX;
        }
        // Goes on past the limit only to find out how long the sound is. That takes too long
        // for an MP4, but it says so itself.
        let stop = self.kind == Kind::Mp4;
        let (mut frames, mut unpacked) = (0_u64, 0_u64);
        self.each(|_, piece| {
            frames = frames.saturating_add(piece.dur.get());
            unpacked = unpacked.saturating_add(piece.block_dur().get());
            if (stop && frames > most) || (frames <= most && unpacked > 2 * most) {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        })?;
        let mut claimed = self.claimed;
        if let (Kind::Mp3, Some(says)) = (self.kind, claimed) {
            // More than any silence at the end. Someone has joined several files, and only the
            // first says how long it is.
            if frames > says.saturating_add(says / 10 + 8_192) {
                claimed = None;
                keep.end = u64::MAX;
            } else {
                frames = frames.min(says);
            }
        }
        if frames > most {
            let frames = frames.max(claimed.unwrap_or(0));
            return Err(refuse_length(frames, self.rate, self.most));
        }
        // It calls nearly all of its sound silence at the edges. Unpacking that would take long.
        if unpacked > 2 * most {
            return Err(Refused::Damaged);
        }
        Ok(Count {
            frames: frames as usize,
            claimed,
            keep,
        })
    }

    fn each(
        &mut self,
        mut use_it: impl FnMut(&mut dyn AudioDecoder, Packet) -> ControlFlow<()>,
    ) -> Result<(), Refused> {
        let (mut pieces, mut others, mut errors, mut bytes) = (0, 0, 0, 0);
        let most_pieces = self.most / FEWEST_FRAMES;
        // Where the next piece starts, in frames.
        let mut next = self.jump()?.unwrap_or(0);
        let mut first_heading = None;
        while pieces < most_pieces && others < MOST_OTHERS && errors < MOST_ERRORS {
            let mut piece = match self.reader.next_packet() {
                Ok(Some(piece)) => piece,
                Ok(None) | Err(Error::IoError(_)) => break,
                // An Ogg file can hold several sounds, one after another.
                Err(Error::ResetRequired) => {
                    self.next_sound()?;
                    others += 1;
                    continue;
                }
                // The library would carry on in the middle of a part, where `parts` has not
                // looked.
                Err(_) if self.kind == Kind::Mp4 => break,
                Err(_) => {
                    errors += 1;
                    continue;
                }
            };
            bytes += piece.data.len();
            if bytes > self.most_bytes {
                return Err(Refused::Damaged);
            }
            if piece.track_id != self.track {
                others += 1;
                continue;
            }
            if self.kind == Kind::Mp3 {
                // Anything after the sound can look like the start of a piece. The version, the
                // layer and the sample rate are the same for all the real ones.
                let heading = piece.data.get(1..3).map(|h| (h[0] & 0x1E, h[1] & 0x0C));
                if *first_heading.get_or_insert(heading) != heading {
                    others += 1;
                    continue;
                }
            }
            if let Kind::Mp3 | Kind::Mp4 = self.kind {
                let length = match self.kind {
                    Kind::Mp4 => AAC_FRAMES,
                    // Whatever else it says, the library has not left out the edges here.
                    _ => piece.dur.get(),
                };
                let (start, end) = (next, next + length);
                if start >= self.keep.end {
                    break;
                }
                next = end;
                // The piece just before the start is needed, because each fades into the next.
                if self.kind == Kind::Mp4 && end + length <= self.keep.start {
                    pieces += 1;
                    continue;
                }
                let trim_start = self.keep.start.saturating_sub(start).min(length);
                let trim_end = end.saturating_sub(self.keep.end).min(length - trim_start);
                piece.trim_start = Duration::new(trim_start);
                piece.trim_end = Duration::new(trim_end);
                piece.dur = Duration::new(length - trim_start - trim_end);
            }
            pieces += 1;
            if use_it(&mut *self.decoder, piece).is_break() {
                break;
            }
        }
        Ok(())
    }

    /// Goes straight to the piece before the first that is kept, if an MP4 has many before it.
    /// Gives where that piece starts, or `None` if it has not moved.
    fn jump(&mut self) -> Result<Option<u64>, Refused> {
        let Some(to) = self.far_start() else {
            return Ok(None);
        };
        // The library may have stopped at a broken part. It would carry on behind that, where
        // `parts` has not looked.
        let there = self.reader.seek(SeekMode::Accurate, to);
        let there = there.map_err(|_| Refused::Damaged)?;
        Ok(u64::try_from(there.actual_ts.get()).ok())
    }

    /// Where to jump to, or `None` if going through the pieces before it is just as well.
    fn far_start(&self) -> Option<SeekTo> {
        let wanted = (self.keep.start / AAC_FRAMES).checked_sub(1)? * AAC_FRAMES;
        let track = self.reader.tracks().iter().find(|t| t.id == self.track)?;
        // Then the file counts in frames.
        let in_frames = track.time_base == TimeBase::try_from_recip(self.rate);
        if self.kind != Kind::Mp4 || !in_frames || wanted < 100 * AAC_FRAMES {
            return None;
        }
        Some(SeekTo::Timestamp {
            ts: wanted.try_into().ok()?,
            track_id: self.track,
        })
    }

    /// Carries on with the next sound in the file, which must be of the same sort.
    fn next_sound(&mut self) -> Result<(), Refused> {
        let (_, track, sound) = find_sound(self.kind, &*self.reader)?;
        self.in_tables = check_tables(self.kind, sound, self.in_tables)?;
        let (decoder, rate, channels) = make_decoder(self.kind, sound)?;
        if (rate, channels) != (self.rate, self.channels) {
            return Err(Refused::Unsupported("several different sounds".into()));
        }
        let more = claimed(track);
        self.claimed = self.claimed.zip(more).map(|(a, b)| a.saturating_add(b));
        self.track = track.id;
        self.decoder = decoder;
        Ok(())
    }
}

/// The track with the sound, after how many tracks it comes, and how it is stored.
fn find_sound(
    kind: Kind,
    reader: &dyn FormatReader,
) -> Result<(usize, &Track, &AudioCodecParameters), Refused> {
    let wanted = match kind {
        Kind::Mp3 => CODEC_ID_MP3,
        Kind::Mp4 => CODEC_ID_AAC,
        Kind::Ogg => CODEC_ID_VORBIS,
        Kind::Flac => CODEC_ID_FLAC,
    };
    let sounds = || {
        let tracks = reader.tracks().iter().enumerate();
        tracks.filter_map(|(at, track)| match &track.codec_params {
            Some(CodecParameters::Audio(sound)) => Some((at, track, sound)),
            _ => None,
        })
    };
    if let Some(found) = sounds().find(|(.., sound)| sound.codec == wanted) {
        return Ok(found);
    }
    let (.., other) = sounds().next().ok_or(Refused::Empty)?;
    Err(Refused::Unsupported(name(other).into()))
}

/// How many frames a track says it has.
fn claimed(track: &Track) -> Option<u64> {
    // An Ogg file cut from a longer one counts from the start of that one.
    let start = u64::try_from(track.start_ts.get()).unwrap_or(0);
    track.num_frames.map(|frames| frames.saturating_sub(start))
}

/// Adds the size of the tables that come with an Ogg sound to `so_far`, and refuses it if that
/// is too much. The library makes them as large as they say, before it checks the rest.
fn check_tables(kind: Kind, sound: &AudioCodecParameters, so_far: usize) -> Result<usize, Refused> {
    let tables = match &sound.extra_data {
        Some(tables) if kind == Kind::Ogg => &tables[..],
        _ => return Ok(so_far),
    };
    let mut all = so_far;
    // A table can start at any bit: a mark of 24 bits, how many numbers are in each line in 16,
    // and how many lines there are in 24. Reading them in order would mean unpacking each, so
    // this looks for the mark everywhere. The lowest bit comes first, so the newest goes on top.
    let mut bits = 0_u64;
    for byte in tables {
        for bit in 0..8 {
            bits = bits >> 1 | u64::from(byte >> bit & 1) << 63;
            let (mark, across, lines) = (bits & 0xFF_FFFF, bits >> 24 & 0xFFFF, bits >> 40);
            // The library refuses anything larger, so that is not a table, or does no harm.
            if mark == 0x56_4342 && across <= 32 && lines <= 1 << 17 {
                // Each line also takes about as much as 8 numbers for its code.
                all += (lines * (across + 8)) as usize;
            }
        }
    }
    if all > MOST_IN_TABLES {
        return Err(Refused::Damaged);
    }
    Ok(all)
}

/// Something to unpack the pieces with, the sample rate and how many channels there are.
fn make_decoder(
    kind: Kind,
    sound: &AudioCodecParameters,
) -> Result<(Box<dyn AudioDecoder>, u32, usize), Refused> {
    let count = |sound: &AudioCodecParameters| sound.channels.as_ref().map(|c| c.count());
    if let Some(channels @ 3..) = count(sound) {
        let channels = u16::try_from(channels).unwrap_or(u16::MAX);
        return Err(Refused::TooManyChannels(channels));
    }
    if kind == Kind::Mp4 && sound.extra_data.as_deref().is_some_and(is_he_aac) {
        return Err(Refused::Unsupported("HE-AAC".into()));
    }
    // `each` finds the silent edges of an MP3.
    let options = AudioDecoderOptions::default().gapless(kind != Kind::Mp3);
    let decoder = symphonia::default::get_codecs()
        .make_audio_decoder(sound, &options)
        .map_err(|error| match error {
            Error::Unsupported(_) if kind == Kind::Mp4 => {
                Refused::Unsupported("a rare kind of AAC".into())
            }
            _ => Refused::Damaged,
        })?;
    // What the decoder found counts, because an MP4 can say something else outside.
    let found = decoder.codec_params();
    let (Some(rate), Some(channels @ 1..=2)) = (found.sample_rate, count(found)) else {
        return Err(Refused::Damaged);
    };
    if !SAMPLE_RATES.contains(&rate) {
        return Err(Refused::Damaged);
    }
    Ok((decoder, rate, channels))
}

/// Whether a description that starts as plain AAC goes on to say that the high sounds are
/// stored apart. The library would leave them out without a word.
fn is_he_aac(description: &[u8]) -> bool {
    let mut start = [0; 8];
    let length = description.len().min(8);
    start[..length].copy_from_slice(&description[..length]);
    let bits = u64::from_be_bytes(start);
    // The kind in 5 bits, the sample rate in 4 or, if they are all 1, in 24 more. Then the
    // channels in 4, and 3 others.
    let skip = if bits >> 55 & 0xF == 0xF { 40 } else { 16 };
    // A mark of 11 bits, the kind in 5, and whether it is used.
    bits << skip >> 47 == (0x2B7 << 6) | (5 << 1) | 1
}

fn open<'a>(kind: Kind, file: &'a [u8]) -> Result<Box<dyn FormatReader + 'a>, Error> {
    let stream =
        |source: Box<dyn MediaSource + 'a>| MediaSourceStream::new(source, Default::default());
    let options = Default::default();
    Ok(match kind {
        // If it could tell how large the file is, it would guess how long the sound is.
        Kind::Mp3 => {
            let stream = stream(Box::new(ReadOnlySource::new(file)));
            Box::new(MpaReader::try_new(stream, options)?)
        }
        Kind::Mp4 => {
            let mut stream = stream(Box::new(Cursor::new(file)));
            // It goes back by this much.
            stream.read_quad_bytes()?;
            Box::new(IsoMp4Reader::try_new(stream, options)?)
        }
        Kind::Ogg => {
            let stream = stream(Box::new(Cursor::new(file)));
            Box::new(OggReader::try_new(stream, options)?)
        }
        Kind::Flac => {
            let stream = stream(Box::new(Cursor::new(file)));
            Box::new(FlacReader::try_new(stream, options)?)
        }
    })
}

fn name(sound: &AudioCodecParameters) -> &'static str {
    match sound.codec {
        CODEC_ID_ALAC => "Apple Lossless",
        CODEC_ID_OPUS => "Opus",
        _ => "an unknown kind",
    }
}

/// Whether an Ogg file has few enough streams, no more setup headers than streams, and pages that
/// hardly overlap. Each stream needs one setup header, and the library adds any others to it, one
/// after another.
fn ogg_starts_fit(file: &[u8]) -> bool {
    let (mut streams, mut setups) = (0, 0);
    let (mut furthest_end, mut overlap) = (0, 0);
    // The library looks for the next page everywhere after damage, so this does too.
    let names = file.windows(5).enumerate();
    for (at, _) in names.filter(|(_, name)| *name == b"OggS\0") {
        let page = &file[at..];
        let (Some(flags), Some(lines)) = (page.get(5), page.get(26)) else {
            break;
        };
        streams += usize::from(flags & 2 != 0);
        let Some(lengths) = page.get(27..27 + usize::from(*lines)) else {
            continue;
        };
        // A packet goes on until a length below 255, and perhaps from the page before. If it
        // goes on after this page, at least 255 bytes of it are here.
        let mut starts = flags & 1 == 0;
        let mut packet = 27 + lengths.len();
        for length in lengths {
            let contents = page.get(packet..).unwrap_or(&[]);
            setups += usize::from(starts && contents.starts_with(b"\x05vorbis"));
            starts = *length < 255;
            packet += usize::from(*length);
        }
        let end = at + packet;
        overlap += furthest_end.min(end).saturating_sub(at);
        furthest_end = furthest_end.max(end);
        if streams > MOST_STREAMS || overlap > MOST_OVERLAP {
            return false;
        }
    }
    setups <= streams
}

/// Which frames of an MP4 to keep. The library knows where its silent edges are, but does not
/// say. `track` counts from the first in the file, and `length` is in the track's own units.
/// They end at `u64::MAX` if the file does not say how long it is.
fn mp4_edges(file: &[u8], track: usize, length: u64, rate: u32) -> Result<Range<u64>, Refused> {
    let movie = part(file, b"moov").ok_or(Refused::Damaged)?;
    // Written in parts, as it was recorded or sent. Each has its own list, and the one at the
    // start knows at most about the first of them.
    let in_parts = part(movie, b"mvex").is_some();
    let tracks = parts(movie).filter(|(name, _)| name == b"trak").count();
    let mut lists = parts(file).filter(|(name, _)| name == b"moof");
    let lists_fit = lists.try_fold(0, |all, (_, list)| {
        let all = all + tracks;
        (list.len() <= MOST_IN_A_LIST && all <= MOST_PARTS).then_some(all)
    });
    if !comes_once(file, None) || !lists_are_short(movie) || lists_fit.is_none() {
        return Err(Refused::Damaged);
    }
    let edges = edges_in(movie, track, (!in_parts).then_some(length), rate);
    edges.ok_or(Refused::Damaged)?
}

/// Whether each part that matters is there no more than once inside the part `name`, or in the
/// whole file. The library uses the last one, and `part` finds the first.
fn comes_once(contents: &[u8], name: Option<&[u8; 4]>) -> bool {
    let once: &[&[u8; 4]] = match name {
        None => &[b"moov"],
        Some(b"moov") => &[b"mvhd", b"mvex"],
        Some(b"trak") => &[b"mdia", b"edts"],
        Some(b"edts") => &[b"elst"],
        Some(b"mdia") => &[b"mdhd", b"minf"],
        Some(b"minf") => &[b"stbl"],
        Some(b"stbl") => &[b"stts"],
        Some(_) => return true,
    };
    let mut found = Vec::new();
    parts(contents).all(|(name, inside)| {
        let again = found.contains(&name);
        if once.contains(&&name) {
            found.push(name);
        }
        !again && comes_once(inside, Some(&name))
    })
}

fn lists_are_short(movie: &[u8]) -> bool {
    let mut lines = 0;
    for (_, track) in parts(movie).filter(|(name, _)| name == b"trak") {
        let table = [b"mdia", b"minf", b"stbl", b"stts"];
        let list = table
            .iter()
            .try_fold(track, |inside, name| part(inside, name));
        // 8 bytes for each line, after a heading of 8.
        lines += list.map_or(0, |list| list.len() / 8) + 1;
    }
    lines <= MOST_LENGTHS
}

fn edges_in(
    movie: &[u8],
    track: usize,
    length: Option<u64>,
    rate: u32,
) -> Option<Result<Range<u64>, Refused>> {
    let (_, track) = parts(movie)
        .filter(|(name, _)| name == b"trak")
        .nth(track)?;
    let units = units_in_a_second(part(part(track, b"mdia")?, b"mdhd")?)?;
    // HE-AAC again, in files that count at its full rate.
    if units == rate * 2 {
        return Some(Err(Refused::Unsupported("HE-AAC".into())));
    }
    let frames = |length: u64, units: u32| {
        let frames = u128::from(length) * u128::from(rate) / u128::from(units);
        u64::try_from(frames).unwrap_or(u64::MAX)
    };
    let all = length.map_or(u64::MAX, |length| frames(length, units));
    let keep = |start: u64, length: u64| {
        let start = start.min(all);
        start..start.saturating_add(length).min(all)
    };

    // iTunes counts exactly, in a note of its own.
    if units == rate
        && let Some((start, length)) = itunes_edges(movie)
    {
        return Some(Ok(keep(start, length)));
    }
    let edit = part(track, b"edts").and_then(|edits| part(edits, b"elst"));
    let Some((start, length)) = edit.and_then(only_edit) else {
        return Some(Ok(0..all));
    };
    let movie_units = units_in_a_second(part(movie, b"mvhd")?)?;
    let (start, length) = (frames(start, units), frames(length, movie_units));
    let to_the_end = all.saturating_sub(start);
    // Often in thousandths of a second. If it could mean the very end, it does. No length at
    // all also means that.
    let step = u64::from(rate / movie_units) + 1;
    if all == u64::MAX || length == 0 || length.abs_diff(to_the_end) <= step {
        return Some(Ok(start.min(all)..all));
    }
    Some(Ok(keep(start, length)))
}

/// The start and length of the part of a track to play, each in its own units. `None` if
/// there are several parts, or none.
fn only_edit(list: &[u8]) -> Option<(u64, u64)> {
    let (long, lines) = (*list.first()? == 1, list.get(8..)?);
    let mut edits = lines
        .chunks_exact(if long { 20 } else { 12 })
        .filter_map(|line| {
            let (length, start) = if long {
                (eight_bytes(line, 0)?, eight_bytes(line, 8)? as i64)
            } else {
                let start = four_bytes(line, 4)? as i32;
                (four_bytes(line, 0)?.into(), start.into())
            };
            // Below 0 is a pause before the sound.
            Some((u64::try_from(start).ok()?, length))
        });
    edits.next().filter(|_| edits.next().is_none())
}

/// The silence at the start and the length after it, in frames, from the note that iTunes
/// leaves: words of hexadecimal digits, of which these are the second and the fourth.
fn itunes_edges(movie: &[u8]) -> Option<(u64, u64)> {
    const NAME: &[u8] = b"iTunSMPB";
    let notes = part(part(part(movie, b"udta")?, b"meta")?.get(4..)?, b"ilst")?;
    let note = parts(notes).find_map(|(_, note)| {
        let name = part(note, b"name")?;
        name.ends_with(NAME).then(|| part(note, b"data"))?
    })?;
    // After its type and language.
    let words = std::str::from_utf8(note.get(8..)?).ok()?;
    let mut words = words.split_ascii_whitespace();
    let mut number = |skip| u64::from_str_radix(words.nth(skip)?, 16).ok();
    let (start, length) = (number(1)?, number(1)?);
    (length > 0).then_some((start, length))
}

/// From the heading of a track or of the whole file, after two dates.
fn units_in_a_second(heading: &[u8]) -> Option<u32> {
    let dates = if *heading.first()? == 1 { 16 } else { 8 };
    four_bytes(heading, 4 + dates).filter(|units| *units > 0)
}

/// The parts of an MP4, which can have parts of their own: the name and contents of each.
fn parts(mut file: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    std::iter::from_fn(move || {
        let name = *file.get(4..)?.first_chunk()?;
        let (start, length) = match four_bytes(file, 0)? {
            0 => (8, file.len()),
            1 => (16, usize::try_from(eight_bytes(file, 8)?).ok()?),
            length => (8, length as usize),
        };
        let contents = file.get(start..length.min(file.len()))?;
        file = file.get(length..).unwrap_or(&[]);
        Some((name, contents))
    })
}

fn part<'a>(file: &'a [u8], name: &[u8; 4]) -> Option<&'a [u8]> {
    parts(file).find_map(|(found, contents)| (found == *name).then_some(contents))
}

fn four_bytes(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(*bytes.get(at..)?.first_chunk()?))
}

fn eight_bytes(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(*bytes.get(at..)?.first_chunk()?))
}
