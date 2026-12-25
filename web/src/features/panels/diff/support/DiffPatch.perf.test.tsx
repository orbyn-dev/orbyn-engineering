// @vitest-environment jsdom
import "@testing-library/jest-dom/vitest";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { Profiler } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useComposerChips } from "../../../../product/state/composerChipStore";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { Patch } from "../DiffPatch";
import { numberRows, parsePatch, splitRows, type DiffLine } from "../diffModel";
import { hunksOf } from "../hunkModel";
import { buildHunkLookup, buildSplitIndex, ROW_HEIGHT_ESTIMATE } from "./patchWindow";

function makeLargeDiff(lineCount: number): DiffLine[] {
  const body = Array.from({ length: lineCount }, (_, i) => `+const line_${i} = ${i};`).join("\n");
  return parsePatch(`@@ -0,0 +1,${lineCount} @@\n${body}\n`);
}

function makeMultiHunkDiff(): DiffLine[] {
  return parsePatch(
    [
      "@@ -1,3 +1,4 @@ fn first()",
      " const a = 1;",
      "-const b = 2;",
      "+const b = 20;",
      "+const c = 30;",
      " const d = 4;",
      "@@ -20,3 +21,4 @@ fn second()",
      " const x = 10;",
      "-const y = 20;",
      "+const y = 200;",
      "+const z = 300;",
      " const w = 40;",
    ].join("\n"),
  );
}

const originalScrollIntoView = Element.prototype.scrollIntoView;

beforeEach(() => {
  Element.prototype.scrollIntoView = vi.fn();
  useUi.setState({ diffLayout: "stacked", diffWrapLines: true, drafts: {} });
  useWorkspace.setState({ threads: { t1: { id: "t1", cwd: "/repo" } as never } });
  useComposerChips.setState({ chips: {}, sent: {} });
});

afterEach(() => {
  Element.prototype.scrollIntoView = originalScrollIntoView;
  vi.restoreAllMocks();
  cleanup();
});

