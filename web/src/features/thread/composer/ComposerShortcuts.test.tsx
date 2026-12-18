import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import "../../../app/routeScreens.test-support";
import { App } from "../../../app/App";
import { runHandlers } from "../../../product/shell/shortcuts";
import { installMockFetch } from "../../../test-support";
import { useModelStore } from "../../../product/state/modelStore";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";

/**
 * Parity row K41. Each test presses the real chord at the document and lets the shell's
 * dispatcher find the command, so a missing rule, a wrong `when` or a dead handler fails.
 * The default chords mirror crates/orbyn-core/src/settings/keybindings.rs; the effort step commands
 * have no default chord, so they are bound the way a person's keybindings file would.
 */
const DEFAULTS = [
  ["mod+shift+m", "modelPicker.toggle"],
  ["mod+shift+e", "composer.effort"],
  ["mod+shift+a", "composer.mode"],
  ["mod+shift+g", "composer.branch"],
  ["mod+shift+x", "composer.workspace"],
  ["mod+shift+l", "composer.previousWorktree"],
  ["mod+s", "composer.stash"],
  ["mod+alt+enter", "composer.sendAndNewThread"],
  ["alt+arrowup", "thread.editQueuedMessage"],
  ["mod+shift+y", "composer.increaseEffort"],
  ["mod+shift+u", "composer.decreaseEffort"],
].map(([key, command]) => ({ key, command, when: "!terminalFocus", remove: false }));

vi.setConfig({ testTimeout: 20_000 });

let mock: MockApi;
let keymapRequested = false;

beforeEach(() => {
  mock = installMockFetch();
  keymapRequested = false;
  const inner = globalThis.fetch;
  vi.stubGlobal("fetch", (input: string, init?: RequestInit) => {
    if (input === "/api/keybindings") {
      keymapRequested = true;
      return Promise.resolve(new Response(JSON.stringify({ path: "keybindings.json", rules: DEFAULTS, issues: [] })));
    }
    return inner(input, init);
  });
  window.matchMedia = ((query: string) => ({
    matches: query.includes("min-width"),
    media: query,
    addEventListener: () => undefined,
    removeEventListener: () => undefined,
  })) as unknown as typeof window.matchMedia;
  useUi.setState({ drafts: {}, stashes: {} });
});

const go = (hash: string) => {
  window.location.hash = hash;
};
const chord = (user: ReturnType<typeof userEvent.setup>, key: string, shift = true) =>
  user.keyboard(`{Control>}${shift ? "{Shift>}" : ""}${key}${shift ? "{/Shift}" : ""}{/Control}`);
const effortLabel = () => screen.getByRole("button", { name: /^Effort:/ }).getAttribute("aria-label");

const waitForKeymap = async () => {
  await waitFor(() => expect(keymapRequested).toBe(true));
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();
  });
};

async function openThread(id: string) {
  go(`#/threads/${id}`);
  render(<App />);
  const box = await screen.findByRole("textbox", { name: /^Message/ });
  await screen.findByRole("button", { name: /^Effort:/ });
  // The dispatcher needs the keymap, which loads asynchronously.
  await waitForKeymap();
  return box;
}

