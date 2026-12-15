import { expect, test, type Locator, type Page } from "@playwright/test";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createServer, type Server } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { FAKE_ENGINE, openDetails, openPanelTab, settled, startProject, toggleTerminal, type Service } from "./service";

// Real service layout checks cover overflow, wrapping, responsive grids and overlay bounds.

let service: Service;
let projectId = "";
let wrapperDir = "";
let site: Server;
let siteOrigin = "";
let fakeEngineBin = "";

const noPageHorizontalOverflow = async (page: Page) => {
  expect(
    await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth),
    "page documentElement must not overflow horizontally",
  ).toBe(true);
};

const expectFitsInside = async (child: Locator, containerWidth: number, containerLeft = 0) => {
  const box = await child.boundingBox();
  expect(box).not.toBeNull();
  expect(box!.x).toBeGreaterThanOrEqual(containerLeft - 1);
  expect(box!.x + box!.width).toBeLessThanOrEqual(containerLeft + containerWidth + 1);
  return box!;
};

const expectWithinBox = async (child: Locator, parentBox: { x: number; y: number; width: number; height: number }) => {
  const box = await child.boundingBox();
  expect(box).not.toBeNull();
  expect(box!.x).toBeGreaterThanOrEqual(parentBox.x - 1);
  expect(box!.x + box!.width).toBeLessThanOrEqual(parentBox.x + parentBox.width + 1);
  return box!;
};

const createThread = (title: string, worktree: string | null = null) =>
  service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId,
    engine: "codex",
    title,
    model: null,
    worktree,
    skill_profile: null,
  });

test.beforeAll(async () => {
  wrapperDir = mkdtempSync(join(tmpdir(), "orbyn-narrow-ui-"));
  fakeEngineBin = process.platform === "win32" && !FAKE_ENGINE.endsWith(".exe") ? `${FAKE_ENGINE}.exe` : FAKE_ENGINE;
  const wrapper = join(wrapperDir, "codex-wrapper.mjs");
  const questionFile = join(wrapperDir, "question.md");
  const launcher = process.platform === "win32" ? join(wrapperDir, "codex-wrapper.cmd") : wrapper;
  if (launcher !== wrapper) writeFileSync(launcher, '@echo off\r\nnode "%~dp0\\codex-wrapper.mjs" %*\r\n');
  writeFileSync(
    questionFile,
    [
      "### Narrow layout check",
      "",
      "Use **small** steps and `checks` across every width.",
      "",
      "- First narrow item",
      "- Second narrow item",
      "",
      "| Column | Purpose | Notes |",
      "| --- | --- | --- |",
      "| Layout | 640 px width | No horizontal scroll |",
      "| Actions | Wrap cleanly | Keep focus order |",
      "",
      "```mermaid",
      "graph LR;",
      "  A[NarrowCard]-->B[WrapControls];",
      "  B-->C[Submit];",
      "```",
    ].join("\n"),
  );
  writeFileSync(
    wrapper,
    `#!/usr/bin/env node
import { spawn } from "node:child_process";
import { readFileSync } from "node:fs";
import { createInterface } from "node:readline";

const fake = process.env.ORBYN_E2E_FAKE;
const args = process.argv.slice(2);
if (args[0] !== "app-server") {
  const child = spawn(fake, args, { stdio: "inherit" });
  child.on("exit", (code) => process.exit(code ?? 1));
} else {
  const child = spawn(fake, args, { stdio: ["pipe", "pipe", "inherit"] });
  let richQuestion = false;
  createInterface({ input: process.stdin }).on("line", (line) => {
    try {
      const msg = JSON.parse(line);
      if (msg.method === "turn/start") {
        const text = msg.params?.input?.[0]?.text ?? "";
        richQuestion = text.includes("[rich-question]");
      }
    } catch {}
    child.stdin.write(line + "\\n");
  });
  process.stdin.on("end", () => child.stdin.end());
  createInterface({ input: child.stdout }).on("line", (line) => {
    let message;
    try {
      message = JSON.parse(line);
    } catch {
      process.stdout.write(line + "\\n");
      return;
    }
    if (richQuestion && message.method === "item/tool/requestUserInput" && Array.isArray(message.params?.questions) && message.params.questions[0]) {
      Object.assign(message.params.questions[0], {
        header: "Review",
        question: readFileSync(${JSON.stringify(questionFile)}, "utf8"),
        isSecret: false,
        isOther: true,
        options: [
          { label: "Small batch", description: "Roll out gradually with checks" },
          { label: "All at once", description: "Ship everything together" },
        ],
      });
    }
    process.stdout.write(JSON.stringify(message) + "\\n");
  });
  child.on("exit", (code) => process.exit(code ?? 1));
}
`,
    { mode: 0o755 },
  );

  site = createServer((request, response) => {
    if (request.url === "/favicon.ico") {
      response.statusCode = 404;
      response.end();
      return;
    }
    response.setHeader("Content-Type", "text/html");
    response.setHeader("Cache-Control", "no-store");
    response.end("<title>Narrow preview</title><p>Preview content at narrow width.</p>");
  });
  await new Promise<void>((resolve) => site.listen(0, "127.0.0.1", resolve));
  const address = site.address();
  if (!address || typeof address === "string") throw new Error("Missing preview site address");
  siteOrigin = `http://127.0.0.1:${address.port}`;

  ({ service, projectId } = await startProject({
    fakeEngines: true,
    forge: true,
    env: { ORBYN_CODEX_BIN: launcher, ORBYN_E2E_FAKE: fakeEngineBin },
  }));
});

