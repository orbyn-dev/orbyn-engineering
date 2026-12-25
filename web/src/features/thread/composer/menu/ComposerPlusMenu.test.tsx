import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../../api/client";
import type { EngineModels, EngineStatus, Thread } from "../../../../api/types";
import { runHandlers } from "../../../../product/shell/shortcuts";
import { useConnection } from "../../../../product/state/connection";
import { useModelStore } from "../../../../product/state/modelStore";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import * as counterexamples from "../../../crew/counterexamples/api";
import { Composer } from "../Composer";

const makeEngine = () =>
  ({
    id: "claude",
    name: "Claude",
    installed: true,
    capabilities: { managed: true, permission_modes: ["supervised", "auto_edits", "auto", "full_access"], approvals: true, skill_delivery: [] },
  }) as unknown as EngineStatus;

const makeThread = (patch: Partial<Thread> = {}): Thread =>
  ({
    id: "t1", project_id: "p1", title: "Composer menu", engine: "claude", model: "claude-opus", cwd: "/r",
    worktree: null, skill_profile: null, scratch: false, active_run: null, last_run_state: null, created_at: "", updated_at: "",
    lifecycle: { permission_mode: "supervised" }, ...patch,
  }) as unknown as Thread;

const catalog: EngineModels = {
  favorites: [], engine: "claude", source: "engine", checked_at: "fixture", error: null, fallback: false,
  models: [{ id: "claude-opus", label: "Claude Opus", description: null, is_default: true, custom: false, options: [{ id: "effort", label: "Effort", values: [{ id: "low", label: "Low", default: false }, { id: "medium", label: "Medium", default: true }, { id: "high", label: "High", default: false }] }] }],
  options: [], agents: [], output_styles: [],
};

beforeEach(() => {
  useUi.setState({ drafts: {}, stashes: {} });
  useConnection.setState({ crewPreview: false, remote: false });
  useWorkspace.setState({
    approvals: { data: [], error: null, loading: false },
    engines: { data: [makeEngine()], error: null, loading: false },
    threads: { t1: makeThread() },
    refreshThread: vi.fn(async () => undefined) as never,
  });
  useModelStore.setState({ byEngine: { claude: catalog }, loading: {}, errors: {} });
  vi.spyOn(api, "queue").mockResolvedValue([]);
  vi.spyOn(api, "models").mockResolvedValue(catalog);
  vi.spyOn(api, "thread").mockResolvedValue(makeThread());
});

