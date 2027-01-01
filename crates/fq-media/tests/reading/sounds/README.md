# Compressed sounds for the tests

`original-*.wav` is a sound of ours: two falling notes and a little noise, 0.14 seconds long, worked out by `our_sound` in [`../compressed.rs`](../compressed.rs). Nothing in it was recorded, or comes from anywhere else.

`ffmpeg` 6.1 made the other files from those four, at 128 kbit/s where the kind has a rate:

| Files | Made with |
|---|---|
| `*.mp3` | `-c:a libmp3lame -b:a 128k` |
| `in-parts.m4a` | the same as the next, and `-movflags frag_keyframe+delay_moov -frag_duration 50000` |
| other `*.m4a` | `-c:a aac -b:a 128k` |
| `*.ogg` | `-c:a libvorbis -q:a 5` |
| `*.flac` | `-c:a flac` |

To make them all again, with `ffmpeg` installed:

```bash
cargo test -p fq-media --test reading -- --ignored make_the_compressed_files
```
