import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it } from "vitest";
import type { Run, Thread } from "../../../../../api/types";
import { runHandlers } from "../../../../../product/shell/shortcuts";
import { useUi } from "../../../../../product/state/ui";
import { Composer } from "../../Composer";
import { installComposerTransport } from "../../support/composerTransport";

const thread: Thread = {
  id: "t1", project_id: "p", title: "Thread", engine: "claude", model: "opus", cwd: "/r",
  worktree: null, skill_profile: null, scratch: false, active_run: null, last_run_state: null, created_at: "", updated_at: "",
};
const run = { id: "r1" } as Run;

it.each([true, false])("keeps side sends isolated and gives only the page composer shortcuts (panel=%s)", async (panel) => {
  const chat: Thread = {
    ...thread,
    lifecycle: {
      pinned_at: null, archived_at: null, settled_at: null, snoozed_until: null, unread: false,
      auto_settle: null, position: 0, parent_thread_id: "main", relation: "side_chat", permission_mode: "supervised",
    },
  };
  const transport = installComposerTransport({ threads: { t1: chat }, run });
  useUi.setState({ drafts: { t1: "Why?", main: "Keep this" } });
  render(<Composer thread={chat} engine={null} showContext={false} side={panel} keepSession />);
  const field = screen.getByRole("textbox");
  field.blur();
  act(() => { expect(runHandlers("composer.focus")).toBe(!panel); });
  if (panel) expect(field).not.toHaveFocus();
  else expect(field).toHaveFocus();
  await userEvent.type(screen.getByRole("textbox"), "{Enter}");
  await waitFor(() => expect(transport.requestsFor("POST", "/api/threads/t1/runs")).toHaveLength(1));
  expect(transport.requestsFor("POST", "/api/threads/main/runs")).toHaveLength(0);
  expect(useUi.getState().drafts.main).toBe("Keep this");
});
