import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ideApi } from "./api";
import type { IdeStatus } from "../../api/types";
import { useComposerChips } from "../../product/state/composerChipStore";
import { consumeDirectoryIntent, resetCodeBufferBridge } from "../../product/state/navigation/codeBufferBridge";
import { useUi } from "../../product/state/ui";
import { effectiveDock, effectiveMode, useIdeMode } from "./ideModeStore";
import { IdeModeSwitch } from "./IdeModeSwitch";

const UNAVAILABLE_STATUS: IdeStatus = {
  available: false,
  mode: "ade",
  dock: "docked",
  host: null,
  project_id: null,
  worktree_path: null,
  active_file: null,
  reason: "IDE mode needs the Orbyn desktop IDE shell. Your ADE workspace stays ready here.",
};

const AVAILABLE_ADE: IdeStatus = {
  available: true,
  mode: "ade",
  dock: "docked",
  host: "rscode-gpui",
  project_id: null,
  worktree_path: null,
  active_file: null,
  reason: null,
};

const AVAILABLE_IDE: IdeStatus = {
  ...AVAILABLE_ADE,
  mode: "ide",
};

describe("IdeModeSwitch", () => {
  beforeEach(() => {
    vi.restoreAllMocks();
    useIdeMode.setState({ status: null, localMode: "ade", localDock: "docked", busy: false });
    useComposerChips.setState({ chips: {}, sent: {}, reviewDrafts: {} });
    window.location.hash = "";
  });

  afterEach(() => {
    cleanup();
  });

  it("renders a clean Chat | Code segmented toggle without any keyboard shortcut badges", () => {
    useIdeMode.setState({ status: UNAVAILABLE_STATUS });
    const { container } = render(<IdeModeSwitch />);

    const group = screen.getByRole("group", { name: "Workspace mode" });
    const ade = screen.getByRole("button", { name: "Chat" });
    const ide = screen.getByRole("button", { name: "Code" });

    expect(group).toContainElement(ade);
    expect(group).toContainElement(ide);
    expect(ade).toHaveAttribute("aria-pressed", "true");
    expect(ide).toHaveAttribute("aria-pressed", "false");
    expect(container.textContent).not.toContain("⌘");
    expect(container.textContent).not.toContain("Ctrl");
    expect(container.querySelector("kbd")).toBeNull();
  });

  it("switches immediately into local integrated IDE mode when available is false without any unavailable notice", () => {
    const setModeSpy = vi.spyOn(ideApi, "setMode");
    useIdeMode.setState({ status: UNAVAILABLE_STATUS });
    render(<IdeModeSwitch />);

    fireEvent.click(screen.getByRole("button", { name: "Code" }));

    expect(setModeSpy).not.toHaveBeenCalled();
    expect(screen.queryByRole("status")).toBeNull();
    expect(screen.getByRole("button", { name: "Code" })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("button", { name: "Chat" })).toHaveAttribute("aria-pressed", "false");
    expect(effectiveMode(useIdeMode.getState())).toBe("ide");

    expect(useIdeMode.getState().toggleDock()).toBe(false);
    expect(effectiveDock(useIdeMode.getState())).toBe("docked");

    fireEvent.click(screen.getByRole("button", { name: "Chat" }));
    expect(screen.getByRole("button", { name: "Chat" })).toHaveAttribute("aria-pressed", "true");
    expect(effectiveMode(useIdeMode.getState())).toBe("ade");
  });

  it("switches to local integrated IDE mode on openInIde when available is false", async () => {
    const openFileSpy = vi.spyOn(ideApi, "openFile");
    useIdeMode.setState({ status: UNAVAILABLE_STATUS });

    await useIdeMode.getState().openInIde({
      project_id: "p1",
      path: "src/lib.rs",
      line: 10,
      column: null,
      switch_to_ide: true,
    });

    expect(openFileSpy).not.toHaveBeenCalled();
    expect(useIdeMode.getState().location).toMatchObject({ path: "src/lib.rs", line: 10, project_id: "p1" });
    expect(effectiveMode(useIdeMode.getState())).toBe("ide");
  });

  it("switches to native IDE mode when available and returns via Chat", async () => {
    const setModeSpy = vi
      .spyOn(ideApi, "setMode")
      .mockResolvedValueOnce(AVAILABLE_IDE)
      .mockResolvedValueOnce(AVAILABLE_ADE);
    useIdeMode.setState({ status: AVAILABLE_ADE });
    render(<IdeModeSwitch />);

    fireEvent.click(screen.getByRole("button", { name: "Code" }));

    await waitFor(() => {
      expect(screen.getByRole("button", { name: "Code" })).toHaveAttribute("aria-pressed", "true");
    });
    expect(setModeSpy).toHaveBeenCalledWith({ mode: "ide", dock: "hidden" });

    const expand = screen.getByRole("button", { name: "Chat" });
    expect(expand.textContent).not.toContain("⌘");
    expect(expand.textContent).not.toContain("Ctrl");

    fireEvent.click(expand);
    await waitFor(() => {
      expect(screen.getByRole("button", { name: "Chat" })).toHaveAttribute("aria-pressed", "true");
    });
    expect(setModeSpy).toHaveBeenLastCalledWith({ mode: "ade", dock: null });
  });

  it("adds a FileChip to useComposerChips when ide_selection_handoff arrives", () => {
    window.location.hash = "#/threads/t-active";

    act(() => {
      useIdeMode.getState().applyEvent({
        type: "ide_selection_handoff",
        handoff: {
          thread_id: null,
          project_id: "p1",
          path: "src/rounding.rs",
          line: 14,
          end_line: 22,
          excerpt: "pub fn round_half_even(v: f64) -> f64 { v }",
          language: "rust",
          diagnostic: "possible precision loss",
          prompt: null,
        },
      });
    });

    const chips = useComposerChips.getState().chips["t-active"];
    expect(chips).toHaveLength(1);
    expect(chips?.[0]).toMatchObject({
      kind: "file",
      path: "src/rounding.rs",
      line: 14,
      endLine: 22,
      language: "rust",
      excerpt: "[Diagnostic] possible precision loss\npub fn round_half_even(v: f64) -> f64 { v }",
    });
  });

  it("appends handoff.prompt into the FileChip excerpt when present", () => {
    window.location.hash = "#/threads/t-prompt";

    act(() => {
      useIdeMode.getState().applyEvent({
        type: "ide_selection_handoff",
        handoff: {
          thread_id: null,
          project_id: "p1",
          path: "src/rounding.rs",
          line: 14,
          end_line: null,
          excerpt: "let x = 1;",
          language: "rust",
          diagnostic: "unused variable",
          prompt: "Explain this warning",
        },
      });
    });

    const chips = useComposerChips.getState().chips["t-prompt"];
    expect(chips).toHaveLength(1);
    expect(chips?.[0]).toMatchObject({
      kind: "file",
      excerpt: "[Diagnostic] unused variable\nlet x = 1;\n[Prompt] Explain this warning",
    });
  });

  it("surfaces API failures cleanly in setMode and openInIde via lastError and toast without rejecting", async () => {
    useUi.setState({ toasts: [] });
    vi.spyOn(ideApi, "setMode").mockRejectedValueOnce(new Error("network down"));
    vi.spyOn(ideApi, "openFile").mockRejectedValueOnce(new Error("shell offline"));
    useIdeMode.setState({ status: AVAILABLE_ADE, lastError: null });

    await expect(useIdeMode.getState().setMode("ide")).resolves.toBeUndefined();
    expect(useIdeMode.getState().busy).toBe(false);
    expect(useIdeMode.getState().status).toEqual(AVAILABLE_ADE);
    expect(useIdeMode.getState().lastError).toContain("network down");

    await expect(
      useIdeMode.getState().openInIde({
        project_id: "p1",
        path: "src/lib.rs",
        line: 1,
        column: null,
        switch_to_ide: true,
      }),
    ).resolves.toBeUndefined();
    expect(useIdeMode.getState().busy).toBe(false);
    expect(useIdeMode.getState().status).toEqual(AVAILABLE_ADE);
    expect(useIdeMode.getState().lastError).toContain("shell offline");
    expect(useUi.getState().toasts.at(-1)?.text).toContain("shell offline");

    useIdeMode.getState().clearError();
    expect(useIdeMode.getState().lastError).toBeNull();
  });

  it("forwards worktree_id, repo_id, and worktree_path to POST /api/ide/open and stages directory intents", async () => {
    resetCodeBufferBridge();
    const openFile = vi.spyOn(ideApi, "openFile").mockResolvedValueOnce({ ...AVAILABLE_ADE, mode: "ide" });
    useIdeMode.setState({ status: AVAILABLE_ADE, lastError: null });

    await useIdeMode.getState().openInIde({
      project_id: "p1",
      path: "src/auth.ts",
      line: 12,
      endLine: 18,
      column: 4,
      switch_to_ide: true,
      worktreeId: "wt-2",
      repoId: "planner",
      worktreePath: "/repo/planner",
    });

    expect(openFile).toHaveBeenCalledExactlyOnceWith({
      project_id: "p1",
      path: "src/auth.ts",
      line: 12,
      column: 4,
      switch_to_ide: true,
      worktree_id: "wt-2",
      repo_id: "planner",
      worktree_path: "/repo/planner",
    });

    useIdeMode.setState({ status: null, localMode: "ade" });
    await useIdeMode.getState().openInIde({
      project_id: "p1",
      path: "src/components",
      line: null,
      column: null,
      switch_to_ide: true,
      worktreeId: "wt-2",
      directory: true,
    });
    expect(consumeDirectoryIntent({ projectId: "p1", worktreeId: "wt-2" }, "src/components")).toBe(true);
    resetCodeBufferBridge();
  });

  it("keeps Chat and Code toggle buttons at least 24px tall inside the titlebar switch", () => {
    const css = readFileSync(join(process.cwd(), "src/features/ide/ideMode.css"), "utf8");
    expect(css).toMatch(/\.ide-mode-switch\s*\{[^}]*height:\s*30px;/s);
    expect(css).toMatch(/\.ide-mode-switch\s+\.ide-mode-btn\s*\{[^}]*min-height:\s*24px;/s);
  });
});
