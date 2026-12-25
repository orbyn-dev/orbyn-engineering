import { chromium, expect, test, type Page } from "@playwright/test";
import { mkdirSync, realpathSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { FAKE_ENGINE, startService, type Service } from "../e2e/real/service";
import { browserTreeMemory, clearResources, daemonRssMb, journey, quietFrames, readResources, round, stats, twoFrames, type Journey, type Stats } from "./harness";
import { INBOX_LEAD_TITLE, seedReadingPosition, INBOX_PLAN_MARKER, installInboxInterruption, measureInboxChatWarm, seedWorkerInboxThread, verifyInboxChatRoundTrip, verifyInboxThreadSwitch, type InboxThreadSeed } from "./inboxFixture";

/**
 * Kernel pilot release UI performance matrix (maintainer harness; one candidate per run).
 *
 * Run from web/: `PERF_MODE=legacy|registered|default ORBYN_BIN=/path/to/release/orbynd \
 *   npx playwright test --config=perf/playwright.config.ts`
 *
 * Modes: `legacy` forces ORBYN_KERNEL_READS=legacy; `registered` forces the two exact keys; `default`
 * leaves the selector unset (the compiled default). The service is a release `orbynd` serving the
 * production web build; fixtures come from the protocol double (`scenes: true`).
 *
 * Labels: `cold` startup is a fresh Chromium against a warm daemon (web cold load); daemon/app cold
 * start is measured separately. `chat-list` is the home/sidebar Inbox; the Crew Inbox (`#/crew/inbox`)
 * is measured with both a live low-disk row and a real worker-capable `task_needs_person` row tied to
 * a 2-turn Codex lead thread (`ORBYN_CLAUDE_BIN=orbyn-fake-engine`), exercising full Crew Inbox <-> chat
 * state preservation, request deduplication, and warm round-trip timing. Journey timings are page-side
 * pointerdown -> sentinel on rAF (Node wall time secondary). Memory probes are Linux `/proc` (daemon
 * RSS; headless-shell tree RSS/PSS).
 */
const MODES = ["legacy", "registered", "default"] as const;
type Mode = (typeof MODES)[number];
const MODE = (process.env.PERF_MODE ?? "default") as Mode;
if (!MODES.includes(MODE)) throw new Error(`PERF_MODE must be one of ${MODES.join(", ")}, got ${MODE}`);
const selectionEnv: Record<string, string> = MODE === "legacy" ? { ORBYN_KERNEL_READS: "legacy" } : MODE === "registered" ? { ORBYN_KERNEL_READS: "crew.briefing.read.v1,thread.plan.read.v1" } : {};
const OUT = process.env.PERF_OUT ?? `perf-kernel-${MODE}.json`;
const COLD = Number(process.env.PERF_COLD ?? 30);
// Optional because every sample launches a new browser. The daemon and the seeded thread stay warm.
const INBOX_COLD = Number(process.env.PERF_INBOX_COLD ?? 0);
const WARM = Number(process.env.PERF_WARM ?? 100);
const ACT = Number(process.env.PERF_ACT ?? 100);
const LONG_TURNS = Number(process.env.PERF_TURNS ?? 100);
const LONG_OPENS = Number(process.env.PERF_LONG_OPENS ?? 20);
const PLAN_STEPS = 3;

let service: Service;
let token = "";
let projectId = "";
let engine = "";
let threadA = "";
let threadB = "";
let threadLong = "";
let inboxThreadSeed: InboxThreadSeed;
const originalTmpdir = process.env.TMPDIR;
const pageErrors: string[] = [];
const report: Record<string, unknown> = { mode: MODE, selection_env: selectionEnv, counts: { cold: COLD, warm: WARM, activity: ACT, long_turns: LONG_TURNS, long_opens: LONG_OPENS } };

/** Person-aware API for a release daemon started with the desktop shell's parent-stdin person key. */
async function api<T>(method: string, path: string, body?: unknown): Promise<T> {
  const response = await fetch(`${service.url}${path}`, {
    method,
    headers: { Authorization: `Bearer ${token}`, ...(service.personKey ? { "x-orbyn-person": service.personKey } : {}), ...(body === undefined ? {} : { "Content-Type": "application/json" }) },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  if (!response.ok) throw new Error(`${method} ${path}: ${response.status} ${await response.text()}`);
  const text = await response.text();
  return (text ? JSON.parse(text) : undefined) as T;
}

async function settled(threadId: string) {
  for (let attempt = 0; attempt < 200; attempt++) {
    const thread = await api<{ active_run: unknown }>("GET", `/api/threads/${threadId}`);
    if (thread.active_run === null) return;
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
  throw new Error(`thread ${threadId} did not settle`);
}

async function fresh() {
  const browser = await chromium.launch({ args: ["--in-process-gpu"] });
  const context = await browser.newContext({ viewport: { width: 1400, height: 900 } });
  const page = await context.newPage();
  page.on("pageerror", (error) => pageErrors.push(error.message));
  const cdp = await context.newCDPSession(page);
  await cdp.send("Performance.enable");
  const heap = async () => {
    await cdp.send("HeapProfiler.collectGarbage");
    const { metrics } = await cdp.send("Performance.getMetrics");
    const metric = (name: string) => metrics.find((m: { name: string }) => m.name === name)?.value ?? 0;
    return { heap_used_mb: round((await metric("JSHeapUsedSize")) / 2 ** 20), dom_nodes: await metric("Nodes") };
  };
  return { browser, context, page, heap };
}

async function firstUsable(page: Page) {
  await page.waitForFunction(() => (window as unknown as { __perf?: { firstUsable: number } }).__perf?.firstUsable !== undefined && (window as unknown as { __perf: { firstUsable: number } }).__perf.firstUsable > 0, null, { timeout: 30_000 });
  return page.evaluate(() => (window as unknown as { __perf: { lcp: number; cls: number; firstUsable: number } }).__perf);
}

const INIT = `(() => {
  const w = window; w.__perf = { lcp: 0, cls: 0, firstUsable: 0 };
  new PerformanceObserver((l) => { for (const e of l.getEntries()) w.__perf.lcp = e.startTime; }).observe({ type: "largest-contentful-paint", buffered: true });
  new PerformanceObserver((l) => { for (const e of l.getEntries()) if (!e.hadRecentInput) w.__perf.cls += e.value; }).observe({ type: "layout-shift", buffered: true });
  const check = () => { if (!w.__perf.firstUsable && document.querySelector(".sidebar-nav") && document.querySelector("main, [role=main]")) { requestAnimationFrame(() => { w.__perf.firstUsable = performance.now(); }); } };
  new MutationObserver(check).observe(document, { subtree: true, childList: true });
})();`;

async function freshWithInit() {
  const browser = await chromium.launch({ args: ["--in-process-gpu"] });
  const context = await browser.newContext({ viewport: { width: 1400, height: 900 } });
  await context.addInitScript(INIT);
  const page = await context.newPage();
  page.on("pageerror", (error) => pageErrors.push(error.message));
  const cdp = await context.newCDPSession(page);
  await cdp.send("Performance.enable");
  const heap = async () => {
    await cdp.send("HeapProfiler.collectGarbage");
    const { metrics } = await cdp.send("Performance.getMetrics");
    const metric = (name: string) => metrics.find((m: { name: string }) => m.name === name)?.value ?? 0;
    return { heap_used_mb: round((await metric("JSHeapUsedSize")) / 2 ** 20), dom_nodes: await metric("Nodes") };
  };
  return { browser, context, page, heap };
}

async function makeThread(title: string, turns: number): Promise<string> {
  const thread = await api<{ id: string }>("POST", "/api/threads", { project_id: projectId, engine, model: null, title, worktree: null, skill_profile: null });
  for (let n = 0; n < turns; n++) {
    await api("POST", `/api/threads/${thread.id}/runs`, { prompt: `[scene:chunk] turn ${n}` });
    await settled(thread.id);
  }
  // The inspector returns at most 500 rows. Reused scene ids silently overwrite earlier turns.
  const items = await api<unknown[]>("GET", `/api/threads/${thread.id}/items`);
  expect(items, "distinct inspector items after seeding").toHaveLength(Math.min(turns * 50, 500));
  return thread.id;
}

async function attachPlan(threadId: string, marker?: string) {
  await api("POST", `/api/threads/${threadId}/session-plan`, {
    expected_revision: 0,
    plan: { id: "", title: "Kernel hardening plan", markdown: "Measure, verify, reconcile.", constraints: "", steps: Array.from({ length: PLAN_STEPS }, (_, index) => ({ id: `s${index + 1}`, title: index === 0 && marker ? marker : `Step ${index + 1}`, completed: false })) },
  });
}

async function seedBriefing() {
  const decision = await api<{ id: string }>("POST", `/api/crew/projects/${projectId}/decisions`, {
    domain: "architecture", title: "Kernel pilot uses a compiled read registry",
    ruleSummary: "Pilot reads stay behind the compiled Kernel with a legacy rollback", choiceKind: "architecture", rationale: "Kernel pilot hardening fixture",
  });
  await api("POST", `/api/crew/projects/${projectId}/decisions/${decision.id}/evidence`, { checkId: "kernel-perf-check", checkKind: "project_test", testedRevision: "perf-fixture", configDigest: "sha256:fixture", result: "fail" });
  const briefing = await api<{ decisionsNeedingAttention: unknown[] }>("GET", `/api/crew/projects/${projectId}/briefing`);
  return { decision_id: decision.id, contradicted: briefing.decisionsNeedingAttention.length > 0 };
}

async function seedCrewInbox() {
  // A 500 GB floor is above the fixture volume’s available space, so the trusted project raises a live low-disk
  // Needs-you row alongside the worker-backed task_needs_person row.
  await api("PUT", "/api/preferences", { values: { crew_min_free_gb: 500 } });
  let items: { kind: string; thread_id?: string | null; name?: string }[] = [];
  for (let attempt = 0; attempt < 50; attempt++) {
    const list = await api<{ items: { kind: string; thread_id?: string | null; name?: string }[] }>("GET", "/api/crew/needs-you");
    items = list.items;
    if (items.some((item) => item.kind === "could_not_start")) break;
    await api("GET", "/api/crew/needs-you");
  }
  return { count: items.length, kinds: [...new Set(items.map((item) => item.kind))], thread_rows: items.filter((item) => item.thread_id).length };
}

async function openThread(page: Page, id: string, title: string, checkMarker = true): Promise<Journey> {
  const row = page.locator(`li[data-thread-item="${id}"]`).getByText(title, { exact: true }).first();
  return journey(page, () => row.click({ timeout: 15_000 }), { selectors: [".transcript"], anyText: checkMarker ? ["Reply 24"] : undefined, urlIncludes: id }, 60_000);
}

async function backHome(page: Page): Promise<Journey> {
  return journey(page, () => page.goBack().then(() => undefined), { selectors: [".home-stack"], pointer: false }, 30_000);
}

const mean = (journeys: Journey[], key: "page_ms" | "wall_ms"): Stats => stats(journeys.map((j) => j[key]));
const raw = (journeys: Journey[]) => ({ page_ms: journeys.map((j) => j.page_ms), wall_ms: journeys.map((j) => j.wall_ms) });

test.beforeAll(async () => {
  test.setTimeout(3_600_000);
  // Worker confinement resolves paths without symlinks (e.g. macOS /var -> /private/var).
  process.env.TMPDIR = realpathSync(tmpdir());
  service = await startService({ scenes: true, builtUi: true, parentStdin: true, env: { ...selectionEnv, ORBYN_CLAUDE_BIN: FAKE_ENGINE } });
  for (const name of ["claude", "codex"]) mkdirSync(join(service.dataDir, "..", name), { recursive: true });
  token = new URL(service.page).searchParams.get("token") ?? "";
  if (!token || !service.personKey) throw new Error("release service did not expose a token/person key");
  const workspace = await api<{ library?: { snapshot?: boolean } }>("GET", "/api/workspace");
  if (workspace.library?.snapshot) await api("POST", "/api/workspace/setup", {});
  const project = await api<{ id: string }>("POST", "/api/projects/add", { path: service.repo });
  projectId = project.id;
  await api("POST", `/api/projects/${projectId}/trust`);
  const engines = await api<{ id: string; name: string }[]>("GET", "/api/engines");
  engine = engines.find((e) => /codex/i.test(e.id) || /codex/i.test(e.name))?.id ?? engines[0]!.id;
  report.service = { mode: MODE, selection_env: selectionEnv, platform: process.platform, release_bin: process.env.ORBYN_BIN ?? null, parent_stdin_person_key: true, worker_capable_claude: true, fixture: "protocol-double scenes + worker-capable fake Claude; synthetic trusted project in the temporary directory" };
  const seedStarted = performance.now();
  threadA = await makeThread("Kernel thread A", 2);
  threadB = await makeThread("Kernel thread B", 2);
  await attachPlan(threadA);
  await attachPlan(threadB);
  threadLong = await makeThread("Kernel long thread", LONG_TURNS);
  report.seed = { short_turns: 2, long_turns: LONG_TURNS, items_per_turn: 50, long_items: LONG_TURNS * 50, plan_steps: PLAN_STEPS, seed_ms: Math.round(performance.now() - seedStarted) };
  report.briefing_seed = await seedBriefing();
  // Seed the worker-backed Crew task first (the 500 GB low-disk floor would otherwise refuse it),
  // then raise the floor for the low-disk Needs-you row.
  inboxThreadSeed = await seedWorkerInboxThread(api, makeThread, (id) => attachPlan(id, INBOX_PLAN_MARKER), settled);
  report.crew_inbox_thread_seed = inboxThreadSeed;
  report.crew_inbox_seed = await seedCrewInbox();
  if ((report.crew_inbox_seed as { thread_rows: number }).thread_rows < 1) throw new Error("worker-backed Needs-you thread row missing from GET /api/crew/needs-you");
});

test.afterAll(async () => {
  report.page_errors = pageErrors;
  report.memory_note = "daemon_rss_mb is Linux /proc for the service data dir; browser_tree sums all headless-shell processes on the shared host and may include other runs; browser heap/DOM is this context only";
  report.memory_end = { daemon_rss_mb: daemonRssMb(service.dataDir), browser_tree: browserTreeMemory() };
  writeFileSync(OUT, JSON.stringify(report, null, 2));
  await service.stop();
  if (originalTmpdir === undefined) delete process.env.TMPDIR;
  else process.env.TMPDIR = originalTmpdir;
  expect(pageErrors, "no page errors during the journey matrix").toEqual([]);
});

test("cold browser load (warm daemon), warm reload and idle memory", async () => {
  test.setTimeout(900_000);
  const cold: { first: number; lcp: number; cls: number; heap: number; nodes: number; wall: number }[] = [];
  for (let i = 0; i < COLD; i++) {
    const { browser, page, heap } = await freshWithInit();
    try {
      const wall = performance.now();
      await page.goto(service.page);
      const first = await firstUsable(page);
      const wallMs = Math.round(performance.now() - wall);
      // Let LCP/CLS settle before reading them (the firstUsable moment is before the page is quiet).
      await quietFrames(page, 750);
      await twoFrames(page);
      const settled = await page.evaluate(() => (window as unknown as { __perf: { lcp: number; cls: number } }).__perf);
      const memory = await heap();
      cold.push({ first: Math.round(first.firstUsable), lcp: Math.round(settled.lcp), cls: +settled.cls.toFixed(4), heap: memory.heap_used_mb, nodes: memory.dom_nodes, wall: wallMs });
    } finally {
      await browser.close();
    }
  }
  const { browser, page } = await freshWithInit();
  const warm: { first: number; wall: number }[] = [];
  try {
    await page.goto(service.page);
    await firstUsable(page);
    for (let i = 0; i < WARM; i++) {
      const wall = performance.now();
      await page.reload();
      const perf = await firstUsable(page);
      warm.push({ first: Math.round(perf.firstUsable), wall: Math.round(performance.now() - wall) });
    }
  } finally {
    await browser.close();
  }
  // True idle window: fresh browser, cold load, quiet 3 s, then daemon/browser memory.
  const idleBrowser = await freshWithInit();
  const idle: Record<string, unknown>[] = [];
  try {
    await idleBrowser.page.goto(service.page);
    await firstUsable(idleBrowser.page);
    await quietFrames(idleBrowser.page, 3_000);
    idle.push({ daemon_rss_mb: daemonRssMb(service.dataDir), browser_heap: await idleBrowser.heap(), browser_tree: browserTreeMemory() });
  } finally {
    await idleBrowser.browser.close();
  }
  report.startup = {
    label: "fresh Chromium against a warm release daemon (web cold load); daemon/app cold start and warm daemon start are measured separately",
    cold: { first_usable_ms: stats(cold.map((c) => c.first)), lcp_ms: stats(cold.map((c) => c.lcp)), cls_max: Math.max(...cold.map((c) => c.cls)), heap_used_mb: stats(cold.map((c) => c.heap)), dom_nodes: stats(cold.map((c) => c.nodes)), wall_ms: stats(cold.map((c) => c.wall)), raw: { first_usable_ms: cold.map((c) => c.first), lcp_ms: cold.map((c) => c.lcp), heap_used_mb: cold.map((c) => c.heap), wall_ms: cold.map((c) => c.wall) } },
    warm_reload: { first_usable_ms: stats(warm.map((w) => w.first)), wall_ms: stats(warm.map((w) => w.wall)), raw: { first_usable_ms: warm.map((w) => w.first), wall_ms: warm.map((w) => w.wall) } },
    idle_after_cold: idle[0] ?? {},
  };
});

test("chat list (sidebar Inbox) <-> chat, thread switch and memory checkpoints", async () => {
  test.setTimeout(900_000);
  const { browser, page, heap } = await fresh();
  try {
    await page.goto(service.page);
    await expect(page.locator("li[data-thread-item]").first()).toBeVisible({ timeout: 30_000 });
    const checkpoint = async (label: string) => ({ label, ...(await heap()), daemon_rss_mb: daemonRssMb(service.dataDir), browser_tree: browserTreeMemory() });
    report.memory_checkpoints = [await checkpoint("chat-list-before")];
    for (let i = 0; i < 5; i++) {
      await openThread(page, threadA, "Kernel thread A");
      await backHome(page);
    }
    const toChat: Journey[] = [];
    const toInbox: Journey[] = [];
    for (let i = 0; i < WARM; i++) {
      const a = i % 2 === 0;
      toChat.push(await openThread(page, a ? threadA : threadB, a ? "Kernel thread A" : "Kernel thread B"));
      toInbox.push(await backHome(page));
    }
    (report.memory_checkpoints as unknown[]).push(await checkpoint("chat-list-after"));
    report.chat_list = {
      label: "home/sidebar chat list (the app's Inbox) <-> chat; page_ms is pointerdown -> transcript/Reply 24 visible on rAF, wall_ms is Node side",
      open_chat: { page_ms: mean(toChat, "page_ms"), wall_ms: mean(toChat, "wall_ms"), raw: raw(toChat) },
      back_to_list: { page_ms: mean(toInbox, "page_ms"), wall_ms: mean(toInbox, "wall_ms"), raw: raw(toInbox) },
    };
    await openThread(page, threadA, "Kernel thread A");
    for (let i = 0; i < 5; i++) {
      const other = i % 2 === 0 ? threadB : threadA;
      await openThread(page, other, other === threadA ? "Kernel thread A" : "Kernel thread B");
    }
    const switches: Journey[] = [];
    for (let i = 0; i < WARM; i++) {
      const other = i % 2 === 0 ? threadB : threadA;
      switches.push(await openThread(page, other, other === threadA ? "Kernel thread A" : "Kernel thread B"));
    }
    (report.memory_checkpoints as unknown[]).push(await checkpoint("thread-switch-after"));
    report.thread_switch = { page_ms: mean(switches, "page_ms"), wall_ms: mean(switches, "wall_ms"), raw: raw(switches) };
  } finally {
    await browser.close();
  }
});

test("right panel opening and closing", async () => {
  test.setTimeout(600_000);
  const { browser, page } = await fresh();
  try {
    await page.goto(service.page);
    await expect(page.locator("li[data-thread-item]").first()).toBeVisible({ timeout: 30_000 });
    await openThread(page, threadA, "Kernel thread A");
    const panel = 'aside[aria-label="Thread context"]';
    const show = page.getByRole("button", { name: "Show side panel", exact: true });
    const close = page.getByRole("button", { name: "Close side panel", exact: true });
    for (let i = 0; i < 5; i++) {
      await journey(page, () => show.click({ timeout: 15_000 }), { selectors: [panel] });
      await journey(page, () => close.click({ timeout: 15_000 }), { hiddenSelector: panel });
    }
    const opens: Journey[] = [];
    const closes: Journey[] = [];
    for (let i = 0; i < WARM; i++) {
      opens.push(await journey(page, () => show.click({ timeout: 15_000 }), { selectors: [panel] }));
      closes.push(await journey(page, () => close.click({ timeout: 15_000 }), { hiddenSelector: panel }));
    }
    report.panel = { open: { page_ms: mean(opens, "page_ms"), wall_ms: mean(opens, "wall_ms"), raw: raw(opens) }, close: { page_ms: mean(closes, "page_ms"), wall_ms: mean(closes, "wall_ms"), raw: raw(closes) } };
  } finally {
    await browser.close();
  }
});

test("Crew Activity opening and Return Briefing loading", async () => {
  test.setTimeout(900_000);
  const { browser, page } = await fresh();
  try {
    await page.goto(`${service.page}#/crew/activity`);
    await expect(page.getByRole("heading", { name: "Project activity", exact: true })).toBeVisible({ timeout: 45_000 });
    await expect(page.locator(".ch-filter-bar")).toBeVisible({ timeout: 30_000 });
    const reviewBriefing = page.getByRole("button", { name: "Review while you were away", exact: true });
    await expect(reviewBriefing).toBeVisible({ timeout: 30_000 });
    const backToActivity = page.getByRole("button", { name: "Back to Activity", exact: true });
    const briefingTarget = { selectors: [".cng-dest"], anyText: ["Return Briefing", "No updates yet."] };
    for (let i = 0; i < 5; i++) {
      await journey(page, () => reviewBriefing.click(), briefingTarget, 30_000);
      await backToActivity.click();
      await expect(page.locator(".ch-filter-bar")).toBeVisible({ timeout: 30_000 });
      await expect(reviewBriefing).toBeVisible({ timeout: 30_000 });
    }
    const briefingJourneys: Journey[] = [];
    const briefingResources: { count: number; durations: number[] }[] = [];
    let briefingState = "unknown";
    for (let i = 0; i < ACT; i++) {
      await clearResources(page);
      briefingJourneys.push(await journey(page, () => reviewBriefing.click(), briefingTarget, 30_000));
      const entries = await readResources(page, "/briefing");
      briefingResources.push({ count: entries.length, durations: entries.map((entry) => entry.duration_ms) });
      briefingState = (await page.locator("section[aria-label=\"Return Briefing\"]").count()) > 0 ? "card" : (await page.getByText("No updates yet.", { exact: true }).count()) > 0 ? "empty" : "error";
      await backToActivity.click();
      await expect(page.locator(".ch-filter-bar")).toBeVisible({ timeout: 30_000 });
      await expect(reviewBriefing).toBeVisible({ timeout: 30_000 });
    }
    await page.goto(`${service.page}#/crew/team`);
    await expect(page.getByRole("heading", { name: "Project Crew", exact: true })).toBeVisible({ timeout: 45_000 });
    const activityNav = page.locator("a.nav-row").filter({ hasText: /^Activity/ }).first();
    for (let i = 0; i < 5; i++) {
      await journey(page, () => activityNav.click(), { selectors: [".ch-filter-bar"] });
      await page.evaluate(() => { window.location.hash = "#/crew/team"; });
      await expect(page.getByRole("heading", { name: "Project Crew", exact: true })).toBeVisible({ timeout: 30_000 });
    }
    const activity: Journey[] = [];
    for (let i = 0; i < ACT; i++) {
      activity.push(await journey(page, () => activityNav.click(), { selectors: [".ch-filter-bar"] }));
      await page.evaluate(() => { window.location.hash = "#/crew/team"; });
      await expect(page.getByRole("heading", { name: "Project Crew", exact: true })).toBeVisible({ timeout: 30_000 });
    }
    report.briefing = { state: briefingState, seed_contradicted: (report.briefing_seed as { contradicted: boolean }).contradicted, open: { page_ms: mean(briefingJourneys, "page_ms"), wall_ms: mean(briefingJourneys, "wall_ms"), raw: raw(briefingJourneys) }, resources: { requests_per_open: briefingResources.map((r) => r.count), duration_ms: briefingResources.flatMap((r) => r.durations) } };
    expect(briefingResources.every((r) => r.count === 1), "one GET /briefing per open").toBe(true);
    if ((report.briefing_seed as { contradicted: boolean }).contradicted) expect(briefingState, "seeded contradicted decision renders the card").toBe("card");
    report.activity = { open: { page_ms: mean(activity, "page_ms"), wall_ms: mean(activity, "wall_ms"), raw: raw(activity) } };
  } finally {
    await browser.close();
  }
});

test("Crew Inbox opening (Needs-you row) and session plan loading", async () => {
  test.setTimeout(900_000);
  const { browser, page } = await fresh();
  try {
    await page.goto(`${service.page}#/crew/team`);
    await expect(page.getByRole("heading", { name: "Project Crew", exact: true })).toBeVisible({ timeout: 45_000 });
    const inboxNav = page.locator("a.nav-row").filter({ hasText: /^Inbox/ }).first();
    for (let i = 0; i < 3; i++) {
      await journey(page, () => inboxNav.click(), { selectors: [".ny-root"] });
      await page.evaluate(() => { window.location.hash = "#/crew/team"; });
      await expect(page.getByRole("heading", { name: "Project Crew", exact: true })).toBeVisible({ timeout: 30_000 });
    }
    const inbox: Journey[] = [];
    for (let i = 0; i < WARM; i++) {
      inbox.push(await journey(page, () => inboxNav.click(), { selectors: [".ny-root"] }));
      await page.evaluate(() => { window.location.hash = "#/crew/team"; });
      await expect(page.getByRole("heading", { name: "Project Crew", exact: true })).toBeVisible({ timeout: 30_000 });
    }
    await inboxNav.click();
    await expect(page.locator(".ny-root")).toBeVisible({ timeout: 30_000 });
    const openButton = page.locator(`li[data-request-id="${inboxThreadSeed.row_id}"]`).getByRole("button", { name: /^Open thread\b/ });
    await expect(openButton).toBeVisible({ timeout: 30_000 });
    const inboxChat = await journey(page, () => openButton.click(), { selectors: [".transcript"], anyText: ["Reply 24"], urlIncludes: inboxThreadSeed.thread_id }, 30_000);
    await page.evaluate(() => { window.location.hash = "#/crew/team"; });
    await expect(page.getByRole("heading", { name: "Project Crew", exact: true })).toBeVisible({ timeout: 30_000 });
    report.crew_inbox = { open: { page_ms: mean(inbox, "page_ms"), wall_ms: mean(inbox, "wall_ms"), raw: raw(inbox) }, seed: report.crew_inbox_seed, thread_seed: report.crew_inbox_thread_seed, open_thread_to_chat: inboxChat, label: "Crew Inbox via sidebar; seeded with a worker-capable task_needs_person row tied to a 2-turn Codex lead thread plus the low-disk Needs-you row." };
    // Session plan: full thread open (transcript + plan dock), with the session-plan request measured.
    await page.goto(service.page);
    await expect(page.locator("li[data-thread-item]").first()).toBeVisible({ timeout: 30_000 });
    for (let i = 0; i < 5; i++) {
      const a = i % 2 === 0;
      await journey(page, () => page.locator(`li[data-thread-item="${a ? threadA : threadB}"]`).getByText(a ? "Kernel thread A" : "Kernel thread B", { exact: true }).first().click(), { selectors: [".transcript", '[aria-label^="To-dos"]'] }, 60_000);
      await backHome(page);
    }
    const planJourneys: Journey[] = [];
    const planResources: { count: number; durations: number[] }[] = [];
    for (let i = 0; i < WARM; i++) {
      const a = i % 2 === 0;
      await clearResources(page);
      planJourneys.push(await journey(page, () => page.locator(`li[data-thread-item="${a ? threadA : threadB}"]`).getByText(a ? "Kernel thread A" : "Kernel thread B", { exact: true }).first().click(), { selectors: [".transcript", '[aria-label^="To-dos"]'] }, 60_000));
      const entries = await readResources(page, "/session-plan");
      planResources.push({ count: entries.length, durations: entries.map((entry) => entry.duration_ms) });
      await backHome(page);
    }
    report.session_plan = { label: "thread open with attached plan (transcript + plan dock), not an isolated plan fetch", open_with_plan: { page_ms: mean(planJourneys, "page_ms"), wall_ms: mean(planJourneys, "wall_ms"), raw: raw(planJourneys) }, resources: { requests_per_open: planResources.map((r) => r.count), note: "observed 2 requests per thread open in the current UI (same in legacy and default; pre-existing, not gated)", duration_ms: planResources.flatMap((r) => r.durations) } };
    // The current UI fetches /session-plan twice per thread open (2 in every sample, both arms); record
    // the count and require at least one rather than treating the pre-existing double fetch as a regression.
    expect(planResources.every((r) => r.count >= 1), "at least one GET /session-plan per thread open").toBe(true);
  } finally {
    await browser.close();
  }
});

test("Crew Inbox <-> chat round-trip: state preservation, request dedup and timing", async () => {
  test.setTimeout(900_000);
  const verifyCtx = await fresh();
  let roundTrip: Awaited<ReturnType<typeof verifyInboxChatRoundTrip>>;
  try {
    roundTrip = await verifyInboxChatRoundTrip(verifyCtx.page, service.page, inboxThreadSeed);
  } finally {
    await verifyCtx.browser.close();
  }
  if (INBOX_COLD > 0) {
    const replies: number[] = [];
    const feedback: number[] = [];
    for (let i = 0; i < INBOX_COLD; i++) {
      const { browser, page } = await fresh();
      try {
        const sample = await measureInboxChatWarm(page, service.page, inboxThreadSeed, 1, 0);
        replies.push(...sample.open_chat.raw.page_ms);
        feedback.push(...sample.row_hidden_ms.raw);
      } finally {
        await browser.close();
      }
    }
    report.crew_inbox_fresh = {
      label: "First Open thread in fresh Chromium against the same warm daemon. Row disappearance is a feedback proxy.",
      reply_ms: { ...stats(replies), raw: replies },
      row_hidden_ms: { ...stats(feedback), raw: feedback },
    };
  }
  const warmCtx = await fresh();
  try {
    const timing = await measureInboxChatWarm(warmCtx.page, service.page, inboxThreadSeed, WARM);
    report.crew_inbox_chat = {
      label: "Worker-capable Crew Inbox (task_needs_person Open thread) <-> chat round-trip: full state preservation, request deduplication, and warm timing",
      seed: inboxThreadSeed,
      round_trip: roundTrip,
      ...timing,
    };
  } finally {
    await warmCtx.browser.close();
  }
});

for (const reconnect of [false, true]) {
  test(`Crew Inbox <-> chat across threads with a delayed plan response${reconnect ? " and reconnect" : ""}`, async () => {
    const { browser, page } = await fresh();
    try {
      if (reconnect) await installInboxInterruption(page, inboxThreadSeed.thread_id);
      await page.goto(service.page);
      await expect(page.locator("li[data-thread-item]").first()).toBeVisible({ timeout: 30_000 });
      await openThread(page, threadLong, "Kernel long thread", false);
      report[reconnect ? "crew_inbox_reconnect" : "crew_inbox_switch"] =
        await verifyInboxThreadSwitch(page, threadLong, inboxThreadSeed, reconnect);
    } finally {
      await browser.close();
    }
  });
}

test("large conversation history open and memory", async () => {
  test.setTimeout(1_200_000);
  const { browser, page, heap } = await fresh();
  try {
    await page.goto(service.page);
    await expect(page.locator("li[data-thread-item]").first()).toBeVisible({ timeout: 30_000 });
    const before = { ...(await heap()), daemon_rss_mb: daemonRssMb(service.dataDir), browser_tree: browserTreeMemory() };
    await openThread(page, threadLong, "Kernel long thread", false);
    await expect(page.getByText("Reply 24").last()).toBeVisible({ timeout: 60_000 });
    await backHome(page);
    const opens: Journey[] = [];
    for (let i = 0; i < LONG_OPENS; i++) {
      opens.push(await openThread(page, threadLong, "Kernel long thread", false));
      await expect(page.getByText("Reply 24").last()).toBeVisible({ timeout: 60_000 });
      await backHome(page);
    }
    const after = { ...(await heap()), daemon_rss_mb: daemonRssMb(service.dataDir), browser_tree: browserTreeMemory() };
    report.large_history = { label: "large conversation history open (opens count below the 100-warm target; disclosed)", turns: LONG_TURNS, items_per_turn: 50, items: LONG_TURNS * 50, open: { page_ms: mean(opens, "page_ms"), wall_ms: mean(opens, "wall_ms"), raw: raw(opens) }, memory: { before, after } };
  } finally {
    await browser.close();
  }
});

// Run last so the live turn does not change the seeded history used for timing.
test("Crew Inbox <-> chat preserves a live draft through panel resize", async () => {
  const { browser, page } = await fresh();
  try {
    await page.goto(service.page);
    await openThread(page, threadLong, "Kernel long thread");
    const sends: string[] = [];
    page.on("request", (request) => {
      const path = new URL(request.url()).pathname;
      if (request.method() === "POST" && /\/threads\/[^/]+\/(runs|queue|steer)$/.test(path)) sends.push(path);
    });
    await api("POST", `/api/threads/${threadLong}/runs`, { prompt: "[scene:stream]" });
    await expect(page.getByText("Streamed line 60.")).toBeVisible();
    const original = page.getByRole("textbox", { name: "Message Kernel long thread", exact: true });
    const transcript = page.locator(".transcript");
    const { seededComposer } = await seedReadingPosition(page, original, transcript);
    // A virtual list can revise the height of rows above the viewport after resize.
    // Measure the visible message itself against the transcript's top edge.
    const anchor = await transcript.evaluate((el) => {
      const top = el.getBoundingClientRect().top;
      const row = Array.from(el.querySelectorAll<HTMLElement>("[data-entry]")).find((item) => item.getBoundingClientRect().bottom > top);
      if (!row?.dataset.entry || row.getBoundingClientRect().top >= el.getBoundingClientRect().bottom) throw new Error("No visible entry");
      return { key: row.dataset.entry, offset: row.getBoundingClientRect().top - top };
    });
    await page.locator("a.nav-row").filter({ hasText: /^Inbox/ }).first().click();
    const row = page.locator(`li[data-request-id="${inboxThreadSeed.row_id}"]`);
    await row.getByRole("button", { name: /^Open thread\b/ }).click();
    const lead = page.getByRole("textbox", { name: `Message ${INBOX_LEAD_TITLE}`, exact: true });
    await expect(lead).toHaveValue("");
    await lead.fill("Only for the lead");
    await page.getByRole("button", { name: "Show side panel", exact: true }).click();
    const panel = page.getByRole("complementary", { name: "Thread context" });
    await expect(panel).toBeVisible();
    await page.setViewportSize({ width: 1024, height: 768 });
    await twoFrames(page);
    await page.setViewportSize({ width: 1400, height: 900 });
    await expect(lead).toHaveValue("Only for the lead");
    await page.locator(`li[data-thread-item="${threadLong}"]`).getByText("Kernel long thread", { exact: true }).first().click();
    await expect(original).toHaveValue(seededComposer.value);
    await expect(original).toBeFocused();
    await expect(lead).toBeHidden();
    expect(new URL(page.url()).hash).toContain(`#/threads/${threadLong}`);
    const active = await api<{ active_run: unknown; project_id: string }>("GET", `/api/threads/${threadLong}`);
    expect(active.active_run).toBeTruthy();
    expect(active.project_id).toBe(projectId);
    const ticks = transcript.getByText(/^Tick \d+\.$/);
    const previous = await ticks.count();
    await expect.poll(() => ticks.count()).toBeGreaterThan(previous);
    await expect(original).toHaveValue(seededComposer.value);
    await expect(original).toBeFocused();
    expect(sends).toEqual([]);
    const selection = await original.evaluate((el: HTMLTextAreaElement) => [el.selectionStart, el.selectionEnd]);
    expect(selection).toEqual([seededComposer.selectionStart, seededComposer.selectionEnd]);
    await expect(transcript).toHaveAttribute("data-following", "false");
    const drift = await transcript.evaluate((el, saved) => {
      const row = el.querySelector(`[data-entry="${CSS.escape(saved.key)}"]`);
      if (!row) throw new Error("Reading position no longer mounted");
      return Math.abs(row.getBoundingClientRect().top - el.getBoundingClientRect().top - saved.offset);
    }, anchor);
    expect(drift).toBeLessThanOrEqual(120);
    report.live_panel_switch = { selection, anchor_delta_px: drift, live_on_return: true, ticks_before: previous, ticks_after: await ticks.count(), sends };
  } finally {
    await browser.close();
  }
});
