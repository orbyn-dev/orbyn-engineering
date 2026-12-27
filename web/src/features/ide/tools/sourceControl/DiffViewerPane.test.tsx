import { act, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { FileDiff } from "../../../../generated/FileDiff";
import { sessionFor } from "../../session/codeSession";
import { DiffViewerPane } from "./DiffViewerPane";

vi.mock("../../api", () => ({ checkoutApi: () => ({ tree: vi.fn(), read: vi.fn(), save: vi.fn(), search: vi.fn(), diff: vi.fn(), stage: vi.fn(), fileAction: vi.fn(), openOutside: vi.fn() }) }));

const diff: FileDiff = {
  path: "src/a.ts",
  status: "modified",
  additions: 1,
  deletions: 1,
  patch: ["diff --git a/src/a.ts b/src/a.ts", "--- a/src/a.ts", "+++ b/src/a.ts", "@@ -1,1 +1,1 @@", "-const a = 1;", "+const a = 2;"].join("\n"),
};

describe("DiffViewerPane split width guidance", () => {
  afterEach(() => { vi.restoreAllMocks(); vi.unstubAllGlobals(); });

  it("shows a visible width note without hover when Split is disabled below 560 px and hides it when widened", () => {
    let width = 420;
    let notify: (() => void) | undefined;
    vi.stubGlobal("ResizeObserver", class {
      constructor(cb: () => void) { notify = cb; }
      observe() {}
      disconnect() {}
    });
    vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(() => width);

    const session = sessionFor({ projectId: "p1", worktreeId: "wt-1", revision: "rev" });
    render(
      <DiffViewerPane
        session={session}
        diff={diff}
        diffScope="worktree"
        otherScopeAvailable={false}
        locked={false}
        browserReadOnly={false}
        onSelectScope={vi.fn()}
        onAfterMutation={vi.fn().mockResolvedValue(undefined)}
        onJumpToLine={vi.fn()}
        onOpenFile={vi.fn()}
        onClose={vi.fn()}
      />,
    );

    expect(screen.getByRole("radio", { name: "Split" })).toBeDisabled();
    expect(screen.getByRole("note")).toHaveTextContent("Split needs 560 px+");

    width = 640;
    act(() => notify?.());
    expect(screen.getByRole("radio", { name: "Split" })).toBeEnabled();
    expect(screen.queryByRole("note")).toBeNull();
  });
});
