import { fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { EngineStatus } from "../../../generated/EngineStatus";
import { engines as fixtureEngines } from "../../../../mock/fixtures";
import { useWorkspace } from "../../../product/state/workspace";
import { ReassignPicker } from "./ReassignPicker";

/** The writer picker behind Reassign engine: frames acp-status-crew-writer-picker and acp-status-crew-writer-picker-narrow. */
const row = (id: string, name: string, extra: Partial<EngineStatus> = {}): EngineStatus => ({ ...fixtureEngines[0]!, id, name, installed: true, ...extra });
const REASON = "Orbyn cannot ask before it acts";

beforeEach(() => {
  useWorkspace.setState({
    engines: {
      data: [
        row("claude", "Claude Code"),
        row("codex", "Codex"),
        row("kimi", "Kimi Code"),
        row("kiro", "Kiro", { crew_role: "reviewer_only", crew_role_reason: REASON }),
        row("droid", "Factory Droid", { crew_role: "reviewer_only", crew_role_reason: REASON }),
      ],
      error: null,
      loading: false,
    },
  });
});

const IDS = ["claude", "codex", "kimi", "kiro", "droid"];
function open(props: Partial<Parameters<typeof ReassignPicker>[0]> = {}) {
  const onPick = vi.fn();
  const onClose = vi.fn();
  render(<ReassignPicker name="Use next in the auth redirect" current="claude" engines={IDS} onPick={onPick} onClose={onClose} {...props} />);
  return { onPick, onClose, dialog: screen.getByRole("dialog", { name: "Reassign engine" }) };
}

describe("the writer picker", () => {
  it("lists each engine as Can take this brief or Not offered with the service's reason (frame acp-status-crew-writer-picker)", () => {
    const { dialog } = open();
    expect(dialog).toHaveTextContent("Use next in the auth redirect · Builder · writes files");
    const can = within(within(dialog).getByRole("list", { name: "Can take this brief" }));
    expect(can.getAllByRole("radio").map((radio) => (radio as HTMLInputElement).value)).toEqual(["claude", "codex", "kimi"]);
    expect(within(dialog).getByText("Not offered: a brief that writes needs an engine Orbyn can ask")).toBeVisible();
    const off = within(within(dialog).getByRole("list", { name: "Not offered" }));
    for (const radio of off.getAllByRole("radio")) expect(radio).toBeDisabled();
    expect(off.getAllByText("Reviewer only. Orbyn cannot ask before it acts.")).toHaveLength(2);
    expect(within(dialog).getByRole("radio", { name: /^Kiro/ })).toHaveAccessibleDescription("Reviewer only. Orbyn cannot ask before it acts.");
  });

  it("shows the service's own sentence, and Crew's words when it sends none (frame acp-status-crew-writer-picker)", () => {
    useWorkspace.setState({
      engines: { data: [row("claude", "Claude Code"), row("a", "A", { crew_role: "reviewer_only", crew_role_reason: "Not yet confined for writing work" }), row("b", "B", { crew_role: "reviewer_only" })], error: null, loading: false },
    });
    open({ engines: ["claude", "a", "b"] });
    expect(screen.getByText("Reviewer only. Not yet confined for writing work.")).toBeVisible();
    expect(screen.getByText("Reviewer only. Orbyn cannot ask before it acts.")).toBeVisible();
  });

  it("starts on the engine the task has, keeps Reassign off until another engine is picked, then hands that engine on (frame acp-status-crew-writer-picker)", async () => {
    const user = userEvent.setup();
    const { dialog, onPick } = open();
    const reassign = within(dialog).getByRole("button", { name: "Reassign" });
    expect(within(dialog).getByRole("radio", { name: /^Claude Code/ })).toBeChecked();
    expect(reassign).toBeDisabled();
    await user.click(within(dialog).getByRole("radio", { name: /^Codex/ }));
    expect(reassign).toBeEnabled();
    await user.click(reassign);
    expect(onPick).toHaveBeenCalledTimes(1);
    expect(onPick).toHaveBeenCalledWith("codex");
  });

  it("cannot pick a reviewer-only engine, by pointer or by keyboard (frame acp-status-crew-writer-picker)", async () => {
    const user = userEvent.setup();
    const { dialog, onPick } = open();
    await user.click(within(dialog).getByText("Kiro"));
    expect(within(dialog).getByRole("radio", { name: /^Claude Code/ })).toBeChecked();
    expect(within(dialog).getByRole("button", { name: "Reassign" })).toBeDisabled();
    await user.keyboard("{Enter}");
    expect(onPick).not.toHaveBeenCalled();
  });

  it("filters the rows by the search, and says so when none match (frame acp-status-crew-writer-picker)", async () => {
    const user = userEvent.setup();
    const { dialog } = open();
    await user.type(within(dialog).getByRole("searchbox", { name: "Search engines" }), "ki");
    expect(within(dialog).getAllByRole("radio").map((radio) => (radio as HTMLInputElement).value)).toEqual(["kimi", "kiro"]);
    await user.clear(within(dialog).getByRole("searchbox"));
    await user.type(within(dialog).getByRole("searchbox"), "zzz");
    expect(within(dialog).queryAllByRole("radio")).toHaveLength(0);
    expect(within(dialog).getByText("No engine matches.")).toBeVisible();
  });

  it("takes Enter from the search to reassign once another engine is chosen, and Escape or Cancel close it (frame acp-status-crew-writer-picker)", async () => {
    const user = userEvent.setup();
    const { dialog, onPick, onClose } = open();
    await user.click(within(dialog).getByRole("radio", { name: /^Kimi Code/ }));
    await user.click(within(dialog).getByRole("searchbox"));
    await user.keyboard("{Enter}");
    expect(onPick).toHaveBeenCalledTimes(1);
    expect(onPick).toHaveBeenCalledWith("kimi");
    fireEvent(dialog, new Event("cancel", { cancelable: true }));
    expect(onClose).toHaveBeenCalledTimes(1);
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(onClose).toHaveBeenCalledTimes(2);
  });

  it("puts focus in the search first, and keeps long names and reasons whole, which the narrow window wraps (frame acp-status-crew-writer-picker-narrow)", () => {
    const long = "Orbyn cannot ask before it acts, so this engine may only review work and never write files in a worktree";
    useWorkspace.setState({
      engines: { data: [row("claude", "Claude Code"), row("x", "An engine with a very long display name", { crew_role: "reviewer_only", crew_role_reason: long })], error: null, loading: false },
    });
    const { dialog } = open({ engines: ["claude", "x"] });
    expect(within(dialog).getByRole("searchbox")).toHaveFocus();
    expect(within(dialog).getByText(`Reviewer only. ${long}.`)).toBeVisible();
    expect(within(dialog).getByText("An engine with a very long display name")).toBeVisible();
  });
});
