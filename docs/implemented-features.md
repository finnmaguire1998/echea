# What you can do today

Everything listed here is in the app now, on macOS. For what is planned, see [Features](features.md).

**Adding to this page:** when a change lets people do something new, add one line under the right heading in the same pull request. List only what has been merged.

In the shortcuts, ⌘ is Command, ⇧ is Shift, ⌥ is Option and ⌫ is Delete.

## Songs and files

- A starter loop is ready to play the first time you open the app. "Start empty" clears it.
- Make a new song (⌘N), open one (⌘O), save it (⌘S) or save it under another name (⇧⌘S).
- File, then "Open Recent", or typing a song's name in Find, opens one of the last ten songs you opened or saved. "Clear this list" empties the list and touches no song.
- A song is saved as a folder ending in `.echea`.
- "Use this song for new songs", in the song menu, the File menu or Find, keeps a copy of the song and its sounds. New then starts from that copy, until you choose "Start new songs blank again".
- Every edit is written to disk at once, even in a song you have never saved. After a crash, the app offers to restore your changes.
- The app asks before you lose unsaved changes, whether you close the window, quit or open another song.
- "Second copy…", in the File menu, the song menu or Find, takes another disk or folder. Each save then also writes the song there, with its sounds and earlier saves, without making you wait. If the disk is not there, the copy follows when it is back. A copy that you open says where the first one is, and saving it asks for a new place.
- Each save that changes something keeps the song as it was before, up to 10 times. "Earlier saves", in the song menu or in Find, lists them by date and time. The one you choose opens as an unsaved song, with its sounds.
- If part of a project is damaged, the app says what could not be used and leaves the damaged project as it was.
- Undo (⌘Z) and redo (⇧⌘Z) your edits.
- Instruments, effects and sounds that your version does not have are kept in the song.

## Sound output

- See which speakers or headphones the sound plays on, at the right of the status line, and choose others, also while the song plays.
- "Same as the Mac" follows the output in System Settings. A chosen output is remembered. While it is unplugged the Mac's is used, and the sound goes back to it once it returns and nothing is playing.
- Unplugging the output in use stops the song.
- Choose how steady the sound is in the same list: Quickest (128 samples), Normal (256), Steady (512) or Steadiest (1024), each with the delay it adds. The choice is remembered on this Mac. A device that cannot use a size shows the one it uses.
- If the sound breaks up several times, the app says so and suggests a steadier setting, once each time it is open.

## Sounds in a song

- "Sounds in this song…", in the File menu or Find, lists each sound file and recorded instrument once, with its length and the tracks and pads that play it. Anything missing is at the top.
- A sound of your own can have a source and a licence typed beside it, which are saved with the song. A recorded instrument shows its pack and the pack's licence, or "Not known".
- Click a sound to go to its track or pad, and "Copy as text" to paste the whole list somewhere else.

## MIDI files

- Drop a `.mid` file on the song, or choose "Import MIDI file…". One part becomes a clip. Several parts become named tracks, with channel 10 on a drum track. An empty song takes the file's tempo.
- "Save clip as MIDI file…" and "Save song as MIDI file…" write the notes as they are heard. Pedal and wheel movements are left out.
- A file that cannot be used, or would need more than 16 tracks, leaves the song as it was, and the app says why.

## Export

- Export the whole song as a stereo WAV file, 24-bit at 48 kHz (⌘E).
- The small menu beside Export writes only the loop, or from one bar to another, and can let the last sounds fade. In a small window its choices are in the song’s menu.
- "Export again", in the File menu and Find, repeats the last export in the same folder with the next number on its name. Nothing is replaced.
- The Mac does not go to sleep by itself during an export, a recording or a pack download. While recording, the screen stays on too.
- The file includes the end of each sound and echo as it fades.
- You can keep working while it exports, see how far it has got, and cancel it.
- Fill in "Song details…" in the File menu with a title, artist, album, year and cover picture, and exported files carry them.
- Hold ⌘ and ⌥ and drag a part off the timeline, or a track by its name, into a folder or another app to make a sound file of just that. Or right-click it and choose "Export as a sound file…".
- Afterwards it says how loud the file is, in LUFS as streaming services measure it, and its highest peak.
- After an export, Share beside the message, or "Share last export…" in the File menu, opens SoundCloud's upload page with the file ready to drag on, offers the Mac's own ways to send it, or shows it in Finder.
- Before an export, a short list names what may be wrong: a missing sound, a level over 0 dB when last played, a solo, muted tracks or drum pads, effects that are off or cannot be played, empty bars at the start and sound after the loop. Press a line to go there, or "Export anyway". It stays away when there is nothing to say, and a song can be told not to mention muted tracks. "Check the song" in Find opens it at any time.

## Playing the song

