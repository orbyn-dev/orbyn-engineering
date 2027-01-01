import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createIssuesMock, issueFixtures } from "../../../../../mock/issues";
import { createReposMock } from "../../../../../mock/repos";
import { pullsApi } from "../../../../api/pulls";
import type { PullRequest, Thread } from "../../../../api/types";
import { useAppMenu } from "../../../../product/shell/appMenu";
import { useThreadPulls } from "../../../pulls";
import { setIssuesApi } from "../../../issues/api";
import { resetIssueLinks } from "../../../issues/model/links";
import { setReposApi } from "../../../repos";
import { installMockFetch, setViewportWidth } from "../../../../test-support";
import { makeTestProject, makeTestThread } from "../../tests/threadFixtures";
import { computeFoldedChips, NO_FOLDED } from "../topbar/threadTopBarOverflow";
import { TopBar } from "../ThreadTopBar";

const thread: Thread = makeTestThread({ id: "t-overflow", project_id: "p1", title: "Fix header overflow across narrow and zoomed layouts", worktree: { path: "/work/app", branch: "feat/header-overflow", base: "main" } });
const project = makeTestProject({ id: "p1", name: "Orbyn", path: "/work/app" });
const twoRepos = [
  { repo_id: "p1", name: "orbyn-engineering", branch: "feat/header-overflow", added: 3, deleted: 1, trusted: true },
  { repo_id: "r2", name: "orbyn-planner", branch: "feat/header-overflow", added: 0, deleted: 0, trusted: true },
];
const twoIssues = issueFixtures().slice(0, 2).map(({ tracker, scope, key, display_key, title, state, labels }) => ({ tracker, scope, key, display_key, title, state, labels }));
const samplePull: PullRequest = { number: 42, title: "Avoid header collisions", url: "https://github.com/acme/orbyn/pull/42", state: "open", head: "feat/header-overflow", base: "main", author: "ada", draft: false, updated_at: null, labels: [], review_state: null, checks_state: "pass", checks: { total: 2, passing: 2, failing: 0, running: 0, failing_names: [] } };
const rectOf = (width: number) => ({ x: 0, y: 0, left: 0, top: 0, width, height: 36, right: width, bottom: 36, toJSON: () => ({}) }) as DOMRect;

function installHeaderGeometry(viewportPx: number, uiSize: 16 | 18 | 20, barEndPx = 0, padLeftPx = 20) {
  const scale = uiSize / 16;
  document.documentElement.style.setProperty("zoom", scale === 1 ? "" : String(scale));
  document.documentElement.style.setProperty("--ui-scale", String(scale));
  if (barEndPx > 0) document.documentElement.style.setProperty("--bar-end-w", `${barEndPx}px`); else document.documentElement.style.removeProperty("--bar-end-w");
  setViewportWidth(viewportPx);
  const padRight = barEndPx > 0 ? barEndPx + 26 : 12;
  const origStyle = window.getComputedStyle;
  const styleSpy = vi.spyOn(window, "getComputedStyle").mockImplementation((el, pseudo) => {
    const res = origStyle(el, pseudo);
    if (!(el instanceof HTMLElement) || !el.matches("header.topbar")) return res;
    return new Proxy(res, { get: (t, p) => p === "paddingLeft" ? `${padLeftPx}px` : p === "paddingRight" ? `${padRight}px` : typeof Reflect.get(t, p) === "function" ? (Reflect.get(t, p) as (...a: unknown[]) => unknown).bind(t) : Reflect.get(t, p) });
  });
  const widths: Record<string, number> = { "header.topbar": viewportPx / scale, ".layout-toggles": 92, ".repos-chip": 74, ".iss-chip-btn": 78, ".pr-chip": 62, ".topbar-branch-group": 190 };
  const rectSpy = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    return rectOf((Object.entries(widths).find(([sel]) => this.matches(sel))?.[1] ?? 0) * scale);
  });
  return () => { styleSpy.mockRestore(); rectSpy.mockRestore(); };
}

describe("computeFoldedChips priority", () => {
  it("folds issues -> repos -> prs -> git monotonically until remaining chips fit", () => {
    const base = { fixedWidth: 190, crumbsGap: 8, topbarGap: 10, chips: { issues: { present: true, width: 78 }, repos: { present: true, width: 74 }, prs: { present: true, width: 62 }, git: { present: true, width: 190 } } };
    expect(computeFoldedChips({ ...base, availableWidth: -1 })).toEqual(NO_FOLDED);
    expect(computeFoldedChips({ ...base, availableWidth: 0 })).toEqual({ issues: true, repos: true, prs: true, git: true });
    expect(computeFoldedChips({ ...base, availableWidth: 700 })).toEqual(NO_FOLDED);
    expect(computeFoldedChips({ ...base, availableWidth: 600 })).toEqual({ issues: true, repos: false, prs: false, git: false });
    expect(computeFoldedChips({ ...base, availableWidth: 500 })).toEqual({ issues: true, repos: true, prs: false, git: false });
    expect(computeFoldedChips({ ...base, availableWidth: 400 })).toEqual({ issues: true, repos: true, prs: true, git: false });
    expect(computeFoldedChips({ ...base, availableWidth: 260 })).toEqual({ issues: true, repos: true, prs: true, git: true });
  });
});

