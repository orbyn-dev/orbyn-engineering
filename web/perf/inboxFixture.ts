import { expect, type Locator, type Page, type Request } from "@playwright/test";
import { clearResources, journey, mean, quietFrames, raw, stats, readResources, twoFrames, type Journey, type Stats } from "./harness";

export const INBOX_PLAN_MARKER = "Verify Inbox lead only";
export const INBOX_LEAD_TITLE = "Kernel inbox lead thread";
export const UNDECIDED_OUTCOME =
  "Write undecided.txt, commit it and report it. [crew-worker:undecided.txt:decision needed]";
export const INBOX_DRAFT = "Check licence scan before approving.";

export type ApiClient = <T>(method: string, path: string, body?: unknown) => Promise<T>;

export interface NeedsYouRow {
  id: string;
  kind: string;
  thread_id?: string | null;
  question_id?: string | null;
  name?: string | null;
}

export interface InboxThreadSeed {
  task_id: string;
  thread_id: string;
  kind: string;
  name: string | null;
  row_id: string;
  thread_rows: number;
  worker_engine: string;
}

export interface InboxChatRoundTripReport {
  first_open: Journey & { hash: string; has_reply_24: boolean };
  seeded_state: {
    draft: string;
    selection: [number, number];
    selected_text: string;
    scroll_top: number;
    scroll_height: number;
    client_height: number;
    following: string | null;
  };
  chat_to_inbox: Journey & {
    hash: string;
    focus_is_body: boolean;
    focus_inside_main: boolean;
    focus_is_heading: boolean;
    heading_text: string | null;
    main_scroll_top: number | null;
    requests: {
      needs_you: number;
      approvals_held: number;
      stops: number;
      autopilot_review: number;
      step_watches_needs_you: number;
    };
  };
  inbox_to_chat: Journey & {
    hash: string;
    draft_preserved: boolean;
    selection: [number, number];
    selected_text: string;
    composer_focused: boolean;
    scroll_top: number;
    scroll_height: number;
    client_height: number;
    scroll_delta_px: number;
    following: string | null;
    requests: {
      session_plan_count: number;
      session_plan_durations_ms: number[];
      needs_you_count: number;
      needs_you_durations_ms: number[];
    };
  };
}

export interface InboxChatWarmReport {
  warmup: number;
  /** Pointerdown to the first frame without the Inbox row, a proxy for visible feedback. */
  row_hidden_ms: Stats & { raw: number[] };
  open_chat: { page_ms: Stats; wall_ms: Stats; raw: { page_ms: number[]; wall_ms: number[] } };
  back_to_inbox: { page_ms: Stats; wall_ms: Stats; raw: { page_ms: number[]; wall_ms: number[] } };
}

/**
 * Seeds a real, worker-capable Crew task whose undecided licence_scan check puts a
 * `task_needs_person` row tied to a Codex lead thread with two chunk scenes into `GET /api/crew/needs-you`.
 */
