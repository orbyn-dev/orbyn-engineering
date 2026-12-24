import { cleanup, fireEvent, render, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import { useIdeMode } from "../../../features/ide";
import { useCommand } from "../../../product/shell/shortcuts";
import { parseRoute } from "../../../product/state/route";
import { useGlobalKeys } from "../keys";
import { acceptsCommand } from "./surface";

function KeyHarness({ onCommand }: { onCommand: () => void }) {
  useGlobalKeys({ name: "home" });
  useCommand("appearance.cycle", () => {
    onCommand();
    return true;
  });
  return (
    <div className="code-pty">
      <button type="button">Terminal input</button>
    </div>
  );
}

beforeEach(() => {
  vi.restoreAllMocks();
  window.location.hash = "";
  useIdeMode.setState({ status: null, localMode: "ade" });
});

afterEach(() => {
  cleanup();
  window.location.hash = "";
  useIdeMode.setState({ status: null, localMode: "ade" });
});

describe("Code surface commands and global terminal focus hygiene", () => {
  it("allows settings.open in both integrated Code and native Code modes while blocking Chat commands", () => {
    useIdeMode.setState({ localMode: "ide", status: null });
    expect(acceptsCommand("settings.open")).toBe(true);
    expect(acceptsCommand("ide.toggleMode")).toBe(true);
    expect(acceptsCommand("thread.stop")).toBe(false);

    useIdeMode.setState({
      localMode: "ade",
      status: {
        available: true,
        mode: "ide",
        dock: "hidden",
        host: "rscode-gpui",
        project_id: null,
        worktree_path: null,
        active_file: null,
        reason: null,
      },
    });
    expect(acceptsCommand("settings.open")).toBe(true);
    expect(acceptsCommand("ide.toggleMode")).toBe(true);
    expect(acceptsCommand("privacy.toggle")).toBe(true);
    expect(acceptsCommand("thread.stop")).toBe(false);
    expect(acceptsCommand("usage.open")).toBe(false);
  });

  it("treats .code-pty as terminalFocus and allows Cmd/Ctrl+, to open Settings in Code mode", async () => {
    vi.spyOn(api, "keybindings").mockResolvedValue({
      path: "keybindings.json",
      rules: [{ key: "ctrl+k", command: "appearance.cycle", when: "!terminalFocus", remove: false }],
      issues: [],
      conflicts: [],
    });
    useIdeMode.setState({ localMode: "ide", status: null });
    const onCommand = vi.fn();
    const { getByRole } = render(<KeyHarness onCommand={onCommand} />);
    await waitFor(() => expect(api.keybindings).toHaveBeenCalledTimes(1));

    // Focused inside .code-pty: rule with !terminalFocus must NOT fire, and Cmd/Ctrl+, must not steal terminal input.
    const termButton = getByRole("button", { name: "Terminal input" });
    termButton.focus();
    fireEvent.keyDown(termButton, { key: "k", ctrlKey: true });
    expect(onCommand).not.toHaveBeenCalled();

    fireEvent.keyDown(termButton, { key: ",", ctrlKey: true });
    expect(window.location.hash).toBe("");

    // Outside .code-pty: Cmd/Ctrl+, opens Settings even while in Code mode.
    termButton.blur();
    fireEvent.keyDown(document.body, { key: ",", ctrlKey: true });
    expect(parseRoute(window.location.hash)).toMatchObject({ name: "settings", section: null });
  });
});