- Play and stop with Space or the play button.
- Carry on from where the song last stopped with ⇧Space.
- Stop all sound with ⌘., or find "Stop all sound" by typing "stop" or "panic". Everything fades within 50 ms: the song, echoes, reverbs, the click, held notes and sounds you are trying. A key that is still down stays silent until you press it again. Nothing in the song changes. Stop leaves echoes to ring out, as before.
- Playback starts at the cursor, or at bar 1 if there is nothing to play from there.
- Set the tempo from 20 to 300 beats a minute, by dragging the number, using the arrow keys or typing.
- Turn a metronome on and off, make its clicks quieter or up to twice as loud, or hear them only while you record.
- Have the metronome click on halves, thirds or quarters of a beat, and choose which beats are strong, ordinary or silent.
- Play the song at 90%, 75% or half speed, from the next beat, without changing its tempo. What you record fits the song at full speed, and an export is always at full speed. Not for songs with sound files on a track.
- See the current bar, beat and step in the top bar, with the time in minutes and seconds beside it where the window has room. Point at the position to see how long the song is.
- Go to a place: click the position, or find "Go to a bar", and type a bar such as 17 or 17.3.2, or a time such as 1:05. While the song plays it carries on from there, and Escape leaves it where it was.
- Give the whole song a swing from the menu beside the metronome: straight, or light, medium, strong and triplet for 1/16 or 1/8 notes. It changes when notes are heard and not where they are written, and what you record is heard back as you played it.
- Turn the loop on and off (⌘L), or put it around the chosen clip (⇧⌘L).
- Move the loop along by its own length, make it twice or half as long, and set where it starts and ends at the playing place or the cursor, from Find or shortcuts of your own.
- While the song plays, you can see which notes, drum hits and clips you hear: the rest dim a little.
- See how loud each track is: the coloured line beside it follows its level, and its clips keep a soft shape of the loud and quiet parts.

## Tracks

- Have up to 16 synth and drum tracks, each with its own colour. A new track comes with an empty two-bar clip.
- Fold a track's row, or make it tall enough to follow the tune in its clips, with the small arrow in the row. Hold Option to do it to every track. The heights are remembered with each song on this Mac, and are not an edit.
- Rename, duplicate, move up, move down or delete a track. A duplicate has the same instrument, settings, effects, volume, pan and clips.
- Duplicate a track without clips: the same sound, effects and mix, with one empty clip, and not muted.
- Lock a track or a clip, from its right-click menu or from Find. It still plays, but cannot be moved, edited, deleted or recorded over until it is unlocked.
- Mute a track.
- Set each track's volume. Double-click the slider to go back to 0 dB.
- See tracks and cards slide to their places when you add, move or remove one, and watch the Instruments panel slide in and out.
- When you choose another sound or setting, watch the dials turn and the pictures bend to it, so you see what makes it different.
- See every sound in the Instruments panel. Click one to put it on the chosen track, or drag it below the tracks to make a new track.
- A click, or Up and Down, tries a sound on the chosen track. Return keeps it, as one step to undo, and Escape brings back the first one, with your changes to it. Carrying on with anything else keeps it too.
- Each sound says in two words what it is like, such as "Warm, mellow", and search understands those words and a few more, such as "piano" or "kick".
- Fold the groups of sounds you don't need. While you scroll, the name of the group you are in stays at the top.
- When a search finds something only in the other tab, a button takes you there.
- Hear what any sound in the panel can do with its play button (▸), without putting it on a track. It plays two bars at the song's tempo: a beat for drums, a riff for a bass, two slow chords for pads, strings, brass and effects, and an arpeggio and a chord for the rest. Click ‖ to pause, and ▸ to carry on from the next note. Escape stops it.
- Right-click a sound, or press Shift and Return, to hear it, use it on the chosen track or add it as a new track.
- Choose the sound that new synth tracks start with, from a sound's menu. A tick marks it, and "Use the usual sound again" goes back. If the sound has gone, such as with a removed pack, a new track has the usual one and a message says why.
- Keep a search you use often. It becomes a row above the list, which you can rename, move and remove. Kept searches are remembered on this Mac.
- Choose instruments or your files on the rail at the left edge. Click the lit button, or the arrow in the panel, to put the panel away, and drag the panel's edge to make it wider or thinner, or right out of the way.
- Give a track another instrument, and keep its notes, effects and volume. An empty track can also change to drums, or back. One with notes stays a drum track, or stays another instrument.
- Add the folders where you keep sounds to the panel's Files section, and find a file by typing a few letters (⌘F). Return puts it in the song at the cursor, ＋ puts it on a new track, and you can drag it onto the timeline. Right-click it for "Play it with notes".
- Click a file in the Files section, or move to it with the arrows, to hear it before you use it, at a volume of its own.
- A strip below the list shows the chosen file's name, length, a picture of its sound and what Return will do. Click the picture or ▸ to hear it, or ■ to stop.
- With "Start in time with the song" on in the strip's menu, files start on the next bar, and a loop with its tempo in its name follows the song's tempo. The strip says how its pitch changes. The same menu plays files through the chosen track's effects.
- A sound file's own tempo, loop points and the note it was recorded at are used when it says them. The file's tempo wins over its name if it makes a whole number of bars.
- The strip says the key of a loop, from the file or its name, and how it fits the song's key. With "Fit the song's key" ticked in the strip's menu, a loop is moved by the shortest way when it is used, and heard that way while it is not following the tempo. If a loop does not say its key, choose it in the same menu. If the song's key changes, the loop's card offers to move it.
- Files are listed without ".wav" and the like, unless two differ only in that. Rest the pointer on one to see its full path.

