import { expect, test, type Page } from "@playwright/test";
import type { WireThreadEvent } from "../../src/api/types";

const THREAD_ID = "t-done";

function wire(
  seq: number,
  event: WireThreadEvent["event"],
  runId: string | null = "r-qc-1",
  threadId = THREAD_ID,
): WireThreadEvent {
  return {
    seq,
    thread_id: threadId,
    run_id: runId,
    ts: `2026-12-24T11:00:${String(seq).padStart(2, "0")}Z`,
    event,
  };
}

function buildQuietChiefEvents(): WireThreadEvent[] {
  return [
    wire(1, { type: "RUN_STARTED", threadId: THREAD_ID, runId: "r-qc-1" }, "r-qc-1"),
    wire(2, { type: "CUSTOM", name: "crew.chief_comms_mode", value: { runId: "r-qc-1", mode: "tool_only", requestedMode: "tool_only" } }, "r-qc-1"),
    wire(3, { type: "TEXT_MESSAGE_START", messageId: "u-1", role: "user" }, "r-qc-1"),
    wire(4, { type: "TEXT_MESSAGE_CONTENT", messageId: "u-1", delta: "Ship the migration and verify." }, "r-qc-1"),
    wire(5, { type: "TEXT_MESSAGE_END", messageId: "u-1" }, "r-qc-1"),
    wire(6, { type: "CUSTOM", name: "chief.internal_text", value: { runId: "r-qc-1", internalMessageId: "int-1", seqChunk: 0, text: "PRIVATE_SCRATCHPAD_CANARY_991 internal plan", done: true } }, "r-qc-1"),
    wire(7, { type: "TOOL_CALL_START", toolCallId: "tc-raw-1", toolCallName: "Bash" }, "r-qc-1"),
    wire(8, { type: "TOOL_CALL_ARGS", toolCallId: "tc-raw-1", delta: '{"command":"cargo test --workspace"}' }, "r-qc-1"),
    wire(9, { type: "TOOL_CALL_END", toolCallId: "tc-raw-1" }, "r-qc-1"),
    wire(10, { type: "TOOL_CALL_RESULT", messageId: "tr-raw-1", toolCallId: "tc-raw-1", content: "ok", role: "tool" }, "r-qc-1"),
    wire(11, { type: "CUSTOM", name: "crew.bot_result", value: { botId: "builder", botName: "Builder", role: "builder", taskId: "task-ok-1", status: "Done", summary: "ROUTINE_BOT_CLUTTER_882 finished cleanly", callerRunId: "r-qc-1" } }, "r-qc-1"),
    wire(12, { type: "CUSTOM", name: "crew.chief_message", value: { messageId: "chief-msg-r-qc-1-1", runId: "r-qc-1", kind: "update", headline: "Workers dispatched", workerRefs: ["builder"], callIndex: 1 } }, "r-qc-1"),
    wire(13, { type: "TEXT_MESSAGE_START", messageId: "chief-msg-r-qc-1-1", role: "assistant" }, "r-qc-1"),
    wire(14, { type: "TEXT_MESSAGE_CONTENT", messageId: "chief-msg-r-qc-1-1", delta: "Builder is running the migration checks." }, "r-qc-1"),
    wire(15, { type: "TEXT_MESSAGE_END", messageId: "chief-msg-r-qc-1-1" }, "r-qc-1"),
    wire(16, { type: "CUSTOM", name: "crew.chief_message", value: { messageId: "chief-msg-r-qc-1-2", runId: "r-qc-1", kind: "question", headline: "Confirm rollout", workerRefs: [], callIndex: 2 } }, "r-qc-1"),
    wire(17, { type: "TEXT_MESSAGE_START", messageId: "chief-msg-r-qc-1-2", role: "assistant" }, "r-qc-1"),
    wire(18, { type: "TEXT_MESSAGE_CONTENT", messageId: "chief-msg-r-qc-1-2", delta: "Should we deploy to staging now?" }, "r-qc-1"),
    wire(19, { type: "TEXT_MESSAGE_END", messageId: "chief-msg-r-qc-1-2" }, "r-qc-1"),
    wire(20, { type: "CUSTOM", name: "crew.chief_message", value: { messageId: "chief-msg-r-qc-1-3", runId: "r-qc-1", kind: "final", workerRefs: ["builder", "reviewer"], callIndex: 3 } }, "r-qc-1"),
    wire(21, { type: "TEXT_MESSAGE_START", messageId: "chief-msg-r-qc-1-3", role: "assistant" }, "r-qc-1"),
    wire(22, { type: "TEXT_MESSAGE_CONTENT", messageId: "chief-msg-r-qc-1-3", delta: "All migration checks passed." }, "r-qc-1"),
    wire(23, { type: "TEXT_MESSAGE_END", messageId: "chief-msg-r-qc-1-3" }, "r-qc-1"),
    wire(24, { type: "RUN_FINISHED", threadId: THREAD_ID, runId: "r-qc-1", outcome: { type: "success" } }, "r-qc-1"),
    wire(25, { type: "RUN_STARTED", threadId: THREAD_ID, runId: "r-qc-fb" }, "r-qc-fb"),
    wire(26, { type: "CUSTOM", name: "crew.chief_comms_mode", value: { runId: "r-qc-fb", mode: "tool_only", requestedMode: "tool_only" } }, "r-qc-fb"),
    wire(27, { type: "CUSTOM", name: "crew.bot_result", value: { botId: "reviewer", botName: "Reviewer", role: "reviewer", taskId: "task-fail-1", status: "Failed", error: "Auth lint failed on guard.rs", callerRunId: "r-qc-fb" } }, "r-qc-fb"),
    wire(28, { type: "CUSTOM", name: "crew.chief_message", value: { messageId: "chief-msg-r-qc-fb-fallback", runId: "r-qc-fb", kind: "fallback", workerRefs: [], fallbackReason: "omitted_comms_tool", callIndex: 1 } }, "r-qc-fb"),
    wire(29, { type: "TEXT_MESSAGE_START", messageId: "chief-msg-r-qc-fb-fallback", role: "assistant" }, "r-qc-fb"),
    wire(30, { type: "TEXT_MESSAGE_CONTENT", messageId: "chief-msg-r-qc-fb-fallback", delta: "Recovered summary from work log." }, "r-qc-fb"),
    wire(31, { type: "TEXT_MESSAGE_END", messageId: "chief-msg-r-qc-fb-fallback" }, "r-qc-fb"),
    wire(32, { type: "RUN_FINISHED", threadId: THREAD_ID, runId: "r-qc-fb", outcome: { type: "success" } }, "r-qc-fb"),
    wire(33, { type: "RUN_STARTED", threadId: THREAD_ID, runId: "r-qc-empty" }, "r-qc-empty"),
    wire(34, { type: "CUSTOM", name: "crew.chief_comms_mode", value: { runId: "r-qc-empty", mode: "tool_only", requestedMode: "tool_only" } }, "r-qc-empty"),
    wire(35, { type: "CUSTOM", name: "crew.chief_empty_notice", value: { runId: "r-qc-empty", message: "Chief finished without posting an update. Open Activity to inspect." } }, "r-qc-empty"),
    wire(36, { type: "RUN_FINISHED", threadId: THREAD_ID, runId: "r-qc-empty", outcome: { type: "success" } }, "r-qc-empty"),
  ];
}

