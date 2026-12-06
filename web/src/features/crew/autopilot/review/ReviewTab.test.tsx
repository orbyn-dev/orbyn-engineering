import { readFileSync } from "node:fs";
import { join } from "node:path";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import type { Project } from "../../../../api/types";
import type { AutopilotBackgroundReviewItem } from "../../../../generated/AutopilotBackgroundReviewItem";
import type { AutopilotPromotedArea } from "../../../../generated/AutopilotPromotedArea";
import type { AutopilotReviewItem } from "../../../../generated/AutopilotReviewItem";
import type { AutopilotReviewQueue } from "../../../../generated/AutopilotReviewQueue";
import type { CapacityState } from "../../../../generated/CapacityState";
import type { HeldStart } from "../../../../generated/HeldStart";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch, setViewportWidth } from "../../../../test-support";
import { useRunFocus } from "../approvals/runFocus";
import { RESUMED_DISMISSED_KEY } from "./capacityBannerModel";
import { entryOf, formatWhen } from "./liveQueue";
import { ReviewTab } from "./ReviewTab";

let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
  window.location.hash = "";
  useRunFocus.getState().clear();
});
afterEach(() => vi.restoreAllMocks());

describe("the live Review queue", () => {
  it("lists the service's merges ranked as sent, with the proof its record holds and no guess where it holds none", async () => {
    mock.reset("crew-review-queue");
    render(<ReviewTab />);
    const list = await screen.findByRole("list", { name: "Merges to review" });
    const [top, late] = within(list).getAllByRole("listitem") as [HTMLElement, HTMLElement];
    expect(top).toHaveTextContent("crew/keys-rotate");
    expect(top).toHaveTextContent("Checks 2 of 3");
    expect(top).toHaveTextContent("Reviewed by 3 lanes · 2 engines");
    expect(top).toHaveTextContent("1 finding · 2 fixed");
    expect(top).toHaveTextContent("Not verified: 2");
    expect(top).toHaveTextContent("3 files, 41 lines · 9be4410");
    expect(top.querySelector(".crew-apq-top")).not.toBeNull();
    expect(late).toHaveTextContent("crew/docs-login");
    expect(late).toHaveTextContent("Overdue");
    expect(late).toHaveTextContent("The review window has passed");
    expect(late).not.toHaveTextContent("Checks");
    const chips = screen.getByRole("group", { name: "Filter the Review queue" });
    expect(within(chips).getByRole("button", { name: "To review 2" })).toBeVisible();
    expect(within(chips).getByRole("button", { name: "High 1" })).toBeVisible();
    expect(within(chips).getByRole("button", { name: "Overdue 1" })).toBeVisible();
  });

  it("has no page to open: titles are text, and Looks good, Comment and Revert are drawn on every card and enabled", async () => {
    mock.reset("crew-review-queue");
    render(<ReviewTab />);
    const list = await screen.findByRole("list", { name: "Merges to review" });
    expect(within(list).queryByRole("button", { name: "crew/keys-rotate" })).toBeNull();
    for (const name of ["Looks good", "Comment", "Revert"]) {
      const buttons = within(list).getAllByRole("button", { name });
      expect(buttons).toHaveLength(2);
      for (const button of buttons) expect(button).toBeEnabled();
    }
  });

  it("says Nothing to review for an empty queue", async () => {
    mock.reset("crew-empty");
    render(<ReviewTab />);
    expect(await screen.findByText("Nothing to review")).toBeVisible();
    expect(screen.queryByRole("list", { name: "Merges to review" })).toBeNull();
  });

  it("says how many more wait in the Inbox, with a link there, beside a queue or an empty one, and says nothing at zero", async () => {
    mock.reset("crew-review-queue");
    const first = render(<ReviewTab />);
    const line = await screen.findByTestId("waiting-elsewhere");
    expect(line).toHaveTextContent("5 more wait for you in the Inbox");
    expect(within(line).getByRole("link", { name: "the Inbox" })).toHaveAttribute("href", "#/crew/inbox");
    first.unmount();
    mock.reset("crew-review-queue-elsewhere-only");
    const second = render(<ReviewTab />);
    expect(await screen.findByText("Nothing to review")).toBeVisible();
    expect(screen.getByTestId("waiting-elsewhere")).toHaveTextContent("5 more wait for you in the Inbox");
    second.unmount();
    mock.reset("crew-empty");
    render(<ReviewTab />);
    expect(await screen.findByText("Nothing to review")).toBeVisible();
    expect(screen.queryByTestId("waiting-elsewhere")).toBeNull();
  });

  it("says it is reading while the read is on its way, and names a failed read with a way to try again", async () => {
    mock.reset("crew-review-queue");
    const real = vi.mocked(fetch).getMockImplementation()!;
    let answer = () => {};
    const held = new Promise<void>((resolve) => (answer = resolve));
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      if (String(input).includes("/api/crew/autopilot/review")) await held;
      return real(input, init);
    });
    const user = userEvent.setup();
    render(<ReviewTab />);
    expect(screen.getByRole("status")).toHaveTextContent("Reading the Review queue");
    answer();
    expect(await screen.findByRole("list", { name: "Merges to review" })).toBeVisible();
    cleanup();

    mock.fail("/api/crew/autopilot/review", 1);
    render(<ReviewTab />);
    expect(await screen.findByText("Can’t read the Review queue")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("list", { name: "Merges to review" })).toBeVisible();
  });

  it("says 1 more waits for a single wait elsewhere", async () => {
    mock.reset("crew-review-queue");
    const real = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      const response = await real(input, init);
      if (!String(input).includes("/api/crew/autopilot/review")) return response;
      const body = (await response.json()) as { waiting_elsewhere?: unknown };
      body.waiting_elsewhere = [{ kind: "task_needs_person", count: 1 }];
      return new Response(JSON.stringify(body), { status: response.status });
    });
    render(<ReviewTab />);
    expect(await screen.findByTestId("waiting-elsewhere")).toHaveTextContent("1 more waits for you in the Inbox");
  });

  it("presses a filter chip, shows its merges only, and leaves To review pressed off", async () => {
    mock.reset("crew-review-queue");
    const user = userEvent.setup();
    render(<ReviewTab />);
    const chips = await screen.findByRole("group", { name: "Filter the Review queue" });
    expect(within(chips).getByRole("button", { name: "To review 2" })).toHaveAttribute("aria-pressed", "true");
    await user.click(within(chips).getByRole("button", { name: "Overdue 1" }));
    expect(within(chips).getByRole("button", { name: "Overdue 1" })).toHaveAttribute("aria-pressed", "true");
    expect(within(chips).getByRole("button", { name: "To review 2" })).toHaveAttribute("aria-pressed", "false");
    const items = within(screen.getByRole("list", { name: "Merges to review" })).getAllByRole("listitem");
    expect(items).toHaveLength(1);
    expect(items[0]).toHaveTextContent("crew/docs-login");
  });
});

