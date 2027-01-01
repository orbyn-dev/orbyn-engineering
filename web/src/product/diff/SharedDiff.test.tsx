// @vitest-environment jsdom
import "@testing-library/jest-dom/vitest";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useComposerChips } from "../state/composerChipStore";
import { useUi } from "../state/ui";
import { useWorkspace } from "../state/workspace";
import {
  DiffPatch,
  LARGE_DIFF_BYTES,
  SemDiffModeToggle,
  buildSemDiffParams,
  extractHeaderMeta,
  measurePatch,
  numberRows,
  parseDiffLinesSafe,
  previewSlice,
  targetEditorLine,
  type PatchActions,
} from "./index";

const SAMPLE_PATCH = [
  "diff --git a/src/app.ts b/src/app.ts",
  "rename from src/legacy.ts",
  "similarity index 92%",
  "new mode 100755",
  "--- a/src/legacy.ts",
  "+++ b/src/app.ts",
  "@@ -1,3 +1,4 @@ export function run()",
  " const a = 1;",
  "-const b = 2;",
  "+const b = 20;",
  "+const c = 30;",
  " export { a, b, c };",
].join("\n");

beforeEach(() => {
  useUi.setState({ diffLayout: "stacked", diffWrapLines: true });
  useWorkspace.setState({ threads: {} });
  useComposerChips.setState({ chips: {}, sent: {} });
});

afterEach(() => {
  cleanup();
});

describe("product/diff shared model & viewer helpers", () => {
  it("extracts rename, mode, and file header metadata and safely parses headerless/conflict patches", () => {
    const meta = extractHeaderMeta(SAMPLE_PATCH);
    expect(meta).toEqual({
      renameFrom: "src/legacy.ts",
      similarity: 92,
      modeNote: "mode 100755",
      fromFile: "a/src/legacy.ts",
      toFile: "b/src/app.ts",
    });

    const fallback = parseDiffLinesSafe("--- a/foo.ts\n+++ b/foo.ts\n-old\n+new\n context\n");
    expect(fallback.map((line) => line.kind)).toEqual(["meta", "meta", "del", "add", "ctx"]);
  });

  it("measures and slices oversized patches and resolves deletion rows to the nearest new-file line", () => {
    const huge = Array.from({ length: 7000 }, (_, i) => `+line_${i}`).join("\n");
    const stats = measurePatch(huge);
    expect(stats.exceedsLines).toBe(true);
    expect(stats.bytes).toBeLessThan(LARGE_DIFF_BYTES);
    expect(previewSlice(huge).split("\n").length).toBeLessThanOrEqual(1500);

    const rows = numberRows(parseDiffLinesSafe(SAMPLE_PATCH));
    // Row 2 is "-const b = 2;" (del), immediately followed by "+const b = 20;" at newNo 2.
    expect(rows[2]?.line.kind).toBe("del");
    expect(targetEditorLine(rows, 2)).toBe(2);
    // Row 4 is "+const c = 30;" at newNo 3.
    expect(targetEditorLine(rows, 4)).toBe(3);
  });
});

