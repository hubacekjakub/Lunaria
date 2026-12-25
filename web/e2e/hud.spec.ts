import { expect, test, type Page } from '@playwright/test';

// Tiny 1×1 transparent PNG so external ČÚZK WMTS tiles never fail or slow offline E2E tests.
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

test.describe('Lunaria Phase 5 — Real Dates, Calendar, Horizon Timeline & Dual-Pin UX', () => {
  test('opens on today’s real Europe/Prague date with zero errors and CC BY 4.0 attribution', async ({
    page,
  }) => {
    await mockExternalTiles(page);
    const consoleErrors: string[] = [];
    const pageErrors: string[] = [];
    page.on('console', (msg) => {
      if (msg.type() === 'error') consoleErrors.push(msg.text());
    });
    page.on('pageerror', (err) => pageErrors.push(err.message));

    await page.goto('/');
    await waitReady(page);
    await expect(page.getByText('© ČÚZK (CC BY 4.0)')).toBeVisible();

    const expectedToday = new Intl.DateTimeFormat('en-CA', {
      timeZone: 'Europe/Prague',
      year: 'numeric',
      month: '2-digit',
      day: '2-digit',
    }).format(new Date());
    expect(page.url()).toContain(`date=${expectedToday}`);
    expect(page.url()).not.toContain('body=sun');

    // Moon-only UX: no Sun toggle button in the control rail.
    await expect(page.getByRole('button', { name: 'Sun', exact: true })).toHaveCount(0);

    // Calendar button sits directly BELOW LUNARIA · <Target>.
    const statusBox = await page.getByTestId('stage-status').boundingBox();
    const calToggleBox = await page.getByTestId('calendar-toggle').boundingBox();
    expect(statusBox && calToggleBox).toBeTruthy();
    if (statusBox && calToggleBox) {
      expect(calToggleBox.y).toBeGreaterThanOrEqual(statusBox.y + statusBox.height - 2);
    }

    expect(consoleErrors, 'unexpected console errors').toEqual([]);
    expect(pageErrors, 'unexpected page errors').toEqual([]);
  });

  test('enforces separate canvas hosts, full-width bottom timeline, and non-overlapping PiP above it', async ({
    page,
  }) => {
    await mockExternalTiles(page);
    await page.goto('/?date=2026-12-23');
    await waitReady(page);

    const mapStage = page.locator('section[aria-label="Map View"]');
    const controlRail = page.locator('aside[aria-label="Shot Planner Controls"]');
    const cameraPip = page.locator('aside[aria-label="3D Telephoto Camera Viewfinder"]');
    const horizonSvg = page.locator('svg[aria-label*="horizon profile"]');
    const timeScrubber = page.getByTestId('time-scrubber');
    const mapHost = page.locator('[data-canvas="maplibre-webgl2"]');
    const pipHost = page.locator('[data-canvas="three-webgpu"]');

    await expect(mapHost).toBeVisible();
    await expect(pipHost).toBeVisible();
    await expect(timeScrubber).toBeVisible();
    await expect(horizonSvg).toBeVisible();
    await expect(page.getByTestId('ranked-spots').locator('button')).toHaveCount(5);

    // 1-click "Open in Google Maps" links expose exact picked camera coordinates.
    const gmapsHrefRe = /^https:\/\/www\.google\.com\/maps\/search\/\?api=1&query=\d+\.\d+,\d+\.\d+$/;
    const railMaps = page.getByTestId('open-google-maps');
    const pipMaps = page.getByTestId('pip-google-maps');
    await expect(railMaps).toBeVisible();
    await expect(railMaps).toHaveAttribute('target', '_blank');
    await expect(railMaps).toHaveAttribute('href', gmapsHrefRe);
    await expect(pipMaps).toBeVisible();
    await expect(pipMaps).toHaveAttribute('target', '_blank');
    await expect(pipMaps).toHaveAttribute('href', gmapsHrefRe);

    // Hard Architectural Boundary #1: separate non-nested canvas hosts.
    expect(await mapHost.locator('[data-canvas="three-webgpu"]').count()).toBe(0);

    // Pre-calculated horizon-proximity zone pills are rendered on the bottom bar.
    expect(await page.getByTestId('horizon-window-pills').locator('button').count()).toBeGreaterThanOrEqual(1);

    const mapBox = await mapStage.boundingBox();
    const railBox = await controlRail.boundingBox();
    const pipBox = await cameraPip.boundingBox();
    const scrubberBox = await timeScrubber.boundingBox();
    expect(mapBox && railBox && pipBox && scrubberBox).toBeTruthy();
    if (mapBox && railBox && pipBox && scrubberBox) {
      // Full-width bottom timeline spans across the entire map stage width.
      expect(scrubberBox.width).toBeGreaterThan(mapBox.width * 0.9);
      // Camera PiP sits strictly ABOVE the full-width bottom timeline.
      expect(pipBox.y + pipBox.height).toBeLessThanOrEqual(scrubberBox.y + 4);
      // Expanded Camera PiP also stays strictly ABOVE the timeline.
      await cameraPip.getByRole('button', { name: 'Expand' }).click();
      await page.waitForTimeout(240);
      const expPipBox = await cameraPip.boundingBox();
      expect(expPipBox && expPipBox.y + expPipBox.height <= scrubberBox.y + 4).toBeTruthy();
      await cameraPip.getByRole('button', { name: 'Shrink' }).click();
    }
  });

  test('left expandable Lunar Calendar opens & hides instantly below LUNARIA, shows Moon phases & alignment tiers', async ({
    page,
  }) => {
    await mockExternalTiles(page);
    await page.goto('/?date=2026-12-23');
    await waitReady(page);

    const statusBar = page.getByTestId('stage-status');
    const toggleBtn = page.getByTestId('calendar-toggle');
    await expect(statusBar).toBeVisible();
    await expect(toggleBtn).toBeVisible();

    // Measure actual in-page click -> calendar DOM frame time (excludes Playwright IPC overhead).
    const openMs = await page.evaluate(
      () =>
        new Promise<number>((resolve) => {
          const btn = document.querySelector<HTMLButtonElement>('[data-testid="calendar-toggle"]');
          if (!btn) throw new Error('calendar toggle missing');
          const t0 = performance.now();
          btn.click();
          requestAnimationFrame(() => {
            const visible = !!document.querySelector('[data-testid="calendar-drawer"]');
            if (!visible) throw new Error('calendar drawer not mounted on first frame');
            resolve(performance.now() - t0);
          });
        })
    );
    const drawer = page.getByTestId('calendar-drawer');
    await expect(drawer).toBeVisible();
    expect(openMs, `calendar open first-frame should be instant (was ${openMs.toFixed(1)} ms)`).toBeLessThan(120);

    // LUNARIA status bar stays permanently visible above the expanded calendar drawer.
    await expect(statusBar).toBeVisible();
    const statusBox = await statusBar.boundingBox();
    const drawerBox = await drawer.boundingBox();
    expect(statusBox && drawerBox).toBeTruthy();
    if (statusBox && drawerBox) {
      expect(drawerBox.y).toBeGreaterThanOrEqual(statusBox.y + statusBox.height - 2);
    }

    const cells = page.getByTestId('calendar-grid').locator('button.day-cell');
    await expect(cells).toHaveCount(31);
    await expect(drawer.locator('.day-cell.full-moon')).toHaveCount(1, { timeout: 10_000 });

    // Wait for async off-thread worker terrain-alignment sweep to color dots.
    await expect(async () => {
      const alignedCount = await drawer
        .locator(
          '.day-cell[data-alignment-tier="prime"], .day-cell[data-alignment-tier="strong"], .day-cell[data-alignment-tier="viable"]'
        )
        .count();
      expect(alignedCount).toBeGreaterThan(0);
    }).toPass({ timeout: 15_000 });

    // Clicking Full Moon jumps to 2026-12-24.
    await drawer.getByRole('button', { name: 'Full Moon' }).click();
    await waitReady(page);
    expect(page.url()).toContain('date=2026-12-24');

    const closeMs = await page.evaluate(
      () =>
        new Promise<number>((resolve) => {
          const drawerEl = document.querySelector('[data-testid="calendar-drawer"]');
          const hideBtn = Array.from(drawerEl?.querySelectorAll('button') ?? []).find(
            (b) => b.textContent?.trim() === 'Hide'
          );
          if (!hideBtn) throw new Error('Hide button missing');
          const t0 = performance.now();
          hideBtn.click();
          requestAnimationFrame(() => {
            const stillThere = !!document.querySelector('[data-testid="calendar-drawer"]');
            if (stillThere) throw new Error('calendar drawer still mounted after Hide');
            resolve(performance.now() - t0);
          });
        })
    );
    await expect(drawer).toBeHidden();
    expect(closeMs, `calendar hide first-frame should be instant (was ${closeMs.toFixed(1)} ms)`).toBeLessThan(100);
  });

  test('tactical bar toggles dual-pin Shoot This, Snap, Trails, and 24h/Zoom time scrubber', async ({
    page,
  }) => {
    await mockExternalTiles(page);
    await page.goto('/?date=2026-12-23');
    await waitReady(page);

    const bar = page.getByTestId('tactical-bar');
    await bar.getByRole('button', { name: 'Trails' }).click();
    await expect(bar.getByRole('button', { name: 'Trails' })).toHaveClass(/active/);

    await bar.getByRole('button', { name: 'Shoot This' }).click();
    await expect(bar.getByRole('button', { name: 'Shoot This' })).toHaveClass(/active/);

    // Switch back to Stand Here and test Event-Focused scrubber, mini 24h sparkline, nudge steppers & 24h toggle.
    await bar.getByRole('button', { name: 'Stand Here' }).click();
    const utcLabel = page.getByTestId('scrubber-utc');
    const initialUtc = await utcLabel.textContent();

    await expect(page.getByTestId('day-sparkline')).toBeVisible();
    const slider = page.locator('#time-slider');
    const eventMin = Number(await slider.getAttribute('min'));
    const eventMax = Number(await slider.getAttribute('max'));
    expect(eventMax - eventMin, 'event-focused slider should span < 4 hours').toBeLessThan(4 * 3600);

    // Fine nudge forward and snap back to t*.
    await page.getByTestId('nudge-fwd').click();
    expect(await utcLabel.textContent()).not.toBe(initialUtc);
    await page.getByRole('button', { name: 'Snap t*' }).click();
    await expect(utcLabel).toHaveText(initialUtc!);

    // Toggle to full 24h view and back to Event View.
    await page.getByTestId('timeline-mode-btn').click();
    await expect(page.getByTestId('timeline-mode-btn')).toHaveText('Event View');
    const fullSpan = Number(await slider.getAttribute('max')) - Number(await slider.getAttribute('min'));
    expect(fullSpan, '24h view slider should span >= 23 hours').toBeGreaterThanOrEqual(23 * 3600);

    await page.getByTestId('timeline-mode-btn').click();
    await expect(page.getByTestId('timeline-mode-btn')).toHaveText('24h View');
    const zoomedSpan = Number(await slider.getAttribute('max')) - Number(await slider.getAttribute('min'));
    expect(zoomedSpan).toBeLessThan(4 * 3600);

    await page.locator('#focal-mm').fill('600');
    await expect(page.locator('.pip-title')).toContainText('600 mm');
    await expect(page.locator('.pip-title')).toContainText('vFOV 2.29°');
  });

  test('switches locality to Trosky and updates landmark, 3D viewfinder, and ranked spots', async ({
    page,
  }) => {
    await mockExternalTiles(page);
    await page.goto('/?date=2026-12-23');
    await waitReady(page);

    await page.locator('#locality-select').selectOption('trosky');
    await waitReady(page);

    await expect(page.locator('#locality-select option')).toHaveCount(22);
    await expect(page.locator('.stage-status')).toContainText('Hrad Trosky');
    await expect(page.locator('.pip-telemetry .lm')).toContainText('Hrad Trosky');
    await expect(page.getByTestId('ranked-spots').locator('button').first()).toBeVisible();
  });

  test('falls back cleanly to 2D canvas map when WebGL2 context creation fails', async ({
    page,
  }) => {
    await mockExternalTiles(page);
    await page.addInitScript(() => {
      const orig = HTMLCanvasElement.prototype.getContext;
      HTMLCanvasElement.prototype.getContext = function (
        this: HTMLCanvasElement,
        type: string,
        ...args: unknown[]
      ) {
        if (type === 'webgl2' || type === 'webgl') {
          return null;
        }
        return (orig as (...a: unknown[]) => RenderingContext | null).call(this, type, ...args);
      } as typeof HTMLCanvasElement.prototype.getContext;
    });

    const pageErrors: string[] = [];
    page.on('pageerror', (err) => pageErrors.push(err.message));

    await page.goto('/?date=2026-12-23');
    await waitReady(page);

    const mapHost = page.locator('[data-canvas="maplibre-webgl2"]');
    await expect(mapHost).toHaveAttribute('data-map-mode', 'fallback-2d');
    const fallbackCanvas = page.locator('canvas[data-canvas="fallback-2d"]');
    await expect(fallbackCanvas).toBeVisible();
    await expect(page.getByText('2D Map Fallback')).toBeVisible();
    expect(pageErrors, 'unexpected uncaught page errors in fallback mode').toEqual([]);
  });
});