const project: Project = {
  id: "p-app",
  name: "orbyn-engineering-app",
  path: "/fixture/app",
  trusted: true,
  is_git: true,
  managed: false,
  scratch: false,
  created_at: "2026-10-01T00:00:00Z",
};

const capacityState = (over: Partial<CapacityState> = {}): CapacityState => ({
  project: "p-app",
  waiting: 6,
  limit: 8,
  sampling: "off",
  pause_enabled: true,
  settings_saved: true,
  plan: [],
  held: [],
  picked: [],
  ...over,
});

const started = (id: string, started_unix: number): HeldStart => ({
  id,
  kind: "background",
  key: id,
  state: "started",
  waiting: 6,
  limit: 8,
  first_seen_unix: started_unix,
  last_seen_unix: started_unix,
  started_unix,
});

/** What the wrapped capacity read answers: a state, or a 500. */
let servedCapacity: CapacityState | "error" = "error";

function serveCapacity(answer: CapacityState | "error") {
  servedCapacity = answer;
}

const writes = () => vi.mocked(fetch).mock.calls.filter(([, init]) => init?.method === "POST" || init?.method === "PUT");

async function bannerOf(heading: string): Promise<HTMLElement> {
  const text = await screen.findByText(heading);
  const banner = text.closest(".crew-bn");
  if (!(banner instanceof HTMLElement)) throw new Error("The capacity banner is not drawn");
  return banner;
}