function buildForkedQuietEvents(): WireThreadEvent[] {
  return [
    wire(1, { type: "RUN_STARTED", threadId: THREAD_ID, runId: "orig-r1" }, null),
    wire(2, { type: "CUSTOM", name: "crew.chief_comms_mode", value: { runId: "orig-r1", mode: "tool_only", requestedMode: "tool_only" } }, null),
    wire(3, { type: "TEXT_MESSAGE_START", messageId: "u-fork", role: "user" }, null),
    wire(4, { type: "TEXT_MESSAGE_CONTENT", messageId: "u-fork", delta: "Summarize the forked audit." }, null),
    wire(5, { type: "TEXT_MESSAGE_END", messageId: "u-fork" }, null),
    wire(6, { type: "CUSTOM", name: "chief.internal_text", value: { runId: "orig-r1", internalMessageId: "int-fork-1", seqChunk: 0, text: "FORKED_PRIVATE_CANARY_404 scratchpad", done: true } }, null),
    wire(7, { type: "TOOL_CALL_START", toolCallId: "tc-fork-1", toolCallName: "Read" }, null),
    wire(8, { type: "TOOL_CALL_END", toolCallId: "tc-fork-1" }, null),
    wire(9, { type: "CUSTOM", name: "crew.chief_message", value: { messageId: "chief-msg-orig-r1-1", runId: "orig-r1", kind: "final", workerRefs: [], callIndex: 1 } }, null),
    wire(10, { type: "TEXT_MESSAGE_START", messageId: "chief-msg-orig-r1-1", role: "assistant" }, null),
    wire(11, { type: "TEXT_MESSAGE_CONTENT", messageId: "chief-msg-orig-r1-1", delta: "Forked quiet final answer." }, null),
    wire(12, { type: "TEXT_MESSAGE_END", messageId: "chief-msg-orig-r1-1" }, null),
    wire(13, { type: "RUN_FINISHED", threadId: THREAD_ID, runId: "orig-r1", outcome: { type: "success" } }, null),
  ];
}

