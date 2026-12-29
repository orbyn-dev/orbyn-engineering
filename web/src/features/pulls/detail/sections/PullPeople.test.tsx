import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../../api/client";
import type { PullRequestDetail } from "../../../../api/types";
import { useUi } from "../../../../product/state/ui";
import { viewportBounds } from "../../../../ui/usePopover";
import { PullHost } from "../pullHost";
import { People, PullPeople } from "../PullSummaryCards";
import { createPullsServer, type FakePullsServer } from "../support/fakePullsServer";

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}

const hostDetail = (capabilities: string[] = ["reviewers", "labels"]): PullRequestDetail =>
  ({
    forge: "github",
    capabilities,
    reviewers: ["example-reviewer"],
    pull: { number: 205, url: "https://github.com/o/r/pull/205", labels: ["triage"] },
  }) as unknown as PullRequestDetail;

const renderPeople = (
  title: "Reviewers" | "Labels",
  chosen: string[],
  load: () => Promise<{ name: string }[]>,
  save = vi.fn(async () => undefined),
) => {
  const user = userEvent.setup();
  render(<People title={title} chosen={chosen} load={load} save={save} refreshTopic="pull-people:p" />);
  return { user, save, opener: screen.getByRole("button", { name: `Change ${title.toLowerCase()}` }) };
};

let server: FakePullsServer;
const origWidth = window.innerWidth;
const origHeight = window.innerHeight;
const origOffsetW = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetWidth");
const origOffsetH = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetHeight");

beforeEach(() => {
  useUi.setState({ toasts: [], drafts: {} });
  server = createPullsServer();
});

afterEach(() => {
  vi.restoreAllMocks();
  Object.defineProperty(window, "innerWidth", { configurable: true, value: origWidth });
  Object.defineProperty(window, "innerHeight", { configurable: true, value: origHeight });
  document.documentElement.style.removeProperty("zoom");
  if (origOffsetW) Object.defineProperty(HTMLElement.prototype, "offsetWidth", origOffsetW);
  if (origOffsetH) Object.defineProperty(HTMLElement.prototype, "offsetHeight", origOffsetH);
});