describe("the capacity banners on the live Review tab", () => {
  beforeEach(() => {
    servedCapacity = "error";
    useWorkspace.setState({ projects: { data: [project], error: null, loading: false } });
    const real = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      const url = String(input);
      if ((init?.method ?? "GET") === "GET" && url.startsWith("/api/crew/capacity?")) {
        const answer = servedCapacity;
        return answer === "error"
          ? new Response(JSON.stringify({ code: "internal", message: "The store is busy." }), { status: 500 })
          : new Response(JSON.stringify(answer), { status: 200 });
      }
      return real(input, init);
    });
  });

  it("draws the over banner with the paused counts, a link to the limit, and Open the oldest focusing the oldest waiting merge", async () => {
    mock.reset("crew-review-queue");
    const real = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      const response = await real(input, init);
      if (!String(input).includes("/api/crew/autopilot/review")) return response;
      const body = (await response.json()) as { items?: Array<{ task_id: string; merged_unix: number }> };
      for (const item of body.items ?? []) {
        if (item.task_id === "task-docs") item.merged_unix = 1_700_000_000;
        if (item.task_id === "task-keys") item.merged_unix = 1_700_010_000;
      }
      return new Response(JSON.stringify(body), { status: response.status });
    });
    serveCapacity(capacityState({ waiting: 9, paused: { waiting: 9, limit: 8 } }));
    const user = userEvent.setup();
    render(<ReviewTab />);

    const banner = await bannerOf("New low-priority starts are paused: your review queue is over its limit.");
    expect(banner).toHaveAttribute("role", "status");
    expect(banner).toHaveTextContent(
      "New low-priority starts are paused: your review queue is over its limit. 9 changes are waiting for your review and your limit is 8. Running work carries on, and tasks you start and High-priority work are not paused.",
    );
    const oldest = within(banner).getByRole("button", { name: "Open the oldest" });
    expect(oldest).toBeEnabled();
    expect(oldest).not.toHaveTextContent("Planned");
    expect(within(banner).queryByRole("button", { name: "Dismiss" })).toBeNull();

    // Even if the person filtered to High, clicking "Open the oldest" resets to To review and focuses the oldest waiting merge.
    await user.click(screen.getByRole("button", { name: "High 1" }));
    expect(screen.queryByText("crew/docs-login")).toBeNull();
    await user.click(oldest);
    await waitFor(() => {
      const card = document.querySelector<HTMLElement>('[data-review-task="task-docs"]');
      expect(card).not.toBeNull();
      expect(document.activeElement).toBe(card);
    });

    await user.click(within(banner).getByRole("button", { name: "Change the limit" }));
    expect(window.location.hash).toBe("#/settings/crew/capacity");
    expect(writes()).toEqual([]);
  });

  it("draws the resumed banner with the starts in the newest one's minute, in the viewer's local time", async () => {
    const at = 1_793_923_230;
    mock.reset("crew-review-queue");
    serveCapacity(
      capacityState({
        held: [started("newest", at), started("within", at - 30), started("older", 1_793_900_000)],
      }),
    );
    const user = userEvent.setup();
    render(<ReviewTab />);

    const banner = await bannerOf("New low-priority starts have resumed.");
    const time = new Date(at * 1000).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
    expect(banner).toHaveAttribute("role", "status");
    expect(banner).toHaveTextContent(
      `New low-priority starts have resumed. 6 changes are waiting for your review, under your limit of 8. 2 paused tasks began at ${time}.`,
    );
    const dismiss = within(banner).getByRole("button", { name: "Dismiss" });
    expect(dismiss).toHaveClass("btn-small", "btn-quiet");

    await user.click(within(banner).getByRole("button", { name: "Open the Board" }));
    expect(window.location.hash).toBe("#/crew/board");
    expect(writes()).toEqual([]);
  });

  it("hides the resumed banner when dismissed, and a later render of the tab keeps it hidden", async () => {
    const at = 1_793_923_230;
    mock.reset("crew-review-queue");
    serveCapacity(capacityState({ held: [started("only", at)] }));
    const reads = vi.spyOn(Storage.prototype, "getItem");
    const user = userEvent.setup();
    const first = render(<ReviewTab />);

    const banner = await bannerOf("New low-priority starts have resumed.");
    await user.click(within(banner).getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByText("New low-priority starts have resumed.")).toBeNull();
    expect(globalThis.localStorage.getItem(RESUMED_DISMISSED_KEY)).toBe(String(at));

    first.unmount();
    const before = reads.mock.calls.filter(([key]) => key === RESUMED_DISMISSED_KEY).length;
    render(<ReviewTab />);
    await waitFor(() =>
      expect(reads.mock.calls.filter(([key]) => key === RESUMED_DISMISSED_KEY).length).toBeGreaterThan(before),
    );
    expect(screen.queryByText("New low-priority starts have resumed.")).toBeNull();
    expect(writes()).toEqual([]);
  });

  it("draws the resumed banner again when a later resume has a newer at", async () => {
    const at = 1_793_923_230;
    mock.reset("crew-review-queue");
    serveCapacity(capacityState({ held: [started("first", at)] }));
    const user = userEvent.setup();
    const first = render(<ReviewTab />);

    const banner = await bannerOf("New low-priority starts have resumed.");
    await user.click(within(banner).getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByText("New low-priority starts have resumed.")).toBeNull();
    first.unmount();

    const later = at + 3_600;
    serveCapacity(capacityState({ held: [started("later", later)] }));
    render(<ReviewTab />);
    const again = await bannerOf("New low-priority starts have resumed.");
    const time = new Date(later * 1000).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
    expect(again).toHaveTextContent(`1 paused task began at ${time}.`);
  });

  it("draws the resumed banner and dismisses it for the session where storage refuses", async () => {
    const at = 1_793_923_230;
    mock.reset("crew-review-queue");
    serveCapacity(capacityState({ held: [started("only", at)] }));
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new Error("Storage is blocked");
    });
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("Storage is blocked");
    });
    const user = userEvent.setup();
    render(<ReviewTab />);

    const banner = await bannerOf("New low-priority starts have resumed.");
    await user.click(within(banner).getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByText("New low-priority starts have resumed.")).toBeNull();
    expect(writes()).toEqual([]);
  });

  it("says at your limit when the queue is back exactly at it, in the singular", async () => {
    const at = 1_793_923_230;
    mock.reset("crew-review-queue");
    serveCapacity(capacityState({ waiting: 1, limit: 1, held: [started("only", at)] }));
    render(<ReviewTab />);

    const banner = await bannerOf("New low-priority starts have resumed.");
    const time = new Date(at * 1000).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit" });
    expect(banner).toHaveTextContent(
      `New low-priority starts have resumed. 1 change is waiting for your review, at your limit of 1. 1 paused task began at ${time}.`,
    );
  });

  it("draws the over banner above Nothing to review as well", async () => {
    mock.reset("crew-empty");
    serveCapacity(capacityState({ waiting: 9, paused: { waiting: 9, limit: 8 } }));
    render(<ReviewTab />);

    expect(await screen.findByText("Nothing to review")).toBeVisible();
    const banner = await bannerOf("New low-priority starts are paused: your review queue is over its limit.");
    expect(banner).toBeVisible();
    expect(within(banner).queryByText("Planned")).toBeNull();
    expect(within(banner).queryByRole("button", { name: "Open the oldest" })).toBeNull();
    expect(writes()).toEqual([]);
  });

  it("keeps the queue and draws no banner when the capacity read fails", async () => {
    mock.reset("crew-review-queue");
    serveCapacity("error");
    render(<ReviewTab />);

    expect(await screen.findByRole("list", { name: "Merges to review" })).toBeVisible();
    expect(screen.queryByText(/New low-priority starts/)).toBeNull();
    expect(writes()).toEqual([]);
  });
});

