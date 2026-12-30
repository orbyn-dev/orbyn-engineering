import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { App } from "../../../../app/App";
import { forgetKept, writeKept } from "../../../../lib/keptData";
import { needsApi } from "../../needsyou/api";
import { renderPreviewFrame } from "../../shared/test-support";
import { Act, UNAVAILABLE_REASON } from "./Parts";
import { BatchReview } from "./Batch";
import { mergeQueueOf } from "./liveMergeQueue";
import { MergeQueueList } from "./MergeQueue";
import { MergeQueueView } from "./MergeQueueView";
import { ReviewItem } from "./ReviewItem";
import { ReviewQueue, queueCounts } from "./ReviewQueue";
import { placeRiskPopover } from "./Risk";
import { batch, queue, queueOverdue, queueReverted } from "./sampleQueue";
import { mergeItem, mergeItemWithDependents } from "./sampleMerge";

const route = renderPreviewFrame;

describe("Review queue", () => {
  it("counts add up: the tab count is the sum of the items, with a batch counted by its members", async () => {
    expect(queueCounts(queue)).toMatchObject({ "to-review": 7, high: 1, overdue: 0, reverted: 1 });
    await route("review-queue");
    expect(screen.getByRole("tab", { name: "Review · 7" })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "Review queue · 7" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "To review 7" })).toHaveAttribute("aria-pressed", "true");
  });

  it("the filters narrow the list, and a filter with nothing in it is disabled", async () => {
    await route("review-queue");
    expect(screen.getByRole("button", { name: "Overdue 0" })).toBeDisabled();
    await userEvent.click(screen.getByRole("button", { name: "High 1" }));
    const list = screen.getByRole("list", { name: "Merges to review" });
    expect(within(list).getAllByRole("listitem")).toHaveLength(1);
    expect(within(list).getByText("Rotate the signing key")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "To review 7" }));
    expect(within(list).getAllByRole("listitem")).toHaveLength(4);
  });

  it("a reverted merge stays in the list, dimmed, with a link to the revert, and is not counted as waiting", () => {
    render(<ReviewQueue data={queueReverted} onOpen={vi.fn()} />);
    const card = screen.getByRole("article", { name: /Rename the legacy returnTo helper/ });
    expect(within(card).getByText("Reverted automatically · the fix brief is queued")).toBeInTheDocument();
    expect(within(card).queryByRole("button", { name: /^Revert:/ })).toBeNull();
    expect(within(card).getByRole("button", { name: "Open the revert: Rename the legacy returnTo helper" })).toBeDisabled();
  });

  it("an overdue item is amber, says how late, and is a reminder with no block on its actions", () => {
    render(<ReviewQueue data={queueOverdue} onOpen={vi.fn()} />);
    expect(screen.getByRole("alert")).toHaveTextContent("1 review is overdue.");
    const card = screen.getByRole("article", { name: /Move session helpers/ });
    expect(within(card).getByText("Review overdue")).toBeInTheDocument();
    expect(within(card).getByRole("button", { name: "Comment: Move session helpers to auth/session.ts" })).toBeEnabled();
  });

  it("Comment and Revert on a card open the item with that dialog; nothing is sent from the card", async () => {
    const open = vi.fn();
    render(<ReviewQueue data={queue} onOpen={open} />);
    const card = screen.getByRole("article", { name: /Use next in the auth redirect/ });
    await userEvent.click(within(card).getByRole("button", { name: "Revert: Use next in the auth redirect" }));
    expect(open).toHaveBeenCalledWith(expect.objectContaining({ id: "redirect-impl" }), "revert");
    await userEvent.click(within(card).getByRole("button", { name: "Comment: Use next in the auth redirect" }));
    expect(open).toHaveBeenLastCalledWith(expect.objectContaining({ id: "redirect-impl" }), "comment");
  });

  it("Looks good acts only through the handler it was given", async () => {
    const good = vi.fn();
    render(<ReviewQueue data={queue} onOpen={vi.fn()} onLooksGood={good} />);
    const card = screen.getByRole("article", { name: /Use next in the auth redirect/ });
    await userEvent.click(within(card).getByRole("button", { name: "Looks good: Use next in the auth redirect" }));
    expect(good).toHaveBeenCalledWith(expect.objectContaining({ id: "redirect-impl" }));
  });
});

