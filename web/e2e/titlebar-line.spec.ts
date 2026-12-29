import { expect, test, type Locator } from "@playwright/test";
import { codeTopBar, editorBox } from "./ide/helpers";

const centreOf = async (locator: Locator) => {
  const box = await locator.boundingBox();
  return box ? box.y + box.height / 2 : NaN;
};

/** The bar's buttons and every page's heading share one centre line, 22px from the top of the window. */
test("the page heading sits on the title bar's centre line", async ({ page }) => {
  await page.goto("/__mock/scenario/default");
  for (const hash of ["#/threads/t-done", "#/pulls", "#/usage", "#/tasks"]) {
    await page.goto(`/${hash}`);
    const heading = page.locator(".main h1").first();
    await expect(heading).toBeVisible();
    const bar = await centreOf(page.locator(".titlebar .tbi").first());
    expect(bar, hash).toBeCloseTo(22, 0);
    expect(await centreOf(heading), hash).toBeCloseTo(bar, 0);
  }
});

/** shell-console, and the same thread with the sidebar hidden and in a small window: one bar band, one title. */
for (const [name, width, hideSidebar] of [["wide", 1280, false], ["sidebar hidden", 1280, true], ["small window", 800, false]] as const) {
  test(`thread header actions share the bar's centre line, and the title appears once (${name})`, async ({ page }) => {
    await page.setViewportSize({ width, height: 820 });
    await page.goto("/__mock/scenario/default");
    await page.goto("/#/threads/t-done");
    if (hideSidebar) await page.getByRole("button", { name: "Hide sidebar" }).click();
    const heading = page.locator(".main h1").first();
    await expect(heading).toBeVisible();
    const bar = await centreOf(page.locator(".titlebar .tbi").first());
    for (const action of [page.getByRole("button", { name: "Show side panel" }), page.getByRole("button", { name: "Thread menu" }), page.getByRole("button", { name: /^Git/ })]) {
      if (await action.count()) expect(await centreOf(action.first())).toBeCloseTo(bar, 0);
    }
    expect(await centreOf(heading)).toBeCloseTo(bar, 0);
    // The bar never carries a title of its own: the page header is the one place (v60).
    await expect(page.locator(".titlebar-title")).toHaveCount(0);
    const text = (await heading.textContent())?.trim() ?? "";
    expect(await page.locator(".main, .titlebar").getByText(text, { exact: true }).count(), "one place for the title").toBe(1);
    // The header's first thing is right of the bar's buttons and never under them.
    const lead = await page.locator(".titlebar .tbi").last().boundingBox();
    const first = await heading.boundingBox();
    if (lead && first) expect(first.x).toBeGreaterThanOrEqual(lead.x + lead.width);
  });
}

/** shell-reading and thread-details-reading (v60): the same single bar band, with only the text column narrower. */
test("the reading layout has one 44px bar band and no second row or duplicate heading", async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ workspaceLayout: "reading" })));
  await page.setViewportSize({ width: 1280, height: 820 });
  await page.goto("/__mock/scenario/default");
  await page.goto("/#/threads/t-done");
  const heading = page.locator(".main h1").first();
  await expect(heading).toBeVisible();
  const bar = await centreOf(page.locator(".titlebar .tbi").first());
  expect(bar).toBeCloseTo(22, 0);
  expect(await centreOf(heading)).toBeCloseTo(bar, 0);
  for (const name of ["Show side panel", "Thread menu"]) expect(await centreOf(page.getByRole("button", { name }).first())).toBeCloseTo(bar, 0);
  await expect(page.locator(".titlebar-title")).toHaveCount(0);
  const text = (await heading.textContent())?.trim() ?? "";
  expect(await page.locator(".main, .titlebar").getByText(text, { exact: true }).count(), "one place for the title").toBe(1);
  const header = await page.locator(".thread-main > .topbar").boundingBox();
  expect(header?.height).toBeLessThanOrEqual(46);
});