test.afterAll(async () => {
  let failure: unknown;
  const attempt = async (step: () => Promise<unknown>) => {
    try {
      await step();
    } catch (error) {
      failure ??= error;
    }
  };
  if (service) await attempt(() => service.stop());
  if (site) await attempt(() => new Promise<void>((resolve, reject) => site.close((error) => (error ? reject(error) : resolve()))));
  if (wrapperDir) await attempt(async () => rmSync(wrapperDir, { recursive: true, force: true }));
  if (failure) throw failure;
});

test("welcome-agents-narrow: at 640 px agents keep status visible on row 2 without overflow and recent projects hide thread counts", async ({ page }) => {
  test.setTimeout(60_000);
  await createThread("Welcome narrow thread");
  await page.setViewportSize({ width: 640, height: 900 });
  await page.goto(`${service.page}#/welcome`);
  await expect(page.getByRole("heading", { name: "Welcome to Orbyn Engineering", level: 1 })).toBeVisible({ timeout: 30_000 });

  const agents = page.getByRole("list", { name: "Agents on this computer" });
  await expect(agents.getByRole("listitem")).not.toHaveCount(0);
  await noPageHorizontalOverflow(page);

  for (const row of await agents.getByRole("listitem").all()) {
    await expect(row.locator(".welcome-agent-status")).toBeVisible();
    const cols = await row.evaluate((el) => getComputedStyle(el).gridTemplateColumns.split(" ").length);
    expect(cols).toBe(3);
    const rowBox = await expectFitsInside(row, 640);
    await expectWithinBox(row.locator(".welcome-agent-act"), rowBox);
    await expectWithinBox(row.locator(".welcome-agent-status"), rowBox);
    const detail = row.locator(".welcome-agent-name small");
    expect(await detail.evaluate((el) => getComputedStyle(el).whiteSpace)).toBe("nowrap");
    expect(await detail.evaluate((el) => getComputedStyle(el).textOverflow)).toBe("ellipsis");
    expect(await detail.evaluate((el) => el.scrollWidth <= el.clientWidth + 1)).toBe(true);
  }

  const recentRow = page.locator(".welcome-project-row").first();
  await expect(recentRow).toBeVisible();
  await expect(recentRow.locator(".welcome-quiet").last()).toBeHidden();
  await expectFitsInside(recentRow, 640);
});

