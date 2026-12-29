import { useThreadBotPanelTabs } from "./useThreadBotPanelTabs";
import { useBotSessionFocus } from "../../crew";
import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AgUiEvent, JsonValue, Thread, WireThreadEvent } from "../../../api/types";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { applyEvents, emptyLog } from "../../../product/timeline/projection";
import { TimelineThread } from "../timeline/timelineThread";
import { BotResultRow, splitLeadSummary } from "./BotResultRow";
import { getDirectDraft, getDirectQuote, setDirectDraft, clearDirectStoreForTest } from "./direct/directStore";
import { directQuoteKey, quoteChipHeader } from "./direct/directQuote";
import { CrewQuoteContext, type CrewQuoteContextValue } from "./direct/quoteContext";

const rawReview = '{"verdict":"approve","summary":"Looks good."}';
const fallback = "Fallback assistant message";

function renderResult(fields: Record<string, JsonValue>) {
  const event = (seq: number, event: AgUiEvent): WireThreadEvent => ({
    seq, thread_id: "t", run_id: "r", ts: "2026-12-13T00:00:00Z", event,
  });
  const messageId = "crew-bot-fallback";
  const initial = applyEvents("t", emptyLog, [event(1, {
    type: "CUSTOM", name: "crew.bot_result",
    value: {
      messageId, taskId: "task1", botId: "review", role: "reviewer", botName: "Reviewer",
      status: "Done", summary: rawReview, ...fields,
    },
  })]);
  const log = applyEvents("t", initial, [
    event(2, {type: "TEXT_MESSAGE_START", messageId, role: "assistant"}),
    event(3, {type: "TEXT_MESSAGE_CONTENT", messageId, delta: fallback}),
    event(4, {type: "TEXT_MESSAGE_END", messageId}),
  ]);
  expect(log.items).toHaveLength(1);
  const result = log.items[0];
  if (result?.kind !== "bot_result") throw new Error("Missing projected result.");
  render(<BotResultRow item={result} />);
  expect(screen.queryByText(fallback)).toBeNull();
  return {result, entry: log.timeline[0]};
}

describe("Team review in the projected bot result", () => {
  it.each([false, true])("retains the failed reviewer gate with required=%s", (reviewRequired) => {
    const { result } = renderResult({ status: "Failed", reviewRequired, reviewerBotId: "/private/token" });
    expect(screen.getByRole("status", { name: reviewRequired ? "Review required" : "Unverified" })).toBeVisible();
    expect(result.summary).toBeNull();
    expect(document.body.textContent).not.toMatch(/private|approve/);
  });

  it("keeps a completed builder summary alongside the independent review requirement", () => {
    const {entry} = renderResult({
      botId: "build", botName: "Builder", role: "builder", summary: "Updated the project setting.",
      reviewRequired: true, reviewerBotId: "qa",
    });
    expect(screen.getByText("Done")).toBeVisible();
    expect(screen.getByText("Updated the project setting.")).toBeVisible();
    expect(screen.getByRole("status", {name: "Review required"})).toHaveTextContent("Independent review by @qa before closing.");
    expect(entry?.tone).toBe("attention");
  });

  it("shows the unverified warning even for Done, without making the raw approval primary", async () => {
    const warning = "No independent reviewer available. Work remains unverified.";
    const {result, entry} = renderResult({
      reviewWarning: warning, reviewRequired: true, reviewDecision: "Independent review approved.",
    });
    expect(result.summary).toBe(rawReview);
    expect(screen.getByText("Done")).toBeVisible();
    expect(screen.getByRole("status", {name: "Unverified"})).toHaveTextContent(warning);
    expect(screen.queryByText("Independent review approved.")).toBeNull();
    expect(entry).toMatchObject({detail: warning, tone: "attention"});
    expect(screen.getByText(rawReview)).not.toBeVisible();
    await userEvent.click(screen.getByText("Original summary"));
    expect(screen.getByText(rawReview)).toBeVisible();
  });

  it("surfaces unverified failure even without a separate run error", () => {
    const warning = "IndependentReviewGate: unverified. The checkout verification timed out.";
    const {entry} = renderResult({reviewWarning: warning, reviewRequired: true, status: "Failed"});
    expect(screen.getByText("Failed")).toBeVisible();
    expect(screen.getByRole("status", {name: "Unverified"})).toHaveTextContent(warning);
    expect(screen.queryByText(rawReview)).toBeNull();
    expect(entry).toMatchObject({detail: warning, tone: "error"});
  });

  it.each(["Changes requested. Add a test.", "Independent review approved. All keyed checks passed."])(
    "uses the service decision as the visible result: %s", (reviewDecision) => {
      const {result, entry} = renderResult({reviewDecision});
      expect(result.summary).toBe(rawReview);
      expect(screen.getByText(reviewDecision)).toBeVisible();
      expect(screen.getByText(rawReview)).not.toBeVisible();
      expect(entry?.detail).toBe(reviewDecision);
    },
  );

  it("ignores malformed review fields and never promotes a JSON verdict or unknown status", () => {
    const {result} = renderResult({
      status: "unknown", reviewRequired: "true", reviewWarning: [], reviewerBotId: 123,
      reviewDecision: "Independent review approved.",
    });
    expect(result).toMatchObject({reviewRequired: false, reviewWarning: null, reviewerBotId: null, reviewDecision: null});
    expect(screen.getByRole("status", {name: "Unverified"})).toBeVisible();
    expect(screen.queryByText("Independent review approved.")).toBeNull();
    expect(screen.getByText(rawReview)).not.toBeVisible();
  });

  it("keeps the review warning separate without repeating provider content", () => {
    const warning = "Unverified. Review [the result](https://example.org) separately.";
    renderResult({status: "Failed", role: "builder", summary: null, error: "Build interrupted.", reviewWarning: warning});
    expect(screen.getByRole("alert")).toHaveTextContent("The worker couldn’t finish this task.");
    expect(screen.getByRole("status", {name: "Unverified"})).toHaveTextContent("No verified review decision was recorded.");
    expect(screen.queryByText(warning)).toBeNull();
    expect(screen.queryByRole("link")).toBeNull();
  });
});
const parentThread: Thread = {
  id: "t", project_id: "p1", title: "Crew", engine: "claude", model: null, cwd: "/repo",
  worktree: null, skill_profile: null, scratch: false, active_run: null, last_run_state: null,
  created_at: "2026-12-16T09:00:00Z", updated_at: "2026-12-16T10:00:00Z",
};