/** The bar's right end (environment pill, ledger's waiting count) never sits under the header's own actions. */
for (const layout of ["console", "ledger"] as const) {
  test(`the environment pill and the waiting count do not overlap the header actions (${layout})`, async ({ page }) => {
    await page.addInitScript((value) => localStorage.setItem("orbyn.prefs.v1", JSON.stringify(value)), { workspaceLayout: layout, environmentIdentification: "pill" });
    await page.setViewportSize({ width: 1280, height: 820 });
    await page.goto("/__mock/scenario/default");
    await page.goto("/#/threads/t-done");
    const pill = page.locator(".titlebar-end .environment-identity");
    await expect(pill).toBeVisible();
    if (layout === "ledger") await expect(page.locator(".titlebar-waiting")).toBeVisible();
    const end = await page.locator(".titlebar-end").boundingBox();
    expect(end).not.toBeNull();
    for (const action of [page.getByRole("button", { name: "Show side panel" }), page.getByRole("button", { name: "Thread menu" }), page.getByRole("button", { name: /^Git/ }), page.getByRole("button", { name: "More actions" })]) {
      if (!(await action.count())) continue;
      const box = await action.first().boundingBox();
      if (box && end) expect(box.x + box.width, "an action stops short of the bar's right end").toBeLessThanOrEqual(end.x);
    }
    expect(await centreOf(pill)).toBeCloseTo(22, 0);
  });
}

test("Settings places Return to workspace below the title bar and search below it", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 820 });
  await page.goto("/__mock/scenario/default");
  await page.goto("/#/settings/general");
  const search = page.getByRole("combobox", { name: "Search settings" });
  await expect(search).toBeVisible();
  const field = await page.locator(".settings-search").boundingBox();
  const back = await page.getByRole("region", { name: "Settings" }).getByRole("button", { name: "Return to workspace", exact: true }).boundingBox();
  expect(back?.y).toBeCloseTo(46, 0);
  expect(field?.y).toBeCloseTo(back!.y + back!.height + 6, 0);
});

/** shell-ledger: thread titles win over the project chip on a narrow row, and a row stays one line. */
test("a narrow sidebar row hides the project chip and keeps one line", async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ workspaceLayout: "ledger", sidebarWidth: 180 })));
  await page.setViewportSize({ width: 1280, height: 820 });
  await page.goto("/__mock/scenario/default");
  await page.goto("/#/threads/t-done");
  const rows = page.locator("[data-thread-item] .thread-row");
  await expect(rows.first()).toBeVisible();
  const narrow = await rows.first().evaluate((row) => row.getBoundingClientRect().width);
  expect(narrow).toBeLessThanOrEqual(240);
  await expect(page.locator(".thread-row-project:visible")).toHaveCount(0);
  const heights = await rows.evaluateAll((all) => all.map((row) => Math.round(row.getBoundingClientRect().height)));
  expect(Math.max(...heights)).toBeLessThanOrEqual(36);
});