test("redact-settings-narrow: secrets rows, formats, and pattern columns adapt cleanly across 768, 640, 520, and 320 px", async ({ page }) => {
  test.setTimeout(60_000);
  const created = await service.api<{ patterns: { id: string; name: string }[] }>("POST", "/api/settings/secrets/patterns", {
    name: "Narrow token pattern",
    pattern: "narrow-[a-z0-9]{8}",
    kind: "regex",
    applies_to: "anywhere",
  });
  const patternId = created.patterns.find((entry) => entry.name === "Narrow token pattern")?.id;
  expect(patternId).toBeTruthy();

  try {
    await page.setViewportSize({ width: 768, height: 900 });
    await page.goto(`${service.page}#/settings/secrets`);
    await expect(page.getByRole("heading", { name: "Where values are hidden" })).toBeVisible({ timeout: 30_000 });
    const table = page.getByRole("table", { name: "Your patterns" });
    await expect(table).toBeVisible();

    // 768 px (> 640): settings sidebar + body sit in 2 columns and all pattern columns show.
    await noPageHorizontalOverflow(page);
    expect(await page.locator(".settings-page").evaluate((el) => getComputedStyle(el).gridTemplateColumns.split(" ").length)).toBe(2);
    await expect(table.getByRole("columnheader", { name: "Type" })).toBeVisible();
    await expect(table.getByRole("columnheader", { name: "Applies to" })).toBeVisible();
    for (const line of await page.locator(".setting-line").all()) {
      await expectFitsInside(line, 768);
    }

    // 640 px (<= 640): settings nav becomes a horizontal strip, pattern table drops Type/Applies to, and Add a pattern stacks .secrets-two.
    await page.setViewportSize({ width: 640, height: 900 });
    await noPageHorizontalOverflow(page);
    expect(await page.locator(".settings-page").evaluate((el) => getComputedStyle(el).gridTemplateColumns.split(" ").length)).toBe(1);
    expect(await page.locator(".settings-nav").evaluate((el) => getComputedStyle(el).flexDirection)).toBe("row");
    await expect(table.getByRole("columnheader", { name: "Type" })).toBeHidden();
    await expect(table.getByRole("columnheader", { name: "Applies to" })).toBeHidden();
    await expectFitsInside(table, 640);
    for (const line of await page.locator(".setting-line").all()) {
      await expectFitsInside(line, 640);
    }

    // 520 px (<= 640): stacked settings nav + pattern table without Type/Applies to, and Add a pattern stacks .secrets-two.
    await page.setViewportSize({ width: 520, height: 900 });
    await noPageHorizontalOverflow(page);
    expect(await page.locator(".settings-page").evaluate((el) => getComputedStyle(el).gridTemplateColumns.split(" ").length)).toBe(1);
    expect(await page.locator(".settings-nav").evaluate((el) => getComputedStyle(el).flexDirection)).toBe("row");
    await expect(table.getByRole("columnheader", { name: "Type" })).toBeHidden();
    await expect(table.getByRole("columnheader", { name: "Applies to" })).toBeHidden();
    await expectFitsInside(table, 520);

    await page.getByRole("button", { name: "Add pattern" }).click();
    const dialog = page.getByRole("dialog", { name: "Add a pattern" });
    await expect(dialog).toBeVisible();
    expect(await dialog.locator(".secrets-two").evaluate((el) => getComputedStyle(el).gridTemplateColumns.split(" ").length)).toBe(1);
    await expectFitsInside(dialog, 520);
    await dialog.getByRole("button", { name: "Cancel" }).click();
    await expect(dialog).toBeHidden();

    // 320 px: every setting row, format switch, pattern row, and Add pattern button fit without horizontal overflow.
    await page.setViewportSize({ width: 320, height: 900 });
    await noPageHorizontalOverflow(page);
    await expect(table.getByRole("columnheader", { name: "Type" })).toBeHidden();
    await expect(table.getByRole("columnheader", { name: "Applies to" })).toBeHidden();
    await expectFitsInside(table, 320);
    await expectFitsInside(page.getByRole("button", { name: "Add pattern" }), 320);
    for (const line of await page.locator(".setting-line").all()) {
      await expectFitsInside(line, 320);
    }
  } finally {
    if (patternId) await service.api("DELETE", `/api/settings/secrets/patterns/${encodeURIComponent(patternId)}`);
  }
});

