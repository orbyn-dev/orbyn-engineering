import { expect, test, type Locator, type Page } from "@playwright/test";

/**
 * Issue #982, checked on screen: the row an address names draws the designed ring and halo, and the Settings callouts and
 * narrow navigation drawer keep their focus rings and their narrow layout. The dev-only mock serves the data; nothing here reads the
 * private designs. The stylesheet rules are covered by src/features/settings/settingsFocusRing.test.ts.
 */

interface AnchorCapture {
  animationName: string;
  animationDuration: string;
  outlineStyle: string;
  boxShadow: string;
  animations: { name: string | undefined; duration: number | undefined }[];
}

const ANCHOR_INIT = () => {
  const seen = window as unknown as { __anchor: AnchorCapture | null };
  seen.__anchor = null;
  const capture = () => {
    const row = document.querySelector('[data-anchored="true"]');
    if (!row || seen.__anchor) return;
    const style = getComputedStyle(row);
    seen.__anchor = {
      animationName: style.animationName,
      animationDuration: style.animationDuration,
      outlineStyle: style.outlineStyle,
      boxShadow: style.boxShadow,
      animations: row.getAnimations().map((animation) => ({
        name: animation instanceof CSSAnimation ? animation.animationName : undefined,
        duration: animation.effect?.getTiming().duration as number | undefined,
      })),
    };
  };
  const watch = () => {
    new MutationObserver(capture).observe(document.documentElement, { attributes: true, subtree: true, attributeFilter: ["data-anchored"] });
  };
  if (document.documentElement) watch();
  else document.addEventListener("readystatechange", () => { if (document.documentElement) watch(); }, { once: true });
};

const anchor = (page: Page) =>
  page.evaluate(() => (window as unknown as { __anchor: AnchorCapture | null }).__anchor);

// The blue focus token differs across light, dark and high-contrast themes.
const expectedRing = (row: Locator) => row.evaluate((element) => {
  const probe = document.createElement("span");
  probe.style.color = "var(--color-blueSolid)";
  element.append(probe);
  const color = getComputedStyle(probe).color;
  probe.remove();
  return `${color} 0px 0px 0px 2px inset`;
});

const openSettings = async (page: Page, hash: string) => {
  await page.goto("/__mock/scenario/default");
  await page.goto(`/#${hash}`);
};

