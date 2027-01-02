# Architecture

Read this before changing how parts of Echea fit together. The reasons behind the largest choices are in the [decision records](decisions/).

This describes what exists. Anything not built yet is marked as planned, with its milestone (`M`) from the [roadmap](roadmap.md) or its issue number where it has one.

## Shape

```
 UI thread                          Real-time threads
┌──────────────────────────┐       ┌─────────────────────────────┐
│ Views → Commands         │ plan, │ Audio callback              │
│           ↓              │ params│  ├ swaps in new RenderPlan  │
│ Document (source of truth├──────►│  ├ runs graph with workers  │
│  + undo + journal)       │       │  └ writes device output     │
│           ↓              │◄──────┤                             │
│ Plan compiler            │meters,└────────▲────────────────────┘
└───────────┬──────────────┘old plans       │ lock-free buffers
            │                      ┌────────┴────────┐  ┌─────────────────┐
            └─ background jobs ───►│ Disk streaming  │  │ Plugin processes│
               decode, peaks,      │ and recording   │  │ (M4)            │
               stretch, export     └─────────────────┘  └─────────────────┘
```

**Not built yet:** level meters, disk streaming, the parts of recording sound that people see and that songs store, plugin processes, and every background job shown except export.

**The main rule:** the document is the only source of truth. The UI never changes audio state directly, and the audio threads never read the document. The plan compiler is the only bridge between them.

The plan compiler has its own crate, `compiler`, because `engine` has no dependencies and so cannot read the document. The app uses it. The planned `cli` and web version can share it.

## Crates (one Cargo workspace)

Packages are published and imported with an `fq-` prefix (`fq-engine`, `fq-model`), because short names such as `time` belong to existing Rust libraries.

| Crate | Responsibility | Web-safe |
|---|---|---|
| `time` | Ticks, tempo, the grid, and how long a tick lasts in samples. Planned: tempo changes | yes, checked |
| `model` | Document, commands, undo | yes, checked |
| `format` | Project files, reading older versions, journal, settings, MIDI files, writing WAV files, and recordings that survive a crash. Planned: DAWproject | yes, checked |
| `dsp` | Filters, oscillators, envelopes, noise, resampling (live, and of whole files), oversampling, loudness, and how strong each frequency in a sound is. Planned: SIMD | yes, checked |
| `devices` | Built-in instruments and effects | yes, checked |
| `engine` | Building and running render plans, scheduler, transport, note playback, sound from an input, recording, the interface for devices | yes, checked |
| `compiler` | Translates the document into data the engine can use, and renders songs without a sound card | yes, checked |
| `media` | Reads whole sound files into memory, for the sampler, recorded instruments and the timeline, and finds where each is loud and quiet, for drawing it. Writes recordings, on a thread of its own, with `engine` and `format`. Planned: streaming and time-stretch | yes, checked |
| `maker` | For the instrument maker: works out the note, tuning and loudness of a recording, and where its sound starts and ends. Uses only `media` and `dsp` itself | yes, checked |
| `master` | For the mastering app: a release and its file, the effects that each song goes through, and bringing each to the same loudness. Uses only `dsp`, `devices` and `engine` | yes, checked |
| `platform` | Sound output and input, permission to use the microphone, a pretend sound device for tests, MIDI input, real-time threads, clipboard, dialogs and menus. Only macOS has a full version. Planned: Windows and Linux (M6) | planned for M8 |
| `gfx` | GPU renderer | planned for M8 |
| `ui` | Widgets, layout, input, focus, accessibility | planned for M8 |
| `window` | Passes a window's input, typed text and the clipboard to `ui` | no |
| `shell` | What the apps share about a window: opening and drawing it, its title bar, themes, zoom, options at start and dropped files. Also what they share about MIDI keyboards | no |
| `app` | The studio itself: tracks, piano roll, sound controls, and the panel of instruments and your own sound files. Planned: mixer | planned for M8 |
| `instrument-maker` | A second app, which turns recordings into instruments. It reads dropped files, places them on the keys and plays them with the same engine and instrument as the studio. The owner can fix what was found and add the instrument to the studio, through the shared pack folder. A working name | no |
| `mastering` | A second app, which finishes songs. It reads sound files on a thread of its own, works out how to bring each to the same loudness, and plays the chosen one as it came or finished, through one node on the audio thread that holds the song, its effects and the switch. Its sound goes to the speakers without the safety net that Echea has, because that would change the finished song. It cannot export yet. A working name | no |
| `cli` | Planned: rendering and checking projects without a window, and running tests | no |
| `plugin-host`, `plugin-sandbox` | Planned for M4: plugin formats and the isolated child process | no |