describe("PullPeople / People picker states (UX-586)", () => {
  it("shows loading status with aria-describedby, keeps persistent live node on arrival, and focuses first option", async () => {
    const pending = deferred<{ name: string }[]>();
    const { user, save, opener } = renderPeople("Reviewers", ["sam"], () => pending.promise);

    expect(opener).toHaveAttribute("aria-expanded", "false");
    await user.click(opener);
    expect(opener).toHaveAttribute("aria-expanded", "true");

    const menu = screen.getByRole("menu", { name: "Reviewers" });
    const status = within(menu).getByRole("status");
    expect(menu).toHaveFocus();
    expect(status).toHaveTextContent("Loading reviewers…");
    expect(menu).toHaveAttribute("aria-describedby", status.id);
    expect(save).not.toHaveBeenCalled();

    await user.keyboard("{ArrowDown}{ArrowUp}");
    expect(menu).toHaveFocus();

    await act(async () => { pending.resolve([{ name: "sam" }, { name: "riley" }, { name: "alex" }]); });
    expect(screen.getByRole("menu", { name: "Reviewers" })).toBe(menu);
    expect(menu).not.toHaveAttribute("aria-describedby");
    expect(within(menu).getByRole("status")).toBe(status);
    expect(status).toHaveTextContent("");
    const first = within(menu).getByRole("menuitem", { name: "sam" });
    expect(first).toHaveAttribute("aria-current", "true");
    expect(first).toHaveFocus();
    expect(save).not.toHaveBeenCalled();
  });

  it("does not steal focus if focus moved outside the menu before candidates arrive", async () => {
    const pending = deferred<{ name: string }[]>();
    const user = userEvent.setup();
    render(
      <>
        <button type="button">Outside control</button>
        <People title="Labels" chosen={[]} load={() => pending.promise} save={vi.fn(async () => undefined)} refreshTopic="pull-people:p" />
      </>,
    );

    await user.click(screen.getByRole("button", { name: "Change labels" }));
    const menu = screen.getByRole("menu", { name: "Labels" });
    const outside = screen.getByRole("button", { name: "Outside control" });
    outside.focus();
    await act(async () => { pending.resolve([{ name: "bug" }, { name: "triage" }]); });

    expect(within(menu).getByRole("menuitem", { name: "bug" })).toBeInTheDocument();
    expect(outside).toHaveFocus();
  });

  it("announces empty state via aria-describedby on transition and already-empty open, and restores focus on toggle/Escape", async () => {
    const pending = deferred<{ name: string }[]>();
    const { user, opener } = renderPeople("Labels", ["triage"], () => pending.promise);

    await user.click(opener);
    const menu = screen.getByRole("menu", { name: "Labels" });
    const status = within(menu).getByRole("status");
    expect(status).toHaveTextContent("Loading labels…");

    await act(async () => { pending.resolve([]); });
    expect(status).toHaveTextContent("No labels available");
    expect(menu).toHaveAttribute("aria-describedby", status.id);
    expect(menu).toHaveFocus();

    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu", { name: "Labels" })).toBeNull();
    expect(opener).toHaveAttribute("aria-expanded", "false");
    expect(opener).toHaveFocus();

    // Already-empty open wires aria-describedby immediately, and re-clicking trigger toggles closed.
    await user.click(opener);
    const reopened = screen.getByRole("menu", { name: "Labels" });
    const emptyStatus = within(reopened).getByRole("status");
    expect(emptyStatus).toHaveTextContent("No labels available");
    expect(reopened).toHaveAttribute("aria-describedby", emptyStatus.id);
    await user.click(opener);
    expect(screen.queryByRole("menu", { name: "Labels" })).toBeNull();
    expect(opener).toHaveAttribute("aria-expanded", "false");
    expect(opener).toHaveFocus();
  });

  it("shows an alert with Retry on failure, never strands focus on document.body during retry, and recovers", async () => {
    const [first, second, third] = [deferred<{ name: string }[]>(), deferred<{ name: string }[]>(), deferred<{ name: string }[]>()];
    const load = vi.fn<() => Promise<{ name: string }[]>>()
      .mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise).mockReturnValueOnce(third.promise);
    const { user, save, opener } = renderPeople("Reviewers", ["sam"], load);

    await act(async () => { first.reject(new ApiFailure("unavailable", "Synthetic read unavailable", 503)); });
    await user.click(opener);

    const menu = screen.getByRole("menu", { name: "Reviewers" });
    expect(within(menu).getByRole("alert")).toHaveTextContent("Couldn’t load reviewers. Synthetic read unavailable");
    expect(within(menu).getByRole("menuitem", { name: "Retry" })).toHaveFocus();

    await user.keyboard("{Enter}");
    expect(load).toHaveBeenCalledTimes(2);
    expect(within(menu).getByRole("status")).toHaveTextContent("Loading reviewers…");
    expect(document.activeElement).not.toBe(document.body);
    expect(menu.contains(document.activeElement)).toBe(true);

    await act(async () => { second.reject(new ApiFailure("unavailable", "Still down", 503)); });
    expect(within(menu).getByRole("alert")).toHaveTextContent("Couldn’t load reviewers. Still down");
    expect(within(menu).getByRole("menuitem", { name: "Retry" })).toHaveFocus();

    await user.click(within(menu).getByRole("menuitem", { name: "Retry" }));
    await act(async () => { third.resolve([{ name: "sam" }, { name: "riley" }]); });
    expect(within(menu).getByRole("menuitem", { name: "sam" })).toHaveFocus();
    expect(save).not.toHaveBeenCalled();
  });

  it("supports arrow wraparound, Home/End, Escape, assignment toggling, and zoomed viewportBounds clamping", async () => {
    Object.defineProperty(window, "innerWidth", { configurable: true, value: 800 });
    Object.defineProperty(window, "innerHeight", { configurable: true, value: 600 });
    document.documentElement.style.setProperty("zoom", "1.25");
    Object.defineProperty(HTMLElement.prototype, "offsetWidth", {
      configurable: true, get() { return (this as HTMLElement).classList.contains("popup-menu") ? 200 : 0; },
    });
    Object.defineProperty(HTMLElement.prototype, "offsetHeight", {
      configurable: true, get() { return (this as HTMLElement).classList.contains("popup-menu") ? 160 : 0; },
    });
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      const { scale } = viewportBounds();
      if (this.classList.contains("popup-menu")) {
        return new DOMRect(Number.parseFloat(this.style.left || "0") * scale, Number.parseFloat(this.style.top || "0") * scale, 200 * scale, 160 * scale);
      }
      return this.tagName === "BUTTON" ? new DOMRect(740, 560, 30, 30) : new DOMRect(0, 0, 0, 0);
    });

    const { user, save, opener } = renderPeople("Reviewers", ["sam"], async () => [{ name: "sam" }, { name: "riley" }, { name: "alex" }]);
    opener.focus();
    await user.keyboard("{Enter}");

    const menu = await screen.findByRole("menu", { name: "Reviewers" });
    const rect = menu.getBoundingClientRect();
    expect(rect.right).toBeLessThanOrEqual(800 - 8 * 1.25 + 0.01);
    expect(rect.bottom).toBeLessThanOrEqual(600 - 8 * 1.25 + 0.01);

    const [sam, riley, alex] = ["sam", "riley", "alex"].map((name) => within(menu).getByRole("menuitem", { name }));
    expect(sam).toHaveFocus();
    for (const expected of [riley, alex, sam]) { await user.keyboard("{ArrowDown}"); expect(expected).toHaveFocus(); }
    await user.keyboard("{ArrowUp}"); expect(alex).toHaveFocus();
    await user.keyboard("{Home}"); expect(sam).toHaveFocus();
    await user.keyboard("{End}"); expect(alex).toHaveFocus();

    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu", { name: "Reviewers" })).toBeNull();
    expect(opener).toHaveFocus();

    await user.click(opener);
    await user.click(within(screen.getByRole("menu", { name: "Reviewers" })).getByRole("menuitem", { name: "riley" }));
    expect(save).toHaveBeenCalledWith(["riley"], []);
    expect(opener).toHaveFocus();
  });

  it("respects read-only capabilities, closes without stranding focus when editable flips false, and isolates reads", async () => {
    const reload = vi.fn();
    const user = userEvent.setup();
    server.labelCandidates = [{ name: "triage", description: null }, { name: "bug", description: null }];

    const view = render(
      <main tabIndex={-1}>
        <PullHost.Provider value={{ ...hostDetail(["labels"]), forge: "forgejo" }}>
          <PullPeople projectId="p" current={hostDetail(["labels"])} reload={reload} />
        </PullHost.Provider>
      </main>,
    );
    expect(screen.getByText("example-reviewer")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Change reviewers" })).toBeNull();
    expect(server.calls("GET", "/api/projects/p/pulls/reviewers")).toHaveLength(0);

    await user.click(screen.getByRole("button", { name: "Change labels" }));
    expect(await within(screen.getByRole("menu", { name: "Labels" })).findByRole("menuitem", { name: "bug" })).toBeInTheDocument();

    // Flipping editable true -> false while open closes menu and avoids stranding focus on document.body.
    view.rerender(
      <main tabIndex={-1}>
        <PullHost.Provider value={{ ...hostDetail([]), forge: "forgejo" }}>
          <PullPeople projectId="p" current={hostDetail([])} reload={reload} />
        </PullHost.Provider>
      </main>,
    );
    expect(screen.queryByRole("menu", { name: "Labels" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Change labels" })).toBeNull();
    expect(document.activeElement).not.toBe(document.body);
    view.unmount();

    server.fail("GET", "/api/projects/p/pulls/reviewers", 503, "unavailable", "Reviewers down");
    render(
      <PullHost.Provider value={hostDetail(["reviewers", "labels"])}>
        <PullPeople projectId="p" current={hostDetail(["reviewers", "labels"])} reload={reload} />
      </PullHost.Provider>,
    );
    await user.click(screen.getByRole("button", { name: "Change reviewers" }));
    expect(await within(screen.getByRole("menu", { name: "Reviewers" })).findByRole("alert")).toHaveTextContent("Couldn’t load reviewers.");
    await user.keyboard("{Escape}");
    await user.click(screen.getByRole("button", { name: "Change labels" }));
    expect(await within(screen.getByRole("menu", { name: "Labels" })).findByRole("menuitem", { name: "bug" })).toBeInTheDocument();
  });

  it.each(["reviewers-first", "labels-first"] as const)(
    "keeps the first open menu anchored across layout shifts while both candidate reads are pending (%s, UX-588)",
    async (order) => {
      const callbacks = new Set<() => void>();
      vi.stubGlobal("ResizeObserver", class {
        private cb: () => void;
        constructor(cb: () => void) { this.cb = cb; callbacks.add(cb); }
        observe() {}
        disconnect() { callbacks.delete(this.cb); }
      });
      const notifyResize = () => act(() => { for (const cb of [...callbacks]) cb(); });

      const pendingReviewers = server.defer("GET", "/api/projects/p/pulls/reviewers", { once: true });
      const pendingLabels = server.defer("GET", "/api/projects/p/pulls/labels", { once: true });

      let reviewerRect = new DOMRect(90, 200, 35, 35);
      let labelRect = new DOMRect(90, 260, 35, 35);
      vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
        const label = this.getAttribute("aria-label");
        if (label === "Change reviewers") return reviewerRect;
        if (label === "Change labels") return labelRect;
        return new DOMRect(0, 0, 0, 0);
      });

      const user = userEvent.setup();
      render(
        <main tabIndex={-1}>
          <PullHost.Provider value={hostDetail(["reviewers", "labels"])}>
            <PullPeople projectId="p" current={hostDetail(["reviewers", "labels"])} reload={vi.fn()} />
          </PullHost.Provider>
        </main>,
      );

      const firstTitle = order === "reviewers-first" ? "Reviewers" : "Labels";
      const secondTitle = order === "reviewers-first" ? "Labels" : "Reviewers";
      const firstOpener = screen.getByRole("button", { name: `Change ${firstTitle.toLowerCase()}` });
      const secondOpener = screen.getByRole("button", { name: `Change ${secondTitle.toLowerCase()}` });
      const firstRead = order === "reviewers-first" ? pendingReviewers : pendingLabels;
      const secondRead = order === "reviewers-first" ? pendingLabels : pendingReviewers;
      const firstPayload = order === "reviewers-first"
        ? [{ name: "example-reviewer" }, { name: "reviewer-b" }]
        : [{ name: "triage", description: null }, { name: "bug", description: null }];
      const secondPayload = order === "reviewers-first"
        ? [{ name: "triage", description: null }, { name: "bug", description: null }]
        : [{ name: "example-reviewer" }, { name: "reviewer-b" }];

      firstOpener.focus();
      await user.keyboard("{Enter}");
      const firstMenu = screen.getByRole("menu", { name: firstTitle });
      expect(firstMenu).toHaveFocus();
      expect(firstMenu).toHaveStyle({ top: order === "reviewers-first" ? "239px" : "299px" });

      // Simulate sibling/page cards shifting the opener while both reads are pending and as options arrive.
      if (order === "reviewers-first") reviewerRect = new DOMRect(90, 330, 35, 35);
      else labelRect = new DOMRect(90, 390, 35, 35);
      notifyResize();
      expect(screen.getByRole("menu", { name: firstTitle })).toBe(firstMenu);
      expect(firstMenu).toHaveStyle({ top: order === "reviewers-first" ? "369px" : "429px" });

      await act(async () => { firstRead.resolveJson(firstPayload); });
      notifyResize();

      expect(screen.getByRole("menu", { name: firstTitle })).toBe(firstMenu);
      expect(firstMenu).not.toHaveAttribute("inert");
      expect(firstMenu).not.toHaveAttribute("data-closing");
      expect(firstOpener).toHaveAttribute("aria-expanded", "true");
      expect(within(firstMenu).getByRole("menuitem", { name: firstPayload[0]!.name })).toHaveFocus();
      expect(server.calls("POST", "/api/projects/p/pulls/205/reviewers")).toHaveLength(0);
      expect(server.calls("POST", "/api/projects/p/pulls/205/labels")).toHaveLength(0);

      // Resolving the sibling read while the first menu is still open keeps it open and oriented.
      await user.keyboard("{ArrowDown}");
      expect(within(firstMenu).getByRole("menuitem", { name: firstPayload[1]!.name })).toHaveFocus();
      await act(async () => { secondRead.resolveJson(secondPayload); });
      notifyResize();
      expect(screen.getByRole("menu", { name: firstTitle })).toBe(firstMenu);
      expect(within(firstMenu).getByRole("menuitem", { name: firstPayload[1]!.name })).toHaveFocus();

      await user.keyboard("{Escape}");
      expect(screen.queryByRole("menu", { name: firstTitle })).toBeNull();
      expect(firstOpener).toHaveFocus();

      // Opening the second menu also works and stays anchored across shifts.
      secondOpener.focus();
      await user.keyboard("{Enter}");
      const secondMenu = screen.getByRole("menu", { name: secondTitle });
      expect(within(secondMenu).getByRole("menuitem", { name: secondPayload[0]!.name })).toHaveFocus();
      if (order === "reviewers-first") labelRect = new DOMRect(110, 310, 35, 35);
      else reviewerRect = new DOMRect(110, 250, 35, 35);
      notifyResize();
      expect(secondMenu).toHaveStyle({ left: "110px", top: order === "reviewers-first" ? "349px" : "289px" });
      await user.keyboard("{Escape}");
      expect(secondOpener).toHaveFocus();
    },
  );

  it("tracks scroll and viewport resize while dismissing on outside click or genuine target removal", async () => {
    let rect = new DOMRect(120, 240, 30, 30);
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      return this.getAttribute("aria-label") === "Change reviewers" ? rect : new DOMRect(0, 0, 0, 0);
    });
    const user = userEvent.setup();
    render(
      <main tabIndex={-1}>
        <PullHost.Provider value={hostDetail(["reviewers"])}>
          <PullPeople projectId="p" current={hostDetail(["reviewers"])} reload={vi.fn()} />
        </PullHost.Provider>
      </main>,
    );

    const opener = screen.getByRole("button", { name: "Change reviewers" });
    await user.click(opener);
    const menu = await screen.findByRole("menu", { name: "Reviewers" });
    expect(menu).toHaveStyle({ left: "120px", top: "274px" });

    rect = new DOMRect(140, 180, 30, 30);
    fireEvent.scroll(document);
    expect(menu).toHaveStyle({ left: "140px", top: "214px" });

    rect = new DOMRect(160, 220, 30, 30);
    fireEvent(window, new Event("resize"));
    expect(menu).toHaveStyle({ left: "160px", top: "254px" });
    expect(menu).not.toHaveAttribute("inert");

    // Outside click still dismisses.
    fireEvent.pointerDown(document.body);
    expect(menu).toHaveAttribute("inert");
    await act(async () => { await new Promise((r) => setTimeout(r, 250)); });
    expect(screen.queryByRole("menu", { name: "Reviewers" })).toBeNull();

    // Genuine target disappearance from DOM dismisses cleanly without stranding focus on body.
    await user.click(opener);
    const menu2 = await screen.findByRole("menu", { name: "Reviewers" });
    await act(async () => { opener.remove(); });
    expect(menu2).toHaveAttribute("inert");
    expect(document.activeElement).not.toBe(document.body);
  });
});