function buildStandardEvents(): WireThreadEvent[] {
  return [
    wire(1, { type: "RUN_STARTED", threadId: THREAD_ID, runId: "r-std-1" }, "r-std-1"),
    wire(2, { type: "TEXT_MESSAGE_START", messageId: "u-std", role: "user" }, "r-std-1"),
    wire(3, { type: "TEXT_MESSAGE_CONTENT", messageId: "u-std", delta: "Check standard mode." }, "r-std-1"),
    wire(4, { type: "TEXT_MESSAGE_END", messageId: "u-std" }, "r-std-1"),
    wire(5, { type: "TOOL_CALL_START", toolCallId: "tc-std-1", toolCallName: "Read" }, "r-std-1"),
    wire(6, { type: "TOOL_CALL_ARGS", toolCallId: "tc-std-1", delta: '{"file_path":"src/app.ts"}' }, "r-std-1"),
    wire(7, { type: "TOOL_CALL_END", toolCallId: "tc-std-1" }, "r-std-1"),
    wire(8, { type: "TOOL_CALL_RESULT", messageId: "tr-std-1", toolCallId: "tc-std-1", content: "ok", role: "tool" }, "r-std-1"),
    wire(9, { type: "TEXT_MESSAGE_START", messageId: "a-std", role: "assistant" }, "r-std-1"),
    wire(10, { type: "TEXT_MESSAGE_CONTENT", messageId: "a-std", delta: "Standard assistant prose still renders normally." }, "r-std-1"),
    wire(11, { type: "TEXT_MESSAGE_END", messageId: "a-std" }, "r-std-1"),
    wire(12, { type: "RUN_FINISHED", threadId: THREAD_ID, runId: "r-std-1", outcome: { type: "success" } }, "r-std-1"),
  ];
}