`scripts/check.sh` enforces these boundaries:

- The "yes, checked" crates must build for WebAssembly.
- `engine`, `time`, `model`, `dsp` and `devices` may not depend on `ui`, `gfx`, `platform`, `app`, `winit` or `wgpu`, directly or through another crate.
- `engine` may have no dependencies at all, except the optional `rtsan-standalone` for testing.
- `ui` may not depend on `platform` or `winit`.

A test, `crates/fq-format/tests/boundaries.rs`, checks all but the first.

## Document, undo and files

- Tracks, clips, notes and devices have stable unique IDs. References use IDs, never positions. Automation lanes will too (planned).
- A song has a permanent ID and a creation time. Copying its folder keeps the ID. Save As gives the copy a new one, and remembers the old.
- Every edit is one or more small **commands**. Applying one gives the command that reverses it, and undo applies those. Commands that belong together are undone in one step. The same commands feed the crash journal, and could later feed collaboration.
- A track holds clips placed along the song. **Session slots** are planned for M5. They are not in the file format yet, so adding them will need a new version of it.
- **Versions of a track:** a track can have up to 32 versions, each with clips of its own. One plays, and its clips are those of the track. The others wait, and cost nothing while the song plays. Limits count all of them, and so do the files in `media/`.
- **Takes:** a clip of sound can hold up to 256 takes, and is still one clip. They share one stretch of time, and the clip is a window onto it. Each take says which part of a file belongs to it and where the file starts in that time. Passes of a loop are takes of one file. A take also keeps its stars and remark, its lost and overloaded samples, where it was captured and how far it was moved.
- **The best parts** of the takes are a **comp**: a list of regions, each with its start, take, shift, volume and fade. A region ends where the next one starts, so there is never a gap. A comp refers to takes, and never cuts or copies them. A clip can have 32 comps, and plays one of them or one take.
- **What a sound track listens to** is part of the song: the input's lasting id and name, its channels, and whether the track is armed. So the app must ask before it listens when it opens a song.
- Musical time is an integer at **80,640 ticks per quarter note**, which divides exactly into triplets, quintuplets, septuplets and 1/1024 notes. Recorded sound also keeps its place in samples.
- A project is a folder. The parts marked as planned do not exist yet:

```
MySong.echea/
  project.json   versioned, stable ordering, readable diffs
  media/         the sound files that the song uses, each named after its contents
  state/         planned: opaque plugin data (M4)
  recordings/    what is being recorded, or was when the app crashed
  versions/      the song file as it was before each of the last 10 saves that changed it
  journal.log    edits since last save, replayed after a crash
  journal-unused.log   a damaged journal, kept in case it can be repaired; more are numbered
  cache/         planned: waveforms and stretched audio, safe to delete
```

