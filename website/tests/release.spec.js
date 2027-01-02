import AxeBuilder from '@axe-core/playwright';
import { expect, test } from '@playwright/test';

// The site as it will be once a version is published. playwright.config.js builds
// it with a made-up version and serves it beside the site as it is today.
test.use({ baseURL: 'http://localhost:4322/echea/' });

const file = 'https://github.com/finnmaguire1998/echea/releases/download/v9.9.9/Echea-9.9.9.dmg';

test('the home page offers the download, beside the way to open it', async ({ page }) => {
  await page.goto('./');
  await expect(page.getByRole('link', { name: 'Download for Mac' })).toHaveAttribute('href', file);
  await expect(page.locator('main')).toContainText('Version 9.9.9, for Macs with Apple silicon');
  await page.getByRole('link', { name: 'How to open it the first time' }).click();
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('Install and open Echea');
});

test('the install guide shows how to download and open the app', async ({ page }) => {
  await page.goto('./help/install/');
  await expect(page.getByRole('link', { name: 'Download Echea 9.9.9' })).toHaveAttribute('href', file);
  await expect(page.locator('main')).toContainText('Open Anyway');
  await expect(page.locator('main')).toContainText('cargo run --release');
});

for (const path of ['', 'features/', 'compare/', 'performance/', 'technical/', 'roadmap/', 'changelog/', 'help/', 'help/install/', '404.html']) {
  test(`/${path} no longer says there is no download`, async ({ page }) => {
    await page.goto(`./${path}`);
    await expect(page.locator('body')).not.toContainText(/no download yet|Coming soon\.|isn't out yet|app you can download today/i);
  });
}

for (const path of ['', 'help/install/']) {
  test(`an accessibility scan of the released /${path} finds no fault`, async ({ page }) => {
    await page.goto(`./${path}`);
    const { violations } = await new AxeBuilder({ page }).analyze();
    expect(violations.map((v) => `${v.id}: ${v.help}`)).toEqual([]);
    const wider = await page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
    expect(wider).toBeLessThanOrEqual(0);
  });
}
