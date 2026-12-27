import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { EngineModels, EngineStatus } from "../../../../api/types";
import { composerModel } from "../view/useComposerControls";
import { harnessMediaError } from "../attachments/harnessSend";
import { resolveModel, useModelStore } from "../../../../product/state/modelStore";
import { installMockFetch } from "../../../../test-support";
import { ModelPickerTrigger } from "./ModelPicker";

const engines = [
  { id: "codex", name: "Codex", installed: true, capabilities: { managed: true } },
  { id: "orbyn-harness", name: "Orbyn Harness", installed: true, capabilities: { managed: true } },
] as EngineStatus[];

const codexCatalog: EngineModels = {
  favorites: [],
  engine: "codex",
  source: "engine",
  checked_at: "fixture",
  error: null,
  fallback: false,
  models: [{ id: "gpt-5.4", label: "GPT-5.4", description: null, is_default: true, custom: false, options: [] }],
  options: [],
  agents: [],
  output_styles: [],
};

const harnessCatalog: EngineModels = {
  favorites: [],
  engine: "orbyn-harness",
  source: "engine",
  checked_at: "fixture",
  error: null,
  fallback: false,
  models: [
    {
      id: "anthropic:claude-sonnet-4-6",
      label: "Anthropic · claude-sonnet-4-6",
      description: "Coding tools verified",
      is_default: true,
      custom: false,
      options: [],
    },
    {
      id: "deepseek:deepseek-reasoner",
      label: "DeepSeek · deepseek-reasoner",
      description: "Chat only",
      is_default: false,
      custom: false,
      options: [],
    },
  ],
  options: [],
  agents: [],
  output_styles: [],
};

let mock: ReturnType<typeof installMockFetch>;

const seedModels = (byEngine: Record<string, EngineModels>) => {
  for (const [id, models] of Object.entries(byEngine)) mock.setEngineModels(id, models);
  useModelStore.setState({ byEngine, loading: {}, errors: {} });
};

beforeEach(() => {
  mock = installMockFetch();
});

