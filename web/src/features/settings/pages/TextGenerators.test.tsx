import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import type { ScopedPreferencesResult } from "../../../generated/ScopedPreferencesResult";
import { installMockFetch } from "../../../test-support";
import { SettingsScopeProvider } from "../rows/SettingsScopeContext";
import { preferenceWrites } from "../rows/preferenceWrites.test-support";
import { UtilityModelRow } from "./TextGenerators";

const KEY = "text_generation_models";
/** The checkout the project-scoped tests read and write: the mock service's first project. */
const PROJECT = "p-app";
const PROJECT_GROUP = `mock:${PROJECT}`;
const PROJECT_HASH = `#/settings/providers?project=${PROJECT_GROUP}&checkout=${PROJECT}`;

let mock: MockApi;

/** Saves the per-engine map the service stores, at the device or for one project. */
const store = (map: Record<string, string>, project?: string) =>
  mock.handle("PUT", project ? `/api/projects/${project}/preferences` : "/api/preferences", { values: { [KEY]: map } });
/** The map the service now stores, at the device or for one project. */
const stored = (project?: string) => {
  const scope = project ? { selection: { kind: "checkout", group_key: `mock:${project}`, project_id: project } } : {};
  const read = mock.handle("POST", "/api/settings/preferences/query", { scope, keys: [KEY] }).body as ScopedPreferencesResult;
  const row = read.rows[0];
  return (project ? row?.members[0]?.view.value : row?.value) as Record<string, string>;
};
const wireCalls = (method: string, startsWith: string) =>
  vi.mocked(fetch).mock.calls.filter(([url, init]) => (init?.method ?? "GET") === method && String(url).startsWith(startsWith));
const listReads = () => wireCalls("GET", "/api/text-generators").length;

const selectProvider = async (user: ReturnType<typeof userEvent.setup>, name: RegExp) => {
  const providerSelect = await screen.findByRole("button", { name: "Utility model provider" });
  await user.click(providerSelect);
  await user.click(within(screen.getByRole("listbox", { name: "Utility model provider" })).getByRole("option", { name }));
  return providerSelect;
};

const selectModel = async (user: ReturnType<typeof userEvent.setup>, name: RegExp) => {
  const modelSelect = await screen.findByRole("button", { name: "Utility model" });
  await user.click(modelSelect);
  await user.click(within(screen.getByRole("listbox", { name: "Utility model" })).getByRole("option", { name }));
  return modelSelect;
};

beforeEach(() => {
  mock = installMockFetch();
  window.location.hash = "";
});

afterEach(() => vi.useRealTimers());