describe("DiffPatch performance & virtualization (#3443)", () => {
  it("hovering across hunks does not trigger React re-renders and updates data-hovered on hunk headers", () => {
    const lines = makeMultiHunkDiff();
    const onRender = vi.fn();

    render(
      <Profiler id="patch" onRender={onRender}>
        <Patch
          lines={lines}
          path="src/demo.ts"
          threadId="t1"
          origin="worktree"
          needle=""
          current={null}
          full
          split={false}
          onShowAll={vi.fn()}
          actions={{ revertible: true, revert: vi.fn().mockResolvedValue(undefined) }}
        />
      </Profiler>,
    );

    const patch = screen.getByRole("group", { name: "Patch" });
    const headers = Array.from(patch.querySelectorAll<HTMLElement>(".pd-hh"));
    expect(headers).toHaveLength(2);

    const rendersAfterMount = onRender.mock.calls.length;
    const hunk1Row = patch.querySelector<HTMLElement>('[data-row="2"]')!;
    const hunk2Row = patch.querySelector<HTMLElement>('[data-row="7"]')!;

    fireEvent.pointerEnter(hunk1Row);
    expect(headers[0]).toHaveAttribute("data-hovered");
    expect(headers[1]).not.toHaveAttribute("data-hovered");

    fireEvent.pointerEnter(hunk2Row);
    expect(headers[0]).not.toHaveAttribute("data-hovered");
    expect(headers[1]).toHaveAttribute("data-hovered");

    fireEvent.pointerEnter(hunk1Row);
    expect(headers[0]).toHaveAttribute("data-hovered");
    expect(headers[1]).not.toHaveAttribute("data-hovered");

    fireEvent.pointerLeave(patch);
    expect(headers[0]).not.toHaveAttribute("data-hovered");
    expect(headers[1]).not.toHaveAttribute("data-hovered");

    expect(onRender.mock.calls.length).toBe(rendersAfterMount);
  });

  it("bounds the first IDE patch commit and tracks the inner IDE scroller", () => {
    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(400);
    const mounts: number[] = [];
    const { container } = render(
      <div className="x2main">
        <div className="ide-diff-scroll">
          <Profiler id="ide" onRender={() => mounts.push(document.querySelectorAll(".ide-diff-scroll .l").length)}>
            <Patch lines={makeLargeDiff(5000)} path="src/huge.ts" threadId="t1" origin="ide:repo:worktree"
              needle="" current={null} full split={false} onShowAll={vi.fn()} />
          </Profiler>
        </div>
      </div>,
    );
    const scroller = container.querySelector<HTMLElement>(".ide-diff-scroll")!;
    expect(mounts[0]).toBeGreaterThan(0);
    scroller.scrollTop = 3000 * ROW_HEIGHT_ESTIMATE;
    fireEvent.scroll(scroller);
    expect(scroller.querySelector('[data-row="3000"]')).not.toBeNull();
    expect(Math.max(...mounts)).toBeLessThan(150);
  });

  it("virtualizes large diffs in Unified mode with spacers and updates the window on scroll", async () => {
    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(400);
    const lines = makeLargeDiff(1500);

    const { container } = render(
      <div className="x2main" style={{ height: 400, overflowY: "auto" }}>
        <Patch
          lines={lines}
          path="src/huge.ts"
          threadId="t1"
          origin="worktree"
          needle=""
          current={null}
          full
          split={false}
          onShowAll={vi.fn()}
        />
      </div>,
    );

    const patch = screen.getByRole("group", { name: "Patch" });
    const scroller = container.querySelector<HTMLElement>(".x2main")!;

    await waitFor(() => {
      const mounted = patch.querySelectorAll(".l").length;
      expect(mounted).toBeGreaterThan(20);
      expect(mounted).toBeLessThan(150);
    });
    expect(patch.querySelector('[data-spacer="top"]')).toBeNull();
    expect(patch.querySelector('[data-spacer="bottom"]')).not.toBeNull();
    expect(patch.querySelector('[data-row="1"]')).not.toBeNull();
    expect(patch.querySelector('[data-row="800"]')).toBeNull();

    // Scroll to row ~800
    scroller.scrollTop = 800 * ROW_HEIGHT_ESTIMATE;
    fireEvent.scroll(scroller);

    await waitFor(() => {
      expect(patch.querySelector('[data-row="800"]')).not.toBeNull();
    });
    expect(patch.querySelector('[data-row="1"]')).toBeNull();
    expect(patch.querySelector('[data-spacer="top"]')).not.toBeNull();
    expect(patch.querySelector('[data-spacer="bottom"]')).not.toBeNull();
    expect(patch.querySelectorAll(".l").length).toBeLessThan(150);
  });

  it("virtualizes large diffs in Split mode with spacers and updates the window on scroll", async () => {
    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(400);
    act(() => {
      useUi.setState({ diffLayout: "split" });
    });
    const lines = makeLargeDiff(1500);

    const { container } = render(
      <div className="x2main" style={{ height: 400, overflowY: "auto" }}>
        <Patch
          lines={lines}
          path="src/huge-split.ts"
          threadId="t1"
          origin="worktree"
          needle=""
          current={null}
          full
          split
          onShowAll={vi.fn()}
        />
      </div>,
    );

    const patch = screen.getByRole("group", { name: "Patch" });
    const scroller = container.querySelector<HTMLElement>(".x2main")!;

    await waitFor(() => {
      const mountedPairs = patch.querySelectorAll(".sp2").length;
      expect(mountedPairs).toBeGreaterThan(20);
      expect(mountedPairs).toBeLessThan(150);
    });
    expect(patch.querySelector('[data-spacer="bottom"]')).not.toBeNull();

    scroller.scrollTop = 900 * ROW_HEIGHT_ESTIMATE;
    fireEvent.scroll(scroller);

    await waitFor(() => {
      expect(patch.querySelector('[data-row="900"]')).not.toBeNull();
    });
    expect(patch.querySelector('[data-row="1"]')).toBeNull();
    expect(patch.querySelector('[data-spacer="top"]')).not.toBeNull();
    expect(patch.querySelectorAll(".sp2").length).toBeLessThan(150);
  });

  it("brings an offscreen Find match into the virtualized window", async () => {
    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(400);
    const lines = makeLargeDiff(1500);

    render(
      <div className="x2main" style={{ height: 400, overflowY: "auto" }}>
        <Patch
          lines={lines}
          path="src/find.ts"
          threadId="t1"
          origin="worktree"
          needle="line_1100"
          current={{ row: 1101, start: 6 }}
          full
          split={false}
          onShowAll={vi.fn()}
        />
      </div>,
    );

    const patch = screen.getByRole("group", { name: "Patch" });
    await waitFor(() => {
      expect(patch.querySelector('[data-row="1101"]')).not.toBeNull();
    });
    expect(patch.querySelector("mark.fhit[aria-current]")).toHaveTextContent("line_1100");
  });

  it("preserves inline comments, hunk actions, and unified/split toggle", () => {
    const lines = makeMultiHunkDiff();
    useComposerChips.setState({
      chips: {
        t1: [
          {
            id: "c1",
            kind: "review",
            path: "src/demo.ts",
            line: 2,
            excerpt: "const b = 20;",
            comment: "Check this constant",
            sourceRevision: "worktree",
            sourceCwd: "/repo",
          },
        ],
      },
      sent: {},
    });

    const revert = vi.fn().mockResolvedValue(undefined);
    const { rerender } = render(
      <Patch
        lines={lines}
        path="src/demo.ts"
        threadId="t1"
        origin="worktree"
        needle=""
        current={null}
        full
        split
        onShowAll={vi.fn()}
        actions={{ revertible: true, revert }}
      />,
    );

    expect(screen.getByText(/Check this constant/)).toBeInTheDocument();
    expect(screen.getAllByRole("button", { name: "Revert hunk" })).toHaveLength(2);

    act(() => {
      useUi.setState({ diffLayout: "split" });
    });
    rerender(
      <Patch
        lines={lines}
        path="src/demo.ts"
        threadId="t1"
        origin="worktree"
        needle=""
        current={null}
        full
        split
        onShowAll={vi.fn()}
        actions={{ revertible: true, revert }}
      />,
    );

    expect(screen.getByRole("group", { name: "Patch" })).toHaveAttribute("data-layout", "split");
    expect(screen.getByText(/Check this constant/)).toBeInTheDocument();
    expect(screen.getAllByRole("button", { name: "Revert hunk" })).toHaveLength(2);
  });

  it("precomputes O(1) hunk and split row lookups accurately", () => {
    const rows = numberRows(makeMultiHunkDiff());
    const hunks = hunksOf(rows);
    const lookup = buildHunkLookup(rows.length, hunks);

    expect(lookup.headerToHunk.get(hunks[0]!.at)).toBe(0);
    expect(lookup.headerToHunk.get(hunks[1]!.at)).toBe(1);
    expect(lookup.rowToHunk[0]).toBe(0);
    expect(lookup.rowToHunk[hunks[1]!.at - 1]).toBe(0);
    expect(lookup.rowToHunk[hunks[1]!.at]).toBe(1);
    expect(lookup.rowToHunk[rows.length - 1]).toBe(1);

    const pairs = splitRows(rows);
    const rowToSplit = buildSplitIndex(rows.length, pairs);
    for (let i = 0; i < rows.length; i += 1) {
      const idx = rowToSplit[i]!;
      expect(idx).toBeGreaterThanOrEqual(0);
      const pair = pairs[idx]!;
      expect(pair.left?.at === i || pair.right?.at === i).toBe(true);
    }
  });

  it("scrolling away while a Find match (current) is active does not snap scrollTop back", async () => {
    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(400);
    const lines = makeLargeDiff(1500);

    const { container } = render(
      <div className="x2main" style={{ height: 400, overflowY: "auto" }}>
        <Patch
          lines={lines}
          path="src/find-scroll.ts"
          threadId="t1"
          origin="worktree"
          needle="line_1100"
          current={{ row: 1101, start: 6 }}
          full
          split={false}
          onShowAll={vi.fn()}
        />
      </div>,
    );

    const patch = screen.getByRole("group", { name: "Patch" });
    const scroller = container.querySelector<HTMLElement>(".x2main")!;

    await waitFor(() => {
      expect(patch.querySelector('[data-row="1101"]')).not.toBeNull();
    });

    // User scrolls back near the top while `current` is still active
    scroller.scrollTop = 0;
    fireEvent.scroll(scroller);

    await waitFor(() => {
      expect(patch.querySelector('[data-row="1"]')).not.toBeNull();
    });
    expect(scroller.scrollTop).toBe(0);
    expect(patch.querySelector('[data-row="1101"]')).toBeNull();
  });

  it("switching Unified to Split while scrolled near the bottom of a paired -/+ diff does not render 0 rows", async () => {
    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(400);
    // 600 deletions followed by 600 additions -> 1201 unified rows, ~601 split rows
    const dels = Array.from({ length: 600 }, (_, i) => `-const old_${i} = ${i};`).join("\n");
    const adds = Array.from({ length: 600 }, (_, i) => `+const next_${i} = ${i};`).join("\n");
    const lines = parsePatch(`@@ -1,600 +1,600 @@\n${dels}\n${adds}\n`);

    const { container, rerender } = render(
      <div className="x2main" style={{ height: 400, overflowY: "auto" }}>
        <Patch
          lines={lines}
          path="src/paired.ts"
          threadId="t1"
          origin="worktree"
          needle=""
          current={null}
          full
          split
          onShowAll={vi.fn()}
        />
      </div>,
    );

    const patch = screen.getByRole("group", { name: "Patch" });
    const scroller = container.querySelector<HTMLElement>(".x2main")!;

    // Scroll near the bottom in Unified mode
    scroller.scrollTop = 1150 * ROW_HEIGHT_ESTIMATE;
    fireEvent.scroll(scroller);

    await waitFor(() => {
      expect(patch.querySelector('[data-row="1150"]')).not.toBeNull();
    });

    // Switch to Split mode (itemCount shrinks from 1201 to 601)
    act(() => {
      useUi.setState({ diffLayout: "split" });
    });
    rerender(
      <div className="x2main" style={{ height: 400, overflowY: "auto" }}>
        <Patch
          lines={lines}
          path="src/paired.ts"
          threadId="t1"
          origin="worktree"
          needle=""
          current={null}
          full
          split
          onShowAll={vi.fn()}
        />
      </div>,
    );

    await waitFor(() => {
      expect(patch).toHaveAttribute("data-layout", "split");
      expect(patch.querySelectorAll(".sp2").length).toBeGreaterThan(0);
    });
  });

  it("re-applies data-hovered after a hunk header scrolls out and back into the virtualized window", async () => {
    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockReturnValue(400);
    const lines = makeLargeDiff(1500);

    const { container } = render(
      <div className="x2main" style={{ height: 400, overflowY: "auto" }}>
        <Patch
          lines={lines}
          path="src/hover-scroll.ts"
          threadId="t1"
          origin="worktree"
          needle=""
          current={null}
          full
          split={false}
          onShowAll={vi.fn()}
          actions={{ revertible: true, revert: vi.fn().mockResolvedValue(undefined) }}
        />
      </div>,
    );

    const patch = screen.getByRole("group", { name: "Patch" });
    const scroller = container.querySelector<HTMLElement>(".x2main")!;

    await waitFor(() => {
      expect(patch.querySelector('.pd-hh[data-row="0"]')).not.toBeNull();
    });

    fireEvent.pointerEnter(patch.querySelector('[data-row="2"]')!);
    expect(patch.querySelector('.pd-hh[data-row="0"]')).toHaveAttribute("data-hovered");

    // Scroll far away so hunk header at row 0 unmounts
    scroller.scrollTop = 900 * ROW_HEIGHT_ESTIMATE;
    fireEvent.scroll(scroller);
    await waitFor(() => {
      expect(patch.querySelector('.pd-hh[data-row="0"]')).toBeNull();
    });

    // Scroll back to the top; data-hovered should re-apply to the remounted hunk header
    scroller.scrollTop = 0;
    fireEvent.scroll(scroller);
    await waitFor(() => {
      expect(patch.querySelector('.pd-hh[data-row="0"]')).toHaveAttribute("data-hovered");
    });
  });
});
