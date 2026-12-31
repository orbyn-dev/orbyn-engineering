import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../../api/client";
import { pullsApi } from "../../../../api/pulls";
import type { Project, PullFile } from "../../../../api/types";
import { useAsync } from "../../../../lib/useAsync";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { PullCode } from "../PullCode";

const file = (over: Partial<PullFile> = {}): PullFile => ({
  path: "auth/login.ts",
  previous_path: null,
  status: "modified",
  additions: 2,
  deletions: 1,
  patch: "@@ -1,3 +1,3 @@\n const next = query.next\n-old\n+new\n return next",
  viewed: false,
  viewed_synced: false,
  ...over,
});

const files = () => [
  file(),
  file({
    path: "auth/logout.ts",
    additions: 0,
    deletions: 1,
    patch: null,
    viewed: true,
    viewed_synced: true,
  }),
];

function Shared({ load }: { load: () => Promise<PullFile[]> }) {
  const read = useAsync("pull-code-revision-test-files", load);
  return <PullCode review={{ head: "abc", reject: () => false }} projectId="p" number={7} shared={read} onReviewed={vi.fn()} />;
}

const project = (over: Partial<Project> = {}): Project => ({
  id: "p",
  name: "proj",
  path: "/p",
  trusted: true,
  is_git: true,
  created_at: "2026-01-01T00:00:00Z",
  managed: false,
  scratch: false,
  ...over,
});

const commits = [
  { sha: "abc1234def", message: "Guard the redirect", author: "sam", committed_at: null },
  { sha: "fed5678abc", message: "Add the test", author: "sam", committed_at: null },
];

beforeEach(() => {
  window.location.hash = "";
  useUi.setState({ toasts: [], panelOpen: false, panelTab: null, panelTabOrder: ["diff"] });
  useWorkspace.setState({ projects: { loading: false, data: [project()], error: null } });
  vi.spyOn(pullsApi, "revisions").mockResolvedValue(commits);
  vi.spyOn(pullsApi, "files").mockResolvedValue([]);
  vi.spyOn(pullsApi, "projectRepos").mockResolvedValue([]);
});

afterEach(() => vi.restoreAllMocks());