describe("a guarded action", () => {
  it("with no handler is disabled and carries the reason; with one it runs", async () => {
    const run = vi.fn();
    const { rerender } = render(<Act label="Go" />);
    const off = screen.getByRole("button", { name: "Go" });
    expect(off).toBeDisabled();
    expect(off).toHaveAttribute("aria-description", UNAVAILABLE_REASON);
    rerender(<Act label="Go" onAct={run} />);
    await userEvent.click(screen.getByRole("button", { name: "Go" }));
    expect(run).toHaveBeenCalledTimes(1);
  });
});

describe("opened merge", () => {
  it("Revert asks first: the handler runs only from the dialog's confirm, never from the Revert button", async () => {
    const revert = vi.fn();
    render(<ReviewItem item={mergeItem} actions={{ revert }} />);
    await userEvent.click(screen.getByRole("button", { name: "Revert" }));
    expect(revert).not.toHaveBeenCalled();
    const dialog = screen.getByRole("dialog", { name: "Revert this merge" });
    expect(within(dialog).getByText(/Main isn’t changed until the revert passes its checks/)).toBeInTheDocument();
    await userEvent.click(within(dialog).getByRole("button", { name: "Open the revert" }));
    expect(revert).toHaveBeenCalledWith("It breaks the legacy login link.", false);
  });

  it("Cancel and Escape leave without acting", async () => {
    const revert = vi.fn();
    render(<ReviewItem item={mergeItem} actions={{ revert }} />);
    await userEvent.click(screen.getByRole("button", { name: "Revert" }));
    await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Revert" }));
    fireEvent(screen.getByRole("dialog"), new Event("cancel", { cancelable: true }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(revert).not.toHaveBeenCalled();
  });

  it("with later merges on top it lists them and asks, offering one alone or both together", async () => {
    const revert = vi.fn();
    render(<ReviewItem item={mergeItemWithDependents} initialDialog="revert" actions={{ revert }} />);
    const dialog = screen.getByRole("dialog", { name: "Another merge depends on this one" });
    expect(within(dialog).getByText(/f1a0c63 · Add a rate limit to the login route/)).toBeInTheDocument();
    await userEvent.click(within(dialog).getByRole("button", { name: "Revert both together" }));
    expect(revert).toHaveBeenCalledWith("It breaks the legacy login link.", true);
  });

  it("Comment sends the text as a fix brief only on confirm", async () => {
    const sendBrief = vi.fn();
    render(<ReviewItem item={mergeItem} actions={{ sendBrief }} />);
    await userEvent.click(screen.getByRole("button", { name: "Comment" }));
    const field = screen.getByLabelText("What should change?");
    await userEvent.clear(field);
    await userEvent.type(field, "Reject backslashes.");
    expect(sendBrief).not.toHaveBeenCalled();
    await userEvent.click(screen.getByRole("button", { name: "Send as a fix brief" }));
    expect(sendBrief).toHaveBeenCalledWith("Reject backslashes.");
  });

  it("not verified is always on the page", () => {
    render(<ReviewItem item={mergeItem} />);
    expect(screen.getByRole("region", { name: "Not verified" })).toHaveTextContent("Safari and Firefox behaviour");
  });
});

describe("batch review", () => {
  it("unticking a row takes it out of the count, and Untick all empties the batch", async () => {
    render(<BatchReview data={batch} />);
    expect(screen.getByRole("button", { name: "Looks good for 12" })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("checkbox", { name: /Update the login docs/ }));
    expect(screen.getByRole("button", { name: "Looks good for 11" })).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Untick all" }));
    expect(screen.getByRole("button", { name: "Looks good for 6" })).toBeInTheDocument();
    expect(screen.getAllByRole("checkbox").every((box) => !(box as HTMLInputElement).checked)).toBe(true);
  });
});

describe("keyboard and roles", () => {
  it("the tool tabs are a tablist and move between the Autopilot views", async () => {
    await route("review-queue");
    const tabs = screen.getByRole("tablist", { name: "Autopilot views" });
    expect(within(tabs).getByRole("tab", { selected: true })).toHaveTextContent("Review queue · 7");
    await userEvent.click(within(tabs).getByRole("tab", { name: "Merge queue · 3" }));
    expect(window.location.hash).toBe("#/preview/crew/mergequeue-main");
    const next = await screen.findByRole("tablist", { name: "Autopilot views" });
    await userEvent.click(within(next).getByRole("tab", { name: "Digest" }));
    expect(window.location.hash).toBe("#/preview/crew/digest-daily");
  });

  it("the tier popover opens from its chip and closes on Escape, returning focus to the chip", async () => {
    await route("risk-popover");
    const chip = screen.getByRole("button", { name: "Medium" });
    expect(chip).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByRole("dialog", { name: "Why Medium" })).toBeInTheDocument();
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(chip).toHaveFocus();
    await userEvent.keyboard("{Enter}");
    expect(screen.getByRole("dialog", { name: "Why Medium" })).toBeInTheDocument();
  });

  it("a working row announces that it is working", async () => {
    await route("mergequeue-main");
    expect(screen.getByRole("img", { name: "Working" })).toBeInTheDocument();
  });

  it("the Review screen opens the item from a card title, and the item goes back to the queue", async () => {
    await route("review-queue");
    await userEvent.click(screen.getByRole("button", { name: "Use next in the auth redirect" }));
    expect(window.location.hash).toBe("#/preview/crew/review-item");
    await act(async () => {});
    await userEvent.click(await screen.findByRole("button", { name: "Review queue" }));
    expect(window.location.hash).toBe("#/preview/crew/review-queue");
  });

  it("UX-565: opening the 4-change batch or reverted returnTo helper opens its matching sample instead of the auth redirect", async () => {
    const first = await route("review-queue");
    await userEvent.click(screen.getByRole("button", { name: /Open the 4:/ }));
    expect(window.location.hash).toBe("#/preview/crew/review-batch?entry=low-batch");
    expect(await screen.findByText("Batch review · 4 low-risk changes")).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Use next in the auth redirect" })).toBeNull();
    first.unmount();

    const second = await route("review-reverted");
    await userEvent.click(screen.getByRole("button", { name: "Rename the legacy returnTo helper" }));
    expect(window.location.hash).toBe("#/preview/crew/review-item?entry=returnto-rename");
    expect(await screen.findByRole("region", { name: "Rename the legacy returnTo helper" })).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Use next in the auth redirect" })).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Comment" }));
    const commentDialog = screen.getByRole("dialog", { name: "Comment on this merge" });
    expect(commentDialog).toHaveTextContent(/returnTo/);
    expect(commentDialog).not.toHaveTextContent(/auth\/redirect\.ts/);
    second.unmount();
  });

  it("UX-567: clamps Why Medium risk popover inside 390px and 200% visualViewport zoom and re-measures after wrap", async () => {
    const placed = placeRiskPopover({ left: 255, top: 80, bottom: 98 }, { width: 390, height: 844 }, { width: 350, height: 220 });
    expect(placed.left).toBe(32);
    expect(placed.left + 350).toBeLessThanOrEqual(382);
    expect(placed.maxWidth).toBe(374);
    expect(placed.top).toBe(104);

    const flipped = placeRiskPopover({ left: 255, top: 760, bottom: 778 }, { width: 390, height: 844 }, { width: 350, height: 220 });
    expect(flipped.top).toBe(534);

    const vvListeners = new Map<string, Set<EventListener>>();
    const vv = {
      offsetLeft: 134, offsetTop: 0, width: 195, height: 422, scale: 2,
      addEventListener: vi.fn((t: string, fn: EventListener) => { vvListeners.set(t, (vvListeners.get(t) ?? new Set()).add(fn)); }),
      removeEventListener: vi.fn((t: string, fn: EventListener) => { vvListeners.get(t)?.delete(fn); }),
    };
    const origVV = Object.getOwnPropertyDescriptor(window, "visualViewport");
    const origW = Object.getOwnPropertyDescriptor(window, "innerWidth");
    const origH = Object.getOwnPropertyDescriptor(window, "innerHeight");
    Object.defineProperty(window, "innerWidth", { configurable: true, value: 390 });
    Object.defineProperty(window, "innerHeight", { configurable: true, value: 844 });
    Object.defineProperty(window, "visualViewport", { configurable: true, value: vv });
    try {
      await route("risk-popover");
      const chip = screen.getByRole("button", { name: "Medium" });
      vi.spyOn(chip, "getBoundingClientRect").mockReturnValue({ left: 255, right: 315, top: 320, bottom: 338, width: 60, height: 18, x: 255, y: 320, toJSON: () => ({}) });
      await userEvent.keyboard("{Escape}");
      expect(chip).toHaveFocus();
      await userEvent.keyboard("{Enter}");
      const dialog = screen.getByRole("dialog", { name: "Why Medium" });
      expect(dialog.style.maxWidth).toBe("179px");
      expect(Number.parseFloat(dialog.style.left)).toBe(142);

      // Re-measures taller post-wrap height after maxWidth narrows on visualViewport resize.
      Object.defineProperty(dialog, "offsetWidth", { configurable: true, get: () => Number.parseFloat(dialog.style.maxWidth) || 380 });
      Object.defineProperty(dialog, "offsetHeight", { configurable: true, get: () => (Number.parseFloat(dialog.style.maxWidth) <= 150 ? 220 : 100) });
      vv.offsetLeft = 100; vv.width = 160; vv.height = 422;
      act(() => { for (const fn of vvListeners.get("resize") ?? []) fn(new Event("resize")); });
      expect(dialog.style.maxWidth).toBe("144px");
      expect(Number.parseFloat(dialog.style.left)).toBe(108);
      expect(Number.parseFloat(dialog.style.top)).toBe(94);
    } finally {
      if (origVV) Object.defineProperty(window, "visualViewport", origVV);
      else delete (window as { visualViewport?: unknown }).visualViewport;
      if (origW) Object.defineProperty(window, "innerWidth", origW);
      if (origH) Object.defineProperty(window, "innerHeight", origH);
    }
  });

  it("keeps .crew-seg, .crew-tabs, and .crew-tool horizontally scrollable without narrow-viewport overflow or focus-ring clipping", async () => {
    const view = await route("review-queue");
    try {
      const pageTabs = view.container.querySelector(".crew-tabs > .crew-seg");
      const toolTabs = view.container.querySelector(".crew-tool > .crew-seg");
      expect(pageTabs).not.toBeNull();
      expect(toolTabs).not.toBeNull();
      expect(within(pageTabs as HTMLElement).getByRole("tab", { name: "Report" })).toBeInTheDocument();
      expect(within(toolTabs as HTMLElement).getByRole("tab", { name: "Background" })).toBeInTheDocument();
    } finally {
      view.unmount();
    }

    const css = readFileSync(join(__dirname, "review.css"), "utf8");
    const segRule = /\.crew-seg\s*\{([^}]*)\}/.exec(css)?.[1] ?? "";
    expect(segRule).toMatch(/min-width:\s*0;/);
    expect(segRule).toMatch(/max-width:\s*100%;/);
    expect(segRule).toMatch(/overflow-x:\s*auto;/);
    expect(segRule).toMatch(/scrollbar-width:\s*none;/);
    expect(segRule).toMatch(/scroll-padding-inline:/);
    expect(segRule).not.toMatch(/overflow:\s*visible;/);

    const segFocusRule = /\.crew-seg button:focus-visible\s*\{([^}]*)\}/.exec(css)?.[1] ?? "";
    expect(segFocusRule).toMatch(/outline:\s*2px solid var\(--color-focus\);/);
    expect(segFocusRule).toMatch(/outline-offset:\s*0;/);

    const narrowContainer = /@container \(max-width: 640px\)\s*\{([\s\S]*?)\n\}/.exec(css)?.[1] ?? "";
    const narrowBarRule = /\.crew-tabs,\s*\.crew-tool\s*\{([^}]*)\}/.exec(narrowContainer)?.[1] ?? "";
    expect(narrowBarRule).toMatch(/max-width:\s*100%;/);
    expect(narrowBarRule).toMatch(/min-width:\s*0;/);
    expect(narrowBarRule).toMatch(/overflow-x:\s*auto;/);
    expect(narrowBarRule).toMatch(/scrollbar-width:\s*none;/);
    expect(narrowContainer).not.toMatch(/\.crew-tabs\s*\{[^}]*overflow:\s*hidden;/);
  });
});

