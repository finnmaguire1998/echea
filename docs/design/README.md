# How Echea looks

The project owner approved this look on 29 December 2026. Open [approved-look.html](approved-look.html) in a browser to see it. The bar at the bottom of that page changes the theme. The page is a picture of the goal, not a list of features: it shows some things the app cannot do yet.

"One accent", on the same page, was not chosen.

## Rules

- **Quiet around the music.** Bars, lists and buttons are grey. Colour belongs to tracks, clips and notes. The small marks in the Instruments panel, beside the chosen track's name and its sound, are in a track's colour because they stand for the track.
- **Lines and space, not boxes.** Areas are divided by lines one point thick. The Sound tab is the exception: each device there is a card, because devices can be moved. The synth has one card for its two to four waves and each note, which is always there, and a card for each panel that is added. They stay before the effects, in one order. Lines divide the parts of a card.
- **One picture that is the control,** on the filter: drag anywhere on it. It has a faint scale and no words below it. A sentence above says what it does, and icons below choose the type.
- **Icons for familiar actions,** 16 points across with strokes of 1.25. Words for the rest.
- **Small, exact type** in the system font. Digits all have the same width.
- **No glow, no bright gradients, and no piano keyboard beside the notes.**
- **Short, calm movement:** 120 to 280 ms (300 ms for a wave that changes shape). Nothing follows behind while you drag, type or scroll: what you hold moves with the pointer.
- **Edits glide.** Quantise, a note tool, Undo and Redo slide notes to their places over 0.2 s, and Undo and Redo outline them for about a second. An added note grows over 0.14 s, a deleted one fades over 0.18 s, and a copy of a note or clip comes out of its original over 0.22 s. A clip that is dragged rises on a soft shadow and settles when let go. The notes can be edited from the first frame, where they are going.
- **The view glides** only when you ask it to fit (⌘9, over 0.28 s) and when it turns a page to keep up with the song (0.26 s). Scrolling or zooming takes over at once.
- **Mute, solo and the loop fade.** A silenced track sinks back over 0.2 s, and the rows outside the loop dim to half over 0.22 s. The playhead fades away over 0.25 s on Stop. While recording, the record light swells once every 2 s and never goes out.
- **Reduce motion** (the Mac's setting): nothing slides, grows, rises or swells, and fades stay.
- **Things slide to make room.** When tracks or cards are added, moved or removed, and when the Instruments panel opens or closes, they travel to their places over 0.22 s and can be used at once. A new one fades in. With Reduce motion on, only the fade stays.
- **Dials and pictures travel to another sound.** Choosing a sound or a ready-made setting, putting it back, or undoing that, turns the dials and bends the curves over 0.25 s, and the shape of a wave over 0.3 s, which is the one movement longer than 250 ms. The sound and the numbers change at once, and what you turn yourself does not travel.
- **Sound that moves** shows on the pictures of the filters, while it plays. It stays behind the curve, in faint grey and a soft version of the track's colour. It rises in about 0.04 s, sinks in about 0.25 s and is gone within 0.5 s of silence. A thin line and one small dot may show where the newest note is. Nothing glows or flashes. With Reduce motion on, the dot and the thin line do not show.
- **Dials and the picture of a note show where the sound is now,** for the newest note of a synth. Where vibrato, a bend, a sweep or the note itself moves a dial, it gets a second hand at 45% strength, and the dial's own hand, arc and number stay as they are. One small dot goes along the picture of the note at its real volume. Both are gone within 0.5 s of silence, and do not show with Reduce motion on.
- **The wave that a synth makes now** is a thin line in the track's colour, in the card's top line. It stands still from side to side and fills its height whether the sound is loud or quiet. It sinks to flat and fades within 0.5 s of silence. It is information, so it also shows with Reduce motion on.
- **Notes and clips may fade while the song plays.** Notes that are not heard dim by 30% and clips by 20%, over 0.25 s. What is heard returns to its normal colour over 0.15 s and dims again over 0.5 s, and everything is back within 0.4 s of Stop. Nothing gets brighter than it is when stopped, and chosen or dragged notes never change.
- **The compressor's picture moves with the sound,** as [compressor.png](compressor.png) shows. It holds the last four seconds, which drift to the left while the song plays or while the card's level is up, and otherwise stand still. It is information, so it also moves with Reduce motion. Soft tints of the track's colour, and no glow or flashing.
- **The equaliser uses the Filter's panel,** as [equaliser.png](equaliser.png) shows. Its points are white, so that they stand out from the line, and only the chosen one is filled. The sound behind the line in the third picture comes later.
- **The picture of Soften S moves in the same way.** It holds the last two seconds. A sharp moment has a stronger bar and a short mark in the track's colour at the top.
- **A cloud's picture moves with the sound too,** by the same rules as the compressor's. It holds the last two seconds as a faint shape. Each piece is a small rounded mark on the part that it came from, which fades in and out as the piece does and drifts left with the rest. Pieces an octave higher are above the middle, and lower ones below it.
- **Levels move with the sound.** The coloured line beside a track rises at once with its loudness and sinks from full to nothing in 0.3 s, over a faint line of full height. Behind the notes of a clip, a soft shape in the track's colour (15% on Charcoal and Black, 25% on Light) keeps how loud each part was. A shape that no longer fits fades away in 0.16 s. Nothing glows or flashes.
- **Score drifts while the song plays.** It is the one view that moves all the time, because it is for listening and not for editing. Its width is 10 seconds of music at any tempo, and what sounds now is 72% of the way across. A line has 15% of its track's colour before its note, firms up to 75% over 0.3 s and fades over 6 s once the note ends, so it is never stronger than a note in the grid. The lines of a muted track fade away in 0.16 s. It has no moving marker, and when the song stops it is still. With Reduce motion on, it stands still and shows the next 10 seconds at once.

## Sizes

| What | Points |
|---|---|
| Position | 15, medium |
| Names of songs | 13, medium |
| Tabs and track names | 12.5, medium |
| Details | 11 |
| Labels on clips and notes | 10 |
| Top bar | 52 high |
| Editor bar | 40 high |
| Track row | 46 high |
| Corners of clips and notes | 4 and 2.5 |
| Dials | 46 across, with an arc of 1.5 |

## Themes

People choose from Charcoal, Black and Light. Charcoal is the default.

These colours were adjusted from the page, so that they pass the app's limits for contrast and for telling tracks apart. **Where the two differ, use this table.** The page's faintest text became `faint_text`, because it was too hard to read.

| Role | Charcoal | Black | Light |
|---|---|---|---|
| `window` | #1C1C1E | #0D0D0E | #F6F6F7 |
| `panel` | #151516 | #080809 | #FFFFFF |
| `card` | #232325 | #161617 | #FFFFFF |
| `black_keys` | #121213 | #0C0C0D | #F9F9FA |
| `lit_row` | #252D37 | #1B232C | #D4E9FE |
| `control` | #2A2A2C | #1E1E20 | #E8E8EA |
| `control_hovered` | #353538 | #29292B | #DDDDE0 |
| `control_pressed` | #606065 | #5C5C61 | #9E9EA5 |
| `control_on` | #3F3F42 | #353538 | #D2D2D6 |
| `accent` | #658EBA | #658EBA | #446C95 |
| `accent_hovered` | #729CC8 | #729CC8 | #386189 |
| `accent_pressed` | #9CC4EE | #9CC4EE | #1B3857 |
| `on_accent` | #0B0B0C | #0B0B0C | #FFFFFF |
| `text` | #E4E4E5 | #E2E2E3 | #28282A |
| `faint_text` | #A0A0A3 | #99999C | #606064 |
| `selection` | #384F68 | #334A62 | #B8D1EB |
| `field_edge` | #3A3A3D | #303033 | #CFCFD2 |
| `focus_ring` | #A0A0A3 | #99999C | #77777B |
| `slider_track` | #3F3F42 | #353538 | #CACACE |
| `scroll_bar` | #808084 | #77777B | #7C7C81 |
| `step` | #2A2A2C | #1E1E20 | #E2E2E5 |
| `step_between` | #202022 | #141415 | #EFEFF1 |
| `step_line` | #1E1E1F | #121213 | #F3F3F4 |
| `beat_line` | #272728 | #1B1B1C | #E8E8E9 |
| `bar_line` | #343435 | #282829 | #D6D6D7 |
| `chosen_note` | #FAFAFB | #FAFAFB | #101012 |
| `playhead` | #DCDCDD | #DADADB | #333335 |
| `recording` | #D67066 | #D67066 | #B33832 |
| `chosen_row` | #29292A | #1A1A1B | #EBEBEC |
| `white_key` | #EDEDEF | #EDEDEF | #FFFFFF |
| `black_key` | #1C1C1E | #0D0D0E | #28282A |
| `shadow`, how dark the black is | 45% | 60% | 16% |
| `track_note`, softest: part of `track` | 0.54 | 0.54 | 0.89 |
| `track_note`, loudest: part of `track` | 0.88 | 0.88 | 0.93 |
| `chosen_note_at`, least part of the colour | 0.80 | 0.80 | 0.95 |
| `track(0)` | #CF8A7E | #CF8A7E | #693609 |
| `track(1)` | #89D3B3 | #89D3B3 | #06726E |
| `track(2)` | #A792CD | #A792CD | #5D325F |
| `track(3)` | #E3B980 | #E3B980 | #6F641D |
| `track(4)` | #54ADBD | #54ADBD | #004B6B |
| `track(5)` | #EBAACE | #EBAACE | #8E4C57 |
| `track(6)` | #97A767 | #97A767 | #215124 |
| `track(7)` | #9BC4F9 | #9BC4F9 | #595D96 |
| `clip(0)` | #563E3A | #4E3632 | #DACDC2 |
| `clip(1)` | #3E584D | #354F45 | #C1DCDB |
| `clip(2)` | #484156 | #40384E | #D7CCD7 |
| `clip(3)` | #5D4E3B | #554633 | #DBD8C7 |
| `clip(4)` | #2B4A50 | #234248 | #BFD2DA |
| `clip(5)` | #604956 | #57414E | #E3D2D5 |
| `clip(6)` | #434832 | #3A402A | #C8D4C8 |
| `clip(7)` | #445265 | #3B4A5D | #D6D7E5 |

`clip` is a soft tint of `track`, for the large blocks beside the list of tracks. It mixes the
ordinary values of `track` and `panel`: 35% track in Charcoal and Black, and 25% in Light. The
stripe beside a track's name keeps the full `track` colour. A muted track's block is `clip` at
50% opacity. In Light it also has a line 1 point thick just inside its edge, in the `track`
colour at 70% opacity, because the tint alone is too faint on white.

Notes have their track's colour. `track_note` mixes `track` with `panel`, and the softer the
note, the more `panel` it has. The loudest still has a little, because some tracks would
otherwise look too much like chosen notes.

`faint_track_note` is for the outline that shows where a click adds a note, and for the notes that
a drag would change. It is `track` at 35% opacity in Charcoal and Black, and 65% in Light.

In Light, each white piano key also has a line 1 point thick just inside its edge, in the
`field_edge` colour, because the window is nearly as light as the keys. A key that is lit
while it plays has no line. Charcoal and Black have none.

`lit_row` is behind the row of a note that is being played. In Light it is a clear pale blue,
because a greyer one would hide the softest notes. `track_note` keeps 0.89 of the colour in Light
for the same reason.
