// What the comparison page says. Each row has a cell for each studio, in the order of `studios`.
//
// Echea's column lists only what is on the `main` branch: docs/implemented-features.md.
// A change that adds something here should update its row in the same pull request.
// The other columns come from their makers' pages, listed in `sources`. After checking
// those pages again, change `checked`.
import { version } from './release.js';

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
    id: 'making',
    heading: 'What you can do',
    rows: [
      ['Write notes in a piano roll', 'Yes', 'Yes', 'Yes', 'Yes', 'Yes'],
      ['Play a MIDI keyboard', 'Yes', 'Yes', 'Yes', 'Yes', 'Yes'],
      ['Record a voice or an instrument', 'Not yet', 'Yes', 'Yes', 'Yes', 'Producer edition and above'],
      ['Put sound files on the timeline',
        'Not yet. A sound file can be played from notes or a drum pad',
        'Yes', 'Yes', 'Yes', 'Yes. Up to 8 in the Fruity edition'],
      ['Change a control over the song (automation)',
        'Not yet. Only the pedal and wheels are recorded',
        'Yes', 'Yes', 'Yes', 'Yes'],
      ['Use other makers’ plug-ins', 'Not yet', 'Audio Units', 'Audio Units', 'VST and Audio Units', 'VST, Audio Units and CLAP'],
      ['Tracks',
        'Up to 16',
        'Up to 255',
        'Up to 1,000 audio and 1,000 instrument tracks',
        '16 in Intro, no limit in Standard and Suite',
        'Up to 500 in the mixer'],
      ['Export the song as',
        'WAV',
        'WAV, AIFF, MP3 or AAC',
        'WAV, AIFF, MP3 or AAC',
        'WAV, AIFF, FLAC or MP3',
        'WAV, FLAC, MP3, OGG or M4A'],
    ],
  },
];

export const sources = [
  ['GarageBand', [
    ['App Store', 'https://apps.apple.com/us/app/garageband/id682658836?mt=12'],
    ['User guide', 'https://support.apple.com/guide/garageband/welcome-lgcpe355f8be/mac'],
    ['Export formats', 'https://support.apple.com/en-uz/guide/garageband/gbnd7cbf5ed9/mac']]],
  ['Logic Pro', [
    ['Price and requirements', 'https://www.apple.com/logic-pro/'],
    ['Track limits', 'https://support.apple.com/en-us/111899'],
    ['User guide', 'https://support.apple.com/guide/logicpro/welcome/mac'],
    ['Plug-ins', 'https://support.apple.com/guide/logicpro/work-with-audio-units-in-logic-pro-for-mac-lgcp22a0dab0/mac'],
    ['Export formats', 'https://support.apple.com/guide/logicpro/bounce-a-project-to-an-audio-file-lgcp785a41c3/mac']]],
  ['Ableton Live', [
    ['Editions', 'https://www.ableton.com/en/live/compare-editions/'],
    ['Prices', 'https://www.ableton.com/en/shop/live-13/'],
    ['Export formats', 'https://www.ableton.com/en/manual/managing-files-and-sets/']]],
  ['FL Studio', [
    ['Prices', 'https://support.image-line.com/jshop/shop.php'],
    ['Fruity edition', 'https://www.image-line.com/fl-studio/editions/fruity-edition'],
    ['Mixer tracks', 'https://www.image-line.com/fl-studio/features'],
    ['Plug-ins', 'https://www.image-line.com/fl-studio-learning/fl-studio-online-manual/html/plugins_supported.htm'],
    ['Export formats', 'https://www.image-line.com/fl-studio-learning/fl-studio-online-manual/html/fformats_save_export.htm']]],
];
