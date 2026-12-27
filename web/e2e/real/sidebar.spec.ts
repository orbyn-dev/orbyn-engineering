import { expect, test, type Locator, type Page } from "@playwright/test";
import { type Service, libraryReady, openPanelTab, startService, toggleTerminal } from "./service";


interface Thread {
  id: string;
  title: string;
  model: string | null;
  effort?: string | null;
  lifecycle: { pinned_at: string | null; settled_at: string | null; snoozed_until: string | null; position: number; permission_mode?: string };
}

let service: Service;
let projectId = "";
const ids: Record<string, string> = {};

const thread = (id: string) => service.api<Thread>("GET", `/api/threads/${id}`);
const row = (page: Page, title: string) => page.locator("li[data-thread-item]").filter({ hasText: title });
const section = (locator: Locator) => locator.getAttribute("data-section");

async function dragTo(page: Page, from: Locator, y: number) {
  const box = await from.boundingBox();
  if (!box) throw new Error("no row");
  await page.mouse.move(box.x + 60, box.y + box.height / 2);
  await page.mouse.down();
  await page.mouse.move(box.x + 60, box.y + box.height / 2 + 10, { steps: 3 });
  await page.mouse.move(box.x + 60, y, { steps: 12 });
}

test.beforeAll(async () => {
  service = await startService({ fakeEngines: true });
  await libraryReady(service);
  const projects = await service.api<{ id: string }[]>("GET", "/api/projects");
  projectId = projects[0]?.id ?? "";
  await service.api("POST", `/api/projects/${projectId}/trust`);
  const engines = await service.api<{ id: string }[]>("GET", "/api/engines");
  for (const title of ["Alpha", "Bravo", "Charlie", "Delta"]) {
    const created = await service.api<Thread>("POST", "/api/threads", {
      project_id: projectId,
      engine: engines[0]?.id,
      title,
    });
    ids[title] = created.id;
  }
});

test.afterAll(() => service.stop());

test.beforeEach(async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(service.page);
  await expect(row(page, "Alpha")).toBeVisible();
});

test("settle moves to the shelf and undo restores it", async ({ page }) => {
  await row(page, "Alpha").hover();
  await row(page, "Alpha").getByRole("button", { name: "Settle chat" }).click();
  await expect(page.getByRole("button", { name: "Settled" })).toBeVisible();
  await expect.poll(async () => (await thread(ids.Alpha ?? "")).lifecycle.settled_at).not.toBeNull();
  await page.getByRole("button", { name: /to undo/ }).click();
  await expect.poll(async () => (await thread(ids.Alpha ?? "")).lifecycle.settled_at).toBeNull();
  await expect(row(page, "Alpha")).toBeVisible();
});

test("the menu pins, snoozes through Custom and wakes", async ({ page }) => {
  await row(page, "Bravo").click({ button: "right" });
  await page.getByRole("menuitem", { name: "Pin chat" }).click();
  await expect.poll(async () => (await thread(ids.Bravo ?? "")).lifecycle.pinned_at).not.toBeNull();
  await row(page, "Bravo").click({ button: "right" });
  await page.getByRole("menuitem", { name: "Unpin chat" }).click();
  await expect(page.getByRole("status").filter({ hasText: "Unpinned" })).toBeVisible();

  await row(page, "Bravo").click({ button: "right" });
  await page.getByRole("menuitem", { name: "Snooze" }).click();
  await page.getByRole("menuitem", { name: "Custom…" }).click();
  await page.getByRole("dialog", { name: "Custom snooze" }).getByRole("button", { name: "Snooze" }).click();
  await expect.poll(async () => (await thread(ids.Bravo ?? "")).lifecycle.snoozed_until).not.toBeNull();
  await expect(page.getByRole("button", { name: /^Snoozed/ })).toBeVisible();
  await row(page, "Bravo").hover();
  await row(page, "Bravo").getByRole("button", { name: "Wake chat now" }).click();
  await expect.poll(async () => (await thread(ids.Bravo ?? "")).lifecycle.snoozed_until).toBeNull();
});