async function installThreadMock(
  page: Page,
  options: {
    events: WireThreadEvent[];
    prefs?: Record<string, unknown>;
    commsMode?: "standard" | "tool_only" | null;
  },
) {
  const eventsSse = options.events.map((ev) => `id: ${ev.seq}\ndata: ${JSON.stringify(ev)}\n\n`).join("");
  await page.addInitScript(({ sse, prefsJson, commsMode, threadId }) => {
    const prefs = JSON.parse(prefsJson) as Record<string, unknown>;
    localStorage.setItem(
      "orbyn.prefs.v1",
      JSON.stringify({ welcomeDone: true, foldersNotice: false, panelOpen: false, ...prefs }),
    );
    let savedMode: "standard" | "tool_only" | null = commsMode ?? "tool_only";
    const recordedPuts: unknown[] = [];
    (window as unknown as { __commsModePuts?: unknown[] }).__commsModePuts = recordedPuts;
    const botsPayload = () => ({
      thread_id: threadId,
      state: "idle",
      chief_comms_mode: savedMode,
      effective_chief_comms_mode: savedMode ?? "standard",
      chief_comms_downgrade_reason: null,
      bots: [
        {
          thread_id: threadId,
          bot_id: "builder",
          bot_name: "Builder",
          role: "builder",
          face_shape: "squircle",
          face_color: "#2563eb",
          state: "dormant",
          status_label: "Done",
          queue_depth: 0,
          worker_thread_id: "w-builder",
        },
        {
          thread_id: threadId,
          bot_id: "reviewer",
          bot_name: "Reviewer",
          role: "reviewer",
          face_shape: "circle",
          face_color: "#7859ae",
          state: "dormant",
          status_label: "Failed",
          queue_depth: 0,
          last_error: "Auth lint failed on guard.rs",
          worker_thread_id: "w-reviewer",
        },
      ],
    });
    const original = window.fetch.bind(window);
    const enc = new TextEncoder();
    window.fetch = async (input, init) => {
      const url = new URL(input instanceof Request ? input.url : String(input), location.href);
      const path = url.pathname;
      const method = (init?.method ?? (input instanceof Request ? input.method : "GET")).toUpperCase();
      // Match ONLY exact `/api/stream` (never `/src/api/streamHub.ts`).
      if (/^\/api\/stream$/.test(path)) return new Response(null, { status: 404 });
      if (path === `/api/threads/${threadId}/events`) {
        return new Response(
          new ReadableStream({
            start(controller) {
              controller.enqueue(enc.encode(sse));
            },
          }),
          { status: 200, headers: { "Content-Type": "text/event-stream" } },
        );
      }
      if (path === `/api/crew/threads/${threadId}/channel/stream`) {
        return new Response(new ReadableStream(), {
          status: 200,
          headers: { "Content-Type": "text/event-stream" },
        });
      }
      if (path === `/api/crew/threads/${threadId}/bots` && method === "GET") {
        return Response.json(botsPayload());
      }
      if (path === `/api/crew/threads/${threadId}/comms-mode` && method === "PUT") {
        const body = JSON.parse(String(init?.body ?? "{}")) as { mode?: "standard" | "tool_only" | null };
        recordedPuts.push(body);
        savedMode = body.mode ?? null;
        return Response.json(botsPayload());
      }
      if (path === "/api/crew/projects/p-app/profile" && method === "GET") {
        const resp = await original(input, init);
        if (!resp.ok) return resp;
        const profile = (await resp.json()) as Record<string, unknown>;
        return Response.json({ ...profile, state: "ready", default_thread_mode: "team" });
      }
      return original(input, init);
    };
  }, { sse: eventsSse, prefsJson: JSON.stringify(options.prefs ?? {}), commsMode: options.commsMode ?? null, threadId: THREAD_ID });
}