export async function seedWorkerInboxThread(
  api: ApiClient,
  makeThread: (title: string, turns: number) => Promise<string>,
  attachPlan: (threadId: string) => Promise<void>,
  settled: (threadId: string) => Promise<void>,
  appendChunk: (threadId: string, turn: number) => Promise<void>,
): Promise<InboxThreadSeed> {
  const leadThreadId = await makeThread(INBOX_LEAD_TITLE, 1);
  await attachPlan(leadThreadId);
  const call = {
    brief: {
      kind: "implement",
      outcome: UNDECIDED_OUTCOME,
      inputs: [],
      files: [{ path: "undecided.txt", mode: "write" }],
      allowed_effects: ["read_repo", "write_leased"],
      stop_when: ["The note is committed."],
      budget: { turns: 10, minutes: 10 },
      // Codex workers are refused by design; pin the worker-capable fake Claude engine.
      engine: { id: "claude", model: "default", assigned_by: "lead" },
    },
    answer_key: {
      checks: [
        {
          id: "chk-scan",
          kind: "licence_scan",
          params: {},
          proves: "Requires human decision.",
        },
      ],
      protected_paths: [],
    },
  };
  await api("POST", `/api/threads/${leadThreadId}/runs`, {
    prompt: `[mcp-call:crew_start]${JSON.stringify(call)}[/mcp-call]`,
  });
  await settled(leadThreadId);

  let matched: NeedsYouRow | null = null;
  await expect
    .poll(
      async () => {
        const list = await api<{ items: NeedsYouRow[] }>("GET", "/api/crew/needs-you");
        matched =
          list.items.find(
            (item) => item.kind === "task_needs_person" && item.thread_id === leadThreadId,
          ) ?? null;
        return matched !== null;
      },
      { timeout: 90_000, intervals: [200, 500, 1000] },
    )
    .toBe(true);

  if (!matched) {
    throw new Error("worker-capable fixture did not produce a task_needs_person row for the lead thread");
  }
  const original: NeedsYouRow = matched;
  // The question can appear before its result is admitted to the lead queue.
  // Observe that specific turn before waiting for idle, or an idle gap can race it.
  await expect.poll(async () => {
    const messages = await api<{ text: string }[]>("GET", `/api/threads/${leadThreadId}/messages?limit=20`);
    return messages.some(({ text }) => text.includes("<crew-result ") && text.includes(`brief="${original.id}"`));
  }, { timeout: 30_000 }).toBe(true);
  await settled(leadThreadId);

  // The worker exchange can push Reply 24 outside the virtualized transcript.
  // Finish with the second chunk so the measured reply is in the opening viewport.
  const itemsPath = `/api/threads/${leadThreadId}/items`;
  const before = await api<unknown[]>("GET", itemsPath);
  await appendChunk(leadThreadId, 1);
  const after = await api<unknown[]>("GET", itemsPath);
  expect(after, "the second scene adds 50 distinct inspector items").toHaveLength(before.length + 50);

  const { items } = await api<{ items: NeedsYouRow[] }>("GET", "/api/crew/needs-you");
  const found = items.find((item) => item.id === original.id && item.question_id === original.question_id
    && item.kind === "task_needs_person" && item.thread_id === leadThreadId);
  if (!found) throw new Error("the second scene lost the worker question linked to the lead thread");
  const threadRows = items.filter((item) => Boolean(item.thread_id)).length;
  expect(threadRows, "GET /api/crew/needs-you reports at least one thread-backed row").toBeGreaterThanOrEqual(1);
  const questionId = found.question_id?.trim() || "";
  const rowId = questionId ? `question:${found.id}:${questionId}` : `question:${found.id}`;
  return {
    task_id: found.id,
    thread_id: leadThreadId,
    kind: found.kind,
    name: found.name ?? null,
    row_id: rowId,
    thread_rows: threadRows,
    worker_engine: "claude",
  };
}

export async function seedReadingPosition(page: Page, composer: Locator, transcript: Locator) {
  await composer.fill(INBOX_DRAFT);

  // Scroll the transcript up via genuine wheel input so it unpins (data-following="false").
  const box = await transcript.boundingBox();
  if (!box) throw new Error("transcript bounding box unavailable");
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  // Keep a nonzero reading position even when a short fixture has less than 600px of travel.
  const distance = await transcript.evaluate((el) => Math.min(600, Math.floor((el.scrollHeight - el.clientHeight) / 2)));
  for (let step = 0; step < 6; step++) {
    await page.mouse.wheel(0, -distance);
    await twoFrames(page);
    if ((await transcript.getAttribute("data-following")) === "false") break;
  }
  await expect(transcript, "transcript unpins after upward scroll").toHaveAttribute("data-following", "false");
  await twoFrames(page);
  const savedScroll = await transcript.evaluate((el: HTMLElement) => ({
    scrollTop: Math.round(el.scrollTop),
    scrollHeight: Math.round(el.scrollHeight),
    clientHeight: Math.round(el.clientHeight),
    following: el.getAttribute("data-following"),
  }));
  expect(savedScroll.scrollHeight, "lead transcript must be scrollable").toBeGreaterThan(savedScroll.clientHeight + 200);
  expect(savedScroll.scrollTop, "seeded scrollTop must be above 0").toBeGreaterThan(0);
  expect(savedScroll.scrollTop, "seeded scrollTop must be well above bottom").toBeLessThan(
    savedScroll.scrollHeight - savedScroll.clientHeight - 50,
  );

  // Focus Composer and set a non-collapsed text selection (6..10).
  await composer.focus();
  await composer.evaluate((el: HTMLTextAreaElement) => {
    el.focus();
    el.setSelectionRange(6, 10);
  });
  const seededComposer = await composer.evaluate((el: HTMLTextAreaElement) => ({
    value: el.value,
    selectionStart: el.selectionStart,
    selectionEnd: el.selectionEnd,
    selectedText: el.value.slice(el.selectionStart, el.selectionEnd),
  }));
  expect(seededComposer.value).toBe(INBOX_DRAFT);
  expect(seededComposer.selectionStart).toBe(6);
  expect(seededComposer.selectionEnd).toBe(10);

  return { savedScroll, seededComposer };
}

