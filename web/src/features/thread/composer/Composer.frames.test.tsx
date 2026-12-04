import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import type { EngineModels, EngineStatus, PermissionMode, SlashCommand, Thread } from "../../../api/types";
import { useModelStore } from "../../../product/state/modelStore";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Composer } from "./Composer";

const engineOf = (modes: PermissionMode[]) =>
  ({ id: "codex", name: "Codex", installed: true, capabilities: { managed: true, permission_modes: modes, approvals: true, skill_delivery: [] } }) as unknown as EngineStatus;
const threadOf = (id: string): Thread => ({ id, project_id: `${id}-project`, title: "Fix login redirect", engine: "codex", model: "gpt-5.2-codex", cwd: "/r",
  worktree: null, skill_profile: null, scratch: false, active_run: null, last_run_state: null, created_at: "", updated_at: "",
  lifecycle: { permission_mode: "supervised" } }) as unknown as Thread;
const catalog: EngineModels = { engine: "codex", source: "engine", checked_at: "fixture", error: null, fallback: false,
  models: [{ id: "gpt-5.2-codex", label: "GPT-5.2 Codex", description: null, is_default: true, custom: false, options: [] }],
  options: [], agents: [], output_styles: [] };

beforeEach(() => {
  useUi.setState({ drafts: {} });
  useWorkspace.setState({ approvals: { data: [], error: null, loading: false } });
  useModelStore.setState({ byEngine: { codex: catalog }, loading: {}, errors: {} });
  vi.spyOn(api, "queue").mockResolvedValue([]);
  vi.spyOn(api, "models").mockResolvedValue(catalog);
});
afterEach(() => vi.restoreAllMocks());

function setup(id: string, modes: PermissionMode[]) {
  const engine = engineOf(modes);
  useWorkspace.setState({ engines: { data: [engine], error: null, loading: false } });
  vi.spyOn(api, "thread").mockResolvedValue(threadOf(id));
  return render(<Composer thread={threadOf(id)} engine={engine} showContext />);
}

it("composer-no-effort: an engine with no effort setting hides the effort pill and keeps the model pill and the access mode", async () => {
  setup("frame-no-effort", ["supervised", "auto_edits", "auto", "full_access"]);
  expect(await screen.findByRole("button", { name: "GPT-5.2 Codex" })).toBeVisible();
  expect(screen.queryByRole("button", { name: /^Effort/ })).toBeNull();
  expect(screen.getByRole("button", { name: "Permissions: Supervised" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Send" })).toBeInTheDocument();
});

it("composer-menus: the access menu lists the offered modes with a note for the chosen one, and a typed / lists the commands that match", async () => {
  const user = userEvent.setup();
  setup("frame-menus", ["supervised", "auto_edits", "auto", "full_access"]);
  await user.click(await screen.findByRole("button", { name: "Permissions: Supervised" }));
  const group = await screen.findByRole("group", { name: "Permissions" });
  const modes = [...group.querySelectorAll("button")];
  expect(modes.map((mode) => mode.getAttribute("aria-label"))).toEqual(["Supervised", "Auto-accept edits", "Auto", "Full access"]);
  // The app draws one line, for the chosen mode, under the buttons; the frame lists a line under every mode.
  expect(screen.getByText("Ask before commands and file changes.")).toHaveClass("access-note");
  await user.keyboard("{Escape}");
  vi.spyOn(api, "mentions").mockResolvedValue({ skills: [], files: [], threads: [] });
  vi.spyOn(api, "commands").mockResolvedValue([
    { name: "compact", description: "Summarise to free context", source: "engine" },
    { name: "review", description: "Review the changes", source: "engine" },
    { name: "init", description: "Write AGENTS.md", source: "engine" },
    { name: "cost", description: "This thread’s usage", source: "engine" },
  ] as SlashCommand[]);
  await user.type(screen.getByRole("textbox"), "/co");
  const list = await screen.findByRole("listbox", { name: "Suggestions" });
  await waitFor(() => expect(within(list).getAllByRole("option")).toHaveLength(2));
  expect(within(list).getAllByRole("option").map((row) => row.querySelector(".mention-name")?.textContent)).toEqual(["/compact", "/cost"]);
});

it("composer-menus-engine: an engine with fewer modes offers only the modes it supports", async () => {
  const user = userEvent.setup();
  setup("frame-menus-engine", ["supervised", "full_access"]);
  await user.click(await screen.findByRole("button", { name: "Permissions: Supervised" }));
  const group = await screen.findByRole("group", { name: "Permissions" });
  expect([...group.querySelectorAll("button")].map((mode) => mode.getAttribute("aria-label"))).toEqual(["Supervised", "Full access"]);
  expect(screen.getByText("Ask before commands and file changes.")).toHaveClass("access-note");
});

it("plan: plan mode is removed, so the composer draws no Plan button or Plan mode switch beside the access mode", async () => {
  setup("frame-plan", ["supervised", "auto_edits", "auto", "full_access"]);
  await screen.findByRole("button", { name: "Permissions: Supervised" });
  expect(screen.queryByRole("button", { name: "Plan" })).toBeNull();
  expect(screen.queryByRole("switch", { name: /plan/i })).toBeNull();
  expect(screen.queryByText("Plan ready")).toBeNull();
  expect(screen.queryByRole("button", { name: "Approve and start" })).toBeNull();
});
