import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createIssuesMock, issueFixtures } from "../../../../mock/issues";
import type { Project, Thread } from "../../../api/types";
import { QueueScope } from "../../../lib/useQueueReturn";
import { useWorkspace } from "../../../product/state/workspace";
import { setIssuesApi } from "../api";
import type { IssueRef } from "../contract";
import { resetIssueLinks } from "../model/links";
import { IssueDetail } from "./IssueDetail";

const project = { id: "p1", name: "orbyn-engineering", path: "/work/orbyn" } as Project;
const thread = (id: string, title: string) =>
  ({
    id,
    project_id: "p1",
    title,
    engine: "claude",
    model: null,
    cwd: "/",
    worktree: null,
    skill_profile: null,
    active_run: null,
    last_run_state: null,
    created_at: "2026-11-20T10:00:00Z",
    updated_at: new Date(Date.now() - 3 * 86_400_000).toISOString(),
  }) as Thread;
const refOf = (key: string): IssueRef => {
  const one = issueFixtures().find((issue) => issue.key === key)!;
  return {
    tracker: one.tracker,
    scope: one.scope,
    key: one.key,
    display_key: one.display_key,
    title: one.title,
    state: one.state,
    labels: one.labels,
  };
};

const renderIssue = (props?: { cacheScope?: string; host?: string | null }) =>
  render(
    <QueueScope>
      <IssueDetail tracker="github" scope="orbyn-dev/orbyn-engineering" issueKey="412" {...props} />
    </QueueScope>,
  );

beforeEach(() => {
  resetIssueLinks();
  window.location.hash = "#/issues/github/orbyn-dev%2Forbyn-engineering/412";
  useWorkspace.setState({
    projects: { data: [project], error: null, loading: false },
    threads: { "thread-1": thread("thread-1", "Fix login redirect") },
  });
});

afterEach(() => {
  setIssuesApi(null);
  window.location.hash = "";
  document.documentElement.style.removeProperty("zoom");
  document.documentElement.scrollTop = 0;
  vi.restoreAllMocks();
});

it("restores focus to the first linked thread on keyboard Retry without auto-navigating", async () => {
  useWorkspace.setState({
    threads: {
      "thread-1": thread("thread-1", "Fix login redirect"),
      "thread-2": thread("thread-2", "Try cookie-based redirect"),
    },
  });
  const mock = createIssuesMock({ links: { "thread-1": [refOf("412")], "thread-2": [refOf("412")] } });
  mock.failNext("links");
  setIssuesApi(mock);
  const scrollIntoView = vi.fn();
  const originalScroll = Element.prototype.scrollIntoView;
  Element.prototype.scrollIntoView = scrollIntoView;
  try {
    const user = userEvent.setup();
    renderIssue();
    const card = await screen.findByRole("group", { name: "Linked threads" });
    const retry = await within(card).findByRole("button", { name: "Retry" });
    expect(retry).toHaveStyle({ scrollMarginBlock: "12px" });
    retry.focus();
    expect(retry).toHaveFocus();
    scrollIntoView.mockClear();
    await user.keyboard("{Enter}");
    const first = await within(card).findByRole("link", { name: /Fix login redirect/ });
    const second = within(card).getByRole("link", { name: /Try cookie-based redirect/ });
    const linkBtn = within(card).getByRole("button", { name: "Link to a thread…" });
    await waitFor(() => expect(within(card).queryByRole("button", { name: "Retry" })).toBeNull());
    expect(first).toHaveFocus();
    expect(first).toHaveStyle({ scrollMarginBlock: "12px" });
    expect(second).toHaveStyle({ scrollMarginBlock: "12px" });
    expect(linkBtn).toHaveStyle({ scrollMarginBlock: "12px" });
    expect(scrollIntoView).toHaveBeenCalledTimes(1);
    expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest" });
    expect(scrollIntoView.mock.instances[0]).toBe(first);
    expect(window.location.hash).toBe("#/issues/github/orbyn-dev%2Forbyn-engineering/412");
    await user.tab();
    expect(second).toHaveFocus();
    await user.tab();
    expect(linkBtn).toHaveFocus();
    await user.tab({ shift: true });
    expect(second).toHaveFocus();
    await user.tab({ shift: true });
    expect(first).toHaveFocus();
    await user.tab({ shift: true });
    expect(card.contains(document.activeElement)).toBe(false);
  } finally {
    Element.prototype.scrollIntoView = originalScroll;
  }
});

