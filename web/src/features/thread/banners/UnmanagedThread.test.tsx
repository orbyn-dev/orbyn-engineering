import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import type { EngineModels, EngineStatus, Run, Thread } from "../../../api/types";
import { useModelStore } from "../../../product/state/modelStore";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { emptyLog } from "../../../product/timeline/projection";
import type { MessageItem, NoticeItem, ToolItem } from "../../../product/timeline/types";
import { installMockFetch } from "../../../test-support";
import { setCursorThreadApi } from "../../cursorthread";
import { Composer } from "../composer/Composer";
import { TopBar } from "../ThreadView";
import { Transcript } from "../Transcript";

vi.mock("../header/GitControl", () => ({ GitActions: () => null, BranchShortcut: () => null }));
vi.mock("../header/ThreadHeaderMenu", () => ({ ThreadHeaderMenu: () => null }));
vi.mock("../header/PullChip", () => ({ PullChip: () => null }));
vi.mock("../../issues", () => ({ IssueChip: () => null }));
vi.mock("../../repos", () => ({ ReposChip: () => null }));
vi.mock("../../family", () => ({ FamilyChip: () => null, FamilyLine: () => null }));

const kiroEngine = {
  id: "kiro",
  name: "Kiro",
  tier: "acp",
  installed: true,
  auth: "logged_in",
  capabilities: {
    managed: false,
    approvals: false,
    permission_modes: ["no_approvals"],
    skill_delivery: [],
    streaming: true,
    resume: true,
    mcp: true,
    sandbox: false,
    goal_control: false,
    decline_feedback: false,
  },
} as unknown as EngineStatus;

const claudeEngine = {
  id: "claude",
  name: "Claude Code",
  tier: "managed",
  installed: true,
  auth: "logged_in",
  capabilities: {
    managed: true,
    approvals: true,
    permission_modes: ["supervised", "auto_edits", "auto", "full_access"],
    skill_delivery: [],
    streaming: true,
    resume: true,
    mcp: true,
    sandbox: true,
    goal_control: false,
    decline_feedback: true,
  },
} as unknown as EngineStatus;

const kiroCatalog: EngineModels = {
  favorites: [],
  engine: "kiro",
  source: "engine",
  checked_at: "fixture",
  error: null,
  fallback: false,
  models: [{ id: "default", label: "Default", description: null, is_default: true, custom: false, options: [] }],
  options: [],
  agents: [],
  output_styles: [],
};

const existingThread: Thread = {
  id: "t-open-unmanaged",
  project_id: "p-app",
  title: "Fix login redirect",
  engine: "kiro",
  model: "default",
  cwd: "/workspace/app",
  worktree: { branch: "fix/login" },
  skill_profile: null,
  scratch: false,
  active_run: null,
  last_run_state: "completed",
  created_at: "2026-11-20T09:00:00Z",
  updated_at: "2026-11-20T09:05:00Z",
  lifecycle: {
    pinned_at: null,
    archived_at: null,
    settled_at: null,
    snoozed_until: null,
    unread: false,
    auto_settle: null,
    position: 0,
    parent_thread_id: null,
    relation: null,
    permission_mode: "auto",
    limit: undefined,
  },
} as unknown as Thread;

const userMessage = (key: string, seq: number, runId: string, text: string): MessageItem => ({
  kind: "message",
  key: `msg:${key}`,
  seq,
  ts: "2026-11-20T09:00:00Z",
  runId,
  role: "user",
  text,
  done: true,
});

const assistantMessage = (key: string, seq: number, runId: string, text: string): MessageItem => ({
  kind: "message",
  key: `msg:${key}`,
  seq,
  ts: "2026-11-20T09:00:10Z",
  runId,
  role: "assistant",
  text,
  done: true,
});

