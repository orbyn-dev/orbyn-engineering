import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import type { ProjectScript } from "../../../generated/ProjectScript";
import type { PreferenceEdit } from "../../../generated/PreferenceEdit";
import type { ScopedPreferenceRow } from "../../../generated/ScopedPreferenceRow";
import type { PreferenceSaveResult } from "../rows/preferenceTypes";
import { installMockFetch } from "../../../test-support";
import { wireWrites } from "../../../wire.test-support";
import { ProjectActions } from "./ProjectActions";

const script = (over: Partial<ProjectScript> = {}): ProjectScript => ({
  id: "a1", name: "Build", command: "npm run build", icon: "play",
  run_on_worktree_create: false, async: true, run_on_settle: false,
  preview_url: null, auto_open_preview: false, ...over,
});

/** The saved row the real preference control returns for the scripts array. */
const row = (scripts: ProjectScript[]): ScopedPreferenceRow => ({
  key: "default_project_scripts", value: scripts, mixed: false, default: [], project_scoped: true,
  revision: "r1",
  environment: { key: "default_project_scripts", value: scripts, default: [], source: "project", project_scoped: true },
  members: [{ project_id: "p1", name: "One", view: { key: "default_project_scripts", value: scripts, default: [], source: "project", project_scoped: true } }],
  overrides: [],
} as unknown as ScopedPreferenceRow);

/** A parent like ScopedRows: the edit goes to commit, and a saved row replaces the list. */
function Harness({ initial, commit, disabled = false, mixed = false }: {
  initial: ProjectScript[];
  commit(edit: PreferenceEdit): Promise<PreferenceSaveResult>;
  disabled?: boolean;
  mixed?: boolean;
}) {
  const [value, setValue] = useState<ProjectScript[]>(initial);
  return <ProjectActions value={value} control={{ disabled, mixed, all: false, hasOverride: false, commit: async (edit) => {
    const result = await commit(edit);
    if (result.saved) setValue((result.row?.value as ProjectScript[] | undefined) ?? value);
    return result;
  } }} />;
}

const adds = (scripts: ProjectScript[], id = "new-1") => vi.fn(async (edit: PreferenceEdit): Promise<PreferenceSaveResult> => {
  if (edit.op !== "add_project_script") throw new Error(`Unexpected ${edit.op}`);
  scripts.push({ ...edit.script, id });
  return { saved: true, row: row([...scripts]) };
});

const edits = (scripts: ProjectScript[]) => vi.fn(async (edit: PreferenceEdit): Promise<PreferenceSaveResult> => {
  if (edit.op === "update_project_script") {
    const at = scripts.findIndex((entry) => entry.name === edit.name);
    scripts[at] = { ...edit.script, id: scripts[at]?.id ?? "a1" };
  } else if (edit.op === "remove_project_script") {
    const at = scripts.findIndex((entry) => entry.name === edit.name);
    scripts.splice(at, 1);
  } else throw new Error(`Unexpected ${edit.op}`);
  return { saved: true, row: row([...scripts]) };
});

let mock: MockApi;
beforeEach(() => { vi.restoreAllMocks(); mock = installMockFetch(); });

it("lists a project's actions with their command and shortcut", async () => {
  mock.handle("POST", "/api/keybindings", { command: "script.a1.run", key: "f5", when: null, remove: false });
  render(<Harness initial={[script()]} commit={edits([script()])} />);
  const table = await screen.findByRole("table", { name: "Actions" });
  const line = within(table).getByRole("row");
  expect(within(line).getByRole("button", { name: "Edit Build" })).toBeVisible();
  expect(within(line).getByText("npm run build")).toBeVisible();
  expect(within(line).getByText("F5")).toBeVisible();
  expect(within(line).getAllByRole("cell")[0]).toBeVisible();
});