it("restores focus to the Linked threads heading when keyboard Retry recovers zero links", async () => {
  const mock = createIssuesMock({ links: {} });
  mock.failNext("links");
  setIssuesApi(mock);
  const user = userEvent.setup();
  renderIssue();
  const card = await screen.findByRole("group", { name: "Linked threads" });
  const retry = await within(card).findByRole("button", { name: "Retry" });
  retry.focus();
  await user.keyboard("{Enter}");
  await within(card).findByText("No thread is linked to this issue yet.");
  expect(within(card).queryByRole("button", { name: "Retry" })).toBeNull();
  const heading = within(card).getByRole("heading", { name: "Linked threads" });
  expect(heading).toHaveFocus();
  expect(heading).toHaveStyle({ scrollMarginBlock: "12px" });
  await user.tab();
  expect(within(card).getByRole("button", { name: "Link to a thread…" })).toHaveFocus();
});

it("keeps focus on Retry across a repeated failure and restores focus when the next Retry succeeds", async () => {
  const mock = createIssuesMock();
  mock.failNext("links");
  setIssuesApi(mock);
  const user = userEvent.setup();
  renderIssue();
  const card = await screen.findByRole("group", { name: "Linked threads" });
  const retry = await within(card).findByRole("button", { name: "Retry" });
  const realLinks = mock.links;
  let calls = 0;
  mock.links = () => {
    calls += 1;
    if (calls === 1) return Promise.reject(new Error("still down"));
    return realLinks();
  };
  retry.focus();
  await user.keyboard("{Enter}");
  await waitFor(() => expect(calls).toBe(1));
  expect(within(card).getByRole("button", { name: "Retry" })).toHaveFocus();
  await user.keyboard("{Enter}");
  const first = await within(card).findByRole("link", { name: /Fix login redirect/ });
  expect(first).toHaveFocus();
});

it("preserves deliberate focus moves made during a slow Linked threads retry", async () => {
  const mock = createIssuesMock();
  mock.failNext("links");
  setIssuesApi(mock);
  const user = userEvent.setup();
  renderIssue();
  const card = await screen.findByRole("group", { name: "Linked threads" });
  const retry = await within(card).findByRole("button", { name: "Retry" });
  const realLinks = mock.links;
  let release!: () => void;
  mock.links = () => new Promise((resolve) => { release = () => { void realLinks().then(resolve); }; });
  retry.focus();
  await user.keyboard("{Enter}");
  await user.tab();
  const linkBtn = within(card).getByRole("button", { name: "Link to a thread…" });
  expect(linkBtn).toHaveFocus();
  await act(async () => { release(); });
  expect(await within(card).findByRole("link", { name: /Fix login redirect/ })).toBeVisible();
  expect(within(card).queryByRole("button", { name: "Retry" })).toBeNull();
  expect(linkBtn).toHaveFocus();
});

it("restores focus to the first linked thread when retrying a failed post-link refresh", async () => {
  useWorkspace.setState({
    threads: {
      "thread-1": thread("thread-1", "Fix login redirect"),
      "thread-2": thread("thread-2", "Try cookie-based redirect"),
    },
  });
  const mock = createIssuesMock();
  setIssuesApi(mock);
  const user = userEvent.setup();
  renderIssue();
  const card = await screen.findByRole("group", { name: "Linked threads" });
  expect(await within(card).findByRole("link", { name: /Fix login redirect/ })).toBeVisible();
  await user.click(within(card).getByRole("button", { name: "Link to a thread…" }));
  const dialog = await screen.findByRole("dialog", { name: "Link a thread" });
  await user.click(within(dialog).getByRole("option", { name: /Try cookie-based redirect/ }));
  mock.failNext("links");
  await user.click(within(dialog).getByRole("button", { name: "Link" }));
  const retry = await within(card).findByRole("button", { name: "Retry" });
  retry.focus();
  await user.keyboard("{Enter}");
  const first = await within(card).findByRole("link", { name: /Fix login redirect/ });
  await waitFor(() => expect(within(card).queryByRole("button", { name: "Retry" })).toBeNull());
  expect(first).toHaveFocus();
  expect(within(card).getAllByRole("link")).toHaveLength(2);
});