test("usage-env-narrow: environment filter, scan line, details list, and menu fit 640 px without horizontal overflow", async ({ page }) => {
  test.setTimeout(60_000);
  const folder = join(service.dataDir, "../claude/projects/narrow");
  mkdirSync(folder, { recursive: true });
  writeFileSync(
    join(folder, "s.jsonl"),
    `${JSON.stringify({
      timestamp: new Date().toISOString(),
      message: { id: "m-narrow", model: "narrow-usage-model", usage: { input_tokens: 1200, output_tokens: 300 } },
    })}\n`,
  );

  await page.setViewportSize({ width: 640, height: 900 });
  await page.goto(`${service.page}#/usage`);
  const usage = page.getByRole("region", { name: "Usage" });
  await expect(usage).toBeVisible({ timeout: 30_000 });
  await usage.getByRole("button", { name: "Scan again" }).click();
  await expect(usage.getByRole("row", { name: /narrow-usage-model/ })).toBeVisible();
  await noPageHorizontalOverflow(page);

  await expectFitsInside(usage.locator(".usage-filters"), 640);
  const scanGroup = usage.getByRole("group", { name: "Scan status" });
  await expectFitsInside(scanGroup, 640);
  await expectWithinBox(usage.getByRole("button", { name: "Scan again" }), await scanGroup.boundingBox() ?? { x: 0, y: 0, width: 640, height: 900 });

  await scanGroup.getByRole("button", { name: "Details" }).click();
  const detailsList = usage.getByRole("list", { name: "Scan details" });
  await expect(detailsList).toBeVisible();
  await expectFitsInside(detailsList, 640);
  await noPageHorizontalOverflow(page);

  await usage.getByRole("button", { name: "Environment" }).click();
  const envMenu = page.getByRole("menu", { name: "Environment" });
  await expect(envMenu).toBeVisible();
  await expect(envMenu.getByRole("menuitem", { name: "This computer" })).toBeVisible();
  const noPeers = envMenu.getByRole("menuitem", { name: /No other computers synced/ });
  await expect(noPeers).toBeDisabled();
  await expect(noPeers).toContainText("Relay ready");
  await expectFitsInside(envMenu, 640);
  await page.keyboard.press("Escape");
});

test("usage-claude-windows-narrow: Claude non-reported note and Codex quota bars fit 640 px without clipping or overflow", async ({ page }) => {
  test.setTimeout(60_000);
  await page.setViewportSize({ width: 640, height: 900 });
  await page.goto(`${service.page}#/usage`);
  const usage = page.getByRole("region", { name: "Usage" });
  await usage.getByRole("tab", { name: "Limits" }).click();

  await expect(usage.getByRole("heading", { name: /^Claude Code/ })).toBeVisible({ timeout: 30_000 });
  await expect(usage.getByText("Claude Code doesn’t report one. Usage is on the Usage tab.")).toBeVisible();
  await expect(usage.getByRole("heading", { name: /^Codex/ })).toBeVisible();
  await expect(usage.getByRole("meter").first()).toBeVisible();
  await noPageHorizontalOverflow(page);

  const windows = usage.locator(".limit-win");
  expect(await windows.count()).toBeGreaterThanOrEqual(2);
  for (const win of await windows.all()) {
    const rowBox = await expectFitsInside(win, 640);
    const bar = win.locator(".limit-bar");
    if ((await bar.count()) > 0) {
      await expectWithinBox(bar, rowBox);
      await expectWithinBox(win.locator(".limit-pct"), rowBox);
      await expectWithinBox(win.locator(".limit-end"), rowBox);
    } else {
      await expectWithinBox(win.getByText("Not reported", { exact: true }), rowBox);
    }
  }
});

test("usage-providers-narrow: provider limits rows fit 640 px without clipping and hide the wide intro", async ({ page }) => {
  test.setTimeout(60_000);
  await service.api("POST", "/api/engines/custom", {
    id: "kiro",
    name: "Kiro",
    tier: "acp",
    target: fakeEngineBin,
    args: ["acp"],
  });

  await page.setViewportSize({ width: 640, height: 900 });
  await page.goto(`${service.page}#/usage`);
  const usage = page.getByRole("region", { name: "Usage" });
  await usage.getByRole("tab", { name: "Limits" }).click();

  const providersGroup = usage.getByRole("region", { name: "Reported by each engine" });
  await expect(providersGroup).toBeVisible({ timeout: 30_000 });
  // @media (max-width: 700px) hides the wide intro paragraph at 640 px.
  await expect(providersGroup.locator(".limit-intro")).toBeHidden();
  const kiroRow = providersGroup.locator(".limit-prow").filter({ hasText: "Kiro" });
  await expect(kiroRow).toBeVisible();
  await expect(kiroRow.getByText("No supported route yet")).toBeVisible();
  await expect(kiroRow.getByText("Not reported")).toBeVisible();
  await noPageHorizontalOverflow(page);

  for (const prow of await providersGroup.locator(".limit-prow").all()) {
    const rowBox = await expectFitsInside(prow, 640);
    await expectWithinBox(prow.locator(".limit-pend"), rowBox);
  }
});