test.describe("a narrow touch sidebar", () => {
  test.use({ hasTouch: true, viewport: { width: 1280, height: 900 } });

  test("keeps project controls tappable and the trust warning below its name", async ({ page }) => {
    await page.addInitScript(() => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ sidebarWidth: 180 })));
    await page.goto("/__mock/scenario/default?to=/%23/threads/t-done");
    const sidebar = page.locator(".sidebar");
    await expect(sidebar).toHaveCSS("width", "180px");
    const add = sidebar.getByRole("button", { name: "Add project", exact: true });
    await add.tap({ trial: true });
    const scope = sidebar.getByRole("button", { name: "Projects, filter chats by project", exact: true });
    const active = sidebar.getByRole("button", { name: "Active chats only" });
    await scope.tap({ trial: true });
    await active.tap({ trial: true });
    const scopeBox = await scope.boundingBox();
    const activeBox = await active.boundingBox();
    const addBox = await add.boundingBox();
    expect(scopeBox!.x + scopeBox!.width).toBeLessThanOrEqual(activeBox!.x);
    expect(activeBox!.x + activeBox!.width).toBeLessThanOrEqual(addBox!.x);
    expect(activeBox!.y + activeBox!.height / 2).toBeCloseTo(addBox!.y + addBox!.height / 2, 0);
    await expect(active).toHaveAttribute("aria-pressed", "false");
    await active.tap();
    await expect(active).toHaveAttribute("aria-pressed", "true");
    await expect(sidebar.getByRole("link", { name: /^Review trust for vendor-sdk/ })).toBeHidden();
    await active.tap();
    await expect(active).toHaveAttribute("aria-pressed", "false");
    await expect(sidebar.locator('[data-thread-item="t-done"]')).toBeVisible();
    const plus = sidebar.locator(".folder-new").first();
    await expect(plus).toHaveCSS("opacity", "1");
    await plus.tap({ trial: true });
    const trust = sidebar.getByRole("link", { name: /^Review trust for vendor-sdk/ });
    const title = await trust.locator(".thread-row-title").boundingBox();
    const warning = await trust.getByText("Not trusted").boundingBox();
    expect(warning!.y).toBeGreaterThanOrEqual(title!.y + title!.height);
    const row = sidebar.locator('[data-thread-item="t-done"]');
    await row.locator(".thread-row-title").click({ button: "right" });
    await page.getByRole("menuitem", { name: "Pin chat", exact: true }).click();
    const pin = row.getByRole("button", { name: "Unpin chat" });
    await pin.tap({ trial: true });
    const pinnedTitle = await row.locator(".thread-row-title").boundingBox();
    expect((await pin.boundingBox())!.y).toBeGreaterThanOrEqual(pinnedTitle!.y + pinnedTitle!.height);
    const scroll = sidebar.locator(".sidebar-scroll");
    expect(await scroll.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
    const updates = sidebar.getByRole("button", { name: /^Updates available/ });
    await expect(updates).toHaveCSS("height", "44px");
    expect(await updates.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
  });
});

test("an empty project offers New chat before hover and by keyboard without covering the count", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 820 });
  await page.addInitScript(() => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ sidebarWidth: 180 })));
  await page.route("**/api/projects", async (route) => {
    const response = await route.fetch();
    const projects = (await response.json()) as { id: string; trusted: boolean }[];
    await route.fulfill({ response, json: projects.map((project) => (project.id === "p-new" ? { ...project, trusted: true } : project)) });
  });
  await page.goto("/__mock/scenario/default?to=/%23/threads/t-done");
  const head = page.locator('.folder-head:has(a[href="#/new/p-new"])');
  const add = head.getByRole("link", { name: /^New chat in / });
  const count = head.locator(".group-count");
  await expect(count).toHaveText("0");
  await expect(add).toHaveCSS("opacity", "1");
  await expect(add).toHaveCSS("pointer-events", "auto");
  const right = await count.evaluate((node) => node.getBoundingClientRect().right);
  expect(right).toBeLessThan(await add.evaluate((node) => node.getBoundingClientRect().left));
  await head.locator(".folder-toggle").focus();
  await page.keyboard.press("Tab");
  await expect(add).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(/#\/new\/p-new$/);
});

/** A hovered project row's plus never covers the project name. */
test("the hovered plus on a project row does not overlap the project name", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 820 });
  await page.goto("/__mock/scenario/default");
  await page.goto("/#/threads/t-done");
  const head = page.locator(".folder-head").first();
  await expect(head).toBeVisible();
  const add = head.locator(".folder-new");
  await expect(add).toHaveCSS("opacity", "0");
  await expect(add).toHaveCSS("pointer-events", "none");
  await head.hover();
  await add.click({ trial: true });
  const plus = await add.boundingBox();
  const name = await head.locator(".folder-name").evaluate((node) => {
    const box = node.getBoundingClientRect();
    return { right: box.right - parseFloat(getComputedStyle(node).paddingRight) };
  });
  expect(plus).not.toBeNull();
  expect(name.right).toBeLessThanOrEqual((plus?.x ?? 0) + 0.5);
});

/**
 * A project row's waiting count is never covered by the plus that floats over the row's right end: the row reserves the
 * plus's footprint, so one digit and three stop at the same place, and the decision link remains independent of the toggle.
 */
