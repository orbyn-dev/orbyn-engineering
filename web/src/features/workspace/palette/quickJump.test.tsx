import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { projects, threads } from "../../../../mock/fixtures";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { CommandPalette } from "./CommandPalette";

const ready = <T,>(data: T) => ({ data, loading: false, error: null });
const source = threads().find((thread) => thread.id === "t-done")!;
const invoice = {
  ...source, title: "Check invoice dates", updated_at: "2026-11-02T10:00:00Z",
  worktree: { path: "/repo/dates", branch: "fix/dates", base: "main" },
};
const site = {
  ...invoice, id: "site", project_id: "p-site", updated_at: "2026-11-02T09:00:00Z",
  worktree: { path: "/site/receipts", branch: "fix/receipts", base: "main" },
};
const active = { ...source, id: "active", title: "Current session" };
const summary = {
  thread_id: invoice.id, title: "Improve invoice exports", plan_id: "plan-a",
  revision: 2, completed_steps: 1, total_steps: 3, updated_at: invoice.updated_at,
};
const planPath = "/api/projects/p-app/session-plans";
const planReads = () => vi.mocked(fetch).mock.calls.map(([url]) => String(url)).filter((url) => url.includes("session-plan"));
const respond = (rows = [summary]) => new Response(JSON.stringify(rows), { status: 200 });
let answer: () => Promise<Response>;

beforeEach(() => {
  installMockFetch();
  const real = globalThis.fetch;
  answer = async () => respond();
  vi.stubGlobal("fetch", vi.fn((input: RequestInfo | URL, init?: RequestInit) =>
    String(input).endsWith("/session-plans") ? answer() : real(input, init)));
  window.location.hash = "#/threads/active";
  window.localStorage.clear();
  useConnection.setState({ offline: false, serviceDown: false });
  useWorkspace.setState({
    projects: ready(projects),
    threads: { active, [invoice.id]: invoice, site },
    threadIds: { "p-app": ready([active.id, invoice.id]), "p-site": ready([site.id]) },
  });
});

afterEach(() => {
  vi.unstubAllGlobals();
  useConnection.setState({ offline: false });
});

async function search(value: string) {
  const user = userEvent.setup();
  render(<CommandPalette start="root" onClose={() => undefined} />);
  await user.type(screen.getByRole("combobox"), value);
  return user;
}

it("keeps same-title thread context visible and keyboard selectable at 375px", async () => {
  vi.stubGlobal("innerWidth", 375);
  const user = await search("invoice dates");
  const first = screen.getByRole("option", { name: /Check invoice dates orbyn-engineering-app · fix\/dates/ });
  const second = screen.getByRole("option", { name: /Check invoice dates marketing-site · fix\/receipts/ });
  expect(first).toHaveAttribute("data-active");
  expect(second.querySelector("small")).toHaveTextContent("marketing-site · fix/receipts");
  await user.keyboard("{ArrowDown}");
  expect(second).toHaveAttribute("data-active");
  await user.keyboard("{Enter}");
  expect(window.location.hash).toBe("#/threads/site");
});

it("reads only active-project summaries after two characters and jumps to the owning thread", async () => {
  const user = await search("e");
  expect(planReads()).toEqual([]);
  await user.type(screen.getByRole("combobox"), "xports");
  expect(await screen.findByRole("option", { name: /Improve invoice exports Open session · orbyn-engineering-app · Check invoice dates 1\/3/ })).toBeVisible();
  expect(planReads()).toEqual([planPath]);
  await user.keyboard("{Enter}");
  expect(window.location.hash).toBe("#/threads/t-done");
  expect(window.localStorage.getItem("orbyn.palette.frecency")).toBeNull();
});

it("keeps thread search usable on failed reads and excludes foreign results on retry", async () => {
  answer = async () => new Response("{}", { status: 403 });
  const user = await search("invoice");
  const retry = await screen.findByRole("button", { name: "Retry plans" });
  expect(screen.getByText("marketing-site · fix/receipts")).toBeVisible();
  answer = async () => respond([summary, { ...summary, thread_id: site.id, title: "Foreign invoice" }]);
  await user.click(retry);
  expect(await screen.findByText(summary.title)).toBeVisible();
  expect(screen.queryByText("Foreign invoice")).toBeNull();
});

it("discards a late plan response after trust is revoked", async () => {
  let resolve!: (response: Response) => void;
  answer = () => new Promise((done) => { resolve = done; });
  await search("exports");
  await waitFor(() => expect(planReads()).toEqual([planPath]));
  await act(async () => {
    useWorkspace.setState({ projects: ready(projects.map((project) => ({ ...project, trusted: false }))) });
    resolve(respond());
  });
  expect(screen.queryByText(summary.title)).toBeNull();
  expect(screen.queryByText("Attached plans")).toBeNull();
});

it.each(["removed", "moved", "offline", "untrusted"] as const)("drops visible plans when %s", async (change) => {
  await search("exports");
  expect(await screen.findByText(summary.title)).toBeVisible();
  act(() => {
    if (change === "offline") useConnection.setState({ offline: true });
    else if (change === "untrusted") useWorkspace.setState({ projects: ready(projects.map((project) => ({ ...project, trusted: false }))) });
    else useWorkspace.setState(({ threads }) => ({
      threads: { ...threads, [invoice.id]: { ...invoice, project_removed: change === "removed", project_id: change === "moved" ? site.project_id : invoice.project_id } },
    }));
  });
  expect(screen.queryByText(summary.title)).toBeNull();
});