describe("ThreadTopBar overflow folding (UX-596, UX-597)", () => {
  let restoreGeom: (() => void) | null = null;
  const pickMenu = async (user: ReturnType<typeof userEvent.setup>, btn: HTMLElement, name: string) => {
    await user.click(btn);
    return user.click(within(await screen.findByRole("menu", { name: "Thread menu" })).getByRole("menuitem", { name }));
  };
  const resizeTo = async (...args: Parameters<typeof installHeaderGeometry>) => {
    restoreGeom?.(); restoreGeom = installHeaderGeometry(...args);
    await act(async () => { window.dispatchEvent(new Event("resize")); });
  };
  beforeEach(() => {
    installMockFetch(); resetIssueLinks(); useThreadPulls.setState({ byThread: {} }); useAppMenu.setState({ host: null, holders: 0 });
    setReposApi(createReposMock({ threads: { [thread.id]: twoRepos } }));
    setIssuesApi(createIssuesMock({ links: { [thread.id]: twoIssues } }));
    vi.spyOn(pullsApi, "linked").mockResolvedValue([samplePull]);
    vi.spyOn(pullsApi, "watches").mockResolvedValue([]);
    vi.spyOn(pullsApi, "detail").mockResolvedValue({ mergeable: "mergeable" } as never);
  });
  afterEach(() => {
    restoreGeom?.(); restoreGeom = null; cleanup(); setReposApi(null); setIssuesApi(null); resetIssueLinks();
    for (const k of ["zoom", "--ui-scale", "--bar-end-w"]) document.documentElement.style.removeProperty(k);
    vi.restoreAllMocks();
  });

  it("UX-596: folds Issues 2 and Repos 2 at 320px UI 20 while preserving App menu and Escape focus restore", async () => {
    restoreGeom = installHeaderGeometry(320, 20);
    const user = userEvent.setup();
    useAppMenu.setState({ host: { capture: () => () => [{ label: "View", children: [{ label: "Actual Size" }] }] }, holders: 0 });
    const { container } = render(<TopBar thread={thread} project={project} panelShown={false} onToggleDetails={vi.fn()} onTogglePanel={vi.fn()} />);
    const header = container.querySelector<HTMLElement>("header.topbar")!;
    await waitFor(() => { expect(within(header).queryByRole("button", { name: "Issues 2" })).toBeNull(); expect(within(header).queryByRole("button", { name: "Repos 2" })).toBeNull(); });
    expect(within(header).getByRole("heading", { level: 1, name: thread.title })).toBeVisible();
    expect(within(header).getByRole("button", { name: "Show side panel" })).toBeVisible();
    const menuBtn = within(header).getByRole("button", { name: "Thread menu" });
    await user.click(menuBtn);
    const menu = await screen.findByRole("menu", { name: "Thread menu" });
    expect(within(menu).getByRole("menuitem", { name: "Issues" })).toHaveTextContent("Issues 2");
    expect(within(menu).getByRole("menuitem", { name: "Repositories" })).toHaveTextContent("Repos 2");
    expect(within(menu).getByRole("menuitem", { name: "App menu" })).toBeVisible();
    for (const label of ["Issues", "Repositories"] as const) {
      if (label === "Issues") await user.click(within(menu).getByRole("menuitem", { name: label }));
      else await pickMenu(user, menuBtn, label);
      expect(await screen.findByRole("dialog", { name: label })).toBeVisible();
      await user.keyboard("{Escape}");
      await waitFor(() => expect(screen.queryByRole("dialog", { name: label })).toBeNull());
      expect(menuBtn).toHaveFocus();
    }
    await pickMenu(user, menuBtn, "Repositories");
    expect(document.querySelector(".pulls-sheet")).toBeVisible();
    await resizeTo(1280, 16, 60, 20);
    fireEvent.transitionEnd(document.querySelector<HTMLElement>(".pulls-sheet[data-closing]")!);
    await waitFor(() => expect(document.querySelector(".pulls-sheet")).toBeNull());
    await resizeTo(320, 20);
    expect(screen.queryByRole("dialog", { name: "Repositories" })).toBeNull();
  });

  it("UX-597: folds against --bar-end-w at 600px UI 18/20 and 640px UI 20 (failed PR read & Escape) and unfolds when widened", async () => {
    vi.spyOn(pullsApi, "linked").mockRejectedValue(new Error("forge timeout"));
    restoreGeom = installHeaderGeometry(600, 18, 180, 210);
    const user = userEvent.setup();
    const { container } = render(<TopBar thread={thread} project={project} panelShown={false} onToggleDetails={vi.fn()} onTogglePanel={vi.fn()} />);
    const header = container.querySelector<HTMLElement>("header.topbar")!;
    const expectAllFolded = () => waitFor(() => { for (const name of [/^Issues/, /^Repos/, /Pull requests$/, /^Git/]) expect(within(header).queryByRole("button", { name })).toBeNull(); });
    await expectAllFolded();
    const menuBtn = within(header).getByRole("button", { name: "Thread menu" });
    await user.click(menuBtn);
    const prItem = within(await screen.findByRole("menu", { name: "Thread menu" })).getByRole("menuitem", { name: "Pull requests" });
    expect(prItem).toHaveTextContent("Couldn’t load");
    await user.click(prItem);
    expect(await within(await screen.findByRole("dialog", { name: "Pull requests" })).findByRole("button", { name: "Retry" })).toBeVisible();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Pull requests" })).toBeNull());
    expect(menuBtn).toHaveFocus();

    await resizeTo(600, 20, 180, 274);
    await expectAllFolded();
    await resizeTo(640, 20, 180, 210);
    await pickMenu(user, menuBtn, "Session");
    await user.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(menuBtn).toHaveFocus();

    await resizeTo(1280, 16, 60, 20);
    await waitFor(() => { for (const name of ["Repos 2", "Issues 2", /Pull requests$/, /^Git:/]) expect(within(header).getByRole("button", { name })).toBeVisible(); });
  });
});
