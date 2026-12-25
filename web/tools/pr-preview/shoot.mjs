// DEVELOPMENT ONLY. Draws screens of the dev-only mock app with Playwright: one dev server on a free port (`vite`, which serves
// web/mock), one browser, each frame in each theme at 1400x760. Nothing here reaches a real service, an account or the network.
import { spawn } from "node:child_process";
import { createServer } from "node:net";
import { mkdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { Buffer } from "node:buffer";
import { URL } from "node:url";
import { createRequire } from "node:module";

export const THEMES = ["light", "dark", "dim"];
const VIEWPORT = { width: 1400, height: 760 };
/** No single screen may hold the run: a shot that takes longer than this is given up on and reported. */
const SHOT_MS = 60_000;
const within = (work, ms, what) => {
  let timer;
  return Promise.race([
    work,
    new Promise((_, reject) => {
      timer = setTimeout(() => reject(new Error(`${what} took longer than ${ms / 1000} s`)), ms);
    }),
  ]).finally(() => globalThis.clearTimeout(timer));
};

const freePort = () =>
  new Promise((resolve, reject) => {
    const probe = createServer();
    probe.on("error", reject);
    probe.listen(0, "127.0.0.1", () => {
      const { port } = /** @type {import("node:net").AddressInfo} */ (probe.address());
      probe.close(() => resolve(port));
    });
  });

/** Starts `vite` (the mock API is part of its dev server) and waits until it answers. Returns the origin and a stop function. */
export async function startMockApp(web) {
  const port = await freePort();
  const child = spawn(process.execPath, [join(web, "node_modules/vite/bin/vite.js"), "--port", String(port), "--strictPort", "--bypass-lock", "--host", "127.0.0.1"], {
    cwd: web,
    stdio: ["ignore", "pipe", "pipe"],
    env: { ...process.env, ORBYN_API: "" },
  });
  let log = "";
  child.stdout.on("data", (chunk) => (log += chunk));
  child.stderr.on("data", (chunk) => (log += chunk));
  const origin = `http://127.0.0.1:${port}`;
  const stop = () => child.kill("SIGTERM");
  for (let attempt = 0; attempt < 120; attempt += 1) {
    if (child.exitCode !== null) throw new Error(`the dev server exited: ${log.slice(-400)}`);
    try {
      if ((await fetch(`${origin}/api/info`)).status < 500) return { origin, stop };
    } catch {
      /* not up yet */
    }
    await new Promise((resolve) => setTimeout(resolve, 500));
  }
  stop();
  throw new Error(`the dev server did not start: ${log.slice(-400)}`);
}

const escape = (text) => text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
const nameOf = (step) => (step.exact ? new RegExp(`^${escape(step.name)}$`) : step.prefix ? new RegExp(`^${escape(step.name)}`) : step.name);

async function route(page, spec) {
  // replies: one JSON body per request in order (the last repeats), for polling/log-tail fixtures.
  let replyIndex = 0;
  await page.route(spec.route, async (request) => {
    if (spec.threadMarks) {
      const response = await request.fetch();
      const data = await response.json();
      const { id, ...marks } = spec.threadMarks;
      const mark = (thread) => thread.id === id ? { ...thread, lifecycle: { ...thread.lifecycle, ...marks } } : thread;
      return request.fulfill({ response, json: Array.isArray(data) ? data.map(mark) : mark(data) });
    }
    if (spec.events) {
      const last = Number(request.request().headers()["last-event-id"] ?? 0);
      const body = spec.events.filter((row) => row.seq > last).map((row) => `id: ${row.seq}\ndata: ${JSON.stringify(row)}\n\n`).join("");
      return request.fulfill({ contentType: "text/event-stream", body });
    }
    if (spec.replies) {
      const reply = spec.replies[Math.min(replyIndex, spec.replies.length - 1)];
      replyIndex += 1;
      return request.fulfill({ json: reply });
    }
    // A JSON body may carry an error status (e.g. an upload failure fixture), so both can be given together.
    if (spec.json !== undefined) return request.fulfill({ json: spec.json, ...(spec.status ? { status: spec.status } : {}) });
    if (spec.delay) await new Promise((resolve) => setTimeout(resolve, spec.delay));
    if (spec.status) return request.fulfill({ status: spec.status, contentType: "application/json", body: JSON.stringify({ code: spec.code ?? "bad_gateway", message: "The forge did not answer." }) });
    return request.continue();
  });
}

const locatorFor = (page, step) =>
  step.selector
    ? page.locator(step.selector, step.text ? { hasText: step.text } : {}).first()
    : page.getByRole(step.role, { name: nameOf(step), exact: step.exact }).first();

/** A file held over a row, or dropped on it, with a real DataTransfer so the page sees a file drag. */
async function fileDrag(page, step, drop) {
  await page.locator(step.selector, step.text ? { hasText: step.text } : {}).first().evaluate(
    (element, { name, mime, content, drop }) => {
      const dataTransfer = new globalThis.DataTransfer();
      dataTransfer.items.add(new globalThis.File([content], name, { type: mime }));
      const rect = element.getBoundingClientRect();
      const clientX = rect.left + Math.min(80, rect.width / 2);
      const clientY = rect.top + rect.height / 2;
      const fire = (type) =>
        element.dispatchEvent(new globalThis.DragEvent(type, { bubbles: true, cancelable: true, dataTransfer, clientX, clientY }));
      fire("dragenter");
      fire("dragover");
      if (drop) fire("drop");
    },
    { name: step.name, mime: step.mime ?? "application/octet-stream", content: step.content ?? "", drop },
  );
  await page.waitForTimeout(drop ? 600 : 300);
}

async function run(page, step) {
  switch (step.do) {
    case "click":
      if (!step.within && step.selector) {
        await page.locator(step.selector, step.text ? { hasText: step.text } : {}).first().click();
      } else {
        await (step.within ? page.getByRole("region", { name: step.within }) : page).getByRole(step.role, { name: nameOf(step), exact: step.exact }).first().click();
      }
      await page.waitForTimeout(400);
      return;
    case "hover":
      // Where the pointer rests, for a state that shows only under it: a role and name, or a CSS selector with the text it holds.
      await (step.selector ? page.locator(step.selector, step.text ? { hasText: step.text } : {}) : page.getByRole(step.role, { name: nameOf(step), exact: step.exact })).first().hover();
      await page.waitForTimeout(700);
      return;
    case "focus":
      // Focus (not hover) opens a focus-only detail, and the state survives scrolling the panel.
      await (step.selector ? page.locator(step.selector, step.text ? { hasText: step.text } : {}) : page.getByRole(step.role, { name: nameOf(step), exact: step.exact })).first().focus();
      await page.waitForTimeout(500);
      return;
    case "select":
      await page.getByRole("combobox", { name: step.label, exact: true }).selectOption(step.value);
      return;
    case "fill":
      await page.getByLabel(step.label, { exact: step.exact }).fill(step.value);
      return;
    case "press":
      await page.keyboard.press(step.key);
      await page.waitForTimeout(300);
      return;
    case "wait":
      await page.waitForTimeout(step.ms);
      return;
    case "scroll": {
      await page.locator(step.selector).first().evaluate((node, top) => { node.scrollTop = top; }, step.top ?? 0);
      await page.waitForTimeout(500);
      return;
    }
    case "route":
      await route(page, step);
      return;
    case "moveFocus":
      await locatorFor(page, step).press(step.key);
      await page.locator(`${step.target}:focus-visible`).waitFor({ state: "visible" });
      return;
    case "readHistory":
      await page.locator(".transcript").evaluate((log) => { log.scrollTop = 0; });
      await page.getByRole("button", { name: "Jump to latest" }).waitFor({ state: "visible" });
      return;
    case "resizePanel": {
      if (![320, 380, 440, 520, 720, 900].includes(step.width)) throw new Error("Unsupported panel width");
      const panel = page.getByRole("complementary", { name: "Thread context" });
      const handle = panel.getByRole("separator", { name: "Resize panel" });
      await handle.waitFor({ state: "visible" });
      const edge = await handle.boundingBox();
      const bounds = await panel.boundingBox();
      if (!edge || !bounds) throw new Error("Panel resize handle is unavailable");
      const y = edge.y + edge.height / 2;
      await page.mouse.move(edge.x + edge.width / 2, y);
      await page.mouse.down();
      try {
        await page.mouse.move(bounds.x + bounds.width - step.width, y, { steps: 4 });
      } finally {
        await page.mouse.up();
      }
      await page.waitForFunction(
        (width) => Math.round(document.querySelector('aside[aria-label="Thread context"]')?.getBoundingClientRect().width ?? 0) === width,
        step.width,
      );
      return;
    }
    case "offline":
      await page.context().setOffline(true);
      await page.waitForTimeout(300);
      return;
    case "contextmenu":
      await locatorFor(page, step).click({ button: "right" });
      await page.waitForTimeout(400);
      return;
    case "file": {
      // A private draft must name the mock service that opened this editor, including its assigned port.
      const content = step.sessionDraft
        ? JSON.stringify({ ...step.sessionDraft, origin: new URL(page.url()).origin })
        : step.content ?? "";
      // base64 lets a frame attach real image bytes; padTo makes its reported size match the design value.
      const raw = step.base64 ? Buffer.from(step.base64, "base64") : Buffer.from(content);
      const buffer = step.padTo && raw.length < step.padTo ? Buffer.concat([raw, Buffer.alloc(step.padTo - raw.length)]) : raw;
      await page
        .locator(step.selector ?? 'input[data-transcript-file]')
        .first()
        .setInputFiles({ name: step.name, mimeType: step.mime ?? "application/json", buffer });
      await page.waitForTimeout(600);
      return;
    }
    case "drag":
      await fileDrag(page, step, false);
      return;
    case "drop":
      await fileDrag(page, step, true);
      return;
    default:
      throw new Error(`unknown step ${step.do}`);
  }
}

/** One frame in one theme: a fresh page, the frame's network set-up, its route, its steps, a screenshot. */
async function draw({ browser, app, id, frame, theme, out }) {
  const context = await browser.newContext({ viewport: { ...VIEWPORT, width: frame.width ?? VIEWPORT.width }, reducedMotion: "reduce" });
  try {
    const page = await context.newPage();
    page.setDefaultTimeout(15_000);
    const prefs = { welcomeDone: true, foldersNotice: false, theme: theme === "light" ? "light" : "dark", darkPreset: theme === "dim" ? "dim" : null };
    if (frame.sidebarWidth !== undefined) prefs.sidebarWidth = frame.sidebarWidth;
    await page.addInitScript((value) => {
      try {
        if (!sessionStorage.getItem("__seeded")) {
          localStorage.setItem("orbyn.prefs.v1", JSON.stringify(value));
          sessionStorage.setItem("__seeded", "1");
        }
      } catch {
        /* a window with no storage still draws */
      }
    }, prefs);
    for (const spec of frame.pre ?? []) await route(page, spec);
    const to = encodeURIComponent(`/${frame.route}`).replace("%2F", "/");
    await page.goto(`${app.origin}/__mock/scenario/${frame.scenario ?? "default"}?to=${to}`);
    await page.waitForSelector(".sidebar, .main", { timeout: 20000 }).catch(() => {});
    await page.waitForTimeout(frame.wait ?? 1500);
    await page.evaluate(() => document.querySelectorAll(".folders-notice, .toast").forEach((node) => node.remove()));
    for (const step of frame.steps ?? []) await run(page, step);
    await page.waitForTimeout(500);
    const file = join(out, `${id}-${theme}.png`);
    mkdirSync(dirname(file), { recursive: true });
    await page.screenshot({ path: file });
    return file;
  } finally {
    await Promise.race([context.close(), new Promise((resolve) => setTimeout(resolve, 10_000))]);
  }
}

/**
 * @param {object} p
 * @param {string} p.web the web folder
 * @param {string[]} p.ids frames to draw
 * @param {Record<string, any>} p.catalog
 * @param {string} p.out folder for `<id>-<theme>.png`
 * @param {(line: string) => void} [p.log]
 * @returns {Promise<{ files: Record<string, Record<string, string>>, failed: string[] }>}
 */
export async function shoot({ web, ids, catalog, out, log = () => {} }) {
  const require = createRequire(join(web, "package.json"));
  const { chromium } = require("playwright-core");
  mkdirSync(out, { recursive: true });
  const app = await startMockApp(web);
  const browser = await chromium.launch();
  const files = {};
  const failed = [];
  try {
    for (const id of ids) {
      for (const theme of THEMES) {
        try {
          (files[id] ??= {})[theme] = await within(draw({ browser, app, id, frame: catalog[id], theme, out }), SHOT_MS, `${id} (${theme})`);
        } catch (error) {
          log(`${id} (${theme}): ${String(error).split("\n")[0]}`);
        }
      }
      if (!files[id] || Object.keys(files[id]).length === 0) failed.push(id);
    }
  } finally {
    // A browser that will not close must not hold the run: it is given a few seconds and then left to the end of the process.
    await Promise.race([browser.close().catch(() => {}), new Promise((resolve) => setTimeout(resolve, 10_000))]);
    app.stop();
  }
  return { files, failed };
}