## Mixer

- Balance every track in one place, with a strip for each and one for the whole song.
- Set each track's volume and how far left or right it is, and mute it. Double-click a volume or pan to put it back.
- Each strip lists its track's effects. Press a dot to turn one off or on, or a name to open its card. Drag a name to change the order or to move it to another track (Option copies it), and add one with "+". With the keyboard, ⌘ and an arrow moves the chosen name. In a low window the list is one line with a menu.
- Solo one track or several to hear only those. Solo is for listening: it is not saved or exported.
- Option-click Solo to hear one track alone, and again to bring back what was soloed before. On a drum pad it silences the other pads of the kit. Option-click Mute mutes all the others in the same way.
- Clear every solo or mute at once, with the buttons above the strips and above the tracks.
- See every effect in the song on one page with All effects. Switch them off, open them, search them, group them by kind, drag them into another order, or choose several and delete them.
- Watch a level meter on each strip. The highest level of the song turns red when it is too loud, until you clear it or press Play.

## Score

- Watch the song's notes drift by as thin lines in their tracks' colours, in a calm view to leave open while you listen. Each line firms up as its note sounds, then fades slowly.
- The width is always 10 seconds of music, so a fast song does not rush past.
- It rests where it is when you stop. Drums and sound files are not drawn.

## Timeline

- Put a sound file on the timeline: drag it there, or choose "Sound file…" from "+ Add track". A label says where it will land before you let go.
- A clip of sound shows its waveform. Move it, also to another sound track, copy it and delete it. The Wave tab shows it in full.
- If a clip's file is missing or damaged, the clip keeps its place, and "Find file…" brings it back.
- See the whole song at a glance, with bar numbers, clips and a moving playhead.
- Click to place the cursor. Click a clip to choose it, and double-click it to open its notes.
- Drag the loop, or either of its ends. Hold ⌘ to ignore the grid.
- Scroll, pinch to zoom, or show the whole song (⌘9).
- Move around with the keyboard: arrows, Home, End and Enter.
- In a small window, the song shrinks to one track, with a menu to choose which.
- Double-click an empty place to add a clip. Move, trim, repeat or delete clips by mouse or keyboard.
- Choose several clips and move them together, or copy, cut, paste and duplicate them. Split a clip at the cursor (⌘T).

## Words

- Type or paste the words of a song in the Words panel, found with Find. Each line of text is a line of the song, and they are saved with it, with undo.
- While the song plays, ⌘Return starts the caret's line at that bar and goes to the next. Click the number beside a line to type its bar.
- The present line shows large, with the next two in grey, beside the typing or over the whole window with the bar and the record light.

## Piano roll

