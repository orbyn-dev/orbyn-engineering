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
const threadOf = (id: string, over: Partial<Thread> = {}): Thread => ({ id, project_id: `${id}-project`, title: "Fix login redirect", engine: "codex", model: "gpt-5.2-codex", cwd: "/r",
  worktree: null, skill_profile: null, scratch: false, active_run: null, last_run_state: null, created_at: "", updated_at: "",
  lifecycle: { permission_mode: "supervised" }, ...over }) as unknown as Thread;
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

function setup(id: string, modes: PermissionMode[], over: Partial<Thread> = {}) {
  const engine = engineOf(modes);
  useWorkspace.setState({ engines: { data: [engine], error: null, loading: false } });
  const thread = threadOf(id, over);
  vi.spyOn(api, "thread").mockResolvedValue(thread);
  return render(<Composer thread={thread} engine={engine} showContext />);
}

it("composer: shows model and effort values as pills, attaches files as chips, offers @ mentions, and keeps Effort/Fast out of the model picker", async () => {
  const user = userEvent.setup();
  const richCatalog: EngineModels = {
    engine: "codex",
    source: "engine",
    checked_at: "fixture",
    error: null,
    fallback: false,
    models: [{
      id: "gpt-5.2-codex",
      label: "GPT-5.2 Codex",
      description: "Strong at long edits across many files.",
      is_default: true,
      custom: false,
      options: [
        { id: "effort", label: "Effort", values: [{ id: "medium", label: "Medium", default: true }, { id: "high", label: "High", default: false }] },
        { id: "service_tier", label: "Speed", values: [{ id: "default", label: "Default", default: true }, { id: "priority", label: "Fast", default: false }] },
      ],
    }],
    options: [],
    agents: [],
    output_styles: [],
  };
  useModelStore.setState({ byEngine: { codex: richCatalog }, loading: {}, errors: {} });
  vi.spyOn(api, "models").mockResolvedValue(richCatalog);
  vi.spyOn(api, "uploadAttachment").mockResolvedValue({ id: "att-1", name: "screenshot.png" } as never);
  vi.spyOn(api, "mentions").mockResolvedValue({ skills: [], files: ["auth/redirect.ts"], threads: [] });

  setup("frame-composer", ["supervised", "auto_edits", "auto", "full_access"], { effort: "high" });
  expect(await screen.findByRole("button", { name: "GPT-5.2 Codex" })).toBeVisible();
  const effort = screen.getByRole("button", { name: "Effort: High · Permissions: Supervised" });
  expect(effort).toHaveTextContent("High");
  expect(effort).not.toHaveTextContent(/^Effort$/);
  expect(screen.getByRole("button", { name: "Permissions: Supervised" })).toBeVisible();

  await user.click(effort);
  const optionsMenu = await screen.findByRole("menu", { name: "Composer options" });
  expect(within(optionsMenu).getByRole("group", { name: "Effort" })).toBeVisible();
  expect(within(optionsMenu).getByRole("menuitemradio", { name: "Fast" })).toBeVisible();
  await user.keyboard("{Escape}");

  await user.click(screen.getByRole("button", { name: "GPT-5.2 Codex" }));
  const picker = await screen.findByRole("dialog", { name: "Choose a model" });
  expect(within(picker).getByRole("combobox", { name: "Search models" })).toBeVisible();
  expect(within(picker).queryByRole("group", { name: "Effort" })).toBeNull();
  expect(within(picker).queryByText("Fast")).toBeNull();
  await user.keyboard("{Escape}");

  await user.upload(screen.getByLabelText("Attach files", { selector: "input" }), new File(["x"], "screenshot.png"));
  expect(await screen.findByText("screenshot.png")).toBeVisible();
  await user.type(screen.getByRole("textbox"), "@redir");
  const suggestions = await screen.findByRole("listbox", { name: "Suggestions" });
  expect(within(suggestions).getByRole("option", { name: "@auth/redirect.ts" })).toBeVisible();
  // Note: when the composer bar is narrow (< NARROW_BAR), the app folds controls into a "Composer controls"
  // overflow menu rather than combining model and effort into a single "Sonnet 5.5 · Medium" pill.
});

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
