import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import type { ScopedPreferencesResult } from "../../../generated/ScopedPreferencesResult";
import { installMockFetch } from "../../../test-support";
import { SettingsScopeProvider } from "../rows/SettingsScopeContext";
import { preferenceWrites } from "../rows/preferenceWrites.test-support";
import { TextGenerators, UtilityModelRow } from "./TextGenerators";

const KEY = "text_generation_models";
/** The checkout the project-scoped tests read and write: the mock service's first project. */
const PROJECT = "p-app";
const PROJECT_GROUP = `mock:${PROJECT}`;
const PROJECT_HASH = `#/settings/threads?project=${PROJECT_GROUP}&checkout=${PROJECT}`;

let mock: MockApi;
const rowOf = (title: string) =>
  screen.getByText(title, { selector: ".setting-line-title" }).closest(".setting-line") as HTMLElement;
const openOverrides = async (user = userEvent.setup()) => {
  const toggle = await screen.findByRole("button", { name: "Per-provider overrides" });
  if (toggle.getAttribute("aria-expanded") !== "true") await user.click(toggle);
  return toggle;
};
const findRowTitle = async (title: string, user = userEvent.setup()) => {
  await openOverrides(user);
  return screen.findByText(title, { selector: ".setting-line-title" });
};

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

beforeEach(() => {
  mock = installMockFetch();
  window.location.hash = "";
});

afterEach(() => vi.useRealTimers());