- Add a note with a double-click, or with a single click while Draw is on (⌘B).
- Move a note by dragging it, or change its length by dragging an edge.
- With Draw on, hold ⌥ and drag to paint a run of notes or drum hits, one on each step of the grid.
- Drag, stretch, paste or add a note past the end of a part and the part grows to hold it, in whole bars, as one step to undo. It stops where the next part begins, and a part that repeats keeps its length. Scroll or zoom out past the end to see the next bar.
- Right-click a note or a drum hit to cut, copy, duplicate or delete it. A note can also be cut in two there, joined, moved by an octave, quantised or reshaped.
- Cut a note in two where the pointer is with an Option right-click.
- Choose several notes by dragging a box across empty space, or with ⇧ and a click.
- Choose all (⌘A), cut (⌘X), copy (⌘C), paste (⌘V), duplicate (⌘D) or delete (⌫).
- Hold ⌥ while dragging to move copies.
- "Rows: Used" shows only the pitches that have a note in the part, with "Add a row above" and "Add a row below". A part with no notes shows one octave from C3. Drum tracks always show every drum. In a small window, this is in "More".
- On a synth or sampled track, "Steps" gives a box for each step and pitch: click to add or remove a note one step long. A longer note shows at its full length, and steps leave it as it is. In a small window, this is in "More".
- Switch notes off (⇧⌘D) to leave them out of what you hear and export, without deleting them. They show faint and hollow, and the same again switches them back on. A click on the hollow box of a drum step does that too.
- Move the chosen notes with the arrow keys: left and right by a grid step, up and down by a semitone, or by an octave with ⇧. ⇧ with left or right changes their length, and ⌘ with left or right moves them finely.
- Turn on "Pitch from keys" in the More menu, choose notes and play a key to give them that pitch. The other chosen notes move by the same distance, and keep to the song's key when "Keep notes in key" is on. ⇧⌥ with ← or → chooses the note before or after.
- Choose two or more notes that start at different times and a thin bar shows above them. Drag a handle at either end to make the phrase longer or shorter, with the spacing kept, by grid steps or freely with ⌘. The status line says the new size, such as 150%. "Stretch longer" and "Stretch shorter" in Find and the menu do it a grid step at a time.
- Choose how long a clip is from the length menu: 1 to 16 bars, or "Other…" to type it. You can also drag the side of the note grid, or the flag above the notes.
- Double a clip from the same menu, which copies its notes into the new half.
- A long clip stays wholly in view after its length changes.
- Set the grid: 1 bar, 1/2, 1/4, 1/8, 1/16, 1/32 or 1/64, triplets and dotted lengths of 1/4, 1/8 and 1/16, or five or seven steps in a beat.
- Choose "Automatic" or "Automatic triplets" in the Grid menu and the grid size follows the zoom. "Finer grid" and "Coarser grid" in Find step one size at a time.
- Give the song a key and scale from the Key menu in the top bar. Rows that fit it are lighter, and notes are named for it. A clip can have a key of its own.
- Tick "Move notes with the key" in the Key menu, and choosing another note or scale moves the notes of every synth and sampled part with it, as one step to undo. Drums stay where they are.
- "Keep notes in key" makes new and dragged notes land on the key, and "Show only the key's notes" hides the other rows. "Move to the key" mends notes that are outside it. Reshape then counts in steps of the key too.
- "Find the key from my notes", in the Key menu and in Find, offers up to three major and minor keys, each saying how many notes fall outside it. Drum tracks are left out, and longer notes count for more.
- "Place whole chords", in "More" beside the notes: one click adds a chord that fits the key, with three to five notes, turned upside down or spread if you like. A row along the top lets you hear the key's chords before placing one.
- Chords whose notes start together are named above them. Click a name to change the chord's type, inversion or spread.
- A thin line marks low notes that sit so close together that they can sound muddy, in one clip or on two synth tracks. Resting the pointer on one says which note it is close to, and "Open up low notes" moves the upper one up an octave. The marks can be hidden.
- Turn Snap on or off, or hold ⌘ while dragging to ignore the grid.
- Quantise notes, which moves them on to the grid (⌘U).
- Or give a clip a Timing: 50%, 75% or 100% of the way to the grid, or as played. Your notes stay where you played them, thin lines show where you hear them, and you can change it at any time.
- Change how loud notes are with the bars under the grid, or with ⌘↑ and ⌘↓.
- See and draw what the pedal and the wheels do under the grid. While the notes have nearly all the window, a menu chooses loudness, pedal, bend or wheel.
- The same menu has "Swell", where you draw how loud the track is from silent to its full level, and "Pressure" once something is in it. Before that, "Show pressure" in Find brings it up. Drum tracks have loudness and swells. Where there is no room for the menu, Find has every lane.
- With the pedal or a wheel showing, choose "Edit the lane with keys" from Find or the menu. ← and → move the chosen stretch, ⇧ with them changes where it ends and ⌥⇧ where it starts. ⌥ with ← or → goes to the empty place beside it and then to the next one, and on an empty place ← and → move along. Enter adds one there. ↑ and ↓ change a wheel's value a little and Page Up and Page Down a lot. On the pedal Enter removes one. On a wheel it goes inside the movement, where ← and → pick one step of it to change. Delete removes it, and Escape goes back.
- Zoom (⌘] and ⌘[, or pinch), show the whole clip (⌘9), or give the notes nearly all the window.
- Reshape the chosen notes with tools you can adjust while the song plays: line up, change lengths, loosen, change speed, play backwards or turn upside down.
- Also strum chords, bend time, shape loudness, turn a chord into a pattern, split and join notes, add grace notes, fill gaps and swap notes round.
- Write a new melody in the part's key, on an empty part or over the chosen notes. Set how high and low, how short and long, how loud and how full it is, and press Dice for another.
- On a drum track, Spread writes one drum's hits as evenly as the grid allows (1 to 32 hits over 2 to 32 steps, which you can turn), even on an empty clip.
- Vary makes another version of a beat. Hits on the main beats stay where they are, How much goes from a little to a lot, and Dice gives another.
- Fill makes the last beat or bar of a drum part busier, with new hits that grow louder. Dice gives another fill, and with hits chosen only their drums are filled.
- Add a second note above or below each one, up to two octaves away, at a loudness of its own. In a part with a key, it counts in steps of the key.
- Make notes slide into the next one, or wobble their pitch, brightness or loudness, note by note. Clear movements takes it off.
- Hear a note as you add or move it, for as long as you hold it.
- Choose notes that are alike with "Choose…": by note name or drum, loudness, length, every 2nd to 8th one, or where they fall in the bar, and turn the choice round. A click on a row's name chooses the whole row.
- Show the notes of other tracks faintly behind the ones you are writing, and click one to go to its clip. Drums are left out.
- Play only the chosen notes.
- Write and edit notes with the keyboard alone: arrows to move around, Enter to add or remove, ⇧ and arrows to choose several.
- See the chosen note's start, length, pitch and loudness above the notes, and type new ones. With several notes, "+3" or "-10" moves them all.
- "Tidy up notes…" shows double hits and very short, soft notes, and removes the ones you leave ticked.

