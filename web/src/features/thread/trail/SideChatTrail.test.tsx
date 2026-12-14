// The side chat draws the same tool rows and blocks as a thread (frame tc-side-chat): it shows the shared Transcript for the side
// thread, so this mounts the real one with a Search row and a command in its log and opens the command. Narrow width (the wrapped
// command, the dropped folder) needs a real layout and is not asserted.
import { render, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type { Thread } from "../../../api/types";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { emptyLog } from "../../../product/timeline/projection";
import type { ToolItem } from "../../../product/timeline/types";
import { installMockFetch } from "../../../test-support";
import { SideChatPanel } from "../view/SideChatPanel";

vi.mock("../composer/Composer", () => ({
  Composer: ({ thread }: { thread: { id: string } }) => <div data-testid="composer">{`Composer for ${thread.id}`}</div>,
}));

const parent = { id: "t-main", project_id: "p", title: "Fix login redirect", engine: "claude", model: null, cwd: "/repo", worktree: null, active_run: null, last_run_state: null, scratch: false, created_at: "2026-11-01T00:00:00Z", lifecycle: { relation: null, parent_thread_id: null, permission_mode: "supervised" } } as unknown as Thread;
const side = { ...parent, id: "t-side", title: "Side chat", created_at: "2026-11-02T00:00:00Z", lifecycle: { relation: "side", parent_thread_id: "t-main", permission_mode: "supervised" } } as unknown as Thread;

const RG = 'rg -n "inside(" auth/ e2e/';
const found = 'auth/redirect.ts:16:  return inside(next) ? next : "/"\nauth/next.ts:1:export function inside(next) {\ne2e/login.spec.ts:24:  expect(inside(page.url()))';

const tool = (seq: number, name: string, args: unknown, extra: Partial<ToolItem>): ToolItem => ({
  kind: "tool",
  key: `tool:side:${seq}`,
  callId: `c${seq}`,
  seq,
  runId: null,
  ts: "2026-11-02T09:41:00.000Z",
  endedAt: "2026-11-02T09:41:00.200Z",
  name,
  args: JSON.stringify(args),
  output: "",
  result: found,
  done: true,
  exitCode: null,
  outcome: "success",
  ...extra,
});

beforeEach(() => {
  installMockFetch();
  const items = [tool(1, "Grep", { pattern: "inside(" }, {}), tool(2, "Bash", { command: RG }, { exitCode: 0 })];
  useThreadLogs.setState((state) => ({ logs: { ...state.logs, "t-side": { ...emptyLog, items } } }));
  useWorkspace.setState({ threads: { [parent.id]: parent, [side.id]: side } });
  useUi.setState({ sideChat: side.id, toasts: [] });
});

it("tc-side-chat: the side chat draws the same rows and blocks: a search row, a command row, and the command's block with output, footer and Raw result", async () => {
  const { container } = render(<SideChatPanel parent={parent} />);
  const chat = container.querySelector<HTMLElement>("[data-side-chat]")!;
  const search = await within(chat).findByRole("button", { name: "Searched for “inside(” · 3 results 0.2s" });
  expect(search).toHaveAttribute("aria-expanded", "false");
  const command = within(chat).getByRole("button", { name: `${RG} 0.2s` });
  expect(command).toHaveAttribute("aria-expanded", "false");
  await userEvent.click(command);
  expect(command).toHaveAttribute("aria-expanded", "true");
  const block = command.closest<HTMLElement>(".tcw")!.querySelector<HTMLElement>(".cb")!;
  expect(block.querySelector(".cm .pr")).toHaveTextContent("$");
  expect(block.querySelector(".cm .cx")).toHaveTextContent(RG);
  expect(block.querySelector(".co")).toHaveTextContent("auth/redirect.ts:16: return inside(next) ? next : \"/\"");
  expect(block.querySelector(".co")).toHaveTextContent("e2e/login.spec.ts:24: expect(inside(page.url()))");
  expect(block.querySelector(".cf .tfm")).toHaveTextContent("exit 0 · 0.2s");
  expect(within(block).getByRole("button", { name: "Copy command" })).toBeInTheDocument();
  expect(within(block).getByRole("button", { name: "Raw result" })).toBeInTheDocument();
});
