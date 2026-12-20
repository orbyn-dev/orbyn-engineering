import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it } from "vitest";
import type { EngineModels, EngineStatus, ModelInfo } from "../../../api/types";
import { installMockFetch } from "../../../test-support";
import { writeKept } from "../../../lib/keptData";
import { useModelStore } from "../../../product/state/modelStore";
import { ProviderDetail } from "./ProviderDetail";

const engine = { id: "claude", name: "Claude Code", tier: "native", installed: true, version: "2.1.318", latest: null, auth: "logged_in", path: "/opt/claude",
  capabilities: {}, support: "tested", update_command: null, sign_in_command: null, updating: false, problem: null } as unknown as EngineStatus;
const store = { instances: [], raw: [], disabled: false, save: async () => null } as never;
const model = (label: string, id = label.toLowerCase().replace(/\W+/g, "-"), custom = false): ModelInfo => ({ id, label, description: null, is_default: false, custom, options: [] });
const key = (id: string) => `claude:${id}`;

let mock: ReturnType<typeof installMockFetch>;
function show(models: ModelInfo[], hidden: string[] = []) {
  const listing: EngineModels = { favorites: [], engine: "claude", source: "engine", checked_at: "fixture", error: null, fallback: false, models };
  mock.setEngineModels("claude", listing);
  useModelStore.setState({ byEngine: { claude: listing }, loading: {}, errors: {} });
  mock.handle("PUT", "/api/preferences", { values: { hidden_models: hidden, model_order: [] } });
  writeKept("model-list-preferences", mock.handle("POST", "/api/settings/preferences/query", { scope: {}, keys: ["hidden_models", "model_order"] }).body);
  return render(<ProviderDetail engine={engine} store={store} onBack={() => undefined} onEdit={() => undefined} />);
}
function saveCustom(...ids: string[]) {
  const read = mock.handle("POST", "/api/settings/preferences/query", { scope: {}, keys: ["custom_models"] }).body as { catalog: { version: string }; rows: { revision: string }[] };
  mock.handle("PUT", "/api/settings/preferences", { scope: {}, membership_version: read.catalog.version, if_match: { custom_models: read.rows[0]?.revision },
    edits: { custom_models: { op: "set", value: ids.map((id) => ({ engine: "claude", id, label: id })) } } });
}
const switchLabel = (item: HTMLElement) =>
  item.getAttribute("aria-label")
  ?? item.getAttribute("aria-labelledby")?.split(/\s+/).map((id) => document.getElementById(id)?.textContent ?? "").join(" ").trim()
  ?? "";
const switches = () => screen.getAllByRole("switch").map(switchLabel).filter((name) => name.startsWith("Show "));
const hiddenNow = () => {
  const read = mock.handle("POST", "/api/settings/preferences/query", { scope: {}, keys: ["hidden_models"] }).body as { rows: { key: string; value: unknown }[] };
  const value = read.rows.find((row) => row.key === "hidden_models")?.value;
  return Array.isArray(value) ? value as string[] : [];
};

// Two vendors plus one model with none; the same vendor spelled two ways.
const mixed = [model("OpenAI/GPT-5", "gpt-5"), model("Anthropic/Claude Sonnet", "sonnet"), model("openai/GPT-5 mini", "gpt-5-mini"), model("Local model", "local")];

beforeEach(() => { mock = installMockFetch(); });

it("groups models by vendor, ignoring case, with Other last and prefixes dropped from the titles", async () => {
  show(mixed, [key("gpt-5-mini")]);
  expect(screen.getByText("3 of 4 on")).toBeVisible();
  const names = [...document.querySelectorAll(".set-models-vendor-name")].map((node) => node.textContent);
  expect(names).toEqual(["OpenAI", "Anthropic", "Other"]);
  expect(screen.getByRole("checkbox", { name: "All OpenAI models" })).toBeVisible();
  expect(screen.getByText("1 of 2 on")).toBeVisible();
  expect(screen.getByText("GPT-5 mini", { selector: ".setting-line-title" })).toBeVisible();
  expect(screen.queryByText("OpenAI/GPT-5", { selector: ".setting-line-title" })).toBeNull();
  // The switch keeps the full label, and the vendor's models sit together.
  expect(switches()).toEqual(["Show OpenAI/GPT-5", "Show openai/GPT-5 mini", "Show Anthropic/Claude Sonnet", "Show Local model"]);
});