it("says when a project has no actions and shows an unbound shortcut as a dash", async () => {
  const empty = render(<Harness initial={[]} commit={edits([])} />);
  expect(await screen.findByText("No actions configured.")).toBeVisible();
  expect(screen.getByRole("button", { name: "Add action" })).toBeEnabled();
  empty.unmount();
  render(<Harness initial={[script()]} commit={edits([script()])} />);
  await screen.findByRole("table", { name: "Actions" });
  expect(screen.getByText("—")).toBeVisible();
});

it("adds an action with trimmed fields and the options the person checked", async () => {
  const scripts: ProjectScript[] = [];
  const commit = adds(scripts);
  const user = userEvent.setup();
  render(<Harness initial={[]} commit={commit} />);
  await user.click(await screen.findByRole("button", { name: "Add action" }));
  const dialog = await screen.findByRole("dialog", { name: "Add Action" });
  expect(within(dialog).getByLabelText("Name")).toHaveFocus();
  expect(within(dialog).getByRole("button", { name: "Save action" })).toBeDisabled();
  await user.type(within(dialog).getByLabelText("Name"), "  Deploy  ");
  await user.type(within(dialog).getByLabelText("Command"), "  ./deploy.sh  ");
  await user.type(within(dialog).getByLabelText("Preview URL (optional)"), "  http://localhost:5173  ");
  await user.click(within(dialog).getByRole("switch", { name: "Run automatically on worktree creation" }));
  await user.click(within(dialog).getByRole("switch", { name: "Wait for it to finish before the agent starts" }));
  await user.click(within(dialog).getByRole("switch", { name: "Open preview automatically when this action runs" }));
  await user.click(within(dialog).getByRole("switch", { name: "Run in the thread's worktree when the thread settles" }));
  await waitFor(() => expect(within(dialog).getByRole("button", { name: "Save action" })).toBeEnabled());
  await user.click(within(dialog).getByRole("button", { name: "Save action" }));
  expect(commit).toHaveBeenCalledWith({ op: "add_project_script", script: {
    id: null, name: "Deploy", command: "./deploy.sh", icon: "play",
    run_on_worktree_create: true, async: false, run_on_settle: true,
    preview_url: "http://localhost:5173", auto_open_preview: true,
  } });
  expect(await screen.findByRole("button", { name: "Edit Deploy" })).toBeVisible();
  expect(screen.queryByRole("dialog", { name: "Add Action" })).toBeNull();
});

it("edits the original action and chooses its icon and preview behavior", async () => {
  const scripts = [script()];
  const commit = edits(scripts);
  const user = userEvent.setup();
  render(<Harness initial={scripts} commit={commit} />);
  await user.click(await screen.findByRole("button", { name: "Edit Build" }));
  const dialog = await screen.findByRole("dialog", { name: "Edit Action" });
  const name = within(dialog).getByLabelText("Name");
  expect(name).toHaveValue("Build");
  expect(within(dialog).getByLabelText("Command")).toHaveValue("npm run build");
  const chooseIcon = within(dialog).getByLabelText("Choose icon");
  await user.click(chooseIcon);
  const icons = within(dialog).getByRole("group", { name: "Action icons" });
  await user.click(within(icons).getByRole("button", { name: "Build" }));
  await user.click(chooseIcon);
  expect(within(dialog).getByRole("button", { name: "Build" })).toHaveAttribute("aria-pressed", "true");
  await user.click(chooseIcon);
  await user.clear(name);
  await user.type(name, "Bundle");
  const command = within(dialog).getByLabelText("Command");
  await user.clear(command);
  await user.type(command, "npm run bundle");
  await user.type(within(dialog).getByLabelText("Preview URL (optional)"), "http://localhost:3000");
  await user.click(within(dialog).getByRole("switch", { name: "Open preview automatically when this action runs" }));
  await waitFor(() => expect(within(dialog).getByRole("button", { name: "Save changes" })).toBeEnabled());
  await user.click(within(dialog).getByRole("button", { name: "Save changes" }));
  expect(commit).toHaveBeenCalledWith({ op: "update_project_script", name: "Build", script: expect.objectContaining({
    name: "Bundle", command: "npm run bundle", icon: "build",
    preview_url: "http://localhost:3000", auto_open_preview: true,
  }) });
  expect(await screen.findByRole("button", { name: "Edit Bundle" })).toBeVisible();
});