describe("UX-513: merge queue provisional conflict forecast", () => {
  const entry = (over: { task_id: string; state: string; ahead: number; files: number; lines: number; risk: "low" | "medium" | "high"; engine: string; note?: string | null }) => ({
    crew_id: "crew-1", reasons: [], areas: [], samples: [], mode: "autopilot", released: false, queued_unix: 1_700_000_000, note: null, ...over,
  });
  const baseEntries = [
    entry({ task_id: "task-alpha", state: "merging", ahead: 0, files: 2, lines: 34, risk: "low", engine: "codex" }),
    entry({ task_id: "task-beta", state: "queued", ahead: 1, files: 5, lines: 120, risk: "medium", engine: "claude" }),
    entry({ task_id: "task-gamma", state: "blocked", ahead: 2, files: 3, lines: 88, risk: "high", engine: "codex", note: "Waiting on CI" }),
  ];

  it("wires conflicting partial forecast strictly by task_id without changing queue order, positions, or risk tiers", () => {
    const data = mergeQueueOf({
      total: 3,
      entries: baseEntries,
      forecast: {
        next_task_id: "task-beta",
        queued: 2,
        blocked: 1,
        waiting_for_person: 0,
        checked: 2,
        conflict_forecast: true,
        conflicts: [
          { task_id: "task-beta", merge_commit: "abc1234", paths: ["src/a.ts", "src/b.ts", "src/c.ts", "src/d.ts"] },
          { task_id: "task-gamma", merge_commit: "def5678", paths: [] },
          { task_id: "task-unmatched", merge_commit: "fff0000", paths: ["src/orphan.ts"] },
        ],
      },
    });
    expect(data.forecast).toEqual({ state: "conflicting", checked: 2, candidates: 3, conflictCount: 3, partial: true });
    expect(data.rows.map((r) => [r.n, r.title, r.tier])).toEqual([
      [1, "Alpha", "low"],
      [2, "Beta", "medium"],
      [3, "Gamma", "high"],
    ]);

    const { rerender } = render(<MergeQueueList data={data} reloading />);
    const bar = screen.getByRole("status");
    expect(bar).toHaveTextContent("Conflict forecast · 3 conflicts");
    expect(bar).toHaveTextContent("Provisional dry-run of 2 of 3 candidates — queue order and risk are unchanged.");
    expect(bar).toHaveTextContent("Refreshing…");

    const items = within(screen.getByRole("list")).getAllByRole("listitem");
    expect(within(items[0]!).queryByText("Provisional conflict")).toBeNull();
    expect(within(items[1]!).getByText("Provisional conflict")).toBeInTheDocument();
    expect(within(items[1]!).getByText("src/a.ts")).toBeInTheDocument();
    expect(within(items[1]!).getByText("src/c.ts")).toBeInTheDocument();
    expect(within(items[1]!).queryByText("src/d.ts")).toBeNull();
    expect(within(items[1]!).getByText("+1 more")).toBeInTheDocument();
    expect(within(items[1]!).getByText("Medium")).toBeInTheDocument();
    expect(within(items[2]!).getByText("Conflicting paths not reported")).toBeInTheDocument();
    expect(within(items[2]!).getByText("High")).toBeInTheDocument();
    expect(screen.queryByText("src/orphan.ts")).toBeNull();

    // Compact / phone card view renders the same forecast status bar and provisional conflicts safely inside buttons.
    rerender(<MergeQueueList data={data} compact onOpenInCrew={vi.fn()} />);
    expect(screen.getByRole("status")).toHaveTextContent("Conflict forecast · 3 conflicts");
    expect(screen.getAllByText("Provisional conflict")).toHaveLength(2);
    expect(screen.getByText("+1 more")).toBeInTheDocument();
    expect(screen.getByText("Conflicting paths not reported")).toBeInTheDocument();
  });

  it("renders clear (full & partial), unchecked, flag-only conflict, and MergeQueueView refreshing state cleanly", () => {
    const clearFull = mergeQueueOf({
      total: 2,
      entries: baseEntries.slice(0, 2),
      forecast: { queued: 2, blocked: 0, waiting_for_person: 0, checked: 2, conflict_forecast: false, conflicts: [] },
    });
    const { rerender, unmount } = render(<MergeQueueList data={clearFull} />);
    expect(screen.getByRole("status")).toHaveTextContent("Forecast clear");
    expect(screen.getByRole("status")).toHaveTextContent("2 candidates dry-run checked");

    const clearPartial = mergeQueueOf({
      total: 3,
      entries: baseEntries,
      forecast: { queued: 2, blocked: 1, waiting_for_person: 0, checked: 1, conflict_forecast: false, conflicts: [] },
    });
    rerender(<MergeQueueList data={clearPartial} compact />);
    expect(screen.getByRole("status")).toHaveTextContent("Forecast clear (partial)");
    expect(screen.getByRole("status")).toHaveTextContent("1 candidate dry-run checked of 3 candidates");

    const flagOnly = mergeQueueOf({
      total: 1, entries: baseEntries.slice(0, 1),
      forecast: { queued: 0, blocked: 0, waiting_for_person: 0, checked: 0, conflict_forecast: true, conflicts: [] },
    });
    rerender(<MergeQueueList data={flagOnly} />);
    expect(screen.getByRole("status")).toHaveTextContent("Conflict forecastProvisional dry-run — queue order and risk are unchanged.");

    const unchecked = mergeQueueOf({
      total: 2, entries: baseEntries.slice(0, 2),
      forecast: { queued: 2, blocked: 0, waiting_for_person: 0, checked: 0, conflict_forecast: false, conflicts: [] },
    });
    rerender(<MergeQueueList data={unchecked} />);
    expect(screen.getByRole("status")).toHaveTextContent("Forecast unchecked");
    expect(screen.getByRole("status")).toHaveTextContent("No dry-run conflict check yet for queued candidates.");

    const noneQueued = mergeQueueOf({
      total: 1, entries: baseEntries.slice(0, 1),
      forecast: { queued: 0, blocked: 0, waiting_for_person: 0, checked: 0, conflict_forecast: false, conflicts: [] },
    });
    rerender(<MergeQueueList data={noneQueued} />);
    expect(screen.getByRole("status")).toHaveTextContent("No queued candidates to check.");
    unmount();

    const keptRead = { total: 2, entries: baseEntries.slice(0, 2), forecast: { queued: 2, blocked: 0, waiting_for_person: 0, checked: 2, conflict_forecast: false, conflicts: [] } };
    writeKept("review-merge-queue-live", keptRead);
    vi.spyOn(needsApi, "mergeQueue").mockReturnValue(new Promise(() => undefined));
    try {
      render(<MergeQueueView compact />);
      expect(screen.getByRole("status")).toHaveTextContent("Refreshing…");
    } finally {
      forgetKept("review-merge-queue-live");
      vi.restoreAllMocks();
    }

    const css = readFileSync(join(__dirname, "review.css"), "utf8");
    expect(css).toMatch(/\.crew-mq-fc\s*\{[^}]*min-width:\s*0;/);
    expect(css).toMatch(/\.crew-mq-paths\s*\{[^}]*overflow-wrap:\s*anywhere;/);
    expect(css).toMatch(/\.crew-mq-path\s*\{[^}]*overflow-wrap:\s*anywhere;/);
  });
});

