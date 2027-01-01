import AxeBuilder from '@axe-core/playwright';
import { expect, test } from '@playwright/test';

// Every test also fails on an error in the page, a request that fails, or a
// request to another site.
const faults = new WeakMap();

test.beforeEach(async ({ page, baseURL }) => {
  // Keeps a note of what the page asks its audio to do, as a test cannot listen.
  await page.addInitScript(() => {
    window.heard = { started: 0, gains: [] };
    const start = AudioBufferSourceNode.prototype.start;
    AudioBufferSourceNode.prototype.start = function (...args) {
      window.heard.started += 1;
      return start.apply(this, args);
    };
    const change = AudioParam.prototype.setTargetAtTime;
    AudioParam.prototype.setTargetAtTime = function (value, ...args) {
      window.heard.gains.push(value);
      return change.call(this, value, ...args);
    };
  });
  const found = [];
  faults.set(page, found);
  const origin = new URL(baseURL).origin;
  page.on('pageerror', (error) => found.push(`error in the page: ${error.message}`));
  page.on('console', (message) => {
    if (message.type() === 'error') found.push(`console: ${message.text()}`);
  });
  page.on('request', (request) => {
    const url = request.url();
    if (!url.startsWith('data:') && !url.startsWith('blob:') && !url.startsWith(`${origin}/`)) {
      found.push(`request to another site: ${url}`);
    }
  });
  page.on('requestfailed', (request) => {
    // A reload drops the pictures still on their way, which is not a fault.
    const why = request.failure()?.errorText ?? '';
    if (!/ERR_ABORTED|cancelled/i.test(why)) found.push(`request failed (${why}): ${request.url()}`);
  });
  page.on('response', (response) => {
    if (response.status() >= 400) found.push(`${response.status()}: ${response.url()}`);
  });
  await page.goto('./');
});

test.afterEach(async ({ page }) => {
  expect(faults.get(page)).toEqual([]);
});

test('every picture loads and the page does not scroll sideways', async ({ page }) => {
  // Pictures load as they come into view.
  for (const picture of await page.locator('img:visible').all()) {
    await picture.scrollIntoViewIfNeeded();
    await expect.poll(() => picture.evaluate((image) => image.naturalWidth)).toBeGreaterThan(0);
  }
  const wider = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
  expect(wider).toBeLessThanOrEqual(0);
});

// Decoding the sounds can take a while on a slow machine.
const started = (page) => expect.poll(() => page.evaluate(() => window.heard.started), { timeout: 20_000 });
const lastGain = (page) => page.evaluate(() => window.heard.gains.at(-1));

test('the song plays, and each track turns off and on', async ({ page }) => {
  const play = page.locator('#play');
  await play.click();
  await expect(play).toHaveAttribute('aria-pressed', 'true');
  const tracks = await page.locator('[data-track]').all();
  expect(tracks.length).toBeGreaterThan(0);
  await started(page).toBe(tracks.length);
  await expect(page.locator('#head')).toHaveCSS('opacity', '1');
  for (const track of tracks) {
    await track.click();
    await expect(track).toHaveAttribute('aria-pressed', 'false');
    expect(await lastGain(page)).toBe(0);
    await track.click();
    await expect(track).toHaveAttribute('aria-pressed', 'true');
    expect(await lastGain(page)).toBe(1);
  }
  await play.click();
  await expect(play).toHaveAttribute('aria-pressed', 'false');
});

test('each effect button plays and stops', async ({ page }) => {
  const buttons = await page.locator('[data-clip]').all();
  expect(buttons.length).toBeGreaterThan(0);
  for (const [played, button] of buttons.entries()) {
    await button.click();
    // A sound that is missing or cannot be decoded is never started.
    await started(page).toBe(played + 1);
    await expect(button).toHaveAttribute('aria-pressed', 'true');
    await button.click();
    await expect(button).toHaveAttribute('aria-pressed', 'false');
  }
});

