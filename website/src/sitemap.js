// Every page of the site, by group. The map at the foot lists `links`, and the
// header's menus lay out `columns`, which also lead to parts of a page.
import { groups, guides } from './components/help.js';

export const sitemap = [
  { name: 'Features', columns: [
    ['Make music', [
      ['features/#beats', 'Drums and notes', 'Build a beat box by box'],
      ['features/#sound', 'Synths and effects', 'See a sound as you shape it'],
      ['features/#playing', 'Playing and mixing', 'Keys, pads and the mixer'],
    ]],
    ['Overview', [
      ['features/', 'All features', 'What you can make today'],
      ['compare/', 'Compare', 'Beside other studios'],
    ]],
  ], links: [
    { path: 'features/', name: 'All features', about: 'What you can make today' },
    { path: 'features/#beats', name: 'Drums and notes', about: 'Build a beat box by box' },
    { path: 'features/#sound', name: 'Synths and effects', about: 'See a sound as you shape it' },
    { path: 'features/#playing', name: 'Playing and mixing', about: 'Keys, pads and the mixer' },
    { path: 'compare/', name: 'Compare', about: 'Beside other studios' },
  ] },
  { name: 'Engineering', columns: [
    ['Speed', [
      ['performance/', 'Performance', 'How fast it opens and plays'],
    ]],
    ['How it works', [
      ['technical/', 'Technical', 'The whole picture'],
      ['technical/#shape', 'One song, two worlds', 'What the audio side sees'],
      ['technical/#engine', 'The audio engine', 'How each piece of sound is made'],
      ['technical/#time', 'Exact time', 'One beat, divided exactly'],
    ]],
    ['The code', [
      ['technical/#drawing', 'Drawn from scratch', 'No web page inside'],
      ['technical/#files', 'A song is a folder', 'What is saved, and where'],
      ['technical/#code', 'Parts of the code', 'Written in Rust'],
    ]],
  ], links: [
    { path: 'performance/', name: 'Performance', about: 'How fast it opens and plays' },
    { path: 'technical/', name: 'Technical', about: 'How it keeps time and makes sound' },
  ] },
  { name: 'Progress', columns: [
    ['Ahead', [
      ['roadmap/', 'Roadmap', 'What is coming next'],
      ['roadmap/#all', 'Everything planned', 'All the written plans'],
    ]],
    ['So far', [
      ['changelog/', 'Changelog', 'What changed in each version'],
    ]],
    ['Take part', [
      ['https://github.com/finnmaguire1998/echea', 'Source code', 'Follow along on GitHub'],
    ]],
  ], links: [
    { path: 'roadmap/', name: 'Roadmap', about: 'What is coming next' },
    { path: 'changelog/', name: 'Changelog', about: 'What changed in each version' },
  ] },
  { name: 'Help', columns: groups.map(([name, list]) => [name, list.map((guide) => [`help/${guide.slug}/`, guide.name, guide.about])]),
    all: ['help/', 'All help'], links: [
    { path: 'help/', name: 'All help' },
    ...guides.map((guide) => ({ path: `help/${guide.slug}/`, name: guide.name })),
  ] },
];