- **Saving** writes a new file and then renames it over the old one, so a crash leaves one or the other, never half of each.
- **The journal** names the exact version of `project.json` that its edits follow, so they are never applied twice or to the wrong version. Each entry holds everything that one action did, so recovery never stops halfway. Each edit is written at once, which protects it if the app crashes. A background thread then forces it to the disk about five times a second, which protects it from a power cut.
- **Recordings under way** have a folder and small journals of their own, because saving the song starts its journal again. A journal is written before the first sample. It says which track the recording is for, and where each pass begins. Afterwards the file moves to `media/` under its fingerprint, the song gets its clips, and the journal goes. After a crash at any moment in between, the recording is found, made whole, and neither lost nor added twice.
- **A song that has not been saved yet** is kept the same way, in the app's own data folder. If the app stops unexpectedly, it offers these edits when it next starts.
- **A project is locked** while it is open, so two windows cannot change it at once. Some network drives do not support this.
- **Projects from other people are not trusted.** Links and special files inside a project are refused, because they could lead to the user's own files. File sizes and the number of notes have limits.
- **If its folder is moved or deleted** while it is open, the song becomes an unsaved one and the app says so.

**The library** is `Music/Echea Library`, a folder that people can see, back up and share, and that Echea and the apps beside it use. So far it holds `Packs`, the recorded instruments. A song keeps its own copy of each recording it uses, so it sounds the same if the library changes. One app at a time changes the packs: it holds a lock on a file there, which the system lets go of if the app stops. A run with `--data-folder` keeps its packs inside that folder instead.

## Audio engine

- The document is turned into an immutable **RenderPlan**: ordered nodes, preallocated buffers and dependency counts. Delay compensation is planned.
- Structural edits send a new plan through a lock-free queue. Changes to a device's controls send small messages, which take effect at the start of the next block. Notes played live carry the time they were played. Old plans go back to be freed off the audio thread.
- Device state such as reverb tails and held notes survives plan swaps, so editing during playback does not click.
- **Drum racks:** a rack is a track whose instrument is a silent **dealer**. It takes the track's notes, whether from the song or played live, and passes each one to the pad for its pitch. Every pad is a node of its own, with its own instrument, effects, volume and pan. The pads are added together, and then go through the track's own effects and volume. A pad's instrument is one of the drums, or a sampler with a sound file of its own; a new file reaches it through a lock-free queue, so the song keeps playing. So pads can run in parallel, and one faulty pad does not silence the others. When a pad is hit, the dealer also tells the pads it cuts off to stop, on the same sample.
- **Sound tracks:** a track of sound is a player whose device, `sound_track`, plays stretches of files instead of notes. They travel with the pattern, so they change on the same sample as the tempo and the loop. The device works out what to play from the place in the song, so the same place always gives the same samples. The compiler joins clips that carry straight on from each other into one stretch, so a cut that changes nothing is never heard. Where a clip, a jump or an edit cuts into the sound, it fades for 3 ms. So does a recording where its file begins and ends. The regions of a comp take turns on two layers, and cross over for 10 ms unless someone changes that: at an even power, or at an even level if both play the same sound. One clip can play a single take alone without a change to the song.
- **Arpeggiator:** it works on notes, not sound. A track's notes, live and from the song, pass through it inside the track's player, and the instrument gets the notes that it makes. In the song file it is an ordinary effect of the track. Previews and metronome clicks go straight to the instrument. Stopping, jumping, or turning it off ends every note that it started. Every track but a drum rack has one that waits, turned off, so adding it changes nothing else that plays.
- Blocks split at loop points and transport jumps. Notes are sample-accurate. Automation is planned to be too.
- The engine can render independent tracks in parallel. On macOS, `platform` can give the workers real-time scheduling and add them to the audio device's **workgroup**, which Apple provides for coordinating such threads. The app starts up to three workers with each engine, and never more than the Mac's fast cores less one. They end with the engine, and move to the new workgroup when the device changes. A worker that cannot get the audio thread's priority stays asleep. To save energy, the workers sleep while the audio thread needs less than a fifth of a block's time by itself, or two fifths once the song is silent. If a block takes longer, it wakes them to help with the rest. Exports and the instrument maker use one thread.
- 32-bit float audio, with 64-bit internals where filters need the precision.
- **Real-time code never** allocates, frees, locks, does file I/O, logs or panics. Tests check part of this, and an ordinary debug build checks none of it:
  - Some tests in `engine`, `dsp`, `devices` and `platform` count memory use, and fail if code for the audio thread allocates or frees any.
  - The soak test can be built with RealtimeSanitizer, which reports calls that could make the engine's rendering wait. `scripts/check.sh` does not run it.

