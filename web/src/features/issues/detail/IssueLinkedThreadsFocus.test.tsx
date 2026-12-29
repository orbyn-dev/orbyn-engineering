import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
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