describe("product/diff DiffPatch parity across Chat right-panel and Code IDE modes", () => {
  it("supports Unified & Split layouts, review comments, and hunk revert in Chat right-panel mode", () => {
    const lines = parseDiffLinesSafe(SAMPLE_PATCH);
    const revert = vi.fn(async () => undefined);
    const actions: PatchActions = { revertible: true, revert };

    const { container, rerender } = render(
      <DiffPatch
        lines={lines}
        path="src/app.ts"
        threadId="t-1"
        origin="worktree"
        needle=""
        current={null}
        full={false}
        split
        onShowAll={vi.fn()}
        actions={actions}
      />,
    );

    expect(container.querySelector(".d2")).toHaveAttribute("data-layout", "stacked");

    // Clicking a new-side gutter opens the inline review comment box.
    const commentBtn = container.querySelector<HTMLButtonElement>('.d2 .gut[aria-label="Comment on line 3"]');
    expect(commentBtn).not.toBeNull();
    fireEvent.click(commentBtn!);
    expect(screen.getByRole("textbox", { name: /Review comment on src\/app\.ts line 3/i })).toBeInTheDocument();

    // Switching to Split layout renders side-by-side pairs.
    useUi.setState({ diffLayout: "split" });
    rerender(
      <DiffPatch
        lines={lines}
        path="src/app.ts"
        threadId="t-1"
        origin="worktree"
        needle=""
        current={null}
        full={false}
        split
        onShowAll={vi.fn()}
        actions={actions}
      />,
    );
    expect(container.querySelector(".d2")).toHaveAttribute("data-layout", "split");
    expect(container.querySelectorAll(".sp2").length).toBeGreaterThan(0);

    // Clicking Revert hunk opens confirmation dialog and invokes callback on confirm.
    fireEvent.click(screen.getByRole("button", { name: "Revert hunk" }));
    const dialog = screen.getByRole("dialog", { name: "Revert this hunk?" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Revert hunk" }));
    expect(revert).toHaveBeenCalledTimes(1);
  });

  it("supports gutter line jump, suppresses review-comment hotkeys, and unstages hunks in Code IDE mode", () => {
    const lines = parseDiffLinesSafe(SAMPLE_PATCH);
    const onJump = vi.fn();
    const unstage = vi.fn(async () => undefined);
    const actions: PatchActions = {
      revertible: false,
      stagedScope: true,
      linesEditable: false,
      unstage,
    };

    const { container } = render(
      <DiffPatch
        lines={lines}
        path="src/app.ts"
        threadId="t-1"
        origin="ide:wt-1:staged"
        needle=""
        current={null}
        full={false}
        split
        onShowAll={vi.fn()}
        actions={actions}
        reviewComments={false}
        onGutterLineActivate={onJump}
      />,
    );

    // Pressing C or Shift+ArrowDown must never open review comment UI in IDE mode, and SR hint omits C/Shift+Arrow.
    const patchEl = container.querySelector<HTMLElement>(".d2")!;
    const hintId = patchEl.getAttribute("aria-describedby")!;
    expect(document.getElementById(hintId)?.textContent).toBe(
      "Arrow keys move between lines, Enter or Space on a line number jumps to that line.",
    );
    fireEvent.keyDown(patchEl, { key: "ArrowDown" });
    fireEvent.keyDown(patchEl, { key: "c" });
    fireEvent.keyDown(patchEl, { key: "ArrowDown", shiftKey: true });
    expect(screen.queryByRole("textbox", { name: /Review comment/i })).toBeNull();
    expect(screen.queryByRole("toolbar", { name: "Selection" })).toBeNull();

    // Clicking a jumpable gutter calls onGutterLineActivate with the resolved target line.
    const jumpBtn = container.querySelector<HTMLButtonElement>('.d2 .gut[aria-label="Jump to line 3"]');
    expect(jumpBtn).not.toBeNull();
    fireEvent.click(jumpBtn!);
    expect(onJump).toHaveBeenCalledWith(4, 3);

    // Unstage hunk button invokes callback directly.
    fireEvent.click(screen.getByRole("button", { name: "Unstage hunk" }));
    expect(unstage).toHaveBeenCalledTimes(1);
  });

  it("provides shared SemDiffModeToggle and scope params builder", () => {
    const onChange = vi.fn();
    render(<SemDiffModeToggle mode="line" onChange={onChange} />);
    expect(screen.getByRole("button", { name: "Line" })).toHaveAttribute("aria-pressed", "true");
    fireEvent.click(screen.getByRole("button", { name: "Semantic" }));
    expect(onChange).toHaveBeenCalledWith("semantic");

    expect(buildSemDiffParams("t-1", "worktree", "main", null)).toEqual({ threadId: "t-1" });
    expect(buildSemDiffParams("t-1", "staged", "main", null)).toEqual({ threadId: "t-1", staged: true });
    expect(buildSemDiffParams("t-1", "branch", "main", null)).toEqual({ threadId: "t-1", range: "main..HEAD" });
    expect(buildSemDiffParams("t-1", "commit", "main", "abc123")).toEqual({ threadId: "t-1", range: "abc123^..abc123" });
  });

  it("restores focus to the row gutter after closing comment form, inline editor, or removing a pending comment chip", async () => {
    const user = userEvent.setup();
    const saveLine = vi.fn(async () => true);
    render(
      <>
        <input aria-label="External diff input" />
        <DiffPatch lines={parseDiffLinesSafe(SAMPLE_PATCH)} path="src/app.ts" threadId="t-focus" origin="rev-1"
          needle="" current={null} full={false} split={false} onShowAll={vi.fn()} actions={{ revertible: false, saveLine }} />
      </>,
    );

    const gut3 = screen.getByRole("button", { name: "Comment on line 3" });
    await user.click(gut3);
    screen.getByRole("textbox", { name: /Review comment/ }).focus();
    await user.keyboard("{Escape}");
    expect(gut3).toHaveFocus();

    await user.click(gut3);
    await user.type(screen.getByRole("textbox", { name: /Review comment/ }), "looks good");
    await user.click(screen.getByRole("button", { name: "Comment" }));
    expect(gut3).toHaveFocus();
    await user.click(screen.getByRole("button", { name: "Remove comment" }));
    expect(gut3).toHaveFocus();

    await user.click(screen.getByRole("button", { name: "Edit line 3" }));
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.getByRole("button", { name: "Comment on line 3" })).toHaveFocus();

    await user.click(screen.getByRole("button", { name: "Edit line 3" }));
    const field = screen.getByRole("textbox", { name: "Edit line 3" });
    await user.clear(field);
    await user.type(field, "export const b = 2;");
    await user.click(screen.getByRole("button", { name: "Save line" }));
    await waitFor(() => expect(saveLine).toHaveBeenCalledTimes(1));
    expect(screen.getByRole("button", { name: "Comment on line 3" })).toHaveFocus();

    await user.click(screen.getByRole("button", { name: "Comment on line 3" }));
    const external = screen.getByRole("textbox", { name: "External diff input" });
    external.focus();
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(external).toHaveFocus();
  });

  it("gates the gutter line-jump screen-reader hint on numbered patches (UX-422)", () => {
    const renamePatch = ["diff --git a/old.ts b/new.ts", "similarity index 100%", "rename from old.ts", "rename to new.ts"].join("\n");
    const { container, rerender } = render(
      <DiffPatch
        lines={parseDiffLinesSafe(renamePatch)}
        path="new.ts"
        threadId="t-hint"
        origin="rev-1"
        needle=""
        current={null}
        full={false}
        split={false}
        onShowAll={vi.fn()}
        reviewComments={false}
        onGutterLineActivate={vi.fn()}
      />,
    );
    const getHint = () => {
      const group = screen.getByRole("group", { name: "Patch" });
      const hintId = group.getAttribute("aria-describedby");
      return hintId ? container.querySelector(`#${CSS.escape(hintId)}`)?.textContent ?? "" : "";
    };
    expect(getHint()).toBe("Arrow keys move between lines.");
    expect(getHint()).not.toMatch(/Enter or Space on a line number/);

    rerender(
      <DiffPatch
        lines={parseDiffLinesSafe(SAMPLE_PATCH)}
        path="src/app.ts"
        threadId="t-hint"
        origin="rev-1"
        needle=""
        current={null}
        full={false}
        split={false}
        onShowAll={vi.fn()}
        reviewComments={false}
        onGutterLineActivate={vi.fn()}
      />,
    );
    expect(getHint()).toContain("Enter or Space on a line number jumps to that line.");
  });

  it.each(["pointer", "keyboard"] as const)(
    "keeps a pending comment draft bound to its original line when activating another gutter via %s (UX-1024)",
    async (mode) => {
      const user = userEvent.setup();
      render(
        <DiffPatch
          lines={parseDiffLinesSafe(SAMPLE_PATCH)}
          path="src/app.ts"
          threadId="t-ux1024"
          origin="worktree"
          needle=""
          current={null}
          full={false}
          split
          onShowAll={vi.fn()}
        />,
      );
      const gutter = (line: number) => screen.getByRole("button", { name: `Comment on line ${line}` });

      await user.click(gutter(2));
      await user.type(screen.getByRole("textbox", { name: /Review comment on .*line 2/i }), "Only about line two");

      if (mode === "pointer") {
        await user.click(gutter(3));
      } else {
        gutter(3).focus();
        await user.keyboard("{Enter}");
      }

      const line3Box = screen.getByRole("textbox", { name: /Review comment on .*line 3/i });
      expect(line3Box).toHaveValue("");
      expect(screen.getByRole("button", { name: "Comment" })).toBeDisabled();

      await user.type(line3Box, "About line three");
      await user.click(screen.getByRole("button", { name: "Comment" }));
      expect(useComposerChips.getState().chips["t-ux1024"]).toHaveLength(1);
      expect(useComposerChips.getState().chips["t-ux1024"]![0]).toMatchObject({
        kind: "review",
        path: "src/app.ts",
        line: 3,
        comment: "About line three",
      });

      if (mode === "pointer") {
        await user.click(gutter(2));
      } else {
        gutter(2).focus();
        await user.keyboard("{Enter}");
      }
      const line2Box = screen.getByRole("textbox", { name: /Review comment on .*line 2/i });
      expect(line2Box).toHaveValue("Only about line two");

      await user.click(screen.getByRole("button", { name: "Comment" }));
      expect(useComposerChips.getState().chips["t-ux1024"]).toHaveLength(2);
      expect(useComposerChips.getState().chips["t-ux1024"]![1]).toMatchObject({
        kind: "review",
        path: "src/app.ts",
        line: 2,
        comment: "Only about line two",
      });

      await user.click(gutter(2));
      expect(screen.getByRole("textbox", { name: /Review comment on .*line 2/i })).toHaveValue("");
    },
  );

  it("isolates drafts across Cancel, Shift-range extension, and keyboard C activation (UX-1024)", async () => {
    const user = userEvent.setup();
    render(
      <DiffPatch
        lines={parseDiffLinesSafe(SAMPLE_PATCH)}
        path="src/app.ts"
        threadId="t-ux1024-iso"
        origin="worktree"
        needle=""
        current={null}
        full={false}
        split
        onShowAll={vi.fn()}
      />,
    );
    const gutter = (line: number) => screen.getByRole("button", { name: `Comment on line ${line}` });

    await user.click(gutter(2));
    await user.type(screen.getByRole("textbox", { name: /Review comment on .*line 2/i }), "Keep on line two");

    // Shift+clicking line 3 extends into range 2-3 without carrying line 2's single-line draft.
    await user.keyboard("{Shift>}");
    await user.click(gutter(3));
    await user.keyboard("{/Shift}");
    await user.click(screen.getByRole("button", { name: "Comment" }));
    expect(screen.getByRole("textbox", { name: /Review comment on .*line 2–3/i })).toHaveValue("");
    await user.click(screen.getByRole("button", { name: "Cancel" }));

    // Arrow navigation + C to line 3 opens an empty draft for line 3.
    expect(gutter(3)).toHaveFocus();
    await user.keyboard("{ArrowUp}");
    expect(gutter(2)).toHaveFocus();
    await user.keyboard("{ArrowDown}");
    expect(gutter(3)).toHaveFocus();
    await user.keyboard("c");
    expect(screen.getByRole("textbox", { name: /Review comment on .*line 3/i })).toHaveValue("");

    // Cancelling line 3 preserves line 2's draft; cancelling line 2 clears it.
    await user.keyboard("{Escape}");
    await user.click(gutter(2));
    expect(screen.getByRole("textbox", { name: /Review comment on .*line 2/i })).toHaveValue("Keep on line two");
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    await user.click(gutter(2));
    expect(screen.getByRole("textbox", { name: /Review comment on .*line 2/i })).toHaveValue("");
  });

  it("isolates unsaved drafts when the thread checkout cwd changes while mounted (UX-1024)", async () => {
    const user = userEvent.setup();
    const lines = parseDiffLinesSafe(SAMPLE_PATCH);
    useWorkspace.setState({ threads: { "t-ux1024-cwd": { id: "t-ux1024-cwd", cwd: "/repo-a" } as never } });
    const { rerender } = render(
      <DiffPatch
        lines={lines}
        path="src/app.ts"
        threadId="t-ux1024-cwd"
        origin="worktree"
        needle=""
        current={null}
        full={false}
        split
        onShowAll={vi.fn()}
      />,
    );

    await user.click(screen.getByRole("button", { name: "Comment on line 2" }));
    await user.type(screen.getByRole("textbox", { name: /Review comment on .*line 2/i }), "Draft on repo A");

    act(() => {
      useWorkspace.setState({ threads: { "t-ux1024-cwd": { id: "t-ux1024-cwd", cwd: "/repo-b" } as never } });
    });
    rerender(
      <DiffPatch
        lines={lines}
        path="src/app.ts"
        threadId="t-ux1024-cwd"
        origin="worktree"
        needle=""
        current={null}
        full={false}
        split
        onShowAll={vi.fn()}
      />,
    );
    expect(screen.getByRole("textbox", { name: /Review comment on .*line 2/i })).toHaveValue("");

    act(() => {
      useWorkspace.setState({ threads: { "t-ux1024-cwd": { id: "t-ux1024-cwd", cwd: "/repo-a" } as never } });
    });
    rerender(
      <DiffPatch
        lines={lines}
        path="src/app.ts"
        threadId="t-ux1024-cwd"
        origin="worktree"
        needle=""
        current={null}
        full={false}
        split
        onShowAll={vi.fn()}
      />,
    );
    expect(screen.getByRole("textbox", { name: /Review comment on .*line 2/i })).toHaveValue("Draft on repo A");
  });
});
