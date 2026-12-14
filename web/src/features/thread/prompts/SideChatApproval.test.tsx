// A command that needs approval in a side chat (frame tc-side-needs-you): the side chat draws the same amber Needs you card as the
// thread, Waiting for approval with no timer, and Allow decides it through the same route. No code is special to the side chat:
// it shows the shared Transcript for the side thread, so this mounts the real one with a pending approval in its log.
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import type { Approval, Thread } from "../../../api/types";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { useThreadLogs } from "../../../product/state/threadLogs";
import type { ApprovalItem } from "../../../product/timeline/types";
import { installMockFetch } from "../../../test-support";
import { SideChatPanel } from "../view/SideChatPanel";

vi.mock("../composer/Composer", () => ({
  Composer: ({ thread }: { thread: { id: string } }) => <div data-testid="composer">{`Composer for ${thread.id}`}</div>,
}));

const parent = { id: "t-main", project_id: "p", title: "Fix login redirect", engine: "claude", model: null, cwd: "/repo", worktree: null, active_run: null, last_run_state: null, scratch: false, created_at: "2026-11-01T00:00:00Z", lifecycle: { relation: null, parent_thread_id: null, permission_mode: "supervised" } } as unknown as Thread;
const side = { ...parent, id: "t-side", title: "Side chat", created_at: "2026-11-02T00:00:00Z", lifecycle: { relation: "side", parent_thread_id: "t-main", permission_mode: "supervised" } } as unknown as Thread;

const approval: Approval = {
  id: "a-side", thread_id: "t-side", run_id: "r-side", kind: "command", summary: "Push this branch.", detail: { command: "git push origin fix/login" },
  state: "pending", decided_by: null, decided_at: null, via: null, created_at: "2026-11-02T09:41:00Z",
} as Approval;

beforeEach(() => {
  installMockFetch();
  const ask: ApprovalItem = { kind: "approval", key: "approval:a-side", seq: 1, ts: "2026-11-02T09:41:00Z", runId: "r-side", approval };
  useThreadLogs.setState((state) => ({ logs: { ...state.logs, "t-side": { ...(state.logs["t-side"] ?? {}), items: [ask] } as never } }));
  useWorkspace.setState({ threads: { [parent.id]: parent, [side.id]: side }, approvals: { loading: false, error: null, data: [approval] } });
  useUi.setState({ sideChat: side.id, toasts: [] });
});

afterEach(() => {
  vi.restoreAllMocks();
});

it("tc-side-needs-you: a command that needs approval in a side chat draws the same Needs you card, waiting with no timer, and Allow decides it", async () => {
  const decide = vi.spyOn(api, "decideApproval").mockResolvedValue({ ...approval, state: "allowed", decided_by: "you", decided_at: "2026-11-02T09:42:00Z" });
  render(<SideChatPanel parent={parent} />);
  const card = await screen.findByRole("article", { name: "Push this branch." });
  expect(card).toHaveTextContent("Needs you · command");
  expect(card).toHaveTextContent("Waiting for approval");
  expect(card).toHaveTextContent("git push origin fix/login");
  expect(card).not.toHaveTextContent(/\d+s\b/);
  await userEvent.click(screen.getByRole("button", { name: "Allow" }));
  expect(decide).toHaveBeenCalledExactlyOnceWith("a-side", true, false);
});
