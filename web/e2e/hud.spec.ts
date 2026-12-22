import { expect, test } from '@playwright/test';

test.describe('Lunaria Moonlight Tactical HUD (Phase 0 Baseline)', () => {
  test('loads cleanly with zero console or page errors and visible CC BY 4.0 attribution', async ({
    page,
  }) => {
    const consoleErrors: string[] = [];
    const pageErrors: string[] = [];

    page.on('console', (msg) => {
      if (msg.type() === 'error') consoleErrors.push(msg.text());
    });
    page.on('pageerror', (err) => {
      pageErrors.push(err.message);
    });

    await page.goto('/');

    await expect(page.getByText('© ČÚZK (CC BY 4.0)')).toBeVisible();
    await expect(page.getByText('LUNARIA').first()).toBeVisible();
    expect(consoleErrors, 'unexpected console errors').toEqual([]);
    expect(pageErrors, 'unexpected page errors').toEqual([]);
  });

  test('enforces separate canvas hosts and moonlight tactical layout geometry', async ({ page }) => {
    await page.goto('/');

    const mapStage = page.locator('section[aria-label="Map View"]');
    const controlRail = page.locator('aside[aria-label="Shot Planner Controls"]');
    const cameraPip = page.locator('aside[aria-label="3D Telephoto Camera Viewfinder"]');
    const horizonSvg = page.locator('svg[aria-label*="horizon profile"]');
    const mapHost = page.locator('[data-canvas="maplibre-webgl2"]');
    const pipHost = page.locator('[data-canvas="three-webgpu"]');

    await expect(mapStage).toBeVisible();
    await expect(controlRail).toBeVisible();
    await expect(cameraPip).toBeVisible();
    await expect(horizonSvg).toBeVisible();
    await expect(mapHost).toBeVisible();
    await expect(pipHost).toBeVisible();

    // Hard Architectural Boundary #1: separate, non-nested canvas hosts.
    const nestedCount = await mapHost.locator('[data-canvas="three-webgpu"]').count();
    expect(nestedCount).toBe(0);

    const mapBox = await mapStage.boundingBox();
    const railBox = await controlRail.boundingBox();
    const pipBox = await cameraPip.boundingBox();
    const horizonBox = await horizonSvg.boundingBox();

    expect(mapBox).not.toBeNull();
    expect(railBox).not.toBeNull();
    expect(pipBox).not.toBeNull();
    expect(horizonBox).not.toBeNull();

    if (mapBox && railBox && pipBox && horizonBox) {
      // Right control rail sits to the right of the map stage.
      expect(railBox.x).toBeGreaterThanOrEqual(mapBox.x + mapBox.width - 2);

      // 360° horizon profile lives inside the right control rail.
      expect(horizonBox.x).toBeGreaterThanOrEqual(railBox.x - 1);
      expect(horizonBox.x + horizonBox.width).toBeLessThanOrEqual(railBox.x + railBox.width + 1);
      expect(horizonBox.y).toBeGreaterThanOrEqual(railBox.y - 1);
      expect(horizonBox.y + horizonBox.height).toBeLessThanOrEqual(railBox.y + railBox.height + 1);

      // Camera PiP docks in the bottom-right corner of the map viewport (left of the rail).
      expect(pipBox.x).toBeGreaterThan(mapBox.x + mapBox.width / 2);
      expect(pipBox.y).toBeGreaterThan(mapBox.y + mapBox.height / 2);
      expect(pipBox.x + pipBox.width).toBeLessThanOrEqual(railBox.x + 2);
    }
  });

  test('interactive controls update locality, celestial body, lens FOV, PiP size, and menu visibility', async ({
    page,
  }) => {
    await page.goto('/');

    const controlRail = page.locator('aside[aria-label="Shot Planner Controls"]');
    const cameraPip = page.locator('aside[aria-label="3D Telephoto Camera Viewfinder"]');

    // Switch locality: palava -> trosky
    await page.locator('#locality-select').selectOption('trosky');
    await expect(controlRail.locator('.landmark-card')).toContainText('Hrad Trosky');
    await expect(controlRail.locator('.landmark-card')).toContainText('488 m');
    await expect(cameraPip).toContainText('Hrad Trosky');
    await expect(cameraPip).toContainText('488 m');

    // Switch celestial body: Moon -> Sun
    const sunBtn = controlRail.getByRole('button', { name: 'Sun' });
    await sunBtn.click();
    await expect(sunBtn).toHaveClass(/active/);
    await expect(page.locator('.callout-sub')).toContainText('Sun 0.0°');

    // Update 35 mm focal length slider to 600 mm (vFOV ≈ 2.29°)
    const focalSlider = page.locator('#focal-mm');
    await focalSlider.fill('600');
    await expect(cameraPip.locator('.pip-title')).toContainText('600 mm');
    await expect(cameraPip.locator('.pip-title')).toContainText('vFOV 2.29°');

    // Expand / shrink Camera PiP
    const beforeBox = await cameraPip.boundingBox();
    await cameraPip.getByRole('button', { name: 'Expand' }).click();
    await expect(cameraPip).toHaveClass(/expanded/);
    await page.waitForTimeout(250);
    const expandedBox = await cameraPip.boundingBox();
    expect(beforeBox).not.toBeNull();
    expect(expandedBox).not.toBeNull();
    if (beforeBox && expandedBox) {
      expect(expandedBox.width).toBeGreaterThan(beforeBox.width);
      expect(expandedBox.height).toBeGreaterThan(beforeBox.height);
    }
    await cameraPip.getByRole('button', { name: 'Shrink' }).click();
    await expect(cameraPip).not.toHaveClass(/expanded/);

    // Collapse / reopen right control menu
    await controlRail.getByRole('button', { name: 'Hide' }).click();
    await expect(controlRail).toBeHidden();
    await page.getByRole('button', { name: 'Menu' }).click();
    await expect(controlRail).toBeVisible();
  });
});
