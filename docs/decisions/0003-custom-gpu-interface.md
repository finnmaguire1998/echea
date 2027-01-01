# 3. Our own GPU-drawn interface

**Status:** accepted, December 2026. Two checks were later dropped (below)

**Decision:** build our own widgets and renderer on `wgpu`, `winit`, `parley` and `accesskit`.

**Why:** timelines, piano rolls and meters are unusual controls that must stay smooth in large projects. One renderer also gives the same result on every system, including the web.

**Known risk:** Meadowlark, an earlier Rust music studio, stalled largely because its interface was harder than expected. M0 therefore tested performance, international text input and screen reader support before much was built on them.

**Decided by the project owner on 28 December 2026,** knowing these results: carry on with M1, and take no fallback.

**What M0 showed:**

- **Performance:** met. A song with 200 tracks and 10,000 clips had 1 late frame in 35,991 on a 60 Hz screen.
- **Text input:** partly met. Emoji work. Holding a key gives no accent menu, and Japanese has not been tried with a real input method.
- **Screen readers:** tested automatically, not confirmed by a person.

**Dropped by the project owner on 28 December 2026:** the remaining checks of VoiceOver, accents and Japanese input. They were dropped to focus on getting the app working, and **have not passed**. They no longer hold up M1. Ordinary typing is still to be built.

**If ordinary typing still fails after one focused round of fixes:** use an existing Rust toolkit for ordinary controls, and keep our renderer for the timeline, piano roll and meters.
