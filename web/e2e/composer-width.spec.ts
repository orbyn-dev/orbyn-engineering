import { expect, test, type Page } from "@playwright/test";
// @ts-expect-error plain module shared with the preview renderer
import { FRAMES } from "../tools/pr-preview/catalog.mjs";

type Layout = "console" | "ledger" | "reading";
type Width = "comfortable" | "wide" | "full";

async function openThread(page: Page, layout: Layout, chatWidth: Width) {
  await page.setViewportSize({ width: 2000, height: 1293 });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.addInitScript(({ layout, chatWidth }) => {
    if (sessionStorage.getItem("composer-width-seeded")) return;
    localStorage.setItem("orbyn.prefs.v1", JSON.stringify({
      workspaceLayout: layout, chatWidth, panelOpen: true, panelAnimationMs: 0,
      layouts: { "t-done": { panelTab: "diff", panelTabOrder: ["diff", "browser", "activity", "side"], panelTabsClosed: [], terminalOpen: false, panelMaximized: false, panelWidth: 380, sideChat: null } },
    }));
    sessionStorage.setItem("composer-width-seeded", "1");
  }, { layout, chatWidth });
  await page.goto("/__mock/scenario/default?to=/%23/threads/t-done");
  await expect(page.locator(".transcript-inner")).toBeVisible();
  await expect(page.getByRole("tab", { name: "Changes", exact: true })).toHaveAttribute("aria-selected", "true");
  await expect(page.locator("html")).toHaveAttribute("data-workspace", layout);
  await expect(page.locator(".thread-main")).toHaveAttribute("data-chat-width", chatWidth);
  const handle = page.getByRole("separator", { name: "Resize panel" });
  if (layout === "reading") {
    await expect(handle).toBeHidden();
    await expect(page.locator(".context")).toHaveCSS("position", "absolute");
  } else await expect(handle).toBeVisible();
}

/** The text and composer share the available column. Details lives in Activity, so no layout reserves a rail. */
async function expectColumn(page: Page) {
  const result = await page.evaluate(() => {
    const main = document.querySelector<HTMLElement>(".thread-main")!;
    const transcript = document.querySelector<HTMLElement>(".transcript-inner")!;
    const composer = document.querySelector<HTMLElement>(".composer-box")!;
    const rail = document.querySelector<HTMLElement>(".thread-main > .details");
    const mainBox = main.getBoundingClientRect();
    const t = transcript.getBoundingClientRect();
    const ts = getComputedStyle(transcript);
    const c = composer.getBoundingClientRect();
    const inset = Math.max(16, Math.min(36, mainBox.width * 0.04));
    const left = mainBox.left + inset;
    const right = mainBox.right - inset;
    const available = right - left;
    const maxWidth = document.documentElement.dataset.workspace === "reading" ? 760
      : main.dataset.chatWidth === "full" ? available : main.dataset.chatWidth === "wide" ? 1040 : 800;
    const width = Math.min(available, maxWidth);
    const expectedLeft = left + (available - width) / 2;
    return {
      railVisible: !!rail && getComputedStyle(rail).display !== "none",
      left: c.left, right: c.right, width: c.width,
      transcriptLeft: t.left + parseFloat(ts.paddingLeft),
      transcriptRight: t.right - parseFloat(ts.paddingRight),
      expectedLeft, expectedRight: expectedLeft + width, expectedWidth: width,
    };
  });
  expect(result.railVisible).toBe(false);
  expect(result.left).toBeCloseTo(result.expectedLeft, 0);
  expect(result.right).toBeCloseTo(result.expectedRight, 0);
  expect(result.width).toBeCloseTo(result.expectedWidth, 0);
  expect(result.transcriptLeft).toBeCloseTo(result.expectedLeft, 0);
  expect(result.transcriptRight).toBeCloseTo(result.expectedRight, 0);
}

async function dragToWidth(page: Page, target: number) {
  const handle = page.getByRole("separator", { name: "Resize panel" });
  const pane = page.locator(".context");
  const handleBox = await handle.boundingBox();
  const paneBox = await pane.boundingBox();
  expect(handleBox).not.toBeNull();
  expect(paneBox).not.toBeNull();
  const y = handleBox!.y + 120;
  await page.mouse.move(handleBox!.x + handleBox!.width / 2, y);
  await page.mouse.down();
  await page.mouse.move(paneBox!.x + paneBox!.width - target, y, { steps: 8 });
  await expectColumn(page);
  await page.mouse.up();
  await expectColumn(page);
  await expect.poll(async () => Math.round((await pane.boundingBox())!.width)).toBe(target);
}