describe("UX-611: PullCode Revision focus during loading and recovery", () => {
  it("keeps Revision mounted and focused through loading and settle across commits and All changes", async () => {
    const pending: Array<(rows: PullFile[]) => void> = [];
    vi.spyOn(pullsApi, "commitFiles").mockImplementation(
      () => new Promise<PullFile[]>((resolve) => { pending.push(resolve); }),
    );
    const allFilesPending: Array<(rows: PullFile[]) => void> = [];
    vi.mocked(pullsApi.files).mockImplementation(
      () => new Promise<PullFile[]>((resolve) => { allFilesPending.push(resolve); }),
    );
    const user = userEvent.setup();
    render(<PullCode projectId="p" number={7} onReviewed={vi.fn()} />);
    await act(async () => allFilesPending.shift()?.(files()));
    await screen.findByText("auth/login.ts");

    const select = await screen.findByRole("button", { name: "Revision" });
    select.focus();
    expect(select).toHaveFocus();

    // Select commit 1 via keyboard.
    await user.keyboard("{Enter}{ArrowDown}{Enter}");
    expect(screen.getByRole("status")).toHaveTextContent("Loading files");
    expect(screen.getByRole("button", { name: "Revision" })).toBe(select);
    expect(select).toHaveFocus();

    await act(async () => pending.shift()?.([file({ path: "commit-one.ts", viewed: false })]));
    expect(await screen.findByText("commit-one.ts")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Revision" })).toBe(select);
    expect(select).toHaveFocus();

    // Select commit 2 via keyboard.
    await user.keyboard("{Enter}{ArrowDown}{Enter}");
    expect(screen.getByRole("status")).toHaveTextContent("Loading files");
    expect(screen.getByRole("button", { name: "Revision" })).toBe(select);
    expect(select).toHaveFocus();

    await act(async () => pending.shift()?.([file({ path: "commit-two.ts", viewed: false })]));
    expect(await screen.findByText("commit-two.ts")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Revision" })).toBe(select);
    expect(select).toHaveFocus();

    // Switch back to All changes via keyboard (even when All changes reloads).
    await user.keyboard("{Enter}{Home}{Enter}");
    expect(screen.getByRole("status")).toHaveTextContent("Loading files");
    expect(screen.getByRole("button", { name: "Revision" })).toBe(select);
    expect(select).toHaveFocus();

    await act(async () => allFilesPending.shift()?.(files()));
    expect(await screen.findByText("auth/login.ts")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Revision" })).toBe(select);
    expect(select).toHaveFocus();
  });

  it("shows error recovery with Retry and All changes while keeping Revision reachable", async () => {
    vi.spyOn(pullsApi, "commitFiles")
      .mockRejectedValueOnce(new ApiFailure("http_error", "Commit files unavailable.", 502))
      .mockResolvedValueOnce([file({ path: "commit-one.ts", viewed: false })])
      .mockRejectedValueOnce(new ApiFailure("http_error", "Second commit unavailable.", 502));
    const user = userEvent.setup();
    render(<Shared load={async () => files()} />);
    await screen.findByText("auth/login.ts");

    const select = await screen.findByRole("button", { name: "Revision" });
    select.focus();
    await user.keyboard("{Enter}{ArrowDown}{Enter}");

    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn't load the files");
    expect(screen.getByText("Commit files unavailable.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Revision" })).toBe(select);
    expect(select).toHaveFocus();

    // Retry is reachable via Tab, Shift+Tab returns to Revision, and Retry recovers.
    await user.tab();
    const retry = screen.getByRole("button", { name: "Retry" });
    expect(retry).toHaveFocus();
    await user.tab({ shift: true });
    expect(select).toHaveFocus();
    await user.tab();
    expect(retry).toHaveFocus();
    await user.click(retry);

    expect(await screen.findByText("commit-one.ts")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Revision" })).toBe(select);

    // On a second commit failure, Revision stays reachable to switch back to All changes.
    select.focus();
    await user.keyboard("{Enter}{ArrowDown}{Enter}");
    expect(await screen.findByText("Second commit unavailable.")).toBeInTheDocument();
    expect(select).toHaveFocus();
    await user.keyboard("{Enter}{Home}{Enter}");
    expect(await screen.findByText("auth/login.ts")).toBeInTheDocument();
    expect(select).toHaveFocus();
  });

  it("preserves a deliberate focus move made while commit files are loading", async () => {
    let finishCommit: (rows: PullFile[]) => void = () => undefined;
    vi.spyOn(pullsApi, "commitFiles").mockImplementation(
      () => new Promise<PullFile[]>((resolve) => { finishCommit = resolve; }),
    );
    const user = userEvent.setup();
    render(
      <>
        <Shared load={async () => files()} />
        <button type="button">Outside control</button>
      </>,
    );
    await screen.findByText("auth/login.ts");

    const select = await screen.findByRole("button", { name: "Revision" });
    select.focus();
    await user.keyboard("{Enter}{ArrowDown}{Enter}");
    expect(screen.getByRole("status")).toHaveTextContent("Loading files");
    expect(select).toHaveFocus();

    await user.tab();
    const outside = screen.getByRole("button", { name: "Outside control" });
    expect(outside).toHaveFocus();

    await act(async () => finishCommit([file({ path: "commit-one.ts", viewed: false })]));
    expect(await screen.findByText("commit-one.ts")).toBeInTheDocument();
    expect(outside).toHaveFocus();
  });
});

describe("UX-610: PullCode Revision bounds and truncation with long commit titles", () => {
  const longMessage = "Add documentation for keyboard navigation and screen reader access to the controls";
  const longCommits = [
    { sha: "aaaaaaa111", message: "Adjust header", author: "sam", committed_at: null },
    { sha: "fed5678abc", message: longMessage, author: "sam", committed_at: null },
  ];

  it("keeps All changes, short title, and very long title accessible with trigger title, non-shrinking short SHA suffix, and working file filter", async () => {
    vi.mocked(pullsApi.revisions).mockResolvedValue(longCommits);
    vi.spyOn(pullsApi, "commitFiles").mockImplementation(async (_p, sha) =>
      sha === "aaaaaaa111" ? [file({ path: "header.ts", viewed: false })] : [file({ path: "docs.ts", viewed: false })],
    );
    const user = userEvent.setup();
    render(<Shared load={async () => files()} />);
    await screen.findByText("auth/login.ts");

    const select = await screen.findByRole("button", { name: "Revision" });
    const wrapper = select.closest<HTMLElement>(".pull-revision");
    expect(wrapper).not.toBeNull();
    expect(wrapper?.closest(".pull-files")).not.toBeNull();
    expect(wrapper).not.toHaveAttribute("title");
    expect(select).toHaveAttribute("title", "All changes");
    expect(select).toHaveAccessibleDescription("Selected revision: All changes");
    expect(select.querySelector(".native-select-value")).toHaveTextContent("All changes");
    expect(select.querySelector(".native-select-suffix")).toBeNull();
    expect(select.querySelector(".native-select-chevron")).not.toBeNull();

    // Keyboard select short commit title.
    select.focus();
    await user.keyboard("{Enter}{ArrowDown}{Enter}");
    expect(await screen.findByText("header.ts")).toBeInTheDocument();
    const shortLabel = "1. Adjust header (aaaaaaa)";
    expect(select.querySelector(".native-select-value")).toHaveTextContent("1. Adjust header");
    expect(select.querySelector(".native-select-suffix")?.textContent).toBe(" (aaaaaaa)");
    expect(select.textContent).toBe(shortLabel);
    expect(select).toHaveAttribute("title", shortLabel);
    expect(wrapper).not.toHaveAttribute("title");
    expect(select).toHaveAccessibleDescription(`Selected revision: ${shortLabel}`);
    expect(select).toHaveFocus();

    // Pointer select very long commit title; dropdown option preserves verbatim text.
    const longLabel = `2. ${longMessage} (fed5678)`;
    await user.click(select);
    expect(screen.getAllByRole("option").map((option) => option.textContent)).toEqual([
      "All changes",
      shortLabel,
      longLabel,
    ]);
    await user.click(screen.getByRole("option", { name: longLabel }));
    expect(await screen.findByText("docs.ts")).toBeInTheDocument();
    expect(select.querySelector(".native-select-value")).toHaveTextContent(`2. ${longMessage}`);
    expect(select.querySelector(".native-select-suffix")?.textContent).toBe(" (fed5678)");
    expect(select.querySelector(".native-select-chevron")).not.toBeNull();
    expect(select.textContent).toBe(longLabel);
    expect(select).toHaveAttribute("title", longLabel);
    expect(wrapper).not.toHaveAttribute("title");
    expect(select).toHaveAccessibleDescription(`Selected revision: ${longLabel}`);

    // Adjacent file filter stays mounted and usable while a long commit title is active.
    const filter = screen.getByRole("textbox", { name: "Filter files" });
    expect(filter.closest(".pull-filter")).not.toBeNull();
    await user.type(filter, "docs");
    expect(screen.getByText("docs.ts")).toBeInTheDocument();
    await user.clear(filter);

    // Reverse selection back to short title and All changes.
    await user.click(select);
    await user.click(screen.getByRole("option", { name: shortLabel }));
    expect(await screen.findByText("header.ts")).toBeInTheDocument();
    await user.keyboard("{Enter}{Home}{Enter}");
    expect(await screen.findByText("auth/login.ts")).toBeInTheDocument();
    expect(select).toHaveAttribute("title", "All changes");
    expect(select.querySelector(".native-select-suffix")).toBeNull();
  });

  it("enforces bounded width, non-shrinking suffix/chevron, and ellipsis truncation in pulls-code.css and native.css", () => {
    const pullsCodeCss = readFileSync(resolve(__dirname, "../../styles/pulls-code.css"), "utf8");
    const nativeCss = readFileSync(resolve(__dirname, "../../../../ui/native/native.css"), "utf8");
    const pullCodeSource = readFileSync(resolve(__dirname, "../PullCode.tsx"), "utf8");

    expect(pullCodeSource).toContain('import "../styles/pulls-code.css";');
    expect(pullsCodeCss).toMatch(/\.pull-files\s*\{[^}]*min-width:\s*0;[^}]*max-width:\s*100%;/s);
    expect(pullsCodeCss).toMatch(/\.pull-revision\s*\{[^}]*position:\s*relative;[^}]*min-width:\s*0;[^}]*max-width:\s*100%;/s);
    expect(pullsCodeCss).toMatch(/\.pull-files \.pull-revision \.native-select-trigger\s*\{[^}]*min-width:\s*min\(140px,\s*100%\);[^}]*max-width:\s*100%;/s);
    expect(pullsCodeCss).toMatch(/\.pull-files \.pull-revision \.native-select-value\s*\{[^}]*min-width:\s*0;[^}]*overflow:\s*hidden;[^}]*text-overflow:\s*ellipsis;[^}]*white-space:\s*nowrap;/s);
    expect(pullsCodeCss).toMatch(/\.pull-files \.pull-revision \.native-select-suffix\s*\{[^}]*flex:\s*0 0 auto;[^}]*white-space:\s*nowrap;/s);
    expect(pullsCodeCss).toMatch(/\.pull-files \.pull-revision \.native-select-chevron\s*\{[^}]*flex:\s*0 0 auto;/s);
    expect(pullsCodeCss).toMatch(/\.pull-files \.pull-filter\s*\{[^}]*min-width:\s*0;[^}]*max-width:\s*100%;/s);

    expect(nativeCss).toMatch(/\.native-select-trigger\s*\{[^}]*max-width:\s*100%;/s);
    expect(nativeCss).toMatch(/\.native-select-value\s*\{[^}]*min-width:\s*0;[^}]*overflow:\s*hidden;[^}]*text-overflow:\s*ellipsis;[^}]*white-space:\s*nowrap;/s);
    expect(nativeCss).toMatch(/\.native-select-suffix\s*\{[^}]*flex:\s*0 0 auto;\s*white-space:\s*nowrap;/s);
  });
});