## Drum steps

- On a drum track, click boxes to build a beat, one box for each step of the grid.
- Drag along a row to add or remove several hits.
- Drag a hit up or down to change how loud it is.
- Switch between steps and the piano roll at any time. The hits stay the same.
- Right-click a drum's name to move its row earlier or later, to fill it every 2, 4 or 8 steps, or to clear it. ⇧F10 opens the same menu.

## Playing and recording

- "Play in key", in the Key menu: letters, the on-screen keys and a music keyboard play only the notes of the song's key, and what is recorded is what you heard.
- "One key plays a chord": every key plays a chord of the key, named on the on-screen keys, with three to five notes, spread out or moving smoothly from one to the next. "Show what fits next" marks the keys of the chords that often follow.
- Play notes with the letters on your computer keyboard. Z and X change the octave, and 5 and 6 play more softly or harder.
- Show on-screen keys and click them to play (⇧⌘K).
- Click low on an on-screen key or drum pad to play loudly and high to play softly, or switch that off with **Loudness from where I click**.
- Connect knobs that turn without end, which move a dial one step for each click, and choose their kind in the dial's menu.
- Connect a keyboard's buttons to Play, Record and Loop, and see, change or remove every link in **Connected knobs and buttons**.
- The status line names the chord you are playing, such as "A minor 7 (Am7)" or "C major over E (C/E)", from the computer's keys, the on-screen keys or a MIDI keyboard. Two notes are named by the gap between them. "Stop naming the chords you play" in Find turns it off.
- On a drum track, the keys become sixteen pads, played with 1234, QWER, ASDF and ZXCV.
- Plug in a MIDI keyboard and play. It can be connected while the app is running, and notes respond to how hard you press.
- Say how a keyboard's touch becomes loudness, under **MIDI keyboard** in the More menu: As played, Light touch, Heavy touch or Always the same. The app remembers the choice, and a recorded note keeps the loudness you heard.
- Move a dial or slider with a knob on your keyboard: right-click it, choose **Connect a knob**, then turn a knob. A small dot marks it. The dial moves once the knob passes its value, so it never jumps, and one turn is one step to undo. A knob on a synth's control follows the synth track you choose. **Disconnect knob** removes the link. Links are remembered on this computer. The pedal and the modulation wheel cannot be connected.
- Rest the pointer on a dial, slider, fader or the tempo and scroll to turn it. Fingers or a wheel moving up turn it up, Shift makes the steps finer, and scrolling again within a second is the same step to undo. A panel that was already scrolling carries on past the dials. **Scrolling turns dials** in the View menu switches it off.
- Right-click a dial or slider to **Copy** its exact value, **Paste** it on another, or put it **Back to the usual value**. ⌘C and ⌘V do the same for the dial you last used. A value from another app can be pasted, with or without its unit.
- Choose **Played by…** in a track's menu to give it a keyboard of its own, or one of a keyboard's channels. It then plays that track whichever is chosen, so two people can play and record two sounds at once. The choice is remembered on this computer.
- Record what you play (⌘R). With the loop on, each time round adds to what is there. Recording where there is no clip adds one.
- Choose beside Record to record 1, 2, 4 or 8 bars. It starts on the next bar line or after the count-in, counts down the bars, stops by itself and loops them. One undo takes it back.
- Choose "Start when I play" beside the metronome, press Record, and the song waits. Your first note starts it and lands on the cursor. With a set number of bars to record, it lands at the start of the cursor's bar.
- While the song plays, press Rub out and hold a key or pad to remove its notes as the playhead passes them. In a narrow window it is in the menu beside Record.
- Hear a bar of clicks before a recording starts, or two, or none. The top bar counts the beats that are left. A note played just before the first beat is put on it.
- Play with a sustain pedal and with pitch and modulation wheels. What they do is recorded with the notes and saved in the song.
- Press harder on a key you hold, if your keyboard sends pressure, and the synth adds a little vibrato. "Pressure changes", on the synth's "Each note" card, makes that brightness, loudness or nothing instead, and sets how much. Recorded instruments add vibrato to sounds that hold. Keyboards that send the pressure of each key change only that key's note. It is recorded with the notes.
- Swell a synth, sampled or drum track with an expression or volume pedal (MIDI controls 11 and 7), from silent to its full level and before its effects. It is recorded with the notes, and the volume slider does not move. The sound stays where the pedal was left until the pedal moves again, and each song starts at full.
- Keep what you just played while Record was off, with the Keep button or ⇧⌘R. Press it again for what you played before that. Undo takes it back.

