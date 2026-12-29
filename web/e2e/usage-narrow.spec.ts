import { expect, test, type Locator, type Page } from "@playwright/test";

/**
 * #1015: the Usage page's narrow frames, the Limits spacing and the spinner while a read is
 * held were only ever seen in jsdom. These cases open the mock app (web/mock) in Playwright's
 * headless shell at phone and design-narrow widths, then measure the boxes the layout draws:
 * no sideways page scroll, the frame gaps the CSS declares, and the loading states while the
 * reads are held.
 *
 * The sparse frame is the mock's own one-provider report. The dense frame serves a full
 * 30-day, four-provider report from the test over the same route, so neither the mock data
 * nor product code changes. The mock plugin has no per-route hold, so the reads are gated
 * with page.route, the same pattern as e2e/real/library-first-load.spec.ts.
 */

const USAGE = "#/usage";

async function openUsage(page: Page, scenario = "default") {
  await page.goto("/__mock/scenario/" + scenario, { waitUntil: "domcontentloaded" });
  await page.goto("/" + USAGE, { waitUntil: "domcontentloaded" });
  await expect(page.getByRole("heading", { name: "Usage", exact: true })).toBeVisible();
}

const DAY_MS = 86_400_000;
const day = (back: number) => new Date(Date.now() - back * DAY_MS).toISOString().slice(0, 10);

/** A full report for the same GET /api/usage the mock answers sparely: four providers, six models, thirty days. */
function denseReport() {
  const priced = (tokens: number) => Number(((tokens / 1_000_000) * 3).toFixed(2));
  const days = (seed: number, price: boolean) =>
    Array.from({ length: 30 }, (_, at) => ({
      date: day(29 - at),
      tokens: seed + at * 1_337,
      estimated_cost: price ? priced(seed + at * 1_337) : null,
    }));
  const model = (name: string, tokens: number, price: boolean) => ({
    model: name,
    input_tokens: Math.round(tokens * 0.2),
    output_tokens: Math.round(tokens * 0.1),
    cache_read_tokens: tokens - Math.round(tokens * 0.2) - Math.round(tokens * 0.1),
    cache_write_tokens: 0,
    estimated_cost: price ? priced(tokens) : null,
    cost_split: price ? { input: 0.4, output: 0.9, cache_read: 0.7, cache_write: 0 } : null,
    tiers: [{ tier: "standard", tokens, estimated_cost: price ? priced(tokens) : null }],
    unpriced_tokens: price ? 0 : tokens,
    days: days(tokens / 30, price),
  });
  return {
    host_id: "mock-dense",
    scanned_at: new Date().toISOString(),
    engines: [
      {
        engine: "claude",
        status: "scanned",
        files_scanned: 42,
        files_skipped: 2,
        models: [
          model("claude-opus-4-5-20251101-with-a-long-name-to-push-the-model-table", 12_000_000, true),
          model("claude-sonnet-3-7", 8_000_000, true),
          model("claude-haiku-4-5", 2_000_000, true),
        ],
        days: days(500_000, true),
      },
      {
        engine: "codex",
        status: "scanned",
        files_scanned: 11,
        files_skipped: 0,
        models: [model("gpt-6-luna", 6_000_000, true), model("gpt-5-codex", 3_000_000, true)],
        days: days(300_000, true),
      },
      {
        engine: "cursor-agent",
        status: "scanned",
        files_scanned: 7,
        files_skipped: 1,
        models: [model("composer-2", 5_000_000, false)],
        days: days(150_000, false),
      },
      { engine: "gemini", status: "no_history", files_scanned: 0, files_skipped: 0, models: [], days: [] },
    ],
  };
}

interface FrameBox {
  kind: string;
  top: number;
  bottom: number;
  left: number;
  right: number;
  width: number;
  height: number;
}

/** The usage body's frames and scroll boxes, as the browser lays them out. */
async function usageFrames(page: Page) {
  return page.evaluate(() => {
    const body = document.querySelector(".usage-body");
    if (!(body instanceof HTMLElement)) throw new Error("no .usage-body");
    const rect = (node: Element) => {
      const box = node.getBoundingClientRect();
      return { top: box.top, bottom: box.bottom, left: box.left, right: box.right, width: box.width, height: box.height };
    };
    const scroller = document.querySelector(".usage-scroll");
    const main = document.querySelector("#main");
    if (!(scroller instanceof HTMLElement) || !(main instanceof HTMLElement)) throw new Error("no page scroller");
    return {
      body: { ...rect(body), paddingLeft: parseFloat(getComputedStyle(body).paddingLeft), paddingRight: parseFloat(getComputedStyle(body).paddingRight) },
      children: [...body.children].map((child) => ({ kind: child.getAttribute("aria-label") ?? child.querySelector("h2")?.textContent ?? "", ...rect(child) })),
      main: { scrollWidth: main.scrollWidth, clientWidth: main.clientWidth },
      scroller: { scrollWidth: scroller.scrollWidth, clientWidth: scroller.clientWidth },
    };
  });
}

