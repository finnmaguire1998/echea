import { defineConfig, devices } from '@playwright/test';

// The built site, served as GitHub Pages serves it, in two browser engines, at a
// phone's size and a desktop's, in light and in dark.
const sizes = { phone: { width: 390, height: 844 }, desktop: { width: 1280, height: 800 } };

export default defineConfig({
  testDir: 'tests',
  forbidOnly: !!process.env.CI,
  reporter: process.env.CI ? [['list'], ['github']] : 'list',
  use: { baseURL: 'http://localhost:4321/echea/' },
  // The site, and a second copy built as it will be once a version is published.
  webServer: [
    { command: 'npm run preview -- --port 4321', port: 4321 },
    {
      command: 'npx astro build --outDir dist-released && node tests/serve.js dist-released 4322',
      port: 4322,
      env: { ECHEA_RELEASE: '9.9.9' },
    },
  ].map(({ command, port, env }) => ({
    command,
    // Astro would otherwise move its server to the background when run by an agent,
    // and the tests would lose it.
    env: { ASTRO_PREVIEW_BACKGROUND: '1', ASTRO_TELEMETRY_DISABLED: '1', ...env },
    url: `http://localhost:${port}/echea/`,
    reuseExistingServer: !process.env.CI,
  })),
  projects: ['chromium', 'webkit'].flatMap((browser) =>
    Object.entries(sizes).flatMap(([size, viewport]) =>
      ['light', 'dark'].map((colorScheme) => ({
        name: `${browser}-${size}-${colorScheme}`,
        use: {
          ...devices[browser === 'webkit' ? 'Desktop Safari' : 'Desktop Chrome'],
          viewport,
          hasTouch: size === 'phone',
          colorScheme,
          // Most tests look at the page with its movement off. The movement has its own.
          contextOptions: { reducedMotion: 'reduce' },
          // A browser already on the computer can be named, in place of the one
          // Playwright downloads.
          ...(browser === 'chromium' && process.env.CHROMIUM_PATH
            ? { launchOptions: { executablePath: process.env.CHROMIUM_PATH } }
            : {}),
        },
      })),
    ),
  ),
});