for (const [name, prefs] of [["default sidebar", {}], ["narrow sidebar", { sidebarWidth: 180 }]] as const) {
  test(`the hovered plus on a project row clears the waiting count (${name})`, async ({ page }) => {
    await page.addInitScript((saved) => localStorage.setItem("orbyn.prefs.v1", JSON.stringify(saved)), prefs);
    await page.setViewportSize({ width: 1280, height: 820 });
    await page.goto("/__mock/scenario/default");
    await page.goto("/#/threads/t-done");
    const head = page.locator(".folder-head").filter({ has: page.locator(".folder-needs") }).first();
    await expect(head).toBeVisible();
    const toggle = head.locator(".folder-toggle");
    await head.hover();
    // Hovered, the plus is painted: this is the state the count was found covered in.
    await expect(head.locator(".folder-new")).toHaveCSS("opacity", "1");
    // The count grows leftwards from the row's right end, so the plus keeps its gap whatever the count's width.
    for (const countText of ["1", "128"]) {
      const measured = await head.evaluate((row, text) => {
        const count = row.querySelector(".folder-needs") as HTMLElement;
        (count.querySelector("span[aria-hidden]") as HTMLElement).textContent = text;
        const plus = row.querySelector(".folder-new")!.getBoundingClientRect();
        const box = count.getBoundingClientRect();
        const line = row.getBoundingClientRect();
        return { count: { left: box.left, right: box.right, width: box.width }, plus: { left: plus.left, right: plus.right }, row: { left: line.left, right: line.right } };
      }, countText);
      expect(measured.count.width, `a ${countText} count is drawn`).toBeGreaterThan(0);
      expect(measured.count.right, `the ${countText} count stops short of the plus`).toBeLessThanOrEqual(measured.plus.left);
      expect(measured.count.left, "the count stays inside the row").toBeGreaterThanOrEqual(measured.row.left - 0.5);
      expect(measured.plus.right, "the plus stays inside the row").toBeLessThanOrEqual(measured.row.right + 0.5);
    }
    // Without Crew Preview, the waiting count is non-link text (no leaked #/crew/inbox href).
    await expect(head.locator("a.folder-needs")).toHaveCount(0);
    // Folding still belongs to the project button, and its total stops short of the plus too.
    await toggle.click();
    await expect(toggle).toHaveAttribute("aria-expanded", "false");
    const totals = await head.evaluate((row) => {
      const plus = row.querySelector(".folder-new")!.getBoundingClientRect();
      const total = row.querySelector(".group-count")!.getBoundingClientRect();
      return { plusLeft: plus.left, totalRight: total.right };
    });
    expect(totals.totalRight).toBeLessThanOrEqual(totals.plusLeft);
    // With Crew Preview enabled, the count links directly to Inbox.
    await page.goto("/__mock/scenario/crew");
    await page.goto("/#/threads/t-done");
    const crewHead = page.locator(".folder-head").filter({ has: page.locator(".folder-needs") }).first();
    const inbox = crewHead.locator("a.folder-needs");
    const destination = await inbox.getAttribute("href");
    expect(destination).toMatch(/^#\/crew\/inbox/);
    await inbox.click();
    expect(new URL(page.url()).hash).toBe(destination);
  });
}

/**
 * Row actions show only on pointer hover or keyboard focus, the open row included, and always for multi-selected rows.
 * Hidden, they are out of the Tab order and cover nothing: the open row's status text stays visible.
 */
test("row actions show on hover and focus only, and leave the Tab order and the status text alone otherwise", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 820 });
  await page.goto("/__mock/scenario/default");
  await page.goto("/#/threads/t-done");
  await page.mouse.move(700, 400);
  const open = page.locator(".thread-row[aria-current=page]");
  await expect(open).toBeVisible();
  // The open row: no strip without hover or focus, and its trailing text is not covered.
  const strip = open.locator(".row-actions");
  await expect(open.getByRole("button", { name: "Settle chat" })).toBeHidden();
  // The status text is there and not covered (the strip is hidden, so nothing paints over it).
  await expect(strip).toBeHidden();
  const rowsWithStatus = page.locator(".thread-row").filter({ has: page.locator(".row-rest", { hasText: /\S/ }) });
  expect(await rowsWithStatus.count()).toBeGreaterThan(0);
  await expect(rowsWithStatus.first().locator(".row-rest")).toBeVisible();
  // Every row's buttons are hidden, so Tab cannot land on them.
  const all = page.locator(".thread-row .row-action");
  const count = await all.count();
  expect(count).toBeGreaterThan(3);
  for (let at = 0; at < Math.min(count, 12); at += 1) await expect(all.nth(at)).toBeHidden();
  // Pointer hover shows them, with the tooltips the frames name.
  await open.hover();
  await expect(open.getByRole("button", { name: "Settle chat" })).toBeVisible();
  await expect(open.getByRole("button", { name: "Settle chat" })).toHaveAttribute("title", "Settle");
  await expect(open.getByRole("button", { name: "Snooze chat" })).toHaveAttribute("title", "Snooze");
  await expect(strip).toBeVisible();
  await page.mouse.move(700, 400);
  await expect(open.getByRole("button", { name: "Settle chat" })).toBeHidden();
  // Keyboard focus on another row shows its own strip.
  const other = page.locator("li[data-thread-item] .thread-row:not([aria-current=page])").nth(2);
  await other.focus();
  await page.keyboard.press("ArrowUp");
  await page.keyboard.press("ArrowDown");
  await expect(other).toBeFocused();
  await expect(other.locator(".row-action").first()).toBeVisible();
  // A multi-selected row shows them with no hover and no focus on it.
  await other.click({ modifiers: ["ControlOrMeta"] });
  await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur());
  await page.mouse.move(700, 400);
  const selected = page.locator("li[data-selected] .thread-row");
  await expect(selected.first()).toBeVisible();
  await expect(selected.first().locator(".row-action").first()).toBeVisible();
});