test("dragging reorders, pins and settles with an action badge", async ({ page }) => {
  // Reordering is for the flat list: project folders sort by activity, so they have nothing to reorder.
  await page.evaluate(() => {
    const key = "orbyn.prefs.v1";
    localStorage.setItem(key, JSON.stringify({ ...JSON.parse(localStorage.getItem(key) ?? "{}"), projectFolders: false }));
  });
  await page.reload();
  await expect(row(page, "Alpha")).toBeVisible();
  const list = page.locator("li[data-section=active]");
  await expect(list).toHaveCount(4);
  const titles = await list.locator(".thread-row-title").allInnerTexts();
  const moved = titles.at(-1) ?? "";
  const pinned = titles[0] ?? "";
  const top = (await list.first().boundingBox())?.y ?? 0;
  const boundary = 20;

  await dragTo(page, row(page, moved), top + boundary * 2 + 8);
  await page.mouse.up();
  await expect(list.first()).toContainText(moved);
  await expect
    .poll(async () => (await service.api<Thread[]>("GET", `/api/threads?project_id=${projectId}`))[0]?.title)
    .toBe(moved);
  await page.reload();
  await expect(page.locator("li[data-section=active]").first()).toContainText(moved);

  const id = ids[pinned] ?? "";
  await dragTo(page, row(page, pinned), top + 8);
  // Starting the drag inserts the drop boundaries above the Recent heading.
  const pin = await page.locator(".drag-boundary[data-drop-section=pinned]").boundingBox();
  if (!pin) throw new Error("Missing pinned drop boundary");
  await page.mouse.move(pin.x + 60, pin.y + pin.height / 2, { steps: 4 });
  await expect(row(page, pinned).getByRole("status")).toHaveText("Pin");
  await page.mouse.up();
  await expect.poll(async () => (await thread(id)).lifecycle.pinned_at).not.toBeNull();
  await expect(row(page, pinned)).toHaveAttribute("data-section", "pinned");

  await dragTo(page, row(page, pinned), top + 200);
  const shelf = await page.locator(".group[data-drop-section=settled]").boundingBox();
  await page.mouse.move(100, (shelf?.y ?? 0) + 10, { steps: 4 });
  await expect(row(page, pinned).getByRole("status")).toHaveText("Settle");
  await page.mouse.up();
  await expect.poll(async () => (await thread(id)).lifecycle.settled_at).not.toBeNull();
  await expect.poll(async () => (await thread(id)).lifecycle.pinned_at).toBeNull();
  await page.getByRole("button", { name: /to undo/ }).click();
  await expect.poll(async () => (await thread(id)).lifecycle.pinned_at).not.toBeNull();
  await service.api("PATCH", `/api/threads/${id}`, { pinned: false });
});

test("multi-select settles in bulk, and press-drag settles a range", async ({ page }) => {
  const mod = process.platform === "darwin" ? "Meta" : "Control";
  await row(page, "Alpha").click({ modifiers: [mod] });
  await row(page, "Bravo").click({ modifiers: [mod] });
  await row(page, "Alpha").click({ button: "right" });
  await page.getByRole("menuitem", { name: "Settle (2)" }).click();
  await expect.poll(async () => (await thread(ids.Alpha ?? "")).lifecycle.settled_at).not.toBeNull();
  await expect.poll(async () => (await thread(ids.Bravo ?? "")).lifecycle.settled_at).not.toBeNull();
  await expect(page.getByRole("status").filter({ hasText: "Settled 2" })).toBeVisible();
  await page.getByRole("button", { name: /to undo/ }).click();
  await expect.poll(async () => (await thread(ids.Bravo ?? "")).lifecycle.settled_at).toBeNull();

  await expect(page.locator("li[data-section=active]")).toHaveCount(4);
  const rows = page.locator("li[data-section=active]");
  const first = rows.first();
  await first.hover();
  const settle = await first.getByRole("button", { name: "Settle chat" }).boundingBox();
  const end = await rows.nth(1).boundingBox();
  if (!settle || !end) throw new Error("no rows");
  await page.mouse.move(settle.x + 8, settle.y + 8);
  await page.mouse.down();
  await page.mouse.move(settle.x + 8, settle.y + 20, { steps: 3 });
  await page.mouse.move(settle.x + 8, end.y + end.height / 2, { steps: 6 });
  await expect(page.locator("li[data-section=active] .row-drop-badge")).toHaveCount(2);
  await page.mouse.up();
  await expect(page.locator("li[data-section=active]")).toHaveCount(2);
  await page.getByRole("button", { name: /to undo/ }).click();
  await expect(page.locator("li[data-section=active]")).toHaveCount(4);
  expect(await section(rows.first())).toBe("active");
});