const toolCall = (key: string, seq: number, runId: string, command: string): ToolItem => ({
  kind: "tool",
  key: `tool:${key}`,
  seq,
  ts: "2026-11-20T09:00:02Z",
  endedAt: "2026-11-20T09:00:05Z",
  runId,
  callId: key,
  name: "bash",
  args: JSON.stringify({ command }),
  output: "",
  result: "ok",
  done: true,
  exitCode: 0,
});

beforeEach(() => {
  installMockFetch();
  useUi.setState({ drafts: { [existingThread.id]: "" }, persistentComposerContext: false });
  useWorkspace.setState({
    approvals: { data: [], error: null, loading: false },
    engines: { data: [kiroEngine, claudeEngine], error: null, loading: false },
    threads: { [existingThread.id]: existingThread },
  });
  useModelStore.setState({ byEngine: { kiro: kiroCatalog }, loading: {}, errors: {} });
  useThreadLogs.setState({ logs: {}, streams: {}, prompts: {} });
  vi.spyOn(api, "queue").mockResolvedValue([]);
  vi.spyOn(api, "models").mockResolvedValue(kiroCatalog);
});

afterEach(() => {
  setCursorThreadApi(null);
  vi.restoreAllMocks();
});

describe("unmanaged-thread-open (Pass 508)", () => {
  it("displays the non-blocking Unmanaged header pill and keeps the composer active without repeating the first-run notice", async () => {
    const user = userEvent.setup();
    const startRun = vi.spyOn(api, "startRun").mockResolvedValue({ id: "run-2" } as Run);
    const noticeApi = {
      notice: vi.fn(async () => ({ engine: "kiro", project_id: "p-app", acknowledged: true, acknowledged_at: "2026-11-20T08:59:00Z" })),
      acknowledge: vi.fn(),
      sendWithoutApprovals: vi.fn(),
    };
    setCursorThreadApi(noticeApi);

    render(
      <>
        <TopBar
          thread={existingThread}
          project={null}
          detailsShown={false}
          panelShown={false}
          onToggleDetails={() => {}}
          onTogglePanel={() => {}}
        />
        <Composer thread={existingThread} engine={kiroEngine} showContext={false} />
      </>,
    );

    const headerEngine = document.querySelector(".page-sub-item.thread-engine");
    expect(headerEngine).toHaveTextContent("Kiro");
    expect(within(headerEngine as HTMLElement).getByText("Unmanaged")).toBeVisible();

    // Opening an existing unmanaged thread does not repeat the per-project first-run notice.
    expect(screen.queryByRole("group", { name: "Before the first Kiro run" })).toBeNull();
    expect(noticeApi.acknowledge).not.toHaveBeenCalled();

    // Context row stays visible on an existing unmanaged thread even when showContext=false.
    const context = document.querySelector(".composer-context");
    expect(context).toBeVisible();
    expect(context).toHaveTextContent("Unmanaged");
    expect(context).toHaveTextContent("Orbyn cannot ask before Kiro acts.");

    // Model pick carries the Unmanaged label; profile and permissions controls are absent.
    await user.click(screen.getByRole("button", { name: "Composer actions" }));
    const modelButton = screen.getByRole("menuitem", { name: /^Model/ });
    expect(modelButton).toHaveTextContent("Default model");
    expect(within(modelButton).getByText("Unmanaged")).toBeVisible();
    expect(screen.queryByRole("button", { name: /^Profile:/ })).toBeNull();
    expect(screen.queryByRole("menuitem", { name: /^Permissions:/ })).toBeNull();
    await user.keyboard("{Escape}");

    // Composer remains active and sends immediately without blocking.
    const box = screen.getByRole("textbox");
    expect(box).toBeEnabled();
    await user.type(box, "Run the redirect tests.");
    const send = screen.getByRole("button", { name: "Send" });
    expect(send).toBeEnabled();
    await user.click(send);

    await waitFor(() => expect(startRun).toHaveBeenCalledWith(existingThread.id, "Run the redirect tests.", []));
    expect(screen.queryByRole("group", { name: "Before the first Kiro run" })).toBeNull();
  });
});

