import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../../mock/api";
import { engines as mockEngines } from "../../../../../../mock/fixtures";
import type { EngineModels } from "../../../../../generated/EngineModels";
import { api, ApiFailure } from "../../../../../api/client";
import * as settingsApi from "../../../api";
import { useConnection } from "../../../../../product/state/connection";
import { favouritesLimitError, favouritesOf, nextModelFavourites, readFavouritesReadback, staleFavourites, useModelStore } from "../../../../../product/state/modelStore";
import { useWorkspace } from "../../../../../product/state/workspace";
import { installMockFetch } from "../../../../../test-support";
import { wireWrites } from "../../../../../wire.test-support";
import { ProvidersSection } from "../../Providers";
import { ModelsArea } from "./providerModelsArea";

/** Round-23 model favourites: Settings → Providers → Models only; per-account readback/write, stale kept, honest errors. */
let mock: MockApi;
beforeEach(async () => {
  mock = installMockFetch();
  useConnection.setState({ offline: false });
  useModelStore.setState({ byEngine: {}, labels: {}, loading: {}, errors: {} });
});
afterEach(() => {
  vi.restoreAllMocks();
  useConnection.setState({ offline: false });
});

const openProvider = async (user: ReturnType<typeof userEvent.setup>, name: string) => {
  const table = await screen.findByRole("table", { name: "Providers" });
  await user.click(within(table).getByRole("button", { name: `Open ${name}` }));
  return screen.findByRole("heading", { level: 2, name });
};

async function show(scenario: string, provider: string, ids: string[]) {
  mock.reset(scenario as never);
  await useWorkspace.getState().refreshEngines();
  // The model store is module-shared across tests; force a fresh read for this scenario's accounts.
  for (const id of ids) await useModelStore.getState().reload(id);
  const user = userEvent.setup();
  render(<ProvidersSection />);
  await openProvider(user, provider);
  await user.click(await screen.findByRole("tab", { name: "Models" }));
  return user;
}

const favouritesPuts = () => wireWrites().filter((call) => call.method === "PUT" && call.path.endsWith("/models/favorites"));
const preferencePuts = () => wireWrites().filter((call) => call.method === "PUT" && call.path === "/api/settings/preferences")
  .map((call) => call.body as { edits: Record<string, { op?: string; value?: unknown }> });
const rowOf = (table: HTMLElement, id: string) => table.querySelector(`tr[data-model-id="${id}"]`) as HTMLElement;