it.each([
  ["standalone", {}],
  ["embedded", { host: "thread-1", cacheScope: "workspace-detail" }],
] as const)("reveals focused Link to a thread when delayed retry returns links (%s)", async (_label, props) => {
  useWorkspace.setState({
    threads: {
      "thread-1": thread("thread-1", "Fix login redirect"),
      "thread-2": thread("thread-2", "Try cookie-based redirect"),
    },
  });
  const mock = createIssuesMock({ links: { "thread-1": [refOf("412")], "thread-2": [refOf("412")] } });
  mock.failNext("links");
  setIssuesApi(mock);
  const scrollIntoView = vi.fn();
  const originalScroll = Element.prototype.scrollIntoView;
  Element.prototype.scrollIntoView = scrollIntoView;
  try {
    const user = userEvent.setup();
    renderIssue(props);
    const card = await screen.findByRole("group", { name: "Linked threads" });
    const retry = await within(card).findByRole("button", { name: "Retry" });
    const linkBtn = within(card).getByRole("button", { name: "Link to a thread…" });
    const realLinks = mock.links;
    let release!: () => void;
    mock.links = () => new Promise((resolve) => { release = () => { void realLinks().then(resolve); }; });

    linkBtn.focus();
    await user.tab({ shift: true });
    expect(retry).toHaveFocus();
    await user.keyboard("{Enter}");
    await user.tab();
    expect(linkBtn).toHaveFocus();

    scrollIntoView.mockClear();
    await act(async () => { release(); });
    const first = await within(card).findByRole("link", { name: /Fix login redirect/ });
    const second = within(card).getByRole("link", { name: /Try cookie-based redirect/ });
    expect(first).toBeVisible();
    expect(second).toBeVisible();
    expect(linkBtn).toHaveFocus();
    expect(linkBtn).toHaveStyle({ scrollMarginBlock: "12px" });
    expect(first).toHaveStyle({ scrollMarginBlock: "12px" });
    expect(second).toHaveStyle({ scrollMarginBlock: "12px" });
    expect(scrollIntoView).toHaveBeenCalledTimes(1);
    expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest" });
    expect(scrollIntoView.mock.instances[0]).toBe(linkBtn);

    await user.tab({ shift: true });
    expect(second).toHaveFocus();
    await user.tab({ shift: true });
    expect(first).toHaveFocus();
  } finally {
    Element.prototype.scrollIntoView = originalScroll;
  }
});

it("does not scroll or move focus when user moves focus outside Linked threads during delayed retry", async () => {
  useWorkspace.setState({
    threads: {
      "thread-1": thread("thread-1", "Fix login redirect"),
      "thread-2": thread("thread-2", "Try cookie-based redirect"),
    },
  });
  const mock = createIssuesMock({ links: { "thread-1": [refOf("412")], "thread-2": [refOf("412")] } });
  mock.failNext("links");
  setIssuesApi(mock);
  const scrollIntoView = vi.fn();
  const originalScroll = Element.prototype.scrollIntoView;
  Element.prototype.scrollIntoView = scrollIntoView;
  try {
    const user = userEvent.setup();
    renderIssue();
    const card = await screen.findByRole("group", { name: "Linked threads" });
    const retry = await within(card).findByRole("button", { name: "Retry" });
    const realLinks = mock.links;
    let release!: () => void;
    mock.links = () => new Promise((resolve) => { release = () => { void realLinks().then(resolve); }; });

    retry.focus();
    await user.keyboard("{Enter}");
    const comment = screen.getByRole("textbox", { name: "Comment" });
    comment.focus();
    expect(comment).toHaveFocus();

    scrollIntoView.mockClear();
    await act(async () => { release(); });
    expect(await within(card).findByRole("link", { name: /Fix login redirect/ })).toBeVisible();
    expect(comment).toHaveFocus();
    expect(scrollIntoView).not.toHaveBeenCalled();
  } finally {
    Element.prototype.scrollIntoView = originalScroll;
  }
});

