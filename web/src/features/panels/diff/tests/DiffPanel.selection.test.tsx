import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useComposerChips } from "../../../../product/state/composerChipStore";
import { useUi } from "../../../../product/state/ui";
import { DiffPanel } from "../DiffPanel";
import { DIFF_HEADER, DIFF_HUNK_1, awaitDiffPatch, setupDiffTestSpies } from "../support/test-support";

const MULTI_DELETE_HUNK = [
  "@@ -14,4 +14,2 @@ after(req)",
  " export function after(req) {",
  "-  const legacy = true",
  "-  return \"/home\"",
  " }",
  "",
].join("\n");

const EXPECTED_ACTIONS = ["Comment", "Send selection to engine", "Copy"];

function actionLabels(patch: HTMLElement): string[] {
  const bar = within(patch).queryByRole("toolbar", { name: "Selection" });
  if (!bar) return [];
  return within(bar)
    .getAllByRole("button")
    .map((btn) => btn.textContent || btn.getAttribute("aria-label") || "");
}

async function renderPatch(patchBody = DIFF_HUNK_1, options: { layout?: "stacked" | "split"; width?: number } = {}) {
  useUi.setState({ diffLayout: options.layout ?? "stacked" });
  setupDiffTestSpies({
    width: options.width,
    diffImpl: async () => [{
      path: "auth/redirect.ts",
      status: "modified",
      additions: 2,
      deletions: 1,
      patch: DIFF_HEADER + patchBody,
    }],
  });
  render(<DiffPanel threadId="t" />);
  await screen.findByRole("button", { name: "Scope: Working tree" });
  return awaitDiffPatch();
}

beforeEach(() => {
  Element.prototype.scrollIntoView = vi.fn();
  useUi.setState({ diffLayout: "stacked" });
  useComposerChips.setState({ chips: {}, sent: {} });
});

afterEach(() => {
  vi.restoreAllMocks();
  useComposerChips.setState({ chips: {}, sent: {} });
});