All built-in devices implement one interface, which plugins will be adapted to (M4):

```rust
pub trait Device: Send {
    fn descriptor(&self) -> Arc<DeviceDescriptor>;      // parameters, stable IDs; never on the audio thread
    fn prepare(&mut self, config: &ProcessConfig);      // may allocate; never on the audio thread
    fn process(&mut self, context: ProcessContext<'_>); // real-time safe
    fn reset(&mut self);
    fn latency_samples(&self) -> u32;
    fn tail(&self) -> Tail;
    fn set_sample(&mut self, sample: Option<Sample>) {} // real-time safe; only for devices that play one
    fn set_recordings(&mut self, all: Option<Recordings>) {} // the same, for devices that play many
    fn set_runs(&mut self, runs: Option<Runs>) {} // the same, for a track of sound
    fn readings(&self) -> Option<Arc<Readings>> { None } // what it does to the sound, for the screen; never on the audio thread
}
```

Parameters declare range, unit, curve and smoothing once. The app's controls read that declaration, and saved songs refer to parameters by its permanent IDs. Automation, modulation and MIDI learn are planned to read it too.

## Recording sound

Sound goes from an input to a file in four steps. None of them waits for the next.

1. **`platform`** opens the input on a thread of its own. The device's audio thread hands over each block with the time at which it was captured. An input is known by the lasting id that macOS gives it. One that is not connected is waited for, and no other takes its place.
2. **`engine`** brings the sound into step with what plays. If the input and output are one device, every sample passes unchanged. If each has a clock of its own, they drift apart, so the input is resampled by a tiny, changing amount. From there on, each sample has a place in the song.
3. **The record node**, in the track's graph, decides on the exact sample what is recorded and what is heard. It sends the sound to a lock-free queue that holds ten seconds, with marks that say where playback started, jumped and stopped, where a pass of the loop began, and what was lost.
4. **The recorder**, in `media`, keeps the last two minutes in memory and writes what was asked for. Nothing reaches the disk unless someone records, or keeps what they just played. Disarming the track forgets it.

- **Landing in time:** a singer hears the song late, by the output's delay, and the microphone adds its own. The recorder moves the sound back by both. It notes where the sound was captured and how far it moved, so that a wrong delay can be put right later without recording again. What came just before and after is in the file too.
- **One file for each recording:** it holds every pass of a loop, and each take is a stretch of it. Files have 24 bits. The song can use files of up to 10 minutes, so a longer recording is then kept in several, and plays on across them.
- **Crashes:** the length in the file is updated about once a second. After a crash, opening the file finds the rest by its size. From 4 GB on, it becomes an RF64 file, which allows more.
- **A full disk:** the recorder warns when under 30 minutes are left, and stops while 256 MB are still free.
- **Lost sound** is counted, and silence takes its place, so that everything after it stays in time.

The pretend device in `platform` plays into its own microphone with a known delay. Tests use it to check that recordings land on the exact sample.

## Media

`media` can read a whole sound file into memory, up to 5 minutes long at 48 kHz, or 10 minutes for the timeline. The app does this on a background thread of its own, `fq-loader`, for sounds that someone drops or chooses and for those of a song that opens. A recorded instrument keeps its sounds as 16-bit samples, which take about a quarter of the memory, and is silent until all of them are ready. Sounds of the timeline stay in memory as long as the song uses them, so that no slow disk can cause a gap. 16-bit files stay 16-bit, which halves the memory and changes no sample. An **overview** holds the lowest and highest sample of each short stretch, at several sizes, for drawing waveforms. The rest is planned:

- Long files stream from disk with read-ahead.
- Time-stretch runs in the background and is cached, with a cheaper live version while dragging.

## UI

- **Renderer:** views emit a display list; `gfx` turns it into one GPU draw of many small shapes (rounded boxes, lines, triangles, arcs, shadows and glyphs). Waveforms are planned.
- **Widgets:** a retained tree, which keeps its widgets from one frame to the next. Every frame draws the whole window. The M0 stress test worked this way and met its limits.
- **Large views** draw only what is visible, so cost follows screen size rather than project size.
- **Idle means idle:** draw only when something changes. While the playhead or anything else moves, each frame draws the whole window, because there are no separate layers.
- **Text input** is part of the widget contract from M0, because adding it later is very costly. So is a short description of each widget for screen readers. That stays, but it was decided on 28 December 2026 not to extend it for now, and the app does not connect to VoiceOver.
- **UX rules,** which are goals for all new work and not all met yet: one main window, whose panels can also open in windows of their own (today there is one resizable panel with tabs, and its Mixer can do so); no blocking dialogs during playback; every edit undoable; the same gestures in every editor; every action in the palette with its shortcut.

## Plugins (M4)

All of this is planned.

- CLAP first (cleanest API), then Audio Unit, then VST3.
- Plugins run in child processes that share audio memory with the engine. If one crashes or misses its deadline, its track is bypassed and the user can reload it with its last saved state.
- Editors open as floating windows owned by the child process, because embedding another process's window is fragile on macOS.
- Isolation adds overhead per block. An M4 spike measures it and decides whether plugins share processes by default; a trusted "in-process" mode is the fallback.

## Web (M8)

All of this is planned. So far, a small test in `spikes/web` plays the engine in a browser. `gfx` cannot run in one yet: it turns on no web graphics, and it reads the clock and waits for the GPU in ways that browsers do not allow.

- Same document, engine, devices and UI, compiled to WebAssembly. The engine runs in an AudioWorklet and the UI on WebGPU.
- Shared-memory threading needs cross-origin isolation headers, so we must control the hosting.
- **Known limits:** no native plugins, higher latency, browser-managed storage. Projects using plugins open with those tracks frozen to audio.

## When things go wrong

| Event | Behaviour |
|---|---|
| Audio device unplugged | Carry on through the new default device. If there is none, say so, and return when one is connected. Planned: pause, and say when the device changes |
| CPU overload | Count dropouts, and report them only when the app is run with `--sound-stats`. Planned: show them in the app, name the heaviest track, offer to freeze it |
| Missing audio file | Planned, because songs hold no audio files yet: keep a silent placeholder and offer to locate it; never delete the clip |
| Crash or power loss | Offer recovery from last save plus journal |
| Damaged project | Load what is valid, list what was skipped, never overwrite the original |
| Project from a newer version | Explain and refuse to open, rather than drop data |

## Dependencies

**Policy:** we write everything that makes this a DAW. We use a library only for OS bindings, hardware abstraction, or standards where a home-made version would be worse for users. Each addition needs a short written reason, and `scripts/check.sh` rejects incompatible licences.

**We write:** the engine and scheduler, sound processing, all devices, the document and undo, the file format, WAV and AIFF support, MIDI files, the CoreAudio and CoreMIDI layer, and the interface toolkit and renderer. Planned: time-stretch and plugin hosting.

**Listed below but not in use yet:** the CLAP and VST3 bindings, Ableton Link, the ASIO SDK, Signalsmith Stretch and `objc2-audio-toolbox`. `accesskit_winit` is used only by a test window, not by the app.