test("details-popover-narrow: opens in the overlay Thread context panel with wrapping values at 640 px and as a full-screen sheet below 600 px", async ({ page }) => {
  test.setTimeout(60_000);
  const thread = await createThread("Narrow details", "very-long-worktree-branch-name-for-narrow-details-ellipsis-check");
  await page.setViewportSize({ width: 640, height: 900 });
  await page.goto(`${service.page}#/threads/${thread.id}`);

  const card = await openDetails(page);
  await expect(card).toBeVisible();
  const panel = page.getByRole("complementary", { name: "Thread context" });
  await expect(panel).toHaveAttribute("data-mode", "overlay");
  await expect(panel.getByRole("tab", { name: "Activity", exact: true })).toHaveAttribute("aria-selected", "true");
  await expect(panel.getByRole("group", { name: "Activity section" }).getByRole("button", { name: "Details", exact: true })).toHaveAttribute("aria-pressed", "true");
  await expect(page.getByRole("dialog", { name: "Thread details" })).toHaveCount(0);
  await expect(panel.locator(".details-grab")).toHaveCount(0);
  // At 640 px the overlay panel defaults to 380 px (capped at 60vw = 384 px).
  const popBox = await expectFitsInside(panel, 640);
  expect(popBox.width).toBeLessThanOrEqual(385);
  await noPageHorizontalOverflow(page);

  const branchValue = panel.locator(".details-panel .drow .dv .mono").first();
  const branchSub = panel.locator(".details-panel .drow .dv small").first();
  await expect(branchValue).toBeVisible();
  await expect(branchSub).toBeVisible();
  for (const el of [branchValue, branchSub]) {
    expect(await el.evaluate((node) => getComputedStyle(node).whiteSpace)).toBe("normal");
    expect(await el.evaluate((node) => getComputedStyle(node).overflowWrap)).toBe("anywhere");
    expect(await el.evaluate((node) => node.scrollWidth <= node.clientWidth + 1 && node.scrollHeight <= node.clientHeight + 1)).toBe(true);
    await expectWithinBox(el, popBox);
  }

  // Below 600 px the phone closes the desktop panel; reopening Details uses the full-screen sheet with Back to thread.
  await page.setViewportSize({ width: 500, height: 844 });
  await expect(panel).toHaveCount(0);
  const sheetCard = await openDetails(page);
  await expect(panel).toHaveAttribute("data-mode", "sheet");
  await expect(panel.locator(".drawer-head").getByRole("button", { name: "Back to thread", exact: true })).toBeVisible();
  await expect(panel.locator(".details-grab")).toHaveCount(0);
  await expect(page.getByRole("dialog", { name: "Thread details" })).toHaveCount(0);
  await expect(sheetCard).toBeVisible();
  const sheetBox = await expectFitsInside(panel, 500);
  expect(sheetBox.x).toBeLessThanOrEqual(1);
  expect(Math.abs(sheetBox.width - 500)).toBeLessThanOrEqual(2);
  expect(sheetBox.y + sheetBox.height).toBeLessThanOrEqual(845);
  await noPageHorizontalOverflow(page);
});

test("question-rich-narrow: rich markdown question, diagram, table, options, and actions fit 640 px without overflow", async ({ page }) => {
  test.setTimeout(60_000);
  const thread = await createThread("Rich question narrow");
  await page.setViewportSize({ width: 640, height: 900 });
  await page.goto(`${service.page}#/threads/${thread.id}`);
  await expect(page.getByRole("heading", { name: "Rich question narrow", exact: true })).toBeVisible({ timeout: 30_000 });

  await service.api("POST", `/api/threads/${thread.id}/runs`, { prompt: "[question] [rich-question]" });
  const card = page.getByRole("region", { name: "Question from the agent" });
  await expect(card.getByRole("heading", { name: "Narrow layout check" })).toBeVisible({ timeout: 20_000 });
  await expect(card.locator(".md strong").filter({ hasText: "small" })).toHaveCount(1);
  await expect(card.locator(".md-table-wrap table")).toBeVisible();
  await expect(card.getByRole("img", { name: "Diagram", exact: true })).toBeVisible();

  await noPageHorizontalOverflow(page);
  const cardBox = await expectFitsInside(card, 640);
  await expectWithinBox(card.locator(".md-table-wrap"), cardBox);
  await expectWithinBox(card.locator(".md-diagram"), cardBox);
  for (const option of await card.locator(".question-options button").all()) {
    await expectWithinBox(option, cardBox);
  }
  await expectWithinBox(card.getByPlaceholder("Other answer"), cardBox);
  await expectWithinBox(card.getByText("Attach a file"), cardBox);
  await expectWithinBox(card.getByRole("button", { name: "Dismiss", exact: true }), cardBox);
  await expectWithinBox(card.getByRole("button", { name: "Submit answers", exact: true }), cardBox);

  await card.getByRole("button", { name: "Dismiss", exact: true }).click();
  await expect(card).toBeHidden();
  await settled(service, thread.id);
});