function servePromoted(
  promotedAreas: AutopilotPromotedArea[],
  itemPromoted?: Record<string, string[]>,
) {
  const real = vi.mocked(fetch).getMockImplementation()!;
  vi.mocked(fetch).mockImplementation(async (input, init) => {
    const response = await real(input, init);
    if (!String(input).includes("/api/crew/autopilot/review")) return response;
    const body = (await response.json()) as AutopilotReviewQueue;
    body.promoted_areas = promotedAreas;
    if (itemPromoted) {
      body.items = body.items.map((item) =>
        itemPromoted[item.task_id] ? { ...item, promoted_areas: itemPromoted[item.task_id] } : item,
      );
    }
    return new Response(JSON.stringify(body), { status: response.status });
  });
}

describe("review-promoted on the live Review tab", () => {
  it("renders plain-tone promoted banners with escapes: 0 and escapes: null, links to areas, has no Planned pill, and marks matching cards", async () => {
    const promotedAt = 1_793_440_800;
    const earlierAt = 1_793_354_400;
    mock.reset("crew-review-queue");
    servePromoted(
      [
        {
          project_id: "p-app",
          area: "web/app",
          area_key: "web/app",
          promoted_at: promotedAt,
          record: { merges: 22, reverts: 0, escapes: 0, window_days: 30 },
        },
        {
          project_id: "p-api",
          area: "api/auth",
          area_key: "api/auth",
          promoted_at: earlierAt,
          record: { merges: 1, reverts: 0, escapes: null, window_days: 30 },
        },
      ],
      { "task-keys": ["web/app"] },
    );

    render(<ReviewTab />);

    const webHeading = `web/app earned Full on ${formatWhen(promotedAt)}.`;
    const webBanner = await bannerOf(webHeading);
    expect(webBanner).toHaveClass("crew-bn", "crew-bn-plain");
    expect(webBanner).toHaveAttribute("role", "status");
    expect(webBanner).toHaveTextContent(
      `${webHeading} 22 merges in 30 days with no revert and no escape. A High risk change in web/app now merges by itself and goes to the top of this queue.`,
    );
    expect(within(webBanner).queryByText("Planned")).toBeNull();
    expect(within(webBanner).getByRole("link", { name: "Open the area" })).toHaveAttribute(
      "href",
      "#/settings/crew/areas?repo=p-app",
    );

    const apiHeading = `api/auth earned Full on ${formatWhen(earlierAt)}.`;
    const apiBanner = await bannerOf(apiHeading);
    expect(apiBanner).toHaveClass("crew-bn", "crew-bn-plain");
    expect(apiBanner).toHaveTextContent(
      `${apiHeading} 1 merge in 30 days with none reverted. A High risk change in api/auth now merges by itself and goes to the top of this queue.`,
    );
    expect(within(apiBanner).queryByText("Planned")).toBeNull();
    expect(within(apiBanner).getByRole("link", { name: "Open the area" })).toHaveAttribute(
      "href",
      "#/settings/crew/areas?repo=p-api",
    );

    const list = await screen.findByRole("list", { name: "Merges to review" });
    const [top, second] = within(list).getAllByRole("listitem") as [HTMLElement, HTMLElement];
    expect(top.querySelector(".crew-mk")).toHaveTextContent("Promoted: web/app is on Full");
    expect(second.querySelector(".crew-mk")).toBeNull();
  });

  it("renders accurate consecutive-clean-merges copy when window reverts or escapes are nonzero", async () => {
    const promotedAt = 1_793_440_800;
    mock.reset("crew-review-queue");
    servePromoted([
      {
        project_id: "p-app",
        area: "web/app",
        area_key: "web/app",
        promoted_at: promotedAt,
        record: { merges: 11, reverts: 1, escapes: 0, window_days: 30 },
      },
    ]);

    render(<ReviewTab />);

    const heading = `web/app earned Full on ${formatWhen(promotedAt)}.`;
    const banner = await bannerOf(heading);
    expect(banner).toHaveClass("crew-bn", "crew-bn-plain");
    expect(banner).toHaveTextContent(
      `${heading} 10 consecutive clean merges (11 merges, 1 revert in 30 days). A High risk change in web/app now merges by itself and goes to the top of this queue.`,
    );
    expect(banner).not.toHaveTextContent("with no revert and no escape");
    expect(banner).not.toHaveTextContent("with none reverted");
  });

  it("renders nothing when promoted_areas is empty", async () => {
    mock.reset("crew-review-queue");
    servePromoted([]);
    const { container } = render(<ReviewTab />);
    await screen.findByRole("list", { name: "Merges to review" });
    expect(container.querySelectorAll(".crew-bn")).toHaveLength(0);
    expect(container.querySelectorAll(".crew-mk")).toHaveLength(0);
  });

  it("keeps the promoted banner visible when the merge queue is empty", async () => {
    const promotedAt = 1_793_440_800;
    mock.reset("crew-empty");
    servePromoted([
      {
        project_id: "p-app",
        area: "web/app",
        area_key: "web/app",
        promoted_at: promotedAt,
        record: { merges: 10, reverts: 0, escapes: 0, window_days: 30 },
      },
    ]);
    render(<ReviewTab />);
    expect(await screen.findByText("Nothing to review")).toBeVisible();
    const banner = await bannerOf(`web/app earned Full on ${formatWhen(promotedAt)}.`);
    expect(banner).toBeVisible();
    expect(within(banner).getByRole("link", { name: "Open the area" })).toHaveAttribute(
      "href",
      "#/settings/crew/areas?repo=p-app",
    );
  });

  it("formats entryOf markers for one area, multiple areas, and respects lowered area_modes precedence", () => {
    const base: AutopilotReviewItem = {
      task_id: "task-1",
      risk: "high",
      reasons: [],
      merge_commit: "9be4410c0ffee0123456789abcdef0123456789a",
      before_commit: "1111111c0ffee0123456789abcdef0123456789a",
      candidate: "crew/web-session",
      files: 2,
      lines: 20,
      merged_unix: 1_793_440_800,
      due_unix: null,
      overdue: false,
      proof: {},
      not_verified: [],
      cost: {},
      watch: "green",
      needs_person: null,
      area_modes: [],
      promoted_areas: ["web/app"],
      review_state: "pending",
    };
    expect(entryOf(base).marker).toBe("Promoted: web/app is on Full");
    expect(entryOf({ ...base, promoted_areas: ["web/app", "api/auth"] }).marker).toBe(
      "Promoted: web/app, api/auth are on Full",
    );
    expect(
      entryOf({
        ...base,
        area_modes: [{ area: "src/db", mode: "on", line: "Area src/db is on On: 1 revert in 30 days · 5 merges" }],
      }).marker,
    ).toBeUndefined();
  });
});

