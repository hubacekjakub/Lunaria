import { expect, test, type Page } from '@playwright/test';

const TINY_PNG = Buffer.from(
  'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==',
  'base64'
);

async function mockExternalTiles(page: Page): Promise<void> {
  await page.route('https://ags.cuzk.gov.cz/**', (route) =>
    route.fulfill({
      status: 200,
      contentType: 'image/png',
      body: TINY_PNG,
    })
  );
}

async function waitReady(page: Page): Promise<void> {
  const shell = page.locator('.shell');
  await expect(shell).toHaveAttribute('data-status', 'ready', { timeout: 30_000 });
  await expect(shell).toHaveAttribute('data-computing', 'false', { timeout: 30_000 });
}

interface Rect {
  x: number;
  y: number;
  width: number;
  height: number;
}

function overlaps(a: Rect, b: Rect, tolerance = 1): boolean {
  return (
    a.x < b.x + b.width - tolerance &&
    a.x + a.width > b.x + tolerance &&
    a.y < b.y + b.height - tolerance &&
    a.y + a.height > b.y + tolerance
  );
}

test.describe('Lunaria Mobile UI/UX & Occluded Viewfinder', () => {
  test.use({ viewport: { width: 393, height: 851 }, hasTouch: true });

  test('starts with ControlRail closed, zero HUD/PiP/scrubber collisions, and visible CC BY 4.0 attribution', async ({
    page,
  }) => {
    await mockExternalTiles(page);
    const pageErrors: string[] = [];
    page.on('pageerror', (err) => pageErrors.push(err.message));

    await page.goto('/?date=2026-12-23');
    await waitReady(page);

    const rail = page.locator('aside[aria-label="Shot Planner Controls"]');
    const status = page.getByTestId('stage-status');
    const menuBtn = page.getByRole('button', { name: 'Menu', exact: true });
    const calToggle = page.getByTestId('calendar-toggle');
    const tacticalBar = page.getByTestId('tactical-bar');
    const attribution = page.getByText('© ČÚZK (CC BY 4.0)');
    const pip = page.locator('aside[aria-label="3D Telephoto Camera Viewfinder"]');
    const scrubber = page.getByTestId('time-scrubber');

    await expect(rail).toBeHidden();
    await expect(status).toBeVisible();
    await expect(menuBtn).toBeVisible();
    await expect(calToggle).toBeVisible();
    await expect(tacticalBar).toBeVisible();
    await expect(attribution).toBeVisible();
    await expect(pip).toBeVisible();
    await expect(scrubber).toBeVisible();

    const sBox = await status.boundingBox();
    const mBox = await menuBtn.boundingBox();
    const cBox = await calToggle.boundingBox();
    const aBox = await attribution.boundingBox();
    const tBox = await tacticalBar.boundingBox();
    const pBox = await pip.boundingBox();
    const scBox = await scrubber.boundingBox();

    expect(sBox && mBox && cBox && aBox && tBox && pBox && scBox).toBeTruthy();
    if (sBox && mBox && cBox && aBox && tBox && pBox && scBox) {
      // Zero collisions among top controls.
      expect(overlaps(sBox, mBox), 'stage-status overlaps Menu').toBe(false);
      expect(overlaps(sBox, cBox), 'stage-status overlaps calendar-toggle').toBe(false);
      expect(overlaps(sBox, tBox), 'stage-status overlaps tactical-bar').toBe(false);
      expect(overlaps(cBox, aBox), 'calendar-toggle overlaps attribution').toBe(false);
      expect(overlaps(cBox, tBox), 'calendar-toggle overlaps tactical-bar').toBe(false);
      expect(overlaps(aBox, tBox), 'attribution overlaps tactical-bar').toBe(false);

      // Attribution not buried under PiP or TimeScrubber.
      expect(overlaps(aBox, pBox), 'attribution overlaps CameraPip').toBe(false);
      expect(overlaps(aBox, scBox), 'attribution overlaps TimeScrubber').toBe(false);

      // CameraPip sits strictly ABOVE TimeScrubber.
      expect(pBox.y + pBox.height).toBeLessThanOrEqual(scBox.y + 2);
      expect(overlaps(pBox, scBox), 'CameraPip overlaps TimeScrubber').toBe(false);
    }

    // All 4 tactical buttons stay inside the viewport.
    for (const label of ['Stand Here', 'Shoot This', 'Snap', 'Trails']) {
      const btn = tacticalBar.getByRole('button', { name: label });
      await expect(btn).toBeVisible();
      const box = await btn.boundingBox();
      expect(box && box.x >= 0 && box.x + box.width <= 393).toBe(true);
    }

    // Event-focused scrubber controls (sparkline + nudge steppers) visible and non-overlapping.
    const sparkline = page.getByTestId('day-sparkline');
    const nudgeBack = page.getByTestId('nudge-back');
    const nudgeFwd = page.getByTestId('nudge-fwd');
    await expect(sparkline).toBeVisible();
    await expect(nudgeBack).toBeVisible();
    await expect(nudgeFwd).toBeVisible();
    const nbBox = await nudgeBack.boundingBox();
    const nfBox = await nudgeFwd.boundingBox();
    expect(nbBox && nfBox && !overlaps(nbBox, nfBox), 'nudge buttons should not overlap').toBe(true);

    // All 4 focal chips are clickable and update vFOV cleanly.
    const chips = pip.locator('.focal-chips button');
    await expect(chips).toHaveCount(4);
    for (const [mm, vfov] of [
      ['70', 'vFOV 19.46°'],
      ['200', 'vFOV 6.87°'],
      ['300', 'vFOV 4.58°'],
      ['600', 'vFOV 2.29°'],
    ] as const) {
      await chips.filter({ hasText: new RegExp(`^${mm}$`) }).click();
      await expect(pip.locator('.pip-title')).toContainText(`${mm} mm`);
      await expect(pip.locator('.pip-title')).toContainText(vfov);
    }

    expect(pageErrors, 'unexpected page errors').toEqual([]);
  });

  test('opens ControlRail on Menu tap, closes via scrim, and supports Calendar mutual exclusion', async ({
    page,
  }) => {
    await mockExternalTiles(page);
    await page.goto('/?date=2026-12-23');
    await waitReady(page);

    const rail = page.locator('aside[aria-label="Shot Planner Controls"]');
    const scrim = page.locator('.mobile-scrim');
    const drawer = page.getByTestId('calendar-drawer');

    await page.getByRole('button', { name: 'Menu', exact: true }).click();
    await expect(rail).toBeVisible();
    await expect(scrim).toBeVisible();

    await scrim.click({ position: { x: 10, y: 200 } });
    await expect(rail).toBeHidden();
    await expect(scrim).toBeHidden();

    // Open calendar drawer, verify scrim shows and tapping Hide closes cleanly.
    await page.getByTestId('calendar-toggle').click();
    await expect(drawer).toBeVisible();
    await expect(scrim).toBeVisible();
    await drawer.getByRole('button', { name: 'Hide' }).click();
    await expect(drawer).toBeHidden();
  });

  test('minimizes and restores CameraPip on mobile without losing focal state', async ({ page }) => {
    await mockExternalTiles(page);
    await page.goto('/?date=2026-12-23');
    await waitReady(page);

    const pip = page.locator('aside[aria-label="3D Telephoto Camera Viewfinder"]');
    const minBtn = page.getByTestId('pip-minimize-btn');
    await expect(minBtn).toBeVisible();

    const expandedBox = await pip.boundingBox();
    await minBtn.click();
    await expect(pip).toHaveClass(/minimized/);
    const minBox = await pip.boundingBox();
    expect(expandedBox && minBox && minBox.height < expandedBox.height / 2).toBe(true);

    // Restore via the header Show button.
    await page.getByTestId('pip-restore-btn').click();
    await expect(pip).not.toHaveClass(/minimized/);
    await expect(pip.locator('.pip-title')).toContainText('300 mm');
  });

  test('flags blocked valley LOS on Praděd with badge + X-Ray toggle, clear spot stays unflagged', async ({
    page,
  }) => {
    await mockExternalTiles(page);
    await page.goto('/?locality=praded&date=2026-12-25');
    await waitReady(page);

    const mapCanvas = page.locator('.maplibregl-canvas');
    const box = await mapCanvas.boundingBox();
    expect(box).toBeTruthy();

    // Probe a couple of SE positions on mobile viewport to hit the blocked Bílá Opava valley slope.
    let sawBlocked = false;
    const badge = page.getByTestId('pip-los-badge');
    const xrayBtn = page.getByTestId('pip-xray-toggle');
    for (const [fx, fy] of [
      [0.64, 0.45],
      [0.68, 0.47],
      [0.72, 0.49],
      [0.61, 0.44],
    ]) {
      await page.mouse.click(box!.x + box!.width * fx, box!.y + box!.height * fy);
      await page.waitForTimeout(400);
      if (await badge.isVisible()) {
        sawBlocked = true;
        break;
      }
    }
    expect(sawBlocked, 'expected blocked valley spot to show LOS badge').toBe(true);
    await expect(badge).toContainText(/(Terrain|Canopy) Blocked/);
    await expect(xrayBtn).toBeVisible();
    await xrayBtn.click();
    await expect(xrayBtn).toHaveClass(/active/);
    await expect(xrayBtn).toContainText('X-Ray On');

    // Clear ranked spot on Pálava should have no blocked badge.
    await page.goto('/?locality=palava&date=2026-12-23');
    await waitReady(page);
    await expect(badge).toBeHidden();
  });
});
