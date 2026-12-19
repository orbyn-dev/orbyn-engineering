import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import type { EngineModels, EngineStatus } from "../../../api/types";
import { useModelStore } from "../../../product/state/modelStore";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { SettingsScopeProvider } from "../rows/SettingsScopeContext";
import { FallbackControl, FallbackModel } from "./ProjectModelDefaults";

/**
 * The fallback model control with its real collaborators: the engines the workspace store holds
 * and the model list the model store reads from the service. Only the service is faked.
 */
const claude = { id: "claude", name: "Claude Code", installed: true, capabilities: {} } as unknown as EngineStatus;
const catalog: EngineModels = {
  favorites: [],
  engine: "claude", source: "engine", checked_at: "fixture", error: null, fallback: false,
  models: [
    { id: "sonnet", label: "Sonnet 5.5", description: null, is_default: true, custom: false, options: [] },
    { id: "opus", label: "Opus 5.5", description: null, is_default: false, custom: false, options: [] },
  ],
};
let mock: MockApi;
beforeEach(async () => {
  mock = installMockFetch();
  mock.setEngines([claude]);
  // The list the service answers and the one the store already holds, which are the same.
  mock.setEngineModels("claude", catalog);
  useModelStore.setState({ byEngine: { claude: catalog }, loading: {}, errors: {} });
  await useWorkspace.getState().refreshEngines();
});

it("s-x-projects-fallback: picks a known model from the select", async () => {
  const user = userEvent.setup();
  const save = vi.fn();
  render(<FallbackControl value="" save={save} disabled={false} />);
  const picker = screen.getByRole("button", { name: "Fallback model" });
  await user.click(picker);
  expect(screen.getByRole("option", { name: "Other…" })).toBeInTheDocument();
  expect(screen.getByRole("option", { name: "Opus 5.5" })).toBeInTheDocument();
  await user.click(screen.getByRole("option", { name: "Opus 5.5" }));
  expect(save).toHaveBeenCalledWith("opus");
});

it("s-x-projects-fallback-other: reveals a model id field for Other… and saves it when you leave it", async () => {
  const save = vi.fn();
  const user = userEvent.setup();
  render(<FallbackControl value="sonnet" save={save} disabled={false} />);
  expect(screen.queryByRole("textbox", { name: "Model id" })).toBeNull();
  await user.click(screen.getByRole("button", { name: "Fallback model" }));
  await user.click(screen.getByRole("option", { name: "Other…" }));
  const field = screen.getByRole("textbox", { name: "Model id" });
  expect(save).not.toHaveBeenCalled();
  await user.type(field, "claude-fable-5-1");
  await user.tab();
  expect(save).toHaveBeenCalledWith("claude-fable-5-1");
});

it("shows a saved id the provider doesn't list under Other…", () => {
  render(<FallbackControl value="claude-fable-5-1" save={() => undefined} disabled={false} />);
  expect(screen.getByRole("button", { name: "Fallback model" })).toHaveTextContent("Other…");
  expect(screen.getByRole("textbox", { name: "Model id" })).toHaveValue("claude-fable-5-1");
});

it("clears the fallback back to none", async () => {
  const user = userEvent.setup();
  const save = vi.fn();
  render(<FallbackControl value="sonnet" save={save} disabled={false} />);
  await user.click(screen.getByRole("button", { name: "Fallback model" }));
  await user.click(screen.getByRole("option", { name: "None" }));
  expect(save).toHaveBeenCalledWith("");
});

it("loads models from the project's default engine rather than the first installed one", async () => {
  const codex = { ...claude, id: "codex", name: "Codex" } as EngineStatus;
  mock.setEngines([claude, codex]);
  mock.setEngineModels("codex", { ...catalog, engine: "codex", models: [
    { id: "gpt-6", label: "GPT 6", description: null, is_default: true, custom: false, options: [] },
  ] });
  await useWorkspace.getState().refreshEngines();
  mock.handle("PUT", "/api/preferences", { values: { default_engine: "codex" } });
  const user = userEvent.setup();
  render(<SettingsScopeProvider section="projects"><FallbackModel /></SettingsScopeProvider>);
  await user.click(await screen.findByRole("button", { name: "Fallback model" }));
  expect(await screen.findByRole("option", { name: "GPT 6" })).toBeInTheDocument();
  expect(screen.queryByRole("option", { name: "Opus 5.5" })).toBeNull();
});

it("refreshes fallback options when the preferences revision changes the default engine", async () => {
  const codex = { ...claude, id: "codex", name: "Codex" } as EngineStatus;
  mock.setEngines([claude, codex]);
  const codexCatalog: EngineModels = { ...catalog, engine: "codex", models: [
    { id: "gpt-6", label: "GPT 6", description: null, is_default: true, custom: false, options: [] },
  ] };
  mock.setEngineModels("codex", codexCatalog);
  useModelStore.setState({ byEngine: { claude: catalog, codex: codexCatalog }, loading: {}, errors: {} });
  await useWorkspace.getState().refreshEngines();
  const user = userEvent.setup();
  render(<SettingsScopeProvider section="projects"><FallbackModel /></SettingsScopeProvider>);
  await user.click(await screen.findByRole("button", { name: "Fallback model" }));
  expect(await screen.findByRole("option", { name: "Opus 5.5" })).toBeInTheDocument();
  mock.handle("PUT", "/api/preferences", { values: { default_engine: "codex" } });
  act(() => useUi.getState().bumpPreferencesRevision());
  expect(await screen.findByRole("option", { name: "GPT 6" })).toBeInTheDocument();
  expect(screen.queryByRole("option", { name: "Opus 5.5" })).toBeNull();
});