/** No horizontal scrollbar on the page or its scroller: only a frame inside may scroll sideways. */
function expectNoSidewaysScroll(frames: { main: { scrollWidth: number; clientWidth: number }; scroller: { scrollWidth: number; clientWidth: number } }) {
  expect(frames.main.scrollWidth - frames.main.clientWidth, "#main scrolls sideways").toBeLessThanOrEqual(1);
  expect(frames.scroller.scrollWidth - frames.scroller.clientWidth, ".usage-scroll scrolls sideways").toBeLessThanOrEqual(1);
}

/** Every top frame stays inside the body's content box, 24px apart. */
function expectFrameLayout(frames: { body: { left: number; right: number; paddingLeft: number; paddingRight: number }; children: FrameBox[] }, metric: "Tokens" | "Cost", devices: boolean) {
  const padding = 16;
  expect(frames.children.map((child) => child.kind)).toEqual([
    metric === "Tokens" ? "Daily processed tokens" : "Daily estimated cost",
    ...(devices ? ["Connected computers"] : []),
    ...(metric === "Cost" ? ["Cost split"] : []),
    "Breakdown",
  ]);
  expect(Math.abs(frames.body.paddingLeft - padding), "body left padding").toBeLessThanOrEqual(0.5);
  expect(Math.abs(frames.body.paddingRight - padding), "body right padding").toBeLessThanOrEqual(0.5);
  const left = frames.body.left + frames.body.paddingLeft;
  const right = frames.body.right - frames.body.paddingRight;
  for (const child of frames.children) {
    expect(child.left, child.kind + " left edge").toBeGreaterThanOrEqual(left - 0.5);
    expect(child.right, child.kind + " right edge").toBeLessThanOrEqual(right + 0.5);
  }
  for (let at = 1; at < frames.children.length; at += 1) {
    const previous = frames.children[at - 1]!;
    const child = frames.children[at]!;
    const gap = child.top - previous.bottom;
    const declared = 24;
    expect(Math.abs(gap - declared), "gap before " + child.kind).toBeLessThanOrEqual(1);
  }
}

/** Both mobile readings use two columns. Cost has one fewer figure for this currency. */
async function expectReading(page: Page, metric: "Tokens" | "Cost") {
  const totals = page.getByRole("region", { name: "Totals" });
  const labels = metric === "Tokens" ? ["Total tokens", "Input", "Output", "Cache hit"] : ["Estimated", "Reported", "Unpriced"];
  await expect(totals.locator("small")).toHaveText(labels);
  await expect(totals.locator("b")).toHaveText(labels.map(() => /\S/));
  const boxes = await totals.locator(".usage-reading-card").evaluateAll((cards) => cards.map((card) => {
    const { top, bottom, left, right, width } = card.getBoundingClientRect();
    return { top, bottom, left, right, width, overflow: card.scrollWidth - card.clientWidth };
  }));
  expect(boxes).toHaveLength(labels.length);
  for (const [index, box] of boxes.entries()) {
    expect(box.overflow, labels[index]).toBeLessThanOrEqual(1);
    expect(box.width).toBeGreaterThan(0);
    expect(Math.abs(box.width - boxes[0]!.width)).toBeLessThanOrEqual(1);
    if (index % 2) {
      expect(Math.abs(box.top - boxes[index - 1]!.top)).toBeLessThanOrEqual(1);
      expect(box.left - boxes[index - 1]!.right).toBeCloseTo(10, 0);
    }
    if (index >= 2) expect(box.top - boxes[index - 2]!.bottom).toBeCloseTo(10, 0);
  }

  const chart = page.getByRole("img", { name: metric === "Tokens" ? "Daily processed tokens by engine" : "Daily estimated cost by engine" });
  await expect(chart).toBeVisible();
  const plot = await page.locator(".usage-plot").boundingBox();
  const summary = await page.locator(".usage-summary").boundingBox();
  expect(summary!.y, "providers sit under the chart").toBeGreaterThanOrEqual(plot!.y + plot!.height - 1);
  expect((await chart.boundingBox())!.width).toBeLessThanOrEqual(plot!.width + 1);
  await expectTableScroller(page);
}