test("Quiet Chief transcript hides scratchpad/clutter, supports Inspector & SessionPanel round-trip, worker_refs, fallback, and safety", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await installThreadMock(page, { events: buildQuietChiefEvents() });
  await page.goto(`/__mock/scenario/crew?to=${encodeURIComponent(`/#/threads/${THREAD_ID}`)}`);

  const transcript = page.locator(".transcript");
  await expect(transcript).toContainText("Builder is running the migration checks.");
  await expect(transcript).toContainText("Should we deploy to staging now?");
  await expect(transcript).toContainText("All migration checks passed.");
  await expect(transcript).toContainText("Recovered summary from work log.");
  await expect(transcript).toContainText("Chief finished without posting an update.");
  await expect(transcript).not.toContainText("Open Activity to inspect");
  await expect(transcript).toContainText("The worker couldn’t finish this task.");
  await expect(transcript).not.toContainText("Auth lint failed on guard.rs");

  await expect(transcript.locator('[data-chief-message-kind="update"]')).toHaveCount(1);
  await expect(transcript.locator('[data-chief-message-kind="question"] [data-decision-pill="true"]')).toHaveText("Needs your decision");
  await expect(transcript.locator('[data-chief-message-kind="final"]')).toHaveCount(1);
  await expect(transcript.locator('[data-chief-message-kind="fallback"] [data-fallback-footer="true"]')).toContainText("Captured from work log");
  await expect(transcript.locator('[data-notice-tone="warn"][data-notice-kind="crew.chief_empty_notice"]')).toBeVisible();

  // Zero Cmd+F leakage: private scratchpad canary, routine succeeded bot clutter, and raw Bash tool absent from main transcript DOM.
  await expect(transcript).not.toContainText("PRIVATE_SCRATCHPAD_CANARY_991");
  await expect(transcript).not.toContainText("ROUTINE_BOT_CLUTTER_882");
  await expect(transcript).not.toContainText("cargo test --workspace");
  await expect(transcript.locator(".work, .tc")).toHaveCount(0);

  // Entry path 1: SessionPanel -> "Chief work log" opens Activity -> Work log.
  await page.locator("[data-panel-toggle]").click();
  const chiefWorkLogBtn = page.locator('[data-session-chief-worklog="true"]');
  await expect(chiefWorkLogBtn).toBeVisible();
  await chiefWorkLogBtn.click();
  const workLog = page.locator('[data-worklog-view="true"]');
  await expect(workLog).toBeVisible();

  // Close panel and verify Entry path 2: fallback "Inspect" opens Activity -> Work log targeting the fallback run.
  await page.getByRole("button", { name: "Close side panel" }).click();
  await expect(workLog).toBeHidden();
  await transcript.locator('[data-chief-message-kind="fallback"]').getByRole("button", { name: "Inspect" }).click();
  await expect(workLog).toBeVisible();
  await expect(workLog.locator('[data-worklog-run="r-qc-fb"]')).toHaveAttribute("data-open", "true");

  // Expand Run #1 (r-qc-1) in Work log and verify private scratchpad canary + hidden Bash tool call appear there.
  const run1Section = workLog.locator('[data-worklog-run="r-qc-1"]');
  await run1Section.getByRole("button").first().click();
  await expect(run1Section.locator('[data-worklog-entry="internal-text"]')).toContainText("PRIVATE_SCRATCHPAD_CANARY_991");
  await expect(run1Section.locator('[data-worklog-entry="tool"][data-tool-name="Bash"]')).toBeVisible();

  // Click "Jump to chat" -> reveals and highlights Chief update message in main transcript.
  await run1Section.locator('[data-worklog-entry="comms"]').first().getByRole("button", { name: "Jump to chat" }).click();
  await expect(transcript.locator('[data-revealed="true"] [data-chief-message-kind="update"]')).toBeVisible();

  // Click worker_refs chip on final Chief message -> opens the referenced worker bot tab.
  const finalMsg = transcript.locator('[data-chief-message-kind="final"]');
  const reviewerChip = finalMsg.locator('button[data-worker-ref="reviewer"]');
  await expect(reviewerChip).toBeVisible();
  await reviewerChip.click();
  await expect(page.getByRole("tab", { name: "Reviewer" })).toHaveAttribute("aria-selected", "true");
});

