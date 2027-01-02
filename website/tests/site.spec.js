import { readdirSync, readFileSync } from 'node:fs';
import AxeBuilder from '@axe-core/playwright';
import { expect, test } from '@playwright/test';
import { version } from '../src/release.js';

// Every test also fails on an error in the page, a request that fails, or a
// request to another site.
const faults = new WeakMap();

test.beforeEach(async ({ page, baseURL }) => {
  // Keeps a note of what the page asks its audio to do, as a test cannot listen.
  await page.addInitScript(() => {
    window.heard = { started: 0, gains: [], from: [] };
    const start = AudioBufferSourceNode.prototype.start;
    AudioBufferSourceNode.prototype.start = function (...args) {
      window.heard.started += 1;
      window.heard.from.push(args[1] ?? 0);
      return start.apply(this, args);
    };
    // Everything on its way to the speakers also passes a meter.
    const connect = AudioNode.prototype.connect;
    AudioNode.prototype.connect = function (to, ...rest) {
      if (to instanceof AudioDestinationNode && to.context instanceof AudioContext) {
        window.heard.meter ??= to.context.createAnalyser();
        window.heard.meter.smoothingTimeConstant = 0;
        connect.call(this, window.heard.meter);
      }
      return connect.call(this, to, ...rest);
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

const pages = [
  ['', 'The free music studio for your Mac'],
  ['features/', 'Make a whole song'],
  ['compare/', 'How Echea compares'],
  ['performance/', 'Incredibly fast. Written in Rust'],
  ['technical/', 'Under the bonnet'],
  ['roadmap/', 'Where Echea is going'],
  ['changelog/', 'What changed'],
];

for (const [path] of pages) {
  test(`every picture on /${path} loads and the page does not scroll sideways`, async ({ page }) => {
    await page.goto(`./${path}`);
    // Pictures load as they come into view.
    for (const picture of await page.locator('img:visible').all()) {
      await picture.scrollIntoViewIfNeeded();
      await expect.poll(() => picture.evaluate((image) => image.naturalWidth)).toBeGreaterThan(0);
    }
    const wider = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
    expect(wider).toBeLessThanOrEqual(0);
  });

  test(`an accessibility scan of /${path} finds no fault`, async ({ page }) => {
    await page.goto(`./${path}`);
    const { violations } = await new AxeBuilder({ page }).analyze();
    expect(violations.map((v) => `${v.id}: ${v.help} (${v.nodes.map((n) => n.target).join('; ')})`)).toEqual([]);
  });
}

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

const unit = (page, name) => page.locator('.unit').filter({ has: page.getByRole('button', { name }) });

test('an effect starts the song, and turns off while the song goes on', async ({ page }) => {
  await page.emulateMedia({ reducedMotion: 'no-preference' });
  const echo = page.getByRole('button', { name: 'Echo' }), filter = page.getByRole('button', { name: 'Filter' });
  const play = page.locator('#play');
  await filter.click();
  await expect(filter).toHaveAttribute('aria-pressed', 'true');
  await expect(play).toHaveAttribute('aria-pressed', 'true');
  await started(page).toBe(6);
  // It starts where every track plays, a quarter of the way along.
  for (const from of await page.evaluate(() => window.heard.from)) expect(from).toBeCloseTo((8 * 4 * 60) / 158, 2);
  await expect.poll(() => page.locator('#head').evaluate((line) => new DOMMatrix(getComputedStyle(line).transform).e / line.parentNode.offsetWidth)).toBeGreaterThan(0.15);
  // More than one can be on.
  await echo.click();
  await expect(filter).toHaveAttribute('aria-pressed', 'true');
  for (const effect of [echo, filter]) {
    await effect.click();
    await expect(effect).toHaveAttribute('aria-pressed', 'false');
  }
  await expect(play).toHaveAttribute('aria-pressed', 'true');
});

test('dragging the picture of an effect turns it on and changes its picture and number', async ({ page }) => {
  for (const name of ['Echo', 'Reverb', 'Distortion', 'Bitcrusher', 'Filter']) {
    const one = unit(page, name), button = one.getByRole('button'), slider = one.getByRole('slider');
    const seen = () => one.evaluate((e) => [e.querySelector('path').getAttribute('d'), e.querySelector('output').textContent]);
    const [picture, number] = await seen();
    expect(picture.length, name).toBeGreaterThan(20);
    await slider.scrollIntoViewIfNeeded();
    const { x, y, width } = await slider.boundingBox();
    await page.mouse.move(x + width * 0.3, y + 20);
    await page.mouse.down();
    await page.mouse.move(x + width * 0.95, y + 20, { steps: 3 });
    await page.mouse.up();
    const after = await seen();
    expect(after[0], name).not.toBe(picture);
    expect(after[1], name).not.toBe(number);
    await expect(slider).toHaveAttribute('aria-valuetext', after[1]);
    await expect(button).toHaveAttribute('aria-pressed', 'true');
    await slider.press('PageDown');
    expect((await seen())[0], name).not.toBe(after[0]);
  }
  await expect(page.locator('#play')).toHaveAttribute('aria-pressed', 'true');
});

// How loud the top of the sound is, from 4 kHz up, in dB: the loudest of a second.
const top = (page) => page.evaluate(async () => {
  const { meter } = window.heard, bins = new Float32Array(meter.frequencyBinCount);
  let loudest = -200;
  for (let i = 0; i < 20; i++) {
    await new Promise((done) => { setTimeout(done, 50); });
    meter.getFloatFrequencyData(bins);
    const first = Math.round((4000 / meter.context.sampleRate) * meter.fftSize);
    loudest = Math.max(loudest, ...bins.subarray(first));
  }
  return loudest;
});

test('the song goes through its effects, with the setting shown, even one chosen while it was stopped', async ({ page }) => {
  const play = page.locator('#play'), { slider, button } = { slider: unit(page, 'Filter').getByRole('slider'), button: page.getByRole('button', { name: 'Filter' }) };
  await button.click();
  await started(page).toBe(6);
  await button.click();
  await page.waitForTimeout(300);
  const open = await top(page);
  await play.click();
  // Many small moves, as a slow drag makes, and then the song starts again by itself.
  await slider.evaluate((one) => {
    for (let at = 100; at >= 0; at--) {
      one.value = at;
      one.dispatchEvent(new Event('input', { bubbles: true }));
    }
    one.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await expect(page.locator('.unit.on output')).toHaveText('80 Hz');
  await started(page).toBe(12);
  await page.waitForTimeout(300);
  expect(await top(page)).toBeLessThan(open - 30);
});

test('scrolling the page from a picture leaves its effect alone, and a sideways drag does not', async ({ page, browserName }) => {
  test.skip(browserName !== 'chromium' || !phone(page), 'only Chromium can be given real touches');
  const reverb = unit(page, 'Reverb'), slider = reverb.getByRole('slider'), button = reverb.getByRole('button');
  await slider.evaluate((one) => one.scrollIntoView({ block: 'center' }));
  const touch = await page.context().newCDPSession(page);
  const swipe = async (dx, dy) => {
    const { x, y, width, height } = await slider.boundingBox();
    const at = { x: x + width * 0.3, y: y + height / 2 };
    await touch.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [at] });
    for (let i = 1; i <= 8; i++) {
      await touch.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [{ x: at.x + (dx * i) / 8, y: at.y + (dy * i) / 8 }] });
    }
    await touch.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
  };
  const before = await page.evaluate(() => window.scrollY);
  await swipe(0, -160);
  await expect.poll(() => page.evaluate(() => window.scrollY)).toBeGreaterThan(before + 50);
  await expect(button).toHaveAttribute('aria-pressed', 'false');
  await expect(reverb.locator('output')).toHaveText('60%');
  await expect(slider).toHaveValue('60');
  await expect(page.locator('#play')).toHaveAttribute('aria-pressed', 'false');
  await swipe(60, 0);
  await expect(button).toHaveAttribute('aria-pressed', 'true');
  await expect(reverb.locator('output')).not.toHaveText('60%');
  await expect(page.locator('#play')).toHaveAttribute('aria-pressed', 'true');
});

test('no name in the tracks and effects is cut off', async ({ page }) => {
  for (const width of [320, 390, 600, 700, 768, 901, 1280]) {
    await page.setViewportSize({ width, height: 800 });
    const cut = await page.locator('.transport').evaluate((box) => [...box.querySelectorAll('button, .unit p')].filter((e) => e.scrollWidth > e.clientWidth + 1 || [...e.children].some((c) => c.getBoundingClientRect().right > e.getBoundingClientRect().right + 1)).map((e) => e.textContent));
    expect(cut, `${width} wide`).toEqual([]);
    // Nor does a name run under its switch, or a line break in two.
    const crowded = await page.locator('.unit').evaluateAll((all) => all.filter((one) => {
      const [name, knob] = one.querySelector('button').children;
      return name.getBoundingClientRect().right > knob.getBoundingClientRect().left || one.querySelector('p').clientHeight > 45;
    }).map((one) => one.textContent));
    expect(crowded, `${width} wide`).toEqual([]);
  }
});

test('the song plays even where the effects cannot be loaded', async ({ page }) => {
  await page.route('**/effects.wasm', (route) => route.fulfill({ body: 'not an effect' }));
  await page.locator('#play').click();
  await started(page).toBe(6);
  await expect(page.locator('#hint')).toContainText('could not be loaded');
});

test('every effect runs in the browser and changes the sound', async ({ page }) => {
  for (const path of ['./', './features/']) {
    await page.goto(path);
    const effects = await page.locator('[data-effect]').evaluateAll((all) => all.map((one) => JSON.parse(one.dataset.effect)));
    expect(effects.length).toBeGreaterThan(3);
    for (const effect of effects) {
      const { loudest, changed } = await page.evaluate(async ({ kind, values, control, value }) => {
        const base = document.documentElement.dataset.base;
        const context = new OfflineAudioContext(2, 44100, 44100);
        await context.audioWorklet.addModule(`${base}effects.js`);
        const code = await (await fetch(`${base}effects.wasm`)).arrayBuffer();
        const node = new AudioWorkletNode(context, 'effect', { outputChannelCount: [2], processorOptions: { code, kind, bpm: 158, values: [...values, [control, value]] } });
        node.port.postMessage({ on: true, at: 0 });
        // A tenth of a second of a bright, low note.
        const note = context.createBuffer(2, 4410, 44100);
        for (const side of [0, 1]) note.getChannelData(side).forEach((_, i, all) => { all[i] = ((i / 400) % 1) - 0.5; });
        const source = context.createBufferSource();
        source.buffer = note;
        source.connect(node).connect(context.destination);
        source.start();
        await new Promise((done) => { setTimeout(done, 100); });
        const made = (await context.startRendering()).getChannelData(0);
        const played = note.getChannelData(0);
        return {
          loudest: made.reduce((most, v) => Math.max(most, Math.abs(v)), 0),
          changed: made.reduce((most, v, i) => Math.max(most, Math.abs(v - (played[i] ?? 0))), 0),
        };
      }, effect);
      expect(loudest, effect.name).toBeGreaterThan(0.05);
      expect(loudest, effect.name).toBeLessThan(2);
      expect(changed, effect.name).toBeGreaterThan(0.03);
    }
  }
});

test('each effect button plays and stops', async ({ page }) => {
  await page.goto('./features/');
  const buttons = await page.locator('[data-clip]').all();
  expect(buttons.length).toBe(5);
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

// The menu that holds a link, opened by pressing its name, behind the menu button on a phone.
const openTo = async (page, link) => {
  if (phone(page)) {
    const menu = page.getByRole('button', { name: 'Menu' });
    if ((await menu.getAttribute('aria-expanded')) !== 'true') await menu.click();
  }
  const href = await link.getAttribute('href');
  const group = page.locator('header .group').filter({ has: page.locator(`a[href="${href}"]`) });
  await group.locator('.top').press('Enter');
  await expect(link).toBeVisible();
};

test('each header link opens its page, which it then marks', async ({ page }) => {
  for (const [path, heading] of [...pages.slice(1), pages[0]]) {
    const link = page.locator(`header a[data-page="${path}"]`);
    if (path) await openTo(page, link);
    await link.click();
    // The home page's own name link stays on the page, so that the song keeps playing.
    await expect(page).toHaveURL(new RegExp(`/echea/${path}(#top)?$`));
    await expect(page.getByRole('heading', { level: 1 })).toHaveText(heading);
    await expect(link).toHaveAttribute('aria-current', 'page');
    await expect(page.locator('header a[aria-current]')).toHaveCount(1);
  }
});

test('the name in the header does not stop the song on the home page', async ({ page }) => {
  const play = page.locator('#play');
  await play.click();
  await expect(play).toHaveAttribute('aria-pressed', 'true');
  await page.locator('header .name').click();
  await expect(play).toHaveAttribute('aria-pressed', 'true');
});

test('the header links to the code on GitHub, and everything in it is easy to tap', async ({ page }) => {
  await expect(page.locator('header').getByRole('link', { name: 'GitHub' })).toHaveAttribute(
    'href',
    'https://github.com/finnmaguire1998/echea',
  );
  if (phone(page)) await page.getByRole('button', { name: 'Menu' }).click();
  const tall = async (one) => expect((await one.boundingBox()).height).toBeGreaterThanOrEqual(44);
  await tall(page.locator('header .name'));
  await tall(page.locator('header .code'));
  for (const group of await page.locator('header .group').all()) {
    await tall(group.locator('.top'));
    await group.locator('.top').press('Enter');
    const panel = group.locator('.panel');
    await expect(panel).toBeVisible();
    for (const link of await panel.locator('a').all()) await tall(link);
    // No menu runs off the side of the screen.
    const box = await panel.boundingBox();
    expect(box.x).toBeGreaterThanOrEqual(0);
    expect(box.x + box.width).toBeLessThanOrEqual(page.viewportSize().width);
    const { violations } = await new AxeBuilder({ page }).include('header').analyze();
    expect(violations.map((v) => `${v.id}: ${v.help}`)).toEqual([]);
  }
  // One menu is open at a time.
  await expect(page.locator('header .panel:visible')).toHaveCount(1);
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

test('the home page moves only where movement is wanted', async ({ page }) => {
  const title = page.locator('h1');
  const picture = page.locator('.stage .win');
  await expect(title).toHaveCSS('animation-name', 'none');
  await expect(picture).toHaveCSS('animation-name', 'none');
  await page.emulateMedia({ reducedMotion: 'no-preference' });
  await expect(title).toHaveCSS('animation-name', 'rise');
  // The app picture grows as it is scrolled to, where the browser can do that.
  if (await page.evaluate(() => CSS.supports('animation-timeline: view()'))) {
    await expect(picture).toHaveCSS('animation-name', 'grow');
  }
});

test('the performance page draws the slowest piece of sound against the time it had', async ({ page }) => {
  await page.goto('./performance/');
  const whole = (await page.locator('.budget .time').boundingBox()).width;
  const used = (await page.locator('.budget .used').boundingBox()).width;
  expect(used / whole).toBeCloseTo(2.1 / 5.3, 2);
});

test('the technical page draws one beat divided into equal parts', async ({ page }) => {
  await page.goto('./technical/');
  const rows = await page.locator('.beat').all();
  const widths = [];
  for (const [row, parts] of [3, 4, 5, 7].entries()) {
    const boxes = await rows[row].locator('i').all();
    expect(boxes.length).toBe(parts);
    const each = await Promise.all(boxes.map(async (box) => (await box.boundingBox()).width));
    expect(Math.max(...each) - Math.min(...each)).toBeLessThan(1);
    widths.push((await rows[row].boundingBox()).width);
  }
  expect(Math.max(...widths) - Math.min(...widths)).toBeLessThan(1);
});

test('play and the tracks sit together, above the picture they change', async ({ page }) => {
  const picture = await page.locator('.stage .win').boundingBox();
  for (const control of [page.locator('#play'), ...(await page.locator('[data-track]').all())]) {
    const box = await control.boundingBox();
    expect(box.y + box.height).toBeLessThanOrEqual(picture.y);
  }
});

test('turning a track off dims it in the picture', async ({ page }) => {
  for (const name of ['drums', 'bass', 'keys', 'melody', 'air', 'sky']) {
    const row = page.locator(`.muted[data-row="${name}"]`);
    await expect(row).toHaveCSS('opacity', '0');
    await page.locator(`[data-track="${name}"]`).click();
    await expect(row).toHaveCSS('opacity', '1');
  }
});

test('the foot of every page is a map of the whole site, which holds every page in the menus', async ({ page }) => {
  const map = page.getByRole('navigation', { name: 'Site map' });
  const read = (links) => links.evaluateAll((all) => all.map((one) => one.getAttribute('href')));
  const inMenus = await read(page.locator('header nav a[data-page]'));
  const inMap = await read(map.locator('a'));
  for (const href of inMenus) expect(inMap).toContain(href);
  for (const [path] of pages.slice(1)) expect(inMenus).toContain(`/echea/${path}`);
  for (const path of [...pages.map(([p]) => p), 'help/', 'help/write-notes/', '404.html']) {
    await page.goto(`./${path}`);
    expect(await read(map.locator('a')), path).toEqual(inMap);
    await expect(page.locator('main .next')).toHaveCount(0);
  }
});

test('every menu link to part of a page finds that part', async ({ page }) => {
  const hrefs = await page.locator('header nav a[href*="#"]').evaluateAll((all) => all.map((one) => one.getAttribute('href')));
  expect(hrefs.length).toBeGreaterThan(0);
  for (const href of hrefs) {
    await page.goto(href);
    await expect(page.locator(`[id="${href.split('#')[1]}"]`)).toHaveCount(1);
  }
});

test('a menu shuts with Escape, which hands the keyboard back to its name', async ({ page }) => {
  if (phone(page)) await page.getByRole('button', { name: 'Menu' }).click();
  const group = page.locator('header .group').first();
  await group.locator('.top').press('Enter');
  await page.keyboard.press('Tab');
  await expect(group.locator('.panel a').first()).toBeFocused();
  await page.keyboard.press('Escape');
  await expect(group.locator('.panel')).toBeHidden();
  await expect(group.locator('.top')).toBeFocused();
});

test('on a computer the menus share one sheet, which follows the mouse and changes height', async ({ page }) => {
  test.skip(phone(page), 'a phone has no mouse to rest on a menu');
  const [first, second] = await page.locator('header .group').all();
  const sheet = page.locator('header .sheet');
  const heights = async (group) => [(await group.locator('.panel').boundingBox()).height, (await sheet.boundingBox()).height];
  await first.locator('.top').hover();
  await expect(first.locator('.panel')).toBeVisible();
  let [panel, behind] = await heights(first);
  expect(behind).toBeCloseTo(panel, 0);
  await first.locator('.top').click();
  await expect(first.locator('.panel')).toBeVisible();
  await second.locator('.top').hover();
  await expect(second.locator('.panel')).toBeVisible();
  await expect(first.locator('.panel')).toBeHidden();
  [panel, behind] = await heights(second);
  expect(behind).toBeCloseTo(panel, 0);
  // Down into the menu keeps it open, and away from it shuts it.
  await second.locator('.panel a').first().hover();
  await page.waitForTimeout(400);
  await expect(second.locator('.panel')).toBeVisible();
  await page.mouse.move(5, page.viewportSize().height - 5);
  await expect(sheet).toBeHidden();
  await first.locator('.top').click();
  await page.mouse.click(5, page.viewportSize().height - 5);
  await expect(sheet).toBeHidden();
});

test('a menu moves only where movement is wanted', async ({ page }) => {
  if (phone(page)) await page.getByRole('button', { name: 'Menu' }).click();
  const group = page.locator('header .group').first();
  await group.locator('.top').press('Enter');
  const panel = group.locator('.panel');
  const moving = () => panel.evaluate((p) => parseFloat(getComputedStyle(p).transitionDuration) > 0
    || getComputedStyle(p.querySelector('.col')).animationName !== 'none');
  expect(await moving()).toBe(false);
  await page.emulateMedia({ reducedMotion: 'no-preference' });
  expect(await moving()).toBe(true);
  const arrow = () => panel.evaluate((p) => parseFloat(getComputedStyle(p.querySelector('a b'), '::after').transitionDuration));
  expect(await arrow()).toBeGreaterThan(0);
  await page.emulateMedia({ reducedMotion: 'reduce' });
  expect(await arrow()).toBe(0);
});

test('there is an icon, and a page for addresses that do not exist', async ({ page }) => {
  const icon = await page.locator('link[rel="icon"]').getAttribute('href');
  expect((await page.request.get(icon)).headers()['content-type']).toContain('svg');
  await page.goto('./404.html');
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('There’s no page here');
  await expect(page.locator('main a')).toHaveAttribute('href', '/echea/');
});

test('while the song plays, each track shows its level, and a track turned off shows none', async ({ page }) => {
  await page.emulateMedia({ reducedMotion: 'no-preference' });
  const level = (name) =>
    page.locator(`[data-track="${name}"]`).evaluate((b) => Number(b.style.getPropertyValue('--level')));
  await page.locator('#play').click();
  await expect.poll(() => level('keys'), { timeout: 20_000 }).toBeGreaterThan(0);
  await page.locator('[data-track="keys"]').click();
  await expect.poll(() => level('keys')).toBe(0);
  await page.locator('#play').click();
  await expect.poll(() => level('air')).toBe(0);
});

for (const path of ['features/#beats', 'features/#sound', 'features/#playing', 'technical/#engine']) {
  test(`a link to /${path} puts the heading below the header`, async ({ page }) => {
    await page.goto(`./${path}`);
    const gap = () =>
      page.evaluate((target) => {
        const heading = document.getElementById(target).querySelector('h2');
        return heading.getBoundingClientRect().top - document.querySelector('header').getBoundingClientRect().bottom;
      }, path.split('#')[1]);
    await expect.poll(gap).toBeGreaterThan(16);
    expect(await gap()).toBeLessThan(96);
  });
}

test('each effect clip opens with the melody, not with silence', async ({ page }) => {
  await page.goto('features/');
  const clips = await page.locator('[data-clip]').evaluateAll((all) => all.map((one) => one.dataset.clip));
  for (const clip of clips) {
    const loudest = await page.evaluate(async (name) => {
      const file = await fetch(`${document.documentElement.dataset.base}audio/${name}.mp3`);
      const sound = await new OfflineAudioContext(2, 1, 44100).decodeAudioData(await file.arrayBuffer());
      return sound.getChannelData(0).subarray(0, sound.sampleRate / 2).reduce((most, v) => Math.max(most, Math.abs(v)), 0);
    }, clip);
    expect(loudest, clip).toBeGreaterThan(0.05);
  }
});

test('with less movement asked for, playing the song moves nothing', async ({ page }) => {
  await page.goto('./');
  const play = page.locator('#play');
  await play.click();
  await expect(play).toHaveAttribute('aria-pressed', 'true');
  const drawn = () =>
    page.evaluate(() => {
      const head = document.getElementById('head');
      return [getComputedStyle(head).opacity, getComputedStyle(head).transform, document.getElementById('app').scrollLeft];
    });
  await page.waitForTimeout(500);
  const before = await drawn();
  await page.waitForTimeout(1500);
  expect(await drawn()).toEqual(before);
  expect(before[0]).toBe('0');
});

for (const path of ['', 'features/', 'compare/', 'performance/', 'technical/', 'roadmap/', 'changelog/', '404.html']) {
  test(`/${path} says there is no download yet`, async ({ page }) => {
    test.skip(!!version, 'a version is published');
    await page.goto(`./${path}`);
    await expect(page.locator('main')).toContainText('There is no download yet.');
  });
}

test('the line follows the song where movement is welcome', async ({ page }) => {
  await page.emulateMedia({ reducedMotion: 'no-preference' });
  await page.goto('./');
  await page.locator('#play').click();
  const head = page.locator('#head');
  await expect(head).toHaveCSS('opacity', '1', { timeout: 20_000 });
  const place = () => head.evaluate((line) => line.style.transform);
  const first = await place();
  await expect.poll(place).not.toBe(first);
});

const phone = (page) => page.viewportSize().width <= 600;

test('on a phone the menus are behind a menu button, and the header is one row', async ({ page }) => {
  test.skip(!phone(page), 'the menus are always in the header on a wide screen');
  await page.goto('./');
  const menu = page.getByRole('button', { name: 'Menu' });
  const group = page.locator('header .top').first();
  expect((await page.locator('header').boundingBox()).height).toBeLessThanOrEqual(53);
  await expect(group).toBeHidden();
  await menu.tap();
  await expect(menu).toHaveAttribute('aria-expanded', 'true');
  await group.tap();
  await expect(page.locator('header .panel a').first()).toBeVisible();
  await page.keyboard.press('Escape');
  await page.keyboard.press('Escape');
  await expect(group).toBeHidden();
  await expect(menu).toBeFocused();
});

test('on a phone the menu keeps the keyboard with it, and shuts when the keyboard leaves', async ({ page }) => {
  test.skip(!phone(page), 'the menus are always in the header on a wide screen');
  await page.goto('./');
  const menu = page.getByRole('button', { name: 'Menu' });
  await menu.focus();
  await page.keyboard.press('Enter');
  await expect(page.locator('header .top').first()).toBeFocused();
  // Past the last thing in the header, the page must not be hidden behind the menu.
  await menu.focus();
  await page.keyboard.press('Tab');
  await expect(menu).toHaveAttribute('aria-expanded', 'false');
});

test('on a phone the six tracks sit in two rows of three, under Play', async ({ page }) => {
  test.skip(!phone(page), 'a wide screen has them beside Play');
  await page.goto('./');
  const tops = await page.locator('[data-track]').evaluateAll((all) => all.map((one) => one.getBoundingClientRect().top));
  expect(tops).toHaveLength(6);
  expect(new Set(tops.slice(0, 3)).size).toBe(1);
  expect(new Set(tops.slice(3)).size).toBe(1);
  expect(tops[3]).toBeGreaterThan(tops[0]);
});

test('on a phone the full list of features is folded away by kind', async ({ page }) => {
  await page.goto('./features/');
  const line = page.getByText('Undo and redo');
  if (!phone(page)) return expect(line).toBeVisible();
  await expect(line).toBeHidden();
  await page.getByText('Keep your work safe').click();
  await expect(line).toBeVisible();
});

test('on a phone the open menu shows a cross whose lines share a centre', async ({ page }) => {
  test.skip(!phone(page), 'there is no menu button on a wide screen');
  await page.goto('./');
  await page.getByRole('button', { name: 'Menu' }).click();
  // The icon sits level with its neighbours.
  const middle = async (selector) => {
    const box = await page.locator(selector).boundingBox();
    return box.y + box.height / 2;
  };
  expect(await middle('#menu svg')).toBeCloseTo(await middle('header .code svg'), 0);
  const [one, two] = await page
    .locator('#menu .one, #menu .two')
    .evaluateAll((lines) => lines.map((line) => line.getBoundingClientRect().toJSON()));
  expect(one.x + one.width / 2).toBeCloseTo(two.x + two.width / 2, 0);
  expect(one.y + one.height / 2).toBeCloseTo(two.y + two.height / 2, 0);
});

test.describe('without scripts', () => {
  test.use({ javaScriptEnabled: false });

  test('the menus still open from the header', async ({ page }) => {
    await page.goto('./');
    for (const [group, name] of [['Features', 'All features'], ['Engineering', 'Technical'], ['Help', 'Write notes']]) {
      await page.locator('header .top', { hasText: group }).click();
      await expect(page.locator('header').getByRole('link', { name })).toBeVisible();
    }
  });

  test('a menu stays open as the mouse moves down into it', async ({ page }) => {
    test.skip(phone(page), 'a phone has no mouse to rest on a menu');
    await page.emulateMedia({ reducedMotion: 'no-preference' });
    await page.goto('./');
    const top = page.locator('header .top').first();
    const box = await top.boundingBox();
    const link = page.locator('header .panel a').first();
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
    await expect(link).toBeVisible();
    const to = await link.boundingBox();
    // A step at a time, across the space between the name and its menu.
    await page.mouse.move(box.x + box.width / 2, to.y + to.height / 2, { steps: 40 });
    await expect(link).toBeVisible();
  });

  test('the keyboard can go straight on into a menu', async ({ page }) => {
    await page.emulateMedia({ reducedMotion: 'no-preference' });
    await page.goto('./');
    await page.locator('header .top').first().focus();
    await page.keyboard.press('Tab');
    await expect(page.locator('header .panel a').first()).toBeFocused();
  });
});

const help = ['', 'install/', 'first-beat/', 'save-and-export/', 'write-notes/', 'drum-parts/', 'fix-a-problem/'];

for (const path of help.map((name) => `help/${name}`)) {
  test(`/${path} fits the screen, loads its pictures and passes an accessibility scan`, async ({ page }) => {
    await page.goto(`./${path}`);
    for (const picture of await page.locator('img:visible').all()) {
      await picture.scrollIntoViewIfNeeded();
      await expect.poll(() => picture.evaluate((image) => image.naturalWidth)).toBeGreaterThan(0);
    }
    const wider = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
    expect(wider).toBeLessThanOrEqual(0);
    const { violations } = await new AxeBuilder({ page }).analyze();
    expect(violations.map((v) => `${v.id}: ${v.help} (${v.nodes.map((n) => n.target).join('; ')})`)).toEqual([]);
  });
}

const guides = help.slice(1);
const order = ['install/', 'first-beat/', 'drum-parts/', 'write-notes/', 'save-and-export/', 'fix-a-problem/'];
const wide = (page) => page.viewportSize().width > 860;

test('the help page leads to all six guides and to every one of their sections', async ({ page }) => {
  await page.goto('./help/');
  const hrefs = await page.locator('main a').evaluateAll((all) => all.map((one) => one.getAttribute('href')));
  for (const name of guides) expect(hrefs).toContain(`/echea/help/${name}`);
  const sections = hrefs.filter((href) => href.includes('#'));
  let headings = 0;
  for (const name of guides) {
    await page.goto(`./help/${name}`);
    for (const heading of await page.locator('article > h2').all()) {
      headings += 1;
      expect(sections).toContain(`/echea/help/${name}#${await heading.getAttribute('id')}`);
    }
  }
  expect(sections.length).toBe(headings);
});

test('each guide has the list of guides beside it, or behind a button on a narrow screen', async ({ page }) => {
  for (const name of guides) {
    await page.goto(`./help/${name}`);
    const list = page.locator(wide(page) ? '.side' : '.topics nav');
    if (!wide(page)) {
      await expect(page.locator('.side')).toBeHidden();
      await expect(list).toBeHidden();
      await page.getByText('Help topics', { exact: true }).click();
    }
    await expect(list).toBeVisible();
    await expect(list.locator('a[aria-current="page"]')).toHaveAttribute('href', `/echea/help/${name}`);
    const inPage = await page.locator('article > h2').evaluateAll((all) => all.map((one) => `#${one.id}`));
    const listed = await list.locator('.secs a').evaluateAll((all) => all.map((one) => one.getAttribute('href').replace(/^[^#]*/, '')));
    expect(listed).toEqual(inPage);
  }
});

test('each guide links to the one before it and the one after', async ({ page }) => {
  for (const [at, name] of order.entries()) {
    await page.goto(`./help/${name}`);
    const links = page.getByRole('navigation', { name: 'Previous and next' }).getByRole('link');
    const expected = [order[at - 1], order[at + 1]].filter(Boolean).map((one) => `/echea/help/${one}`);
    expect(await links.evaluateAll((all) => all.map((one) => one.getAttribute('href')))).toEqual(expected);
  }
});

test('no help page is wider than a small phone', async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 640 });
  for (const name of help) {
    await page.goto(`./help/${name}`);
    const wider = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
    expect(wider, name).toBeLessThanOrEqual(0);
  }
});

test.describe('help without scripts', () => {
  test.use({ javaScriptEnabled: false });

  test('the list of guides still opens', async ({ page }) => {
    test.skip(wide(page), 'the list is always shown on a wide screen');
    await page.goto('./help/write-notes/');
    await page.getByText('Help topics', { exact: true }).click();
    await expect(page.locator('.topics nav')).toBeVisible();
  });
});

test('the header marks Help on every help page, and the guide being read', async ({ page }) => {
  for (const name of help) {
    await page.goto(`./help/${name}`);
    await expect(page.locator('header .top.here')).toHaveText('Help');
    await expect(page.locator('header a[aria-current="page"]')).toHaveAttribute('href', `/echea/help/${name}`);
  }
});

test('the first beat guide keeps its own opening sentence', async ({ page }) => {
  await page.goto('./help/first-beat/');
  await expect(page.locator('article .lead')).toHaveText('You will make a two-bar beat with a bass line, and save it as a sound file.');
});

test('the help pages call a clip a clip, as the app does', async ({ page }) => {
  for (const name of help) {
    await page.goto(`./help/${name}`);
    expect(await page.locator('main').textContent(), name).not.toMatch(/\b(a|the|this) part\b(?! of)/i);
  }
});

test('the first beat guide shows the new track menu and the bass line', async ({ page }) => {
  await page.goto('./help/first-beat/');
  await expect(page.locator('main img[src*="add-track-"]:visible')).toBeVisible();
  await expect(page.locator('main img[src*="bass-line-"]:visible')).toBeVisible();
});

test('on a phone a help page shows each picture large enough to read', async ({ page }) => {
  test.skip(!phone(page), 'a wide screen shows the whole picture');
  await page.goto('./help/drum-parts/');
  for (const picture of await page.locator('main .pic[aria-label] img:visible').all()) {
    expect((await picture.boundingBox()).width).toBeGreaterThan(page.viewportSize().width * 1.4);
  }
  expect(await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)).toBeLessThanOrEqual(0);
});

for (const path of ['', 'features/', 'help/drum-parts/']) {
  test(`/${path} keeps room for each picture before it has loaded`, async ({ page }) => {
    // A picture that takes its room only once it arrives moves what is below it from under a tap.
    await page.route('**/*.webp', () => {});
    await page.goto(`./${path}`, { waitUntil: 'domcontentloaded' });
    const heights = await page.locator('main img:visible, .pair img').evaluateAll((all) =>
      all.filter((i) => getComputedStyle(i).display !== 'none').map((i) => i.getBoundingClientRect().height),
    );
    expect(heights.length).toBeGreaterThan(0);
    for (const height of heights) expect(height).toBeGreaterThan(30); // the shortest, the length menu, is 48px
    await page.unrouteAll({ behavior: 'ignoreErrors' });
  });
}

for (const path of ['features/', 'performance/', 'technical/', 'roadmap/', 'changelog/']) {
  test(`the subject of /${path} sits beside the title, or under it on a narrow screen`, async ({ page }) => {
    await page.goto(`./${path}`);
    const words = await page.locator('.banner .say').boundingBox();
    const subject = await page.locator('.banner .show').boundingBox();
    if (page.viewportSize().width > 860) expect(subject.x).toBeGreaterThan(words.x + words.width);
    else expect(subject.y).toBeGreaterThanOrEqual(words.y + words.height);
  });
}

test('what moved to the top of a page is not on it a second time', async ({ page }) => {
  await page.goto('./performance/');
  await expect(page.locator('.budget')).toHaveCount(1);
  await page.goto('./technical/');
  await expect(page.getByText('pub trait Device')).toHaveCount(1);
  await page.goto('./roadmap/');
  await expect(page.getByRole('heading', { name: 'Coming next' })).toHaveCount(1);
});

test('the header links to the roadmap and the changelog', async ({ page }) => {
  for (const path of ['roadmap/', 'changelog/']) {
    await expect(page.locator(`header a[data-page="${path}"]`)).toHaveAttribute('href', `/echea/${path}`);
  }
});

test('the changelog page shows every line of CHANGELOG.md, in its order', async ({ page }) => {
  // Everything under the first version's heading, but the closing pointer to the full list.
  const log = readFileSync('../CHANGELOG.md', 'utf8');
  const written = log.slice(log.search(/^## /m)).split('\n').filter((line) => line && !/^(## |\[)/.test(line));
  expect(written.length).toBeGreaterThan(0);
  await page.goto('./changelog/');
  await expect(page.locator('.log :is(h3, p, li)')).toHaveText(written.map((line) => line.replace(/^(### |- )/, '')));
});

for (const path of ['', 'features/', 'compare/', 'performance/', 'technical/', 'changelog/', 'roadmap/']) {
  test(`neighbouring strips of /${path} have different backgrounds, and smaller headings than the top`, async ({ page }) => {
    await page.goto(`./${path}`);
    const strips = await page.locator('main > :is(div.banner, div.hero, section)').evaluateAll((all) =>
      all.map((strip) => getComputedStyle(strip).backgroundColor),
    );
    for (let at = 1; at < strips.length; at++) expect(strips[at]).not.toBe(strips[at - 1]);
    const size = (heading) => Number.parseFloat(getComputedStyle(heading).fontSize);
    const top = await page.locator('h1').evaluate(size);
    for (const heading of await page.locator('main > section > .in h2, main > section > .in > .head h2, main > section > .in > .mid h2').all()) {
      // The two figures on the home page are larger than a heading, but not than the top one.
      const figure = await heading.evaluate((h) => h.closest('.doors') !== null);
      if (figure) expect(await heading.evaluate(size)).toBeLessThan(top);
      else expect(await heading.evaluate(size)).toBeLessThan(top * 0.75);
    }
    // The top strip keeps its contents clear of the grey one below it.
    const room = await page.locator('main > :is(div.banner, div.hero)').evaluate((strip) => Number.parseFloat(getComputedStyle(strip).paddingBottom));
    expect(room).toBeGreaterThanOrEqual(64);
  });
}

for (const path of ['', 'features/', 'help/']) {
  test(`the logo sits beside the name on /${path} and follows the theme`, async ({ page }) => {
    await page.goto(`./${path}`);
    const mark = page.locator('header .name svg.mark');
    await expect(mark).toBeVisible();
    await expect(page.locator('header .name')).toHaveAccessibleName('Echea');
    const inner = () => mark.locator('circle').last().evaluate((circle) => getComputedStyle(circle).fill);
    const first = await inner();
    await page.locator('#theme').click();
    await expect.poll(inner).not.toBe(first);
    expect((await page.locator('header').boundingBox()).height).toBeLessThanOrEqual(53);
  });
}

test('the roadmap is a timeline: three stages, side by side on a computer and one under another on a phone', async ({ page }) => {
  await page.goto('./roadmap/');
  const stages = page.locator('.road .era');
  await expect(stages.locator('h2')).toHaveText(['Coming next', 'After that', 'Later']);
  const boxes = await stages.evaluateAll((all) => all.map((stage) => stage.getBoundingClientRect().toJSON()));
  for (let at = 1; at < boxes.length; at++) {
    if (page.viewportSize().width > 860) expect(boxes[at].x).toBeGreaterThanOrEqual(boxes[at - 1].right - 1);
    else expect(boxes[at].y).toBeGreaterThanOrEqual(boxes[at - 1].bottom - 1);
  }
  // On a computer, one lane is level across all the stages.
  if (page.viewportSize().width > 860) {
    const level = await page.locator('.road .lane[data-lane="sounds"]').evaluateAll((all) => all.map((lane) => Math.round(lane.getBoundingClientRect().y)));
    expect(level.length).toBe(3);
    expect(new Set(level).size).toBe(1);
  }
  // The further off a thing is, the paler it is drawn.
  const grounds = await Promise.all([0, 1, 2].map((at) => stages.nth(at).locator('.clip').first().evaluate((clip) => getComputedStyle(clip).backgroundColor)));
  expect(new Set(grounds).size).toBe(3);
  // Each part of a stage is named, for those who do not see the lanes.
  for (const lane of await page.locator('.road .lane').all()) await expect(lane.locator('h3')).toHaveCount(1);
  // What is in the app already is not still to come.
  await expect(page.locator('.road')).not.toContainText(/distortion|crush/i);
});

test('the changelog’s picture counts the changes in each part, from CHANGELOG.md', async ({ page }) => {
  const log = readFileSync('../CHANGELOG.md', 'utf8');
  const first = log.slice(log.search(/^## /m)).split(/^## /m)[1];
  const parts = first.split(/^### /m).slice(1).map((part) => {
    const lines = part.split('\n');
    return `${lines[0]} ${lines.filter((line) => line.startsWith('- ')).length}`;
  });
  await page.goto('./changelog/');
  await expect(page.locator('.banner .show li')).toHaveCount(parts.length);
  for (const [at, part] of parts.entries()) {
    const row = page.locator('.banner .show li').nth(at);
    await expect(row).toHaveText(new RegExp(part.replace(/ (\d+)$/, '\\s*$1')));
    await expect(row.locator('i')).toHaveCount(Number(part.split(' ').at(-1)));
  }
});

test('the roadmap lists everything planned, by part of Echea', async ({ page }) => {
  const { planned } = await import('../src/planned.js');
  const items = planned.flatMap(([, , all]) => all);
  expect(items.length).toBeGreaterThan(100);
  expect(new Set(items).size).toBe(items.length);
  await page.goto('./roadmap/');
  const groups = page.locator('#all .list section');
  await expect(groups.locator('h3')).toHaveText(planned.map(([name, , all]) => `${name} ${all.length}`));
  await expect(groups.locator('li')).toHaveText(items);
  // On a phone each part opens when it is pressed. A computer shows them all.
  const first = groups.first().locator('li').first();
  if (page.viewportSize().width > 640) await expect(first).toBeVisible();
  else {
    await expect(first).toBeHidden();
    await groups.first().locator('summary').click();
    await expect(first).toBeVisible();
  }
});

for (const path of ['', 'features/', 'compare/', 'performance/', 'technical/', 'roadmap/', 'changelog/', '404.html', 'help/',
  ...readdirSync('src/pages/help').filter((file) => file !== 'index.astro').map((file) => `help/${file.replace('.astro', '/')}`)]) {
  test(`no heading on /${path} ends with a full stop`, async ({ page }) => {
    await page.goto(`./${path}`);
    const headings = await page.locator('h1, h2, h3, h4, h5, h6, summary').allTextContents();
    expect(headings.length).toBeGreaterThan(0);
    expect(headings.filter((words) => words.trim().endsWith('.'))).toEqual([]);
  });
}
