# Features

Echea is a free, open source music studio. This page lists what we plan to build and the milestone (`M`) where each feature first ships. For what works today, see [What you can do today](implemented-features.md). See the [roadmap](roadmap.md) for what each milestone means.

## Where we can win

Matching every feature of mature products is not a realistic first goal. "Better" means better at these things, each of which we can test:

1. **Instant and light:** opens in about a second, small download, near-zero CPU when idle.
2. **Hard to crash or lose work:** plugins run in separate processes, and every edit is journaled.
3. **Fast to learn:** a newcomer makes a beat within 2 minutes. A command palette finds every action.
4. **Everything can be modulated:** any parameter on any built-in device accepts LFOs, envelopes and macros.
5. **Open projects:** readable, documented, Git-friendly format. No lock-in.
6. **Full keyboard control:** everything can be done without a mouse.

**Not competing on before 1.0:** huge sound libraries, surround/Atmos, notation, video, pitch editing.

## Feature list

`M` = milestone where the feature first ships. M2 has two releases, so its features also show which one: 0.1 or 0.2.

| Area | Features | M |
|---|---|---|
| **Transport** | Play, stop, loop, metronome, tempo, time signature | M1 |
| | Tap tempo | M2 (0.2) |
| | Tempo and time signature changes, markers, song sections, count-in | M3 |
| **Arrangement** | Tracks; clips: move, trim, split, duplicate, loop; snapping; zoom | M1 |
| | Audio clips, fades, crossfades, clip gain | M2 (0.1) |
| | Group tracks, selecting across tracks, adding and removing bars, linked clips, slicing a loop onto pads | M2 (0.2) |
| | Time-stretch to tempo, timing correction for audio, reverse, transpose, freeze and bounce | M3 |
| **MIDI** | Piano roll, velocity, quantise, MIDI keyboard input and recording, computer keyboard as piano | M1 |
| | Step sequencer, swing/groove, recording in layers, keeping what you just played | M2 (0.1) |
| | Scale highlighting, chord tools, other parts' notes shown behind yours, note repeat, step entry | M2 (0.2) |
| | Probability, ratchets, per-step sound changes, arpeggiator, MPE | M3 |
| **Instruments** | Subtractive synth | M1 |
| | A simple drum kit | M1 |
| | Sampler with trim and loop, drum rack with per-pad effects, drum synth | M2 (0.1) |
| | Wavetable/FM synth, layers and keyboard splits, instruments built from many samples | M3 |
| **Effects** | Device chains, EQ, compressor, reverb, delay, saturation, filter, limiter, utility, volume shaper | M2 (0.1) |
| | Multiband, chorus/phaser/flanger, transient shaper, bitcrusher, gate, convolution, loudness/spectrum meters | M3 |
| **Mixer** | Volume and mute on each track | M1 |
| | Pan, solo, meters, sends, delay compensation, and the mixer itself | M2 (0.1) |
| | Groups | M2 (0.2) |
| | Sidechain, any-to-any routing, parallel chains, reference track, comparing at matched loudness | M3 |
| **Automation** | Parameter lanes with curves | M2 (0.2) |
| | LFO/envelope/macro modulators, MIDI learn, automation recording | M3 |
| **Browser** | Search files and presets, drag and drop, preview in tempo. Until M3 adds time-stretching, matching the tempo also changes a loop's pitch | M2 (0.1) |
| | Favourites, tags, trying sounds in place | M2 (0.2) |
| **Recording** | Audio recording with input monitoring, simple takes, choosing the best parts, punch-in | M3 |
| | Many inputs at once, editing a drum kit's takes together, headphone mixes, latency calibration, live pitch correction, lyrics that follow the song | M7 |
| **Files** | Save/load, unlimited undo, crash recovery | M1 |
| | Export the loop as a WAV | M1 |
| | Export WAV with a choice of range, format and safe level | M2 (0.1) |
| | MIDI import/export, undo history you can click on | M2 (0.2) |
| | FLAC, MP3 and stem export, collect-and-save, templates, named versions, DAWproject exchange | M3 |
| **Plugins** | CLAP, Audio Unit, VST3; crash isolation; scanning; presets | M4 |
| **Live** | Session grid, scenes, quantised launch, follow actions, record to arrangement, controller support, Ableton Link, live looper, hold-to-play effects, a stage mode | M5 |
| **UX** | Command palette, remappable shortcuts, light, dark and high-contrast themes, contextual help, starter songs and sounds, a first-beat guide | M2 (0.1) |
| | key presets that match other studios, chaining actions into one, glossary | M3 |
| **Horizon** | Pitch editing, collaboration, scripting/device SDK, notation, video, surround, stem separation | after M8 |

## Later

These are wanted, but have no issues or fixed milestone yet:

- **Chords that lead the song:** a chord track that other parts follow, and a panel that reshapes or creates notes
- **Sounds like this one:** searching your own folders by sound, and varying a sound while parts of it stay locked
- **Voices:** tightening doubled vocals to a lead, and turning recorded sound into notes
- **Finishing:** a sensible first master to start from
- **Reaching more people:** screen readers, accent menus, and input methods for other languages
- **Making it yours:** other tuning systems, building and sharing devices, translations
- **Ideas:** a side timeline for experiments, a player that writes a part from chords, guitar amps, and bringing ideas in from a phone
