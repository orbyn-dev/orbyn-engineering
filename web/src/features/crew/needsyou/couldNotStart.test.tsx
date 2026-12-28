import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import type { FlowCard } from "../../../generated/FlowCard";
import { useConnection } from "../../../product/state/connection";
import { installMockFetch } from "../../../test-support";
import { useWrites } from "../writes/store";
import { NO_WORKER_RAN } from "../tool";
import type { NeedsYouItem } from "../../../generated/NeedsYouItem";
import { couldNotStartItems, lowDiskNeedsItems, NEVER_RAN, type CouldNotStartCard } from "./assemble";
import { refreshNeedsYou } from "./useNeedsYou";
import { NeedsYouInbox } from "./NeedsYouInbox";
import { NeedsCard, NeedsRow } from "./NeedsYou";

let mock: MockApi;
beforeAll(async () => {
  installMockFetch();
  await import("../../../app/App");
  // App's first import is the cold module graph of the whole app; under a full-suite run it passes the 10 s default hook timeout.
}, 60_000);
beforeEach(() => {
  mock = installMockFetch();
  useConnection.setState({ remote: false });
  useWrites.setState({ ops: {} });
  window.location.hash = "";
  window.localStorage.clear();
});

const posts = () => vi.mocked(fetch).mock.calls.filter(([, init]) => init?.method === "POST");
const REFUSED = "Crew workers on Codex are not available yet.";

async function open(scenario: "crew" | `crew-${string}`) {
  mock.reset(scenario);
  const user = userEvent.setup();
  render(<NeedsYouInbox />);
  const list = await screen.findByRole("list", { name: "Needs you" });
  await waitFor(() => expect(within(list).getAllByRole("listitem").length).toBeGreaterThan(0));
  return { user, list };
}

const card = (over: Partial<FlowCard> = {}): FlowCard => ({
  id: "t1", name: "Build it", kind: "implement", owner: "Lead", state: "needs_person", updated_at: "2026-11-07T14:00:00Z",
  could_not_start: true, can_cancel: true, can_rerun: false, can_reassign: true, ...over,
});

/** A could-not-start card whose refusal the service named in its structured answer, never in the reason. */
const diskCard = (over: Partial<CouldNotStartCard> = {}): CouldNotStartCard => ({
  ...card(), code: "disk_low", free_bytes: 3_400_000_000, floor_gb: 5, reason: "A different sentence.", ...over,
});

describe("couldNotStartItems", () => {
  it("makes a Could not start item with the reason and only Retry and Dismiss, and skips a card that did start", () => {
    const items = couldNotStartItems([card({ reason: REFUSED, engine: "codex" }), card({ id: "t2", could_not_start: false })]);
    expect(items).toHaveLength(1);
    expect(items[0]).toMatchObject({ kind: "could_not_start", title: "Build it", from: "Build it · codex", cost: REFUSED, ref: "t1" });
    expect(items[0]!.actions.map((a) => a.label)).toEqual(["Retry on another engine", "Dismiss"]);
    expect(items[0]!.actions.some((a) => a.key === "approve" || a.key === "deny")).toBe(false);
    // Its Dismiss addresses the field's own item: the task's id.
    expect(items[0]).toMatchObject({ serviceKind: "could_not_start", serviceId: "t1", dismissible: true });
  });
  it("titles the item with the task's name, or \"A task\" when it has none, never its id", () => {
    expect(couldNotStartItems([card({ name: "" })])[0]!.title).toBe("A task");
    expect(couldNotStartItems([card({ name: "   " })])[0]).toMatchObject({ title: "A task", from: "A task", ref: "t1" });
  });
  it("says the worker never ran when the service gave no reason", () => {
    expect(couldNotStartItems([card()])[0]!.cost).toBe(NEVER_RAN);
  });
});