/** The wide model table scrolls inside .usage-table and never widens the page. */
function modelScroller(page: Page) {
  return page.locator("div.usage-table").filter({ has: page.getByRole("columnheader", { name: "Model", exact: true }) });
}

async function expectTableScroller(page: Page) {
  const table = await modelScroller(page).evaluate((scroller) => {
    return { clientWidth: scroller.clientWidth, scrollWidth: scroller.scrollWidth, overflowX: getComputedStyle(scroller).overflowX };
  });
  expect(["auto", "scroll"]).toContain(table.overflowX);
  expect(table.scrollWidth, "model table is wider than the phone").toBeGreaterThan(table.clientWidth);
  const reachable = await modelScroller(page).evaluate((scroller) => {
    scroller.scrollLeft = scroller.scrollWidth;
    const box = scroller.getBoundingClientRect();
    const last = scroller.querySelector("th:last-child");
    if (!(last instanceof HTMLElement)) throw new Error("no last column");
    return { lastRight: last.getBoundingClientRect().right, boxRight: box.right };
  });
  expect(reachable.lastRight, "last column stays inside the table's own scroll").toBeLessThanOrEqual(reachable.boxRight + 1);
}

async function expectSpinner(locator: Locator, what: string) {
  await expect(locator, what).toBeVisible();
  const animation = await locator.evaluate((element) => {
    const style = getComputedStyle(element);
    return { name: style.animationName, duration: style.animationDuration };
  });
  expect(animation.name, what + " animation").toBe("spin");
  expect(animation.duration, what + " runs").not.toBe("0s");
}

/** Reads held at the page; a strict-mode double mount can hold two at once. */
async function routeHeld(page: Page, pattern: string) {
  let started = false;
  let release!: () => void;
  // A replacement read can arrive after the original was cancelled and released.
  const gate = new Promise<void>((resolve) => { release = resolve; });
  await page.route(pattern, async (route) => {
    started = true;
    await gate;
    try {
      if (!route.request().failure()) await route.continue();
    } catch {
      // The page aborted this read (a strict-mode replay), so there is nothing to continue.
    }
  });
  return {
    async waiting() {
      await expect.poll(() => started, { message: "a read is held" }).toBe(true);
    },
    release,
  };
}

for (const width of [320, 390]) {
  test("the sparse usage frame fits the " + width + "px phone viewport", async ({ page }) => {
    await page.setViewportSize({ width, height: 800 });
    await openUsage(page);
    await expect(page.getByRole("row", { name: /claude-sonnet/ })).toBeVisible();
    await expect(page.getByRole("region", { name: "Totals" })).toBeVisible();
    await expect(page.getByRole("heading", { name: "Providers" })).toBeVisible();
    await expect(page.getByRole("heading", { name: "Breakdown" })).toBeVisible();

    const frames = await usageFrames(page);
    expectNoSidewaysScroll(frames);
    expectFrameLayout(frames, "Tokens", true);
    await expectReading(page, "Tokens");

    // The cost frame adds its split and tier figures and still fits.
    await page.getByRole("tab", { name: "Cost" }).click();
    await expect(page.getByRole("heading", { name: "Cost by token type" })).toBeVisible();
    await expect(page.getByRole("heading", { name: "Cost by tier" })).toBeVisible();
    const cost = await usageFrames(page);
    expectNoSidewaysScroll(cost);
    expectFrameLayout(cost, "Cost", true);
    await expectReading(page, "Cost");
  });
}

for (const width of [320, 390]) {
  test("the dense usage frame keeps its wide table inside its own scroller at " + width + "px", async ({ page }) => {
    await page.setViewportSize({ width, height: 800 });
    await page.route("**/api/usage?**", (route) => route.fulfill({ json: denseReport() }));
    await openUsage(page);
    await expect(modelScroller(page).locator("tbody tr")).toHaveCount(6);
    await expect(page.getByRole("button", { name: /^Set price for claude-opus-4-5/ })).toBeVisible();
    await page.getByRole("button", { name: "Details", exact: true }).click();
    await expect(page.getByLabel("Scan details")).toContainText("Gemini CLI: no history on this computer.");
    const share = page.getByRole("group", { name: "Share of tokens" });
    await expect(share).toBeVisible();
    expect(await share.locator(":scope > span").count()).toBe(3);

    const frames = await usageFrames(page);
    expectNoSidewaysScroll(frames);
    expectFrameLayout(frames, "Tokens", false);
    await expectReading(page, "Tokens");

    // The cost frame is denser still: split, tiers, the same table. It fits too.
    await page.getByRole("tab", { name: "Cost" }).click();
    await expect(page.getByRole("heading", { name: "Cost by token type" })).toBeVisible();
    const cost = await usageFrames(page);
    expectNoSidewaysScroll(cost);
    expectFrameLayout(cost, "Cost", false);
    await expectReading(page, "Cost");
    expect(cost.children.length, "cost frame adds a section").toBeGreaterThan(frames.children.length);
  });
}