it("captures a shortcut and writes it with the saved action", async () => {
  const scripts = [script()];
  const commit = edits(scripts);
  const user = userEvent.setup();
  render(<Harness initial={scripts} commit={commit} />);
  await user.click(await screen.findByRole("button", { name: "Edit Build" }));
  const dialog = await screen.findByRole("dialog", { name: "Edit Action" });
  const binding = within(dialog).getByPlaceholderText("Press shortcut");
  await waitFor(() => expect(binding).toBeEnabled());
  await user.click(binding);
  await user.keyboard("{Shift>}K{/Shift}");
  expect(binding).toHaveValue("shift+k");
  await waitFor(() => expect(within(dialog).getByRole("button", { name: "Save changes" })).toBeEnabled());
  await user.click(within(dialog).getByRole("button", { name: "Save changes" }));
  await waitFor(() => expect(wireWrites().filter((call) => call.path === "/api/keybindings")).toEqual([
    { method: "POST", path: "/api/keybindings", body: { command: "script.a1.run", key: "shift+k", when: null, remove: false } },
  ]));
});

it("keeps the dialog open with a save error from the service", async () => {
  const failure = vi.fn(async (): Promise<PreferenceSaveResult> => ({ saved: false, error: "Settings changed. Reload before saving." }));
  const user = userEvent.setup();
  render(<Harness initial={[]} commit={failure} />);
  await user.click(await screen.findByRole("button", { name: "Add action" }));
  const dialog = await screen.findByRole("dialog", { name: "Add Action" });
  await user.type(within(dialog).getByLabelText("Name"), "Deploy");
  await user.type(within(dialog).getByLabelText("Command"), "./deploy.sh");
  await waitFor(() => expect(within(dialog).getByRole("button", { name: "Save action" })).toBeEnabled());
  await user.click(within(dialog).getByRole("button", { name: "Save action" }));
  expect(await within(dialog).findByRole("alert")).toHaveTextContent("Settings changed. Reload before saving.");
  expect(within(dialog).getByRole("button", { name: "Save action" })).toBeEnabled();
});

it("explains a saved action whose identity the service did not return", async () => {
  const commit = vi.fn(async (): Promise<PreferenceSaveResult> => ({ saved: true, row: row([]) }));
  const user = userEvent.setup();
  render(<Harness initial={[]} commit={commit} />);
  await user.click(await screen.findByRole("button", { name: "Add action" }));
  const dialog = await screen.findByRole("dialog", { name: "Add Action" });
  await user.type(within(dialog).getByLabelText("Name"), "Deploy");
  await user.type(within(dialog).getByLabelText("Command"), "./deploy.sh");
  await waitFor(() => expect(within(dialog).getByRole("button", { name: "Save action" })).toBeEnabled());
  await user.click(within(dialog).getByRole("button", { name: "Save action" }));
  expect(await within(dialog).findByRole("alert")).toHaveTextContent("Action saved. Something went wrong.");
});

it("confirms before deleting an action and removes it from the list", async () => {
  const scripts = [script()];
  const commit = edits(scripts);
  const user = userEvent.setup();
  render(<Harness initial={scripts} commit={commit} />);
  await user.click(await screen.findByRole("button", { name: "Edit Build" }));
  const dialog = await screen.findByRole("dialog", { name: "Edit Action" });
  await user.click(within(dialog).getByRole("button", { name: "Delete" }));
  const confirm = await screen.findByRole("dialog", { name: 'Delete action "Build"?' });
  expect(within(confirm).getByText("This action cannot be undone.")).toBeVisible();
  await user.click(within(confirm).getByRole("button", { name: "Delete action" }));
  expect(commit).toHaveBeenCalledWith({ op: "remove_project_script", name: "Build" });
  expect(await screen.findByText("No actions configured.")).toBeVisible();
});