it("shows recent primary chats before projects and commands and opens a project without starting a draft", async () => {
  const user = userEvent.setup();
  const child = { ...invoice, id: "worker", title: "Worker evidence", lifecycle: { ...invoice.lifecycle!, relation: "crew" } };
  useWorkspace.setState({ threads: { ...useWorkspace.getState().threads, worker: child } });
  render(<CommandPalette start="root" onClose={vi.fn()} />);
  expect(screen.getByRole("dialog", { name: "Search chats" })).toBeVisible();
  expect(screen.getByText("Recent chats")).toBeVisible();
  expect(screen.queryByText("Worker evidence")).toBeNull();
  expect(screen.getByText("Commands")).toBeVisible();
  const field = screen.getByRole("combobox");
  expect(field).toHaveAttribute("aria-activedescendant", "palette-entry-0");
  await user.type(field, "marketing-site");
  await user.click(screen.getByRole("option", { name: /^marketing-site / }));
  expect(window.location.hash).toBe("#/projects/p-site");
});

it("distinguishes equal chat titles even in projects with the same name", async () => {
  const duplicated = projects.map((project) => ({ ...project, name: "checkout" }));
  useWorkspace.setState({ projects: ready(duplicated) });
  await search("invoice dates");
  const rows = screen.getAllByRole("option", { name: /Check invoice dates checkout/ });
  expect(rows).toHaveLength(2);
  for (const item of [site, invoice]) {
    const path = duplicated.find((project) => project.id === item.project_id)!.path;
    expect(rows.some((row) => row.textContent?.includes(path))).toBe(true);
  }
});

it("disambiguates repeated chat titles with human timestamps instead of raw thread id tails and keeps palette height & search input accessible", async () => {
  const repeatedA = { ...source, id: "t-bg-stopped", title: "Fix login redirect", worktree: null, updated_at: "2026-11-02T10:12:00Z" };
  const repeatedB = { ...source, id: "t-run-session-lost", title: "Fix login redirect", worktree: null, updated_at: "2026-11-02T10:05:00Z" };
  const repeatedBad = { ...source, id: "t-invalid-date", title: "Fix login redirect", worktree: null, updated_at: "not-a-timestamp" };
  useWorkspace.setState({
    projects: ready(projects),
    threads: { [repeatedA.id]: repeatedA, [repeatedB.id]: repeatedB, [repeatedBad.id]: repeatedBad },
    threadIds: { "p-app": ready([repeatedA.id, repeatedB.id, repeatedBad.id]) },
  });
  await search("Fix login redirect");
  const rows = screen.getAllByRole("option", { name: /^Fix login redirect/ });
  expect(rows).toHaveLength(3);
  const subtitles = rows.map((row) => row.querySelector("small")?.textContent ?? "");
  for (const sub of subtitles) {
    expect(sub).not.toContain("-stopped");
    expect(sub).not.toContain("ion-lost");
    expect(sub).not.toContain("not-a-timestamp");
    expect(sub).not.toContain("lid-date");
  }
  expect(subtitles.filter((sub) => /orbyn-engineering-app · .+\d{2}:\d{2}/.test(sub))).toHaveLength(2);
  expect(subtitles).toContain("orbyn-engineering-app");

  const css = readFileSync(join(process.cwd(), "src/features/workspace/palette/styles/palette.css"), "utf8");
  expect(css).toMatch(/\.palette\s*\{[^}]*width:\s*min\(560px,\s*calc\(100vw - 32px\)\);/s);
  expect(css).toMatch(/\.palette\s*\{[^}]*border-radius:\s*var\(--radius-14\);/s);
  expect(css).toMatch(/\.palette\s*\{[^}]*max-height:\s*min\(420px,\s*calc\(100dvh - 120px\)\);/s);
  expect(css).not.toMatch(/\.palette\s*\{[^}]*(?:^|;)\s*height:\s*min\(420px/s);
  expect(css).toMatch(/\.palette-search input[^{]*\{[^}]*min-height:\s*28px;/s);
  expect(css).not.toContain("outline: none !important");
  expect(css).toMatch(/@media\s*\(forced-colors:\s*active\)/);
});

it("balances initial groups with at most 3 recent chats and 2 projects so Commands appear on open with one Welcome entry", async () => {
  const manyThreads = Object.fromEntries(
    Array.from({ length: 8 }, (_, index) => {
      const id = `t-extra-${index}`;
      return [id, { ...source, id, title: `Chat ${index}`, updated_at: `2026-11-02T10:0${index}:00Z` }];
    }),
  );
  useWorkspace.setState({ projects: ready(projects), threads: manyThreads });
  render(<CommandPalette start="root" onClose={() => undefined} />);
  const combobox = await screen.findByRole("combobox");
  expect(combobox).toHaveAttribute("placeholder", "Search or jump…");
  const list = document.getElementById("palette-list")!;
  const groups = [...list.querySelectorAll(".palette-group")].map((el) => el.textContent);
  expect(groups).toEqual(["Recent chats", "Projects", "Commands", "Settings"]);
  const options = [...list.querySelectorAll("[role='option']")];
  const recentCount = options.filter((el) => el.textContent?.startsWith("Chat ")).length;
  expect(recentCount).toBe(3);
  expect(screen.getByRole("option", { name: "Toggle theme" })).toBeVisible();
  expect(screen.getByRole("option", { name: "Welcome" })).toBeVisible();
  expect(screen.queryByRole("option", { name: "Welcome steps" })).toBeNull();
});
