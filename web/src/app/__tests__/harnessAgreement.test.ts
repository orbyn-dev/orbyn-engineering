import { readFileSync } from "node:fs";
import { act, renderHook } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import type { EngineModels } from "../../api/types";
import { threads } from "../../../mock/fixtures";
import { DEFAULT_CREW_ROLES, modelOptionsForProvider } from "../../features/crew/home/crewProfileModel";
import { saveTouchedSelections, selectionSaveBlock } from "../../features/crew/home/selection/crewSelectionActions";
import { offeredEfforts } from "../../features/crew/home/selection/crewSelection";
import { applyModelEdits } from "../../features/settings/harness/HarnessModelDetails";
import { harnessMediaError } from "../../features/thread/composer/attachments/harnessSend";
import { useThreadSettings } from "../../features/thread/composer/chips/useThreadSettings";
import { useWorkspace } from "../../product/state/workspace";
import { useUi } from "../../product/state/ui";
import { composerModel } from "../../features/thread/composer/view/useComposerControls";
import { useModelStore } from "../../product/state/modelStore";

const engine = "orbyn-harness";
interface Scenario {
  profile: string;
  id: string;
  effort: string;
  image: boolean;
  tools: boolean;
  context: number;
  output: number;
}
const cases: Scenario[] = JSON.parse(readFileSync(
  "../crates/orbyn-core/src/agents/driver/harness/native_driver/catalog_probe_tests/agreement.json", "utf8",
));
// Fixture at the EngineModels boundary. Service transport checks belong to Core conformance.
const catalog: EngineModels = {
  engine, source: "engine", checked_at: "fixture", favorites: [], fallback: false, error: null,
  models: cases.map(({ profile, id, effort, image, context }) => ({
    id: profile + ":" + id, label: profile + " · " + id, description: profile,
    is_default: profile === "west", custom: false, supports_tools: false,
    context_window: BigInt(context), input_modalities: image ? ["text", "image"] : ["text"],
    options: [{ id: "effort", label: "Effort", values: [
      { id: "default", label: "Default", default: false },
      { id: effort, label: effort, default: true },
    ] }],
  })),
};

const initial = useModelStore.getState();
afterEach(() => useModelStore.setState(initial, true));

it.each(cases)("agrees on $profile / $id across Settings, composer and Crew", ({ profile, id, effort, image, tools, context, output }) => {
  const siblings = cases.filter((row) => row.profile === profile);
  const settings = applyModelEdits(siblings.map((row) => row.id), {}, new Map(siblings.map((row) => [row.id, {
    context_window: String(row.context), max_input_tokens: String(row.context / 2), max_output_tokens: String(row.output),
    input_modalities: row.image ? ["text", "image"] : ["text"], supports_tools: String(row.tools),
    effort_levels: [row.effort], preferred_effort: row.effort,
  }])), {
    endpoint_url: "https://" + profile + ".invalid/v1", protocol: "open_ai_chat_completions",
    auth_mode: "bearer_key", url_mode: "base_url", explicit_local_trust: false,
  });
  const saved = settings[id]!;
  expect(saved.preferred_effort, "Settings preference").toBe(effort);
  expect(saved.overrides, "Settings limits").toMatchObject({
    context_window: context, max_input_tokens: context / 2, max_output_tokens: output, supports_tools: tools,
  });
  const model = profile + ":" + id;
  const byEngine = { [engine]: catalog };
  useModelStore.setState({ byEngine, loading: {}, errors: {} });
  const selected = composerModel(catalog, null, model);
  expect(selected?.id, "Inherited composer model").toBe(model);
  expect(selected?.context_window, "Composer context").toBe(BigInt(context));
  expect(selected?.supports_tools, "Declarations alone cannot verify tools").toBe(false);
  expect(selected?.input_modalities, "Composer inputs").toEqual(saved.overrides?.input_modalities);
  expect(selected?.options[0]?.values.find((v) => v.default)?.id, "Composer effort").toBe(saved.preferred_effort);
  expect(modelOptionsForProvider(undefined, catalog.models).filter((o) => o.value === model), "Crew picker").toHaveLength(1);
  expect(offeredEfforts("Orbyn Harness", model, byEngine)?.map((o) => o.id), "Crew efforts").toEqual(["default", effort]);
  const file = new File(["image"], "sample.png", { type: "image/png" });
  const error = harnessMediaError({ engine, model: null }, [{ file }], false, model);
  if (image) expect(error).toBeNull();
  else expect(error).toMatch(/draft is kept/);
});

// Compare the serialized browser writes against the same rows the offline
// native-driver recorder uses. No engine or network service is involved.
it.each(cases)("records picker and Crew requests for $profile / $id", async ({ profile, id, effort }) => {
  const model = profile + ":" + id;
  const byEngine = { [engine]: catalog };
  const initialThread = { ...threads()[0]!, engine, model: null, effort: undefined, options: {} };
  let saved = initialThread;
  const workspace = useWorkspace.getState();
  const ui = useUi.getState();
  const writes: { method: string; path: string; body: unknown }[] = [];
  vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
    const path = new URL(url, "https://local.invalid").pathname;
    const body = JSON.parse(String(init.body));
    writes.push({ method: init.method!, path, body });
    if (init.method !== "PATCH") return Response.json({});
    saved = { ...saved, ...body };
    return Response.json(saved);
  });
  try {
    useWorkspace.setState({ threads: { [initialThread.id]: initialThread } });
    useModelStore.setState({ byEngine, loading: {}, errors: {} });
    const report = vi.fn();
    const selected = composerModel(catalog, model, null)!;
    const picker = renderHook(() => useThreadSettings(useWorkspace.getState().threads[initialThread.id]!, report));
    await act(async () => picker.result.current.pickModel({ engine, model: selected.id }));
    picker.rerender();
    await act(async () => picker.result.current.setEffort(effort));
    picker.unmount();
    expect(report.mock.calls.every(([error]) => error === null)).toBe(true);
    expect(saved).toMatchObject({ model, effort });
    const option = modelOptionsForProvider(undefined, catalog.models).find((entry) => entry.value === model)!;
    const role = { ...DEFAULT_CREW_ROLES[0]!, provider: "Orbyn Harness", model: option.value };
    const state = { views: {}, efforts: { [role.id]: effort }, touched: { [role.id]: true } };
    expect(selectionSaveBlock([role], state, byEngine, () => catalog.models)).toBeNull();
    await saveTouchedSelections("project", [role], state, byEngine);
    const path = "/api/threads/" + initialThread.id;
    expect(writes).toEqual([
      { method: "PATCH", path, body: { model, effort: "" } },
      { method: "PATCH", path, body: { effort } },
      { method: "PUT", path: "/api/crew/projects/project/bots/" + role.id + "/selection",
        body: { selection: { version: 2, provider: engine, model, effort: { id: effort, label: expect.any(String) }, options: {} } } },
    ]);
  } finally {
    vi.unstubAllGlobals();
    useWorkspace.setState(workspace, true);
    useUi.setState(ui, true);
  }
});
