import { useRef, useState } from "react";
import { act, cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useUi, type StashedPrompt } from "../../../../../product/state/ui";
import { Toasts } from "../../../../../product/ui/Toasts";
import { makeTestThread } from "../../../tests/threadFixtures";
import { ComposerPlusMenu } from "../../menu/ComposerPlusMenu";
import { StashDrawer } from "../ComposerExtras";
import { useStash } from "../useStash";

vi.mock("../../../../usage", () => ({ openUsageSession: vi.fn() }));
vi.mock("../../../../../lib/storage", async (original) => ({
  ...await original<typeof import("../../../../../lib/storage")>(),
  readJson: () => null,
  writeJson: vi.fn(),
}));

const thread = makeTestThread({ id: "synthetic-thread" });
const draftB = "Another unsent draft";
const entry = (id: string, text: string): StashedPrompt => ({ id, text, at: "2026-12-01T00:00:00Z" });
const a = entry("a", "Earlier prompt");
const prefix = "A repeated beginning that exceeds the deletion label limit by several words ";
const similar = [entry("one", prefix + "alpha"), entry("two", prefix + "beta")];
const unused = () => { throw new Error("Unexpected unrelated menu action"); };
const initial = useUi.getState();

beforeEach(() => {
  vi.stubGlobal("fetch", vi.fn(async () => { throw new Error("No network in stash fixture"); }));
});

afterEach(() => {
  cleanup();
  useUi.setState(initial, true);
  vi.unstubAllGlobals();
});

function Fixture() {
  const field = useRef<HTMLTextAreaElement>(null);
  const opener = useRef<HTMLButtonElement>(null);
  const menu = useRef<HTMLDivElement>(null);
  const [open, setOpen] = useState(false);
  const draft = useUi((s) => s.drafts[thread.id] ?? "");
  const stashes = useUi((s) => s.stashes[thread.id] ?? []);
  const setDraft = useUi((s) => s.setDraft);
  const actions = useStash({ thread, draft, stashes, field, setDraft });
  return (
    <>
      <textarea ref={field} aria-label="Draft" value={draft} onChange={(e) => setDraft(thread.id, e.target.value)} />
      <button ref={opener} onClick={() => setOpen(!open)}>Composer actions</button>
      <ComposerPlusMenu
        id="synthetic-menu"
        panelRef={menu}
        trigger={() => opener.current}
        open={open}
        onClose={() => setOpen(false)}
        onAttach={unused}
        onOpenSkills={unused}
        modelValue="Fixture"
        modelTitle="Fixture"
        modelDisabled
        modelOpen={false}
        onOpenModel={unused}
        effortLabel={null}
        effortDisabled
        onOpenEffort={unused}
        access={null}
        onOpenAccess={unused}
        stashCount={stashes.length}
        onOpenStash={() => actions.setStashOpen(!actions.stashOpen)}
        onSearchHistory={unused}
      >
        {null}
      </ComposerPlusMenu>
      {actions.stashOpen && (
        <StashDrawer
          entries={stashes}
          onRestore={actions.restoreStash}
          onDelete={actions.dropStash}
          onClose={() => actions.setStashOpen(false)}
        />
      )}
      <Toasts />
    </>
  );
}

async function openDrawer(entries: StashedPrompt[], draft = "") {
  useUi.setState({ drafts: { [thread.id]: draft }, stashes: { [thread.id]: entries } });
  const user = userEvent.setup();
  render(<Fixture />);
  await user.click(screen.getByRole("button", { name: "Composer actions" }));
  await user.click(screen.getByRole("menuitem", { name: /Stashed prompts/ }));
  return { user, panel: within(screen.getByRole("region", { name: "Stashed prompts" })) };
}

const remaining = () => useUi.getState().stashes[thread.id] ?? [];

it("restores one entry into an empty composer and keeps the other", async () => {
  const { user, panel } = await openDrawer([a, ...similar]);
  await user.click(panel.getByRole("button", { name: a.text }));
  expect(screen.getByRole("textbox", { name: "Draft" })).toHaveValue(a.text);
  expect(screen.getByRole("textbox", { name: "Draft" })).toHaveFocus();
  expect(remaining()).toEqual(similar);
});

it("keeps the unsent text recoverable before replacing it with a stash", async () => {
  const { user, panel } = await openDrawer([a], draftB);
  await user.click(panel.getByRole("button", { name: a.text }));
  const accessible = [useUi.getState().drafts[thread.id], ...remaining().map((row) => row.text)];
  expect(accessible).toEqual(expect.arrayContaining([a.text, draftB]));
  expect(screen.getByRole("textbox", { name: "Draft" })).toHaveValue(a.text);
  expect(screen.getByRole("textbox", { name: "Draft" })).toHaveFocus();
});

it("restores directly without parking whitespace-only drafts", async () => {
  const { user, panel } = await openDrawer([a], "   \n  ");
  await user.click(panel.getByRole("button", { name: a.text }));
  expect(screen.getByRole("textbox", { name: "Draft" })).toHaveValue(a.text);
  expect(remaining()).toEqual([]);
});

it("gives distinct delete controls to stashes sharing a long prefix", async () => {
  const { panel } = await openDrawer(similar);
  const buttons = panel.getAllByRole("button", { name: /^Delete stash/ });
  expect(buttons).toHaveLength(2);
  expect(new Set(buttons.map((b) => b.getAttribute("aria-label"))).size).toBe(2);
});

