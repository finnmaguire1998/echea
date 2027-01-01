//! Builds small sound files.

/// The ways a WAV can store samples.
pub const WHOLE: u16 = 1;
pub const DECIMAL: u16 = 3;
pub const EXTENSIBLE: u16 = 0xFFFE;

/// The lowest bytes of each number, smallest first.
pub fn whole_numbers(bits: u16, samples: &[u32]) -> Vec<u8> {
    let bytes = usize::from(bits / 8);
    let sample = |sample: &u32| sample.to_le_bytes()[..bytes].to_vec();
    samples.iter().flat_map(sample).collect()
}

/// Turns every number around, so that its largest byte comes first.
pub fn largest_first(bits: u16, data: &[u8]) -> Vec<u8> {
    let numbers = data.chunks(usize::from(bits / 8));
    numbers.flat_map(|n| n.iter().rev().copied()).collect()
}

pub fn wav(sample_rate: u32, channels: u16, bits: u16, samples: &[u32]) -> Vec<u8> {
    let format = wav_format(WHOLE, sample_rate, channels, bits);
    riff(&[(b"fmt ", &format), (b"data", &whole_numbers(bits, samples))])
}

/// What a WAV says about how its sound is stored.
pub fn wav_format(kind: u16, sample_rate: u32, channels: u16, bits: u16) -> Vec<u8> {
    let frame = channels.wrapping_mul(bits.div_ceil(8));
    let mut format = Vec::new();
    format.extend(kind.to_le_bytes());
    format.extend(channels.to_le_bytes());
    format.extend(sample_rate.to_le_bytes());
    format.extend(sample_rate.wrapping_mul(frame.into()).to_le_bytes());
    format.extend(frame.to_le_bytes());
    format.extend(bits.to_le_bytes());
    format
}

/// The longer form, which gives the real `kind` near its end.
pub fn extensible(kind: u16, sample_rate: u32, channels: u16, bits: u16) -> Vec<u8> {
    let mut format = wav_format(EXTENSIBLE, sample_rate, channels, bits);
    // How many bytes follow, how many bits are in use, and which speakers.
    format.extend(22_u16.to_le_bytes());
    format.extend(bits.to_le_bytes());
    format.extend(3_u32.to_le_bytes());
    format.extend(kind.to_le_bytes());
    format.extend([0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71]);
    format
}

pub fn riff(parts: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    container(b"RIFF", b"WAVE", parts, u32::to_le_bytes)
}

/// An AIFF, with the largest byte of each number first.
pub fn aiff(sample_rate: u32, channels: u16, bits: u16, samples: &[u32]) -> Vec<u8> {
    let sound = largest_first(bits, &whole_numbers(bits, samples));
    let frames = sound.len() as u32 / u32::from(channels * bits / 8);
    let format = aiff_format(sample_rate, channels, bits, frames);
    form(
        b"AIFF",
        &[(b"COMM", &format), (b"SSND", &aiff_sound(&sound))],
    )
}

/// An AIFC stores the same in several ways, each with a name.
pub fn aifc(kind: &[u8; 4], sample_rate: u32, channels: u16, bits: u16, sound: &[u8]) -> Vec<u8> {
    let frames = sound.len() as u32 / u32::from(channels * bits / 8);
    let mut format = aiff_format(sample_rate, channels, bits, frames);
    format.extend(kind);
    // A description, which is empty here.
    format.extend([0, 0]);
    let version = 0xA280_5140_u32.to_be_bytes();
    let sound = aiff_sound(sound);
    form(
        b"AIFC",
        &[(b"FVER", &version), (b"COMM", &format), (b"SSND", &sound)],
    )
}

/// What an AIFF says about how its sound is stored.
pub fn aiff_format(sample_rate: u32, channels: u16, bits: u16, frames: u32) -> Vec<u8> {
    let mut format = Vec::new();
    format.extend(channels.to_be_bytes());
    format.extend(frames.to_be_bytes());
    format.extend(bits.to_be_bytes());
    format.extend(ten_byte_number(sample_rate));
    format
}

/// AIFF gives the sample rate as a decimal of 80 bits: a power of two, then 64 binary
/// digits of which the first is 1.
fn ten_byte_number(number: u32) -> [u8; 10] {
    let mut bytes = [0; 10];
    if number > 0 {
        let power = number.ilog2();
        bytes[..2].copy_from_slice(&(16_383 + power as u16).to_be_bytes());
        bytes[2..].copy_from_slice(&(u64::from(number) << (63 - power)).to_be_bytes());
    }
    bytes
}

/// The sound starts after two numbers, which are nearly always 0.
pub fn aiff_sound(sound: &[u8]) -> Vec<u8> {
    [&[0; 8], sound].concat()
}

pub fn form(kind: &[u8; 4], parts: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    container(b"FORM", kind, parts, u32::to_be_bytes)
}

fn container(
    id: &[u8; 4],
    kind: &[u8; 4],
    parts: &[(&[u8; 4], &[u8])],
    number: fn(u32) -> [u8; 4],
) -> Vec<u8> {
    let mut file = [*id, [0; 4], *kind].concat();
    for (id, contents) in parts {
        file.extend(*id);
        file.extend(number(contents.len() as u32));
        file.extend(*contents);
        if contents.len() % 2 == 1 {
            file.push(0);
        }
    }
    let length = number(file.len() as u32 - 8);
    file[4..8].copy_from_slice(&length);
    file
}