function liveBot(botId: string, overrides: Partial<DelegatedBotSummary> = {}): DelegatedBotSummary {
  return {
    thread_id: "t", bot_id: botId, bot_name: botId, role: "builder", face_shape: "squircle",
    face_color: "blue", state: "dormant", status_label: "Done", queue_depth: 0, ...overrides,
  };
}

function projectedResult(fields: Record<string, JsonValue>, runId: string | null = null, threadId = "t") {
  const event = (seq: number, event: AgUiEvent): WireThreadEvent => ({
    seq, thread_id: threadId, run_id: runId, ts: "2026-12-13T10:41:00Z", event,
  });
  const initial = applyEvents("t", emptyLog, [event(1, {
    type: "CUSTOM", name: "crew.bot_result",
    value: {
      messageId: "crew-bot-fallback", taskId: "task1", botId: "U2", role: "builder", botName: "U2",
      status: "Done", summary: "The keyboard check passes after the dialog fix. The trace is attached.", ...fields,
    },
  })]);
  const log = applyEvents("t", initial, [event(2, { type: "TEXT_MESSAGE_START", messageId: "crew-bot-fallback", role: "assistant" })]);
  const result = log.items[0];
  if (result?.kind !== "bot_result") throw new Error("Missing projected result.");
  return result;
}

function renderQuotable(
  fields: Record<string, JsonValue>,
  options: { bots: DelegatedBotSummary[]; chosenBot?: CrewQuoteContextValue["chosenBot"] },
) {
  const result = projectedResult(fields);
  const value: CrewQuoteContextValue = {
    threadId: "t", projectId: "p1", bots: options.bots,
    chosenBot: options.chosenBot ?? null, openBotTab: vi.fn(),
  };
  render(
    <TimelineThread value="t">
      <CrewQuoteContext.Provider value={value}>
        <BotResultRow item={result} />
      </CrewQuoteContext.Provider>
    </TimelineThread>,
  );
  return { result, value };
}