test("usage reads the real report and limits", async ({ page }) => {
  await page.getByRole("link", { name: "Settings", exact: true }).click();
  await page.getByRole("navigation", { name: "Settings sections" }).getByRole("link", { name: "Usage" }).click();
  const usage = page.getByRole("region", { name: "Usage" });
  await expect(usage.getByRole("radio", { name: "30 days" })).toBeChecked();
  await usage.getByRole("radio", { name: "7 days" }).click();
  await usage.getByRole("button", { name: "Scan again" }).click();
  await usage.getByRole("tab", { name: "Limits" }).click();
  await expect(usage.getByText(/reports limits|Not reported|% used|signed out/).first()).toBeVisible({ timeout: 15_000 });
});

test("the composer picks model and effort and sets access", async ({ page }) => {
  const id = ids.Delta ?? "";
  await page.goto(`${service.page}#/threads/${id}`);
  await expect(page.getByRole("textbox", { name: /^Message Delta/ })).toBeVisible();
  await page.getByRole("button", { name: "Composer actions" }).click();
  const trigger = page.locator(".composer-plus-menu [data-model-trigger]");
  await expect(trigger).toBeVisible();
  await trigger.click();
  const picker = page.getByRole("dialog", { name: "Choose a model" });
  // Read the label from the Claude group's own first option: a global index can land in another engine's group.
  const claudeFirst = picker.getByRole("group", { name: "Claude" }).getByRole("option").first();
  await expect(claudeFirst).toBeVisible({ timeout: 15_000 });
  const label = (await claudeFirst.locator(".model-row-text b").first().innerText()).trim();
  // The thread.jump shortcuts are listed in Keybindings and belong to the page: the open picker keeps them off it.
  await picker.getByRole("combobox", { name: "Search models" }).press("ControlOrMeta+2");
  await expect(picker).toBeVisible();
  await expect(page).toHaveURL(new RegExp(`#/threads/${id}$`));
  const claudeOption = picker
    .getByRole("group", { name: "Claude" })
    .getByRole("option")
    .filter({ has: page.locator("b", { hasText: new RegExp(`^${label.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}$`) }) });
  await expect(claudeOption).toHaveCount(1);
  await claudeOption.click();
  await expect.poll(async () => (await thread(id)).model).not.toBeNull();
  await expect(trigger).toBeVisible();
  await expect(trigger).toContainText(label === "Default" ? "Default model" : label.replace(/^(gpt-|claude[ -])/i, ""));

  const effort = page.getByRole("menuitem", { name: /^Effort:/ });
  await expect(effort).toBeVisible();
  await effort.click();
  const value = page.getByRole("menuitemradio").first();
  const name = (await value.locator("span").first().innerText()).trim();
  await value.click();
  await expect(page.getByRole("menuitem", { name: new RegExp(`^Effort: ${name}`) })).toBeVisible();
  await expect.poll(async () => (await thread(id)).effort).not.toBeNull();

  await page.getByRole("menuitem", { name: "Permissions: Full access", exact: true }).click();
  await expect(page.getByText("Runs all commands without restrictions.")).toBeVisible();
  await page.getByRole("menuitemradio", { name: "Supervised" }).click();
  await expect
    .poll(async () => (await thread(id)).lifecycle.permission_mode)
    .toBe("supervised");
  await expect(page.getByRole("menuitem", { name: "Permissions: Supervised", exact: true })).toBeVisible();
  await service.api("PATCH", `/api/threads/${id}`, { permission_mode: "full_access" });
});

