// The engine a thread runs on, in the header (frame engine-picker-thread-header) and in its history (frame engine-picker-thread-history).
import { render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { EngineStatus, Thread } from "../../../api/types";
import { useWorkspace } from "../../../product/state/workspace";
import { TopBar } from "../ThreadView";

vi.mock("../RelatedThreads", () => ({ RelatedThreads: () => null }));
vi.mock("../header/GitControl", () => ({ GitActions: () => null, BranchShortcut: () => null }));
vi.mock("../header/ThreadHeaderMenu", () => ({ ThreadHeaderMenu: () => null, SessionButton: () => null }));
vi.mock("../header/PullChip", () => ({ PullChip: () => null }));
vi.mock("../../issues", () => ({ IssueChip: () => null }));

const engine = (id: string, name: string, tier: "acp" | "managed", managed: boolean): EngineStatus =>
  ({ id, name, tier, installed: true, auth: "logged_in", capabilities: { managed } }) as unknown as EngineStatus;

const thread = (over: Record<string, unknown> = {}, lifecycle: Record<string, unknown> = {}): Thread =>
  ({ id: "t1", project_id: "p1", title: "Fix login redirect", engine: "kiro", worktree: { branch: "fix/login" }, active_run: null, last_run_state: null, lifecycle: { archived_at: null, settled_at: null, ...lifecycle }, ...over }) as unknown as Thread;

const draw = (entry: Thread) => render(<TopBar thread={entry} project={null} detailsShown={false} panelShown={false} onToggleDetails={() => {}} onTogglePanel={() => {}} />);
const load = (engines: EngineStatus[] | null) => useWorkspace.setState({ engines: { data: engines, loading: false, error: null } } as never);

beforeEach(() => {
  vi.spyOn(globalThis, "fetch").mockImplementation(async (input) =>
    String(input).includes("/api/providers")
      ? new Response(JSON.stringify({ providers: [{ id: "kiro", labels: ["not_verified"] }] }), { status: 200, headers: { "content-type": "application/json" } })
      : new Response("{}", { status: 404 }),
  );
});
afterEach(() => vi.restoreAllMocks());

describe("the thread header, the engine of an Unmanaged thread (frame engine-picker-thread-header)", () => {
  it("shows the engine name and the Unmanaged and Not verified pills after the branch for an Unmanaged thread, and nothing while the engines are not loaded (frame engine-picker-thread-header)", async () => {
    load(null);
    const { unmount } = draw(thread());
    expect(screen.queryByText("Kiro")).toBeNull();
    unmount();
    load([engine("kiro", "Kiro", "acp", false)]);
    draw(thread());
    const chip = screen.getByText("Kiro").closest(".page-sub-item")!;
    expect(chip).toHaveTextContent("Kiro");
    expect(screen.getByText("Unmanaged")).toBeVisible();
    await waitFor(() => expect(screen.getByText("Not verified")).toBeVisible());
    // After the branch, before Details.
    const row = chip.parentElement!;
    expect([...row.children].map((node) => node.textContent?.slice(0, 11))).toEqual(["fix/login", "KiroUnmanag"]);
    expect(screen.queryByText(/Ran on/)).toBeNull();
  });

  it("draws nothing for a managed engine or an unknown engine id (frame engine-picker-thread-header)", () => {
    load([engine("claude", "Claude Code", "managed", true)]);
    const { unmount } = draw(thread({ engine: "claude" }));
    expect(screen.queryByText("Claude Code")).toBeNull();
    unmount();
    draw(thread({ engine: "no-such-engine" }));
    expect(screen.queryByText("Unmanaged")).toBeNull();
  });
});

describe("the thread header, a thread in its history (frame engine-picker-thread-history)", () => {
  it("shows a compact Unmanaged pill with tooltip for an archived or settled Unmanaged thread", () => {
    load([engine("kiro", "Kiro", "acp", false)]);
    const { unmount } = draw(thread({}, { archived_at: "2026-11-30T10:00:00Z" }));
    const pill = screen.getByText("Unmanaged");
    expect(pill).toBeVisible();
    expect(pill).toHaveAttribute("title", "Runs without Orbyn approvals");
    expect(screen.queryByText(/Ran on/)).toBeNull();
    expect(screen.queryByText("Not verified")).toBeNull();
    unmount();
    draw(thread({}, { settled_at: "2026-11-30T10:00:00Z" }));
    const settledPill = screen.getByText("Unmanaged");
    expect(settledPill).toBeVisible();
    expect(settledPill).toHaveAttribute("title", "Runs without Orbyn approvals");
  });

  it("draws no Ran on line for a managed engine, or for an Unmanaged thread that is still live (frame engine-picker-thread-history)", () => {
    load([engine("claude", "Claude Code", "managed", true), engine("kiro", "Kiro", "acp", false)]);
    const { unmount } = draw(thread({ engine: "claude" }, { archived_at: "2026-11-30T10:00:00Z" }));
    expect(screen.queryByText(/Ran on/)).toBeNull();
    unmount();
    draw(thread());
    expect(screen.queryByText(/Ran on/)).toBeNull();
  });
});
