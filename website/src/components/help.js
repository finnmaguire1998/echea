import { version } from '../release.js';

// The help guides, in reading order, with the sections of each. Each section's
// name is its heading on the page, and its address the heading's id.
export const groups = [
  ['Start here', [
    { slug: 'install', name: 'Install and open Echea', about: version ? 'Download it, and open it for the first time.' : 'There is no download yet. Here is how to build it yourself.', sections: version ? [
      ['download', 'Download'],
      ['open-it-the-first-time', 'Open it the first time'],
      ['build-it-yourself', 'Build it from the code'],
    ] : [
    ] },
    { slug: 'first-beat', name: 'Make your first beat', about: 'A two-bar beat with a bass line, saved as a sound file.', sections: [
    ] },
  ]],
  ['Make music', [
    { slug: 'drum-parts', name: 'Build drum parts', about: 'Steps, kits, pads and your own sounds.', sections: [
      ['click-a-beat', 'Click a beat'],
      ['choose-a-kit', 'Choose a kit'],
      ['shape-a-drum', 'Shape a drum'],
      ['play-the-pads', 'Play the pads'],
      ['use-your-own-sounds', 'Use your own sounds'],
      ['make-it-longer', 'Make it longer'],
    ] },
    { slug: 'write-notes', name: 'Write notes', about: 'Add, move, copy and lengthen notes.', sections: [
      ['add-and-remove', 'Add and remove'],
      ['move-and-lengthen', 'Move and lengthen'],
      ['choose-and-copy', 'Choose and copy'],
      ['loudness-and-timing', 'Loudness and timing'],
      ['make-a-clip-longer', 'Make a clip longer'],
    ] },
  ]],
  ['Save and fix', [
    { slug: 'save-and-export', name: 'Save and export', about: 'Where your song is, how to go back and how to share the sound.', sections: [
      ['save-your-song', 'Save your song'],
      ['if-you-forget-to-save', 'If you forget to save'],
      ['go-back', 'Go back'],
      ['make-a-sound-file', 'Make a sound file'],
    ] },
    { slug: 'fix-a-problem', name: 'Fix a problem', about: 'No sound, a sudden close or a song that will not open.', sections: [
      ['i-hear-nothing', 'I hear nothing'],
      ['my-midi-keyboard-does-nothing', 'My MIDI keyboard does nothing'],
      ['echea-closed-by-itself', 'Echea closed by itself'],
      ['a-song-could-not-be-opened-or-part-of-it-is-missing', 'A song could not be opened, or part of it is missing'],
    ] },
  ]],
];

export const guides = groups.flatMap(([, list]) => list);