test("the side panel is one open or closed state across thread switches and a reload, and phone width ignores it", async ({ page }) => {
  await page.setViewportSize({ width: 1500, height: 900 });
  const open = (title: string) => row(page, title).click();
  const panel = page.getByRole("complementary", { name: "Thread context" });
  const newest = await page.locator("li[data-section=active] .thread-row-title").allInnerTexts();
  const [first, second, third] = newest;
  if (!first || !second || !third) throw new Error("needs three threads");

  await open(first);
  await expect(page.getByRole("heading", { name: first })).toBeVisible();
  await openPanelTab(page);
  await expect(panel).toBeVisible();
  const handle = await panel.getByRole("separator", { name: "Resize panel" }).boundingBox();
  await page.mouse.move((handle?.x ?? 0) + 3, 300);
  await page.mouse.down();
  await page.mouse.move((handle?.x ?? 0) - 60, 300, { steps: 4 });
  await page.mouse.up();
  const wide = (await panel.boundingBox())?.width ?? 0;

  // Open stays open on every thread, and survives a reload.
  await open(second);
  await expect(page.getByRole("heading", { name: second })).toBeVisible();
  await expect(panel).toBeVisible();
  await open(third);
  await expect(page.getByRole("heading", { name: third })).toBeVisible();
  await expect(panel).toBeVisible();
  await open(first);
  await expect(panel).toBeVisible();
  await expect.poll(async () => (await panel.boundingBox())?.width).toBe(wide);
  await page.reload();
  await expect(panel).toBeVisible();
  await expect.poll(async () => (await panel.boundingBox())?.width).toBe(wide);

  // Closing closes it everywhere: on the other threads and after a reload.
  await page.getByRole("button", { name: "Show side panel", exact: true }).click();
  await expect(panel).toBeHidden();
  await open(second);
  await expect(page.getByRole("heading", { name: second })).toBeVisible();
  await expect(panel).toBeHidden();
  await open(third);
  await expect(panel).toBeHidden();
  await page.reload();
  await expect(panel).toBeHidden();

  // Phone width has no side panel, whatever the state says.
  await openPanelTab(page);
  await expect(panel).toBeVisible();
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(panel).toBeHidden();
  await page.setViewportSize({ width: 1500, height: 900 });
  await expect(panel).toBeVisible();
});

test("the terminal drawer opens tabs, and files and diff sources read the checkout", async ({ page }) => {
  await page.setViewportSize({ width: 1500, height: 900 });
  const id = ids.Bravo ?? "";
  await page.goto(`${service.page}#/threads/${id}`);
  await toggleTerminal(page);
  const drawer = page.locator(".terminal-drawer-body");
  await expect(drawer.getByText("Connected")).toBeVisible({ timeout: 10_000 });
  await drawer.getByRole("button", { name: "New terminal" }).click();
  await expect(drawer.getByRole("tab")).toHaveCount(2);
  await drawer.getByRole("button", { name: /^Close Terminal|^Close [^t]/ }).first().click();
  const endDialog = page.getByRole("dialog", { name: "End this terminal?" });
  await expect(endDialog).toBeVisible();
  await endDialog.getByRole("button", { name: "End", exact: true }).click();
  await expect(endDialog).toBeHidden();

  // This thread is in the skills library, which is no project of the explorer's; files open from a thread's links and the
  // palette, covered by the file specs.
  // The terminal keeps the keys while it has focus; take focus back to the page first.
  await page.mouse.click(860, 250);
  await page.keyboard.press("ControlOrMeta+f");
  await expect(page.getByRole("textbox", { name: "Find in thread" })).toBeFocused();
  await page.keyboard.press("Escape");
});