test("input-narrow: terminal input head, editor, hints, and history popup fit 640 px without horizontal overflow", async ({ page }) => {
  test.setTimeout(90_000);
  const thread = await createThread("Terminal input narrow");
  await page.setViewportSize({ width: 640, height: 900 });
  await page.goto(`${service.page}#/threads/${thread.id}`);
  await expect(page.getByRole("heading", { name: "Terminal input narrow", exact: true })).toBeVisible({ timeout: 30_000 });

  await toggleTerminal(page);
  await page.getByRole("button", { name: "Toggle command bar", exact: true }).click();
  const field = page.getByPlaceholder("Type a command, or ask a question");
  await expect(field).toBeVisible({ timeout: 30_000 });
  await noPageHorizontalOverflow(page);

  const wrapper = page.locator(".term-input");
  const inputBox = await expectFitsInside(wrapper, 640);
  await expectWithinBox(wrapper.locator(".term-input-head"), inputBox);
  await expectWithinBox(wrapper.locator(".term-input-edit"), inputBox);
  await expectWithinBox(wrapper.locator(".term-input-note"), inputBox);
  await expectWithinBox(wrapper.locator(".term-input-hints"), inputBox);
  expect(await wrapper.locator(".term-input-note").evaluate((el) => el.scrollWidth <= el.clientWidth + 1)).toBe(true);

  const rows = page.locator(".terminal-drawer-body .xterm-rows > div");
  await expect(async () => {
    await field.fill("echo INPUT_NARROW_OK");
    await field.press("Enter");
    await expect(rows.filter({ hasText: /^INPUT_NARROW_OK\s*$/ }).first()).toBeVisible({ timeout: 4000 });
  }).toPass({ timeout: 25_000 });

  await field.focus();
  await page.keyboard.press("Control+r");
  const search = page.getByRole("dialog", { name: "Search history" });
  await expect(search).toBeVisible();
  await expect(search.getByRole("option", { name: /echo INPUT_NARROW_OK/ })).toBeVisible();
  await expectFitsInside(search, 640);
  await page.keyboard.press("Escape");
  await expect(search).toBeHidden();
});

test("english-narrow: plain-English prompt detection, chip, note, and undo bar wrap cleanly at 640 px", async ({ page }) => {
  test.setTimeout(90_000);
  const thread = await createThread("English narrow");
  await page.setViewportSize({ width: 640, height: 900 });
  await page.goto(`${service.page}#/threads/${thread.id}`);
  await expect(page.getByRole("heading", { name: "English narrow", exact: true })).toBeVisible({ timeout: 30_000 });

  await toggleTerminal(page);
  await page.getByRole("button", { name: "Toggle command bar", exact: true }).click();
  const field = page.getByPlaceholder("Type a command, or ask a question");
  await expect(field).toBeVisible({ timeout: 30_000 });

  await field.fill("why does the login test fail?");
  const wrapper = page.locator(".term-input");
  await expect(wrapper.locator(".term-input-chip")).toHaveText(/Prompt to /);
  await expect(wrapper.locator(".term-input-note")).toContainText("Reads like a question.");
  await noPageHorizontalOverflow(page);

  const inputBox = await expectFitsInside(wrapper, 640);
  await expectWithinBox(wrapper.locator(".term-input-head"), inputBox);
  await expectWithinBox(wrapper.locator(".term-input-chip"), inputBox);
  await expectWithinBox(wrapper.locator(".term-input-note"), inputBox);

  await field.press("Enter");
  const undoBar = wrapper.locator(".term-input-undo");
  await expect(undoBar).toBeVisible({ timeout: 15_000 });
  await expect(undoBar.getByRole("button", { name: "Undo" })).toBeVisible();
  await expectWithinBox(undoBar, inputBox);
  await noPageHorizontalOverflow(page);

  const modeGroup = wrapper.getByRole("group", { name: "Where Enter sends the line" });
  await modeGroup.getByRole("button", { name: "Engine", exact: true }).click();
  await expect(modeGroup.getByRole("button", { name: "Engine", exact: true })).toHaveAttribute("aria-pressed", "true");
  // Empty lines intentionally route to Shell; enter text so Engine mode routes to the engine and shows the Sparkles prompt.
  await field.fill("explain the login failure");
  await expect(wrapper.locator(".term-input-prompt svg")).toBeVisible();
  await expectWithinBox(wrapper.locator(".term-input-edit"), inputBox);
  await settled(service, thread.id);
});