describe("a task refused for low disk", () => {
  it("writes the disk sentence from the numbers, not from the reason, with the muted line and Dismiss only", () => {
    const [one] = couldNotStartItems([diskCard({ reason: "The service said something else." })]);
    expect(one).toMatchObject({
      cost: "Not started: 3.1 GB free, Crew needs 5 GB. Free space and try again.",
      hint: NO_WORKER_RAN,
    });
    expect(one!.actions.map((action) => action.label)).toEqual(["Dismiss"]);
    expect(one!.actions.some((action) => action.key === "retry")).toBe(false);
  });

  it("writes free space in whole MB below 1 GB and the floor in whole GB", () => {
    expect(couldNotStartItems([diskCard({ free_bytes: 640 * 1024 * 1024, floor_gb: 5 })])[0]!.cost).toBe(
      "Not started: 640 MB free, Crew needs 5 GB. Free space and try again.",
    );
  });

  it("keeps the reason and Retry for every other code", () => {
    const [one] = couldNotStartItems([diskCard({ code: "not_authorized", reason: REFUSED })]);
    expect(one).toMatchObject({ cost: REFUSED, hint: undefined });
    expect(one!.actions.map((action) => action.label)).toEqual(["Retry on another engine", "Dismiss"]);
  });

  it("draws Dismiss only and Clean up link on the narrow card, amber-styled, with no engine line", () => {
    const [one] = couldNotStartItems([diskCard({ name: "Rename returnTo to next", engine: "codex" })]);
    const { container } = render(<ul><NeedsCard item={one!} handlers={{ act: () => undefined }} /></ul>);
    const cardEl = container.querySelector("li")!;
    expect(cardEl).toHaveAttribute("data-tone", "amber");
    expect(cardEl).toHaveAttribute("data-low-disk", "true");
    expect(container).toHaveTextContent("Not started: 3.1 GB free, Crew needs 5 GB. Free space and try again.");
    expect(container).toHaveTextContent(NO_WORKER_RAN);
    expect(screen.getByRole("link", { name: "Clean up" })).toHaveAttribute("href", "#/settings/maintenance");
    expect(screen.getByRole("button", { name: "Dismiss: Rename returnTo to next" })).toBeVisible();
    expect(screen.queryByRole("button", { name: /Retry/ })).toBeNull();
  });

  it("maps live NeedsYouItem low-disk pauses in GB and MB with amber tone and Clean up link", () => {
    const liveItem = (over: Partial<NeedsYouItem> = {}): NeedsYouItem => ({
      id: "disk-low:p-app",
      kind: "could_not_start",
      project_id: "p-app",
      name: "orbyn-engineering",
      since: "2026-11-07T14:03:00Z",
      dismissible: false,
      question_hidden: false,
      code: "disk_low",
      free_bytes: 640 * 1024 * 1024,
      floor_gb: 5,
      reason: "Not started: 640 MB free, Crew needs 5 GB. Free space and try again.",
      ...over,
    });
    const [mb] = lowDiskNeedsItems({ items: [liveItem()] });
    expect(mb).toMatchObject({
      id: "disk-low:p-app",
      kind: "could_not_start",
      title: "orbyn-engineering",
      cost: "Not started: 640 MB free, Crew needs 5 GB. Free space and try again.",
      hint: NO_WORKER_RAN,
      lowDisk: true,
      cleanupHref: "#/settings/maintenance",
      dismissible: false,
      actions: [],
    });
    const { container } = render(<ul><NeedsRow item={mb!} handlers={{ act: () => undefined }} /></ul>);
    const rowEl = container.querySelector("li")!;
    expect(rowEl).toHaveAttribute("data-tone", "amber");
    expect(rowEl).toHaveAttribute("data-low-disk", "true");
    expect(screen.getByRole("link", { name: "Clean up" })).toHaveAttribute("href", "#/settings/maintenance");
    expect(screen.queryByRole("button")).toBeNull();

    const [gb] = lowDiskNeedsItems({ items: [liveItem({ free_bytes: 3_400_000_000 })] });
    expect(gb!.cost).toBe("Not started: 3.1 GB free, Crew needs 5 GB. Free space and try again.");
  });
});

