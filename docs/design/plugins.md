# How plugins will work

A plan for running instruments and effects made by other people. Nothing here is built yet. It answers ticket #454, and building waits for the project owner's yes.

**In short:** each plugin runs in a small program of its own, beside Echea. If one crashes, its track goes quiet, the song plays on, and one button brings it back. The price is a few thousandths of a second of delay and a little more work for the processor.

## Choices for the project owner

| # | Choice | Recommended | Why |
|---|---|---|---|
| 1 | Which plugin formats come first | CLAP, then Audio Unit, then VST3. Tell people about plugins once the first two work | CLAP is the simplest and can be tested on GitHub's machines. Audio Unit is the one that most Mac plugins come in, so CLAP alone would disappoint |
| 2 | How plugins are kept apart | A process for each plugin, and sound that comes back one block later | In the trial, nothing that a plugin did could hold up the song. [The figures](#what-it-costs) still need a Mac |
| 3 | New libraries | Say yes to each with its format: `clack-host` and `clack-extensions`, then `objc2-audio-toolbox`, then `vst3` | All have licences that fit ours. [The list](#libraries) |
| 4 | Which Macs and plugins are left out | Plugins need macOS 14.4 or later, and must be made for Apple silicon. The rest of Echea still works on older systems | Intel apps [stop working after macOS 27](https://www.macrumors.com/2026/06/10/macos-golden-gate-last-to-support-intel-apps/), so that work would soon be wasted |
| 5 | When to build it | After recording a voice (#112) and automation (#107). The first ticket, on the playhead, can go sooner | Those help everyone. Plugins help people who already own some |

A yes to choice 2 also changes the "Plugins (M4)" section of `docs/architecture.md`. It now says that the engine waits for a plugin until a deadline. It would say that the engine never waits.

## Which formats

| Format | Order | For | Against |
|---|---|---|---|
| CLAP | 1 | Open, free to use, and clear about which thread may do what. Runs on Linux too, so every pull request can be tested with a real plugin | Fewer plugins come in it |
| Audio Unit | 2 | Apple's own. Every Mac has some already | Mac only. Gives less detail about its type, so the list cannot sort it as well |
| VST3 | 3 | Common, and [free to use](https://steinbergmedia.github.io/vst3_dev_portal/pages/VST+3+Licensing/VST3+License) since October 2025 | The hardest to support. If we use its name, [its owner's rules](https://steinbergmedia.github.io/vst3_dev_portal/pages/VST+3+Licensing/Usage+guidelines.html) ask for its logo and a line of credit |

Everything but the last step, talking to the plugin, is the same for all three. So the second and third formats are much less work than the first.

Left out: older VST2 plugins, and making Echea's own instruments into plugins for other apps.

## How a plugin is kept apart

macOS can run Audio Units apart from an app by itself, but not the other two formats. One way for all three is less to build and to test.

Echea starts a **helper**, a small program inside the app, for each plugin in the song. The two share a piece of memory for sound, notes and the values of controls.

1. In each block, Echea puts the sound and notes in the shared memory and wakes the helper.
2. It takes the sound that the helper made from the block before, and carries on at once.
3. If that sound is not there, the plugin is silent for this block. Other tracks never notice.

| What happens | What people see and hear |
|---|---|
| The plugin crashes | Its effect is left out, or its instrument goes quiet. Its card says "This plugin stopped" with a **Reload** button, which brings back its last known settings |
| It answers late now and then | A short gap on that track. The card says so if it keeps happening |
| It gives no answer for 2 seconds | The helper is ended, then as for a crash |
| It crashes again within 10 seconds of a reload | No more automatic tries. The card offers to replace it |
| Echea itself stops | Every helper notices and ends |

While a song is exported, Echea waits for each plugin instead, so no sound is missed. If one gives no answer for 10 seconds, the export stops and names it.

A helper protects the song from faults, not from harmful software. A plugin can still do whatever the person's own account can do. So a song never starts a plugin that is not already installed and checked on that Mac.

## What it costs

A stand-in for a plugin, which does a fixed amount of filtering, ran inside the app and then in helpers. This is from a **Linux machine in the cloud** with 4 cores, for one second a line. **The Mac figures are still to be measured**, and choice 2 depends on them.

With blocks of 128 samples, which last 2.67 ms:

| Way | 8 plugins: time on the app's audio thread | 32 plugins | Slowest, with 32 | Processor with 32, of one core |
|---|---|---|---|---|
| Inside the app, with no protection | 0.05 ms | 0.18 ms | 0.28 ms | 7% |
| Helpers, waiting for each in turn | 0.74 ms | 1.21 ms | 2.44 ms | 60% |
| Helpers, waiting for all at once | 0.24 ms | 0.30 ms | 2.11 ms | 35% |
| **Helpers, one block late** | **0.07 ms** | **0.11 ms** | **0.21 ms** | **31%** |
| The same, with all plugins in one helper | 0.07 ms | 0.12 ms | 0.28 ms | 26% |
| The same, with four in a row handing sound to each other | 0.05 ms | 0.07 ms | 0.25 ms | 35% |

- **When one of 8 plugins crashed,** waiting for it used up 2.09 ms of the 2.67 ms. One block late, the slowest block took 0.21 ms, and no other plugin was late.
- **Waiting in turn failed:** 259 of 12,000 answers came too late. One block late, none did in this run. With blocks of 64 samples, 36 of 24,000 did, which a cloud machine without a quiet core may explain.
- **Sharing one helper saves little,** and then one crash silences every plugin.
- **The delay** is one block for each plugin: 2.7 ms at 128 samples. Plugins next to each other on a track can later hand sound straight on, so that the whole row costs one block.

Not measured: real plugins, memory, or putting helpers in the sound device's workgroup, which is how macOS schedules audio threads together.

**What would change the plan:** on a Mac with 32 plugins and blocks of 128 samples, more than 10% of a block on the audio thread, or more than 1 late answer in 10,000. Then plugins in a row on one track would share a helper, which still keeps a crash to one track.

To run it, from a clone of this repository (about a minute and a half, with no window and no sound):

```bash
git fetch origin ab597fe0fdd04a4861b91ac65d77b6089a509c3a
git worktree add ../plugin-cost ab597fe0fdd04a4861b91ac65d77b6089a509c3a
cd ../plugin-cost && cargo run --release -p plugin-cost
```

Add `-- 6` to give each line six seconds instead of two. The trial is not in `main`.

## Finding and checking plugins

Echea looks in the two standard plugin folders, the Mac's and the person's own. macOS lists the Audio Units.

- Each plugin is checked in a helper of its own, in the background. One that crashes, or takes longer than 15 seconds, ends only its own check.
- The result is kept, so a plugin is checked again only when its file changes.
- The first check starts when someone opens the plugin list, not when the app starts.
- Plugins that failed are in a list below the others, each with a plain reason and **Try again**: "Stopped while being checked", "Gave no answer", "Made for Intel Macs only".

**The list** is in the sidebar, beside Echea's own instruments and effects. It has Instruments and Effects, sorted by type, such as Reverb or Delay, with a search and favourites. The type comes from the plugin. Where it gives none, it is under Other, and people can move it. A plugin that comes in several formats is listed once.

## Settings, songs and other Macs

A plugin packs all its settings into one block of data that only it can read. Echea keeps that in the song's `state` folder, in a file named after its contents. The song file keeps the plugin's name, maker, format, version and delay, and the values of the controls on its card.

- Echea asks for the settings after each change and before saving. If the plugin does not answer in 2 seconds, the save goes ahead with the last ones it gave, and says so.
- The settings have a size limit, because songs from other people are not trusted.
- The song file gets a new version. Older copies of Echea explain that they cannot open it, as they do today.

**On a Mac without the plugin,** the song opens and plays. The card stays in its place with the plugin's name and "Not on this Mac". An effect lets the sound through, and an instrument is silent. Saving keeps its settings untouched, so the song is whole again on the first Mac. Freezing the track first (#111) lets the other person hear it.

**Replacing one:** every plugin card has **Replace**, which opens the list at the same type. The new one takes the same place and starts with its own settings, because plugins cannot read each other's. Undo brings back the old one with everything it had.

## The card, the window and undo

**The card** looks like the cards of Echea's own effects. It has an on switch, a level meter, up to eight dials, and a button that opens the plugin's own window. The eight are the ones that the plugin names as its main controls, or else its first eight. Someone can move a control in the plugin's window and press **Add to card**. The choice is remembered for that plugin in every song.

**The window** is drawn by the plugin, so it belongs to the helper and floats above Echea.

- It opens where it was last time, and moves back into view if that screen is gone.
- It hides when someone switches to another app, and has no icon in the Dock.
- Space, Save and Undo are passed on to Echea unless someone is typing in the plugin.
- macOS treats it as another app, so Echea's menus may vanish while it is in front. This is the least certain part of the plan. Its ticket starts with a small test, and its result comes back to the project owner.

**Undo:**

- Turning a dial on the card is one step, as with any other effect.
- Turning one in the plugin's window is also one step, from press to release, if the plugin reports it. Most do.
- Changes that it only hints at, such as choosing a preset in its window, become one step that puts all its settings back.
- Some plugins report nothing. Their changes are still saved, but Undo cannot reach each one.

## Keeping in time

Each plugin says how much delay it adds. Echea adds the one block for the helper and gives the total to `crates/fq-compiler/src/align.rs`, which already makes the other tracks wait.

- **Limit:** tracks can wait for 8,192 samples today, about 0.17 s. Some plugins for finishing songs need more, so a ticket raises this to 65,536, about 1.4 s. Beyond that, the plugin is refused with a reason.
- **If the delay changes** while the song plays, Echea prepares the track again and fades over to it.
- **The playhead and level meters** now run ahead of the sound when anything adds delay. They should show what is heard, so they will wait for the same time. Echea's own Drive has this fault already, so it is the first ticket.

**Playing live:** when the track being played is more than 10 ms late because of its plugins, its card says so, such as "You hear this track 43 ms late". A **Play live** button then lets the sound go past the effects that cause it, until it is pressed again. An instrument's own delay cannot be skipped, and the card says that too.

## Libraries

| Library | For | Licence | Brings with it |
|---|---|---|---|
| `clack-host` and `clack-extensions` 0.2 | CLAP | MIT or Apache-2.0 | `clack-common`, `clap-sys`, and `libloading` to open plugin files |
| `clack-plugin` 0.2, in tests only | A small plugin of our own that can crash and hang on purpose | MIT or Apache-2.0 | Nothing more |
| `objc2-audio-toolbox` 0.3 | Audio Units | Zlib, Apache-2.0 or MIT | Nothing outside the `objc2` family, which we use |
| `objc2-app-kit` 0.3 | Plugin windows | Zlib, Apache-2.0 or MIT | The same |
| `vst3` 0.3 | VST3 | MIT or Apache-2.0 | `com-scrape-types`, with the same licence |

`docs/architecture.md` already lists CLAP and VST3 bindings and `objc2-audio-toolbox` as planned. Versions and licences were read from each library's published details on 2 January 2027. All three sets are young, with version numbers below 1, so each ticket checks again.

Waiting for another process needs nothing new. macOS has had [a public call for it](https://developer.apple.com/documentation/os/os_sync_wait_on_address_with_timeout) since 14.4, which is where choice 4 comes from.

**If the app is notarised later,** Apple requires [a stricter mode](https://developer.apple.com/documentation/security/hardened-runtime), which blocks other makers' code unless the program asks for an exception. Only the helper would need it. The app itself would stay strict.

## Tickets, in order

Each fits one pull request. Their full text comes to the project owner a few at a time, and none exists yet.

| # | Ticket | Needs | Size |
|---|---|---|---|
| 1 | The playhead and meters show what is heard | – | M |
| 2 | A helper that runs a stand-in for a plugin, one block late | Choice 2 | L |
| 3 | A plugin that crashes or hangs silences only its track, and can be reloaded | 2 | M |
| 4 | Play CLAP instruments and effects in the helper | 3, choice 3 | L |
| 5 | Find, check and list plugins | 4 | M |
| 6 | Add a plugin to a track, with a card of its main controls | 5 | M |
| 7 | Save a plugin with the song, and open songs without it | 6 | M |
| 8 | Open a plugin's own window | 6 | L |
| 9 | Undo what was changed in a plugin's window | 7, 8 | M |
| 10 | Export songs with plugins | 7 | S |
| 11 | Say when a plugin makes playing late, and Play live. Longer delays | 6 | M |
| 12 | Replace a plugin with another | 7 | S |
| 13 | Audio Units: play, list and save them | 7 | L |
| 14 | Audio Units: their windows | 8, 13 | M |
| 15 | Plugins in a row cost one block of delay, not one each | 3 | M |
| 16 | VST3 plugins | 14 | L |
| 17 | Try a set of popular plugins and publish the results | 16 | M |

People can use plugins after ticket 10, with CLAP only. Ticket 14 is the point to tell them. Ticket 17 is the roadmap's test for this milestone.
