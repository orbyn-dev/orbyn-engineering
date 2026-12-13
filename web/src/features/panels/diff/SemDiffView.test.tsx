import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { SemDiffResponse } from "../../../generated/SemDiffResponse";
import type { SemImpactResponse } from "../../../generated/SemImpactResponse";
import * as panelsApi from "../api";
import { SemDiffView, buildSemDiffParams } from "./SemDiffView";

const SAMPLE_DIFF: SemDiffResponse = {
  available: true,
  local_only: true,
  version: "0.4.2",
  range: null,
  staged: false,
  summary: {
    file_count: 2,
    added: 2,
    modified: 1,
    deleted: 1,
    renamed: 1,
    moved: 0,
    reordered: 0,
    total: 5,
  },
  changes: [
    {
      entity_id: "e1",
      change_type: "modified",
      entity_type: "function",
      entity_name: "validateNextUrl",
      file_path: "web/src/auth/redirect.ts",
      old_file_path: null,
      old_entity_name: null,
      start_line: 14,
      end_line: 48,
      old_start_line: 14,
      old_end_line: 46,
      structural_change: true,
    },
    {
      entity_id: "e2",
      change_type: "added",
      entity_type: "type",
      entity_name: "RedirectPolicy",
      file_path: "web/src/auth/redirect.ts",
      old_file_path: null,
      old_entity_name: null,
      start_line: 5,
      end_line: 12,
      old_start_line: null,
      old_end_line: null,
      structural_change: true,
    },
    {
      entity_id: "e3",
      change_type: "renamed",
      entity_type: "function",
      entity_name: "parseLegacyNext",
      file_path: "web/src/auth/redirect.ts",
      old_file_path: null,
      old_entity_name: "parseNext",
      start_line: 81,
      end_line: 96,
      old_start_line: 81,
      old_end_line: 96,
      structural_change: false,
    },
    {
      entity_id: "e4",
      change_type: "deleted",
      entity_type: "test",
      entity_name: "legacyRedirectFallback",
      file_path: "web/src/auth/redirect.test.ts",
      old_file_path: null,
      old_entity_name: null,
      start_line: 44,
      end_line: 58,
      old_start_line: 44,
      old_end_line: 58,
      structural_change: true,
    },
  ],
  fallback_reason: null,
};

const SAMPLE_DIFF_IMPACT: SemImpactResponse = {
  available: true,
  local_only: true,
  version: "0.4.2",
  target: "HEAD",
  tests_only: false,
  affected_entities: [
    {
      entity_id: "c1",
      entity_type: "function",
      name: "onSubmit",
      file_path: "web/src/login/LoginForm.tsx",
      start_line: 42,
      end_line: 55,
    },
    {
      entity_id: "c2",
      entity_type: "function",
      name: "handleCallback",
      file_path: "web/src/login/CallbackPage.tsx",
      start_line: 84,
      end_line: 99,
    },
  ],
  affected_tests: [],
  affected_files: ["web/src/login/LoginForm.tsx", "web/src/login/CallbackPage.tsx"],
  fallback_reason: null,
};

afterEach(() => {
  vi.restoreAllMocks();
});