test("Forked ToolOnly thread keeps run_id=null history quiet", async ({ browser }) => {
  const forkPage = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  await installThreadMock(forkPage, { events: buildForkedQuietEvents() });
  await forkPage.goto(`/__mock/scenario/crew?to=${encodeURIComponent(`/#/threads/${THREAD_ID}`)}`);
  const forkTranscript = forkPage.locator(".transcript");
  await expect(forkTranscript).toContainText("Forked quiet final answer.");
  await expect(forkTranscript).not.toContainText("FORKED_PRIVATE_CANARY_404");
  await expect(forkTranscript.locator(".work, .tc")).toHaveCount(0);
  await expect(forkTranscript).not.toContainText(/Read|tool call|Worked/i);
  await forkPage.close();
});

test("Standard threads keep normal prose and tools", async ({ browser }) => {
  const stdPage = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  await installThreadMock(stdPage, { events: buildStandardEvents(), commsMode: "standard" });
  await stdPage.goto(`/__mock/scenario/crew?to=${encodeURIComponent(`/#/threads/${THREAD_ID}`)}`);
  const stdTranscript = stdPage.locator(".transcript");
  await expect(stdTranscript).toContainText("Standard assistant prose still renders normally.");
  await expect(stdTranscript).toContainText(/Read|src\/app\.ts|1 tool call|File read/i);
  await stdPage.close();
});

test("Crew Settings persists the global Chief communication mode and project override", async ({ browser }) => {
  // Crew Settings: default Standard -> switch to Comms only -> Project override -> Inherit.
  const settingsPage = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  const settingsPuts: unknown[] = [];
  const projectPuts: unknown[] = [];
  await settingsPage.route("**/api/crew/settings", async (route) => {
    if (route.request().method() === "PUT") settingsPuts.push(route.request().postDataJSON());
    await route.continue();
  });
  await settingsPage.route("**/api/crew/projects/*/profile", async (route) => {
    if (route.request().method() === "PUT") projectPuts.push(route.request().postDataJSON());
    await route.continue();
  });

  await settingsPage.goto("/__mock/scenario/crew?to=/%23/settings/crew");
  const commsTabs = settingsPage.getByRole("tablist", { name: "Chief communication" });
  await expect(commsTabs.getByRole("tab", { name: "Standard" })).toHaveAttribute("aria-selected", "true");
  await commsTabs.getByRole("tab", { name: "Comms only" }).click();
  await expect(commsTabs.getByRole("tab", { name: "Comms only" })).toHaveAttribute("aria-selected", "true");
  await expect.poll(() => settingsPuts.at(-1)).toMatchObject({ chief_comms_mode: "tool_only" });

  await settingsPage.getByRole("button", { name: "Applying settings for" }).click();
  await settingsPage.getByRole("option", { name: /orbyn-engineering-app/i }).click();
  const projectModes = settingsPage.getByRole("radiogroup", { name: "Chief communication" });
  await expect(projectModes.getByRole("radio", { name: "Comms only" })).toBeChecked();
  await projectModes.getByRole("radio", { name: "Standard" }).click();
  await expect(projectModes.getByRole("radio", { name: "Standard" })).toBeChecked();
  await settingsPage.getByRole("button", { name: "Save team setup", exact: true }).click();
  await expect.poll(() => projectPuts.at(-1)).toMatchObject({ chief_comms_mode: "standard" });
  await settingsPage.getByRole("button", { name: /Inherit \(Comms only\)/ }).click();
  await settingsPage.getByRole("button", { name: "Save team setup", exact: true }).click();
  await expect.poll(() => projectPuts.at(-1)).toMatchObject({ chief_comms_mode: null });
  await expect(projectModes.getByRole("radio", { name: "Comms only" })).toBeChecked();
  await settingsPage.close();
});

test("ThreadHeaderMenu persists the Quiet Chief override and restores standard mode", async ({ browser }) => {
  // ThreadHeaderMenu on Ready Team Chief thread toggles Quiet Chief (comms only) via PUT /comms-mode.
  const threadPage = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  await installThreadMock(threadPage, { events: buildQuietChiefEvents(), commsMode: "standard" });
  await threadPage.goto(`/__mock/scenario/crew?to=${encodeURIComponent(`/#/threads/${THREAD_ID}`)}`);
  await expect(threadPage.locator(".transcript")).toContainText("All migration checks passed.");

  const menuBtn = threadPage.getByRole("button", { name: "Thread menu" });
  await menuBtn.click();
  const toggle = threadPage.getByRole("menuitemcheckbox", { name: /Quiet Chief \(comms only\)/ });
  await expect(toggle).toHaveAttribute("aria-checked", "false");
  await toggle.click();
  await expect.poll(() =>
    threadPage.evaluate(() => (window as unknown as { __commsModePuts?: unknown[] }).__commsModePuts ?? []),
  ).toEqual([{ mode: "tool_only" }]);

  await menuBtn.click();
  const toggleOn = threadPage.getByRole("menuitemcheckbox", { name: /Quiet Chief \(comms only\)/ });
  await expect(toggleOn).toHaveAttribute("aria-checked", "true");
  await toggleOn.click();
  await expect.poll(() =>
    threadPage.evaluate(() => (window as unknown as { __commsModePuts?: unknown[] }).__commsModePuts ?? []),
  ).toEqual([{ mode: "tool_only" }, { mode: "standard" }]);
  await threadPage.close();
});

const themes: Array<[string, Record<string, unknown>, string, string | null]> = [
  ["light", { theme: "light", lightPreset: null }, "light", null],
  ["dark", { theme: "dark", darkPreset: null }, "dark", null],
  ["dim", { theme: "dark", darkPreset: "dim" }, "dark", "dim"],
];

for (const [name, themePrefs, expectedTheme, expectedPreset] of themes) {
  test(`Quiet Chief transcript and Work log fit 390px/640px/1440px with reduced motion and Escape focus return (${name})`, async ({ browser }) => {
    const context = await browser.newContext({ viewport: { width: 1440, height: 900 }, reducedMotion: "reduce" });
    const page = await context.newPage();
    await installThreadMock(page, { events: buildQuietChiefEvents(), prefs: themePrefs });
    await page.goto(`/__mock/scenario/crew?to=${encodeURIComponent(`/#/threads/${THREAD_ID}`)}`);
    await expect(page.locator(".transcript")).toContainText("All migration checks passed.");
    const appliedTheme = await page.evaluate(() => ({
      theme: document.documentElement.getAttribute("data-theme"),
      preset: document.documentElement.getAttribute("data-preset"),
    }));
    expect(appliedTheme, `theme=${name}`).toEqual({ theme: expectedTheme, preset: expectedPreset });

    for (const width of [1440, 640, 390]) {
      await page.setViewportSize({ width, height: 844 });
      const transcriptFit = await page.evaluate(() => ({
        doc: document.documentElement.scrollWidth <= document.documentElement.clientWidth + 1,
        transcript: (document.querySelector(".transcript")?.scrollWidth ?? 0) <= (document.querySelector(".transcript")?.clientWidth ?? 0) + 1,
      }));
      expect(transcriptFit, `theme=${name} width=${width} transcript`).toEqual({ doc: true, transcript: true });
    }

    // Open Work log at desktop (1440px docked) and tablet (640px overlay) and verify zero horizontal overflow.
    const workLog = page.locator('[data-worklog-view="true"]');
    for (const [width, mode] of [[1440, "docked"], [640, "overlay"]] as const) {
      await page.setViewportSize({ width, height: 844 });
      if (await workLog.isHidden()) {
        await page.locator('[data-chief-message-kind="fallback"]').getByRole("button", { name: "Inspect" }).click();
      }
      await expect(workLog).toBeVisible();
      await expect(page.locator(`.context[data-mode="${mode}"]`)).toBeVisible();
      const wlFit = await page.evaluate(() => ({
        doc: document.documentElement.scrollWidth <= document.documentElement.clientWidth + 1,
        workLog: (document.querySelector('[data-worklog-view="true"]')?.scrollWidth ?? 0) <= (document.querySelector('[data-worklog-view="true"]')?.clientWidth ?? 0) + 1,
      }));
      expect(wlFit, `theme=${name} width=${width} worklog`).toEqual({ doc: true, workLog: true });
    }

    // At 390px phone width: open Work log sheet via Inspect, verify zero overflow, press Escape -> closes & returns focus.
    await page.setViewportSize({ width: 390, height: 844 });
    await expect(workLog).toBeHidden();
    await page.locator('[data-chief-message-kind="fallback"]').getByRole("button", { name: "Inspect" }).click();
    await expect(workLog).toBeVisible();
    await expect(page.locator('.context[data-mode="sheet"]')).toBeVisible();
    const sheetFit = await page.evaluate(() => ({
      doc: document.documentElement.scrollWidth <= document.documentElement.clientWidth + 1,
      workLog: (document.querySelector('[data-worklog-view="true"]')?.scrollWidth ?? 0) <= (document.querySelector('[data-worklog-view="true"]')?.clientWidth ?? 0) + 1,
    }));
    expect(sheetFit, `theme=${name} width=390 sheet`).toEqual({ doc: true, workLog: true });
    await page.keyboard.press("Escape");
    await expect(workLog).toBeHidden();
    await expect(page.locator("[data-panel-toggle]")).toBeFocused();
    await context.close();
  });
}