describe("ModelPicker Orbyn Harness grouping", () => {
  it("groups enabled harness models under Orbyn Harness with per-profile logos and clean badges", async () => {
    seedModels({ codex: codexCatalog, "orbyn-harness": harnessCatalog });
    const onPick = vi.fn();
    const user = userEvent.setup();

    render(
      <ModelPickerTrigger
        engines={engines}
        selected={{ engine: "orbyn-harness", model: "anthropic:claude-sonnet-4-6" }}
        onPick={onPick}
      />,
    );

    const trigger = screen.getByRole("button", { name: /claude-sonnet-4-6/i });
    expect(trigger.querySelector('svg.provider-logo[data-provider="claude"]')).not.toBeNull();

    await user.click(trigger);
    const picker = await screen.findByRole("dialog", { name: "Choose a model" });
    expect(within(picker).getByRole("button", { name: "Orbyn Harness" })).toBeInTheDocument();
    const listbox = within(picker).getByRole("listbox", { name: "Models" });
    expect(within(listbox).getByText("Orbyn Harness")).toBeInTheDocument();
    expect(within(picker).queryByText("orbyn-harness")).not.toBeInTheDocument();

    const claudeOpt = within(picker).getByRole("option", { name: /claude-sonnet-4-6/i });
    const deepseekOpt = within(picker).getByRole("option", { name: /deepseek-reasoner/i });
    expect(claudeOpt.querySelector('svg.provider-logo[data-provider="claude"]')).not.toBeNull();
    expect(deepseekOpt.querySelector('svg.provider-logo[data-provider="deepseek"]')).not.toBeNull();
    expect(within(claudeOpt).getByText("Anthropic")).toBeInTheDocument();
    expect(within(deepseekOpt).getByText("DeepSeek")).toBeInTheDocument();

    await user.click(deepseekOpt);
    expect(onPick).toHaveBeenCalledWith({ engine: "orbyn-harness", model: "deepseek:deepseek-reasoner" });
  });

  it("shows a calm Set up API key link to #/settings/harness when no harness profiles are connected", async () => {
    seedModels({
      codex: codexCatalog,
      "orbyn-harness": { ...harnessCatalog, models: [] },
    });
    const user = userEvent.setup();

    render(
      <ModelPickerTrigger
        engines={engines}
        selected={{ engine: "codex", model: "gpt-5.4" }}
        onPick={() => undefined}
      />,
    );

    await user.click(screen.getByRole("button", { name: "GPT-5.4" }));
    const picker = await screen.findByRole("dialog", { name: "Choose a model" });
    const link = within(picker).getByRole("link", { name: "Set up API key" });
    expect(link).toHaveAttribute("href", "#/settings/harness");
  });

  it("does not show Set up API key when harness model loading fails or is still loading", async () => {
    seedModels({
      codex: codexCatalog,
      "orbyn-harness": { ...harnessCatalog, models: [], error: "Harness backend unreachable" },
    });
    const user = userEvent.setup();

    render(
      <ModelPickerTrigger
        engines={engines}
        selected={{ engine: "codex", model: "gpt-5.4" }}
        onPick={() => undefined}
      />,
    );

    await user.click(screen.getByRole("button", { name: "GPT-5.4" }));
    const picker = await screen.findByRole("dialog", { name: "Choose a model" });
    await user.click(within(picker).getByRole("button", { name: "Orbyn Harness" }));
    expect(within(picker).queryByRole("link", { name: "Set up API key" })).not.toBeInTheDocument();
    expect(within(picker).getByText("Harness backend unreachable")).toBeInTheDocument();

    act(() => {
      useModelStore.setState({
        byEngine: { codex: codexCatalog },
        loading: { "orbyn-harness": true },
        errors: {},
      });
    });
    expect(within(picker).queryByRole("link", { name: "Set up API key" })).not.toBeInTheDocument();
  });

  it("wraps provider filter chips without horizontal overflow or fade clipping and formats capability labels", async () => {
    const pickerCss = readFileSync(join(process.cwd(), "src/styles/model-picker.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
    const chipsRule = /\.model-chips\s*\{([^}]*)\}/.exec(pickerCss)?.[1] ?? "";
    expect(chipsRule).toMatch(/flex-wrap:\s*wrap;/);
    expect(chipsRule).toMatch(/max-height:\s*min\(104px,\s*22dvh\);/);
    expect(chipsRule).toMatch(/overflow-y:\s*auto;/);
    expect(chipsRule).not.toMatch(/overflow-x:\s*auto;/);
    expect(chipsRule).not.toMatch(/white-space:\s*nowrap;/);
    expect(pickerCss).not.toContain(".model-chips-row[data-more]::after");
    const listRule = /\.model-list\s*\{([^}]*)\}/.exec(pickerCss)?.[1] ?? "";
    expect(listRule).toMatch(/flex:\s*1 1 240px;/);
    expect(listRule).toMatch(/min-height:\s*0;/);
    expect(pickerCss).toMatch(/\.composer-control > \.provider-logo,\s*\.composer-control > svg\s*\{\s*flex:\s*none;/s);

    seedModels({
      codex: codexCatalog,
      "orbyn-harness": {
        ...harnessCatalog,
        models: [
          {
            ...harnessCatalog.models[0]!,
            options: [{ id: "config:reasoning_effort", label: "reasoning_effort", values: [{ id: "high", label: "High", default: true }] }],
          },
        ],
      },
    });
    const user = userEvent.setup();
    render(<ModelPickerTrigger engines={engines} selected={{ engine: "codex", model: "gpt-5.4" }} onPick={() => undefined} />);
    await user.click(screen.getByRole("button", { name: "GPT-5.4" }));
    const picker = await screen.findByRole("dialog", { name: "Choose a model" });
    const harnessOpt = within(picker).getByRole("option", { name: /claude-sonnet-4-6/i });
    expect(harnessOpt.querySelector(".model-option-tag")).toHaveTextContent("Reasoning effort");
    expect(harnessOpt.textContent).not.toContain("reasoning_effort");
  });
});

it("checks the exact account and model before sending media, including a refresh after editing", async () => {
  const engine = harnessCatalog.engine;
  const thread = { engine, model: "one:vendor/Flash" };
  const image = [{ file: new File(["image"], "shot.png", { type: "image/png" }) }];
  const text = { ...harnessCatalog.models[0]!, id: thread.model, input_modalities: ["text"] };
  const vision = { ...text, id: "two:vendor/Flash", input_modalities: ["text", "image"] };
  const initial = { ...harnessCatalog, models: [text, vision] };
  seedModels({ [engine]: initial });
  expect(harnessMediaError(thread, image, false)).toMatch(/remove the images/);
  expect(harnessMediaError({ engine, model: vision.id }, image, false)).toBeNull();
  expect(resolveModel(initial, "two:vendor/flash")).toBeNull();
  expect(harnessMediaError(thread, [], false)).toBeNull();
  mock.setEngineModels(engine, { ...initial, models: [{ ...vision, id: thread.model }] });
  const reload = useModelStore.getState().reload(engine);
  expect(harnessMediaError(thread, image, false)).toMatch(/Refresh/);
  await reload;
  expect(harnessMediaError(thread, image, false)).toBeNull();
  expect(harnessMediaError(thread, [], true)).toMatch(/attached files/);
});

it("checks the resolved inherited profile and stored sizes, including per-image base64 padding", () => {
  const engine = harnessCatalog.engine;
  const thread = { engine, model: null };
  const id = "project:vision";
  const global = { ...harnessCatalog.models[0]!, input_modalities: ["text"] };
  seedModels({ [engine]: { ...harnessCatalog, models: [global, { ...global, id, is_default: false, input_modalities: ["text", "image"] }] } });
  const mib = 1024 * 1024;
  const image = (size: number, mime = "image/jpeg") => ({
    file: new File(["original"], "original.heic", { type: "image/heic" }), stored: { mime, size },
  });
  const check = (...files: ReturnType<typeof image>[]) => harnessMediaError(thread, files, false, id);
  expect(harnessMediaError(thread, [image(1)], false)).toMatch(/Select/);
  expect(harnessMediaError({ engine, model: global.id }, [image(1)], false, id)).toMatch(/remove/);
  expect(check(image(1, "image/gif"))).toMatch(/PNG/);
  expect(check(image(0))).toMatch(/nonempty/);
  expect(check(image(10 * mib))).toBeNull();
  expect(check(image(10 * mib + 1))).toMatch(/10 MiB/);
  expect(check(image(9 * mib, "image/png"), image(6 * mib, "image/webp"))).toBeNull();
  expect(check(image(9 * mib - 1), image(6 * mib + 1))).toMatch(/combined/);
  expect(check(...Array(4).fill(image(1)))).toBeNull();
  expect(check(...Array(5).fill(image(1)))).toMatch(/four/);
});

it("does not borrow global effort while the project model is unresolved", () => {
  const [global, project] = harnessCatalog.models;
  expect(composerModel(harnessCatalog, null, null)).toBeNull();
  expect(composerModel(harnessCatalog, null, "missing:id")).toBeNull();
  expect(composerModel(harnessCatalog, null, project!.id)).toBe(project);
  expect(composerModel(harnessCatalog, global!.id, project!.id)).toBe(global);
});