it("hides a mixed list and disables every edit when the control is disabled", async () => {
  const mixed = render(<Harness initial={[script()]} commit={edits([script()])} mixed />);
  expect(await screen.findByRole("button", { name: "Add action" })).toBeVisible();
  expect(screen.queryByRole("table", { name: "Actions" })).toBeNull();
  expect(screen.queryByText("No actions configured.")).toBeNull();
  mixed.unmount();
  render(<Harness initial={[script()]} commit={edits([script()])} disabled />);
  expect(await screen.findByRole("button", { name: "Add action" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "Edit Build" })).toBeDisabled();
});

it("surfaces a keybindings read failure and keeps the action saveable without a shortcut", async () => {
  mock.fail("/api/keybindings", 2, 500, "keybindings_unreadable", "The keybindings file could not be read.", "GET");
  const user = userEvent.setup();
  render(<Harness initial={[script()]} commit={edits([script()])} />);
  await user.click(await screen.findByRole("button", { name: "Edit Build" }));
  const dialog = await screen.findByRole("dialog", { name: "Edit Action" });
  expect(await within(dialog).findByRole("alert")).toHaveTextContent("The keybindings file could not be read.");
  expect(within(dialog).getByPlaceholderText("Press shortcut")).toBeDisabled();
  expect(within(dialog).getByRole("button", { name: "Save changes" })).toBeEnabled();
});

it("ignores malformed stored actions and normalizes the rest", async () => {
  render(<Harness initial={[
    { name: "Missing command" }, null, "not an object",
    { name: "Good", command: "echo hi", async: false, run_on_worktree_create: true, preview_url: "http://localhost:5173", auto_open_preview: true },
  ] as unknown as ProjectScript[]} commit={edits([])} />);
  const table = await screen.findByRole("table", { name: "Actions" });
  const rows = within(table).getAllByRole("row");
  expect(rows).toHaveLength(1);
  expect(within(rows[0]!).getByRole("button", { name: "Edit Good" })).toBeVisible();
  expect(within(rows[0]!).getByText("echo hi")).toBeVisible();
  expect(screen.queryByRole("button", { name: "Edit Missing command" })).toBeNull();
});

it("leaves the dialog open when the service declines without a message", async () => {
  const decline = vi.fn(async (): Promise<PreferenceSaveResult> => ({ saved: false, error: null }));
  const user = userEvent.setup();
  render(<Harness initial={[]} commit={decline} />);
  await user.click(await screen.findByRole("button", { name: "Add action" }));
  const dialog = await screen.findByRole("dialog", { name: "Add Action" });
  await user.type(within(dialog).getByLabelText("Name"), "Deploy");
  await user.type(within(dialog).getByLabelText("Command"), "./deploy.sh");
  await waitFor(() => expect(within(dialog).getByRole("button", { name: "Save action" })).toBeEnabled());
  await user.click(within(dialog).getByRole("button", { name: "Save action" }));
  await waitFor(() => expect(decline).toHaveBeenCalled());
  expect(within(dialog).queryByRole("alert")).toBeNull();
  expect(within(dialog).getByRole("button", { name: "Save action" })).toBeEnabled();
});

it("returns focus to the icon picker summary when Escape closes the open icon menu", async () => {
  const user = userEvent.setup();
  render(<Harness initial={[script()]} commit={edits([script()])} />);
  await user.click(await screen.findByRole("button", { name: "Edit Build" }));
  const dialog = await screen.findByRole("dialog", { name: "Edit Action" });
  const summary = within(dialog).getByLabelText("Choose icon");
  await user.click(summary);
  const details = summary.closest("details");
  expect(details?.open).toBe(true);
  const iconChoice = within(dialog).getByRole("button", { name: "Test" });
  iconChoice.focus();
  expect(iconChoice).toHaveFocus();

  await user.keyboard("{Escape}");
  expect(details?.open).toBe(false);
  expect(summary).toHaveFocus();
  expect(screen.getByRole("dialog", { name: "Edit Action" })).toBeVisible();
});
