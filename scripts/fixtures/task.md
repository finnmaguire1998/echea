### Summary

Let people change a drum pad's colour and position using only the keyboard.

### Why it matters

A drum kit is a set of pads, one for each sound. People who work from the keyboard should be able to arrange their kit without reaching for a mouse.

### Current behaviour

A pad is moved by dragging it, and its colour is set from its right-click menu. The menu bar and the action search (Find) offer only Mute, Solo and Remove. The arrow keys select pads but do not move them.

### Expected behaviour

From the keyboard, someone can change the selected pad's colour, and move it to another place or swap it with another pad. Its sound, effects and notes go with it. One undo reverses each change.

### Scope

- Included: changing colour, moving and swapping within one kit.
- Not included: choosing any colour freely, or moving a pad to another track.

### Where to look

- The right-click menu of a pad
- The function that moves a pad
- The menu bar and Find

### Acceptance criteria

- [ ] Colour and position can both be changed with the keyboard alone.
- [ ] Both actions appear in Find.
- [ ] A moved pad keeps its sound, effects and notes.
- [ ] Each change is one undo step.

### How to test

Run `scripts/check.sh`. Then open the app, add a drum track, and change a pad's colour and position without the mouse. Undo each change.

### Decisions and dependencies

To decide before building: which keys move a pad.
