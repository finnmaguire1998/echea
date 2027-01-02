<div align="center">

# Echea

**The free music studio for your Mac.**

Make beats, write melodies, shape sounds and mix a whole song.<br>
Free and open source, written in Rust, with no account to create.

[**Website**](https://finnmaguire1998.github.io/echea/) · [Features](https://finnmaguire1998.github.io/echea/features/) · [Performance](https://finnmaguire1998.github.io/echea/performance/) · [How it's built](https://finnmaguire1998.github.io/echea/technical/)

<picture>
  <source media="(prefers-color-scheme: light)" srcset="website/public/img/app-light.webp">
  <img src="website/public/img/app-dark.webp" alt="Echea with a five-track song. Coloured clips run along the timeline, and the melody's notes are open below.">
</picture>

</div>

> **Coming soon. There is no download yet.** Echea is being built in the open, and you can [build it yourself](#build-it-yourself) today. Expect rough edges. It has only been tested on macOS 26.

## What you can do today

### Build the beat

Each box is a step in time. Click to add a hit, and drag it to change how loud it is.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="website/public/img/steps-light.webp">
  <img src="website/public/img/steps-dark.webp" alt="Two bars of drum steps, with rows for kick, snare, clap, hats and tom.">
</picture>

### Shape the sound

The synth and its effects draw what they do. Drag the points, and hear the change.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="website/public/img/sound-light.webp">
  <img src="website/public/img/sound-dark.webp" alt="The Sound tab: a synth with pictures of its two waves and of each note, beside the curve of a filter, under a row of the track's effects.">
</picture>

### And the rest of the song

| | |
|---|---|
| **Write** | A piano roll with keys and scales, writing by clicking steps, quantise (snapping notes to the beat), and tools that strum, reverse and fill |
| **Play and record** | Your computer's keys or a MIDI keyboard, or two at once, with pedals and wheels. Recording can wait for your first note |
| **Drums** | Sixteen ready-made kits and sixteen pads, each with its own effects |
| **Sounds** | 124 ready-made synth sounds, and your own sound files |
| **Effects** | Echo, reverb, filters, an equaliser, a limiter and more, up to eight on a track |
| **Arrange and mix** | Up to 16 tracks on a timeline, a mixer, and 24-bit WAV export of the song, a part of it or single tracks |
| **Keep your work safe** | Every edit is written to disk at once, and earlier saves are kept |
| **Make it yours** | Three themes or one that matches your Mac, window zoom, your own shortcuts, and ⌘K to find anything |

The [full list](docs/implemented-features.md) has every feature in the app now.

## Built to be fast

Echea has its own audio engine and draws its own interface on the graphics chip. There is no web page inside.

| | Measured |
|---|---|
| Opening | 0.16 s (0.68 s the first time) |
| At rest, with the starter loop or a 16-track song open | 0.1% of the processor or less |
| A busy song looping for 3 hours, with no window on screen | No gaps in the sound |
| Slowest time to make 5.3 ms of sound, in those 3 hours | 2.1 ms |

Measured on 1 January 2027 on a MacBook Air with an M3 chip and 16 GB of memory, with its screen locked. Your Mac and your songs may differ.

## Build it yourself

You need a Mac with Apple Silicon (an M1 chip or newer). You do not need Xcode.

1. Open Terminal and install Apple's Command Line Tools. If it says they are already installed, carry on.

   ```bash
   xcode-select --install
   ```

2. Install Rust from [rustup.rs](https://rustup.rs), then open a new Terminal window.

3. Get the code and start the app:

   ```bash
   git clone https://github.com/finnmaguire1998/echea.git
   cd echea
   cargo run --release
   ```

The first build downloads what it needs, so it takes longer and needs the internet. The right version of Rust is installed for you.

To change the code, start with [Contributing](CONTRIBUTING.md#working-on-the-code).

## What comes next

Echea is for macOS first. Playing live is planned, and so are Windows, Linux and the web. See the [roadmap](docs/roadmap.md) and the [planned features](docs/features.md).

## Report a fault or suggest an idea

[Open a ticket](https://github.com/finnmaguire1998/echea/issues/new/choose). For a fault, say what you did, what happened and which Mac you use. We do not accept code from other people yet.

**Security faults** must not be reported in public. [SECURITY.md](SECURITY.md) explains how to report one privately.

## Read more

- [Architecture](docs/architecture.md): how it fits together
- [Decisions](docs/decisions/): why we chose what we chose
- [Contributing](CONTRIBUTING.md): how tickets and pull requests are written

## Versions

[CHANGELOG.md](CHANGELOG.md) says what changed in each version.

## Licence

Echea is licensed under the [GNU General Public License](LICENSE), version 3 or later. The libraries in the app have their own licences, listed in [THIRD-PARTY-LICENCES.md](THIRD-PARTY-LICENCES.md). The built-in presets are part of the code and under the same licence as Echea. Recorded sound packs are downloaded separately and state their own licences.