describe("Quote to {bot} from a bot result in the Chief transcript", () => {
  const fetchSpy = vi.fn();
  beforeEach(() => {
    clearDirectStoreForTest();
    useComposerChips.setState({ chips: {} });
    useUi.setState({ panelOpen: true, panelTab: "bot:U2", drafts: { t: "Chief draft stays" } });
    useWorkspace.setState({ threads: { t: parentThread }, missingThreads: {} });
    fetchSpy.mockReset();
    vi.stubGlobal("fetch", fetchSpy);
  });
  afterEach(() => {
    vi.unstubAllGlobals();
    clearDirectStoreForTest();
  });

  it.each([
    ["This engine is not signed in. Run a command.", "The worker couldn’t finish this task."],
    ["Could not reach the model provider: Bearer private", "The worker couldn’t finish this task."],
    ["We couldn’t confirm whether the task stopped. Check the task’s state before trying again.", "The change hasn’t been confirmed."],
    ["Couldn’t refresh the worker’s status.", "Couldn’t refresh the worker’s status."],
    ["The crew has spent its turn budget, so no new task can start.", "Review it in Settings › Crew & Bots › Advanced."],
    ["<a href='/private'>Retry</a>", "The worker couldn’t finish this task."],
  ])("keeps %s out of failed result actions", (error, cause) => {
    const { result } = renderQuotable({ status: "Failed", error, summary: "Retry private command" }, { bots: [] });
    expect(screen.getByRole("alert")).toHaveTextContent(cause);
    expect(result.summary).toBeNull();
    expect(result.error).not.toContain("private");
    expect(screen.getByText("Session unavailable.")).toBeVisible();
    expect(screen.queryByRole("button")).toBeNull();
    expect(fetchSpy).not.toHaveBeenCalled();
  });

  it.each(["403 clears roster", "new attempt", "close", "close tab", "switch chat", "switch bot"])("retires the failed session on %s", async (reason) => {
    const item = projectedResult({ status: "Failed", workerThreadId: "worker", worktree: "/private" });
    const bot = liveBot("U2", { attempt_id: "task1", worker_thread_id: "worker", worktree: "safe" });
    const next = projectedResult({ status: "Failed", botId: "U3", taskId: "task2", workerThreadId: "other" });
    function View({ bots }: { bots: DelegatedBotSummary[] }) {
      useThreadBotPanelTabs({ threadId: "t", thread: parentThread, bots, onRefreshThread: async () => {} });
      return <TimelineThread value="t">
        <CrewQuoteContext.Provider value={{ threadId: "t", projectId: "p1", chosenBot: null, openBotTab: vi.fn(), bots }}>
          <BotResultRow item={item} />
          {reason === "switch bot" && <BotResultRow item={next} />}
        </CrewQuoteContext.Provider>
      </TimelineThread>;
    }
    const { rerender } = render(<View bots={[bot, liveBot("U3", { attempt_id: "task2", worker_thread_id: "other" })]} />);
    const trigger = screen.getAllByRole("button", { name: "Open session" })[0]!;
    await userEvent.click(trigger);
    expect(useBotSessionFocus.getState().focused?.worktree).toBe("safe");
    expect(useUi.getState().panelTabOrder).toContain("bot:U2");
    trigger.blur();
    if (reason === "switch bot") {
      await userEvent.click(screen.getAllByRole("button", { name: "Open session" })[1]!);
      expect(useUi.getState().panelTabOrder).not.toContain("bot:U2");
      expect(useUi.getState().panelTab).toBe("bot:U3");
      rerender(<View bots={[]} />);
    } else if (reason === "switch chat") {
      const key = useUi.getState().layoutKey;
      act(() => useUi.getState().setLayoutKey("unrelated"));
      act(() => useUi.getState().setLayoutKey(key));
    } else if (reason === "close") act(() => useUi.getState().closePanel());
    else if (reason === "close tab") act(() => {
      useUi.getState().closePanelTab("bot:U2");
      useUi.getState().reopenLastClosedPanelTab();
    });
    else rerender(<View bots={reason === "new attempt" ? [{ ...bot, attempt_id: "new" }] : []} />);
    expect(useUi.getState().panelTabOrder).not.toContain("bot:U2");
    expect(useBotSessionFocus.getState().focused).toBeNull();
    if (!reason.startsWith("switch")) expect(reason.startsWith("close") ? trigger : screen.getByRole("article")).toHaveFocus();
    act(() => { useUi.getState().reopenLastClosedPanelTab(); });
    expect(useUi.getState().panelTabOrder).not.toContain("bot:U2");
    expect(useUi.getState().panelTabOrder).not.toContain("bot:U3");
    expect(useUi.getState().drafts.t).toBe("Chief draft stays");
  });

  it("ignores a claimed recovery from an engine run, unknown hint or legacy tool error", () => {
    const fields = { status: "Failed", workerThreadId: "worker", parentThreadId: "t",
      error: "Read-only Crew bot cannot invoke tool 'private'." };
    for (const item of [
      projectedResult({ ...fields, recovery: "tool_denied" }, "engine-run"),
      projectedResult({ ...fields, recovery: "unknown" }),
      projectedResult({ ...fields, recovery: "tool_denied" }, null, "wrong-thread"),
      projectedResult({ ...fields, recovery: "tool_denied", parentThreadId: "original-parent" }),
      projectedResult({ ...fields, recovery: "tool_denied", parentThreadId: null }),
      projectedResult(fields),
      projectedResult({ ...fields, workerThreadId: null, recovery: "tool_denied" }),
    ]) {
      expect(item.error).toBe("The worker couldn’t finish this task.");
    }
  });

  it("opens details only for the current attempt and retires them on lost access", async () => {
    const user = userEvent.setup();
    const item = projectedResult({ status: "Failed", workerThreadId: "worker",
      recovery: "tool_denied", parentThreadId: "t", error: "Read-only Crew bot cannot invoke tool '/Users/demo/" + "folder/".repeat(80) + "Bearer private'." });
    const view = (changes: Partial<DelegatedBotSummary>) => (
      <TimelineThread value="t">
        <CrewQuoteContext.Provider value={{ threadId: "t", projectId: "p1", chosenBot: null, openBotTab: vi.fn(),
          bots: [liveBot("U2", { attempt_id: "task1", worker_thread_id: "worker", ...changes })] }}>
          <BotResultRow item={item} />
        </CrewQuoteContext.Provider>
      </TimelineThread>
    );
    const { rerender } = render(view({}));
    expect(screen.getByRole("button", {name:"Open session"})).toBeVisible();
    expect(screen.getByRole("alert")).toHaveTextContent("A tool request was denied.");
    const details = screen.getByText("Details");
    details.focus();
    await user.click(details);
    expect(details).toHaveFocus();
    expect(screen.getByText("Open the session to check which action was blocked.")).toBeVisible();
    expect(screen.getByRole("article").textContent).not.toMatch(/private|Bearer|Users/);
    for (const change of [{ attempt_id: "other" }, { worker_thread_id: "other" }, { state: "retired" as const }]) {
      rerender(view(change));
      expect(screen.queryByRole("button")).toBeNull();
      expect(screen.queryByText("Details")).toBeNull();
      rerender(view({}));
      expect(screen.getByText("Details").parentElement).not.toHaveAttribute("open");
    }
    expect(fetchSpy).not.toHaveBeenCalled();
  });

  it("opens/focuses that bot's pane and quotes only that bot's own direct draft, preserving text and the Chief draft", async () => {
    const user = userEvent.setup();
    const existingDraftKey = "p1|t|direct|U2|worker-1|task-1";
    const u3DraftKey = "p1|t|direct|U3|worker-3|task-3";
    setDirectDraft(existingDraftKey, "Existing typed text stays");
    setDirectDraft(u3DraftKey, "U3 text stays");
    useComposerChips.setState({ chips: { t: [{ id: "c1", kind: "citation", threadId: "t", text: "Chief citation stays" }] } });
    useUi.setState({ panelOpen: false, panelTab: null, drafts: { t: "Chief draft stays" } });
    renderQuotable({}, { bots: [liveBot("U2"), liveBot("U3")] });

    const quoteButton = screen.getByRole("button", { name: "Quote to U2" });
    expect(quoteButton).toBeVisible();
    await user.click(quoteButton);

    const key = directQuoteKey({ projectId: "p1", parentThreadId: "t", recipient: "direct", botId: "U2" });
    const quote = getDirectQuote(key);
    expect(quote).toMatchObject({
      authorId: "U2", authorName: "U2", authorRole: "Builder", at: "2026-12-13T10:41:00Z",
      text: "The keyboard check passes after the dialog fix. The trace is attached.",
    });
    expect(getDirectQuote(directQuoteKey({ projectId: "p1", parentThreadId: "t", recipient: "direct", botId: "U3" }))).toBeNull();
    expect(getDirectDraft(existingDraftKey)).toBe("Existing typed text stays");
    expect(getDirectDraft(u3DraftKey)).toBe("U3 text stays");
    expect(useUi.getState().panelOpen).toBe(true);
    expect(useUi.getState().panelTab).toBe("bot:U2");
    expect(useUi.getState().drafts.t).toBe("Chief draft stays");
    expect(useComposerChips.getState().chips.t).toEqual([
      { id: "c1", kind: "citation", threadId: "t", text: "Chief citation stays" },
    ]);
    expect(fetchSpy).not.toHaveBeenCalled();
  });

  it("uses the reply's visible result and timestamp for the quote chip", async () => {
    const user = userEvent.setup();
    renderQuotable({ summary: "The keyboard check passes after the dialog fix." }, { bots: [liveBot("U2")] });
    await user.click(screen.getByRole("button", { name: "Quote to U2" }));
    const quote = getDirectQuote(directQuoteKey({ projectId: "p1", parentThreadId: "t", recipient: "direct", botId: "U2" }));
    expect(quote?.text).toBe("The keyboard check passes after the dialog fix.");
    expect(quoteChipHeader(quote!)).toContain("U2 · Builder · ");
  });

  it.each([
    ["missing from the conversation", [liveBot("U2")]],
    ["retired and read-only", [liveBot("U2"), liveBot("U4", { state: "retired" })]],
  ])("refuses honestly when U4 is %s: no pane opens, nothing is inserted, drafts stay", async (_label, bots) => {
    const user = userEvent.setup();
    setDirectDraft("p1|t|direct|U4|worker-4|task-4", "U4 draft stays");
    useUi.setState({ panelOpen: true, panelTab: "bot:U2", drafts: { t: "Chief draft stays" } });
    renderQuotable({ botId: "U4", botName: "U4", summary: "U4's reply text." }, { bots });
    await user.click(screen.getByRole("button", { name: "Quote to U4" }));
    expect(screen.getByRole("alert")).toHaveTextContent(
      "Couldn’t quote to U4: this bot isn’t available in this conversation. Your draft was not changed.",
    );
    expect(getDirectQuote(directQuoteKey({ projectId: "p1", parentThreadId: "t", recipient: "direct", botId: "U4" }))).toBeNull();
    expect(getDirectDraft("p1|t|direct|U4|worker-4|task-4")).toBe("U4 draft stays");
    expect(useUi.getState().panelTab).toBe("bot:U2");
    expect(useUi.getState().drafts.t).toBe("Chief draft stays");
    expect(fetchSpy).not.toHaveBeenCalled();
  });
});

