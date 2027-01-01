//! Plays `score.txt` on this computer, for the browser's result to be compared
//! with. Writes one second of 32-bit samples to the given file.

use std::{env, fs};

use web_synth::{FRAMES, synth_create, synth_note_off, synth_note_on, synth_output, synth_render};

const SAMPLE_RATE: usize = 48_000;

fn main() {
    let path = env::args().nth(1).expect("give the file to write");
    let score = include_str!("../../page/score.txt");
    let mut notes = score
        .lines()
        .filter(|line| !line.starts_with('#'))
        .map(|line| {
            let mut fields = line.split(' ').map(|field| field.parse::<usize>().unwrap());
            [(); 3].map(|()| fields.next().expect("a note has three numbers"))
        })
        .peekable();

    let synth = synth_create(SAMPLE_RATE as f64);
    let mut bytes = Vec::with_capacity(SAMPLE_RATE * 4);
    for block in 0..SAMPLE_RATE / FRAMES {
        while let Some([_, note, velocity]) = notes.next_if(|[start, ..]| *start <= block) {
            let (note, velocity) = (note as u8, velocity as u8);
            // SAFETY: `synth` came from `synth_create`, and only this thread uses it.
            let sent = unsafe {
                if velocity > 0 {
                    synth_note_on(synth, note, velocity)
                } else {
                    synth_note_off(synth, note)
                }
            };
            assert!(sent, "too many notes in one block");
        }
        // SAFETY: as above. The output holds `FRAMES` samples, and nothing changes
        // them while `samples` is in use.
        let samples = unsafe {
            synth_render(synth);
            std::slice::from_raw_parts(synth_output(synth), FRAMES)
        };
        bytes.extend(samples.iter().flat_map(|sample| sample.to_le_bytes()));
    }
    assert!(notes.next().is_none(), "the score is longer than a second");
    fs::write(path, bytes).expect("the file can be written");
}
