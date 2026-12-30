import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../../api/client";
import type { EngineModels, EngineStatus } from "../../../../api/types";
import { useModelStore } from "../../../../product/state/modelStore";
import { installMockFetch } from "../../../../test-support";
import { ModelPickerTrigger } from "./ModelPicker";

const engines = [
  { id: "codex", name: "Codex", installed: true, capabilities: { managed: true } },
  { id: "orbyn-harness", name: "Orbyn Harness", installed: true, capabilities: { managed: true } },
  { id: "claude", name: "Claude Code", installed: true, capabilities: { managed: true } },
] as EngineStatus[];

const emptyCatalog = (engine: string, models: EngineModels["models"]): EngineModels => ({
  favorites: [],
  engine,
  source: "engine",
  checked_at: "fixture",
  error: null,
  fallback: false,
  models,
  options: [],
  agents: [],
  output_styles: [],
});

const codexWithAtlas = emptyCatalog("codex", [
  { id: "gpt-5.4", label: "GPT-5.4", description: null, is_default: true, custom: false, options: [] },
  { id: "atlas", label: "atlas", description: null, is_default: false, custom: false, options: [] },
]);

const claudeWithAtlas = emptyCatalog("claude", [
  { id: "claude-sonnet", label: "Claude Sonnet", description: null, is_default: true, custom: false, options: [] },
  { id: "atlas", label: "atlas", description: null, is_default: false, custom: false, options: [] },
]);

const longProfileId = "local-rd:very-long-model-identifier-for-extended-context-and-reasoning-2026";
const harnessModels: EngineModels["models"] = [
  { id: "east:atlas", label: "East · atlas", description: null, is_default: false, custom: false, supports_tools: true, options: [] },
  { id: "west:atlas", label: "West · atlas", description: null, is_default: false, custom: false, supports_tools: true, options: [] },
  { id: "lab:local-one", label: "Lab · local-one", description: null, is_default: false, custom: false, supports_tools: true, options: [] },
  {
    id: longProfileId,
    label: "Local research and development endpoint · very-long-model-identifier-for-extended-context-and-reasoning-2026",
    description: null,
    is_default: false,
    custom: false,
    supports_tools: true,
    options: [],
  },
];
const harnessCatalog = emptyCatalog("orbyn-harness", harnessModels);

