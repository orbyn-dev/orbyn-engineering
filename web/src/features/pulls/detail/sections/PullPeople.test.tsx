import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../../api/client";
import type { PullRequestDetail } from "../../../../api/types";
import { useUi } from "../../../../product/state/ui";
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

beforeEach(() => {
  useUi.setState({ toasts: [], drafts: {} });
  server = createPullsServer();
});

describe("PullPeople / People picker states (UX-586)", () => {
  it("shows loading status while pending, stays open as candidates arrive, and moves focus to the first option", async () => {
    const pending = deferred<{ name: string }[]>();
    const { user, save, opener } = renderPeople("Reviewers", ["sam"], () => pending.promise);

    await user.click(opener);
    const menu = screen.getByRole("menu", { name: "Reviewers" });
    expect(menu).toHaveAttribute("aria-busy", "true");
    expect(menu).toHaveFocus();
    expect(within(menu).getByRole("status")).toHaveTextContent("Loading reviewers…");
    expect(save).not.toHaveBeenCalled();

    await user.keyboard("{ArrowDown}{ArrowUp}");
    expect(menu).toHaveFocus();

    await act(async () => { pending.resolve([{ name: "sam" }, { name: "riley" }, { name: "alex" }]); });
    expect(screen.getByRole("menu", { name: "Reviewers" })).toBe(menu);
    expect(menu).not.toHaveAttribute("aria-busy");
    expect(within(menu).queryByRole("status")).toBeNull();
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
    expect(menu).toHaveFocus();

    const outside = screen.getByRole("button", { name: "Outside control" });
    outside.focus();
    await act(async () => { pending.resolve([{ name: "bug" }, { name: "triage" }]); });

    expect(within(menu).getByRole("menuitem", { name: "bug" })).toBeInTheDocument();
    expect(outside).toHaveFocus();
  });

  it("distinguishes empty responses from loading and restores opener focus on Escape", async () => {
    const pending = deferred<{ name: string }[]>();
    const { user, opener } = renderPeople("Labels", ["triage"], () => pending.promise);

    await user.click(opener);
    const menu = screen.getByRole("menu", { name: "Labels" });
    expect(within(menu).getByRole("status")).toHaveTextContent("Loading labels…");

    await act(async () => { pending.resolve([]); });
    expect(within(menu).getByRole("status")).toHaveTextContent("No labels available");
    expect(menu).toHaveFocus();
    expect(screen.getByText("triage")).toBeInTheDocument();

    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu", { name: "Labels" })).toBeNull();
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
    expect(menu).toHaveAttribute("aria-busy", "true");
    expect(within(menu).getByRole("status")).toHaveTextContent("Loading reviewers…");
    expect(document.activeElement).not.toBe(document.body);
    expect(menu.contains(document.activeElement)).toBe(true);

    await act(async () => { second.reject(new ApiFailure("unavailable", "Still down", 503)); });
    expect(within(menu).getByRole("alert")).toHaveTextContent("Couldn’t load reviewers. Still down");
    expect(within(menu).getByRole("menuitem", { name: "Retry" })).toHaveFocus();

    await user.click(within(menu).getByRole("menuitem", { name: "Retry" }));
    expect(load).toHaveBeenCalledTimes(3);
    expect(menu.contains(document.activeElement)).toBe(true);

    await act(async () => { third.resolve([{ name: "sam" }, { name: "riley" }]); });
    expect(within(menu).getByRole("menuitem", { name: "sam" })).toHaveFocus();
    expect(save).not.toHaveBeenCalled();
  });

  it("supports arrow wraparound navigation, Home/End, Escape restoration, and toggling assignments", async () => {
    const { user, save, opener } = renderPeople("Reviewers", ["sam"], async () => [{ name: "sam" }, { name: "riley" }, { name: "alex" }]);
    opener.focus();
    await user.keyboard("{Enter}");

    const menu = await screen.findByRole("menu", { name: "Reviewers" });
    const [sam, riley, alex] = ["sam", "riley", "alex"].map((name) => within(menu).getByRole("menuitem", { name }));
    expect(sam).toHaveFocus();

    for (const expected of [riley, alex, sam]) {
      await user.keyboard("{ArrowDown}");
      expect(expected).toHaveFocus();
    }
    await user.keyboard("{ArrowUp}");
    expect(alex).toHaveFocus();
    await user.keyboard("{Home}");
    expect(sam).toHaveFocus();
    await user.keyboard("{End}");
    expect(alex).toHaveFocus();

    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu", { name: "Reviewers" })).toBeNull();
    expect(opener).toHaveFocus();
    expect(save).not.toHaveBeenCalled();

    await user.click(opener);
    await user.click(within(screen.getByRole("menu", { name: "Reviewers" })).getByRole("menuitem", { name: "riley" }));
    expect(save).toHaveBeenCalledWith(["riley"], []);
    expect(opener).toHaveFocus();
  });

  it("isolates reviewer and label reads and respects read-only capabilities without fetching candidates", async () => {
    const reload = vi.fn();
    const readonly = render(
      <PullHost.Provider value={{ ...hostDetail([]), forge: "forgejo" }}>
        <PullPeople projectId="p" current={hostDetail([])} reload={reload} />
      </PullHost.Provider>,
    );
    await act(async () => void (await Promise.resolve()));
    expect(screen.getByText("example-reviewer")).toBeInTheDocument();
    expect(screen.getByText("triage")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Change reviewers" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Change labels" })).toBeNull();
    expect(server.calls("GET", "/api/projects/p/pulls/reviewers")).toHaveLength(0);
    expect(server.calls("GET", "/api/projects/p/pulls/labels")).toHaveLength(0);
    readonly.unmount();

    server.labelCandidates = [{ name: "triage", description: null }, { name: "bug", description: null }];
    const user = userEvent.setup();
    const labelsOnly = render(
      <PullHost.Provider value={{ ...hostDetail(["labels"]), forge: "forgejo" }}>
        <PullPeople projectId="p" current={hostDetail(["labels"])} reload={reload} />
      </PullHost.Provider>,
    );
    expect(screen.queryByRole("button", { name: "Change reviewers" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Change labels" }));
    expect(await within(screen.getByRole("menu", { name: "Labels" })).findByRole("menuitem", { name: "bug" })).toBeInTheDocument();
    expect(server.calls("GET", "/api/projects/p/pulls/reviewers")).toHaveLength(0);
    expect(server.calls("GET", "/api/projects/p/pulls/labels")).toHaveLength(1);
    labelsOnly.unmount();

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
});