for (const width of ["wide", "full"] as const) {
  test(`Ledger ${width} keeps its column while resizing`, async ({ page }) => {
    await openThread(page, "ledger", width);
    await expectColumn(page);
    await dragToWidth(page, 720);
    await page.getByRole("tab", { name: "Changes", exact: true }).click();
    await expectColumn(page);
    await page.reload();
    await expect.poll(async () => Math.round((await page.locator(".context").boundingBox())!.width)).toBe(720);
    await expectColumn(page);
    await dragToWidth(page, 320);
    await page.reload();
    await expect.poll(async () => Math.round((await page.locator(".context").boundingBox())!.width)).toBe(320);
    await expectColumn(page);
    await page.getByRole("button", { name: "Hide sidebar" }).click();
    await expectColumn(page);
    await page.getByRole("button", { name: "Show sidebar" }).click();
    await expectColumn(page);
  });
}

for (const layout of ["console", "ledger", "reading"] as const) {
  test(`${layout} comfortable width uses its available column`, async ({ page }) => {
    await openThread(page, layout, "comfortable");
    await expectColumn(page);
  });
}

test("the full-width chat preview uses the default workspace without a details rail", async ({ page }) => {
  const frame = FRAMES["shell-ledger"] as {
    route: string;
    steps: ({ do: "click"; role: "link" | "radio"; name: string; exact?: boolean; prefix?: boolean } | { do: "press"; key: string })[];
  };
  await page.setViewportSize({ width: 1400, height: 760 });
  await page.goto(`/__mock/scenario/default?to=${encodeURIComponent(`/${frame.route}`)}`);
  for (const step of frame.steps) {
    if (step.do === "press") await page.keyboard.press(step.key);
    else await page.getByRole(step.role, { name: step.prefix ? new RegExp(`^${step.name}`) : step.name, exact: step.exact }).first().click();
  }
  await expect(page.getByRole("region", { name: "Settings" })).toHaveCount(0);
  await expect(page.locator("html")).toHaveAttribute("data-workspace", "console");
  await expect(page.locator(".thread-main")).toHaveAttribute("data-chat-width", "full");
  await expect(page.locator(".thread-main > .details")).toHaveCount(0);
  await expect(page.locator(".context")).toHaveCount(0);
  await expectColumn(page);
});