describe("DiffPanel selection across deleted lines (UX-676)", () => {
  it.each([
    {
      name: "drag down from line 14 onto deletion",
      fromLine: 14,
      toKind: "del" as const,
      expectedRows: 2,
      expectedAnchorLine: 14,
      expectedLine: 14,
      expectedEndLine: undefined,
      expectedExcerpt: "export function after(req) {",
    },
    {
      name: "drag up from line 15 onto deletion",
      fromLine: 15,
      toKind: "del" as const,
      expectedRows: 2,
      expectedAnchorLine: 15,
      expectedLine: 15,
      expectedEndLine: undefined,
      expectedExcerpt: "  const next = req.query.next",
    },
    {
      name: "drag down from line 14 across deletion to line 15",
      fromLine: 14,
      toLine: 15,
      expectedRows: 3,
      expectedAnchorLine: 15,
      expectedLine: 14,
      expectedEndLine: 15,
      expectedExcerpt: "export function after(req) {\n  const next = req.query.next",
    },
    {
      name: "drag up from line 15 across deletion to line 14",
      fromLine: 15,
      toLine: 14,
      expectedRows: 3,
      expectedAnchorLine: 15,
      expectedLine: 14,
      expectedEndLine: 15,
      expectedExcerpt: "export function after(req) {\n  const next = req.query.next",
    },
    {
      name: "drag down across numbered pair 15 to 16",
      fromLine: 15,
      toLine: 16,
      expectedRows: 2,
      expectedAnchorLine: 16,
      expectedLine: 15,
      expectedEndLine: 16,
      expectedExcerpt: "  const next = req.query.next\n  return inside(next) ? next : \"/\"",
    },
    {
      name: "drag up across numbered pair 16 to 15",
      fromLine: 16,
      toLine: 15,
      expectedRows: 2,
      expectedAnchorLine: 16,
      expectedLine: 15,
      expectedEndLine: 16,
      expectedExcerpt: "  const next = req.query.next\n  return inside(next) ? next : \"/\"",
    },
  ])("$name shows anchored actions, preserves gutter focus, and stages the valid excerpt on Enter", async (tc) => {
    const user = userEvent.setup();
    const patch = await renderPatch();
    const inside = within(patch);
    const start = inside.getByRole("button", { name: `Comment on line ${tc.fromLine}` });
    const target = tc.toKind === "del"
      ? patch.querySelector<HTMLElement>(".l.del")!
      : inside.getByRole("button", { name: `Comment on line ${tc.toLine}` });
    expect(target).toBeInTheDocument();

    await user.pointer([
      { keys: "[MouseLeft>]", target: start },
      { target },
      { keys: "[/MouseLeft]", target },
    ]);

    expect(start).toHaveAttribute("aria-pressed", "true");
    expect(patch.querySelectorAll(".l.lsel")).toHaveLength(tc.expectedRows);
    expect(inside.queryByRole("textbox")).toBeNull();
    expect(actionLabels(patch)).toEqual(EXPECTED_ACTIONS);
    const anchorBtn = inside.getByRole("button", { name: `Comment on line ${tc.expectedAnchorLine}` });
    const bar = inside.getByRole("toolbar", { name: "Selection" });
    expect(bar.previousElementSibling).toBe(anchorBtn.closest(".l"));
    expect(start).toHaveFocus();
    expect(useComposerChips.getState().chips.t ?? []).toHaveLength(0);

    await user.keyboard("{Enter}");
    const chips = useComposerChips.getState().chips.t ?? [];
    expect(chips).toHaveLength(1);
    expect(chips[0]).toMatchObject({
      kind: "file",
      path: "auth/redirect.ts",
      line: tc.expectedLine,
      excerpt: tc.expectedExcerpt,
    });
    if (tc.expectedEndLine !== undefined) expect(chips[0]).toMatchObject({ endLine: tc.expectedEndLine });
  });

  it.each([
    {
      name: "Shift+Down from line 14 onto deletion",
      downSteps: 2,
      shiftKey: "ArrowDown",
      shiftCount: 1,
      expectedRows: 2,
      expectedAnchorLine: 14,
      expectedFocus: "patch" as const,
      expectedLine: 14,
      expectedEndLine: undefined,
      expectedExcerpt: "export function after(req) {",
    },
    {
      name: "Shift+Up from deletion to line 14",
      downSteps: 3,
      shiftKey: "ArrowUp",
      shiftCount: 1,
      expectedRows: 2,
      expectedAnchorLine: 14,
      expectedFocus: 14,
      expectedLine: 14,
      expectedEndLine: undefined,
      expectedExcerpt: "export function after(req) {",
    },
    {
      name: "Shift+Up from line 15 onto deletion",
      downSteps: 4,
      shiftKey: "ArrowUp",
      shiftCount: 1,
      expectedRows: 2,
      expectedAnchorLine: 15,
      expectedFocus: "patch" as const,
      expectedLine: 15,
      expectedEndLine: undefined,
      expectedExcerpt: "  const next = req.query.next",
    },
    {
      name: "Shift+Down from deletion to line 15",
      downSteps: 3,
      shiftKey: "ArrowDown",
      shiftCount: 1,
      expectedRows: 2,
      expectedAnchorLine: 15,
      expectedFocus: 15,
      expectedLine: 15,
      expectedEndLine: undefined,
      expectedExcerpt: "  const next = req.query.next",
    },
    {
      name: "Shift+Down from line 14 across deletion to line 15",
      downSteps: 2,
      shiftKey: "ArrowDown",
      shiftCount: 2,
      expectedRows: 3,
      expectedAnchorLine: 15,
      expectedFocus: 15,
      expectedLine: 14,
      expectedEndLine: 15,
      expectedExcerpt: "export function after(req) {\n  const next = req.query.next",
    },
    {
      name: "Shift+Up from line 15 across deletion to line 14",
      downSteps: 4,
      shiftKey: "ArrowUp",
      shiftCount: 2,
      expectedRows: 3,
      expectedAnchorLine: 15,
      expectedFocus: 14,
      expectedLine: 14,
      expectedEndLine: 15,
      expectedExcerpt: "export function after(req) {\n  const next = req.query.next",
    },
    {
      name: "Shift+Down across numbered pair 15 to 16",
      downSteps: 4,
      shiftKey: "ArrowDown",
      shiftCount: 1,
      expectedRows: 2,
      expectedAnchorLine: 16,
      expectedFocus: 16,
      expectedLine: 15,
      expectedEndLine: 16,
      expectedExcerpt: "  const next = req.query.next\n  return inside(next) ? next : \"/\"",
    },
    {
      name: "Shift+Up across numbered pair 16 to 15",
      downSteps: 5,
      shiftKey: "ArrowUp",
      shiftCount: 1,
      expectedRows: 2,
      expectedAnchorLine: 16,
      expectedFocus: 15,
      expectedLine: 15,
      expectedEndLine: 16,
      expectedExcerpt: "  const next = req.query.next\n  return inside(next) ? next : \"/\"",
    },
  ])("$name shows anchored actions, sets expected focus, and stages the valid excerpt on Enter", async (tc) => {
    const user = userEvent.setup();
    const patch = await renderPatch();
    const inside = within(patch);
    patch.focus();
    await user.keyboard("{ArrowDown}".repeat(tc.downSteps));
    await user.keyboard("{Shift>}" + `{${tc.shiftKey}}`.repeat(tc.shiftCount) + "{/Shift}");

    expect(patch.querySelectorAll(".l.lsel")).toHaveLength(tc.expectedRows);
    expect(inside.queryByRole("textbox")).toBeNull();
    expect(actionLabels(patch)).toEqual(EXPECTED_ACTIONS);
    const anchorBtn = inside.getByRole("button", { name: `Comment on line ${tc.expectedAnchorLine}` });
    const bar = inside.getByRole("toolbar", { name: "Selection" });
    expect(bar.previousElementSibling).toBe(anchorBtn.closest(".l"));
    const focusTarget = tc.expectedFocus === "patch"
      ? patch
      : inside.getByRole("button", { name: `Comment on line ${tc.expectedFocus}` });
    expect(focusTarget).toHaveFocus();
    expect(useComposerChips.getState().chips.t ?? []).toHaveLength(0);

    await user.keyboard("{Enter}");
    const chips = useComposerChips.getState().chips.t ?? [];
    expect(chips).toHaveLength(1);
    expect(chips[0]).toMatchObject({
      kind: "file",
      path: "auth/redirect.ts",
      line: tc.expectedLine,
      excerpt: tc.expectedExcerpt,
    });
    if (tc.expectedEndLine !== undefined) expect(chips[0]).toMatchObject({ endLine: tc.expectedEndLine });
  });

  it("hides toolbar and alert and stages nothing for a deletion alone in either direction", async () => {
    const user = userEvent.setup();
    const patch = await renderPatch(MULTI_DELETE_HUNK);
    const inside = within(patch);
    const deletedRows = patch.querySelectorAll<HTMLElement>(".l.del");
    expect(deletedRows).toHaveLength(2);
    expect(within(deletedRows[0]!).queryByRole("button")).toBeNull();

    // Forward Shift+Down across the two deleted rows only.
    patch.focus();
    await user.keyboard("{ArrowDown}{ArrowDown}{ArrowDown}{Shift>}{ArrowDown}{/Shift}");
    expect(patch.querySelectorAll(".l.lsel")).toHaveLength(2);
    expect(actionLabels(patch)).toEqual([]);
    expect(inside.queryByRole("alert")).toBeNull();
    expect(patch).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(useComposerChips.getState().chips.t ?? []).toHaveLength(0);

    // Reverse Shift+Up across the two deleted rows only, then extend to line 14.
    await user.keyboard("{Escape}");
    await user.keyboard("{Shift>}{ArrowUp}{/Shift}");
    expect(patch.querySelectorAll(".l.lsel")).toHaveLength(2);
    expect(actionLabels(patch)).toEqual([]);
    expect(inside.queryByRole("alert")).toBeNull();
    expect(patch).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(useComposerChips.getState().chips.t ?? []).toHaveLength(0);

    await user.keyboard("{Shift>}{ArrowUp}{/Shift}");
    expect(patch.querySelectorAll(".l.lsel")).toHaveLength(3);
    expect(actionLabels(patch)).toEqual(EXPECTED_ACTIONS);
    expect(inside.getByRole("button", { name: "Comment on line 14" })).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(useComposerChips.getState().chips.t ?? []).toMatchObject([
      { kind: "file", path: "auth/redirect.ts", line: 14, excerpt: "export function after(req) {" },
    ]);
  });

  it("supports Comment, Send selection to engine, Copy, Escape focus restore, and Split layout across a deletion", async () => {
    const user = userEvent.setup();
    const writeText = vi.fn(async () => undefined);
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });

    const patch = await renderPatch(DIFF_HUNK_1, { layout: "split", width: 900 });
    expect(patch).toHaveAttribute("data-layout", "split");
    const inside = within(patch);
    const start = inside.getByRole("button", { name: "Comment on line 14" });
    const deleted = patch.querySelector<HTMLElement>(".l.del")!;

    await user.pointer([
      { keys: "[MouseLeft>]", target: start },
      { target: deleted },
      { keys: "[/MouseLeft]", target: deleted },
    ]);
    expect(actionLabels(patch)).toEqual(EXPECTED_ACTIONS);

    await user.click(inside.getByRole("button", { name: "Copy" }));
    expect(writeText).toHaveBeenCalledWith("export function after(req) {");

    await user.click(inside.getByRole("button", { name: "Comment" }));
    const box = inside.getByRole("textbox", { name: "Review comment on auth/redirect.ts line 14" });
    expect(box).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(start).toHaveFocus();

    // Shift+Click after a drag ending on a deletion still extends the range.
    await user.pointer([
      { keys: "[MouseLeft>]", target: start },
      { target: deleted },
      { keys: "[/MouseLeft]", target: deleted },
    ]);
    await user.keyboard("{Shift>}");
    await user.click(inside.getByRole("button", { name: "Comment on line 15" }));
    await user.keyboard("{/Shift}");
    await user.click(inside.getByRole("button", { name: "Send selection to engine" }));
    expect(useComposerChips.getState().chips.t ?? []).toMatchObject([
      {
        kind: "file",
        path: "auth/redirect.ts",
        line: 14,
        endLine: 15,
        excerpt: "export function after(req) {\n  const next = req.query.next",
      },
    ]);
  });
});