describe("BotResultRow summary truncation (#4525)", () => {
  it("renders short summaries unchanged, including valid leading bold Markdown", () => {
    const short = "**Summary:** Updated the project setting and verified all checks pass.";
    expect(splitLeadSummary(short)).toEqual({ lead: short, isLong: false, lines: 1 });

    renderResult({ botId: "build", botName: "Builder", role: "builder", summary: short });
    expect(screen.getByText("Summary:")).toBeVisible();
    expect(screen.getByText(/Updated the project setting/)).toBeVisible();
    expect(screen.queryByText("Full summary")).toBeNull();
  });

  it("never cuts mid-word on a long paragraph", () => {
    const prefix = "Checked the sidebar navigation and confirmed the footer back button behavior across every workspace view and narrow viewport layout. ";
    const longParagraph = `${prefix}We also verified that the active thread state stays intact while updating the layout configuration across multiple nested panels and routes.`;
    expect(longParagraph.length).toBeGreaterThan(240);

    const { lead, isLong } = splitLeadSummary(longParagraph);
    expect(isLong).toBe(true);
    expect(lead.endsWith("…")).toBe(true);
    expect(lead).not.toMatch(/upda…$/);
    // The final word before the ellipsis must match a complete word from the source paragraph.
    const withoutEllipsis = lead.slice(0, -1);
    expect(longParagraph.startsWith(withoutEllipsis)).toBe(true);
    const nextChar = longParagraph[withoutEllipsis.length];
    expect(nextChar === undefined || /[\s(,:;\-–—]/.test(nextChar)).toBe(true);
  });

  it("backs up cleanly before inline code, bold, markdown links, nested links, and parenthetical citations", () => {
    const parenPad = "Reviewed the thread transcript layout and verified all assertions pass cleanly across the main crew timeline, composer lane, responsive breakpoints, and sidebar controls before checking the final citation ";
    // Verify index 240 lands strictly inside the parenthetical inline-code citation.
    const withParenCode = `${parenPad}(\`web/src/features/thread/crew/BotResultRow.tsx:137-155\`) and the follow-up diff in \`StoppedRunCard.tsx:270-277\` with full coverage.`;
    expect(parenPad.length).toBeGreaterThan(175);
    expect(parenPad.length).toBeLessThan(235);
    expect(withParenCode.slice(0, 240)).toContain("(`web/src/");
    expect(withParenCode.slice(0, 240)).not.toContain("137-155`)");

    const parenResult = splitLeadSummary(withParenCode);
    expect(parenResult.isLong).toBe(true);
    expect(parenResult.lead.endsWith("…")).toBe(true);
    expect(parenResult.lead).not.toContain("(`web/src/");
    expect(parenResult.lead).not.toContain("(:137");
    expect((parenResult.lead.match(/`/g) ?? []).length % 2).toBe(0);
    expect((parenResult.lead.match(/\(/g) ?? []).length).toBe((parenResult.lead.match(/\)/g) ?? []).length);

    const boldPad = "Checked the rendered markdown output across all bot cards and verified spacing, borders, focus rings, and wrapping in light and dark themes across narrow viewports. The remaining polish item is ";
    const withBold = `${boldPad}**updating the stopped run card width and collapsible details** so it aligns cleanly with the centered composer.`;
    expect(withBold.slice(0, 240)).toContain("**updating");
    expect(withBold.slice(0, 240)).not.toContain("details**");
    const boldResult = splitLeadSummary(withBold);
    expect(boldResult.isLong).toBe(true);
    expect(boldResult.lead).not.toContain("**updating");
    expect((boldResult.lead.match(/\*\*/g) ?? []).length % 2).toBe(0);

    const linkPad = "Checked the rendered markdown output across all bot cards and verified spacing, borders, focus rings, and wrapping in light and dark themes across narrow viewports. Reference details live in ";
    const withLink = `${linkPad}[see [1] the continuity design document](https://example.com/docs/continuity/stopped-run-card-layout) for follow-up review.`;
    expect(withLink.slice(0, 240)).toContain("[see [1]");
    expect(withLink.slice(0, 240)).not.toContain("card-layout)");
    const linkResult = splitLeadSummary(withLink);
    expect(linkResult.isLong).toBe(true);
    expect(linkResult.lead).not.toContain("[see [1]");
    expect(linkResult.lead).not.toContain("https://example.com");

    // Verify rendered Markdown in BotResultRow has no raw `**` or unclosed code tokens.
    const { container } = render(
      <BotResultRow
        item={projectedResult({
          botId: "build",
          botName: "Builder",
          role: "builder",
          summary: withBold,
        })}
      />,
    );
    const leadEl = container.querySelector(".crew-rlead");
    expect(leadEl?.textContent).not.toContain("**");
    expect(leadEl?.textContent?.endsWith("…")).toBe(true);
  });

  it("strips orphaned leading broken Markdown fragments without corrupting valid Markdown or code fences", () => {
    expect(splitLeadSummary("** Next step is to run the suite.").lead).toBe("Next step is to run the suite.");
    expect(splitLeadSummary("): Next step is to run the suite.").lead).toBe("Next step is to run the suite.");
    expect(splitLeadSummary("` was left behind.").lead).toBe("was left behind.");
    expect(splitLeadSummary("**Bold heading:** Next step is to run the suite.").lead).toBe(
      "**Bold heading:** Next step is to run the suite.",
    );
    expect(splitLeadSummary("` foo ` stays intact.").lead).toBe("` foo ` stays intact.");
    const bareFence = "```\nnpm test\n```";
    expect(splitLeadSummary(bareFence)).toEqual({ lead: bareFence, isLong: false, lines: 3 });
  });

  it("does not split UTF-16 surrogate pairs on unbroken fallback truncation", () => {
    // 119 ASCII chars + 70 rocket emojis (each 2 UTF-16 code units) => index 240 lands between high & low surrogate.
    const unbroken = `${"a".repeat(119)}${"🚀".repeat(70)}`;
    const { lead, isLong } = splitLeadSummary(unbroken);
    expect(isLong).toBe(true);
    expect(lead.endsWith("…")).toBe(true);
    const body = lead.slice(0, -1);
    const lastCode = body.charCodeAt(body.length - 1);
    expect(lastCode < 0xd800 || lastCode > 0xdbff).toBe(true);
  });
});