describe("SemDiffView", () => {
  it("maps diff sources to semDiff scope parameters", () => {
    expect(buildSemDiffParams("t1", "worktree", "main", null)).toEqual({ threadId: "t1" });
    expect(buildSemDiffParams("t1", "staged", "main", null)).toEqual({ threadId: "t1", staged: true });
    expect(buildSemDiffParams("t1", "branch", "main", null)).toEqual({ threadId: "t1", range: "main..HEAD" });
    expect(buildSemDiffParams("t1", "commit", "main", "abc1234")).toEqual({ threadId: "t1", range: "abc1234^..abc1234" });
  });

  it("renders file-grouped entities with change-kind badges, rename origin, summary, and Local · Offline pill", async () => {
    vi.spyOn(panelsApi, "semDiff").mockResolvedValue(SAMPLE_DIFF);
    vi.spyOn(panelsApi, "semImpact").mockResolvedValue(SAMPLE_DIFF_IMPACT);

    render(
      <SemDiffView
        projectId="proj-1"
        threadId="t-1"
        source="worktree"
        base="main"
        sha={null}
        version={0}
        lineFileCount={2}
        onJumpToLine={vi.fn()}
        onFallbackToLine={vi.fn()}
      />,
    );

    expect(await screen.findByText("validateNextUrl")).toBeInTheDocument();
    expect(screen.getByText("4 entities · 2 files")).toBeInTheDocument();
    expect(screen.getByText("Local · Offline")).toBeInTheDocument();
    expect(await screen.findByRole("button", { name: "2 callers" })).toBeInTheDocument();

    const firstGroup = screen.getByLabelText("web/src/auth/redirect.ts");
    expect(within(firstGroup).getByText("3 entities")).toBeInTheDocument();
    expect(within(firstGroup).getByText("Modified")).toBeInTheDocument();
    expect(within(firstGroup).getByText("Added")).toBeInTheDocument();
    expect(within(firstGroup).getByText("Renamed")).toBeInTheDocument();
    expect(within(firstGroup).getByText("from parseNext")).toBeInTheDocument();

    const secondGroup = screen.getByLabelText("web/src/auth/redirect.test.ts");
    expect(within(secondGroup).getByText("1 entity")).toBeInTheDocument();
    expect(within(secondGroup).getByText("Deleted")).toBeInTheDocument();
  });

  it("loads affected callers on expand and invokes onJumpToLine for callers and line badges", async () => {
    const user = userEvent.setup();
    const onJumpToLine = vi.fn();
    vi.spyOn(panelsApi, "semDiff").mockResolvedValue(SAMPLE_DIFF);
    const impactSpy = vi.spyOn(panelsApi, "semImpact").mockResolvedValue(SAMPLE_DIFF_IMPACT);

    render(
      <SemDiffView
        projectId="proj-1"
        threadId="t-1"
        source="worktree"
        base="main"
        sha={null}
        version={0}
        lineFileCount={2}
        onJumpToLine={onJumpToLine}
        onFallbackToLine={vi.fn()}
      />,
    );

    expect(await screen.findByText("validateNextUrl")).toBeInTheDocument();

    const jumpBtn = screen.getByRole("button", { name: /Jump to validateNextUrl at L14/ });
    await user.click(jumpBtn);
    expect(onJumpToLine).toHaveBeenCalledWith("web/src/auth/redirect.ts", 14);

    const callerBtns = screen.getAllByRole("button", { name: "Callers" });
    await user.click(callerBtns[0]!);

    expect(impactSpy).toHaveBeenCalledWith(
      "proj-1",
      { threadId: "t-1", target: "validateNextUrl", file: "web/src/auth/redirect.ts" },
      expect.any(AbortSignal),
    );
    expect(await screen.findByText("Affected callers (2)")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: /web\/src\/login\/LoginForm\.tsx:42/ }));
    expect(onJumpToLine).toHaveBeenCalledWith("web/src/login/LoginForm.tsx", 42);
  });

  it("renders graceful fallback when sem is unavailable and switches back to Line diff", async () => {
    const user = userEvent.setup();
    const onFallbackToLine = vi.fn();
    vi.spyOn(panelsApi, "semDiff").mockResolvedValue({
      available: false,
      local_only: true,
      version: null,
      range: null,
      staged: false,
      summary: { file_count: 0, added: 0, modified: 0, deleted: 0, renamed: 0, moved: 0, reordered: 0, total: 0 },
      changes: [],
      fallback_reason: "sem binary not found on PATH",
    });

    render(
      <SemDiffView
        projectId="proj-1"
        threadId="t-1"
        source="worktree"
        base="main"
        sha={null}
        version={0}
        lineFileCount={2}
        onJumpToLine={vi.fn()}
        onFallbackToLine={onFallbackToLine}
      />,
    );

    const note = await screen.findByRole("note", { name: /Graceful fallback/ });
    expect(note).toHaveTextContent("sem binary not found on PATH");
    await user.click(within(note).getByRole("button", { name: "Line diff" }));
    expect(onFallbackToLine).toHaveBeenCalledTimes(1);
  });

  it("renders graceful fallback for unsupported files when sem returns zero entities", async () => {
    const user = userEvent.setup();
    const onFallbackToLine = vi.fn();
    vi.spyOn(panelsApi, "semDiff").mockResolvedValue({
      available: true,
      local_only: true,
      version: "0.4.2",
      range: null,
      staged: false,
      summary: { file_count: 0, added: 0, modified: 0, deleted: 0, renamed: 0, moved: 0, reordered: 0, total: 0 },
      changes: [],
      fallback_reason: null,
    });

    render(
      <SemDiffView
        projectId="proj-1"
        threadId="t-1"
        source="worktree"
        base="main"
        sha={null}
        version={0}
        lineFileCount={3}
        onJumpToLine={vi.fn()}
        onFallbackToLine={onFallbackToLine}
      />,
    );

    const note = await screen.findByRole("note", { name: /Graceful fallback/ });
    expect(note).toHaveTextContent(/Unsupported file types/);
    await user.click(within(note).getByRole("button", { name: "Line diff" }));
    expect(onFallbackToLine).toHaveBeenCalledTimes(1);
  });

  it("discards stale semDiff/semImpact responses on rapid scope change without firing spurious semImpact", async () => {
    let resolveSecondDiff!: (value: SemDiffResponse) => void;
    const secondDiffPromise = new Promise<SemDiffResponse>((resolve) => {
      resolveSecondDiff = resolve;
    });
    const diffSignals: AbortSignal[] = [];
    const diffSpy = vi.spyOn(panelsApi, "semDiff").mockImplementation((_pid, params, signal) => {
      if (signal) diffSignals.push(signal);
      if (params?.staged) return secondDiffPromise;
      return Promise.resolve(SAMPLE_DIFF);
    });
    const impactSpy = vi.spyOn(panelsApi, "semImpact").mockResolvedValue(SAMPLE_DIFF_IMPACT);

    const { rerender } = render(
      <SemDiffView
        projectId="proj-1"
        threadId="t-1"
        source="worktree"
        base="main"
        sha={null}
        version={0}
        lineFileCount={2}
        onJumpToLine={vi.fn()}
        onFallbackToLine={vi.fn()}
      />,
    );

    expect(await screen.findByText("validateNextUrl")).toBeInTheDocument();
    const callsBeforeSwitch = impactSpy.mock.calls.length;

    // Switch scope to staged while second semDiff stays pending:
    // stale entities must disappear immediately and no spurious semImpact may fire.
    rerender(
      <SemDiffView
        projectId="proj-1"
        threadId="t-1"
        source="staged"
        base="main"
        sha={null}
        version={0}
        lineFileCount={1}
        onJumpToLine={vi.fn()}
        onFallbackToLine={vi.fn()}
      />,
    );

    expect(screen.queryByText("validateNextUrl")).toBeNull();
    expect(screen.getByText("Analyzing semantic changes…")).toBeInTheDocument();
    expect(impactSpy.mock.calls.length).toBe(callsBeforeSwitch);
    expect(diffSpy).toHaveBeenCalledTimes(2);

    // Switch again before staged resolves — staged request must be aborted.
    rerender(
      <SemDiffView
        projectId="proj-1"
        threadId="t-1"
        source="branch"
        base="main"
        sha={null}
        version={0}
        lineFileCount={2}
        onJumpToLine={vi.fn()}
        onFallbackToLine={vi.fn()}
      />,
    );
    expect(diffSignals[1]?.aborted).toBe(true);
    resolveSecondDiff({ ...SAMPLE_DIFF, changes: [] });
    expect(await screen.findByText("validateNextUrl")).toBeInTheDocument();
  });

  it("renders graceful fallback when semDiff rejects", async () => {
    vi.spyOn(panelsApi, "semDiff").mockRejectedValue(new Error("sem exited with code 2"));

    render(
      <SemDiffView
        projectId="proj-1"
        threadId="t-1"
        source="worktree"
        base="main"
        sha={null}
        version={0}
        lineFileCount={2}
        onJumpToLine={vi.fn()}
        onFallbackToLine={vi.fn()}
      />,
    );

    const note = await screen.findByRole("note", { name: /Graceful fallback/ });
    expect(note).toHaveTextContent("sem exited with code 2");
  });

  it("shows error state when per-entity semImpact fails and retries on next expand", async () => {
    const user = userEvent.setup();
    vi.spyOn(panelsApi, "semDiff").mockResolvedValue(SAMPLE_DIFF);
    let entityCalls = 0;
    vi.spyOn(panelsApi, "semImpact").mockImplementation((_pid, params) => {
      if (params?.diff) return Promise.resolve(SAMPLE_DIFF_IMPACT);
      entityCalls += 1;
      if (entityCalls === 1) return Promise.reject(new Error("impact failed"));
      return Promise.resolve(SAMPLE_DIFF_IMPACT);
    });

    render(
      <SemDiffView
        projectId="proj-1"
        threadId="t-1"
        source="worktree"
        base="main"
        sha={null}
        version={0}
        lineFileCount={2}
        onJumpToLine={vi.fn()}
        onFallbackToLine={vi.fn()}
      />,
    );

    expect(await screen.findByText("validateNextUrl")).toBeInTheDocument();
    const firstCallersBtn = screen.getAllByRole("button", { name: "Callers" })[0]!;
    await user.click(firstCallersBtn);
    expect(await screen.findByText("Couldn’t load callers.")).toBeInTheDocument();

    // Collapse and re-expand to retry.
    await user.click(firstCallersBtn);
    await user.click(firstCallersBtn);
    expect(await screen.findByText("Affected callers (2)")).toBeInTheDocument();
    expect(entityCalls).toBe(2);
  });
});
