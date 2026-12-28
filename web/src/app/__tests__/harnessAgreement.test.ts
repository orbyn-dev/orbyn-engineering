import { readFileSync } from "node:fs";
import { afterEach, expect, it } from "vitest";
import type { EngineModels } from "../../api/types";
import { modelOptionsForProvider } from "../../features/crew/home/crewProfileModel";
import { offeredEfforts } from "../../features/crew/home/selection/crewSelection";
import { applyModelEdits } from "../../features/settings/harness/HarnessModelDetails";
import { harnessMediaError } from "../../features/thread/composer/attachments/harnessSend";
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
