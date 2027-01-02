// The effects a visitor can hear. They are Echea's own, from crates/fq-browser, which also
// says which `kind` is which. `values` holds the numbers of an effect's controls and where
// they start. `control` is the one that the page lets you move, from `min` to `max`.
// Distortion is the app's Drive, and Bitcrusher its Crush.
export const songEffects = [
  { name: 'Echo', on: 'melody', track: 'melody', colour: '--t3', kind: 0, values: [[1, 2], [2, 70], [4, 9000], [5, 1]], control: 3, min: 0, max: 100, value: 85, even: true },
  { name: 'Reverb', on: 'keys', track: 'keys', colour: '--t2', kind: 1, values: [[1, 80], [2, 5], [3, 7000], [4, 25]], control: 8, min: 0, max: 100, value: 60, even: true },
  { name: 'Distortion', on: 'bass', track: 'bass', colour: '--t1', kind: 2, values: [[1, 1], [3, -40], [7, 65], [4, 1], [5, 80]], control: 2, min: 0, max: 100, value: 50, even: true },
  { name: 'Bitcrusher', on: 'drums', track: 'drums', colour: '--t0', kind: 3, values: [[3, 70], [5, 60]], control: 1, min: 24000, max: 1000, value: 5000 },
  { name: 'Filter', on: 'whole song', track: 'all', colour: '--ac', kind: 4, values: [[3, 4]], control: 2, min: 80, max: 16000, value: 620, hertz: true },
];
export const clipEffects = [
  { name: 'No effect' },
  { name: 'Echo', kind: 0, values: [[1, 3]], control: 3, value: 25 },
  { name: 'Reverb', kind: 1, values: [[1, 60], [2, 2.2], [3, 6000], [4, 40]], control: 8, value: 32 },
  { name: 'Filter', kind: 4, values: [], control: 2, value: 620 },
  { name: 'Tone', kind: 5, values: [[1, 6]], control: 4, value: -10 },
];