for (const width of [390, 1360]) {
  test(`eng2-settings: the PR alias preserves scope and focuses a row without changing it at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 760 });
    await openSettings(page, "/settings/source-control?project=mock%3Ap-app&checkout=p-app");
    const nav = page.getByRole("navigation", { name: "Settings sections" });
    const phone = width <= 640;
    if (phone) {
      await expect(nav).toBeHidden();
      await page.getByRole("button", { name: "Open Settings navigation" }).click();
      await expect(nav).toBeVisible();
    }
    await expect(nav.getByRole("group")).toHaveCount(3);
    const pages = nav.getByRole("group", { name: "Workspace & AI" });
    await expect(pages.getByRole("link", { name: "Git & Pull Requests" })).toHaveAttribute("aria-current", "page");
    const row = page.locator("#source-control-open-pull-request-links-here");
    const selected = row.getByRole("radio", { checked: true });
    const before = await selected.innerText();
    const search = page.getByRole("combobox", { name: "Search settings" });
    await search.fill("PR");
    const link = page.getByRole("option", { name: "Open pull request links here · Git & Pull Requests" });
    await expect(link).toContainText("Workspace & AI › Git & Pull Requests");
    await expect(link).toHaveAttribute("href", "#/settings/source-control/open-pull-request-links-here?project=mock%3Ap-app&checkout=p-app");
    await expect(link).toBeInViewport({ ratio: 1 });
    // The search menu opens over the page beside the sidebar; the clipped sidebar must not cut it off.
    const menu = page.getByLabel("Search results");
    await expect(menu).toBeVisible();
    const menuBox = await menu.boundingBox();
    expect(menuBox).not.toBeNull();
    expect(menuBox!.x).toBeGreaterThanOrEqual(0);
    expect(menuBox!.x + menuBox!.width).toBeLessThanOrEqual(width);
    await link.click();
    await expect(row).toBeFocused();
    await expect(row).toHaveAttribute("data-anchored", "true");
    await expect(selected).toHaveText(before);
    await expect(page).toHaveURL(/project=mock%3Ap-app&checkout=p-app/);
    if (phone) await expect(nav).toBeHidden();
    if (phone) await page.getByRole("button", { name: "Open Settings navigation" }).click();
    await expect(search).toHaveValue("");
    await page.reload();
    await expect(row).toBeFocused();
    await expect(selected).toHaveText(before);
    if (phone) await page.getByRole("button", { name: "Open Settings navigation" }).click();
    await search.fill("shortcut");
    await expect(page.getByRole("listbox", { name: "Search results" }).getByRole("option", { name: "Keybindings" })).toBeVisible();
    await page.getByRole("button", { name: "Clear search", exact: true }).click();
    await expect(search).toBeFocused();
    await expect(page.getByLabel("Search results")).toHaveCount(0);
  });
}

test("a row an address names draws its ring and halo, without the native focus ring", async ({ page }) => {
  await page.setViewportSize({ width: 1400, height: 900 });
  await page.addInitScript(ANCHOR_INIT);
  await openSettings(page, "/settings/chat/search-engine");
  const row = page.locator("#chat-search-engine");
  await expect(row).toHaveAttribute("data-anchored", "true");
  await expect(row).toBeFocused();
  // The row really is keyboard-visible, so "outline: none" below is the designed ring replacing a ring, not a vacuous pass.
  await expect(row.evaluate((element) => element.matches(":focus-visible"))).resolves.toBe(true);
  await expect.poll(() => anchor(page)).not.toBeNull();
  const seen = (await anchor(page))!;
  // The native focus ring base.css draws for [tabindex] is gone: the designed ring is this row's focus indicator.
  expect(seen.outlineStyle).toBe("none");
  expect(seen.boxShadow).toContain(await expectedRing(row));
  // The halo: a 500ms animation that fades the 3px outer ring, and it is running when the row is revealed.
  expect(seen.animationName).toBe("set-anchor-halo");
  expect(seen.animationDuration).toBe("0.5s");
  expect(seen.animations).toContainEqual({ name: "set-anchor-halo", duration: 500 });
  // No timer: the ring stays after the halo has faded, and leaves only on the next click or key.
  await page.waitForTimeout(700);
  await expect(row).toHaveAttribute("data-anchored", "true");
  expect(await row.evaluate((element) => getComputedStyle(element).boxShadow)).toContain("2px inset");
});

test("reduced motion leaves the halo out and still marks the row", async ({ page }) => {
  await page.setViewportSize({ width: 1400, height: 900 });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.addInitScript(ANCHOR_INIT);
  await openSettings(page, "/settings/chat/search-engine");
  const row = page.locator("#chat-search-engine");
  await expect(row).toHaveAttribute("data-anchored", "true");
  await expect.poll(() => anchor(page)).not.toBeNull();
  await expect.poll(() => row.evaluate((element) => getComputedStyle(element).boxShadow)).toContain(await expectedRing(row));
  const seen = (await anchor(page))!;
  expect(seen.animationName).toBe("none");
  expect(seen.animations.some((animation) => animation.name === "set-anchor-halo")).toBe(false);
  expect(seen.outlineStyle).toBe("none");
});

test("a 640px window keeps the back link for a sub-page, 641px keeps the breadcrumb, and both ring the row without clipping at 375px", async ({ page }) => {
  await page.setViewportSize({ width: 640, height: 900 });
  await openSettings(page, "/settings/appearance/theme-editor");
  await expect(page.locator(".settings-crumbs-back a")).toHaveText(/Back to Appearance/);
  await expect(page.locator("nav.settings-crumbs")).toHaveCount(0);

  await page.setViewportSize({ width: 641, height: 900 });
  await expect(page.locator("nav.settings-crumbs")).toBeVisible();
  await expect(page.locator(".settings-crumbs-back")).toHaveCount(0);

  await page.setViewportSize({ width: 375, height: 900 });
  await page.goto("/#/settings/chat/search-engine");
  const row = page.locator("#chat-search-engine");
  await expect(row).toHaveAttribute("data-anchored", "true");
  const measured = await row.evaluate((element) => {
    const style = getComputedStyle(element);
    const rowBounds = element.getBoundingClientRect();
    const scroller = element.closest(".settings-scroll")!.getBoundingClientRect();
    return {
      boxShadow: style.boxShadow,
      haloFits: rowBounds.left - scroller.left >= 3 && scroller.right - rowBounds.right >= 3,
    };
  });
  expect(measured.boxShadow).toContain(await expectedRing(row));
  expect(measured.haloFits).toBe(true);
});

test("the narrow Settings navigation drawer keeps a row's focus ring inside its scroller", async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 768 });
  await openSettings(page, "/settings/general");
  await expect(page.locator(".settings-nav")).toBeHidden();
  await page.getByRole("button", { name: "Open Settings navigation" }).click();
  const nav = page.getByRole("navigation", { name: "Settings sections" });
  await expect(nav).toBeVisible();
  await expect(nav.getByRole("link", { name: "General", exact: true })).toBeFocused();
  await page.getByRole("combobox", { name: "Search settings" }).focus();
  await page.keyboard.press("Tab");
  const measured = () =>
    page.evaluate(() => {
      const nav = document.querySelector(".settings-nav");
      const active = document.activeElement;
      if (!nav || !(active instanceof HTMLElement) || !active.closest(".settings-nav")) return null;
      const style = getComputedStyle(active);
      const offset = parseFloat(style.outlineOffset);
      const width = parseFloat(style.outlineWidth);
      const chip = active.getBoundingClientRect();
      const bounds = nav.getBoundingClientRect();
      const box = {
        left: bounds.left + nav.clientLeft,
        top: bounds.top + nav.clientTop,
        right: bounds.left + nav.clientLeft + nav.clientWidth,
        bottom: bounds.top + nav.clientTop + nav.clientHeight,
      };
      return {
        text: active.textContent?.trim(),
        outlineStyle: style.outlineStyle,
        overflowY: getComputedStyle(nav).overflowY,
        ring: { left: chip.left - offset - width, top: chip.top - offset - width, right: chip.right + offset + width, bottom: chip.bottom + offset + width },
        box,
      };
    });
  type Measured = NonNullable<Awaited<ReturnType<typeof measured>>>;
  const fits = (one: Measured) =>
    one.ring.left >= one.box.left - 0.01 && one.ring.top >= one.box.top - 0.01 &&
    one.ring.right <= one.box.right + 0.01 && one.ring.bottom <= one.box.bottom + 0.01;
  const active = await measured();
  expect(active).not.toBeNull();
  expect(active!.overflowY).toBe("auto");
  expect(active!.outlineStyle).toBe("solid");
  expect(fits(active!)).toBe(true);
  const links = page.getByRole("navigation", { name: "Settings sections" }).getByRole("link");
  const count = await links.count();
  for (let index = 1; index < count; index += 1) await page.keyboard.press("Tab");
  const last = links.last();
  await expect(last).toBeFocused();
  const reached = await measured();
  expect(reached, "keyboard focus reaches the last section row").not.toBeNull();
  expect(fits(reached!)).toBe(true);
});

test("the unknown-page note wraps at 640px and stays on one row above it", async ({ page }) => {
  await page.setViewportSize({ width: 640, height: 768 });
  await openSettings(page, "/settings/no-such-page");
  await expect(page.locator(".settings-note")).toBeVisible();
  const note = await page.locator(".settings-note").evaluate((element) => {
    const style = getComputedStyle(element);
    const span = element.querySelector("span")!;
    return { flexWrap: style.flexWrap, spanBasis: getComputedStyle(span).flexBasis, spanWidth: span.getBoundingClientRect().width, noteWidth: element.getBoundingClientRect().width };
  });
  expect(note.flexWrap).toBe("wrap");
  expect(note.spanWidth).toBeGreaterThan(note.noteWidth * 0.9);
  await page.setViewportSize({ width: 641, height: 768 });
  expect(await page.locator(".settings-note").evaluate((element) => getComputedStyle(element).flexWrap)).toBe("nowrap");
});
test("forced colors keeps a visible focus outline on the row an address names", async ({ page }) => {
  await page.setViewportSize({ width: 1400, height: 900 });
  await page.emulateMedia({ forcedColors: "active" });
  await openSettings(page, "/settings/chat/search-engine");
  const row = page.locator("#chat-search-engine");
  await expect(row).toHaveAttribute("data-anchored", "true");
  await expect(row).toBeFocused();
  const measured = await row.evaluate((element) => {
    const style = getComputedStyle(element);
    return {
      focusVisible: element.matches(":focus-visible"),
      outlineStyle: style.outlineStyle,
      outlineWidth: style.outlineWidth,
      outlineOffset: style.outlineOffset,
    };
  });
  // The inset box-shadow ring is forced to none, so the row must keep a real outline drawn inside its bounds.
  expect(measured.focusVisible).toBe(true);
  expect(measured.outlineStyle).toBe("solid");
  expect(measured.outlineWidth).toBe("2px");
  expect(measured.outlineOffset).toBe("-2px");
});