describe("the narrow card of a task that could not start", () => {
  it("reads kind, the task's name as the title, then the reason, and never the engine in the name's place", () => {
    const [one] = couldNotStartItems([card({ name: "Rename returnTo to next", reason: REFUSED, engine: "codex" })]);
    const { container } = render(<ul><NeedsCard item={one!} handlers={{ act: () => undefined }} /></ul>);
    const parts = [...container.querySelectorAll("li .ny-k, li .ny-t, li > span")].map((node) => node.textContent);
    expect(parts).toEqual(["Could not start", "Rename returnTo to next", REFUSED]);
    expect(container.querySelector(".ny-status-pill")).toHaveTextContent("Failed");
    expect(container).not.toHaveTextContent("codex");
    expect(screen.getByRole("button", { name: "Retry on another engine: Rename returnTo to next" })).toBeVisible();
  });
});

describe("a task that could not start in the Needs you inbox", () => {
  it("is its own item: the reason, Retry on another engine and Dismiss, and no approval wording", async () => {
    const { list } = await open("crew-could-not-start");
    const rows = within(list).getAllByRole("listitem").filter((row) => row.getAttribute("data-kind") === "could_not_start");
    expect(rows).toHaveLength(2);
    for (const row of rows) {
      expect(row).toHaveTextContent("Could not start");
      expect(row).toHaveTextContent(REFUSED);
      expect(within(row).getByRole("button", { name: /^Retry on another engine/ })).toBeEnabled();
      expect(within(row).getByRole("button", { name: /^Dismiss/ })).toBeEnabled();
      expect(within(row).queryByRole("button", { name: /Approve|Deny/ })).toBeNull();
      expect(row.textContent).not.toMatch(/approv/i);
    }
    expect(screen.getByRole("button", { name: /^Could not start 2/ })).toBeVisible();
  });

  it("dismisses through the needs-you service, with no cancel and no dialog, and the row leaves the Inbox", async () => {
    const { user, list } = await open("crew-could-not-start");
    const rows = () => within(list).queryAllByRole("listitem").filter((one) => one.getAttribute("data-kind") === "could_not_start");
    expect(rows()).toHaveLength(2);
    await user.click(within(rows()[0]!).getByRole("button", { name: /^Dismiss/ }));
    await waitFor(() => expect(rows()).toHaveLength(1));
    expect(screen.queryByRole("heading", { name: "Dismiss this task?" })).toBeNull();
    expect(posts()).toHaveLength(1);
    expect(String(posts()[0]![0])).toBe("/api/crew/needs-you/dismiss");
    expect(JSON.parse(String(posts()[0]![1]!.body))).toMatchObject({ kind: "could_not_start", id: expect.stringMatching(/^b-refused[12]$/) });
    expect(posts().some(([url]) => String(url).includes("/cancel"))).toBe(false);
    expect(window.localStorage.getItem("orbyn.needsyou.dismissedStops")).toBeNull();
  });

  it("falls back to the browser-only hide when the service has no dismiss route", async () => {
    const { user, list } = await open("crew-could-not-start");
    mock.fail("/api/crew/needs-you/dismiss", 1, 404, "not_found", "Not found.", "POST");
    const rows = () => within(list).queryAllByRole("listitem").filter((one) => one.getAttribute("data-kind") === "could_not_start");
    await user.click(within(rows()[0]!).getByRole("button", { name: /^Dismiss/ }));
    await waitFor(() => expect(rows()).toHaveLength(1));
    expect(JSON.parse(window.localStorage.getItem("orbyn.needsyou.dismissedStops") ?? "[]")).toHaveLength(1);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("keeps the row and shows the service's failure when the dismissal is refused", async () => {
    const { user, list } = await open("crew-could-not-start");
    mock.fail("/api/crew/needs-you/dismiss", 1, 500, "internal", "The dismissal could not be saved.", "POST");
    const rows = () => within(list).queryAllByRole("listitem").filter((one) => one.getAttribute("data-kind") === "could_not_start");
    await user.click(within(rows()[0]!).getByRole("button", { name: /^Dismiss/ }));
    expect(await screen.findByRole("alert")).toHaveTextContent("The dismissal could not be saved.");
    expect(rows()).toHaveLength(2);
  });

  it("requires a successful read before retrying a worker after a lost reply and refused refresh", async () => {
    const { user, list } = await open("crew-could-not-start");
    const retry = () => within(list).getAllByRole("button", { name: /^Retry on another engine/ })[0]!;
    await user.click(retry());
    const real = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      if (init?.method === "POST") throw new TypeError("Connection lost");
      return real(input, init);
    });
    mock.fail("/api/crew/flow/crews", 1, 403, "forbidden");
    await user.click(await screen.findByRole("button", { name: "Retry" }));
    const reread = await screen.findByRole("button", { name: "Try again: tasks that could not start" });
    expect(retry()).toBeDisabled();
    await user.click(retry());
    expect(screen.queryByRole("dialog")).toBeNull();
    await user.click(reread);
    await waitFor(() => expect(retry()).toBeEnabled());
    expect(posts()).toHaveLength(1);
  });

  it("retries through the retry route after a confirm", async () => {
    const { user, list } = await open("crew-could-not-start");
    const row = within(list).getAllByRole("listitem").find((one) => one.getAttribute("data-kind") === "could_not_start")!;
    await user.click(within(row).getByRole("button", { name: /^Retry on another engine/ }));
    await user.click(await screen.findByRole("button", { name: "Retry" }));
    expect(await screen.findByText(/Its lead is asked to start it again/)).toBeVisible();
    expect(String(posts()[0]![0])).toMatch(/\/retry-elsewhere$/);
  });

  it.each(["remote", "offline", "serviceDown"] as const)("requires a new retry decision after %s access changes", async (key) => {
    const { user, list } = await open("crew-could-not-start");
    const retry = within(list).getAllByRole("button", { name: /^Retry on another engine/ })[0]!;
    await user.click(retry);
    const prompt = { name: "Retry on another engine?" };
    expect(await screen.findByRole("dialog", prompt)).toBeVisible();
    try {
      act(() => useConnection.setState({ [key]: true }));
      expect(screen.queryByRole("dialog", prompt)).toBeNull();
    } finally {
      act(() => useConnection.setState({ [key]: false }));
    }
    expect(screen.queryByRole("dialog", prompt)).toBeNull();
    expect(posts()).toHaveLength(0);
    await user.click(retry);
    await user.click(await screen.findByRole("button", { name: "Retry" }));
    expect(posts()).toHaveLength(1);
    expect(String(posts()[0]![0])).toMatch(/\/retry-elsewhere$/);
  });

  it("retires Retry when the same task becomes a low disk refusal", async () => {
    const { user, list } = await open("crew-could-not-start");
    await user.click(within(list).getAllByRole("button", { name: /^Retry on another engine/ })[0]!);
    const prompt = { name: "Retry on another engine?" };
    expect(await screen.findByRole("dialog", prompt)).toBeVisible();
    mock.reset("crew-could-not-start-disk");
    act(() => refreshNeedsYou());
    await waitFor(() => expect(within(list).queryAllByRole("button", { name: /^Retry on another engine/ })).toHaveLength(0));
    expect(screen.queryByRole("dialog", prompt)).toBeNull();
    expect(within(list).getAllByRole("button", { name: /^Dismiss/ })[0]).toBeEnabled();
    expect(posts()).toHaveLength(0);
  });

  it("keeps Retry off with the service's reason when no other engine is allowed, and Dismiss still works", async () => {
    const { user, list } = await open("crew-could-not-start-no-engine");
    const row = within(list).getAllByRole("listitem").find((one) => one.getAttribute("data-kind") === "could_not_start")!;
    await user.click(within(row).getByRole("button", { name: /^Retry on another engine/ }));
    await user.click(await screen.findByRole("button", { name: "Retry" }));
    const status = await screen.findByText(/No other engine is set up to run crew workers/);
    expect(status).toBeVisible();
    await waitFor(() => expect(within(row).getByRole("button", { name: /^Retry on another engine/ })).toBeDisabled());
    expect(within(row).getByRole("button", { name: /^Dismiss/ })).toBeEnabled();
  });

  it("leaves a task that waits on a real decision out of this kind", async () => {
    const { list } = await open("crew");
    expect(within(list).queryAllByRole("listitem").filter((row) => row.getAttribute("data-kind") === "could_not_start")).toHaveLength(0);
  });

  it("writes the disk sentence for a disk_low row in the inbox, amber-styled with Clean up link, Dismiss only, and deduped", async () => {
    const { list } = await open("crew-could-not-start-disk");
    const rows = within(list).getAllByRole("listitem").filter((row) => row.getAttribute("data-kind") === "could_not_start");
    expect(rows).toHaveLength(2);
    for (const row of rows) {
      expect(row).toHaveAttribute("data-tone", "amber");
      expect(row).toHaveAttribute("data-low-disk", "true");
      expect(row).toHaveTextContent("Not started: 3.1 GB free, Crew needs 5 GB. Free space and try again.");
      expect(row).toHaveTextContent(NO_WORKER_RAN);
      expect(within(row).getByRole("link", { name: "Clean up" })).toHaveAttribute("href", "#/settings/maintenance");
      expect(within(row).getByRole("button", { name: /^Dismiss/ })).toBeEnabled();
      expect(within(row).queryByRole("button", { name: /Retry/ })).toBeNull();
    }
  });

  it("shows live NeedsYouItem low-disk MB pause in the inbox as an amber row with Clean up link and no Dismiss", async () => {
    const { list } = await open("crew-low-disk-live");
    const rows = within(list).getAllByRole("listitem").filter((row) => row.getAttribute("data-kind") === "could_not_start");
    expect(rows).toHaveLength(1);
    const row = rows[0]!;
    expect(row).toHaveAttribute("data-tone", "amber");
    expect(row).toHaveAttribute("data-low-disk", "true");
    expect(row).toHaveTextContent("Not started: 640 MB free, Crew needs 5 GB. Free space and try again.");
    expect(row).toHaveTextContent(NO_WORKER_RAN);
    expect(within(row).getByRole("link", { name: "Clean up" })).toHaveAttribute("href", "#/settings/maintenance");
    expect(within(row).queryByRole("button")).toBeNull();
  });

  it("stacks the amber low-disk row below 640 px and switches to compact card below 480 px", async () => {
    const css = readFileSync(join(process.cwd(), "src/features/crew/needsyou/needsyou.css"), "utf8");
    expect(css).toMatch(/\.ny-item\[data-tone="amber"\]\s*\{[^}]*--color-warnSoft[^}]*--color-warnBorder/);
    expect(css).toMatch(/\.ny-card\[data-tone="amber"\]\s*\{[^}]*--color-warnSoft[^}]*--color-warnBorder/);
    expect(css).toMatch(/@media\s*\(max-width:\s*639px\)\s*\{[^}]*\.ny-item\s*\{[^}]*grid-template-columns:\s*28px minmax\(0,\s*1fr\);[^}]*\}[^}]*\.ny-ac\s*\{[^}]*grid-column:\s*2;/);

    for (const width of [320, 520, 640]) {
      vi.stubGlobal(
        "ResizeObserver",
        class {
          constructor(private readonly send: ResizeObserverCallback) {}
          observe(target: Element) {
            this.send([{ target, contentRect: { width } } as unknown as ResizeObserverEntry], this as unknown as ResizeObserver);
          }
          unobserve() {}
          disconnect() {}
        },
      );
      mock.reset("crew-low-disk-live");
      const { unmount } = render(<NeedsYouInbox />);
      const list = await screen.findByRole("list", { name: "Needs you" });
      const item = within(list).getAllByRole("listitem").find((row) => row.getAttribute("data-kind") === "could_not_start")!;
      expect(item).toHaveAttribute("data-tone", "amber");
      expect(item).toHaveAttribute("data-low-disk", "true");
      expect(within(item).getByRole("link", { name: "Clean up" })).toHaveAttribute("href", "#/settings/maintenance");
      if (width < 480) {
        expect(list).toHaveClass("ny-cards");
        expect(item).toHaveClass("ny-card");
      } else {
        expect(list).toHaveClass("ny-list");
        expect(item).toHaveClass("ny-item");
      }
      unmount();
    }
  });

  it("names the source when the tasks that could not start cannot be read, and keeps the rest", async () => {
    mock.reset("crew-could-not-start");
    mock.fail("/api/crew/flow/crews", 1, 503, "unavailable");
    render(<NeedsYouInbox />);
    expect(await screen.findByText("Can’t read tasks that could not start. The rest is shown.")).toBeVisible();
  });
});
