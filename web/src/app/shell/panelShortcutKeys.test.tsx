import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent, { type UserEvent } from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { KeybindingRule } from "../../api/types";
import { useUi } from "../../product/state/ui";
import { installMockFetch, setViewportWidth } from "../../test-support";
import "../routeScreens.test-support";
import { App } from "../App";

/**
 * Parity row K42. Each test presses the real chord at the document and lets the shell's dispatcher
 * find the command, so a missing fallback rule, a wrong `when` or a dead handler fails. The chords
 * mirror crates/orbyn-core/src/settings/keybindings.rs.
 */
const DEFAULTS: KeybindingRule[] = [
  { key: "mod+t", command: "rightPanel.new", when: "rightPanelOpen && !terminalFocus", remove: false },
  { key: "mod+alt+shift+b", command: "rightPanel.maximize", when: "rightPanelOpen && !terminalFocus", remove: false },
];

let keymapRequested = false;

beforeEach(() => {
  installMockFetch();
  useUi.getState().setPrefs({ welcomeDone: true });
  keymapRequested = false;
  const inner = globalThis.fetch;
  vi.stubGlobal("fetch", (input: string, init?: RequestInit) => {
    if (input === "/api/keybindings") {
      keymapRequested = true;
      return Promise.resolve(new Response(JSON.stringify({ path: "keybindings.json", rules: DEFAULTS, issues: [] })));
    }
    return inner(input, init);
  });
  // Wide, so the side panel docks and it has a maximise; a narrow window draws an overlay too.
  setViewportWidth(1400);
  useUi.setState({ panelOpen: false, panelMaximized: false, terminalOpen: false });
});

const waitForKeymap = async () => {
  await waitFor(() => expect(keymapRequested).toBe(true));
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();
  });
};

async function openPanel(user: UserEvent) {
  window.location.hash = "#/threads/t-done";
  render(<App />);
  await screen.findByRole("button", { name: "Show side panel" }, { timeout: 8000 });
  // The dispatcher needs the keymap, which loads asynchronously.
  await waitForKeymap();
  await user.click(screen.getByRole("button", { name: "Show side panel" }));
  return screen.findByRole("complementary", { name: "Thread context" });
}

describe("right panel shortcut keys (K42)", () => {
  it("rightPanel.new fires from mod+t and opens the tab launcher", async () => {
    const user = userEvent.setup();
    await openPanel(user);
    await user.keyboard("{Control>}t{/Control}");
    expect(await screen.findByRole("menu", { name: "Open a tab" })).toBeInTheDocument();
  });

  it("rightPanel.maximize fires from mod+alt+shift+b and toggles the panel back", async () => {
    const user = userEvent.setup();
    await openPanel(user);
    expect(useUi.getState().panelMaximized).toBe(false);
    await user.keyboard("{Control>}{Alt>}{Shift>}b{/Shift}{/Alt}{/Control}");
    expect(useUi.getState().panelMaximized).toBe(true);
    await user.keyboard("{Control>}{Alt>}{Shift>}b{/Shift}{/Alt}{/Control}");
    expect(useUi.getState().panelMaximized).toBe(false);
  });

  it("keeps both chords to the open panel", async () => {
    const user = userEvent.setup();
    window.location.hash = "#/threads/t-done";
    render(<App />);
    await screen.findByRole("button", { name: "Show side panel" }, { timeout: 8000 });
    await waitForKeymap();
    await user.keyboard("{Control>}t{/Control}");
    expect(screen.queryByRole("menu", { name: "Open a tab" })).toBeNull();
    await user.keyboard("{Control>}{Alt>}{Shift>}b{/Shift}{/Alt}{/Control}");
    expect(useUi.getState().panelMaximized).toBe(false);
  });
});