it("reveals focused Link to a thread when a failed post-link refresh expands the list", async () => {
  useWorkspace.setState({
    threads: {
      "thread-1": thread("thread-1", "Fix login redirect"),
      "thread-2": thread("thread-2", "Try cookie-based redirect"),
    },
  });
  const mock = createIssuesMock();
  setIssuesApi(mock);
  const scrollIntoView = vi.fn();
  const originalScroll = Element.prototype.scrollIntoView;
  Element.prototype.scrollIntoView = scrollIntoView;
  try {
    const user = userEvent.setup();
    renderIssue();
    const card = await screen.findByRole("group", { name: "Linked threads" });
    expect(await within(card).findByRole("link", { name: /Fix login redirect/ })).toBeVisible();
    await user.click(within(card).getByRole("button", { name: "Link to a thread…" }));
    const dialog = await screen.findByRole("dialog", { name: "Link a thread" });
    await user.click(within(dialog).getByRole("option", { name: /Try cookie-based redirect/ }));
    mock.failNext("links");
    await user.click(within(dialog).getByRole("button", { name: "Link" }));
    const retry = await within(card).findByRole("button", { name: "Retry" });
    const linkBtn = within(card).getByRole("button", { name: "Link to a thread…" });

    const realLinks = mock.links;
    let release!: () => void;
    mock.links = () => new Promise((resolve) => { release = () => { void realLinks().then(resolve); }; });

    retry.focus();
    await user.keyboard("{Enter}");
    await user.tab();
    expect(linkBtn).toHaveFocus();

    scrollIntoView.mockClear();
    await act(async () => { release(); });
    await waitFor(() => expect(within(card).getAllByRole("link")).toHaveLength(2));
    expect(within(card).queryByRole("button", { name: "Retry" })).toBeNull();
    expect(linkBtn).toHaveFocus();
    expect(scrollIntoView).toHaveBeenCalledTimes(1);
    expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest" });
    expect(scrollIntoView.mock.instances[0]).toBe(linkBtn);
  } finally {
    Element.prototype.scrollIntoView = originalScroll;
  }
});

it("reveals restored Retry focus when known links grow while refresh remains failed", async () => {
  useWorkspace.setState({
    threads: {
      "thread-2": thread("thread-2", "Try cookie-based redirect"),
    },
  });
  const mock = createIssuesMock();
  setIssuesApi(mock);
  const scrollIntoView = vi.fn();
  const originalScroll = Element.prototype.scrollIntoView;
  Element.prototype.scrollIntoView = scrollIntoView;
  try {
    const user = userEvent.setup();
    renderIssue();
    const card = await screen.findByRole("group", { name: "Linked threads" });
    await within(card).findByText("No thread is linked to this issue yet.");
    await user.click(within(card).getByRole("button", { name: "Link to a thread…" }));
    const dialog = await screen.findByRole("dialog", { name: "Link a thread" });
    await user.click(within(dialog).getByRole("option", { name: /Try cookie-based redirect/ }));
    mock.failNext("links");
    await user.click(within(dialog).getByRole("button", { name: "Link" }));
    const retry = await within(card).findByRole("button", { name: "Retry" });
    retry.focus();
    expect(retry).toHaveFocus();

    scrollIntoView.mockClear();
    await act(async () => {
      useWorkspace.setState({
        threads: {
          "thread-1": thread("thread-1", "Fix login redirect"),
          "thread-2": thread("thread-2", "Try cookie-based redirect"),
        },
      });
    });

    expect(await within(card).findByRole("link", { name: /Fix login redirect/ })).toBeVisible();
    const restoredRetry = within(card).getByRole("button", { name: "Retry" });
    expect(restoredRetry).not.toBe(retry);
    expect(restoredRetry).toHaveFocus();
    expect(restoredRetry).toHaveStyle({ scrollMarginBlock: "12px" });
    expect(scrollIntoView).toHaveBeenCalledTimes(1);
    expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest" });
    expect(scrollIntoView.mock.instances[0]).toBe(restoredRetry);
  } finally {
    Element.prototype.scrollIntoView = originalScroll;
  }
});

// ---- Start a thread focus outline clearance (UX-630) ----

