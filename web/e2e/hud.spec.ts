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

test.describe('Lunaria Moonlight Tactical Console (Phase 2)', () => {
  test('loads real palava.v1.lpk cleanly with zero errors and CC BY 4.0 attribution', async ({
    page,
  }) => {
    await mockExternalTiles(page);
    const consoleErrors: string[] = [];
    const pageErrors: string[] = [];

    page.on('console', (msg) => {
      if (msg.type() === 'error') consoleErrors.push(msg.text());
    });
    page.on('pageerror', (err) => {
      pageErrors.push(err.message);
    });

    await page.goto('/');
    await waitReady(page);
    await expect(page.getByText('© ČÚZK (CC BY 4.0)')).toBeVisible();
    await expect(page.getByTestId('ranked-spots').locator('button')).toHaveCount(5);

    expect(consoleErrors, 'unexpected console errors').toEqual([]);
    expect(pageErrors, 'unexpected page errors').toEqual([]);
  });

  test('enforces separate canvas hosts, right rail, bottom-right PiP, and non-overlapping time scrubber', async ({
    page,
  }) => {
    await mockExternalTiles(page);
    await page.goto('/');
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

    // Hard Architectural Boundary #1: separate non-nested canvas hosts.
    expect(await mapHost.locator('[data-canvas="three-webgpu"]').count()).toBe(0);

    const mapBox = await mapStage.boundingBox();
    const railBox = await controlRail.boundingBox();
    const pipBox = await cameraPip.boundingBox();
    const horizonBox = await horizonSvg.boundingBox();
    const scrubberBox = await timeScrubber.boundingBox();

    expect(mapBox && railBox && pipBox && horizonBox && scrubberBox).toBeTruthy();
    if (mapBox && railBox && pipBox && horizonBox && scrubberBox) {
      // Right rail sits to the right of the map viewport.
      expect(railBox.x).toBeGreaterThanOrEqual(mapBox.x + mapBox.width - 2);

      // 360° horizon chart sits inside the right control rail.
      expect(horizonBox.x).toBeGreaterThanOrEqual(railBox.x - 1);
      expect(horizonBox.x + horizonBox.width).toBeLessThanOrEqual(railBox.x + railBox.width + 1);

      // Camera PiP sits bottom-right of map viewport.
      expect(pipBox.x).toBeGreaterThan(mapBox.x + mapBox.width / 2);
      expect(pipBox.y).toBeGreaterThan(mapBox.y + mapBox.height / 2);
      expect(pipBox.x + pipBox.width).toBeLessThanOrEqual(railBox.x + 2);

      // Bottom time scrubber does not overlap the Camera PiP on desktop viewport.
      expect(scrubberBox.x + scrubberBox.width).toBeLessThanOrEqual(pipBox.x + 2);
    }
  });

  test('interactive time scrubber auto-snaps, scrubs live, and controls recompute cleanly', async ({
    page,
  }) => {
    await mockExternalTiles(page);
    await page.goto('/');
    await waitReady(page);

    const utcLabel = page.getByTestId('scrubber-utc');
    const initialUtc = await utcLabel.textContent();
    expect(initialUtc).toMatch(/\d{2}:\d{2}:\d{2} UTC/);

    // Manually scrub the time slider and verify displayed UTC updates.
    const slider = page.locator('#time-slider');
    const min = Number(await slider.getAttribute('min'));
    await slider.fill(String(min + 300));
    const scrubbedUtc = await utcLabel.textContent();
    expect(scrubbedUtc).not.toBe(initialUtc);

    // Click Snap t* to return to optimal alignment time.
    await page.getByRole('button', { name: 'Snap t*' }).click();
    await expect(utcLabel).toHaveText(initialUtc!);

    // Adjust lens slider -> updates PiP header vFOV.
    await page.locator('#focal-mm').fill('600');
    await expect(page.locator('.pip-title')).toContainText('600 mm');
    await expect(page.locator('.pip-title')).toContainText('vFOV 2.29°');

    // Toggle trails-only mode (triggers recompute without error).
    await page.locator('#trails-only').check();
    await waitReady(page);

    // Expand / shrink PiP & hide / reopen right menu.
    // Expand / shrink PiP & verify no overlap with time scrubber when expanded.
    const cameraPip = page.locator('aside[aria-label="3D Telephoto Camera Viewfinder"]');
    const pipCanvas = cameraPip.locator('[data-canvas="three-webgpu"] canvas');
    await expect(pipCanvas).toBeVisible();
    const pipCanvasBox = await pipCanvas.boundingBox();
    expect(pipCanvasBox && pipCanvasBox.width > 100 && pipCanvasBox.height > 80).toBeTruthy();

    const timeScrubber = page.getByTestId('time-scrubber');
    await cameraPip.getByRole('button', { name: 'Expand' }).click();
    await expect(cameraPip).toHaveClass(/expanded/);
    await expect(timeScrubber).toHaveClass(/pip-expanded/);
    await page.waitForTimeout(240);
    const expPipBox = await cameraPip.boundingBox();
    const expScrubberBox = await timeScrubber.boundingBox();
    expect(expPipBox && expScrubberBox).toBeTruthy();
    if (expPipBox && expScrubberBox) {
      expect(expScrubberBox.x + expScrubberBox.width).toBeLessThanOrEqual(expPipBox.x + 2);
    }
    await cameraPip.getByRole('button', { name: 'Shrink' }).click();
    await expect(cameraPip).not.toHaveClass(/expanded/);

    await page.getByRole('button', { name: 'Hide' }).click();
    await expect(page.locator('aside[aria-label="Shot Planner Controls"]')).toBeHidden();
    await page.getByRole('button', { name: 'Menu' }).click();
    await expect(page.locator('aside[aria-label="Shot Planner Controls"]')).toBeVisible();
  });

  test('switches locality to Trosky and updates landmark, 3D viewfinder, and ranked spots', async ({
    page,
  }) => {
    await mockExternalTiles(page);
    await page.goto('/');
    await waitReady(page);

    await page.locator('#locality-select').selectOption('trosky');
    await waitReady(page);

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

    await page.goto('/');
    await waitReady(page);

    const mapHost = page.locator('[data-canvas="maplibre-webgl2"]');
    await expect(mapHost).toHaveAttribute('data-map-mode', 'fallback-2d');

    const fallbackCanvas = page.locator('canvas[data-canvas="fallback-2d"]');
    await expect(fallbackCanvas).toBeVisible();
    const box = await fallbackCanvas.boundingBox();
    expect(box && box.width > 200 && box.height > 200).toBeTruthy();

    await expect(page.getByText('2D Map Fallback')).toBeVisible();

    if (box) {
      await page.mouse.click(box.x + box.width * 0.45, box.y + box.height * 0.45);
      await waitReady(page);
    }

    expect(pageErrors, 'unexpected uncaught page errors in fallback mode').toEqual([]);
  });
});