/**
 * Verifies Crew Inbox -> chat -> Crew Inbox -> chat:
 * - correct thread opens with transcript and Reply 24
 * - chat -> Crew Inbox lands focus on h1.ch-title[data-page-title] inside #main, resets main#main scroll,
 *   and issues <= 1 request per inbox source endpoint
 * - Crew Inbox -> chat restores Composer draft, selection (6..10), Composer focus, and non-bottom transcript scroll
 */
export async function verifyInboxChatRoundTrip(
  page: Page,
  servicePage: string,
  seed: InboxThreadSeed,
): Promise<InboxChatRoundTripReport> {
  await page.goto(`${servicePage}#/crew/inbox`);
  const row = page.locator(`li[data-request-id="${seed.row_id}"]`);
  await expect(page.locator(".ny-root")).toBeVisible({ timeout: 45_000 });
  await expect(row).toBeVisible({ timeout: 30_000 });
  await expect(row).toHaveAttribute("data-kind", "questions");
  const openBtn = row.getByRole("button", { name: /^Open thread\b/ });
  await expect(openBtn).toBeVisible({ timeout: 15_000 });

  const firstOpen = await journey(
    page,
    () => openBtn.click({ timeout: 15_000 }),
    { selectors: [".transcript"], anyText: ["Reply 24"], urlIncludes: seed.thread_id, feedbackSelector: `li[data-request-id="${seed.row_id}"]` },
    30_000,
  );
  const firstHash = await page.evaluate(() => window.location.hash);
  expect(firstHash, "Open thread navigates to the lead thread").toContain(`#/threads/${seed.thread_id}`);
  const transcript = page.locator(".transcript");
  await expect(transcript).toBeVisible({ timeout: 15_000 });
  await expect(page.getByText("Reply 24").last()).toBeVisible({ timeout: 15_000 });

  const composer = page.getByRole("textbox", { name: `Message ${INBOX_LEAD_TITLE}`, exact: true });
  await expect(composer).toBeVisible({ timeout: 15_000 });
  const { savedScroll, seededComposer } = await seedReadingPosition(page, composer, transcript);

  // Exercise browser Back here. The cross-thread journeys use sidebar navigation.
  await clearResources(page);
  const chatToInbox = await journey(
    page,
    () => page.goBack().then(() => undefined),
    { selectors: [".ny-root", `li[data-request-id="${seed.row_id}"]`], hashEquals: "#/crew/inbox", pointer: false },
    30_000,
  );
  await quietFrames(page, 250);
  const inboxState = await page.evaluate(() => {
    const active = document.activeElement;
    const main = document.querySelector<HTMLElement>("main#main");
    const heading = main?.querySelector<HTMLElement>("h1.ch-title[data-page-title]") ?? null;
    return {
      hash: window.location.hash,
      focus_is_body: active === document.body,
      focus_inside_main: Boolean(main && active && main.contains(active)),
      focus_is_heading: Boolean(heading && active === heading),
      heading_text: heading?.textContent?.trim() ?? null,
      main_scroll_top: main ? Math.round(main.scrollTop) : null,
    };
  });
  expect(inboxState.hash).toBe("#/crew/inbox");
  expect(inboxState.focus_is_body, "Crew Inbox focus must not fall back to document.body").toBe(false);
  expect(inboxState.focus_inside_main, "Crew Inbox focus must remain inside #main").toBe(true);
  expect(inboxState.focus_is_heading, "Crew Inbox focus must land on h1.ch-title[data-page-title]").toBe(true);
  expect(inboxState.main_scroll_top, "main#main scrollTop resets to 0 on Crew Inbox").toBe(0);

  const inboxRequests = {
    needs_you: (await readResources(page, "/api/crew/needs-you")).length,
    approvals_held: (await readResources(page, "/approvals/held")).length,
    stops: (await readResources(page, "/stops")).length,
    autopilot_review: (await readResources(page, "/autopilot/review")).length,
    step_watches_needs_you: (await readResources(page, "/step-watches/needs-you")).length,
  };
  expect(inboxRequests.needs_you, "no duplicate /api/crew/needs-you on chat -> Crew Inbox").toBeLessThanOrEqual(1);
  expect(inboxRequests.approvals_held, "no duplicate /approvals/held on chat -> Crew Inbox").toBeLessThanOrEqual(1);
  expect(inboxRequests.stops, "no duplicate /stops on chat -> Crew Inbox").toBeLessThanOrEqual(1);
  expect(inboxRequests.autopilot_review, "no duplicate /autopilot/review on chat -> Crew Inbox").toBeLessThanOrEqual(1);
  expect(
    inboxRequests.step_watches_needs_you,
    "no duplicate /step-watches/needs-you on chat -> Crew Inbox",
  ).toBeLessThanOrEqual(1);

  // Navigate Crew Inbox -> chat again and verify full state preservation + request counts.
  await clearResources(page);
  const planPath = `/api/threads/${encodeURIComponent(seed.thread_id)}/session-plan`;
  const pending = new Set<Request>();
  const finished: Request[] = [];
  let overlapping = false;
  const onRead = (request: Request) => {
    if (request.method() !== "GET" || new URL(request.url()).pathname !== planPath) return;
    if (pending.size) overlapping = true;
    pending.add(request);
  };
  const onEnd = (request: Request) => {
    if (pending.delete(request) && !request.failure()) finished.push(request);
  };
  page.on("request", onRead).on("requestfinished", onEnd).on("requestfailed", onEnd);
  const inboxToChat = await journey(
    page,
    () => openBtn.click({ timeout: 15_000 }),
    { selectors: [".transcript", "form.composer textarea"], urlIncludes: seed.thread_id, feedbackSelector: `li[data-request-id="${seed.row_id}"]` },
    30_000,
  );
  await quietFrames(page, 250);
  const returnHash = await page.evaluate(() => window.location.hash);
  expect(returnHash).toContain(`#/threads/${seed.thread_id}`);
  await expect(composer, "focus returns to Composer textarea on Crew Inbox -> chat").toBeFocused();
  const restoredComposer = await composer.evaluate((el: HTMLTextAreaElement) => ({
    value: el.value,
    selectionStart: el.selectionStart,
    selectionEnd: el.selectionEnd,
    selectedText: el.value.slice(el.selectionStart, el.selectionEnd),
    focused: document.activeElement === el,
  }));
  expect(restoredComposer.value, "Composer draft preserved").toBe(INBOX_DRAFT);
  expect(restoredComposer.selectionStart, "Composer selectionStart preserved (6)").toBe(6);
  expect(restoredComposer.selectionEnd, "Composer selectionEnd preserved (10)").toBe(10);
  expect(restoredComposer.focused, "Composer textarea is activeElement").toBe(true);

  await expect(transcript, "transcript remains unpinned (data-following=false)").toHaveAttribute("data-following", "false");
  const restoredScroll = await transcript.evaluate((el: HTMLElement) => ({
    scrollTop: Math.round(el.scrollTop),
    scrollHeight: Math.round(el.scrollHeight),
    clientHeight: Math.round(el.clientHeight),
    following: el.getAttribute("data-following"),
  }));
  const scrollDeltaPx = Math.abs(restoredScroll.scrollTop - savedScroll.scrollTop);
  expect(restoredScroll.following).toBe("false");
  expect(restoredScroll.scrollTop, "restored scrollTop stays above 0").toBeGreaterThan(0);
  expect(restoredScroll.scrollTop, "restored scrollTop stays above bottom").toBeLessThan(
    restoredScroll.scrollHeight - restoredScroll.clientHeight - 50,
  );
  expect(scrollDeltaPx, "restored scrollTop stays within anchor tolerance of saved scroll").toBeLessThanOrEqual(120);

  page.off("request", onRead).off("requestfinished", onEnd).off("requestfailed", onEnd);
  const responses = await Promise.all(finished.map((request) => request.response()));
  expect(responses.some((response) => response?.ok()), "selected thread plan loaded successfully").toBe(true);
  expect(overlapping, "returning to chat should share concurrent reads of the same plan").toBe(false);
  const sessionPlanEntries = await readResources(page, planPath);
  const needsYouEntries = await readResources(page, "/api/crew/needs-you");

  return {
    first_open: { ...firstOpen, hash: firstHash, has_reply_24: true },
    seeded_state: {
      draft: seededComposer.value,
      selection: [seededComposer.selectionStart, seededComposer.selectionEnd],
      selected_text: seededComposer.selectedText,
      scroll_top: savedScroll.scrollTop,
      scroll_height: savedScroll.scrollHeight,
      client_height: savedScroll.clientHeight,
      following: savedScroll.following,
    },
    chat_to_inbox: {
      ...chatToInbox,
      ...inboxState,
      requests: inboxRequests,
    },
    inbox_to_chat: {
      ...inboxToChat,
      hash: returnHash,
      draft_preserved: restoredComposer.value === INBOX_DRAFT,
      selection: [restoredComposer.selectionStart, restoredComposer.selectionEnd],
      selected_text: restoredComposer.selectedText,
      composer_focused: restoredComposer.focused,
      scroll_top: restoredScroll.scrollTop,
      scroll_height: restoredScroll.scrollHeight,
      client_height: restoredScroll.clientHeight,
      scroll_delta_px: scrollDeltaPx,
      following: restoredScroll.following,
      requests: {
        session_plan_count: sessionPlanEntries.length,
        session_plan_durations_ms: sessionPlanEntries.map((entry) => entry.duration_ms),
        needs_you_count: needsYouEntries.length,
        needs_you_durations_ms: needsYouEntries.map((entry) => entry.duration_ms),
      },
    },
  };
}