function withWindowSize(width: number, height: number, zoom: string, fn: () => Promise<void>) {
  const prevWidth = window.innerWidth;
  const prevHeight = window.innerHeight;
  Object.defineProperty(window, "innerWidth", { configurable: true, value: width });
  Object.defineProperty(window, "innerHeight", { configurable: true, value: height });
  if (zoom) document.documentElement.style.setProperty("zoom", zoom);
  else document.documentElement.style.removeProperty("zoom");
  return fn().finally(() => {
    Object.defineProperty(window, "innerWidth", { configurable: true, value: prevWidth });
    Object.defineProperty(window, "innerHeight", { configurable: true, value: prevHeight });
    document.documentElement.style.removeProperty("zoom");
    delete document.documentElement.dataset.input;
    document.documentElement.scrollTop = 0;
  });
}

async function withRects(entries: readonly [HTMLElement, DOMRect][], fn: () => Promise<void>) {
  const spies = entries.map(([el, rect]) => vi.spyOn(el, "getBoundingClientRect").mockReturnValue(rect));
  try {
    await fn();
  } finally {
    for (const spy of spies) spy.mockRestore();
  }
}

function renderMainIssue(extra?: ReactNode) {
  return render(
    <QueueScope>
      {extra}
      <main className="main" style={{ overflowY: "auto" }}>
        <IssueDetail tracker="github" scope="orbyn-dev/orbyn-engineering" issueKey="412" />
      </main>
    </QueueScope>,
  );
}

it.each([
  ["standalone", {}, { scrollMarginTop: "calc(var(--titlebar-h, 44px) + 12px)", scrollMarginBottom: "12px" }],
  ["embedded", { host: "thread-1", cacheScope: "workspace-detail" }, { scrollMarginBlock: "12px" }],
] as const)("reserves scroll-margin outline clearance on Start a thread (%s)", async (_label, props, expectedStyle) => {
  setIssuesApi(createIssuesMock());
  renderIssue(props);
  expect(await screen.findByRole("button", { name: "Start a thread" })).toHaveStyle(expectedStyle);
});

it("nudges scroll on Shift+Tab when Start a thread is flush or clipped at 1x, 0.875x, and 1.125x zoom", async () => {
  setIssuesApi(createIssuesMock());
  const user = userEvent.setup();
  renderMainIssue();
  const main = document.querySelector("main") as HTMLElement;
  const opener = await screen.findByRole("button", { name: "Start a thread" });
  const editDesc = await screen.findByRole("button", { name: "Edit description" });

  await withWindowSize(390, 844, "", async () => {
    main.scrollTop = 100;
    await withRects([[main, new DOMRect(0, 44, 390, 800)], [opener, new DOMRect(178, 44, 122, 44)]], async () => {
      editDesc.focus();
      await user.tab({ shift: true });
      expect(opener).toHaveFocus();
      expect(main.scrollTop).toBe(88);
    });
  });

  await withWindowSize(390, 844, "0.875", async () => {
    main.scrollTop = 100;
    await withRects([[main, new DOMRect(0, 38.5, 390, 700)], [opener, new DOMRect(155, 38.25, 106.5, 38.5)]], async () => {
      editDesc.focus();
      await user.tab({ shift: true });
      expect(opener).toHaveFocus();
      expect(main.scrollTop).toBe(87);
    });
  });

  await withWindowSize(599, 844, "1.125", async () => {
    main.scrollTop = 120;
    await withRects([[main, new DOMRect(0, -32.5, 599, 900)], [opener, new DOMRect(199, -0.25, 134.5, 49.5)]], async () => {
      editDesc.focus();
      await user.tab({ shift: true });
      expect(opener).toHaveFocus();
      expect(main.scrollTop).toBe(107);
    });
  });
});