afterEach(() => {
  useConnection.setState({ crewPreview: false, remote: false });
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("composer + menu", () => {
  it("keeps the composer one pill and opens the + menu with the existing controls", async () => {
    const user = userEvent.setup();
    useUi.setState({ stashes: { t1: [{ id: "s1", text: "Keep this", at: "" }, { id: "s2", text: "Check that", at: "" }] } });
    const { container } = render(<Composer thread={makeThread()} engine={makeEngine()} showContext />);
    expect(container.querySelector(".composer-pill")).not.toBeNull();
    expect(screen.queryByRole("button", { name: "Attach files" })).toBeNull();
    expect(screen.queryByRole("button", { name: /^Effort:/ })).toBeNull();
    expect(screen.queryByRole("button", { name: /^Profile(?:$|:)/ })).toBeNull();
    expect(screen.queryByText(/^(?:No profile|Profile)$/)).toBeNull();
    const plus = screen.getByRole("button", { name: "Composer actions" });
    expect(plus).toHaveAttribute("aria-expanded", "false");

    await user.click(plus);
    expect(plus).toHaveAttribute("aria-expanded", "true");
    const menu = screen.getByRole("menu", { name: "Composer actions" });
    expect(menu).toBeVisible();
    expect(within(menu).queryByRole("menuitem", { name: /^Profile(?:$|:)/ })).toBeNull();
    expect(within(menu).queryByText(/^(?:No profile|Profile)$/)).toBeNull();
    expect(screen.getByRole("menuitem", { name: "Attach files" })).toHaveFocus();
    expect(screen.getByRole("menuitem", { name: /^Model/ })).toHaveTextContent("Opus");
    expect(screen.getByRole("menuitem", { name: "Effort: Medium" })).toBeVisible();
    expect(screen.getByRole("menuitem", { name: "Permissions: Supervised" })).toBeVisible();
    expect(screen.queryByRole("group", { name: "Chief of Staff and reply scope" })).toBeNull();
    expect(container.querySelector(".composer-plus-chief")).toBeNull();
    expect(screen.getByRole("menuitem", { name: /Stashed prompts/ })).toHaveTextContent("2");
  });

  it("resolves catalog model aliases like claude-opus-5-5 to the human label and keeps Effort visible", async () => {
    const user = userEvent.setup();
    const aliasCatalog: EngineModels = {
      ...catalog,
      models: [
        {
          id: "opus",
          label: "Claude Opus",
          description: null,
          is_default: false,
          custom: false,
          options: [
            {
              id: "effort",
              label: "Effort",
              values: [
                { id: "low", label: "Low", default: false },
                { id: "medium", label: "Medium", default: true },
                { id: "high", label: "High", default: false },
              ],
            },
          ],
        },
      ],
    };
    useModelStore.setState({ byEngine: { claude: aliasCatalog }, loading: {}, errors: {} });
    vi.spyOn(api, "models").mockResolvedValue(aliasCatalog);
    const aliasThread = makeThread({ model: "claude-opus-5-5" });
    useWorkspace.setState({
      ...useWorkspace.getState(),
      threads: { t1: aliasThread },
    });

    render(<Composer thread={aliasThread} engine={makeEngine()} showContext />);
    await user.click(screen.getByRole("button", { name: "Composer actions" }));
    const modelItem = screen.getByRole("menuitem", { name: /^Model/ });
    expect(modelItem).toHaveTextContent("Opus");
    expect(modelItem).not.toHaveTextContent("opus-5-5");
    expect(screen.getByRole("menuitem", { name: "Effort: Medium" })).toBeVisible();
  });

  it("moves through the rows with arrows and closes on Escape or an outside click, returning focus to +", async () => {
    const user = userEvent.setup();
    render(<><Composer thread={makeThread()} engine={makeEngine()} showContext /><p>Outside the composer</p></>);
    const plus = screen.getByRole("button", { name: "Composer actions" });
    await user.click(plus);
    expect(screen.queryByRole("menuitem", { name: /^Point and Chat/ })).toBeNull();
    await user.keyboard("{ArrowDown}");
    expect(screen.getByRole("menuitem", { name: "Create a routine" })).toHaveFocus();
    await user.keyboard("{ArrowUp}");
    expect(screen.getByRole("menuitem", { name: "Attach files" })).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(plus).toHaveAttribute("aria-expanded", "false");
    expect(plus).toHaveFocus();

    await user.click(plus);
    await user.click(screen.getByText("Outside the composer"));
    await waitFor(() => expect(plus).toHaveAttribute("aria-expanded", "false"));
    await waitFor(() => expect(plus).toHaveFocus());
  });

  it.each(["pointer", "keyboard"])("dismisses the + menu when opening model, effort or permissions and returns focus to + with %s", async (input) => {
    const user = userEvent.setup();
    render(<Composer thread={makeThread()} engine={makeEngine()} showContext />);
    const plus = screen.getByRole("button", { name: "Composer actions" });

    await user.click(plus);
    await user.click(screen.getByRole("menuitem", { name: /^Model/ }));
    expect(await screen.findByRole("dialog", { name: "Choose a model" })).toBeVisible();
    expect(plus).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByRole("menu", { name: "Composer actions" })).toBeNull();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Choose a model" })).toBeNull());
    expect(plus).toHaveFocus();

    await user.click(plus);
    if (input === "pointer") await user.click(screen.getByRole("menuitem", { name: "Effort: Medium" }));
    else {
      screen.getByRole("menuitem", { name: "Effort: Medium" }).focus();
      await user.keyboard("{Enter}");
    }
    expect(await screen.findByRole("menu", { name: "Composer options" })).toBeVisible();
    expect(plus).toHaveAttribute("aria-expanded", "false");
    expect(screen.getByRole("menuitemradio", { name: /Medium/ })).toHaveFocus();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("menu", { name: "Composer options" })).toBeNull());
    expect(plus).toHaveFocus();

    await user.click(plus);
    if (input === "pointer") await user.click(screen.getByRole("menuitem", { name: "Permissions: Supervised" }));
    else {
      screen.getByRole("menuitem", { name: "Permissions: Supervised" }).focus();
      await user.keyboard("{Enter}");
    }
    expect(await screen.findByRole("menu", { name: "Composer options" })).toBeVisible();
    expect(plus).toHaveAttribute("aria-expanded", "false");
    const supervised = screen.getByRole("menuitemradio", { name: "Supervised" });
    expect(supervised).toHaveAttribute("aria-checked", "true");
    expect(supervised).toHaveFocus();
    await user.keyboard("{ArrowRight}");
    expect(screen.getByRole("menuitemradio", { name: "Auto-accept edits" })).toHaveFocus();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("menu", { name: "Composer options" })).toBeNull());
    expect(plus).toHaveFocus();
  });

  it("closes an open Model or Permissions sub-picker when clicking + instead of opening + on top", async () => {
    const user = userEvent.setup();
    render(<Composer thread={makeThread()} engine={makeEngine()} showContext />);
    const plus = screen.getByRole("button", { name: "Composer actions" });

    await user.click(plus);
    await user.click(screen.getByRole("menuitem", { name: /^Model/ }));
    expect(await screen.findByRole("dialog", { name: "Choose a model" })).toBeVisible();

    await user.click(plus);
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Choose a model" })).toBeNull());
    expect(plus).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByRole("menu", { name: "Composer actions" })).toBeNull();

    await user.click(plus);
    await user.click(screen.getByRole("menuitem", { name: "Permissions: Supervised" }));
    expect(await screen.findByRole("menu", { name: "Composer options" })).toBeVisible();

    await user.click(plus);
    await waitFor(() => expect(screen.queryByRole("menu", { name: "Composer options" })).toBeNull());
    expect(plus).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByRole("menu", { name: "Composer actions" })).toBeNull();
  });

  it.each(["locked", "missing lifecycle", "busy", "no effort", "empty effort"])("matches shortcut availability to the menu when %s", async (condition) => {
    const user = userEvent.setup();
    const engine = makeEngine();
    const thread = makeThread();
    if (condition === "locked") engine.capabilities.permission_modes = ["no_approvals"];
    if (condition === "missing lifecycle") delete thread.lifecycle;
    if (condition === "busy") thread.active_run = { id: "active", state: "running" } as Thread["active_run"];
    const noEffort = condition === "no effort" || condition === "empty effort";
    if (noEffort) {
      const options = condition === "empty effort" ? [{ id: "effort", label: "Effort", values: [] }] : [];
      const plain = { ...catalog, models: catalog.models.map((model) => ({ ...model, options })) };
      useModelStore.setState({ byEngine: { claude: plain } });
      vi.mocked(api.models).mockResolvedValue(plain);
    }
    render(<Composer thread={thread} engine={engine} showContext />);
    const plus = screen.getByRole("button", { name: "Composer actions" });
    await user.click(plus);
    if (!noEffort) expect(screen.getByRole("menuitem", { name: /^Permissions:/ })).toBeDisabled();
    if (noEffort) expect(screen.queryByRole("menuitem", { name: /^Effort:/ })).toBeNull();
    if (condition === "busy") expect(screen.getByRole("menuitem", { name: /^Effort:/ })).toBeDisabled();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(plus).toHaveFocus());
    act(() => {
      if (!noEffort) expect(runHandlers("composer.mode")).toBe(false);
      if (condition === "busy" || noEffort) expect(runHandlers("composer.effort")).toBe(false);
    });
    expect(screen.queryByRole("menu", { name: "Composer options" })).toBeNull();
    expect(plus).toHaveFocus();
  });

  it("attaches files from its row, closes the menu and returns focus to +", async () => {
    const user = userEvent.setup();
    const click = vi.spyOn(HTMLInputElement.prototype, "click").mockImplementation(() => {});
    render(<Composer thread={makeThread()} engine={makeEngine()} showContext />);
    const plus = screen.getByRole("button", { name: "Composer actions" });
    await user.click(plus);
    await user.click(screen.getByRole("menuitem", { name: "Attach files" }));
    expect(click).toHaveBeenCalledTimes(1);
    expect(plus).toHaveAttribute("aria-expanded", "false");
    expect(plus).toHaveFocus();
  });

  it("draws the Chief face and the Reply scope Team/Solo toggle when Crew preview is on", async () => {
    const user = userEvent.setup();
    const client = counterexamples.counterexamplesApi("p1");
    vi.spyOn(counterexamples, "counterexamplesApi").mockReturnValue({
      ...client,
      list: async () => ({ enabled: true, runner: { available: false }, scenarios: [], runs: [], findings: [], comparisons: [] }),
    });
    useConnection.setState({ crewPreview: true });
    render(<Composer thread={makeThread()} engine={makeEngine()} showContext />);
    await user.click(screen.getByRole("button", { name: "Composer actions" }));
    const chief = screen.getByRole("group", { name: "Chief of Staff and reply scope" });
    expect(within(chief).getByText("Reply scope")).toBeVisible();
    expect(within(chief).getByRole("tablist", { name: "Reply scope" })).toBeVisible();
    expect(within(chief).getAllByRole("tab").map((tab) => tab.textContent)).toEqual(["Team", "Solo"]);
    expect(screen.getByRole("menuitem", { name: "Explore consequences" })).toBeVisible();
    const action = screen.getByRole("menuitem", { name: "Counterexamples" });
    expect(action).toBeVisible();
    await user.click(action);
    const dialog = await screen.findByRole("dialog", { name: "Counterexamples" });
    expect(await within(dialog).findByText(/^No scenarios yet/)).toBeVisible();
    expect(counterexamples.counterexamplesApi).toHaveBeenCalledWith("p1");
  });

  it("places the + menu upward inside the composer width, with no sideways overflow at narrow widths, and hides trailing empty separators", () => {
    const css = readFileSync(join(process.cwd(), "src/features/thread/composer/composerBar.css"), "utf8");
    expect(css).toMatch(/\.composer-plus-menu\s*\{[^}]*position:\s*absolute;[^}]*left:\s*0;[^}]*bottom:\s*calc\(100% \+ 6px\);[^}]*width:\s*min\(296px, calc\(100% - 4px\)\);/s);
    expect(css).toMatch(/\.composer-plus-menu\[hidden\]\s*\{\s*display:\s*none;\s*\}/);
    expect(css).toMatch(/\.composer-plus-sep:last-child\s*\{\s*display:\s*none;\s*\}/);
    expect(css).toMatch(/@container \(max-width: 520px\)\s*\{\s*\.composer-plus-menu\s*\{\s*width:\s*min\(296px, calc\(100% - 8px\)\);\s*\}/s);
  });
});
