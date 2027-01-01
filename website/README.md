# The website

Built with [Astro](https://astro.build) (MIT licence), which turns the pages here into ordinary files that GitHub Pages hosts. It was chosen so that more pages can share one header, footer and set of styles.

```bash
cd website
npm ci
npm run dev      # shows the site while you change it
npm run build    # writes it to website/dist/
../scripts/check-website.sh
```

- `src/pages/` holds one file for each page.
- `src/layouts/Base.astro` holds what every page shares.
- `public/` holds pictures and sounds, which are copied as they are. [CREDITS.md](CREDITS.md) says where they came from.
