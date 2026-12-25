import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import type { EngineStatus, Project, Thread } from "../../../api/types";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { DRAFT_KEY } from "../../../product/state/draftStore";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch, setViewportWidth } from "../../../test-support";
import { DraftView } from "../../onboarding/DraftView";
import { Composer } from "./Composer";

const thread: Thread = {
  id: "t-sizing",
  project_id: "p-sizing",
  title: "Sizing",
  engine: "claude",
  model: "opus",
  cwd: "/r",
  worktree: null,
  skill_profile: null,
  scratch: false,
  active_run: null,
  last_run_state: null,
  created_at: "",
  updated_at: "",
};

const stripComments = (css: string) => css.replace(/\/\*[\s\S]*?\*\//g, "");

function ruleBody(css: string, selector: string): string {
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const match = new RegExp(`${escaped}\\s*\\{([^}]*)\\}`).exec(css);
  return match?.[1] ?? "";
}

describe("composer sizing and CSS parity", () => {
  beforeEach(() => {
    installMockFetch();
    useComposerChips.setState({ chips: {}, reviewDrafts: {} });
    useUi.setState({ drafts: {} });
    useWorkspace.setState({
      approvals: { data: [], error: null, loading: false },
      projects: {
        data: [{ id: "p-sizing", name: "Fixture", trusted: true, is_git: true, path: "/fixture/a" } as Project],
        loading: false,
        error: null,
      },
      engines: {
        data: [{ id: "codex", name: "Codex", installed: true, capabilities: { managed: true, permission_modes: ["supervised", "full_access"] } } as unknown as EngineStatus],
        loading: false,
        error: null,
      },
      managed: { data: null, loading: false, error: null },
    });
    vi.spyOn(api, "thread").mockResolvedValue(thread);
    vi.spyOn(api, "queue").mockResolvedValue([]);
    Object.defineProperty(window, "innerHeight", { configurable: true, value: 600 });
    Object.defineProperty(HTMLTextAreaElement.prototype, "scrollHeight", {
      configurable: true,
      get() {
        const value = (this as HTMLTextAreaElement).value;
        return value ? Math.min(value.split("\n").length * 24 + 28, 420) : 64;
      },
    });
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("auto-grows Composer up to at least 260px on multi-paragraph prompts and resets when cleared", () => {
    render(<Composer thread={thread} engine={null} showContext />);
    const field = screen.getByRole("textbox") as HTMLTextAreaElement;
    expect(field.style.height).toBe("");

    const longPrompt = Array.from({ length: 16 }, (_, index) => `Paragraph ${index + 1}`).join("\n");
    act(() => {
      useUi.getState().setDraft(thread.id, longPrompt);
    });
    expect(Number.parseInt(field.style.height, 10)).toBeGreaterThanOrEqual(260);

    act(() => {
      useUi.getState().setDraft(thread.id, "");
    });
    expect(field.style.height).toBe("");
  });

  it("auto-grows DraftView up to at least 260px on multi-paragraph prompts and resets when cleared", () => {
    render(<DraftView projectId="p-sizing" />);
    const field = screen.getByRole("textbox", { name: "Message" }) as HTMLTextAreaElement;
    expect(field.style.height).toBe("");

    const longPrompt = Array.from({ length: 16 }, (_, index) => `Draft paragraph ${index + 1}`).join("\n");
    act(() => {
      useUi.getState().setDraft(DRAFT_KEY, longPrompt);
    });
    expect(Number.parseInt(field.style.height, 10)).toBeGreaterThanOrEqual(260);

    act(() => {
      useUi.getState().setDraft(DRAFT_KEY, "");
    });
    expect(field.style.height).toBe("");
  });

  it("keeps .composer textarea and .composer-mirror box metrics identical and keeps .composer-box unclipped", () => {
    const css = stripComments(readFileSync(join(process.cwd(), "src/styles/composer.css"), "utf8"));
    const box = ruleBody(css, ".composer-box");
    expect(box).not.toMatch(/\boverflow:\s*hidden\b/);

    for (const selector of [".composer textarea", ".composer-mirror"]) {
      const body = ruleBody(css, selector);
      expect(body, selector).toMatch(/min-height:\s*52px;/);
      expect(body, selector).toMatch(/max-height:\s*max\(260px,\s*42dvh\);/);
      expect(body, selector).toMatch(/padding:\s*14px 16px 6px;/);
      expect(body, selector).toMatch(/line-height:\s*1\.4;/);
    }

    const mobile = /@media \(max-width:\s*640px\)\s*\{([\s\S]*?)\n\}/.exec(css)?.[1] ?? "";
    expect(mobile).toMatch(/\.composer textarea,\s*\.composer-mirror\s*\{[^}]*min-height:\s*44px;[^}]*padding:\s*10px 14px 4px;/s);
  });

  it("shows the active model label visibly on the composer and shortens the placeholder on phone widths", () => {
    const claudeEngine = {
      id: "claude",
      name: "Claude",
      installed: true,
      capabilities: { managed: true, permission_modes: ["supervised", "full_access"] },
    } as unknown as EngineStatus;
    setViewportWidth(1440);
    const { rerender } = render(<Composer thread={thread} engine={claudeEngine} showContext />);
    expect(screen.getByRole("textbox")).toHaveAttribute("placeholder", "Ask anything. @ files, $ skills, / commands");
    const modelBtn = screen.getByRole("button", { name: /^Model:.*opus/i });
    expect(modelBtn).toBeVisible();
    expect(modelBtn).toHaveTextContent("Opus");

    for (const width of [390, 320]) {
      act(() => setViewportWidth(width));
      rerender(<Composer thread={thread} engine={claudeEngine} showContext />);
      expect(screen.getByRole("textbox")).toHaveAttribute("placeholder", "Ask anything…");
    }
    setViewportWidth(1024);
  });

  it("scopes aria-expanded strictly to the trigger that opened ModelPopover", async () => {
    const user = userEvent.setup();
    const claudeEngine = {
      id: "claude",
      name: "Claude",
      installed: true,
      capabilities: { managed: true, permission_modes: ["supervised", "full_access"] },
    } as unknown as EngineStatus;
    render(<Composer thread={thread} engine={claudeEngine} showContext />);
    const chip = screen.getByRole("button", { name: /^Model:/i });
    const plus = screen.getByRole("button", { name: "Composer actions" });

    await user.click(chip);
    expect(await screen.findByRole("dialog", { name: "Choose a model" })).toBeVisible();
    expect(chip).toHaveAttribute("aria-expanded", "true");
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Choose a model" })).toBeNull());
    expect(chip).toHaveAttribute("aria-expanded", "false");

    await user.click(plus);
    const menuModelItem = screen.getByRole("menuitem", { name: /^Model/ });
    await user.click(menuModelItem);
    expect(await screen.findByRole("dialog", { name: "Choose a model" })).toBeVisible();
    expect(chip).toHaveAttribute("aria-expanded", "false");
    expect(menuModelItem).toHaveAttribute("aria-expanded", "true");
  });
});