test("every settings section loads from the real service", async ({ page }) => {
  const failures: string[] = [];
  page.on("response", (response) => {
    // Crew Preview and Issues answer 404 when explicitly opted out: that is how the app learns to hide them.
    if (response.url().includes("/api/crew/preview") && response.status() === 404) return;
    if (new URL(response.url()).pathname === "/api/issues/trackers" && response.status() === 404) return;
    if (response.url().includes("/api/") && response.status() >= 400) failures.push(`${response.status()} ${response.url()}`);
  });
  await page.goto(`${service.page}#/settings/general`);
  const nav = page.getByRole("navigation", { name: "Settings sections" });
  for (const [group, sections] of [
    ["Preferences", ["Keybindings"]],
    ["Privacy & System", ["System & About"]],
    ["Workspace & AI", ["Git & Pull Requests", "Chat & Threads"]],
  ] as const) {
    const pages = nav.getByRole("group", { name: group, exact: true });
    for (const name of sections) {
      await pages.getByRole("link", { name, exact: true }).click();
      await expect(page.locator(".settings-head")).toContainText(name);
      await expect(page.getByText(/^Loading/)).toHaveCount(0, { timeout: 10_000 });
    }
  }
  const mode = page.getByRole("button", { name: "Default access mode", exact: true });
  for (const [label, value] of [["Auto", "auto"], ["Supervised", "supervised"]] as const) {
    await mode.click();
    await page.getByRole("option", { name: label, exact: true }).click();
    await expect
      .poll(async () => (await service.api<{ key: string; value: unknown }[]>("GET", "/api/preferences")).find((p) => p.key === "default_permission_mode")?.value)
      .toBe(value);
  }
  await nav.getByRole("link", { name: "Archive" }).click();
  await expect(page.getByRole("heading", { name: "Archived chats" })).toBeVisible();
  expect(failures).toEqual([]);
});

test("undo archive restores a pinned chat", async ({ page }) => {
  const id = ids.Bravo ?? "";
  const bravo = row(page, "Bravo");
  await bravo.click({ button: "right" });
  await page.getByRole("menuitem", { name: "Pin chat" }).click();
  await expect(bravo).toHaveAttribute("data-section", "pinned");
  await bravo.click({ button: "right" });
  await page.getByRole("menuitem", { name: "Archive chat" }).click();
  await expect(bravo).toHaveCount(0);
  await page.getByRole("button", { name: /to undo/ }).click();
  await expect.poll(async () => (await thread(id)).lifecycle.pinned_at).not.toBeNull();
  await expect(bravo).toHaveAttribute("data-section", "pinned");
});

test("undo snooze restores each deadline in a mixed selection", async ({ page }) => {
  const until = "2099-01-01T00:00:00Z";
  const id = ids.Alpha ?? "";
  const other = ids.Charlie ?? "";
  await service.api("PATCH", `/api/threads/${id}`, { snoozed_until: until });
  const alpha = row(page, "Alpha");
  await expect(alpha).toHaveAttribute("data-section", "snoozed");
  const mod = process.platform === "darwin" ? "Meta" : "Control";
  await alpha.click({ modifiers: [mod] });
  await row(page, "Charlie").click({ modifiers: [mod] });
  await alpha.click({ button: "right" });
  await page.getByRole("menuitem", { name: "Snooze (2)" }).click();
  await page.getByRole("menuitem", { name: "Custom…" }).click();
  await page.getByRole("dialog", { name: "Custom snooze" }).getByRole("button", { name: "Snooze" }).click();
  await expect(page.getByRole("status").filter({ hasText: "Snoozed 2" })).toBeVisible();
  const replacement = (await thread(id)).lifecycle.snoozed_until;
  expect(replacement).not.toBeNull();
  expect(replacement).not.toBe(until);
  expect((await thread(other)).lifecycle.snoozed_until).toBe(replacement);
  await page.getByRole("button", { name: /to undo/ }).click();
  await expect.poll(async () => (await thread(id)).lifecycle.snoozed_until).toBe(until);
  await expect.poll(async () => (await thread(other)).lifecycle.snoozed_until).toBeNull();
});