/** A mouse click focuses the row without :focus-visible, so the strip must not stay once the pointer has left. */
test("after a click the strip goes away with the pointer and the row's status text stays uncovered", async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 820 });
  await page.goto("/__mock/scenario/default");
  await page.goto("/#/threads/t-done");
  // The open row: clicking it does not navigate away, so the click leaves it the focused element.
  const row = page.locator(".thread-row[aria-current=page]");
  await expect(row).toBeVisible();
  await row.click();
  await expect.poll(() => page.evaluate(() => document.activeElement?.classList.contains("thread-row"))).toBe(true);
  await page.mouse.move(700, 400);
  await expect(row.locator(".row-action").first()).toBeHidden();
  // A row with a status or age shows it, uncovered, with its neighbour's pointer long gone.
  const withStatus = page.locator(".thread-row").filter({ has: page.locator(".row-rest", { hasText: /\S/ }) }).first();
  await expect(withStatus.locator(".row-rest")).toBeVisible();
  // Keyboard focus is another matter: Tab shows the strip, and Tab again goes into its buttons without hiding it.
  await row.focus();
  await page.keyboard.press("Shift+Tab");
  await page.keyboard.press("Tab");
  await expect(row.locator(".row-action").first()).toBeVisible();
  await page.keyboard.press("Tab");
  await expect(row.locator(".row-action").first()).toBeVisible();
});

test("Reviews keeps history inside a minimum Mac sidebar and leaves the filter usable", async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ sidebarWidth: 180, projectFolders: false })));
  await page.setViewportSize({ width: 1280, height: 800 });
  for (const [endpoint, patch] of [["shell", { attached: true }], ["info", { platform: "macos" }]] as const) {
    await page.route(`**/api/${endpoint}`, async (route) => {
      const response = await route.fetch();
      await route.fulfill({ response, json: { ...(await response.json()), ...patch } });
    });
  }
  await page.goto("/__mock/scenario/default?to=/%23/pulls");
  await expect(page.locator(".titlebar-lights")).toHaveCSS("width", "64px");
  const forward = await page.locator(".titlebar [aria-label=Forward]").boundingBox();
  const side = await page.locator(".sidebar").boundingBox();
  expect(forward!.x + forward!.width).toBeLessThan(side!.x + side!.width);
  await expect(page.getByRole("group", { name: "Chats grouped by project" })).toHaveCount(0);
  const search = page.getByLabel("Filter pull requests", { exact: true });
  await search.click();
  await page.getByRole("button", { name: "Hide sidebar" }).click();
  await search.click();
  await expect(search).toBeFocused();
});