test("x-term-split-narrow: horizontal split panes and close controls fit 640 px side by side without overflow", async ({ page }) => {
  test.setTimeout(90_000);
  const thread = await createThread("Terminal split narrow");
  const opened = await service.api<{ id: string; group: string }>("POST", `/api/threads/${thread.id}/terminals`, {
    title: "Narrow split",
  });

  await page.setViewportSize({ width: 640, height: 900 });
  await page.goto(`${service.page}#/threads/${thread.id}`);
  await expect(page.getByRole("heading", { name: "Terminal split narrow", exact: true })).toBeVisible({ timeout: 30_000 });

  await toggleTerminal(page);
  const terminalsList = page.getByRole("tablist", { name: "Terminals" });
  const tab = terminalsList.getByRole("tab", { name: "Narrow split", exact: true });
  await expect(tab).toBeVisible({ timeout: 30_000 });
  await tab.click();

  const firstPane = page.locator(".terminal-splits .xterm-helper-textarea");
  await expect(firstPane).toHaveCount(1);
  await firstPane.focus();
  await page.keyboard.press("ControlOrMeta+d");

  const views = page.locator(".terminal-splits .term-view");
  await expect(views).toHaveCount(2, { timeout: 20_000 });
  await noPageHorizontalOverflow(page);

  const panelBox = await expectFitsInside(page.getByRole("complementary", { name: "Thread context" }), 640);
  const pane1 = await expectWithinBox(views.nth(0), panelBox);
  const pane2 = await expectWithinBox(views.nth(1), panelBox);
  expect(pane2.x).toBeGreaterThanOrEqual(pane1.x + pane1.width - 2);
  expect(pane1.width).toBeGreaterThan(170);
  expect(pane2.width).toBeGreaterThan(170);

  await expectWithinBox(views.nth(0).locator(".term-view-title"), pane1);
  await expectWithinBox(views.nth(1).locator(".term-view-title"), pane2);
  await expectWithinBox(views.nth(0).getByRole("button", { name: /^Close pane / }), pane1);
  await expectWithinBox(views.nth(1).getByRole("button", { name: /^Close pane / }), pane2);

  await terminalsList.getByRole("button", { name: /^Close Narrow split/ }).click();
  const confirm = page.getByRole("dialog", { name: "End this tab?" });
  await expect(confirm).toBeVisible();
  await confirm.getByRole("button", { name: "End all", exact: true }).click();
  await expect.poll(async () => {
    const all = await service.api<{ group: string }[]>("GET", `/api/threads/${thread.id}/terminals`);
    return all.filter((entry) => entry.group === opened.group).length;
  }).toBe(0);
});