## Synth

- Two waves (sine, triangle, saw or square) and how each note starts and ends. Turn the second wave off for a single one.
- Add a third and a fourth wave, such as a deep one and a bright one. Turn either off to compare, or remove it.
- Add a panel when you want one: Movement, Filter, Spread or Slide. Turn it off to compare, or remove it.
- Send both waves through Movement and the Filter, or only one of them, such as a filtered wave above a deep and steady one. The map shows which wave goes where. With three or four waves, choose any of them.
- The Filter shows what it keeps, where it goes during each note, and a slow sweep, in three tabs. Each has a picture that you can drag.
- While it plays, the Filter's picture shows the sound behind the curve: grey for what goes in, and the track's colour for what comes out. A thin line and a small dot show where the newest note is.
- See what moves a sound. A faint second hand on Cutoff, Tuning and Fine tuning shows where each is now, and a dot goes along the picture of the note as it starts, holds and ends.
- See the wave that the synth makes now, in the top line of its card. It changes shape as you turn a dial.
- A map above the cards shows the way the sound takes, from the waves to the speakers. Press a name to go to its card.
- "Plain waves" starts a sound of your own from two waves alone.
- Play many notes at once, or one note at a time with glide (add Slide).
- 124 ready-made sounds: basses, keys, organs, leads, pads, strings, brass, plucks, bells and effects, 22 of them in the character of classic synthesisers. Step through them, or use "Put back" to undo your changes to one.
- Pictures of each wave and of a note's shape, with points you can drag.

## Recorded instruments

- "More instruments…", at the end of the Instruments list and in Find, opens a window with packs: an orchestra, pianos and organs, guitars and basses, sounds in the character of classic synthesisers, and textures.
- A Textures pack has breathy and grainy sounds and layers without a clear note, such as rain and crackle, in a Textures group of their own. Its moving pads are in Pad. "texture", "ambient" and "rain" find the group.
- "Open a pack…", or dropping a pack file on the window, adds its instruments at once. "Remove" asks first.
- "Get" downloads a pack inside the app and can be cancelled. It does not work yet, because the packs are not public.
- The instruments join the groups of the list, and Find. A song keeps its own copy of what it uses, so it sounds the same without the pack.
- Nothing is fetched until the window is opened.

## Instrument maker

A second app beside Echea. Its name is a working one.

- Drop recordings or folders on its window, and each is placed on the key that it was played at, as loud or soft.
- See them in a list and on a map above a piano, and play them with the mouse, the computer's letters or a MIDI keyboard.
- Add and remove recordings, with undo and redo.
- Fix what was found: move a recording to another key, move it between soft and loud, and tune it or make it louder.
- Drag the edges of a recording's picture to cut off silence at its start and end.
- Even out the loudness of all the loud recordings, and of all the soft ones.
- The unfinished instrument is there when the app opens again. Your own files are never changed.
- "Add to Echea" puts it in the Instruments list under the group you pick. Press it again after a change to update it.
- Open any instrument you made to change it, or take it out of Echea.

## Mastering app

A second app beside Echea, which finishes songs. Its name is a working one.

- Drop sound files or folders on its window, up to 30 songs in a release. Your files are never changed.
- Each song is brought to the same loudness: choose Gentle, Balanced or Loud.
- See each song before and after, play it, click to move, and press B to compare the original with the finished sound. "Equally loud" makes the comparison fair.
- Reorder and remove songs, with undo and redo. The release is kept as you go, and the last ten can be opened again.
- It cannot export songs yet.

## Your own sounds

- Drag a sound file onto the track names, or choose "Sound file played by notes…" from "+ Add track", and play it from the keyboard.
- The sound is saved with the song and included in an export. Its card has Replace and eight controls.
- A picture of the sound shows which part plays. Drag its start and end, and the edges of its loop when Play is on Hold and Loop is on. Hold Shift for finer moves, or use the arrow keys.
- Pinch to zoom in, as far as single samples. Let go of an edge to hear the sound.
- A sound on a drum pad has the same picture.