describe("ModelPicker async selected model reveal (UX-579)", () => {
  const originalScrollIntoView = HTMLElement.prototype.scrollIntoView;
  let scrollIntoView: ReturnType<typeof vi.fn>;

  beforeEach(() => {
    installMockFetch();
    scrollIntoView = vi.fn();
    HTMLElement.prototype.scrollIntoView = scrollIntoView as unknown as typeof HTMLElement.prototype.scrollIntoView;
    vi.spyOn(api, "models").mockImplementation(() => new Promise(() => {}));
  });

  afterEach(() => {
    HTMLElement.prototype.scrollIntoView = originalScrollIntoView;
    vi.restoreAllMocks();
  });

  it("reveals the selected row once on warm catalog open without stealing focus, and repeats cleanly on reopen", async () => {
    useModelStore.setState({ byEngine: { codex: codexWithAtlas, "orbyn-harness": harnessCatalog, claude: claudeWithAtlas }, loading: {}, errors: {} });
    const user = userEvent.setup();
    render(<ModelPickerTrigger engines={engines} selected={{ engine: "orbyn-harness", model: "west:atlas" }} onPick={() => undefined} />);

    await user.click(screen.getByRole("button", { name: /atlas/i }));
    const picker = await screen.findByRole("dialog", { name: "Choose a model" });
    const search = within(picker).getByRole("combobox", { name: "Search models" });
    const westOpt = within(picker).getByRole("option", { name: /atlas.*West/i });

    expect(westOpt).toHaveAttribute("aria-selected", "true");
    expect(search).toHaveFocus();
    expect(scrollIntoView).toHaveBeenCalledTimes(1);
    expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest" });
    expect(scrollIntoView.mock.instances[0]).toBe(westOpt);

    await user.keyboard("{Escape}");
    scrollIntoView.mockClear();
    await user.click(screen.getByRole("button", { name: /atlas/i }));
    const reopened = await screen.findByRole("dialog", { name: "Choose a model" });
    expect(scrollIntoView).toHaveBeenCalledTimes(1);
    expect(scrollIntoView.mock.instances[0]).toBe(within(reopened).getByRole("option", { name: /atlas.*West/i }));
  });

  it("reveals the selected model when a cold catalog arrives late, without re-scrolling on later updates", async () => {
    useModelStore.setState({ byEngine: {}, loading: { "orbyn-harness": true }, errors: {} });
    const user = userEvent.setup();
    render(<ModelPickerTrigger engines={[engines[1]!]} selected={{ engine: "orbyn-harness", model: "lab:local-one" }} onPick={() => undefined} />);

    await user.click(screen.getByRole("button", { name: /lab:local-one/i }));
    const picker = await screen.findByRole("dialog", { name: "Choose a model" });
    const search = within(picker).getByRole("combobox", { name: "Search models" });
    expect(within(picker).getByRole("status")).toHaveTextContent("Loading models…");
    expect(scrollIntoView).not.toHaveBeenCalled();

    act(() => {
      useModelStore.setState({ byEngine: { "orbyn-harness": harnessCatalog }, loading: { "orbyn-harness": false }, errors: {} });
    });

    const labOpt = within(picker).getByRole("option", { name: /local-one.*Lab/i });
    expect(labOpt).toHaveAttribute("aria-selected", "true");
    expect(search).toHaveFocus();
    expect(scrollIntoView).toHaveBeenCalledTimes(1);
    expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest" });
    expect(scrollIntoView.mock.instances[0]).toBe(labOpt);

    scrollIntoView.mockClear();
    act(() => {
      useModelStore.setState({
        byEngine: {
          "orbyn-harness": emptyCatalog("orbyn-harness", [
            ...harnessModels,
            { id: "extra:model", label: "Extra · model", description: null, is_default: false, custom: false, options: [] },
          ]),
        },
        loading: { "orbyn-harness": false },
        errors: {},
      });
    });
    expect(scrollIntoView).not.toHaveBeenCalled();
  });

  it("handles out-of-order provider arrival and duplicate model names across providers/profiles and long profiles", async () => {
    useModelStore.setState({ byEngine: { codex: codexWithAtlas }, loading: { "orbyn-harness": true, claude: true }, errors: {} });
    const user = userEvent.setup();
    const view = render(<ModelPickerTrigger engines={engines} selected={{ engine: "orbyn-harness", model: "west:atlas" }} onPick={() => undefined} />);

    await user.click(screen.getByRole("button", { name: /west:atlas/i }));
    const picker = await screen.findByRole("dialog", { name: "Choose a model" });
    expect(within(picker).getByRole("option", { name: /^atlas$/i })).toHaveAttribute("aria-selected", "false");
    expect(scrollIntoView).not.toHaveBeenCalled();

    act(() => {
      useModelStore.setState((state) => ({
        byEngine: { ...state.byEngine, "orbyn-harness": emptyCatalog("orbyn-harness", [harnessModels[0]!]) },
        loading: { "orbyn-harness": true, claude: true },
      }));
    });
    expect(within(picker).getByRole("option", { name: /atlas.*East/i })).toHaveAttribute("aria-selected", "false");
    expect(scrollIntoView).not.toHaveBeenCalled();

    act(() => {
      useModelStore.setState((state) => ({
        byEngine: { ...state.byEngine, "orbyn-harness": harnessCatalog },
        loading: { "orbyn-harness": false, claude: true },
      }));
    });
    const westOpt = within(picker).getByRole("option", { name: /atlas.*West/i });
    expect(westOpt).toHaveAttribute("aria-selected", "true");
    expect(scrollIntoView).toHaveBeenCalledTimes(1);
    expect(scrollIntoView.mock.instances[0]).toBe(westOpt);

    scrollIntoView.mockClear();
    act(() => {
      useModelStore.setState((state) => ({
        byEngine: { ...state.byEngine, claude: claudeWithAtlas },
        loading: { "orbyn-harness": false, claude: false },
      }));
    });
    expect(scrollIntoView).not.toHaveBeenCalled();

    // Long profile selection also resolves and reveals its exact row on open.
    view.unmount();
    scrollIntoView.mockClear();
    render(<ModelPickerTrigger engines={engines} selected={{ engine: "orbyn-harness", model: longProfileId }} onPick={() => undefined} />);
    await user.click(screen.getByRole("button", { name: /very-long-model-identifier/i }));
    const longPicker = await screen.findByRole("dialog", { name: "Choose a model" });
    const longOpt = within(longPicker).getByRole("option", { name: /very-long-model-identifier.*Local research/i });
    expect(longOpt).toHaveAttribute("aria-selected", "true");
    expect(scrollIntoView).toHaveBeenCalledTimes(1);
    expect(scrollIntoView.mock.instances[0]).toBe(longOpt);
  });

  it("suppresses automatic reveal after user keyboard navigation, manual scroll, or search input", async () => {
    const user = userEvent.setup();

    // 1) Keyboard navigation
    useModelStore.setState({ byEngine: { codex: codexWithAtlas }, loading: { "orbyn-harness": true }, errors: {} });
    const navView = render(
      <ModelPickerTrigger engines={[engines[0]!, engines[1]!]} selected={{ engine: "orbyn-harness", model: "west:atlas" }} onPick={() => undefined} />,
    );
    await user.click(screen.getByRole("button", { name: /west:atlas/i }));
    let picker = await screen.findByRole("dialog", { name: "Choose a model" });
    const search = within(picker).getByRole("combobox", { name: "Search models" });
    const codexDefault = within(picker).getByRole("option", { name: /GPT-5\.4/i });
    await user.keyboard("{ArrowDown}");
    expect(search).toHaveAttribute("aria-activedescendant", codexDefault.id);
    scrollIntoView.mockClear();
    act(() => {
      useModelStore.setState((state) => ({ byEngine: { ...state.byEngine, "orbyn-harness": harnessCatalog }, loading: { "orbyn-harness": false } }));
    });
    expect(scrollIntoView.mock.instances).not.toContain(within(picker).getByRole("option", { name: /atlas.*West/i }));
    expect(search).toHaveAttribute("aria-activedescendant", codexDefault.id);
    navView.unmount();

    // 2) Manual scroll
    scrollIntoView.mockClear();
    useModelStore.setState({ byEngine: { codex: codexWithAtlas }, loading: { "orbyn-harness": true }, errors: {} });
    const scrollView = render(
      <ModelPickerTrigger engines={[engines[0]!, engines[1]!]} selected={{ engine: "orbyn-harness", model: "west:atlas" }} onPick={() => undefined} />,
    );
    await user.click(screen.getByRole("button", { name: /west:atlas/i }));
    picker = await screen.findByRole("dialog", { name: "Choose a model" });
    fireEvent.scroll(within(picker).getByRole("listbox", { name: "Models" }));
    expect(scrollIntoView).not.toHaveBeenCalled();
    act(() => {
      useModelStore.setState((state) => ({ byEngine: { ...state.byEngine, "orbyn-harness": harnessCatalog }, loading: { "orbyn-harness": false } }));
    });
    expect(scrollIntoView.mock.instances).not.toContain(within(picker).getByRole("option", { name: /atlas.*West/i }));
    scrollView.unmount();

    // 3) Search input (even after clearing)
    scrollIntoView.mockClear();
    useModelStore.setState({ byEngine: { codex: codexWithAtlas }, loading: { "orbyn-harness": true }, errors: {} });
    render(<ModelPickerTrigger engines={[engines[0]!, engines[1]!]} selected={{ engine: "orbyn-harness", model: "west:atlas" }} onPick={() => undefined} />);
    await user.click(screen.getByRole("button", { name: /west:atlas/i }));
    picker = await screen.findByRole("dialog", { name: "Choose a model" });
    const searchInput = within(picker).getByRole("combobox", { name: "Search models" });
    await user.type(searchInput, "atlas");
    await user.clear(searchInput);
    scrollIntoView.mockClear();
    act(() => {
      useModelStore.setState((state) => ({ byEngine: { ...state.byEngine, "orbyn-harness": harnessCatalog }, loading: { "orbyn-harness": false } }));
    });
    expect(scrollIntoView.mock.instances).not.toContain(within(picker).getByRole("option", { name: /atlas.*West/i }));
  });

  it("re-reveals a preloaded selected.engine when an earlier provider arrives above it, without poisoning userScrolled from scrollIntoView", async () => {
    scrollIntoView.mockImplementation(function (this: HTMLElement) {
      const listbox = this.closest('[role="listbox"]');
      if (listbox) {
        listbox.scrollTop += 120;
        fireEvent.scroll(listbox);
      }
    });
    useModelStore.setState({ byEngine: { "orbyn-harness": harnessCatalog }, loading: { codex: true, claude: true }, errors: {} });
    const user = userEvent.setup();
    render(<ModelPickerTrigger engines={engines} selected={{ engine: "orbyn-harness", model: "west:atlas" }} onPick={() => undefined} />);

    await user.click(screen.getByRole("button", { name: /atlas/i }));
    const picker = await screen.findByRole("dialog", { name: "Choose a model" });
    const westOpt = within(picker).getByRole("option", { name: /atlas.*West/i });
    expect(scrollIntoView).toHaveBeenCalledTimes(1);
    expect(scrollIntoView.mock.instances[0]).toBe(westOpt);

    // Earlier provider arrives above orbyn-harness (shifting selectedIndex 1 -> 3): re-reveals because scrollIntoView did not poison userScrolled.
    scrollIntoView.mockClear();
    act(() => {
      useModelStore.setState((state) => ({
        byEngine: { ...state.byEngine, codex: codexWithAtlas },
        loading: { codex: false, claude: true },
      }));
    });
    expect(scrollIntoView).toHaveBeenCalledTimes(1);
    expect(scrollIntoView.mock.instances[0]).toBe(within(picker).getByRole("option", { name: /atlas.*West/i }));

    // Provider arriving below orbyn-harness leaves selectedIndex unchanged -> no extra scroll.
    scrollIntoView.mockClear();
    act(() => {
      useModelStore.setState((state) => ({
        byEngine: { ...state.byEngine, claude: claudeWithAtlas },
        loading: { codex: false, claude: false },
      }));
    });
    expect(scrollIntoView).not.toHaveBeenCalled();

    // Real manual scroll suppresses any further index-shift re-reveal.
    fireEvent.scroll(within(picker).getByRole("listbox", { name: "Models" }));
    act(() => {
      useModelStore.setState((state) => ({
        byEngine: {
          ...state.byEngine,
          codex: emptyCatalog("codex", [
            ...codexWithAtlas.models,
            { id: "gpt-5.5", label: "GPT-5.5", description: null, is_default: false, custom: false, options: [] },
          ]),
        },
      }));
    });
    expect(scrollIntoView).not.toHaveBeenCalled();
  });

  it("suppresses reveal while closing during exit fadeout", async () => {
    useModelStore.setState({ byEngine: {}, loading: { "orbyn-harness": true }, errors: {} });
    const user = userEvent.setup();
    render(<ModelPickerTrigger engines={[engines[1]!]} selected={{ engine: "orbyn-harness", model: "west:atlas" }} onPick={() => undefined} />);

    await user.click(screen.getByRole("button", { name: /west:atlas/i }));
    await screen.findByRole("dialog", { name: "Choose a model" });
    await user.keyboard("{Escape}");

    act(() => {
      useModelStore.setState({ byEngine: { "orbyn-harness": harnessCatalog }, loading: { "orbyn-harness": false }, errors: {} });
    });
    expect(scrollIntoView).not.toHaveBeenCalled();
  });
});