| We use | For |
|---|---|
| `wgpu` | One GPU layer over Metal, Vulkan and DirectX. Planned: WebGPU (M8) |
| `winit` | Windows and input across systems |
| `parley` | Font shaping, bidirectional and international text |
| `swash` | Drawing single glyphs, including colour emoji |
| `unicode-segmentation` | Finding where visible characters and words end |
| `accesskit` | Screen reader bridge |
| `objc2` crates and `block2` | Raw Apple API bindings only. `block2`, from the same project, lets Apple's code call ours back |
| `symphonia` | MP3, AAC, Ogg and FLAC decoding |
| `serde` | Reading and writing structured data |
| `serde_json` | Reading and writing the JSON in project files. Reading damaged text safely and writing numbers exactly is easy to get wrong. It adds three small packages: `itoa`, `memchr` and `zmij` |
| CLAP and VST3 bindings | Official plugin interfaces |

**Licences checked in December 2026**, from each library's published metadata:

| Library | Licence |
|---|---|
| `wgpu`, `parley`, `swash`, `unicode-segmentation`, `accesskit`, `serde`, `serde_json`, `clack-host` (CLAP) | MIT or Apache-2.0 |
| `winit`, `accesskit_winit`, `rtsan-standalone` (testing only) | Apache-2.0 |
| `objc2`, `block2` | MIT |
| `objc2-core-audio`, `objc2-core-midi`, `objc2-audio-toolbox` | Zlib, Apache-2.0 or MIT |
| `symphonia` | MPL-2.0 |
| VST3 SDK, version 3.8 and later | MIT |
| Ableton Link | GPL-2.0-or-later |
| ASIO SDK (Windows, M6) | GPLv3 option |
| Signalsmith Stretch (fallback for time-stretch) | MIT |

All are compatible with GPL-3.0-or-later. `scripts/check.sh` checks this on every change, including indirect dependencies.

If collaboration later adds a server, we should consider AGPL for that part, since GPL does not cover modified code that only runs on someone's server.

## Installation

Only building from source is offered today. The other routes are planned.

| Route | From | Experience |
|---|---|---|
| One-line install script | M2 | Downloads the GitHub release, verifies its checksum, installs the app |
| Drag-to-install `.dmg` | M2 | Normal Mac experience **once notarised** |
| Build from source | M0 | `cargo run --release` with Rust and Apple's Command Line Tools |
| Homebrew | after notarisation | Homebrew has been phasing out apps that fail macOS security checks |

`scripts/make-mac-app.sh` makes the `.dmg`, for Apple silicon. The Release workflow, started by hand, builds it from `main` on one of GitHub's Macs and saves it as a draft release with the version's part of the changelog. It never publishes: the project owner tries the file and presses **Publish release**. The website offers the download only once `website/src/release.js` names the published version.

**Decided for the first versions:** no paid Apple Developer membership (listed at $99/year), so the app is signed without a name and not notarised. People who download the `.dmg` must approve the app in System Settings the first time they open it. Joining later removes that step. The project stays free either way.

## Performance budgets

Measured on an Apple M3 with 16 GB. M0 gave no reason to change a target, but not all of them have been measured. From here, watch for regressions.

| Metric | Target | Measured in M0 |
|---|---|---|
| Download, without sound content | under 30 MB | Partly: the program file is 9.7 MB, and there is no packaged download yet |
| Cold start to usable | under 1 s | Not confirmed: usually about 0.3 s, but 2 of 22 starts took over 1.2 s on a busy Mac |
| Memory, empty project | under 250 MB | 70 MB |
| Idle CPU, stopped | under 1% | 0.13%, or about 0.7% with the sound device still open |
| Interface | display refresh rate, up to 120 fps | Met at 60 Hz. 120 Hz is untested |
| 64 tracks, each with synth, EQ and compressor, 128-sample buffer | under 50% of the audio deadline | Met, January 2027: half the blocks took under 12% with three workers, and 43% on one thread, on the sound device (`audio-soak --full 1`). The `full_song` benchmark, whose threads have no special priority, gives 45 to 48% |
