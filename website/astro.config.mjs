import { defineConfig } from 'astro/config';

export default defineConfig({
  site: 'https://finnmaguire1998.github.io',
  base: '/echea',
  // Styles go in each page, so that a page asks for nothing by a path from the root.
  build: { inlineStylesheets: 'always' },
});