describe("composer menu shortcuts (K41)", () => {
  it("modelPicker.toggle opens the model picker", async () => {
    const user = userEvent.setup();
    await openThread("t-done");
    await chord(user, "m");
    expect(await screen.findByRole("dialog", { name: "Choose a model" })).toBeInTheDocument();
  });

  it("composer.effort opens the effort menu", async () => {
    const user = userEvent.setup();
    await openThread("t-done");
    await chord(user, "e");
    const menu = await screen.findByRole("menu", { name: "Composer options" });
    expect(within(menu).getByRole("menuitemradio", { name: /Medium/ })).toBeInTheDocument();
  });

  it("composer.mode opens the permission menu", async () => {
    const user = userEvent.setup();
    await openThread("t-done");
    await chord(user, "a");
    const menu = await screen.findByRole("menu", { name: "Composer options" });
    expect(within(menu).getByRole("menuitemradio", { name: /Supervised/ })).toBeInTheDocument();
  });

  it("composer.increaseEffort and decreaseEffort step and wrap at both ends", async () => {
    const user = userEvent.setup();
    await openThread("t-done");
    expect(effortLabel()).toContain("Effort: Medium");
    const press = async (key: string, shown: string) => {
      await chord(user, key);
      await waitFor(() => expect(effortLabel()).toContain(`Effort: ${shown}`));
    };
    await press("y", "High");
    await press("y", "Low"); // up from the top wraps to the bottom
    await press("u", "High"); // down from the bottom wraps to the top
    await press("u", "Medium");
    expect(mock.threads.find((t) => t.id === "t-done")?.effort).toBe("medium");
  });

  it("steps config:reasoning_effort via thread.options without mutating thread.effort", async () => {
    const user = userEvent.setup();
    const target = mock.threads.find((t) => t.id === "t-done")!;
    // A generic engine with no engine-level `effort` offer so this exercises the legacy
    // per-model `config:reasoning_effort` path (DeepSeek's dev fixture now carries an
    // engine-wide canonical `effort` option, which takes precedence over a model option).
    target.engine = "antigravity";
    target.model = "antigravity-model";
    target.effort = undefined;
    target.options = {};
    mock.setEngineModels("antigravity", [
      {
        id: "antigravity-model",
        label: "Antigravity Model",
        description: null,
        is_default: true,
        custom: false,
        options: [
          {
            id: "config:reasoning_effort",
            label: "Reasoning effort",
            values: [
              { id: "low", label: "Low", default: false },
              { id: "medium", label: "Medium", default: true },
              { id: "high", label: "High", default: false },
            ],
          },
        ],
      },
    ]);
    await openThread("t-done");
    expect(effortLabel()).toContain("Effort: Medium");
    await chord(user, "y");
    await waitFor(() => expect(effortLabel()).toContain("Effort: High"));
    const updated = mock.threads.find((t) => t.id === "t-done");
    expect(updated?.options?.["config:reasoning_effort"]).toBe("high");
    expect(updated?.effort).toBeUndefined();
  });

  it("steps an opaque ACP option on a generic ACP engine via thread.options without mutating thread.effort", async () => {
    const user = userEvent.setup();
    const target = mock.threads.find((t) => t.id === "t-done")!;
    target.engine = "cursor";
    target.model = "cursor-model";
    target.effort = undefined;
    target.options = {};
    // Earlier tests mount App, which preloads engine models and caches threads; refresh both so the
    // composer reads this edited mock thread and its custom catalog.
    useWorkspace.setState({ threads: {} });
    mock.setEngineModels("cursor", [
      {
        id: "cursor-model",
        label: "Cursor Model",
        description: null,
        is_default: true,
        custom: false,
        options: [
          {
            id: "config:reasoning_effort",
            label: "Reasoning effort",
            values: [
              { id: "low", label: "Low", default: false },
              { id: "medium", label: "Medium", default: true },
              { id: "high", label: "High", default: false },
            ],
          },
        ],
      },
    ]);
    await useModelStore.getState().reload("cursor");
    await openThread("t-done");
    expect(effortLabel()).toContain("Effort: Medium");
    await chord(user, "y");
    await waitFor(() => expect(effortLabel()).toContain("Effort: High"));
    const updated = mock.threads.find((t) => t.id === "t-done");
    expect(updated?.options?.["config:reasoning_effort"]).toBe("high");
    expect(updated?.effort).toBeUndefined();
  });

  it("steps DeepSeek's canonical effort into thread.effort without touching thread.options", async () => {
    const user = userEvent.setup();
    const target = mock.threads.find((t) => t.id === "t-done")!;
    // The default dev mock serves DeepSeek's session reasoning_effort as the canonical engine-wide
    // `effort` offer, so stepping it updates thread.effort, not an opaque thread option.
    target.engine = "deepseek";
    target.model = "deepseek-reasoner";
    target.effort = undefined;
    target.options = {};
    useWorkspace.setState({ threads: {} });
    // App preloads the default DeepSeek catalog; reload it so this thread resolves the engine-level
    // canonical effort offer.
    await useModelStore.getState().reload("deepseek");
    await openThread("t-done");
    expect(effortLabel()).toContain("Effort: Medium");
    await chord(user, "y");
    await waitFor(() => expect(effortLabel()).toContain("Effort: High"));
    const updated = mock.threads.find((t) => t.id === "t-done");
    expect(updated?.effort).toBe("high");
    expect(updated?.options ?? {}).toEqual({});
  });

  it("composer.focus puts the caret in the composer", async () => {
    const box = await openThread("t-done");
    box.blur();
    expect(box).not.toHaveFocus();
    act(() => void runHandlers("composer.focus"));
    expect(box).toHaveFocus();
  });

  it("keeps page shortcuts out of the focused side composer", async () => {
    const user = userEvent.setup();
    const main = await openThread("t-done");
    await user.type(main, "Unsent main draft");
    render(<div data-side-chat><form className="composer"><textarea aria-label="Side question" /></form></div>);
    const side = screen.getByRole("textbox", { name: "Side question" });
    await user.type(side, "Separate draft");
    await user.keyboard("{Control>}{Alt>}{Enter}{/Alt}{/Control}");
    await chord(user, "s", false);
    await user.keyboard("{Alt>}{ArrowUp}{/Alt}");
    await chord(user, "m");
    expect(main).toHaveValue("Unsent main draft");
    expect(side).toHaveValue("Separate draft");
    expect(useUi.getState().stashes["t-done"] ?? []).toEqual([]);
    expect(screen.queryByRole("dialog", { name: "Choose a model" })).toBeNull();
    expect(window.location.hash).toBe("#/threads/t-done");
  });

  it("composer.stash stashes the draft, then restores it", async () => {
    const user = userEvent.setup();
    const box = await openThread("t-done");
    await user.type(box, "keep this for later");
    await chord(user, "s", false);
    await waitFor(() => expect(box).toHaveValue(""));
    expect(useUi.getState().stashes["t-done"]?.map((entry) => entry.text)).toEqual(["keep this for later"]);
    await chord(user, "s", false);
    await waitFor(() => expect(box).toHaveValue("keep this for later"));
    expect(useUi.getState().stashes["t-done"] ?? []).toEqual([]);
  });

  it("composer.branch opens the branch switcher", async () => {
    const user = userEvent.setup();
    for (const thread of mock.threads) thread.active_run = null;
    go("#/threads/t-approval");
    render(<App />);
    // The key lives on the thread's header, so it works with the Details popover closed.
    await screen.findByRole("button", { name: "Thread menu" });
    await waitForKeymap();
    await chord(user, "g");
    const dialog = await screen.findByRole("dialog", { name: "Switch branch" });
    expect(within(dialog).getByRole("list", { name: "Branches" })).toBeInTheDocument();
  });

  it("the branch switcher follows the footerless design: Find a branch, a Current note and the switch hint", async () => {
    const user = userEvent.setup();
    for (const thread of mock.threads) thread.active_run = null;
    go("#/threads/t-approval");
    render(<App />);
    // The key lives on the thread's header, so it works with the Details popover closed.
    await screen.findByRole("button", { name: "Thread menu" });
    await waitForKeymap();
    await chord(user, "g");
    const dialog = await screen.findByRole("dialog", { name: "Switch branch" });
    expect(within(dialog).getByRole("textbox", { name: "Search branches" })).toHaveAttribute("placeholder", "Find a branch");
    expect(await within(dialog).findByText("Current")).toBeInTheDocument();
    expect(within(dialog).getByText("Pick a branch to switch.")).toBeInTheDocument();
    expect(within(dialog).getByRole("button", { name: "Close" })).toBeInTheDocument();
  });

  describe("on the draft", () => {
    const openDraft = async () => {
      go("#/");
      render(<App />);
      await screen.findByRole("heading", { name: /What should we build in/ });
      await screen.findByRole("button", { name: "Current checkout" });
      await waitForKeymap();
    };

    it("composer.workspace opens the checkout menu", async () => {
      const user = userEvent.setup();
      await openDraft();
      await chord(user, "x");
      const menu = await screen.findByRole("menu");
      expect(within(menu).getAllByRole("menuitem").length).toBeGreaterThan(0);
    });

    it("composer.previousWorktree reuses the latest worktree", async () => {
      const user = userEvent.setup();
      await openDraft();
      await chord(user, "l");
      expect(await screen.findByRole("button", { name: "This worktree" })).toBeInTheDocument();
    });
  });
});