for (const width of [390, 1440]) {
  test(`previous prompts replace one selection without sending at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 850 });
    await page.goto("/__mock/scenario/default?to=/%23/threads/t-done");
    const box = page.locator(".composer-box textarea").first();
    const draft = "Also check dark mode.";
    const sends: string[] = [];
    page.on("request", (req) => {
      if (req.method() === "POST" && /\/(runs|queue|steer)$/.test(req.url())) sends.push(req.url());
    });
    if (width === 390) await box.fill(draft);
    else await box.pressSequentially(draft);
    await box.evaluate((el: HTMLTextAreaElement) => el.setSelectionRange(5, 10, "backward"));
    const input = page.getByRole("combobox", { name: "Search this chat" });
    const open = async () => {
      await page.getByRole("button", { name: "Composer actions" }).first().click();
      await page.getByRole("menuitem", { name: "Search previous prompts" }).click();
      await expect(input).toBeFocused();
    };
    await open();
    await input.fill("nothing-matches-this-query");
    await expect(page.getByText("No matching prompts")).toBeVisible();
    await expect(page.getByRole("button", { name: "Insert", exact: true })).toBeDisabled();
    await input.press("Escape");
    await expect(box).toBeFocused();
    await expect(box).toHaveValue(draft);
    expect(await box.evaluate((el: HTMLTextAreaElement) => [el.selectionStart, el.selectionEnd, el.selectionDirection])).toEqual([5, 10, "backward"]);
    await open();
    await input.fill("RECONNECT");
    await input.dispatchEvent("keydown", { key: "Enter", isComposing: true });
    await expect(input).toBeFocused();
    const option = page.getByRole("option", { selected: true });
    const text = await option.innerText();
    if (width === 390) {
      await option.click();
      await page.getByRole("button", { name: "Insert", exact: true }).click();
    } else {
      await input.press("ArrowDown");
      await input.press("ArrowUp");
      await input.press("Enter");
    }
    await expect(box).toBeFocused();
    await expect(box).toHaveValue("Also " + text + " dark mode.");
    expect(await box.evaluate((el: HTMLTextAreaElement) => el.selectionStart)).toBe(5 + text.length);
    await box.press("ControlOrMeta+z");
    await expect(box).toHaveValue(draft);
    await box.press("ControlOrMeta+Shift+z");
    await expect(box).toHaveValue("Also " + text + " dark mode.");
    await box.press("ControlOrMeta+z");
    await expect(box).toHaveValue(draft);
    expect(sends).toEqual([]);
  });
}

test("previous prompts without native insertion support leave later edits alone", async ({ page }) => {
  await page.goto("/__mock/scenario/default?to=/%23/threads/t-done");
  const box = page.locator(".composer-box textarea").first();
  await box.fill("Keep this.");
  await box.evaluate((el: HTMLTextAreaElement) => {
    el.setSelectionRange(5, 9, "backward");
    Object.defineProperty(document, "execCommand", { configurable: true, value: undefined });
  });
  await page.getByRole("button", { name: "Composer actions" }).first().click();
  await page.getByRole("menuitem", { name: "Search previous prompts" }).click();
  const text = await page.getByRole("option", { selected: true }).innerText();
  await page.getByRole("combobox", { name: "Search this chat" }).press("Enter");
  const result = "Keep " + text + ".";
  await expect(box).toHaveValue(result);
  await box.press("ControlOrMeta+z");
  await expect(box).toHaveValue("Keep this.");
  expect(await box.evaluate((el: HTMLTextAreaElement) => el.selectionDirection)).toBe("backward");
  await box.press("ControlOrMeta+Shift+z");
  await expect(box).toHaveValue(result);
  expect(await box.evaluate((el: HTMLTextAreaElement) => el.selectionStart)).toBe(result.length - 1);
  await box.press("!");
  await expect(box).toHaveValue("Keep " + text + "!.");
  expect(await box.evaluate((el) => el.dispatchEvent(new KeyboardEvent("keydown", {
    key: "z", ctrlKey: true, cancelable: true, bubbles: true,
  })))).toBe(true);
});

test("Back dismisses prompt history without inserting into either chat", async ({ page }) => {
  await page.goto("/__mock/scenario/default?to=/%23/threads/t-empty");
  const box = page.locator(".composer-box textarea:visible").first();
  await box.fill("Original chat");
  await page.goto("/#/threads/t-done");
  await expect(box).toHaveValue("");
  await box.fill("Keep my draft");
  await page.getByRole("button", { name: "Composer actions" }).first().click();
  await page.getByRole("menuitem", { name: "Search previous prompts" }).click();
  const input = page.getByRole("combobox", { name: "Search this chat" });
  await expect(input).toBeFocused();
  await page.goBack();
  await expect(input).toHaveCount(0);
  await expect(box).toHaveValue("Original chat");
  await page.goForward();
  await expect(box).toHaveValue("Keep my draft");
  await expect(input).toHaveCount(0);
});

test("a call leaves room for approvals and a scrollable draft", async ({ page }) => {
  await page.setViewportSize({ width: 320, height: 568 });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.goto("/__mock/scenario/default?to=/%23/threads/t-approval");
  const draft = "Keep this draft.\n".repeat(12);
  const input = page.locator(".composer-box textarea:visible");
  const approval = page.locator("article.approval[data-pending]:visible").first();
  await expect(approval).toBeVisible();
  await input.fill(draft);
  // Drive the mock UI without starting audio capture.
  await page.evaluate(async () => {
    const path = "/src/features/voice/state/liveVoiceCallStore.ts";
    const { useLiveVoiceCallStore } = await import(path);
    useLiveVoiceCallStore.setState({
      active: true, status: "speaking", threadId: "t-approval", startedAt: Date.now(),
      provider: "local_hybrid", userCaption: "Check the latest change.",
      assistantCaption: "The review is ready. ".repeat(9),
    });
  });
  const controls = page.locator(".lvo-controls button");
  await expect(controls).toHaveCount(4);
  await expect(page.locator(".transcript")).toBeVisible();
  await expect(page.getByTestId("live-call-assistant-caption")).toBeInViewport({ ratio: 1 });
  for (const button of await controls.all()) await expect(button).toBeInViewport({ ratio: 1 });
  await expect(page.locator(".composer-box")).toBeInViewport({ ratio: 1 });
  expect(await input.evaluate(el => el.scrollHeight > el.clientHeight)).toBe(true);
  const allow = approval.getByRole("button", { name: "Allow", exact: true });
  await expect(allow).toBeInViewport({ ratio: 1 });
  await allow.click({ trial: true });
  await expect(input).toHaveValue(draft);
});