describe("UX-627: PullCode commit files retry focus recovery", () => {
  const deferred = <T,>() => {
    let resolve!: (value: T) => void;
    let reject!: (reason?: unknown) => void;
    const promise = new Promise<T>((res, rej) => { resolve = res; reject = rej; });
    return { promise, resolve, reject };
  };

  async function openFailedCommit(user: ReturnType<typeof userEvent.setup>, message = "Commit lookup failed.") {
    await screen.findByText("auth/login.ts");
    const select = await screen.findByRole("button", { name: "Revision" });
    select.focus();
    await user.keyboard("{Enter}{ArrowDown}{Enter}");
    expect(await screen.findByRole("alert")).toHaveTextContent(message);
    return select;
  }

  async function tabToRetry(user: ReturnType<typeof userEvent.setup>) {
    const retry = screen.getByRole("button", { name: "Retry" });
    for (let i = 0; i < 4 && document.activeElement !== retry; i += 1) {
      await user.tab();
    }
    expect(retry).toHaveFocus();
    return retry;
  }

  it("returns focus to Revision on keyboard Enter and Space retry and Tab advances to Filter files", async () => {
    const firstRetry = deferred<PullFile[]>();
    const secondRetry = deferred<PullFile[]>();
    vi.spyOn(pullsApi, "commitFiles")
      .mockRejectedValueOnce(new ApiFailure("unavailable", "First fail.", 503))
      .mockImplementationOnce(() => firstRetry.promise)
      .mockRejectedValueOnce(new ApiFailure("unavailable", "Second fail.", 503))
      .mockImplementationOnce(() => secondRetry.promise);

    const user = userEvent.setup();
    render(<Shared load={async () => files()} />);
    const select = await openFailedCommit(user, "First fail.");

    await tabToRetry(user);
    await user.keyboard("{Enter}");
    expect(screen.getByRole("status")).toHaveTextContent("Loading files");
    await act(async () => firstRetry.resolve([file({ path: "commit-one.ts" })]));
    expect(await screen.findByText("commit-one.ts")).toBeInTheDocument();
    expect(select).toHaveFocus();
    await user.tab();
    expect(screen.getByRole("textbox", { name: "Filter files" })).toHaveFocus();

    select.focus();
    await user.keyboard("{Enter}{ArrowDown}{Enter}");
    expect(await screen.findByRole("alert")).toHaveTextContent("Second fail.");
    await tabToRetry(user);
    await user.keyboard(" ");
    await act(async () => secondRetry.resolve([file({ path: "commit-two.ts" })]));
    expect(await screen.findByText("commit-two.ts")).toBeInTheDocument();
    expect(select).toHaveFocus();
    await user.tab();
    expect(screen.getByRole("textbox", { name: "Filter files" })).toHaveFocus();
  });

  it("returns focus to Revision on pointer retry without manual focus reset", async () => {
    const retryLoad = deferred<PullFile[]>();
    vi.spyOn(pullsApi, "commitFiles")
      .mockRejectedValueOnce(new ApiFailure("unavailable", "Pointer fail.", 503))
      .mockImplementationOnce(() => retryLoad.promise);

    const user = userEvent.setup();
    render(<Shared load={async () => files()} />);
    const select = await openFailedCommit(user, "Pointer fail.");

    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(screen.getByRole("status")).toHaveTextContent("Loading files");
    await act(async () => retryLoad.resolve([file({ path: "pointer-ok.ts" })]));
    expect(await screen.findByText("pointer-ok.ts")).toBeInTheDocument();
    expect(select).toHaveFocus();
    await user.tab();
    expect(screen.getByRole("textbox", { name: "Filter files" })).toHaveFocus();
  });

  it("keeps focus on Retry across repeated failures and restores Revision on eventual recovery", async () => {
    const sharedFailure = new ApiFailure("unavailable", "Repeated failure.", 503);
    const secondAttempt = deferred<PullFile[]>();
    const thirdAttempt = deferred<PullFile[]>();
    vi.spyOn(pullsApi, "commitFiles")
      .mockRejectedValueOnce(sharedFailure)
      .mockImplementationOnce(() => secondAttempt.promise)
      .mockImplementationOnce(() => thirdAttempt.promise);

    const user = userEvent.setup();
    render(<Shared load={async () => files()} />);
    const select = await openFailedCommit(user, "Repeated failure.");

    await tabToRetry(user);
    await user.keyboard("{Enter}");
    expect(screen.getByRole("status")).toHaveTextContent("Loading files");

    await act(async () => secondAttempt.reject(sharedFailure));
    const remountedRetry = await screen.findByRole("button", { name: "Retry" });
    expect(document.activeElement).not.toBe(document.body);
    expect(remountedRetry).toHaveFocus();

    await user.keyboard("{Enter}");
    await act(async () => thirdAttempt.resolve([file({ path: "recovered.ts" })]));
    expect(await screen.findByText("recovered.ts")).toBeInTheDocument();
    expect(select).toHaveFocus();
    await user.tab();
    expect(screen.getByRole("textbox", { name: "Filter files" })).toHaveFocus();
  });

  it("does not steal focus when the user deliberately moves focus during delayed retry loading", async () => {
    const firstRetry = deferred<PullFile[]>();
    const secondRetry = deferred<PullFile[]>();
    vi.spyOn(pullsApi, "commitFiles")
      .mockRejectedValueOnce(new ApiFailure("unavailable", "Initial fail.", 503))
      .mockImplementationOnce(() => firstRetry.promise)
      .mockImplementationOnce(() => secondRetry.promise);

    const user = userEvent.setup();
    render(
      <>
        <button type="button">Before control</button>
        <Shared load={async () => files()} />
        <button type="button">Outside control</button>
      </>,
    );
    await openFailedCommit(user, "Initial fail.");
    await tabToRetry(user);

    await user.keyboard("{Enter}");
    expect(screen.getByRole("status")).toHaveTextContent("Loading files");
    await user.tab({ shift: true });
    const outside = screen.getByRole("button", { name: "Outside control" });
    expect(outside).toHaveFocus();
    await act(async () => firstRetry.reject(new ApiFailure("unavailable", "Still failing.", 503)));
    expect(await screen.findByText("Still failing.")).toBeInTheDocument();
    expect(outside).toHaveFocus();

    await user.click(screen.getByRole("button", { name: "Retry" }));
    const before = screen.getByRole("button", { name: "Before control" });
    before.focus();
    await act(async () => secondRetry.resolve([file({ path: "commit-one.ts" })]));
    expect(await screen.findByText("commit-one.ts")).toBeInTheDocument();
    expect(before).toHaveFocus();
  });

  it("preserves retry focus restoration across OS window blur and refocus while pending", async () => {
    const retryLoad = deferred<PullFile[]>();
    vi.spyOn(pullsApi, "commitFiles")
      .mockRejectedValueOnce(new ApiFailure("unavailable", "Window blur fail.", 503))
      .mockImplementationOnce(() => retryLoad.promise);

    const user = userEvent.setup();
    render(<Shared load={async () => files()} />);
    const select = await openFailedCommit(user, "Window blur fail.");

    await tabToRetry(user);
    await user.keyboard("{Enter}");
    await act(async () => {
      window.dispatchEvent(new FocusEvent("blur"));
      window.dispatchEvent(new FocusEvent("focus"));
      document.body.dispatchEvent(new FocusEvent("focusin", { bubbles: true }));
    });
    await act(async () => retryLoad.resolve([file({ path: "refocused.ts" })]));
    expect(await screen.findByText("refocused.ts")).toBeInTheDocument();
    expect(select).toHaveFocus();
  });

  it("reveals an offscreen Revision trigger under zoom without leaking scrollIntoView spies", async () => {
    const scrollIntoView = vi.spyOn(Element.prototype, "scrollIntoView").mockImplementation(() => undefined);
    const prevZoom = document.documentElement.style.getPropertyValue("zoom");
    const prevHeightDesc = Object.getOwnPropertyDescriptor(window, "innerHeight");
    document.documentElement.style.setProperty("zoom", "1.25");
    Object.defineProperty(window, "innerHeight", { configurable: true, value: 800 });

    try {
      const retryLoad = deferred<PullFile[]>();
      vi.spyOn(pullsApi, "commitFiles")
        .mockRejectedValueOnce(new ApiFailure("unavailable", "Offscreen fail.", 503))
        .mockImplementationOnce(() => retryLoad.promise);

      const user = userEvent.setup();
      render(<Shared load={async () => files()} />);
      const select = await openFailedCommit(user, "Offscreen fail.");
      select.getBoundingClientRect = () =>
        ({ x: 24, y: -60, left: 24, top: -60, width: 140, height: 32, right: 164, bottom: -28, toJSON: () => ({}) }) as DOMRect;

      await tabToRetry(user);
      await user.keyboard("{Enter}");
      scrollIntoView.mockClear();

      await act(async () => retryLoad.resolve([file({ path: "revealed.ts" })]));
      expect(await screen.findByText("revealed.ts")).toBeInTheDocument();
      expect(select).toHaveFocus();
      expect(scrollIntoView).toHaveBeenCalledTimes(1);
      expect(scrollIntoView.mock.instances[0]).toBe(select);
      expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest", inline: "nearest" });
      expect(readFileSync(resolve(__dirname, "../../styles/pulls-code.css"), "utf8")).toMatch(/scroll-margin-block:\s*12px;/);
    } finally {
      if (prevZoom) document.documentElement.style.setProperty("zoom", prevZoom);
      else document.documentElement.style.removeProperty("zoom");
      if (prevHeightDesc) Object.defineProperty(window, "innerHeight", prevHeightDesc);
      scrollIntoView.mockRestore();
    }
  });
});