test("the first usage read shows its loading state and heading spinner while it is held", async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 800 });
  const held = await routeHeld(page, "**/api/usage?**");
  try {
    await page.goto("/__mock/scenario/default", { waitUntil: "domcontentloaded" });
    await page.goto("/" + USAGE, { waitUntil: "domcontentloaded" });
    await held.waiting();

    // No report yet, so there is no scan line and no Scan again to show.
    await expect(page.getByRole("button", { name: "Scan again" })).toHaveCount(0);
    // First visit: after the 400ms wait the page says what the one slow scan is doing.
    await expect(page.getByText("Reading your history…")).toBeVisible();
    await expect(page.getByText("This happens once.")).toBeVisible();
    await expect(page.getByRole("table")).toHaveCount(0);
    const loading = await usageFrames(page);
    expectNoSidewaysScroll(loading);
  } finally {
    held.release();
  }
  await expect(page.getByRole("row", { name: /claude-sonnet/ })).toBeVisible();
  await expect(page.getByRole("button", { name: "Scan again" })).toBeEnabled();
  await expect(page.getByRole("button", { name: "Scan again" }).locator("svg.spin")).toHaveCount(0);
  await expect(page.getByText("Reading your history…")).toHaveCount(0);
  const loaded = await usageFrames(page);
  expectNoSidewaysScroll(loaded);
  expectFrameLayout(loaded, "Tokens", true);
});

for (const width of [640, 390, 320]) {
  test("the Limits frame sits 16px under its tabs and spins while its check is held at " + width + "px", async ({ page }) => {
    await page.setViewportSize({ width, height: 800 });
    const held = await routeHeld(page, "**/api/limits");
    const manual = await routeHeld(page, "**/api/limits?force=true");
    await openUsage(page, "limits");
    await expect(page.getByRole("row", { name: /claude-sonnet/ })).toBeVisible();
    await page.getByRole("tab", { name: "Limits" }).click();

    try {
      await held.waiting();
      const asking = page.locator(".usage-body.limits");
      await expect(asking).toBeVisible();
      // Neither provider has answered yet. Both show a neutral placeholder, never a reading.
      await expect(asking.locator(".limit-win[aria-hidden]")).toHaveCount(2);
      for (const [provider, label] of [["Claude Code", "Subscription window"], ["Codex", "Weekly limit"]] as const) {
        const group = asking.getByRole("region", { name: provider, exact: true });
        const placeholder = group.locator(".limit-win[aria-hidden]");
        await expect(placeholder.getByText(label, { exact: true })).toBeVisible();
        await expectSpinner(placeholder.locator(".spin"), provider + " asking spinner");
        // On narrow screens the intro stays available to screen readers.
        const intro = group.locator(".limit-intro");
        await expect(intro).toHaveText(`Asking ${provider}…`);
        const introStyle = await intro.evaluate((element) => {
          const style = getComputedStyle(element);
          return { display: style.display, position: style.position, width: style.width, height: style.height, overflow: style.overflow, clipPath: style.clipPath };
        });
        expect(introStyle.display, "intro stays in the accessibility tree in the narrow frame").not.toBe("none");
        expect(introStyle, "intro visually hidden in the narrow frame").toMatchObject({ position: "absolute", width: "1px", height: "1px", overflow: "hidden", clipPath: "inset(50%)" });
      }
      await expect(page.getByRole("meter")).toHaveCount(0);
      await expect(asking.getByText("Not reported")).toHaveCount(0);
      const checking = await usageFrames(page);
      expectNoSidewaysScroll(checking);

      held.release();
      await expect(page.getByRole("heading", { name: /^Codex/ })).toBeVisible();
      await expect(page.getByText("Weekly limit")).toBeVisible();
      await expect(page.getByText("62% used")).toBeVisible();
      await expect(page.locator(".limits-age")).toHaveText(/^Checked (just now|\d+ min ago)$/);
      const refresh = page.getByRole("button", { name: "Refresh limits" });
      await expect(refresh).toBeEnabled();
      await expect(page.locator(".usage-body.limits .spin")).toHaveCount(0);

      // The frames: the group label is first, 16px under the tab divider, and later groups keep that space.
      const spacing = await page.evaluate(() => {
        const tabs = document.querySelector(".usage-tabs");
        if (!(tabs instanceof HTMLElement)) throw new Error("no .usage-tabs");
        const tabsBottom = tabs.getBoundingClientRect().bottom;
        const headings = [...document.querySelectorAll(".limit-group")].map((group) => {
          const heading = group.querySelector("h2");
          const last = group.lastElementChild;
          if (!(heading instanceof HTMLElement)) throw new Error("group without a heading");
          const range = document.createRange();
          range.selectNodeContents(heading);
          return {
            first: group.firstElementChild === heading,
            text: heading.textContent ?? "",
            textTop: range.getBoundingClientRect().top,
            bottom: last === null ? 0 : last.getBoundingClientRect().bottom,
          };
        });
        return { tabsBottom, headings };
      });
      expect(spacing.headings.length, "one group per reporting engine").toBe(2);
      expect(spacing.headings.map((heading) => heading.text).join(" ")).toContain("Codex");
      expect(spacing.headings[0]!.first, "the group label is first").toBe(true);
      expect(Math.abs(spacing.headings[0]!.textTop - spacing.tabsBottom - 16), "Limits 16px under the tabs").toBeLessThanOrEqual(1);
      for (let at = 1; at < spacing.headings.length; at += 1) {
        const gap = spacing.headings[at]!.textTop - spacing.headings[at - 1]!.bottom;
        expect(Math.abs(gap - 16), "later group label space").toBeLessThanOrEqual(1);
      }
      const loaded = await usageFrames(page);
      expectNoSidewaysScroll(loaded);

      // A person's refresh keeps the figures and spins while it runs.
      await refresh.click();
      await manual.waiting();
      await expect(refresh).toBeDisabled();
      await expectSpinner(refresh.locator("svg.spin"), "limits refresh spinner");
      await expect(page.locator(".limits-age")).toHaveText("Checking…");
      await expect(page.getByText("62% used")).toBeVisible();
      const refreshing = await usageFrames(page);
      expectNoSidewaysScroll(refreshing);
      manual.release();
      await expect(page.locator(".limits-age")).toHaveText(/^Checked (just now|\d+ min ago)$/);
      await expect(refresh).toBeEnabled();
      await expect(page.locator(".limits-age")).not.toHaveText("Checking…");
    } finally {
      held.release();
      manual.release();
    }
  });
}

