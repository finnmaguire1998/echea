# Echea

A free, open source music studio for making beats, producing tracks and, later, performing live. It aims to be light, fast and pleasant to use.

> **Status: early experiments.** You can already make short loops with a synth and drums, record them, add effects and export them: see [what you can do today](docs/implemented-features.md). Nothing has been released yet.

## What we are building

- A desktop app for macOS first, then Windows, Linux and the web
- An arrangement timeline, piano roll, drum sequencer, sampler, synths, effects and mixer
- Our own audio engine and interface, written in Rust with few dependencies
- An open, readable project format, with no account and no lock-in

## Build it yourself

On a Mac with Apple Silicon, you need Apple's Command Line Tools (`xcode-select --install`) and [Rust](https://rustup.rs). You do not need Xcode. Then, in this folder:

```bash
cargo run --release
```

## Read more

- [What you can do today](docs/implemented-features.md): every feature in the app now
- [Features](docs/features.md): what is planned, and when
- [Roadmap](docs/roadmap.md): milestones and how we know each is done
- [Architecture](docs/architecture.md): how it fits together
- [Decisions](docs/decisions/): why we chose what we chose
- [Contributing](CONTRIBUTING.md)

## Versions

[CHANGELOG.md](CHANGELOG.md) says what changed in each version.

## Licence

Echea is licensed under the GNU General Public License, version 3 or later. See [LICENSE](LICENSE). The libraries in the app have their own licences, listed in [THIRD-PARTY-LICENCES.md](THIRD-PARTY-LICENCES.md). The built-in presets are part of the code and under the same licence. Recorded sound packs are downloaded separately and state their own licences.

## Security

Report security faults privately, as [SECURITY.md](SECURITY.md) explains.