test("compact Reviews keeps its filter when returning from a single detail", async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 800 });
  await page.goto("/__mock/scenario/default?to=/%23/pulls");
  const search = page.getByLabel("Filter pull requests", { exact: true });
  await search.fill("approval");
  const row = page.getByRole("option", { name: /Add approval timeouts/ });
  await row.press("Enter");
  await expect(search).toBeHidden();
  await page.getByRole("link", { name: "Back to pull requests" }).click();
  await expect(search).toHaveValue("approval");
  await expect(row).toBeFocused();
});

test("collapsed shortcuts keep their full column beside an unsaved editor", async ({ page }) => {
  await page.setViewportSize({ width: 1600, height: 900 });
  await page.addInitScript(() => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ panelOpen: true, projectFolders: true })));
  await page.route(/\/api\/threads\/t-done\/diff(?:\?|$)/, route => route.fulfill({
    json: [{ path: "Cargo.toml", patch: "@@ -0,0 +1 @@\n+first\n", status: "added", additions: 1, deletions: 0 }],
  }));
  await page.goto("/__mock/scenario/crew?to=/%23/threads/t-done");
  const panel = page.getByRole("complementary", { name: "Thread context" });
  await panel.getByRole("button", { name: "Open a tab" }).click();
  await page.getByRole("menuitem", { name: /^Changes/ }).click();
  await panel.getByRole("button", { name: "Actions for Cargo.toml" }).click();
  await page.getByRole("menuitem", { name: "Open in tab" }).click();
  // Chat previews are read-only. Leave a real unsaved buffer in Code, then return to Chat.
  const edit = panel.getByRole("button", { name: "Edit in Code", exact: true });
  await edit.click();
  const editor = editorBox(page, "Cargo.toml");
  await editor.click();
  await page.keyboard.press("ControlOrMeta+a");
  await page.keyboard.insertText("# pending edit");
  await expect(editor).toHaveText("# pending edit");
  await codeTopBar(page).getByRole("button", { name: "Back to Chat" }).click();
  await page.getByRole("button", { name: "Hide sidebar" }).click();
  const shortcuts = page.getByRole("navigation", { name: "Chat shortcuts" });
  await expect(shortcuts).toHaveCSS("width", "56px");
  const main = await page.locator("#main").boundingBox();
  expect(main!.x).toBe(56);
  expect(main!.width).toBe(1544);
  for (const row of await shortcuts.locator(".nav-row").all()) await row.click({ trial: true });
  const search = shortcuts.getByRole("button", { name: "Quick jump, search chats" });
  await search.click();
  await expect(page.getByRole("dialog", { name: "Search chats" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(search).toBeFocused();
  await edit.click();
  await expect(editor).toHaveText("# pending edit");
});

for (const workspaceLayout of ["console", "reading"]) {
  test(`compact thread actions retain their bottom hit area in ${workspaceLayout}`, async ({ page }) => {
    await page.addInitScript(layout => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ workspaceLayout: layout })), workspaceLayout);
    await page.setViewportSize({ width: 600, height: 820 });
    await page.goto("/__mock/scenario/default?to=/%23/threads/t-done");
    for (const width of [600, 640, 641]) {
      await page.setViewportSize({ width, height: 820 });
      for (const name of ["Show side panel", "Thread menu"]) {
        const button = page.getByRole("button", { name, exact: true });
        await expect(button).toHaveCSS("height", width <= 640 ? "44px" : "28px");
        expect(await button.evaluate(el => {
          const { left, right, top, bottom } = el.getBoundingClientRect();
          const x = (left + right) / 2;
          const y = (top + bottom) / 2;
          const points = [[x, y], [x, top + 1], [x, bottom - 1], [left + 1, y], [right - 1, y]] as const;
          return points.every(([px, py]) => el.contains(document.elementFromPoint(px, py)));
        }), `${name} at ${width}px`).toBe(true);
      }
    }
  });
}
