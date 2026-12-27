import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { MockApi } from "../../../../../../mock/api";
import { engines as mockEngines } from "../../../../../../mock/fixtures";
import type { ModelOption } from "../../../../../api/types";
import { useConnection } from "../../../../../product/state/connection";
import { useModelStore } from "../../../../../product/state/modelStore";
import { useWorkspace } from "../../../../../product/state/workspace";
import { installMockFetch } from "../../../../../test-support";
import { ProvidersSection } from "../../Providers";
import { ModelsArea } from "./providerModelsArea";

/** Round-23 PR-B: Context/Tools/Input are shown only where the provider reports them; absent stays Unknown / not reported. */
let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
  useConnection.setState({ offline: false });
  useModelStore.setState({ byEngine: {}, loading: {}, errors: {} });
});
afterEach(() => {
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
  for (const id of ids) await useModelStore.getState().reload(id);
  const user = userEvent.setup();
  render(<ProvidersSection />);
  await openProvider(user, provider);
  await user.click(await screen.findByRole("tab", { name: "Models" }));
  return user;
}

const rowOf = (table: HTMLElement, id: string) => table.querySelector(`tr[data-model-id="${id}"]`) as HTMLElement;
const contextCell = (row: HTMLElement) => row.querySelector("[data-capability=\"context\"]") as HTMLElement;
const inputCell = (row: HTMLElement) => row.querySelector("[data-capability=\"input\"]") as HTMLElement;

describe("model capabilities (PR-B)", () => {
  it("OpenCode native host Work reports Context, Tools and Input; the non-native Personal account stays absent", async () => {
    const user = await show("providers-models-capabilities", "OpenCode", ["opencode_work", "opencode_personal"]);
    const work = await screen.findByRole("table", { name: "Models for Work" });
    const coder = rowOf(work, "atlas-coder-2");
    expect(contextCell(coder)).toHaveTextContent("1,048,576");
    expect(contextCell(coder)).toHaveTextContent("Reported by provider");
    expect(contextCell(coder)).toHaveAttribute("data-context-window", "1048576");
    expect(inputCell(coder)).toHaveTextContent("Text");
    expect(inputCell(coder)).toHaveTextContent("Tools: Supported");
    expect(inputCell(coder)).toHaveAttribute("data-tools-state", "supported");
    expect(coder).toHaveAttribute("data-tools-state", "supported");
    expect(coder).toHaveAttribute("data-context-window", "1048576");
    expect(within(coder).getByText("Favourited")).toBeVisible();
    const mini = rowOf(work, "atlas-mini");
    expect(contextCell(mini)).toHaveTextContent("262,144");
    expect(inputCell(mini)).toHaveTextContent("Tools: Not supported");
    expect(inputCell(mini)).toHaveAttribute("data-tools-state", "not-supported");
    await user.click(screen.getByText("Accounts & defaults", { selector: "summary" }));
    expect(screen.getByText("1 — atlas-coder-2")).toBeVisible();

    const tabs = screen.getByRole("group", { name: "Account" });
    await user.click(within(tabs).getByRole("button", { name: "Personal" }));
    const personal = await screen.findByRole("table", { name: "Models for Personal" });
    const personalCoder = rowOf(personal, "atlas-coder-2");
    expect(contextCell(personalCoder)).toHaveTextContent("Unknown");
    expect(contextCell(personalCoder)).toHaveTextContent("Not reported");
    expect(contextCell(personalCoder)).not.toHaveAttribute("data-context-window");
    expect(inputCell(personalCoder)).toHaveTextContent("Unknown");
    expect(inputCell(personalCoder)).toHaveTextContent("Tools not reported");
    expect(inputCell(personalCoder)).toHaveAttribute("data-tools-state", "not-reported");
    expect(personalCoder).toHaveAttribute("data-tools-state", "not-reported");
    expect(within(personalCoder).queryByText(/Tools: (Supported|Not supported)/)).toBeNull();
  });

  it("Pi reports Context and Input but no Tools capability: Tools stays not reported", async () => {
    const user = await show("providers-models-capabilities", "Pi", ["pi"]);
    const table = await screen.findByRole("table", { name: "Models for Pi" });
    const coder = rowOf(table, "example/atlas-coder-2");
    expect(contextCell(coder)).toHaveTextContent("1,048,576");
    expect(contextCell(coder)).toHaveTextContent("Reported by provider");
    expect(inputCell(coder)).toHaveTextContent("Text");
    expect(inputCell(coder)).toHaveTextContent("Tools not reported");
    expect(inputCell(coder)).toHaveAttribute("data-tools-state", "not-reported");
    expect(within(coder).queryByText(/Tools: (Supported|Not supported)/)).toBeNull();
    expect(within(coder).getByText("Favourited")).toBeVisible();
    const mini = rowOf(table, "example/atlas-mini");
    expect(contextCell(mini)).toHaveTextContent("262,144");
    await user.click(screen.getByText("Accounts & defaults", { selector: "summary" }));
    expect(screen.getByText("1 — example/atlas-coder-2")).toBeVisible();
  });

  it("Codex reports no per-model context/tool capability or modalities: Unknown / Not reported, never 0 or false", async () => {
    await show("providers-models-capabilities", "Codex", ["codex"]);
    const table = await screen.findByRole("table", { name: "Models for Codex" });
    const astra = rowOf(table, "gpt-6-astra");
    expect(contextCell(astra)).toHaveTextContent("Unknown");
    expect(contextCell(astra)).toHaveTextContent("Not reported");
    expect(contextCell(astra)).not.toHaveAttribute("data-context-window");
    expect(inputCell(astra)).toHaveTextContent("Unknown");
    expect(inputCell(astra)).toHaveTextContent("Tools not reported");
    expect(inputCell(astra)).toHaveAttribute("data-tools-state", "not-reported");
    expect(astra.textContent).not.toMatch(/Tools: (Supported|Not supported)|\b0\b|Supported,|false/);
    // The response itself does not carry guessed capability fields for Codex.
    const readback = mock.handle("GET", "/api/engines/codex/models", undefined) as { body: { models: Array<Record<string, unknown>> } };
    for (const model of readback.body.models) {
      expect(model.context_window).toBeUndefined();
      expect(model.supports_tools).toBeUndefined();
      expect(model.input_modalities).toBeUndefined();
    }
  });

  it("the ordinary providers scenario keeps its existing Models copy and adds no reported capabilities", async () => {
    await show("providers", "Codex", ["codex"]);
    const table = await screen.findByRole("table", { name: "Models for Codex" });
    const astra = rowOf(table, "gpt-6-astra");
    expect(contextCell(astra)).toHaveTextContent("Unknown");
    expect(contextCell(astra)).toHaveTextContent("Not reported");
    expect(astra.textContent).not.toContain("1,048,576");
    // Existing Input modalities and the existing 'Tools not reported' sub-line stay unchanged.
    expect(inputCell(astra)).toHaveTextContent("Text, Image");
    expect(inputCell(astra)).toHaveTextContent("Tools not reported");
    expect(inputCell(astra)).toHaveAttribute("data-tools-state", "not-reported");
  });

  it.each<[string, ModelOption[], string, RegExp]>([
    ["Effort", [{ id: "effort", label: "Effort", values: [{ id: "medium", label: "Medium", default: true }] }], "Default effort Medium", /Default effort\s+Effort/i],
    ["Variant", [{ id: "effort", label: "Variant", values: [{ id: "balanced", label: "balanced", default: true }] }], "Default variant balanced", /Default effort/i],
    ["Thinking", [{ id: "effort", label: "Thinking", values: [{ id: "off", label: "Off", default: true }] }], "Default thinking Off", /Default effort/i],
    ["Unavailable", [], "Default effort —", /Default effort\s+(Effort|Variant|Thinking)/i],
  ])("renders %s default option summary without repeating or mislabeling the option name (UX-163)", async (_kind, options, expected, forbidden) => {
    const engine = mockEngines.find((entry) => entry.id === "codex")!;
    useModelStore.setState({
      byEngine: {
        codex: {
          engine: "codex",
          source: "engine",
          favorites: [],
          error: null,
          checked_at: "2026-04-12T10:00:00Z",
          models: [{ id: "m1", label: "Model One", description: null, is_default: true, custom: false, options }],
        },
      },
    });
    const { container } = render(
      <ModelsArea engine={engine} engines={[engine]} instances={[]} matrix={null} onOpenConnections={() => undefined} onOpenBehavior={() => undefined} />,
    );
    await screen.findByRole("table", { name: "Models for Codex" });
    const summary = container.querySelector(".pw-summary") as HTMLElement;
    expect(summary).toHaveTextContent(expected);
    expect(summary.textContent).not.toMatch(forbidden);
  });
});