## Drum kit

- Six drums: kick, snare, clap, closed hat, open hat and tom. A closed hat cuts off the open one.
- Sixteen ready-made kits.
- For each drum, set its level, pitch, length, attack, tone, dirt and one control of its own.
- Press a pad to hear a drum and see its controls.
- A picture of each drum's sound, with points you can drag.

## Drum pads

- A new drum track has sixteen pads, with a drum on six of them. Add more drums to the empty ones, and use the arrows to reach further pads.
- Twelve drums to choose from: the six of the drum kit, and a rim, shaker, cowbell, crash, ride and hand drum. Each has a control of its own, such as how metallic the crash is.
- Give each pad its own effects, volume and pan. Mute it, or hear it alone.
- Choose which pads cut a pad off, as a closed hat does to an open one.
- Drag a pad to move it, or to swap it with another. Its notes go with it. From the keyboard, hold ⌥ and press an arrow, or find "Move the pad".
- Right-click a pad to rename it, change its colour or remove it. Find also changes the colour of the chosen pad.
- Move a pad, with its notes, to a new track of its own, from its menu or from Find. Or copy it there, which keeps the old pad muted.
- Change several pads at once: hold Shift or ⌘ and click them. Level, pan and the sound controls they all have move each pad from where it was. Mute, solo, colour, remove and dragging change all of them.
- Copy a pad and paste it on another, in the same song or another, with its sound, settings and effects. Use its menu, ⌘C and ⌘V, or hold ⌥ as you drag it.
- Change the whole kit with three dials above the pads: Pitch, Length and Punch. Each pad keeps its own settings.
- Pads light up as they play.
- Turn an older song's drum kit into pads.

## Your own sounds on drum pads

- Drop a sound file on an empty pad to play it there, or on a pad with a sound to replace that sound. The pad keeps its effects, volume, pan and notes.
- Drop several files on a pad, and they fill the empty pads from there on. Drop them beside the pads, and they fill the first empty ones.
- Or choose "Sound file…" on an empty pad, or "Replace" on one with a sound.
- When you drop a closed hat and there is an open one, the app offers to let it cut off the open one.

## Effects

- Add up to 8 effects to a track. Turn them off, reorder them (drag a card by its name) or remove them.
- A song can have 128 echoes and reverbs in all. A file with more opens and keeps them, but only the first 128 are heard.
- Duplicate an effect with the same settings, from its "⋯" menu or by searching for it.
- Right-click an effect's card to turn it off or on, duplicate it, copy it, move it or remove it.
- Hear only what an effect changes, with "Hear the change" in its "⋯" menu. It is only for listening, so it is never saved or exported.
- Drag an effect's card on to another track in the list to move it there, or hold Option to copy it. It keeps every setting.
- "Copy" and "Copy all effects" are on an effect's menu. "Paste effect" adds them after the other effects of a track: it is in "+ Effect" and in the box that finds actions. Command C and Command V do the same while an effect's card has the keyboard.
- **Echo:** time in note lengths, number of repeats, amount, tone and side to side, with a picture of the repeats.
- Hold an echo to keep it going round without fading, and play over it. Give the right side a time of its own, let the pitch of the repeats waver with Wow, or Nudge them a little before or after the beat.
- Turn up **Make way** on an Echo or a Reverb, and it steps back by up to 24 dB while the sound plays, then rises in the gaps. Return sets how quickly, from 50 ms to 1 second. The picture dims while the effect is held down.
- **Filter:** one large picture to drag from anywhere, three icons for cutting highs, cutting lows or keeping the middle, and dials for cutoff and resonance. A sentence says what it is doing. Its ready-made settings and "Put everything back" are in the ⋯ menu. While sound plays, it shows behind the curve, before and after the filter. Point at the picture to read the note there, such as "A2, 110 Hz".
- Tab reaches the points of every picture, and the arrow keys move them.
- **Tone:** turn the low, middle and high parts up or down, and cut rumble.
- **Reverb:** puts a sound in a room, from small to very large. Set how long it lasts, how bright and wide it is, and how long it waits, also as a length of note. Drag the points on its picture.
- **Crush:** makes a sound crunchy, as early digital samplers did. Set how often it is sampled, how many steps of loudness it has and how uneven its timing is, soften the top, and mix it with the original.
- **Drive:** makes a sound warmer, fuller or ragged. Choose Warm, Strong or Fuzz, how hard to push it, how dark or bright it is, and how much of it you hear. It can leave the bass clean, and pushing harder does not by itself make it much louder. Turn up Growl to feed the sound back into itself, until it snarls and rings. Drive and Tone change the growl.
- **Utility:** level, width and keeping the bass in the middle. Flip turns the waveform upside down, on both sides or on one, for two recordings that sound thin together.
- **Limiter:** makes a sound louder while no peak passes a ceiling. Its picture shows the last four seconds, the ceiling and what is being held back. Drag up or down on it to move the ceiling.
- **Compressor:** evens out loud and quiet moments. Its picture shows the last four seconds and what is being turned down. Drag up or down on it to set where it starts, press Listen to hear only what sets it off, and Match loudness to compare it at the same volume.
- **Equaliser:** draw how loud each part of a sound is, from the lowest to the highest. Double-click the picture to add a point, up to eight, and drag it. Scroll over a point to make it wider or narrower. Each point has one of six types, and a sentence says what it does. Press Listen to hear only the part that the chosen point is about.
- **Soften S:** calms sharp S and T sounds in a voice, only while they last. Its picture marks each sharp moment of the last two seconds. Set how far to turn them down, where the sharp sounds start and how sharp a sound must be, and press "Hear what goes" to hear only what is taken away.
- **Cloud:** scatters the last moments of a sound into many tiny pieces, for soft pads and broken textures. Set how long the pieces are, how far back they come from, how many there are, how many play an octave away or backwards, and how wide they spread. Its picture shows the last two seconds, with the pieces as they play.
- **Halo:** a long reverb whose tail climbs, or sinks, in octaves. Set how long it lasts, how much of it climbs, how bright it is, and where the bass stays out of it. Its picture shows the tail with a layer for each octave.
- **Smear:** draws the hard start of every sound out into a short wash, and leaves the pitch alone. Set how far it spreads, how it drifts, how bright and how wide it is. Its picture shows one hit, before and after.
- **Arpeggiator:** hold a chord on a synth track and hear its notes one after another, in time with the song. It works on keys that you play and on notes in the song. Choose the order (up, down, up and down, or as played), the speed, how many octaves it covers, how long each note is, and whether it keeps going after you let go. Add it from "+ Add panel". Its card comes before the synth, with a picture of the order. While it keeps going, add or take away single notes with Shift and a key, or with the sustain pedal held on a MIDI keyboard. Start from another note of the order, play each note up to eight times, and let each round fade.
- Start from ready-made settings for each effect.
- See a level meter on each card of the Sound tab.

