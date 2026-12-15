import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import { pullsApi } from "../../../api/pulls";
import type { PullRequest, SlashCommand, Thread } from "../../../api/types";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { setViewportWidth } from "../../../test-support";
import { Composer } from "./Composer";
import { MentionMenu } from "./input/MentionMenu";

const thread: Thread = {
  id: "t1",
  project_id: "p",
  title: "Thread",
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

function setup() {
  vi.spyOn(api, "thread").mockResolvedValue(thread);
  vi.spyOn(api, "queue").mockResolvedValue([]);
  return render(<Composer thread={thread} engine={null} showContext />);
}

beforeEach(() => {
  useComposerChips.setState({ chips: {}, reviewDrafts: {} });
  useUi.setState({ drafts: {} });
  useWorkspace.setState({ approvals: { data: [], error: null, loading: false } });
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("x-chat-suggest composer accessibility and states", () => {
  it("links the textarea to the suggestion listbox via aria-controls, aria-expanded, and aria-activedescendant", async () => {
    const user = userEvent.setup();
    vi.spyOn(api, "mentions").mockResolvedValue({
      skills: [],
      files: ["src/a.ts", "src/b.ts", "src/c.ts"],
      threads: [],
    });
    const start = vi.spyOn(api, "startRun").mockResolvedValue({ id: "r1" } as never);
    setup();

    const field = screen.getByRole("textbox");
    expect(field).toHaveAttribute("aria-autocomplete", "list");
    expect(field).toHaveAttribute("aria-expanded", "false");
    expect(field).not.toHaveAttribute("aria-activedescendant");

    await user.type(field, "@src");
    const listbox = await screen.findByRole("listbox", { name: "Suggestions" });
    const options = within(listbox).getAllByRole("option");
    expect(options).toHaveLength(3);

    expect(field).toHaveAttribute("aria-expanded", "true");
    expect(field).toHaveAttribute("aria-controls", listbox.id);
    expect(field.getAttribute("aria-activedescendant")).toBe(options[0]!.id);
    expect(options[0]).toHaveAttribute("aria-selected", "true");

    await user.keyboard("{ArrowDown}");
    expect(field.getAttribute("aria-activedescendant")).toBe(options[1]!.id);
    expect(options[1]).toHaveAttribute("aria-selected", "true");

    await user.keyboard("{End}");
    expect(field.getAttribute("aria-activedescendant")).toBe(options[2]!.id);

    await user.keyboard("{Home}");
    expect(field.getAttribute("aria-activedescendant")).toBe(options[0]!.id);

    await user.keyboard("{Enter}");
    expect(field).toHaveValue("@src/a.ts ");
    expect(start).not.toHaveBeenCalled();
    expect(field).toHaveAttribute("aria-expanded", "false");
  });

  it("shows a loading state while suggestions resolve and dismisses it with Escape", async () => {
    const user = userEvent.setup();
    let resolve!: (value: { skills: string[]; files: string[]; threads: [] }) => void;
    vi.spyOn(api, "mentions").mockImplementation(
      () => new Promise((done) => { resolve = done; }),
    );
    setup();

    const field = screen.getByRole("textbox");
    await user.type(field, "@pend");
    const status = await screen.findByRole("status");
    expect(status).toHaveTextContent("Loading suggestions…");
    expect(status).toHaveAttribute("aria-busy", "true");
    expect(field).toHaveAttribute("aria-expanded", "true");

    await user.keyboard("{Escape}");
    expect(screen.queryByText("Loading suggestions…")).toBeNull();
    expect(field).toHaveAttribute("aria-expanded", "false");

    resolve({ skills: [], files: [], threads: [] });
  });

  it("shows empty/no-match states for @, $, and # triggers and dismisses on Escape without sending", async () => {
    const user = userEvent.setup();
    vi.spyOn(api, "mentions").mockResolvedValue({ skills: [], files: [], threads: [] });
    vi.spyOn(pullsApi, "projectPulls").mockResolvedValue([] as PullRequest[]);
    const start = vi.spyOn(api, "startRun").mockResolvedValue({ id: "r1" } as never);
    setup();

    const field = screen.getByRole("textbox");
    await user.type(field, "@nope");
    expect(await screen.findByText("No files or threads match “nope”.")).toBeVisible();
    await user.keyboard("{Escape}");
    expect(screen.queryByText(/No files or threads/)).toBeNull();

    await user.clear(field);
    await user.type(field, "$missing");
    expect(await screen.findByText("No skills match “missing”.")).toBeVisible();
    await user.keyboard("{Escape}");
    expect(screen.queryByText(/No skills match/)).toBeNull();

    await user.clear(field);
    await user.type(field, "#999");
    expect(await screen.findByText("No pull requests match #999.")).toBeVisible();
    await user.keyboard("{Escape}");
    expect(screen.queryByText(/No pull requests match/)).toBeNull();
    expect(start).not.toHaveBeenCalled();
  });

  it("shows an error state when suggestion loading fails and dismisses on Escape", async () => {
    const user = userEvent.setup();
    vi.spyOn(api, "mentions").mockRejectedValue(new Error("offline"));
    setup();

    const field = screen.getByRole("textbox");
    await user.type(field, "@fail");
    expect(await screen.findByText("Couldn’t load suggestions.")).toBeVisible();
    await user.keyboard("{Escape}");
    expect(screen.queryByText("Couldn’t load suggestions.")).toBeNull();
  });

  it("dismisses NoSlashMatch on Escape without clearing or sending the draft", async () => {
    const user = userEvent.setup();
    vi.spyOn(api, "commands").mockResolvedValue([] as SlashCommand[]);
    vi.spyOn(api, "mentions").mockResolvedValue({ skills: [], files: [], threads: [] });
    const start = vi.spyOn(api, "startRun").mockResolvedValue({ id: "r1" } as never);
    setup();

    const field = screen.getByRole("textbox");
    await user.type(field, "/unknown");
    expect(await screen.findByText("No command called /unknown")).toBeVisible();
    await user.keyboard("{Escape}");
    expect(screen.queryByText("No command called /unknown")).toBeNull();
    expect(field).toHaveValue("/unknown");
    expect(start).not.toHaveBeenCalled();
  });

  it("contains suggestion scrolling and prevents overflow on narrow viewports", async () => {
    const priorWidth = window.innerWidth;
    setViewportWidth(320);
    try {
      const user = userEvent.setup();
      vi.spyOn(api, "mentions").mockResolvedValue({
        skills: [],
        files: ["very/long/nested/path/to/component.tsx"],
        threads: [],
      });
      setup();
      await user.type(screen.getByRole("textbox"), "@comp");
      await waitFor(() => expect(screen.getByRole("listbox", { name: "Suggestions" })).toBeVisible());

      const css = readFileSync(join(process.cwd(), "src/features/thread/composer/input/mentionMenu.css"), "utf8");
      expect(css).toMatch(/\.mention-menu\s*\{[^}]*max-height:\s*240px;[^}]*overflow-y:\s*auto;[^}]*overscroll-behavior:\s*contain;/s);
      expect(css).toMatch(/\.mention-none\s*\{[^}]*overflow-wrap:\s*anywhere;/s);
    } finally {
      Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: priorWidth });
    }
  });

  it("omits listbox and option DOM ids while MentionMenu is closing so exit fades never duplicate ids", () => {
    const { container } = render(
      <MentionMenu
        listboxId="suggest-1"
        matches={[{ value: "src/a.ts", detail: null }]}
        active={0}
        marker="@"
        closing
        onPick={() => undefined}
      />,
    );
    const list = container.querySelector("ul.mention-menu");
    const option = container.querySelector("ul.mention-menu li");
    expect(list).not.toHaveAttribute("id");
    expect(option).not.toHaveAttribute("id");
    expect(list).toHaveAttribute("aria-hidden", "true");
  });
});