describe("Settings › Threads › Text generators", () => {
  it("draws one row per engine inside Per-provider overrides with the frame's strings and what Automatic resolves to", async () => {
    const user = userEvent.setup();
    mock.handle("PUT", "/api/preferences", { values: { text_generation_model: "haiku-5-5", disabled_engines: ["kimi"] } });
    render(<TextGenerators />);
    expect(await screen.findByRole("heading", { name: "Text generators" })).toBeVisible();
    expect(screen.getByText("Generates thread titles and commit/PR text. Automatic uses each engine’s small model.")).toBeVisible();
    const toggle = await screen.findByRole("button", { name: "Per-provider overrides" });
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    await user.click(toggle);

    const claudeRow = rowOf("Claude Code");
    expect(within(claudeRow).getByText("Haiku 5.5 · from Title model")).toBeVisible();
    expect(within(claudeRow).getByRole("button", { name: "Automatic" })).toBeVisible();

    const codexRow = rowOf("Codex");
    expect(within(codexRow).getByText("GPT-5.2 mini · the engine’s small model")).toBeVisible();
    expect(within(codexRow).getByRole("button", { name: "Automatic" })).toBeVisible();

    const cursorRow = rowOf("Cursor");
    expect(within(cursorRow).getByText("No small model listed · the thread’s own model writes")).toBeVisible();
    expect(within(cursorRow).getByRole("button", { name: "Automatic" })).toBeVisible();
    expect(screen.queryByLabelText("Set for this project")).not.toBeInTheDocument();
  });

  it("shows a saved choice as Your choice, ticks it, tags Default and Added in settings, and leaves Automatic selectable", async () => {
    const user = userEvent.setup();
    store({ codex: "gpt-5.2-codex" });
    render(<TextGenerators />);
    await findRowTitle("Codex");
    const codexRow = rowOf("Codex");
    expect(within(codexRow).getByText("Your choice")).toBeVisible();
    await user.click(within(codexRow).getByRole("button", { name: "GPT-5.2 Codex" }));

    const automatic = screen.getByRole("menuitem", { name: "Automatic" });
    expect(automatic).toBeEnabled();
    expect(automatic).not.toHaveAttribute("title");
    expect(screen.getByRole("menuitem", { name: "GPT-5.2 Codex" })).toHaveAttribute("aria-current", "true");
    expect(screen.getByRole("menuitem", { name: "GPT-5.2 Codex Max" })).toHaveTextContent("Default");
    expect(screen.getByRole("menuitem", { name: "team-tuned-mini" })).toHaveTextContent("Added in settings");
  });

  it("sends the full stored map when choosing a model, keeping engines the list leaves out", async () => {
    const user = userEvent.setup();
    store({ claude: "haiku-5-5", ghost: "ghost-model" });
    render(<TextGenerators />);
    await findRowTitle("Codex");
    const codexRow = rowOf("Codex");
    await user.click(within(codexRow).getByRole("button", { name: "Automatic" }));
    await user.click(screen.getByRole("menuitem", { name: "GPT-5.2 Codex" }));

    await waitFor(() => expect(preferenceWrites()).toHaveLength(1));
    const [write] = preferenceWrites();
    expect(write?.scope).toEqual({});
    expect(Object.keys(write?.if_match ?? {})).toEqual([KEY]);
    expect(write?.edits).toEqual({ [KEY]: { op: "set", value: { claude: "haiku-5-5", ghost: "ghost-model", codex: "gpt-5.2-codex" } } });
    expect(stored()).toEqual({ claude: "haiku-5-5", ghost: "ghost-model", codex: "gpt-5.2-codex" });
    expect(within(codexRow).getByText("Your choice")).toBeVisible();
  });

  it("returns one engine to Automatic with one write that removes only its entry", async () => {
    const user = userEvent.setup();
    store({ codex: "gpt-5.2-codex", claude: "haiku-5-5", ghost: "ghost-model" });
    render(<TextGenerators />);
    await findRowTitle("Codex");
    const codexRow = rowOf("Codex");
    await user.click(within(codexRow).getByRole("button", { name: "GPT-5.2 Codex" }));
    await user.click(screen.getByRole("menuitem", { name: "Automatic" }));

    await waitFor(() => expect(preferenceWrites()).toHaveLength(1));
    expect(preferenceWrites()[0]?.edits).toEqual({ [KEY]: { op: "set", value: { claude: "haiku-5-5", ghost: "ghost-model" } } });
    expect(stored()).toEqual({ claude: "haiku-5-5", ghost: "ghost-model" });
  });

  it("does nothing when Automatic is picked while nothing is chosen", async () => {
    const user = userEvent.setup();
    render(<TextGenerators />);
    await findRowTitle("Codex");
    await user.click(within(rowOf("Codex")).getByRole("button", { name: "Automatic" }));
    await user.click(screen.getByRole("menuitem", { name: "Automatic" }));

    expect(vi.mocked(fetch).mock.calls.filter(([, init]) => (init?.method ?? "GET") !== "GET")).toEqual([]);
    expect(stored()).toEqual({});
  });

  it("shows the service's refusal under that row, keeps its saved choice, and reloads the list", async () => {
    const user = userEvent.setup();
    store({ codex: "gpt-5.2-codex" });
    render(<TextGenerators />);
    await findRowTitle("Codex");
    const codexRow = rowOf("Codex");
    await user.click(within(codexRow).getByRole("button", { name: "GPT-5.2 Codex" }));
    mock.fail("/api/settings/preferences", 1, 400, "invalid_input", "Codex does not list gpt-5.2-codex-max as a model.", "PUT");
    await user.click(screen.getByRole("menuitem", { name: "GPT-5.2 Codex Max" }));

    expect(await within(codexRow).findByRole("alert")).toHaveTextContent("Codex does not list gpt-5.2-codex-max as a model.");
    expect(within(codexRow).getByRole("button", { name: "GPT-5.2 Codex" })).toBeVisible();
    expect(within(codexRow).queryByRole("button", { name: "GPT-5.2 Codex Max" })).toBeNull();
    await waitFor(() => expect(listReads()).toBe(2));
    expect(stored()).toEqual({ codex: "gpt-5.2-codex" });
  });

  it("waits 400 ms before drawing skeleton rows", async () => {
    vi.useFakeTimers();
    // The network never answers.
    vi.mocked(fetch).mockImplementation(() => new Promise(() => undefined));
    render(<TextGenerators />);
    expect(screen.getByRole("heading", { name: "Text generators" })).toBeVisible();
    expect(document.querySelectorAll(".skeleton")).toHaveLength(0);
    act(() => vi.advanceTimersByTime(399));
    expect(document.querySelectorAll(".skeleton")).toHaveLength(0);
    act(() => vi.advanceTimersByTime(1));
    expect(document.querySelectorAll(".skeleton")).toHaveLength(3);
  });

  it("draws the page's error state with the frame title and retries", async () => {
    const user = userEvent.setup();
    // The service cannot be reached for the first read.
    vi.mocked(fetch).mockRejectedValueOnce(new TypeError("Failed to fetch"));
    render(<TextGenerators />);
    expect(await screen.findByText("Couldn’t load text generators")).toBeVisible();
    expect(screen.getByText("Check that the Orbyn service is running.")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await findRowTitle("Claude Code")).toBeVisible();
  });

  it("draws the empty line and opens Providers", async () => {
    const user = userEvent.setup();
    mock.handle("PUT", "/api/preferences", { values: { disabled_engines: ["claude", "codex", "opencode", "cursor"] } });
    window.location.hash = "#/settings/threads";
    render(<TextGenerators />);
    expect(await screen.findByText("No engine is on for this project")).toBeVisible();
    expect(screen.getByText("Titles and commit text need one. Turn an engine on in Providers.")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Open Providers" }));
    expect(window.location.hash).toBe("#/settings/providers");
  });

  it("turns the control off for an engine that listed no models", async () => {
    render(<TextGenerators />);
    await findRowTitle("OpenCode");
    const row = rowOf("OpenCode");
    expect(within(row).getByText("The engine returned no model list · the thread’s own model writes")).toBeVisible();
    expect(within(row).getByRole("button", { name: "No models listed" })).toBeDisabled();
  });

  it("reads and writes the project's own map when the settings scope is a checkout", async () => {
    const user = userEvent.setup();
    // The project's effective map is deliberately different from its own map, which is the override.
    store({ claude: "haiku-5-5", ghost: "global-ghost" });
    store({ codex: "gpt-5.2-codex-max", ghost: "own-ghost" }, PROJECT);
    window.location.hash = PROJECT_HASH;
    render(<SettingsScopeProvider section="threads"><TextGenerators /></SettingsScopeProvider>);

    await findRowTitle("Codex");
    const codexRow = rowOf("Codex");
    expect(within(codexRow).getByText("Your choice")).toBeVisible();
    expect(within(codexRow).getByLabelText("Set for this project")).toBeVisible();
    expect(wireCalls("GET", `/api/text-generators?project=${PROJECT}`)).toHaveLength(1);
    await user.click(within(codexRow).getByRole("button", { name: "GPT-5.2 Codex Max" }));
    await user.click(screen.getByRole("menuitem", { name: "GPT-5.2 Codex" }));
    await waitFor(() => expect(preferenceWrites()).toHaveLength(1));
    const [write] = preferenceWrites();
    expect(write?.scope).toEqual({ selection: { kind: "checkout", group_key: PROJECT_GROUP, project_id: PROJECT } });
    expect(write?.edits).toEqual({ [KEY]: { op: "set", value: { codex: "gpt-5.2-codex", ghost: "own-ghost" } } });
    expect(stored(PROJECT)).toEqual({ codex: "gpt-5.2-codex", ghost: "own-ghost" });
    expect(stored()).toEqual({ claude: "haiku-5-5", ghost: "global-ghost" });
  });

  it("returns a project's own engine to Automatic without touching its other own entries", async () => {
    const user = userEvent.setup();
    store({ claude: "haiku-5-5", ghost: "global-ghost" });
    store({ codex: "gpt-5.2-codex-max", ghost: "own-ghost" }, PROJECT);
    window.location.hash = PROJECT_HASH;
    render(<SettingsScopeProvider section="threads"><TextGenerators /></SettingsScopeProvider>);

    await findRowTitle("Codex");
    const codexRow = rowOf("Codex");
    await user.click(within(codexRow).getByRole("button", { name: "GPT-5.2 Codex Max" }));
    await user.click(screen.getByRole("menuitem", { name: "Automatic" }));

    await waitFor(() => expect(preferenceWrites()).toHaveLength(1));
    expect(preferenceWrites()[0]?.scope).toEqual({ selection: { kind: "checkout", group_key: PROJECT_GROUP, project_id: PROJECT } });
    expect(preferenceWrites()[0]?.edits).toEqual({ [KEY]: { op: "set", value: { ghost: "own-ghost" } } });
    expect(stored(PROJECT)).toEqual({ ghost: "own-ghost" });
  });

  it("draws the layers icon only when the project's own map names the engine", async () => {
    store({ claude: "haiku-5-5" });
    store({ codex: "gpt-5.2-codex-max" }, PROJECT);
    window.location.hash = PROJECT_HASH;
    render(<SettingsScopeProvider section="threads"><TextGenerators /></SettingsScopeProvider>);

    await findRowTitle("Codex");
    expect(within(rowOf("Codex")).getByLabelText("Set for this project")).toBeVisible();
    expect(within(rowOf("Claude Code")).queryByLabelText("Set for this project")).toBeNull();
  });

  it("switches provider and saves a model through the unified NativeSelect picker", async () => {
    const user = userEvent.setup();
    store({ claude: "haiku-5-5" });
    render(<TextGenerators />);
    await findRowTitle("Codex");

    const providerSelect = screen.getByRole("button", { name: "Text generator provider" });
    const modelSelect = screen.getByRole("button", { name: "Text generator model" });
    expect(providerSelect).toHaveTextContent("Claude Code");
    expect(modelSelect).toHaveTextContent("Haiku 5.5");

    await user.click(providerSelect);
    await user.click(within(screen.getByRole("listbox", { name: "Text generator provider" })).getByRole("option", { name: /Codex/ }));
    expect(providerSelect).toHaveTextContent("Codex");
    expect(modelSelect).toHaveTextContent("Automatic");

    await user.click(modelSelect);
    await user.click(within(screen.getByRole("listbox", { name: "Text generator model" })).getByRole("option", { name: /GPT-5\.2 Codex$/ }));

    await waitFor(() => expect(preferenceWrites()).toHaveLength(1));
    expect(preferenceWrites()[0]?.edits).toEqual({
      [KEY]: { op: "set", value: { claude: "haiku-5-5", codex: "gpt-5.2-codex" } },
    });
    expect(stored()).toEqual({ claude: "haiku-5-5", codex: "gpt-5.2-codex" });
    await waitFor(() => expect(modelSelect).toHaveTextContent("GPT-5.2 Codex"));
    expect(within(rowOf("Codex")).getByText("Your choice")).toBeVisible();

    await user.click(modelSelect);
    await user.click(within(screen.getByRole("listbox", { name: "Text generator model" })).getByRole("option", { name: /Automatic/ }));
    await waitFor(() => expect(preferenceWrites()).toHaveLength(2));
    expect(preferenceWrites()[1]?.edits).toEqual({
      [KEY]: { op: "set", value: { claude: "haiku-5-5" } },
    });
    expect(stored()).toEqual({ claude: "haiku-5-5" });
  });

  it("shows a visible alert beneath the unified picker when a save fails while Per-provider overrides is collapsed", async () => {
    const user = userEvent.setup();
    store({ codex: "gpt-5.2-codex" });
    render(<TextGenerators />);

    const toggle = await screen.findByRole("button", { name: "Per-provider overrides" });
    expect(toggle).toHaveAttribute("aria-expanded", "false");

    const modelSelect = screen.getByRole("button", { name: "Text generator model" });
    await user.click(modelSelect);
    mock.fail("/api/settings/preferences", 1, 400, "invalid_input", "Codex does not list gpt-5.2-codex-max as a model.", "PUT");
    await user.click(within(screen.getByRole("listbox", { name: "Text generator model" })).getByRole("option", { name: /GPT-5\.2 Codex Max/ }));

    const alert = await screen.findByRole("alert");
    expect(alert).toBeVisible();
    expect(alert).toHaveTextContent("Codex does not list gpt-5.2-codex-max as a model.");
    expect(screen.getAllByRole("alert")).toHaveLength(1);

    await user.click(toggle);
    expect(screen.getAllByRole("alert")).toHaveLength(1);
    await waitFor(() => expect(listReads()).toBe(2));
    expect(stored()).toEqual({ codex: "gpt-5.2-codex" });
  });

  it("shows capability labels and disables pickers for unsupported providers while omitting them from the unified picker", async () => {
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

    render(<TextGenerators />);
    await findRowTitle("Claude Code");

    expect(within(rowOf("Claude Code")).getByText("Titles & writing")).toBeVisible();
    expect(within(rowOf("Claude Code")).getByRole("button", { name: "Automatic" })).toBeEnabled();

    expect(within(rowOf("Titles Only Agent")).getByText("Titles only")).toBeVisible();
    expect(within(rowOf("Titles Only Agent")).getByRole("button", { name: "Automatic" })).toBeEnabled();

    const fxRow = rowOf("FX");
    expect(within(fxRow).getByText("Not supported", { selector: ".textgen-capability-pill" })).toBeVisible();
    expect(within(fxRow).getByRole("button", { name: "Not supported" })).toBeDisabled();

    const kiroRow = rowOf("Kiro");
    expect(within(kiroRow).getByText("Not supported", { selector: ".textgen-capability-pill" })).toBeVisible();
    expect(within(kiroRow).getByRole("button", { name: "Not supported" })).toBeDisabled();

    await user.click(screen.getByRole("button", { name: "Text generator provider" }));
    const providerList = screen.getByRole("listbox", { name: "Text generator provider" });
    expect(within(providerList).getByRole("option", { name: /Claude Code/ })).toBeInTheDocument();
    expect(within(providerList).getByRole("option", { name: /Titles Only Agent/ })).toBeInTheDocument();
    expect(within(providerList).queryByRole("option", { name: /FX/ })).toBeNull();
    expect(within(providerList).queryByRole("option", { name: /Kiro/ })).toBeNull();
  });

  it("UtilityModelRow shows inline error with Retry on failure and clarifies project_group scope", async () => {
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