describe("unmanaged-thread-first-action (Pass 508)", () => {
  it("renders a neutral once-only note beneath the first tool action and never repeats it on later rows or turns", () => {
    useThreadLogs.setState({
      logs: {
        [existingThread.id]: {
          ...emptyLog,
          runs: {
            r1: { startedAt: "2026-11-20T09:00:00Z", endedAt: "2026-11-20T09:00:10Z", outcome: "success" },
            r2: { startedAt: "2026-11-20T09:01:00Z", endedAt: null, outcome: null },
          },
          items: [
            userMessage("u1", 1, "r1", "Run the redirect tests."),
            toolCall("c1", 2, "r1", "npm test"),
            assistantMessage("a1", 3, "r1", "The redirect tests pass."),
            userMessage("u2", 4, "r2", "Run lint too."),
            toolCall("c2", 5, "r2", "npm run lint"),
          ],
        },
      },
      streams: { [existingThread.id]: { status: "live", failure: null } },
      prompts: {},
    });

    render(<Transcript threadId={existingThread.id} active activeRunId="r2" />);

    const notes = screen.getAllByRole("note", { name: "Unmanaged first action" });
    expect(notes).toHaveLength(1);
    const note = notes[0]!;
    expect(note).toHaveClass("unmanaged-first-action");
    expect(note).toHaveTextContent("Unmanaged");
    expect(note).toHaveTextContent("Orbyn cannot ask before Kiro acts.");
    expect(note.querySelector(".pill-warn")).toBeNull();
    expect(note).not.toHaveAttribute("role", "alert");

    // Positioned directly after the first tool entry (before the assistant reply and second turn's tool).
    const assistant = screen.getByText("The redirect tests pass.");
    expect(note.compareDocumentPosition(assistant) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("does not draw the unmanaged first-action note for a managed engine or when a terminal unmanaged notice already exists", () => {
    const managedThread = { ...existingThread, id: "t-managed", engine: "claude" } as Thread;
    useWorkspace.setState({
      engines: { data: [kiroEngine, claudeEngine], error: null, loading: false },
      threads: { [existingThread.id]: existingThread, [managedThread.id]: managedThread },
    });
    useThreadLogs.setState({
      logs: {
        [managedThread.id]: {
          ...emptyLog,
          runs: { r1: { startedAt: "2026-11-20T09:00:00Z", endedAt: null, outcome: null } },
          items: [userMessage("u1", 1, "r1", "Run tests"), toolCall("c1", 2, "r1", "npm test")],
        },
      },
      streams: { [managedThread.id]: { status: "live", failure: null } },
      prompts: {},
    });

    const first = render(<Transcript threadId={managedThread.id} active activeRunId="r1" />);
    expect(screen.queryByRole("note", { name: "Unmanaged first action" })).toBeNull();
    first.unmount();

    const terminalNotice: NoticeItem = {
      kind: "notice",
      key: "act:unmanaged",
      seq: 2,
      ts: "2026-11-20T09:00:01Z",
      runId: "r1",
      tone: "neutral",
      text: "This engine runs in a terminal. Orbyn cannot review its actions.",
      code: null,
    };
    useThreadLogs.setState({
      logs: {
        [existingThread.id]: {
          ...emptyLog,
          runs: { r1: { startedAt: "2026-11-20T09:00:00Z", endedAt: null, outcome: null } },
          items: [userMessage("u1", 1, "r1", "Run tests"), terminalNotice, toolCall("c1", 3, "r1", "npm test")],
        },
      },
      streams: { [existingThread.id]: { status: "live", failure: null } },
      prompts: {},
    });
    render(<Transcript threadId={existingThread.id} active activeRunId="r1" />);
    expect(screen.getByText("This engine runs in a terminal. Orbyn cannot review its actions.")).toBeVisible();
    expect(screen.queryByRole("note", { name: "Unmanaged first action" })).toBeNull();
  });
});