describe("UX-628: preview review queue keyboard return focus", () => {
  it("restores focus to an available batch entry on keyboard return and supports Tab/Shift+Tab without leaking scrollIntoView", async () => {
    const user = userEvent.setup();
    const scrollIntoView = vi.spyOn(Element.prototype, "scrollIntoView").mockImplementation(() => {});
    try {
      const view = await route("review-queue");
      const openBatch = screen.getByRole("button", { name: /^Open the 4:/ });
      openBatch.focus();
      await user.keyboard("{Enter}");
      expect(window.location.hash).toBe("#/preview/crew/review-batch?entry=low-batch");
      expect(await screen.findByText("Batch review · 4 low-risk changes")).toBeInTheDocument();

      const back = await screen.findByRole("button", { name: "Review queue" });
      back.focus();
      scrollIntoView.mockClear();
      await user.keyboard("{Enter}");
      await waitFor(() => expect(window.location.hash).toBe("#/preview/crew/review-queue"));

      const returnedTitle = await screen.findByRole("button", { name: "4 low-risk changes: docs and tests" });
      await waitFor(() => expect(returnedTitle).toHaveFocus());
      expect(document.activeElement).not.toBe(document.body);
      expect(scrollIntoView).toHaveBeenCalledTimes(1);
      expect(scrollIntoView.mock.instances[0]).toBe(returnedTitle);
      expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest", inline: "nearest" });

      await user.tab();
      expect(screen.getByRole("button", { name: "Open the 4: 4 low-risk changes: docs and tests" })).toHaveFocus();
      await user.tab({ shift: true });
      expect(returnedTitle).toHaveFocus();
      await user.tab({ shift: true });
      expect(screen.getByRole("button", { name: "Revert: Add a rate limit to the login route" })).toHaveFocus();

      const css = readFileSync(join(__dirname, "review.css"), "utf8");
      expect(css).toMatch(/\.crew-ph h2\[tabindex="-1"\]/);
      expect(css).toMatch(/scroll-margin-block:\s*12px;/);
      view.unmount();
    } finally {
      scrollIntoView.mockRestore();
    }
    expect(Object.getOwnPropertyDescriptor(HTMLElement.prototype, "scrollIntoView")).toBeUndefined();
  });

  it("falls back cleanly to the focusable queue heading when returning from a reverted item absent from the default queue", async () => {
    const user = userEvent.setup();
    const scrollIntoView = vi.spyOn(Element.prototype, "scrollIntoView").mockImplementation(() => {});
    try {
      const view = await route("review-reverted");
      const revertedFilter = screen.getByRole("button", { name: "Reverted 1" });
      revertedFilter.focus();
      await user.keyboard("{Enter}");
      const revertedLink = await screen.findByRole("button", { name: "Rename the legacy returnTo helper" });
      revertedLink.focus();
      await user.keyboard("{Enter}");
      expect(window.location.hash).toBe("#/preview/crew/review-item?entry=returnto-rename");
      expect(await screen.findByRole("region", { name: "Rename the legacy returnTo helper" })).toBeInTheDocument();

      const back = await screen.findByRole("button", { name: "Review queue" });
      back.focus();
      scrollIntoView.mockClear();
      await user.keyboard("{Enter}");
      await waitFor(() => expect(window.location.hash).toBe("#/preview/crew/review-queue"));

      const heading = await screen.findByRole("heading", { name: /Crew/ });
      expect(screen.queryByRole("button", { name: "Rename the legacy returnTo helper" })).toBeNull();
      expect(heading).toHaveAttribute("tabindex", "-1");
      await waitFor(() => expect(heading).toHaveFocus());
      expect(document.activeElement).not.toBe(document.body);
      expect(scrollIntoView).toHaveBeenCalledTimes(1);
      expect(scrollIntoView.mock.instances[0]).toBe(heading);
      expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest", inline: "nearest" });

      await user.tab();
      const reviewTab = screen.getByRole("tab", { name: "Review · 7" });
      expect(reviewTab).toHaveFocus();
      await user.tab();
      expect(screen.getByRole("tab", { name: "Review queue · 7" })).toHaveFocus();
      expect(document.activeElement).not.toBe(document.body);
      await user.tab({ shift: true });
      expect(reviewTab).toHaveFocus();
      view.unmount();
    } finally {
      scrollIntoView.mockRestore();
    }
    expect(Object.getOwnPropertyDescriptor(HTMLElement.prototype, "scrollIntoView")).toBeUndefined();
  });

  it("does not steal focus on direct deep links or when focus moves deliberately during return load", async () => {
    const user = userEvent.setup();
    const scrollIntoView = vi.spyOn(Element.prototype, "scrollIntoView").mockImplementation(() => {});
    try {
      window.location.hash = "#/preview/crew/review-queue";
      const directView = render(
        <>
          <button type="button">Outside before direct</button>
          <App />
        </>,
      );
      const outsideDirect = screen.getByRole("button", { name: "Outside before direct" });
      outsideDirect.focus();
      expect(outsideDirect).toHaveFocus();
      await screen.findByRole("list", { name: "Merges to review" }, { timeout: 15_000 });
      expect(outsideDirect).toHaveFocus();
      expect(scrollIntoView).not.toHaveBeenCalled();
      directView.unmount();

      window.location.hash = "#/preview/crew/review-queue";
      const returnView = render(
        <>
          <button type="button">External control</button>
          <App />
        </>,
      );
      await screen.findByRole("list", { name: "Merges to review" }, { timeout: 15_000 });
      const openBatch = screen.getByRole("button", { name: /^Open the 4:/ });
      openBatch.focus();
      await user.keyboard("{Enter}");
      expect(await screen.findByText("Batch review · 4 low-risk changes")).toBeInTheDocument();

      const back = await screen.findByRole("button", { name: "Review queue" });
      const external = screen.getByRole("button", { name: "External control" });
      scrollIntoView.mockClear();
      back.focus();
      fireEvent.click(back);
      external.focus();

      await screen.findByRole("list", { name: "Merges to review" });
      await act(async () => {});
      expect(external).toHaveFocus();
      expect(scrollIntoView).not.toHaveBeenCalled();

      // Aborted return transition leaving #/preview/crew/* clears pending state before a later deep link.
      await user.click(screen.getByRole("button", { name: /^Open the 4:/ }));
      expect(await screen.findByText("Batch review · 4 low-risk changes")).toBeInTheDocument();
      const abortBack = await screen.findByRole("button", { name: "Review queue" });
      abortBack.focus();
      fireEvent.click(abortBack);
      window.location.hash = "#/preview/devices";
      await waitFor(() => expect(screen.queryByText("Batch review · 4 low-risk changes")).toBeNull());
      external.focus();
      window.location.hash = "#/preview/crew/review-queue";
      await screen.findByRole("list", { name: "Merges to review" });
      await act(async () => {});
      expect(external).toHaveFocus();
      expect(scrollIntoView).not.toHaveBeenCalled();
      returnView.unmount();
    } finally {
      scrollIntoView.mockRestore();
    }
    expect(Object.getOwnPropertyDescriptor(HTMLElement.prototype, "scrollIntoView")).toBeUndefined();
  });
});