describe("model favourites", () => {
  it("shows per-account favourites, custom and stale IDs; ordinary toggles write full ordered replace only", async () => {
    const user = await show("providers-models-favourites", "Codex", ["codex"]);
    const table = await screen.findByRole("table", { name: "Models for Codex" });
    expect(within(rowOf(table, "gpt-6-astra")).getByText("Favourited")).toBeVisible();
    expect(within(rowOf(table, "gpt-6-astra")).getByRole("button", { name: "Remove gpt-6-astra from favourites" })).toHaveAttribute("data-favourite-state", "favourited");
    expect(within(rowOf(table, "atlas-custom-1")).getByText("Custom")).toBeVisible();
    expect(within(rowOf(table, "atlas-custom-1")).getByText("Favourited")).toBeVisible();
    expect(within(rowOf(table, "gpt-6-mini")).getByRole("button", { name: "Favourite gpt-6-mini" })).toHaveAttribute("data-favourite-state", "not-favourited");
    // A saved favourite that is not in the current list stays visible, labelled and removable.
    const stale = rowOf(table, "custom:atlas-codex");
    expect(within(stale).getByText("Not in the current list")).toBeVisible();
    expect(within(stale).getByText("Favourited")).toBeVisible();
    expect(within(stale).getByRole("button", { name: "Remove custom:atlas-codex from favourites" })).toBeVisible();
    expect(screen.getByText("Saved favourites not in the current list are kept")).toBeVisible();
    // Facts live inside the collapsed Accounts & defaults disclosure: count with IDs, stale count, existing model facts kept.
    await user.click(screen.getByText("Accounts & defaults", { selector: "summary" }));
    expect(screen.getByText("Favourites", { selector: "small" })).toBeVisible();
    expect(screen.getByText("3 — gpt-6-astra, atlas-custom-1, custom:atlas-codex")).toBeVisible();
    expect(screen.getByText("1 saved ID is not in the current list; kept and labelled Not in the current list")).toBeVisible();
    expect(screen.queryByText("Empty state", { selector: "b" })).toBeNull();
    // The Picker show/hide toggle saves hidden_models and never writes favourites.
    expect(screen.getByRole("switch", { name: "Show gpt-6-mini" })).toBeVisible();

    // Add one: full ordered list, appended, never filtered or reordered.
    await user.click(screen.getByRole("button", { name: "Favourite gpt-6-mini" }));
    await waitFor(() => expect(favouritesPuts()).toHaveLength(1));
    expect(favouritesPuts()[0]?.body).toEqual({ favorites: ["gpt-6-astra", "atlas-custom-1", "custom:atlas-codex", "gpt-6-mini"] });
    await waitFor(() => expect(within(rowOf(table, "gpt-6-mini")).getByText("Favourited")).toBeVisible());
    expect(screen.getByText("4 — gpt-6-astra, atlas-custom-1, custom:atlas-codex, gpt-6-mini")).toBeVisible();

    // Remove the first favourite: order of the rest is preserved.
    await user.click(within(rowOf(table, "gpt-6-astra")).getByRole("button", { name: "Remove gpt-6-astra from favourites" }));
    await waitFor(() => expect(favouritesPuts()).toHaveLength(2));
    expect(favouritesPuts()[1]?.body).toEqual({ favorites: ["atlas-custom-1", "custom:atlas-codex", "gpt-6-mini"] });

    // Hiding saves the service's hidden_models preference, not favourites.
    await user.click(screen.getByRole("switch", { name: "Show gpt-6-mini" }));
    await waitFor(() => expect(preferencePuts().some((body) => body.edits.hidden_models?.op === "set"
      && Array.isArray(body.edits.hidden_models.value) && body.edits.hidden_models.value.includes("codex:gpt-6-mini"))).toBe(true));
    expect(favouritesPuts()).toHaveLength(2);
  });

  it("saves hidden models and their order as service preferences and lets a hidden model come back", async () => {
    const user = await show("providers", "Codex", ["codex"]);
    const table = await screen.findByRole("table", { name: "Models for Codex" });
    const moveUp = within(table).getByRole("button", { name: "Move gpt-6-mini up" });
    await waitFor(() => expect(moveUp).toBeEnabled());
    await user.click(moveUp);
    await waitFor(() => expect(preferencePuts().some((body) => body.edits.model_order?.op === "set"
      && JSON.stringify(body.edits.model_order.value) === JSON.stringify(["codex:gpt-6-mini", "codex:gpt-6-astra", "codex:atlas-custom-1"]))).toBe(true));
    const reordered = await screen.findByRole("table", { name: "Models for Codex" });
    expect(within(reordered).getAllByRole("row").slice(1).map((row) => row.getAttribute("data-model-id"))).toEqual(["gpt-6-mini", "gpt-6-astra", "atlas-custom-1", "gpt-5-legacy"]);
    const hide = screen.getByRole("switch", { name: "Show gpt-6-astra" });
    await waitFor(() => expect(hide).toBeEnabled());
    await user.click(hide);
    await waitFor(() => expect(preferencePuts().some((body) => body.edits.hidden_models?.op === "set"
      && JSON.stringify(body.edits.hidden_models.value) === JSON.stringify(["codex:gpt-6-astra"]))).toBe(true));
    const hidden = await screen.findByRole("table", { name: "Hidden models for Codex" });
    const showButton = within(hidden).getByRole("button", { name: "Show gpt-6-astra" });
    await waitFor(() => expect(showButton).toBeEnabled());
    await user.click(showButton);
    await waitFor(() => expect(preferencePuts().some((body) => body.edits.hidden_models?.op === "set"
      && JSON.stringify(body.edits.hidden_models.value) === JSON.stringify([]))).toBe(true));
    expect(await screen.findByRole("switch", { name: "Show gpt-6-astra" })).toBeVisible();
  });

  it("keeps a hidden model's label after the reloaded list drops it", async () => {
    const user = await show("providers", "Claude Code", ["claude"]);
    const table = await screen.findByRole("table", { name: "Models for Claude Code" });
    const hide = within(table).getByRole("switch", { name: "Show Sonnet 4.6" });
    await waitFor(() => expect(hide).toBeEnabled());
    await user.click(hide);
    await waitFor(() => expect(useModelStore.getState().byEngine.claude?.models.some((model) => model.id === "sonnet-4.6")).toBe(false));
    const hidden = await screen.findByRole("table", { name: "Hidden models for Claude Code" });
    const row = within(hidden).getByText("Sonnet 4.6", { selector: "b" }).closest("tr") as HTMLElement;
    expect(within(row).getByText("sonnet-4.6")).toBeVisible();
    expect(within(row).getByRole("button", { name: "Show Sonnet 4.6" })).toBeEnabled();
  });

  it("names a pre-hidden model when the list is read without ever seeing it", async () => {
    mock.reset("providers");
    mock.handle("PUT", "/api/preferences", { values: { hidden_models: ["claude:sonnet-4.6"] } });
    await useWorkspace.getState().refreshEngines();
    await useModelStore.getState().reload("claude");
    expect(useModelStore.getState().byEngine.claude?.models.some((model) => model.id === "sonnet-4.6")).toBe(false);
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Claude Code");
    await user.click(await screen.findByRole("tab", { name: "Models" }));
    const hidden = await screen.findByRole("table", { name: "Hidden models for Claude Code" });
    const row = await within(hidden).findByText("Sonnet 4.6", { selector: "b" });
    expect(within(row.closest("tr") as HTMLElement).getByText("sonnet-4.6")).toBeVisible();
  });

  it("reports an alert when reading hidden model names fails instead of swallowing the error", async () => {
    mock.reset("providers");
    mock.handle("PUT", "/api/preferences", { values: { hidden_models: ["claude:sonnet-4.6"] } });
    await useWorkspace.getState().refreshEngines();
    await useModelStore.getState().reload("claude");
    const spy = vi.spyOn(settingsApi, "listEngineModelsIncludingHidden")
      .mockRejectedValueOnce(new ApiFailure("unavailable", "Hidden model listing failed.", 503));
    try {
      const user = userEvent.setup();
      render(<ProvidersSection />);
      await openProvider(user, "Claude Code");
      await user.click(await screen.findByRole("tab", { name: "Models" }));
      const hidden = await screen.findByRole("region", { name: "Hidden models" });
      expect(await within(hidden).findByRole("alert")).toHaveTextContent("Couldn’t read hidden model names: Hidden model listing failed.");
    } finally {
      spy.mockRestore();
    }
  });

  it("empty state reads None yet and removing the last favourite leaves None yet without inventing a default", async () => {
    const user = await show("providers-models-favourites-empty", "Codex", ["codex"]);
    const table = await screen.findByRole("table", { name: "Models for Codex" });
    await user.click(screen.getByText("Accounts & defaults", { selector: "summary" }));
    expect(screen.getByText("None yet")).toBeVisible();
    const defaultBefore = screen.getByText("Default model", { selector: "small" }).parentElement?.textContent;

    await user.click(screen.getByRole("button", { name: "Favourite gpt-6-astra" }));
    await waitFor(() => expect(favouritesPuts()).toHaveLength(1));
    expect(favouritesPuts()[0]?.body).toEqual({ favorites: ["gpt-6-astra"] });
    await waitFor(() => expect(within(rowOf(table, "gpt-6-astra")).getByRole("button", { name: "Remove gpt-6-astra from favourites" })).toBeVisible());
    expect(screen.getByText("1 — gpt-6-astra")).toBeVisible();

    await user.click(within(rowOf(table, "gpt-6-astra")).getByRole("button", { name: "Remove gpt-6-astra from favourites" }));
    await waitFor(() => expect(favouritesPuts()).toHaveLength(2));
    expect(favouritesPuts()[1]?.body).toEqual({ favorites: [] });
    await waitFor(() => expect(screen.getByText("None yet")).toBeVisible());
    expect(screen.getByText("Default model", { selector: "small" }).parentElement?.textContent).toBe(defaultBefore);
  });

  it("a refused save shows the service's limit error, changes nothing and re-enables the controls", async () => {
    const user = await show("providers-models-favourites-error", "Codex", ["codex"]);
    const table = await screen.findByRole("table", { name: "Models for Codex" });
    await user.click(screen.getByText("Accounts & defaults", { selector: "summary" }));
    expect(screen.getByText("1 — gpt-6-astra")).toBeVisible();
    const add = screen.getByRole("button", { name: "Favourite gpt-6-mini" });
    await user.click(add);
    const error = await screen.findByRole("alert");
    expect(error).toHaveTextContent("Keep at most 100 favourite models for one account.");
    expect(error).toHaveAttribute("data-favourites-error");
    expect(within(rowOf(table, "gpt-6-mini")).getByRole("button", { name: "Favourite gpt-6-mini" })).toBeEnabled();
    expect(within(rowOf(table, "gpt-6-mini")).getByRole("button", { name: "Favourite gpt-6-mini" })).toHaveAttribute("data-favourite-state", "not-favourited");
    expect(screen.getByText("1 — gpt-6-astra")).toBeVisible();
    expect(favouritesPuts()).toHaveLength(1);
    const readback = mock.handle("GET", "/api/engines/codex/models/favorites", undefined) as { body: { engine: string; favorites: string[] } };
    expect(readback.body).toEqual({ engine: "codex", favorites: ["gpt-6-astra"] });
  });

  it("accounts keep their own favourites: switching accounts reads that account and writes only it", async () => {
    const user = await show("providers-models-favourites-accounts", "OpenCode", ["opencode_work", "opencode_personal"]);
    await screen.findByRole("table", { name: /Models for / });
    const tabs = screen.getByRole("group", { name: "Account" });
    expect(within(tabs).getByRole("button", { name: "Work" })).toBeVisible();
    expect(within(tabs).getByRole("button", { name: "Personal" })).toBeVisible();
    // Work starts with its own saved atlas-coder-2 (never Personal's atlas-mini).
    const workTable = await screen.findByRole("table", { name: "Models for Work" });
    await waitFor(() => expect(within(rowOf(workTable, "atlas-coder-2")).getByText("Favourited")).toBeVisible());
    await user.click(screen.getByText("Accounts & defaults", { selector: "summary" }));
    expect(screen.getByText("1 — atlas-coder-2")).toBeVisible();

    await user.click(within(tabs).getByRole("button", { name: "Personal" }));
    const personalTable = await screen.findByRole("table", { name: "Models for Personal" });
    await waitFor(() => expect(within(rowOf(personalTable, "atlas-mini")).getByText("Favourited")).toBeVisible());
    expect(screen.getByText("1 — atlas-mini")).toBeVisible();
    expect(within(rowOf(personalTable, "atlas-coder-2")).getByRole("button", { name: "Favourite atlas-coder-2" })).toBeVisible();

    // Add on Personal: the PUT names only the Personal account; Work's favourites stay untouched.
    await user.click(within(rowOf(personalTable, "atlas-coder-2")).getByRole("button", { name: "Favourite atlas-coder-2" }));
    await waitFor(() => expect(favouritesPuts()).toHaveLength(1));
    expect(favouritesPuts()[0]?.path).toBe("/api/engines/opencode_personal/models/favorites");
    expect(favouritesPuts()[0]?.body).toEqual({ favorites: ["atlas-mini", "atlas-coder-2"] });
    await waitFor(() => expect(screen.getByText("2 — atlas-mini, atlas-coder-2")).toBeVisible());
    const workReadback = mock.handle("GET", "/api/engines/opencode_work/models/favorites", undefined) as { body: { favorites: string[] } };
    expect(workReadback.body.favorites).toEqual(["atlas-coder-2"]);

    await user.click(within(tabs).getByRole("button", { name: "Work" }));
    const workAgain = await screen.findByRole("table", { name: "Models for Work" });
    await waitFor(() => expect(within(rowOf(workAgain, "atlas-coder-2")).getByText("Favourited")).toBeVisible());
    expect(screen.getByText("1 — atlas-coder-2")).toBeVisible();
  });

  it("existing providers Codex keeps None yet and its Picker show/hide; no favourites are invented", async () => {
    mock.reset("providers");
    await useWorkspace.getState().refreshEngines();
    await useModelStore.getState().reload("codex");
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Codex");
    await user.click(await screen.findByRole("tab", { name: "Models" }));
    await screen.findByRole("table", { name: "Models for Codex" });
    await user.click(screen.getByText("Accounts & defaults", { selector: "summary" }));
    expect(screen.getByText("None yet")).toBeVisible();
    expect(screen.queryByText("Stale favourite", { selector: "small" })).toBeNull();
    expect(screen.getByRole("switch", { name: "Show gpt-6-mini" })).toBeVisible();
    expect(favouritesPuts()).toEqual([]);
  });

  it("keeps 9-column parity on stale favourite and stale remembered rows and uses a Star IconButton", async () => {
    await show("providers-models-favourites", "Codex", ["codex"]);
    const table = await screen.findByRole("table", { name: "Models for Codex" });
    const headerCells = table.querySelectorAll("thead th");
    expect(headerCells).toHaveLength(9);

    for (const tr of table.querySelectorAll("tbody tr")) {
      expect(tr.querySelectorAll(":scope > th, :scope > td")).toHaveLength(9);
    }

    const starBtn = within(rowOf(table, "gpt-6-mini")).getByRole("button", { name: "Favourite gpt-6-mini" });
    expect(starBtn).toHaveClass("icon-btn", "pw-favourite-toggle");
    expect(starBtn).toHaveAttribute("aria-label", "Favourite gpt-6-mini");
    expect(starBtn).toHaveAttribute("aria-pressed", "false");
    expect(starBtn.textContent).toBe("");
    expect(starBtn.querySelector("svg")).not.toBeNull();

    const favStar = within(rowOf(table, "gpt-6-astra")).getByRole("button", { name: "Remove gpt-6-astra from favourites" });
    expect(favStar).toHaveClass("icon-btn", "pw-favourite-toggle");
    expect(favStar).toHaveAttribute("aria-label", "Remove gpt-6-astra from favourites");
    expect(favStar).toHaveAttribute("aria-pressed", "true");
    expect(favStar.querySelector("svg")).not.toBeNull();

    const stale = rowOf(table, "custom:atlas-codex");
    expect(within(stale).getByRole("button", { name: "Remove custom:atlas-codex from favourites" })).toHaveAttribute("aria-label", "Remove custom:atlas-codex from favourites");
    expect(stale.querySelectorAll(":scope > th, :scope > td")).toHaveLength(9);
    expect(stale.querySelector("td.pw-model-order")).toHaveTextContent("—");
  });

  it("UX-160: renders the favourite limit alert inline in the affected row, keeps focus on the star, and clears on retry", async () => {
    const user = await show("providers-models-favourites-error", "Codex", ["codex"]);
    const table = await screen.findByRole("table", { name: "Models for Codex" });
    const row = rowOf(table, "gpt-6-mini");
    const star = within(row).getByRole("button", { name: "Favourite gpt-6-mini" });
    await user.click(star);

    // Single alert appears inside the affected row (not above the table) and describes the star button.
    const alerts = await screen.findAllByRole("alert");
    expect(alerts).toHaveLength(1);
    const alert = within(row).getByRole("alert");
    expect(alert).toHaveAttribute("data-favourites-error");
    expect(alert).toHaveTextContent("Keep at most 100 favourite models for one account.");
    expect(star).toHaveAttribute("aria-describedby", alert.id);
    await waitFor(() => expect(star).toHaveFocus());

    // Removing a favourite and retrying clears the error and persists the new star.
    mock.reset("providers-models-favourites");
    await user.click(within(rowOf(table, "gpt-6-astra")).getByRole("button", { name: "Remove gpt-6-astra from favourites" }));
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
    await user.click(within(rowOf(table, "gpt-6-mini")).getByRole("button", { name: "Favourite gpt-6-mini" }));
    await waitFor(() => expect(within(rowOf(table, "gpt-6-mini")).getByText("Favourited")).toBeVisible());
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it.each([true, false])("keeps the newest saved favourites when an earlier refresh resolves late=%s", async (late) => {
    const initial: EngineModels = {
      engine: "codex", source: "engine", favorites: ["A"], error: null,
      checked_at: "2026-04-12T10:00:00Z", models: [],
    };
    useModelStore.setState({ byEngine: { codex: initial }, loading: {}, errors: {} });
    let release!: (value: EngineModels) => void;
    const pending = new Promise<EngineModels>((resolve) => { release = resolve; });
    vi.spyOn(api, "models").mockReturnValue(pending);
    vi.spyOn(api, "setModelFavorites").mockResolvedValue({ engine: "codex", favorites: ["A", "B"] });
    const load = useModelStore.getState().reload("codex");
    if (!late) { release(initial); await load; }
    await useModelStore.getState().saveFavorites("codex", ["A", "B"]);
    if (late) { release(initial); await load; }
    expect(useModelStore.getState().byEngine.codex?.favorites).toEqual(["A", "B"]);
  });

  it.each([true, false])("lets people remove a saved unlisted favourite with no remembered model, empty=%s", async (empty) => {
    const engine = mockEngines.find((entry) => entry.id === "codex")!;
    const data: EngineModels = {
      engine: "codex",
      source: "engine",
      favorites: ["A"],
      error: null,
      checked_at: "2026-04-12T10:00:00Z",
      models: empty ? [] : [
        { id: "B", label: "Model B", description: null, is_default: true, custom: false, options: [] },
      ],
    };
    vi.spyOn(api, "models").mockResolvedValue(data);
    useModelStore.setState({ byEngine: { codex: data }, loading: {}, errors: {} });
    render(
      <ModelsArea engine={engine} engines={[engine]} instances={[]} matrix={null}
        onOpenConnections={() => undefined} onOpenBehavior={() => undefined} />,
    );
    expect(await screen.findByRole("button", { name: "Remove A from favourites" })).toBeEnabled();
  });
});

describe("model favourites helpers", () => {
  it("caps at 100, rejects empty/over-long/control IDs and parses readbacks without inventing zero", () => {
    expect(favouritesOf(null)).toBeNull();
    expect(favouritesOf({ engine: "codex", source: "engine", models: [], error: null, checked_at: "x" } as never)).toEqual([]);
    expect(favouritesOf({ engine: "codex", source: "engine", models: [], error: null, checked_at: "x", favorites: [] } as never)).toEqual([]);
    expect(nextModelFavourites(["a"], "b", true)).toEqual(["a", "b"]);
    expect(nextModelFavourites(["a", "b"], "a", false)).toEqual(["b"]);
    expect(nextModelFavourites(["a"], "a", true)).toEqual(["a"]);
    expect(staleFavourites(["a", "stale", "b"], [{ id: "a" }, { id: "b" }] as never)).toEqual(["stale"]);
    expect(favouritesLimitError(Array.from({ length: 100 }, (_, i) => `m${i}`))).toBeNull();
    expect(favouritesLimitError(Array.from({ length: 101 }, (_, i) => `m${i}`))).toBe("Keep at most 100 favourite models for one account.");
    expect(favouritesLimitError([""])).toBe("A favourite model ID cannot be empty.");
    expect(favouritesLimitError(["x".repeat(201)])).toBe("A favourite model ID can be at most 200 characters.");
    expect(favouritesLimitError(["bad\u0007id"])).toBe("A favourite model ID cannot contain control characters.");
    expect(readFavouritesReadback({ engine: "codex", favorites: ["a"] }, [])).toEqual({ favorites: ["a"], models: null });
    expect(readFavouritesReadback({ engine: "codex", favorites: [], models: [] }, ["a"])).toEqual({ favorites: [], models: [] });
    expect(readFavouritesReadback("bad", ["a"])).toEqual({ favorites: null, models: null });
  });
});
