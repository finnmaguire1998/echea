import { defineConfig, devices } from '@playwright/test';

// The built site, served as GitHub Pages serves it, in two browser engines, at a
// phone's size and a desktop's, in light and in dark.
const sizes = { phone: { width: 390, height: 844 }, desktop: { width: 1280, height: 800 } };

export default defineConfig({
  testDir: 'tests',
  forbidOnly: !!process.env.CI,
  reporter: process.env.CI ? [['list'], ['github']] : 'list',
  use: { baseURL: 'http://localhost:4321/echea/' },
  webServer: {
    command: 'npm run preview -- --port 4321',
    // Astro would otherwise move its server to the background when run by an agent,
    // and the tests would lose it.
    env: { ASTRO_PREVIEW_BACKGROUND: '1', ASTRO_TELEMETRY_DISABLED: '1' },
    url: 'http://localhost:4321/echea/',
    reuseExistingServer: !process.env.CI,
  },
  projects: ['chromium', 'webkit'].flatMap((browser) =>
    Object.entries(sizes).flatMap(([size, viewport]) =>
      ['light', 'dark'].map((colorScheme) => ({
        name: `${browser}-${size}-${colorScheme}`,
        use: {
          ...devices[browser === 'webkit' ? 'Desktop Safari' : 'Desktop Chrome'],
          viewport,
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