it("nudges scroll on Shift+Tab past an overlapping fixed header or centered floating .titlebar button", async () => {
  setIssuesApi(createIssuesMock());
  const user = userEvent.setup();
  const { unmount } = renderMainIssue(<header style={{ position: "fixed", top: 0, left: 0, right: 0, height: "44px" }} />);
  let main = document.querySelector("main") as HTMLElement;
  let opener = await screen.findByRole("button", { name: "Start a thread" });
  let editDesc = await screen.findByRole("button", { name: "Edit description" });
  const fixedHeader = document.querySelector('header[style*="fixed"]') as HTMLElement;

  await withWindowSize(600, 844, "", async () => {
    main.scrollTop = 100;
    await withRects([[fixedHeader, new DOMRect(0, 0, 600, 44)], [main, new DOMRect(0, 0, 600, 844)], [opener, new DOMRect(199, 20, 122, 44)]], async () => {
      editDesc.focus();
      await user.tab({ shift: true });
      expect(opener).toHaveFocus();
      expect(main.scrollTop).toBe(64);
    });
  });

  unmount();
  renderMainIssue(<div className="titlebar" data-bar="float"><button type="button" className="tbi" aria-label="Forward" /></div>);
  const titlebar = document.querySelector(".titlebar") as HTMLElement;
  const floatBtn = titlebar.querySelector("button.tbi") as HTMLElement;
  main = document.querySelector("main") as HTMLElement;
  opener = await screen.findByRole("button", { name: "Start a thread" });
  editDesc = await screen.findByRole("button", { name: "Edit description" });

  await withWindowSize(1024, 844, "", async () => {
    main.scrollTop = 100;
    await withRects(
      [[titlebar, new DOMRect(0, 0, 1024, 44)], [floatBtn, new DOMRect(180, 8, 28, 28)], [main, new DOMRect(0, 0, 1024, 800)], [opener, new DOMRect(199, 20, 122, 44)]],
      async () => {
        editDesc.focus();
        await user.tab({ shift: true });
        expect(opener).toHaveFocus();
        expect(main.scrollTop).toBe(72);
      },
    );
  });
});

it("nudges root scroll on Shift+Tab in the embedded host when zoom clips Start a thread against the viewport top", async () => {
  setIssuesApi(createIssuesMock());
  const user = userEvent.setup();
  render(
    <QueueScope>
      <div className="iss-workspace-detail" style={{ overflowY: "auto" }}>
        <IssueDetail tracker="github" scope="orbyn-dev/orbyn-engineering" issueKey="412" host="thread-1" cacheScope="workspace-detail" />
      </div>
    </QueueScope>,
  );
  const detailPane = document.querySelector(".iss-workspace-detail") as HTMLElement;
  const opener = await screen.findByRole("button", { name: "Start a thread" });
  const editDesc = await screen.findByRole("button", { name: "Edit description" });

  await withWindowSize(1024, 855, "1.125", async () => {
    detailPane.scrollTop = 0;
    document.documentElement.scrollTop = 93;
    await withRects([[detailPane, new DOMRect(252, -93, 772, 855)], [opener, new DOMRect(707.5, 0.375, 120.5, 31.5)]], async () => {
      editDesc.focus();
      await user.tab({ shift: true });
      expect(opener).toHaveFocus();
      expect(detailPane.scrollTop).toBe(0);
      expect(document.documentElement.scrollTop).toBe(79);
    });
  });
});

it("never scrolls on pointer click, forward Tab, already-clear focus, or focus elsewhere", async () => {
  setIssuesApi(createIssuesMock());
  const user = userEvent.setup();
  renderMainIssue();
  const main = document.querySelector("main") as HTMLElement;
  const openExternal = await screen.findByRole("link", { name: "Open on GitHub" });
  const opener = screen.getByRole("button", { name: "Start a thread" });
  const editDesc = await screen.findByRole("button", { name: "Edit description" });

  await withWindowSize(390, 844, "", async () => {
    main.scrollTop = 100;
    await withRects([[main, new DOMRect(0, 44, 390, 800)], [opener, new DOMRect(178, 232, 122, 44)]], async () => {
      openExternal.focus();
      await user.tab();
      expect(opener).toHaveFocus();
      expect(main.scrollTop).toBe(100);
    });

    await withRects([[main, new DOMRect(0, 44, 390, 800)], [opener, new DOMRect(178, 60, 122, 44)]], async () => {
      editDesc.focus();
      await user.tab({ shift: true });
      expect(opener).toHaveFocus();
      expect(main.scrollTop).toBe(100);
    });

    await withRects([[main, new DOMRect(0, 44, 390, 800)], [opener, new DOMRect(178, 44, 122, 44)]], async () => {
      editDesc.focus();
      opener.dispatchEvent(new FocusEvent("focusin", { bubbles: true }));
      expect(editDesc).toHaveFocus();
      expect(main.scrollTop).toBe(100);

      document.documentElement.dataset.input = "pointer";
      opener.focus();
      expect(main.scrollTop).toBe(100);
      delete document.documentElement.dataset.input;

      editDesc.focus();
      await user.click(opener);
      expect(main.scrollTop).toBe(100);
    });
  });
});