it("draws one vendor's list flat, with full labels, keeping search and the All models box", () => {
  show([model("acme/alpha"), model("acme/beta")]);
  expect(document.querySelector(".set-models-vendor")).toBeNull();
  expect(screen.getByText("acme/alpha", { selector: ".setting-line-title" })).toBeVisible();
  expect(screen.getByRole("searchbox", { name: "Search models" })).toBeVisible();
  expect(screen.getByRole("checkbox", { name: "All models" })).toBeChecked();
});

it("stays flat when one vendor sits beside models that name none", () => {
  show([model("Sonnet"), model("Opus"), model("acme/alpha")]);
  expect(document.querySelector(".set-models-vendor")).toBeNull();
  expect(screen.getByText("acme/alpha", { selector: ".setting-line-title" })).toBeVisible();
});

it("leaves out the toolbar when the engine lists no models", () => {
  show([]);
  expect(screen.queryByRole("searchbox", { name: "Search models" })).toBeNull();
  expect(screen.queryByRole("checkbox", { name: "All models" })).toBeNull();
});

it("filters by every word in the label or id, says when nothing matches, and clears on Escape", async () => {
  const user = userEvent.setup();
  show(mixed);
  const search = screen.getByRole("searchbox", { name: "Search models" });
  await user.type(search, "OPENAI mini");
  expect(switches()).toEqual(["Show openai/GPT-5 mini"]);
  // The groups stay drawn while searching, and the count still covers every listed model.
  expect(document.querySelector(".set-models-vendor")).not.toBeNull();
  expect(screen.getByText("4 of 4 on")).toBeVisible();
  expect(screen.getByRole("checkbox", { name: "1 match" })).toBeVisible();
  await user.clear(search);
  await user.type(search, "zzz");
  expect(screen.getByText("No models match your search")).toBeVisible();
  expect(switches()).toEqual([]);
  await user.type(search, "{Escape}");
  expect(search).toHaveValue("");
  expect(switches()).toHaveLength(4);
});

it("turns every model off, then on, with a mixed state between", async () => {
  const user = userEvent.setup();
  show(mixed, [key("local")]);
  const all = screen.getByRole("checkbox", { name: "All models" });
  expect(all).toHaveAttribute("aria-checked", "mixed");
  expect(all).not.toBeChecked();
  await user.click(all);
  expect(hiddenNow()).toEqual([]);
  await waitFor(() => expect(all).toBeChecked());
  expect(all).toHaveAttribute("aria-checked", "true");
  await user.click(all);
  expect(hiddenNow().sort()).toEqual(["claude:gpt-5", "claude:gpt-5-mini", "claude:local", "claude:sonnet"]);
  expect(all).not.toBeChecked();
  expect(all).toHaveAttribute("aria-checked", "false");
  // The Undo line speaks first; the empty-state line is for when no status is showing.
  expect(screen.queryByText(/^No models on\./)).toBeNull();
});

it("says no models are on when every model starts off", () => {
  show(mixed, ["claude:gpt-5", "claude:gpt-5-mini", "claude:local", "claude:sonnet"]);
  expect(screen.getByText("0 of 4 on")).toBeVisible();
  expect(screen.getByText("No models on. Claude Code models won't appear in the model picker.")).toBeVisible();
});

it("changes only its own vendor's models from a vendor box", async () => {
  const user = userEvent.setup();
  show(mixed, [key("local")]);
  await user.click(screen.getByRole("checkbox", { name: "All OpenAI models" }));
  expect(hiddenNow().sort()).toEqual(["claude:gpt-5", "claude:gpt-5-mini", "claude:local"]);
  expect(screen.getByRole("status")).toHaveTextContent("Turned off 2 models");
});

