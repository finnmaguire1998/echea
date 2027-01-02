// What the comparison page says. Each row has a cell for each studio, in the order of `studios`.
//
// Echea's column lists only what is on the `main` branch: docs/implemented-features.md.
// A change that adds something here should update its row in the same pull request.
// The other columns come from their makers' pages, listed in `sources`. After checking
// those pages again, change `checked`.
//
// Live’s comparison page describes Live 13, which is not on sale yet. A cell says so where
// something is new in it.
import { version } from './release.js';

const Y = 'Yes';
const N = 'Not yet';
// Nothing about it on the maker’s pages that were read, so it may still be there.
const U = 'Not listed';

export const checked = '2 January 2027';

export const studios = ['Echea', 'GarageBand', 'Logic Pro', 'Ableton Live', 'FL Studio'];

export const tables = [
  {
    id: 'getting',
    heading: 'Price and computers',
    rows: [
      ['Price',
        'Free',
        'Free',
        '$199.99 once, or $12.99 a month in Apple Creator Studio',
        'Intro $99, Standard $349, Suite $749',
        'Fruity $99, Producer $179, Signature $269, All Plugins $449'],
      ['Runs on',
        'Macs with Apple silicon',
        'Mac, with macOS 15.6 or later',
        'Macs with Apple silicon and macOS 26.1 or later. There is an iPad version',
        'Mac with macOS 14.8.9 or later, and Windows 11',
        'Mac and Windows'],
      ['Open source', 'Yes, under the GPL', 'No', 'No', 'No', 'No'],
      ['Can you get it today?',
        version ? 'Yes' : 'Not yet, unless you build it yourself',
        'Yes', 'Yes', 'Yes', 'Yes'],
    ],
  },
  {
    id: 'writing',
    heading: 'Writing music',
    rows: [
      ['Write notes in a piano roll', Y, Y, Y, Y, Y],
      ['Build a drum beat step by step', Y, U, Y, 'From Live 13, due early 2027', Y],
      ['Set the song’s key or scale', Y, Y, Y, Y, Y],
      ['Quantise notes on to the beat', Y, Y, Y, Y, Y],
      ['Place whole chords at once', N, U, 'Yes, with a chord track', Y, Y],
      ['Arpeggiator, which plays a held chord one note at a time', Y, Y, Y, Y, Y],
      ['A drummer that plays along for you', N, Y, Y, U, U],
      ['Write and print sheet music', N, Y, Y, U, U],
    ],
  },
  {
    id: 'sounds',
    heading: 'Sounds and effects',
    rows: [
      ['Built-in synths and drums', Y, Y, Y, Y, Y],
      ['Ready-made sounds', '124 synth sounds and 16 drum kits', 'Yes, with thousands of loops', 'About 5,950 patches', 'Varies by edition', 'Varies by edition'],
      ['Ready-made loops to drop into a song', N, Y, Y, 'Yes, in its packs', Y],
      ['Play your own samples from keys or pads', Y, U, Y, Y, Y],
      ['Echo, reverb and compressor', Y, Y, Y, Y, Y],
      ['Equaliser', 'Three bands: low, middle and high', Y, Y, Y, Y],
      ['Use other makers’ plug-ins', N, 'Audio Units', 'Audio Units', 'VST and Audio Units', 'VST, Audio Units and CLAP'],
    ],
  },
  {
    id: 'recording',
    heading: 'Recording and audio',
    rows: [
      ['Play a MIDI keyboard', Y, Y, Y, Y, Y],
      ['Keep what you played without pressing record', Y, U, Y, Y, 'Yes, the last 30 minutes'],
      ['Record a voice or an instrument', N, Y, Y, Y, 'Producer edition and above'],
      ['Record several takes and pick the best', 'Not yet. For notes, each time round the loop adds to the last', Y, Y, Y, Y],
      ['Put sound files on the timeline', 'Not yet. A sound file can be played from notes or a drum pad', Y, Y, Y, 'Yes. Up to 8 in the Fruity edition'],
      ['Stretch a recording to fit the tempo', N, Y, Y, Y, Y],
      ['Correct the pitch of singing', N, Y, Y, Y, 'Producer edition and above'],
      ['Split a finished song into vocals, drums and so on', N, U, Y, 'Suite only', 'Producer edition and above'],
    ],
  },
  {
    id: 'arranging',
    heading: 'Arranging and mixing',
    rows: [
      ['Tracks', 'Up to 16', 'Up to 255', 'Up to 1,000 audio and 1,000 instrument tracks', '16 in Intro, no limit in Standard and Suite', 'Up to 500 in the mixer'],
      ['Change the tempo during a song', N, Y, Y, Y, Y],
      ['Use time signatures other than 4/4', N, Y, Y, Y, Y],
      ['Change a control over the song (automation)', 'Not yet. Only the pedal and wheels are recorded', Y, Y, Y, Y],
      ['Volume, pan, solo and mute for each track', Y, Y, Y, Y, Y],
      ['Send several tracks to one shared effect', N, 'Yes, one echo and one reverb', Y, '2 sends in Intro, 12 in Standard and Suite', Y],
      ['Group tracks together', N, U, Y, Y, Y],
      ['Let one track turn another down (sidechain)', N, U, Y, Y, Y],
      ['Turn a busy track into audio to save power (freeze)', N, U, Y, Y, Y],
      ['Jam with loops in a grid, for playing live', N, U, Y, Y, Y],
    ],
  },
  {
    id: 'files',
    heading: 'Files and sharing',
    rows: [
      ['Bring in MIDI files', Y, Y, Y, Y, Y],
      ['Save notes as a MIDI file', Y, U, Y, Y, Y],
      ['Export the song as', 'WAV', 'WAV, AIFF, MP3 or AAC', 'WAV, AIFF, MP3 or AAC', 'WAV, AIFF, FLAC or MP3', 'WAV, FLAC, MP3, OGG or M4A'],
      ['Export each track as its own file', N, U, Y, Y, Y],
      ['Put music to a video', N, Y, Y, Y, 'Signature Bundle and above'],
    ],
  },
];