function serveReviewQueue(patch: Partial<AutopilotReviewQueue>) {
  const real = vi.mocked(fetch).getMockImplementation()!;
  vi.mocked(fetch).mockImplementation(async (input, init) => {
    const response = await real(input, init);
    if ((init?.method ?? "GET") !== "GET" || !String(input).includes("/api/crew/autopilot/review")) return response;
    const body = (await response.json()) as AutopilotReviewQueue;
    return new Response(JSON.stringify({ ...body, ...patch }), { status: response.status });
  });
}

const budgetStoppedRun = (over: Partial<AutopilotBackgroundReviewItem> = {}): AutopilotBackgroundReviewItem => ({
  run_id: "r-bg-budget-1",
  crew_id: "bg-ci",
  project_id: "p-app",
  crew_name: "Main build",
  template: "fix_failing_ci",
  state: "stopped",
  stop_reason: "budget",
  review_reason: null,
  turns_spent: 40,
  minutes_spent: 31,
  budget: { turns: 40, minutes: 60 },
  started_at: "2026-11-06T14:00:00Z",
  ended_at: "2026-11-06T14:31:00Z",
  ...over,
});

describe("background runs waiting in the live Review queue (background-budget-stopped)", () => {
  it("renders a budget-stopped run with real spend, no Planned pill, no $, no Raise the budget, and no fabricated risk/checks/notVerified", async () => {
    mock.reset("crew-review-queue");
    serveReviewQueue({ background_runs: [budgetStoppedRun()], background_total: 1 });
    const user = userEvent.setup();
    render(<ReviewTab />);

    const section = await screen.findByRole("region", { name: "Background runs waiting for review" });
    const card = within(section).getByRole("article", { name: "Main build · Stopped · Budget" });
    expect(card).toHaveClass("ap-box-am");
    expect(card).toHaveTextContent("Main build · Stopped · Budget");
    expect(card).toHaveTextContent("Fix failing CI");
    expect(card).toHaveTextContent("40 of 40 turns · 31 of 60 min");
    expect(card).toHaveTextContent("It reached its budget. What it finished is merged or ready; the rest is listed.");
    expect(card).not.toHaveTextContent("Planned");
    expect(card).not.toHaveTextContent("$");
    expect(card).not.toHaveTextContent(/Checks|Not verified:|Low|Medium|High/);
    expect(within(card).queryByRole("button", { name: /Raise the budget/ })).toBeNull();
    expect(within(section).queryByRole("status")).toBeNull();

    await user.click(within(card).getByRole("button", { name: "Open what it finished" }));
    expect(useRunFocus.getState()).toMatchObject({ id: "r-bg-budget-1", project: "p-app" });
    expect(window.location.hash).toBe("#/crew/background");
  });

  it("renders background_runs even when the merge queue is empty, and shows Showing X of Y when truncated", async () => {
    mock.reset("crew-empty");
    serveReviewQueue({
      items: [],
      total: 0,
      background_runs: [budgetStoppedRun()],
      background_total: 3,
    });
    render(<ReviewTab />);

    const section = await screen.findByRole("region", { name: "Background runs waiting for review" });
    expect(within(section).getByRole("article", { name: "Main build · Stopped · Budget" })).toBeVisible();
    expect(within(section).getByRole("status")).toHaveTextContent("Showing 1 of 3 background runs waiting for review.");
    expect(screen.queryByText("Nothing to review")).toBeNull();
  });

  it("renders non-budget waiting runs with their real state/stop_reason, no fabricated fields, and Open the run", async () => {
    mock.reset("crew-empty");
    serveReviewQueue({
      items: [],
      total: 0,
      background_runs: [
        budgetStoppedRun({
          run_id: "r-bg-err-1",
          crew_name: "Nightly flaky scan",
          template: "flaky_test",
          state: "stopped",
          stop_reason: "engine_error",
          review_reason: "The engine exited unexpectedly.",
          turns_spent: 5,
          minutes_spent: 4,
          budget: { turns: 20, minutes: 30 },
        }),
        budgetStoppedRun({
          run_id: "r-bg-rev-1",
          crew_name: "Dependency bump",
          template: "dependency_bump",
          state: "needs_review",
          stop_reason: null,
          review_reason: null,
          turns_spent: 12,
          minutes_spent: 9,
          budget: { turns: 40, minutes: 60 },
        }),
      ],
      background_total: 2,
    });
    const user = userEvent.setup();
    render(<ReviewTab />);

    const section = await screen.findByRole("region", { name: "Background runs waiting for review" });
    const errCard = within(section).getByRole("article", { name: "Nightly flaky scan · Stopped · Engine error" });
    expect(errCard).toHaveClass("ap-box-am");
    expect(errCard).toHaveTextContent("Flaky test");
    expect(errCard).toHaveTextContent("5 of 20 turns · 4 of 30 min");
    expect(errCard).toHaveTextContent("The engine exited unexpectedly.");
    expect(errCard).not.toHaveTextContent(/It reached its budget|Planned|Checks|Not verified:|Low|Medium|High|\$/);

    const revCard = within(section).getByRole("article", { name: "Dependency bump · Needs review" });
    expect(revCard).toHaveClass("ap-box-plain");
    expect(revCard).toHaveTextContent("Dependency bump");
    expect(revCard).toHaveTextContent("12 of 40 turns · 9 of 60 min");
    expect(revCard).not.toHaveTextContent(/It reached its budget|Planned|Checks|Not verified:|Low|Medium|High|\$/);

    await user.click(within(errCard).getByRole("button", { name: "Open the run" }));
    expect(useRunFocus.getState()).toMatchObject({ id: "r-bg-err-1", project: "p-app" });
    expect(window.location.hash).toBe("#/crew/background");
  });

  it("wraps long card text cleanly at <= 640px via .ap-box overflow-wrap", async () => {
    setViewportWidth(320);
    mock.reset("crew-empty");
    serveReviewQueue({
      items: [],
      total: 0,
      background_runs: [
        budgetStoppedRun({
          crew_name: "crew-with-an-unbroken-identifier-that-must-wrap-cleanly-at-320px",
          review_reason: "Stopped because https://example.com/very/long/unbroken/path/exceeded/budget",
        }),
      ],
      background_total: 1,
    });
    render(<ReviewTab />);
    const card = await screen.findByRole("article", { name: /crew-with-an-unbroken-identifier/ });
    expect(card).toHaveClass("ap-box");
    const css = readFileSync(join(process.cwd(), "src/features/crew/autopilot/approvals/autopilot.css"), "utf8");
    expect(css).toMatch(/\.ap-box\s*\{[^}]*min-width:\s*0;[^}]*overflow-wrap:\s*anywhere;/);
    expect(css).toMatch(/\.ap-box h3,\s*\.ap-box h4\s*\{[^}]*min-width:\s*0;[^}]*overflow-wrap:\s*anywhere;/);
    expect(css).toMatch(/\.ap-box p\s*\{[^}]*min-width:\s*0;[^}]*overflow-wrap:\s*anywhere;/);
  });
});