/** Measures warm Crew Inbox -> chat ("Open thread") and chat -> Crew Inbox (sidebar Inbox) round trips. */
export async function measureInboxChatWarm(
  page: Page,
  servicePage: string,
  seed: InboxThreadSeed,
  warmCount: number,
  warmupCount = 5,
): Promise<InboxChatWarmReport> {
  await page.goto(`${servicePage}#/crew/inbox`);
  const row = page.locator(`li[data-request-id="${seed.row_id}"]`);
  await expect(page.locator(".ny-root")).toBeVisible({ timeout: 45_000 });
  await expect(row).toBeVisible({ timeout: 30_000 });
  const openBtn = row.getByRole("button", { name: /^Open thread\b/ });
  const inboxNav = page.locator("a.nav-row").filter({ hasText: /^Inbox/ }).first();
  const toChatTarget = { selectors: [".transcript"], anyText: ["Reply 24"], urlIncludes: seed.thread_id, feedbackSelector: `li[data-request-id="${seed.row_id}"]` };
  const toInboxTarget = { selectors: [".ny-root", `li[data-request-id="${seed.row_id}"]`], hashEquals: "#/crew/inbox" };

  for (let i = 0; i < warmupCount; i++) {
    await journey(page, () => openBtn.click({ timeout: 15_000 }), toChatTarget, 30_000);
    await journey(page, () => inboxNav.click({ timeout: 15_000 }), toInboxTarget, 30_000);
  }
  const toChat: Journey[] = [];
  const toInbox: Journey[] = [];
  for (let i = 0; i < warmCount; i++) {
    toChat.push(await journey(page, () => openBtn.click({ timeout: 15_000 }), toChatTarget, 30_000));
    toInbox.push(await journey(page, () => inboxNav.click({ timeout: 15_000 }), toInboxTarget, 30_000));
  }
  const feedback = toChat.map((sample) => sample.feedback_ms!);
  return {
    warmup: warmupCount,
    row_hidden_ms: { ...stats(feedback), raw: feedback },
    open_chat: { page_ms: mean(toChat, "page_ms"), wall_ms: mean(toChat, "wall_ms"), raw: raw(toChat) },
    back_to_inbox: { page_ms: mean(toInbox, "page_ms"), wall_ms: mean(toInbox, "wall_ms"), raw: raw(toInbox) },
  };
}