export const sources = [
  ['GarageBand', [
    ['App Store', 'https://apps.apple.com/us/app/garageband/id682658836?mt=12'],
    ['User guide', 'https://support.apple.com/guide/garageband/welcome-lgcpe355f8be/mac'],
    ['Shared effects', 'https://support.apple.com/guide/garageband/use-effects-on-the-master-track-gbnd1985213e/mac'],
    ['Export formats', 'https://support.apple.com/en-uz/guide/garageband/gbnd7cbf5ed9/mac']]],
  ['Logic Pro', [
    ['Price and requirements', 'https://www.apple.com/logic-pro/'],
    ['Technical details', 'https://support.apple.com/en-us/111899'],
    ['User guide', 'https://support.apple.com/guide/logicpro/welcome/mac'],
    ['Plug-ins', 'https://support.apple.com/guide/logicpro/work-with-audio-units-in-logic-pro-for-mac-lgcp22a0dab0/mac'],
    ['Export formats', 'https://support.apple.com/guide/logicpro/bounce-a-project-to-an-audio-file-lgcp785a41c3/mac']]],
  ['Ableton Live', [
    ['Editions', 'https://www.ableton.com/en/live/compare-editions/'],
    ['Prices', 'https://www.ableton.com/en/shop/live-13/'],
    ['Manual', 'https://www.ableton.com/en/live-manual/12/toc/'],
    ['Stem separation', 'https://www.ableton.com/en/blog/live-12-3-is-coming/']]],
  ['FL Studio', [
    ['Prices', 'https://support.image-line.com/jshop/shop.php'],
    ['Editions', 'https://image-line.com/fl-studio/pricing'],
    ['Fruity edition', 'https://www.image-line.com/fl-studio/editions/fruity-edition'],
    ['Features', 'https://www.image-line.com/fl-studio/features'],
    ['Plug-ins', 'https://www.image-line.com/fl-studio-learning/fl-studio-online-manual/html/plugins_supported.htm'],
    ['Piano roll', 'https://www.image-line.com/fl-studio-learning/fl-studio-online-manual/html/pianoroll.htm'],
    ['Playlist', 'https://www.image-line.com/fl-studio-learning/fl-studio-online-manual/html/playlist.htm'],
    ['Mixer', 'https://www.image-line.com/fl-studio-learning/fl-studio-online-manual/html/mixer.htm'],
    ['Recording', 'https://www.image-line.com/fl-studio-learning/fl-studio-online-manual/html/recording_audio.htm'],
    ['Score logger', 'https://www.image-line.com/fl-studio-learning/fl-studio-online-manual/html/menu_tools.htm'],
    ['Export formats', 'https://www.image-line.com/fl-studio-learning/fl-studio-online-manual/html/fformats_save_export.htm']]],
];