for (const width of [320, 1280]) {
  test("USD budget excludes other currencies at " + width + "px", async ({ page }) => {
    await page.setViewportSize({ width, height: 900 });
    const base = denseReport();
    const provider = base.engines[0]!;
    const daily = { date: day(0), tokens: 200, estimated_cost: 48, cost_currency: "EUR", reported_cost: 4, reported_currency: "USD" };
    const model = {
      ...provider.models[0], model: "mixed-rates", input_tokens: 100, output_tokens: 100, cache_read_tokens: 0,
      estimated_cost: 48, cost_currency: "EUR", reported_cost: 4, reported_currency: "USD",
      costs_by_currency: [
        { currency: "EUR", tokens: 100, estimated_cost: 48, reported_cost: null },
        { currency: "USD", tokens: 100, estimated_cost: null, reported_cost: 4 },
      ],
      cost_split: { input: 48, output: 0, cache_read: 0, cache_write: 0 },
      tiers: [{ tier: "standard", tokens: 200, estimated_cost: 48, reported_cost: 4 }],
      days: [daily],
    };
    await page.route("**/api/usage?**", (route) => route.fulfill({
      json: { ...base, engines: [{ ...provider, days: [daily], models: [model] }] },
    }));
    await page.goto("/__mock/scenario/default?to=/%23/usage");
    await expect(page.getByRole("tab", { name: "Cost" })).toBeVisible({ timeout: 60_000 });
    await page.getByRole("tab", { name: "Cost" }).click();
    const meter = page.getByRole("progressbar", { name: /Spend budget usage/ });
    await expect(meter).toBeVisible();
    await expect(page.getByRole("region", { name: "Totals" })).toContainText("$4.00");
    await expect(page.getByRole("img", { name: "Daily USD cost by engine" })).toBeVisible();
    await expect(meter).toHaveAttribute("aria-valuenow", "8");
    await expect(page.getByText("Cap reached", { exact: true })).toHaveCount(0);
    const row = page.getByRole("row").filter({ has: page.getByRole("button", { name: "Set price for mixed-rates" }) });
    await expect(row).toContainText("€48.00");
    await expect(row).toContainText("$4.00");
    await expect(page.locator(".usage-data")).not.toContainText("$52.00");
    expectNoSidewaysScroll(await usageFrames(page));
  });
}