it("gives distinct delete controls to stashes differing only in the middle or with identical text", async () => {
  const suffix = " and a shared ending that also exceeds the truncation limit";
  const middle = [entry("m1", prefix + "alpha" + suffix), entry("m2", prefix + "beta" + suffix)];
  const dupes = [entry("d1", "Same prompt"), entry("d2", "Same prompt")];
  const { panel } = await openDrawer([...middle, ...dupes]);
  const buttons = panel.getAllByRole("button", { name: /^Delete stash/ });
  expect(buttons).toHaveLength(4);
  const labels = buttons.map((b) => b.getAttribute("aria-label") ?? "");
  expect(new Set(labels).size).toBe(4);
  expect(labels[0]).toContain("alpha");
  expect(labels[1]).toContain("beta");
  expect(labels[2]).toContain("(1 of 2)");
  expect(labels[3]).toContain("(2 of 2)");
});

it("keeps an ambiguous deletion reversible or waits for confirmation", async () => {
  const { user, panel } = await openDrawer(similar);
  const buttons = panel.getAllByRole("button", { name: /^Delete stash/ });
  expect(buttons).toHaveLength(2);
  await user.click(buttons[0]!);
  const undo = screen.queryByRole("button", { name: /undo/i });
  if (undo) await user.click(undo);
  expect(remaining().map((row) => row.id).sort()).toEqual(["one", "two"]);
});

it("cancels delete confirmation via Cancel and Escape while returning focus to the delete button", async () => {
  const { user, panel } = await openDrawer(similar);
  const firstDelete = panel.getAllByRole("button", { name: /^Delete stash/ })[0]!;
  const firstLabel = firstDelete.getAttribute("aria-label")!;
  await user.click(firstDelete);
  expect(panel.getByRole("button", { name: "Cancel" })).toHaveFocus();
  await user.click(panel.getByRole("button", { name: "Cancel" }));
  expect(panel.getByRole("button", { name: firstLabel })).toHaveFocus();
  expect(remaining().map((row) => row.id)).toEqual(["one", "two"]);

  await user.click(panel.getByRole("button", { name: firstLabel }));
  expect(panel.getByRole("button", { name: "Cancel" })).toHaveFocus();
  await user.keyboard("{Escape}");
  expect(screen.getByRole("region", { name: "Stashed prompts" })).toBeVisible();
  expect(panel.getByRole("button", { name: firstLabel })).toHaveFocus();
  expect(remaining().map((row) => row.id)).toEqual(["one", "two"]);

  await user.keyboard("{Escape}");
  expect(screen.queryByRole("region", { name: "Stashed prompts" })).toBeNull();
  expect(screen.getByRole("button", { name: "Composer actions" })).toHaveFocus();
});

it("confirms deletion, focuses the sibling or close button, and supports toast undo recovery", async () => {
  const { user, panel } = await openDrawer(similar);
  const firstDelete = panel.getAllByRole("button", { name: /^Delete stash/ })[0]!;
  await user.click(firstDelete);
  await user.click(panel.getByRole("button", { name: /^Confirm delete stash/ }));
  expect(remaining().map((row) => row.id)).toEqual(["two"]);
  expect(panel.getByRole("button", { name: similar[1]!.text })).toHaveFocus();

  await user.click(screen.getByRole("button", { name: "Undo" }));
  expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
  expect(remaining().map((row) => row.id)).toEqual(["one", "two"]);
  expect(panel.getByRole("button", { name: similar[0]!.text })).toBeVisible();

  await user.click(panel.getAllByRole("button", { name: /^Delete stash/ })[0]!);
  await user.click(panel.getByRole("button", { name: /^Confirm delete stash/ }));
  await user.click(panel.getByRole("button", { name: /^Delete stash/ }));
  await user.click(panel.getByRole("button", { name: /^Confirm delete stash/ }));
  expect(remaining()).toEqual([]);
  expect(panel.getByRole("button", { name: "Close stash" })).toHaveFocus();
});

it("prevents duplicate parking on rapid double-restore and preserves both drafts on back-to-back restores", () => {
  const first = entry("r1", "First stash");
  const second = entry("r2", "Second stash");
  let actionsRef: ReturnType<typeof useStash> | null = null;
  function RapidFixture() {
    const field = useRef<HTMLTextAreaElement>(null);
    const draft = useUi((s) => s.drafts[thread.id] ?? "");
    const stashes = useUi((s) => s.stashes[thread.id] ?? []);
    const setDraft = useUi((s) => s.setDraft);
    const actions = useStash({ thread, draft, stashes, field, setDraft });
    actionsRef = actions;
    return <textarea ref={field} aria-label="Draft" value={draft} onChange={(e) => setDraft(thread.id, e.target.value)} />;
  }

  useUi.setState({ drafts: { [thread.id]: "" }, stashes: { [thread.id]: [first, second] } });
  const view = render(<RapidFixture />);
  act(() => {
    actionsRef!.restoreStash(first.id);
    actionsRef!.restoreStash(first.id);
  });
  expect(useUi.getState().drafts[thread.id]).toBe(first.text);
  expect(remaining()).toEqual([second]);

  act(() => {
    useUi.setState({ drafts: { [thread.id]: "" }, stashes: { [thread.id]: [first, second] } });
  });
  view.rerender(<RapidFixture />);
  act(() => {
    actionsRef!.restoreStash(first.id);
    actionsRef!.restoreStash(second.id);
  });
  expect(useUi.getState().drafts[thread.id]).toBe(second.text);
  expect(remaining().map((row) => row.text)).toEqual([first.text]);
});