test('the header button switches light and dark, and the choice is kept', async ({ page, colorScheme }) => {
  const other = colorScheme === 'light' ? 'dark' : 'light';
  const background = () => page.evaluate(() => getComputedStyle(document.body).backgroundColor);
  const picture = page.locator(`.stage img.${other === 'light' ? 'l' : 'd'}`);
  const before = await background();
  await expect(picture).toBeHidden();

  await page.getByRole('button', { name: `Switch to ${other}` }).press('Enter');
  expect(await background()).not.toBe(before);
  await expect(picture).toBeVisible();

  await page.reload();
  expect(await background()).not.toBe(before);
  await expect(page.getByRole('button', { name: `Switch to ${colorScheme}` })).toBeVisible();
  expect(await page.context().cookies()).toEqual([]);
});

test('until a choice is made, the page follows the computer', async ({ page, colorScheme }) => {
  const other = colorScheme === 'light' ? 'dark' : 'light';
  await page.emulateMedia({ colorScheme: other });
  await expect(page.getByRole('button', { name: `Switch to ${colorScheme}` })).toBeVisible();
  await expect(page.locator(`.stage img.${other === 'light' ? 'l' : 'd'}`)).toBeVisible();
});

test('the button still works when the browser blocks storage', async ({ page, colorScheme }) => {
  await page.addInitScript(() => {
    Object.defineProperty(window, 'localStorage', { get: () => { throw new Error('blocked'); } });
  });
  await page.reload();
  const other = colorScheme === 'light' ? 'dark' : 'light';
  await page.getByRole('button', { name: `Switch to ${other}` }).click();
  await expect(page.getByRole('button', { name: `Switch to ${colorScheme}` })).toBeVisible();
});

test('each header link puts its heading just below the header', async ({ page }) => {
  const links = await page.locator('header nav a').all();
  expect(links.length).toBe(3);
  for (const link of links) {
    await link.click();
    const id = (await link.getAttribute('href')).split('#')[1];
    const gap = () =>
      page.evaluate((target) => {
        const heading = document.getElementById(target).querySelector('h2');
        const header = document.querySelector('header');
        return heading.getBoundingClientRect().top - header.getBoundingClientRect().bottom;
      }, id);
    await expect.poll(gap).toBeGreaterThan(16);
    expect(await gap()).toBeLessThan(96);
    await expect(link).toHaveAttribute('aria-current', 'true');
  }
});

test('the header keeps Features marked until Performance, and its links are easy to tap', async ({ page }) => {
  const features = page.locator('header nav a').first();
  await page.getByRole('heading', { name: 'Made for playing.' }).evaluate((h) => h.scrollIntoView());
  await expect(features).toHaveAttribute('aria-current', 'true');
  await page.locator('#soon h2').evaluate((h) => h.scrollIntoView());
  await expect(page.locator('header nav a[aria-current]')).toHaveCount(0);
  for (const link of await page.locator('header nav a').all()) {
    expect((await link.boundingBox()).height).toBeGreaterThanOrEqual(44);
  }
});

test('the header blurs what passes behind it', async ({ page }) => {
  const blur = await page.evaluate(() => {
    const style = getComputedStyle(document.querySelector('header'), '::before');
    return style.backdropFilter || style.webkitBackdropFilter;
  });
  expect(blur).toContain('blur');
  // Both spellings must survive the build: older Safari reads only the prefixed one.
  const source = await (await page.request.get('./')).text();
  expect(source).toMatch(/[^-]backdrop-filter:/);
  expect(source).toContain('-webkit-backdrop-filter:');
});

test('parts of the page arrive as they are scrolled to, unless movement is off', async ({ page }) => {
  const last = page.locator('#technical .reveal').last();
  await expect(last).toHaveCSS('opacity', '1');
  await page.emulateMedia({ reducedMotion: 'no-preference' });
  await page.reload();
  // The app picture grows as it is scrolled to, where the browser can do that.
  if (await page.evaluate(() => CSS.supports('animation-timeline: view()'))) {
    await expect(page.locator('.stage .win')).toHaveCSS('animation-name', 'grow');
  }
  await expect(last).toHaveCSS('opacity', '0');
  await last.scrollIntoViewIfNeeded();
  await expect(last).toHaveCSS('opacity', '1');
});

test('an accessibility scan finds no fault', async ({ page }) => {
  const { violations } = await new AxeBuilder({ page }).analyze();
  expect(violations.map((v) => `${v.id}: ${v.help} (${v.nodes.map((n) => n.target).join('; ')})`)).toEqual([]);
});