/** Let one real response finish despite cancellation, and allow the test to drop just the SSE connection. */
export async function installInboxInterruption(page: Page, leadId: string) {
  await page.addInitScript((lead) => {
    const fetch = window.fetch.bind(window);
    let first = true;
    let stream: AbortController | undefined;
    window.addEventListener("perf-drop-stream", () => stream?.abort());
    window.fetch = (input, init) => {
      const path = new URL(input instanceof Request ? input.url : String(input), location.href).pathname;
      if (path === "/api/stream") {
        stream = new AbortController();
        const signal = init?.signal ? AbortSignal.any([init.signal, stream.signal]) : stream.signal;
        return fetch(input, { ...init, signal });
      }
      if (first && path === `/api/threads/${lead}/session-plan` && init?.method === "GET") {
        first = false;
        return fetch(input, { ...init, signal: undefined });
      }
      return fetch(input, init);
    };
  }, leadId);
}

/** Leave a long conversation through the sidebar and interrupt the other thread's plan read. */
export async function verifyInboxThreadSwitch(page: Page, longId: string, seed: InboxThreadSeed, reconnect = false) {
  const transcript = page.locator(".transcript");
  const original = page.getByRole("textbox", { name: "Message Kernel long thread", exact: true });
  const other = page.getByRole("textbox", { name: `Message ${INBOX_LEAD_TITLE}`, exact: true });
  await expect(page.getByText("Reply 24").last()).toBeVisible({ timeout: 60_000 });
  await quietFrames(page, 250);
  const { savedScroll, seededComposer } = await seedReadingPosition(page, original, transcript);
  // The sidebar started the read. Leaving the thread must release it before the preview timer expires.
  const released = reconnect && page.waitForResponse((response) =>
    response.ok() && response.request().method() === "POST" &&
    new URL(response.url()).pathname.endsWith("/unsubscribe") &&
    response.request().postDataJSON()?.topic === `thread:${longId}`, { timeout: 5_000 });
  await Promise.all([released, page.locator("a.nav-row").filter({ hasText: /^Inbox/ }).first().click()]);
  const row = page.locator(`li[data-request-id="${seed.row_id}"]`);
  await expect(row).toBeVisible({ timeout: 30_000 });

  const questions = page.getByRole("group", { name: "Filter the inbox" }).getByRole("button", { name: /^Questions / });
  const topics: { stream: string; action: string; topic: string; seq?: number }[] = [];
  if (reconnect) {
    await questions.click();
    await expect(questions).toHaveAttribute("aria-pressed", "true");
    page.on("response", (response) => {
      const match = new URL(response.url()).pathname.match(/^\/api\/stream\/([^/]+)\/(subscribe|unsubscribe)$/);
      if (!match || !response.ok() || response.request().method() !== "POST") return;
      const body = response.request().postDataJSON();
      if (body.topic === `thread:${longId}` || body.topic === `thread:${seed.thread_id}`) {
        topics.push({ stream: match[1]!, action: match[2]!, topic: body.topic, seq: body.last_seq });
      }
    });
  }
  const path = `/api/threads/${seed.thread_id}/session-plan`;
  let release!: () => void;
  const gate = new Promise<void>((resolve) => { release = resolve; });
  let held = false;
  let intercepted: Request | undefined;
  let outcome = "pending";
  page.on("requestfinished", (request) => {
    if (request === intercepted) outcome = "finished";
  });
  page.on("requestfailed", (request) => {
    if (request === intercepted) outcome = request.failure()?.errorText ?? "failed";
  });
  const otherDraft = "Only for the Inbox lead";
  const frames = await page.evaluateHandle(({ originalDraft, otherDraft, lead, marker }) => {
    const result = { original: 0, lead: 0, leadPlan: 0, stale: 0, stopped: false };
    const sample = () => {
      if (result.stopped) return;
      const hasPlan = Array.from(document.querySelectorAll(".session-follow")).some(
        (el) => el.checkVisibility() && el.textContent?.includes(marker),
      );
      for (const input of document.querySelectorAll<HTMLTextAreaElement>("form.composer textarea")) {
        if (!input.checkVisibility()) continue;
        const label = input.getAttribute("aria-label");
        if (label === "Message Kernel long thread") {
          result.original++;
          if (input.value === otherDraft || hasPlan) result.stale++;
        } else if (label === "Message " + lead) {
          result.lead++;
          if (hasPlan) result.leadPlan++;
          if (input.value === originalDraft) result.stale++;
        }
      }
      requestAnimationFrame(sample);
    };
    sample();
    return result;
  }, { originalDraft: INBOX_DRAFT, otherDraft, lead: INBOX_LEAD_TITLE, marker: INBOX_PLAN_MARKER });
  await page.route((url) => url.pathname === path, async (route) => {
    intercepted = route.request();
    const response = await route.fetch();
    expect(response.ok()).toBe(true);
    expect(await response.text()).toContain(INBOX_PLAN_MARKER);
    held = true;
    await gate;
    await route.fulfill({ response });
  }, { times: 1 });
  try {
    await row.getByRole("button", { name: /^Open thread\b/ }).click();
    await expect(other).toHaveValue("");
    await expect(original).toBeHidden();
    expect(new URL(page.url()).hash).toContain(`#/threads/${seed.thread_id}`);
    await expect.poll(() => held).toBe(true);
    if (reconnect) await expect.poll(() => topics.some((t) => t.topic === `thread:${seed.thread_id}` && t.action === "subscribe")).toBe(true);
    await other.fill(otherDraft);
    await twoFrames(page);
    await page.locator(`li[data-thread-item="${longId}"]`).getByText("Kernel long thread", { exact: true }).first().click();
    await expect(original).toBeVisible();
  } finally {
    release();
  }
  await expect.poll(() => outcome).toMatch(/^(finished|net::ERR_ABORTED)$/);
  if (reconnect) {
    expect(outcome).toBe("finished");
    const lead = `thread:${seed.thread_id}`;
    const originalTopic = `thread:${longId}`;
    await expect.poll(() => topics.some((t) => t.action === "unsubscribe" && t.topic === lead)).toBe(true);
    const subscribed = () => topics.findLast((t) => t.action === "subscribe" && t.topic === originalTopic);
    await expect.poll(() => subscribed()?.stream).toBeTruthy();
    const before = subscribed()!.stream;
    await page.evaluate(() => window.dispatchEvent(new Event("perf-drop-stream")));
    await expect.poll(() => subscribed()?.stream).not.toBe(before);
    expect(subscribed()!.seq).toBeGreaterThan(0);
    await expect(original).toHaveValue(seededComposer.value);
  }
  await quietFrames(page, 250);
  expect(new URL(page.url()).hash).toContain(`#/threads/${longId}`);
  await expect(other).toBeHidden();
  await expect(original).toHaveValue(seededComposer.value);
  const selection = await original.evaluate((el: HTMLTextAreaElement) => [el.selectionStart, el.selectionEnd]);
  expect(selection).toEqual([seededComposer.selectionStart, seededComposer.selectionEnd]);
  await expect(transcript).toHaveAttribute("data-following", "false");
  const drift = Math.abs(await transcript.evaluate((el) => el.scrollTop) - savedScroll.scrollTop);
  expect(drift).toBeLessThanOrEqual(120);
  // Positive control: the same plan must actually render under the lead, never under the long thread.
  await page.locator("a.nav-row").filter({ hasText: /^Inbox/ }).first().click();
  if (reconnect) {
    await expect(questions).toHaveAttribute("aria-pressed", "true");
    const stream = topics.findLast((t) => t.action === "subscribe" && t.topic === `thread:${longId}`)!.stream;
    await expect.poll(() => topics.some((t) => t.stream === stream && t.action === "unsubscribe" && t.topic === `thread:${longId}`)).toBe(true);
    expect(topics.filter((t) => t.stream === stream && t.topic === `thread:${seed.thread_id}`)).toEqual([]);
  }
  await row.getByRole("button", { name: /^Open thread\b/ }).click();
  await expect(other).toHaveValue(otherDraft);
  await expect(page.locator(".session-follow").filter({ hasText: INBOX_PLAN_MARKER })).toBeVisible();
  await twoFrames(page);
  const samples = await frames.evaluate((result) => {
    result.stopped = true;
    return result;
  });
  expect(samples.original).toBeGreaterThan(0);
  expect(samples.leadPlan).toBeGreaterThan(0);
  expect(samples.stale).toBe(0);
  return { selection, scroll_delta_px: drift, delayed_plan_outcome: outcome, samples, topics };
}