it("changes only the models matching the search, and leaves other engines' keys alone", async () => {
  const user = userEvent.setup();
  show(mixed, ["codex:gpt-5", key("gpt-5-mini")]);
  await user.type(screen.getByRole("searchbox", { name: "Search models" }), "gpt");
  const box = screen.getByRole("checkbox", { name: "All 2 matches" });
  expect(box).toHaveAttribute("aria-checked", "mixed");
  await user.click(box);
  expect(hiddenNow()).toEqual(["codex:gpt-5"]);
  expect(screen.getByRole("status")).toHaveTextContent("Turned on 1 model");
  await user.click(box);
  expect(hiddenNow().sort()).toEqual(["claude:gpt-5", "claude:gpt-5-mini", "codex:gpt-5"]);
  expect(new Set(hiddenNow()).size).toBe(hiddenNow().length);
  expect(screen.getByRole("status")).toHaveTextContent("Turned off 2 models");
  // Models outside the search are still on.
  await user.clear(screen.getByRole("searchbox", { name: "Search models" }));
  expect(screen.getByRole("switch", { name: "Show Anthropic/Claude Sonnet" })).toBeChecked();
  expect(screen.getByRole("switch", { name: "Show Local model" })).toBeChecked();
});

it("undoes only the models the bulk change touched, and keeps the keyboard in place", async () => {
  const user = userEvent.setup();
  show(mixed, ["codex:x", key("local")]);
  await user.click(screen.getByRole("checkbox", { name: "All models" }));
  expect(hiddenNow()).toEqual(["codex:x"]);
  await user.click(screen.getByRole("button", { name: "Undo" }));
  // The three that were already on stay on.
  expect(hiddenNow().sort()).toEqual(["claude:local", "codex:x"]);
  expect(screen.getByRole("status")).toHaveTextContent("Change undone");
  expect(screen.queryByRole("button", { name: "Undo" })).toBeNull();
  expect(screen.getByRole("checkbox", { name: "All models" })).toHaveFocus();
});

it("drops Undo after a single switch", async () => {
  const user = userEvent.setup();
  show(mixed);
  await user.click(screen.getByRole("checkbox", { name: "All OpenAI models" }));
  await user.click(screen.getByRole("switch", { name: "Show Local model" }));
  expect(screen.getByRole("status")).toBeEmptyDOMElement();
  expect(hiddenNow().sort()).toEqual(["claude:gpt-5", "claude:gpt-5-mini", "claude:local"]);
});

it("undoes only the latest of two bulk changes", async () => {
  const user = userEvent.setup();
  show(mixed);
  await user.click(screen.getByRole("checkbox", { name: "All OpenAI models" }));
  await user.click(screen.getByRole("checkbox", { name: "All Anthropic models" }));
  await user.click(screen.getByRole("button", { name: "Undo" }));
  expect(hiddenNow().sort()).toEqual(["claude:gpt-5", "claude:gpt-5-mini"]);
});

it("moves a custom model past the next custom model in its own group, and not while searching", async () => {
  const user = userEvent.setup();
  saveCustom("alpha", "zed", "beta");
  show([model("acme/one"), model("zeta/two"), model("acme/alpha", "alpha", true), model("zeta/zed", "zed", true), model("acme/beta", "beta", true)]);
  await screen.findByRole("switch", { name: "Show acme/alpha" });
  expect(switches()).toEqual(["Show acme/one", "Show acme/alpha", "Show acme/beta", "Show zeta/two", "Show zeta/zed"]);
  expect(screen.getByRole("button", { name: "Move acme/alpha up" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "Move zeta/zed down" })).toBeDisabled();
  await user.click(screen.getByRole("button", { name: "Move acme/alpha down" }));
  expect(switches()).toEqual(["Show acme/one", "Show acme/beta", "Show acme/alpha", "Show zeta/two", "Show zeta/zed"]);
  await user.type(screen.getByRole("searchbox", { name: "Search models" }), "acme");
  expect(screen.queryByRole("button", { name: /^Move / })).toBeNull();
  expect(within(document.body).getAllByRole("button", { name: /^Remove / })).toHaveLength(2);
});

it("keeps the vendors in place when a move changes which model is listed first", async () => {
  const user = userEvent.setup();
  saveCustom("foo1", "bar1", "foo2");
  show([model("foo/1", "foo1", true), model("bar/1", "bar1", true), model("foo/2", "foo2", true)]);
  await user.click(await screen.findByRole("button", { name: "Move foo/1 down" }));
  expect(switches()).toEqual(["Show foo/2", "Show foo/1", "Show bar/1"]);
});