## Dials and controls

- Drag a dial up or right to turn it up. Hold ⇧ for finer changes.
- Double-click a dial to put it back to its usual value.
- Rest the pointer on a control to see what it does and its shortcut.
- The same box gives the name that producers usually use where ours is plainer, such as "Also called feedback". Find knows "envelope", "ADSR", "LFO", "oscillator" and "portamento" too.
- Right-click a clip, a track or an empty place in the song for a menu of what can be done there. On a Mac, Control-click does the same.
- See what you can do before you press: the pointer becomes a hand, a drag arrow, a text cursor or a crosshair over what takes it.
- Switch between Notes, Sound, Mixer and Score with ⌘1, ⌘2, ⌘3 and ⌘4.

## Finding things and shortcuts

- Press ⌘K to search for any action, sound, track or effect. Those used lately come first.
- Choose your own shortcuts in the same box, and put them all back if you like.
- Hold ⌘ for a second to see the shortcuts for where you are. Turn this off in the Help menu or from Find.
- Send feedback is built but hidden until there is an address to send it to. Then Help and Find offer it: it opens a ready-filled email in your own email app, and shows exactly what will be sent.
- The first time the app opens, it offers a tour of about three minutes that outlines the window one part at a time. Choose "Show me around" in Help or Find to see it again.

## Window and appearance

- What an edit changed glides or fades into place, so you can follow it, and so does the view when it fits the song. With "Reduce motion" on in System Settings, nothing slides.
- Three themes: Charcoal, Black and Light, chosen from View in the Mac's menu bar or from Find.
- "Match the Mac", beside the themes, turns the app light and dark with the Mac. In the dark it uses Charcoal or Black, whichever you used last.
- The usual File, Edit, View, Window and Help menus in the Mac's menu bar, with their shortcuts.
- "About Echea", in the Echea menu, says which version and build you have, what the app is and its licence, with links to the website, the source code and the licences of the libraries inside it.
- Drag the line above the Notes and Sound tabs to share out the height.
- Open Notes, Sound and the Mixer in windows of their own, beside the song or on other screens, in any mix. Close one, or press ⌘W there, to put it back in its tab.
- With all three in windows, the song has the whole height of the main window.
- The app opens its windows where you left them, and gives the same sections windows again.
- The app follows your Mac's setting for less movement.
- Sound follows your Mac's chosen output, such as when you plug in headphones.
- Zoom the whole window from 75% to 200% (⌘=, ⌘−, and ⌘0 for the actual size, or the View menu). It stops where the window has no room for more, and is remembered.
