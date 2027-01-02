# The website

Built with [Astro](https://astro.build) (MIT licence). The checks use Playwright (Apache-2.0), axe-core (MPL-2.0) and html-validate (MIT), and none of them reaches visitors.

Astro turns the pages here into ordinary files that GitHub Pages hosts. It was chosen so that more pages can share one header, footer and set of styles.

```bash
cd website
npm ci
npm run dev      # shows the site while you change it
npm run build    # writes it to website/dist/
../scripts/check-website.sh
npx playwright install chromium webkit   # once
npm test         # after a build
```

`npm test` checks that the HTML is valid, that the built site is no larger than 3.5 MB, and then opens it in two browser engines, at phone and desktop sizes, in light and dark. The browser tests are in `tests/`.

- `src/pages/` holds one file for each page.
- `src/layouts/Base.astro` holds what every page shares, and `src/layouts/Help.astro` what the help guides share.
- `src/sitemap.js` lists every page by group, for the menus in the header and the map at the foot.
- `src/components/help.js` lists the help guides and their sections, in reading order.
- `src/release.js` holds the published version. While it is empty, the site offers no download.
- `src/compare.js` holds what the comparison page says, and the date the other studios’ pages were checked. Update Echea’s column when the app gains something the page lists.
- `public/` holds pictures and sounds, which are copied as they are. [CREDITS.md](CREDITS.md) says where they came from.
