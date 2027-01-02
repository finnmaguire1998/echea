// Every page of the site, by group. The header's menus and the footer both read this.
import { guides } from './components/help.js';

export const sitemap = [
  { name: 'Features', links: [
    { path: 'features/', name: 'All features', about: 'What you can make today' },
    { path: 'features/#beats', name: 'Drums and notes', about: 'Build a beat box by box' },
    { path: 'features/#sound', name: 'Synths and effects', about: 'See a sound as you shape it' },
    { path: 'features/#playing', name: 'Playing and mixing', about: 'Keys, pads and the mixer' },
    { path: 'compare/', name: 'Compare', about: 'Beside other studios' },
  ] },
  { name: 'Engineering', links: [
    { path: 'performance/', name: 'Performance', about: 'How fast it opens and plays' },
    { path: 'technical/', name: 'Technical', about: 'How it keeps time and makes sound' },
  ] },
  { name: 'Progress', links: [
    { path: 'roadmap/', name: 'Roadmap', about: 'What is coming next' },
    { path: 'changelog/', name: 'Changelog', about: 'What changed in each version' },
  ] },
  { name: 'Help', links: [
    { path: 'help/', name: 'All help' },
    ...guides.map((guide) => ({ path: `help/${guide.slug}/`, name: guide.name })),
  ] },
];