test("preview-more-narrow: browser toolbar wraps and Page actions menu clamps inside a 320 px viewport", async ({ page }) => {
  test.setTimeout(90_000);
  const thread = await createThread("Preview narrow");
  const tab = await service.api<{ id: string }>("POST", `/api/threads/${thread.id}/previews`, { url: `${siteOrigin}/` });

  try {
    await page.setViewportSize({ width: 320, height: 844 });
    await page.goto(`${service.page}#/threads/${thread.id}`);
    await openPanelTab(page, "Browser");
    const panel = page.getByRole("region", { name: "Browser panel", exact: true });
    await expect(panel.getByRole("tab", { name: "Narrow preview", exact: true })).toBeVisible({ timeout: 30_000 });
    await noPageHorizontalOverflow(page);

    const bar = panel.locator(".browser-bar");
    const barBox = await expectFitsInside(bar, 320);
    await expectWithinBox(panel.getByRole("combobox", { name: "Search or enter URL" }), barBox);
    const moreBtn = panel.getByRole("button", { name: "More page actions" });
    await expectWithinBox(moreBtn, barBox);

    await moreBtn.click();
    const menu = page.getByRole("menu", { name: "Page actions" });
    await expect(menu).toBeVisible();
    const menuBox = await expectFitsInside(menu, 320);
    expect(menuBox.x).toBeGreaterThanOrEqual(7);
    expect(menuBox.x + menuBox.width).toBeLessThanOrEqual(313);
    expect(menuBox.y).toBeGreaterThanOrEqual(0);
    expect(menuBox.y + menuBox.height).toBeLessThanOrEqual(844);
    await expect(menu.getByRole("menuitem", { name: "Hard reload", exact: true })).toBeVisible();
    await expect(menu.getByRole("menuitem", { name: "Clear cache", exact: true })).toBeVisible();

    await page.keyboard.press("Escape");
    await expect(menu).toBeHidden();
  } finally {
    await service.api("DELETE", `/api/threads/${thread.id}/previews/${tab.id}`);
    await expect.poll(() => existsSync(join(service.dataDir, "preview-profiles", tab.id))).toBe(false);
  }
});

test("t3gap-family-phone: fork relation line ellipsizes and Linked threads opens as a full-width sheet at 390x844", async ({ page }) => {
  test.setTimeout(60_000);
  const root = await createThread("Root thread with a long title for narrow phone ellipsis truncation");
  const fork = await service.api<{ id: string }>("POST", `/api/threads/${root.id}/fork`, {
    title: "Forked phone thread with a long title",
  });

  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(`${service.page}#/threads/${fork.id}`);

  const line = page.locator(".fam-line");
  await expect(line).toBeVisible({ timeout: 30_000 });
  await expect(line).toContainText("Fork of");
  const lineBox = await expectFitsInside(line, 390);
  const parentLink = line.getByRole("link");
  expect(await parentLink.evaluate((el) => getComputedStyle(el).whiteSpace)).toBe("nowrap");
  expect(await parentLink.evaluate((el) => getComputedStyle(el).textOverflow)).toBe("ellipsis");
  expect(await parentLink.evaluate((el) => getComputedStyle(el).overflowX)).toBe("hidden");
  await expectWithinBox(parentLink, lineBox);
  await noPageHorizontalOverflow(page);

  const chip = page.getByRole("button", { name: "Linked threads", exact: true });
  await expect(chip).toContainText("Linked 1");
  await chip.click();

  const sheet = page.getByRole("dialog", { name: "Linked threads" });
  await expect(sheet).toBeVisible();
  await expect(sheet).toHaveAttribute("aria-modal", "true");
  await expect(sheet.locator("[data-sheet-handle]")).toBeVisible();
  // .pulls-sheet enters with @starting-style { translate: 0 100% } over --m-slow (300ms); wait for it to settle at bottom: 0.
  await expect.poll(async () => {
    const box = await sheet.boundingBox();
    return box ? box.y + box.height : Infinity;
  }).toBeLessThanOrEqual(845);
  const sheetBox = await expectFitsInside(sheet, 390);
  expect(sheetBox.x).toBeLessThanOrEqual(1);
  expect(Math.abs(sheetBox.width - 390)).toBeLessThanOrEqual(2);
  expect(sheetBox.y + sheetBox.height).toBeLessThanOrEqual(845);

  const rows = sheet.getByRole("link");
  await expect(rows).toHaveCount(2);
  await expect(rows.first()).toContainText("Root");
  await expect(rows.nth(1)).toContainText("Fork");
  await expect(rows.nth(1)).toContainText("This thread");
  for (const row of await rows.all()) {
    await expectWithinBox(row, sheetBox);
  }
  await noPageHorizontalOverflow(page);

  await sheet.getByRole("button", { name: "Close" }).click();
  await expect(sheet).toBeHidden();
});
