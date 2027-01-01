# Roadmap

Milestones are ordered by risk and dependency, and each ends with something you can use. There are no dates yet: M0 will show our real pace, and M1 onwards can be estimated from that.

| Milestone | Release | Done when |
|---|---|---|
| **M0 Prove it** | internal | All four gates below pass |
| **M1 First sound** | internal | You can write a looped synth melody in the piano roll, undo everything, quit, reopen, and hear the same thing |
| **M2 Make a beat** | **0.1 alpha** | A tester makes and exports an 8-bar beat with drums, bass and a sample, without help |
| | **0.2** | A tester turns that beat into a full arrangement, with automation and grouped tracks, without help |
| **M3 Finish a track** | **0.5 beta** | Three outside producers each finish a full song using only built-in tools |
| **M4 Bring your plugins** | **1.0 (macOS)** | A published set of popular plugins passes; a deliberately crashing plugin never takes down the app |
| **M5 Perform** | 1.1 | A 30-minute live set with no dropouts, captured to the arrangement |
| **M6 Windows and Linux** | 1.2 | Same golden-audio results and performance budgets on all three systems |
| **M7 Record a band** | 1.3 | 16 inputs for an hour with no lost samples; comp a vocal from takes |
| **M8 Web** | 2.0 | A desktop project without third-party plugins opens and plays in the browser |

M5, M6 and M7 are largely independent, so user demand can reorder them after 1.0.

### M0 gates

These are the assumptions that could sink the project. Each is a small spike with a pass/fail result.

| Gate | Pass criteria | If it fails |
|---|---|---|
| **UI** | 200 tracks and 10,000 clips scroll and zoom at display refresh rate. A text field works | Use an existing Rust toolkit for ordinary controls; keep our renderer for timeline, piano roll and meters |
| **Audio** | 30 minutes at 48 kHz with a 64-sample buffer, 8 worker threads, constant graph edits: zero dropouts and zero real-time violations | Start single-threaded; revisit scheduling |
| **Web** | The same engine crate plays a synth in a browser AudioWorklet | Fix portability now, while the code is small |
| **Install** | A fresh Mac with only Rust and Apple's Command Line Tools builds and launches it using one documented command | Rework dependencies until true |

### M1 build order

M1 is built in small slices, and each adds something you can try in the app. Slices with the same number can be built at the same time.

| Order | Slice |
|---|---|
| 1 | Write a looping melody |
| 2 | Undo and redo, then save, open and crash recovery |
| 2 | A better synth, with sound controls and presets |
| 2 | Playing live from the computer keyboard, then MIDI |
| 3 | Several tracks and a metronome |
| 4 | A simple drum kit |
| 4 | Clips on a timeline |
| 5 | The full piano roll |

M1 started before every M0 gate had passed. The gates still have to pass before M1 is finished. If one fails, some M1 code may need rework. On 28 December 2026 the project owner dropped two checks from the UI gate, international typing and VoiceOver, to focus on getting the app working. They were dropped, not passed. The other limits are unchanged.

Tasks live in [GitHub issues](https://github.com/finnmaguire1998/echea/issues), and each issue contains everything needed to do it. Only the next few are written up.

### M2 build order

M2 has two releases. **0.1** is what someone needs to make and export a beat. **0.2** adds the tools for arranging and shaping it.

| Order | 0.1 |
|---|---|
| 1 | Command palette, device chains |
| 2 | Sampler; mixer, meters and delay compensation |
| 3 | Drum rack and drum synth; browser; effects; sends, reverb and delay; export |
| 4 | Step sequencer; audio clips on the timeline |
| 5 | Starter songs, sounds and the first-beat guide |

Recording in layers can start once M1 is finished. Themes run alongside from order 3.

The parts of 0.2 can be built side by side: automation, rearranging and groups, trying sounds in place, slicing a loop, keys and chords, undo history, and small comforts.

Delay compensation is in 0.1 and not M3, because the first limiter and saturation already delay sound slightly. Simple takes and punch-in are in M3 and not M7, because a finished song with vocals needs them.

## Main risks

| Risk | Response |
|---|---|
| Custom UI consumes the project | M0 gate with a defined fallback; build only widgets the current milestone needs |
| Scope is enormous | Milestones ship usable software; new ideas go to Horizon by default |
| Built-in sounds disappoint | Measured DSP tests plus blind listening against reference tools at M2 and M3 |
| Plugin compatibility is endless | Published test list; CLAP first; isolation contains failures |
| Contributors can't get started | One-command build, small crates, architecture docs, sign-off (DCO) instead of a CLA |
| Copying competitors too closely | Original visuals, names and presets; never use their assets or code |

## How every milestone is verified

- **Audio:** render reference projects with `cli` and compare against approved output within a set tolerance.
- **DSP:** measure frequency response, aliasing, noise and latency.
- **Document:** random edit sequences followed by full undo must restore the exact original; save and load must round-trip.
- **Robustness:** fuzz all file readers; kill the app mid-edit and confirm recovery.
- **Real-time safety:** sanitizer runs plus a 30-minute soak test on real hardware.
- **UI:** screenshot comparisons and keyboard-only passes.
- **People:** observed sessions with real producers, judged against the milestone's "done when".