describe("Settings › Providers › UtilityModelRow", () => {
  it("resolves Automatic per provider across legacy Title model, small model, and fallback notes", async () => {
    const user = userEvent.setup();
    mock.handle("PUT", "/api/preferences", { values: { text_generation_model: "haiku-5-5", disabled_engines: ["kimi"] } });
    render(<UtilityModelRow />);

    expect(await screen.findByText(/Claude Code \(Haiku 5\.5 · from Title model\)/)).toBeVisible();
    expect(screen.getByRole("button", { name: "Utility model" })).toHaveTextContent("Automatic");

    await selectProvider(user, /Codex/);
    expect(screen.getByText(/Codex \(GPT-5\.2 mini · the engine’s small model\)/)).toBeVisible();
    expect(screen.getByRole("button", { name: "Utility model" })).toHaveTextContent("Automatic");

    await selectProvider(user, /Cursor/);
    expect(screen.getByText(/Cursor \(No small model listed · the thread’s own model writes\)/)).toBeVisible();
  });

  it("shows a saved choice as Your choice, tags Default and Added in settings, and leaves Automatic selectable", async () => {
    const user = userEvent.setup();
    store({ codex: "gpt-5.2-codex" });
    render(<UtilityModelRow />);

    expect(await screen.findByText(/Codex \(Your choice\)/)).toBeVisible();
    const modelSelect = screen.getByRole("button", { name: "Utility model" });
    expect(modelSelect).toHaveTextContent("GPT-5.2 Codex");

    await user.click(modelSelect);
    const listbox = screen.getByRole("listbox", { name: "Utility model" });
    expect(within(listbox).getByRole("option", { name: /Automatic/ })).toBeEnabled();
    expect(within(listbox).getByRole("option", { name: /GPT-5\.2 Codex$/ })).toHaveAttribute("aria-selected", "true");
    expect(within(listbox).getByRole("option", { name: /GPT-5\.2 Codex Max/ })).toHaveTextContent("Default");
    expect(within(listbox).getByRole("option", { name: /team-tuned-mini/ })).toHaveTextContent("Added in settings");
  });

  it("sends the full stored map when choosing a model, keeping engines the list leaves out, and removes only its entry on Automatic", async () => {
    const user = userEvent.setup();
    store({ claude: "haiku-5-5", ghost: "ghost-model" });
    render(<UtilityModelRow />);

    await selectProvider(user, /Codex/);
    await selectModel(user, /GPT-5\.2 Codex$/);

    await waitFor(() => expect(preferenceWrites()).toHaveLength(1));
    const [write] = preferenceWrites();
    expect(write?.scope).toEqual({});
    expect(Object.keys(write?.if_match ?? {})).toEqual([KEY]);
    expect(write?.edits).toEqual({
      [KEY]: { op: "set", value: { claude: "haiku-5-5", ghost: "ghost-model", codex: "gpt-5.2-codex" } },
    });
    expect(stored()).toEqual({ claude: "haiku-5-5", ghost: "ghost-model", codex: "gpt-5.2-codex" });
    await waitFor(() => expect(screen.getByText(/Codex \(Your choice\)/)).toBeVisible());

    await selectModel(user, /Automatic/);
    await waitFor(() => expect(preferenceWrites()).toHaveLength(2));
    expect(preferenceWrites()[1]?.edits).toEqual({
      [KEY]: { op: "set", value: { claude: "haiku-5-5", ghost: "ghost-model" } },
    });
    expect(stored()).toEqual({ claude: "haiku-5-5", ghost: "ghost-model" });
  });

  it("does nothing when Automatic is picked while nothing is chosen", async () => {
    const user = userEvent.setup();
    render(<UtilityModelRow />);
    await selectProvider(user, /Codex/);
    await selectModel(user, /Automatic/);

    expect(vi.mocked(fetch).mock.calls.filter(([, init]) => (init?.method ?? "GET") !== "GET")).toEqual([]);
    expect(stored()).toEqual({});
  });

  it("shows the service's refusal inline, keeps its saved choice, and reloads the list", async () => {
    const user = userEvent.setup();
    store({ codex: "gpt-5.2-codex" });
    render(<UtilityModelRow />);

    const modelSelect = await screen.findByRole("button", { name: "Utility model" });
    expect(modelSelect).toHaveTextContent("GPT-5.2 Codex");
    await user.click(modelSelect);
    mock.fail("/api/settings/preferences", 1, 400, "invalid_input", "Codex does not list gpt-5.2-codex-max as a model.", "PUT");
    await user.click(within(screen.getByRole("listbox", { name: "Utility model" })).getByRole("option", { name: /GPT-5\.2 Codex Max/ }));

    const alert = await screen.findByRole("alert");
    expect(alert).toBeVisible();
    expect(alert).toHaveTextContent("Codex does not list gpt-5.2-codex-max as a model.");
    expect(modelSelect).toHaveTextContent("GPT-5.2 Codex");
    await waitFor(() => expect(listReads()).toBe(2));
    expect(stored()).toEqual({ codex: "gpt-5.2-codex" });
  });

  it("renders nothing when no engine is enabled", async () => {
    mock.handle("PUT", "/api/preferences", { values: { disabled_engines: ["claude", "codex", "opencode", "cursor"] } });
    const { container } = render(<UtilityModelRow />);
    await waitFor(() => expect(listReads()).toBe(1));
    expect(container.querySelector(".setting-line")).toBeNull();
  });

  it("disables the model picker for an engine that listed no models", async () => {
    const user = userEvent.setup();
    render(<UtilityModelRow />);
    await selectProvider(user, /OpenCode/);
    expect(screen.getByText(/The engine returned no model list · the thread’s own model writes/)).toBeVisible();
    expect(screen.getByRole("button", { name: "Utility model" })).toBeDisabled();
  });

  it("reads, writes, and resets the project's own map when scoped to a checkout", async () => {
    const user = userEvent.setup();
    store({ claude: "haiku-5-5", ghost: "global-ghost" });
    store({ codex: "gpt-5.2-codex-max", ghost: "own-ghost" }, PROJECT);
    window.location.hash = PROJECT_HASH;
    render(<SettingsScopeProvider section="providers"><UtilityModelRow /></SettingsScopeProvider>);

    await selectProvider(user, /Codex/);
    expect(await screen.findByText(/Codex \(Your choice\)/)).toBeVisible();
    expect(wireCalls("GET", `/api/text-generators?project=${PROJECT}`)).toHaveLength(1);

    await selectModel(user, /GPT-5\.2 Codex$/);
    await waitFor(() => expect(preferenceWrites()).toHaveLength(1));
    expect(preferenceWrites()[0]?.scope).toEqual({ selection: { kind: "checkout", group_key: PROJECT_GROUP, project_id: PROJECT } });
    expect(preferenceWrites()[0]?.edits).toEqual({ [KEY]: { op: "set", value: { codex: "gpt-5.2-codex", ghost: "own-ghost" } } });
    expect(stored(PROJECT)).toEqual({ codex: "gpt-5.2-codex", ghost: "own-ghost" });
    expect(stored()).toEqual({ claude: "haiku-5-5", ghost: "global-ghost" });

    await selectModel(user, /Automatic/);
    await waitFor(() => expect(preferenceWrites()).toHaveLength(2));
    expect(preferenceWrites()[1]?.edits).toEqual({ [KEY]: { op: "set", value: { ghost: "own-ghost" } } });
    expect(stored(PROJECT)).toEqual({ ghost: "own-ghost" });
  });

  it("omits unsupported providers from the picker and labels capable providers", async () => {
    const user = userEvent.setup();
    const baseFetch = vi.mocked(fetch).getMockImplementation();
    vi.mocked(fetch).mockImplementation((input, init) => {
      const url = String(input);
      if ((init?.method ?? "GET") === "GET" && url.startsWith("/api/text-generators")) {
        return Promise.resolve(new Response(JSON.stringify({
          engines: [
            {
              engine: "claude",
              name: "Claude Code",
              models: [{ id: "haiku-5-5", label: "Haiku 5.5", description: null, is_default: false, custom: false, options: [] }],
              chosen: null,
              resolved: "haiku-5-5",
              reason: "small",
              supports_one_shot: true,
              supports_writing: true,
            },
            {
              engine: "titles-only-agent",
              name: "Titles Only Agent",
              models: [{ id: "mini-1", label: "Mini 1", description: null, is_default: false, custom: false, options: [] }],
              chosen: null,
              resolved: "mini-1",
              reason: "small",
              supports_one_shot: true,
              supports_writing: false,
            },
            {
              engine: "fx",
              name: "FX",
              models: [{ id: "fx-1", label: "FX 1", description: null, is_default: false, custom: false, options: [] }],
              chosen: null,
              resolved: null,
              reason: null,
              supports_one_shot: false,
              supports_writing: false,
            },
            {
              engine: "kiro",
              name: "Kiro",
              models: [],
              chosen: null,
              resolved: null,
              reason: null,
              supports_one_shot: false,
              supports_writing: false,
            },
          ],
        }), { status: 200, headers: { "content-type": "application/json" } }));
      }
      if (!baseFetch) throw new Error("Missing mock fetch");
      return baseFetch(input, init);
    });

    render(<UtilityModelRow />);
    await user.click(await screen.findByRole("button", { name: "Utility model provider" }));
    const providerList = screen.getByRole("listbox", { name: "Utility model provider" });
    expect(within(providerList).getByRole("option", { name: /Claude Code/ })).toHaveTextContent("Titles & writing");
    expect(within(providerList).getByRole("option", { name: /Titles Only Agent/ })).toHaveTextContent("Titles only");
    expect(within(providerList).queryByRole("option", { name: /FX/ })).toBeNull();
    expect(within(providerList).queryByRole("option", { name: /Kiro/ })).toBeNull();
  });

  it("shows inline error with Retry on failure and clarifies project_group scope", async () => {
    const user = userEvent.setup();
    vi.mocked(fetch).mockRejectedValueOnce(new TypeError("Failed to fetch"));
    const { unmount } = render(<UtilityModelRow />);
    expect(await screen.findByRole("alert")).toHaveTextContent("Can't reach the Orbyn service.");
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("button", { name: "Utility model" })).toBeVisible();
    unmount();

    mock.groupProjects(["p-app", "p-site"]);
    window.location.hash = "#/settings/providers?project=mock:group:p-app+p-site";
    render(<SettingsScopeProvider section="providers"><UtilityModelRow /></SettingsScopeProvider>);
    expect(await screen.findByText(/Applies globally \(choose a specific checkout to override\)\./)).toBeVisible();
    expect(screen.getByRole("button", { name: "Utility model" })).toBeDisabled();
  });
});
