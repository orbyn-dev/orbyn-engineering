import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createIssuesMock, issueFixtures } from "../../../../mock/issues";
import { ApiFailure } from "../../../api/client";
import type { Project, Thread } from "../../../api/types";
import { useWorkspace } from "../../../product/state/workspace";
import { setIssuesApi } from "../api";
import type { IssueDetail } from "../contract";
import { resetIssueLinks } from "../model/links";
import { StartThreadDialog } from "./StartThreadDialog";

const project = { id: "p1", name: "orbyn-engineering", path: "/work/orbyn" } as Project;
const thread = {
  id: "thread-1",
  project_id: "p1",
  title: "Fix login redirect",
  engine: "claude",
  model: null,
  cwd: "/",
  worktree: null,
  skill_profile: null,
  active_run: null,
  last_run_state: null,
  created_at: "2026-11-20T10:00:00Z",
  updated_at: "2026-12-20T10:00:00Z",
} as Thread;

function Host({ issue }: { issue: IssueDetail }) {
  const [open, setOpen] = useState(false);
  return (
    <div>
      <button type="button" onClick={() => setOpen(true)}>Start a thread</button>
      {open ? <StartThreadDialog issue={issue} onClose={() => setOpen(false)} /> : null}
    </div>
  );
}

async function openFromTrigger(user: ReturnType<typeof userEvent.setup>, issue: IssueDetail) {
  render(<Host issue={issue} />);
  const opener = screen.getByRole("button", { name: "Start a thread" });
  opener.focus();
  await user.keyboard("{Enter}");
  const dialog = await screen.findByRole("dialog", { name: `Start a thread from ${issue.display_key}` });
  return { opener, dialog };
}

beforeEach(() => {
  resetIssueLinks();
  window.location.hash = "";
  useWorkspace.setState({
    projects: { data: [project], error: null, loading: false },
    threads: { "thread-1": thread },
  });
});

afterEach(() => {
  setIssuesApi(null);
  vi.restoreAllMocks();
});

it("restores focus to First message after keyboard Try again, preserves separate drafts, and returns focus to opener", async () => {
  const mock = createIssuesMock();
  mock.failNext("draft");
  setIssuesApi(mock);
  const issue = await mock.get(issueFixtures()[0]!);
  const user = userEvent.setup();

  const { opener, dialog } = await openFromTrigger(user, issue);
  const retry = await within(dialog).findByRole("button", { name: "Try again" });
  const message = within(dialog).getByRole("textbox", { name: "First message" }) as HTMLTextAreaElement;
  expect(message).toHaveAttribute("readonly");
  expect(within(dialog).getByRole("button", { name: "Start thread" })).toBeDisabled();

  retry.focus();
  expect(retry).toHaveFocus();
  await user.keyboard("{Enter}");

  await waitFor(() => expect(within(dialog).queryByRole("button", { name: "Try again" })).toBeNull());
  expect(message).not.toHaveAttribute("readonly");
  expect(message).toHaveFocus();
  expect(message.value).toContain(`Work on ${issue.display_key}`);

  await user.clear(message);
  await user.type(message, " ");
  expect(within(dialog).getByRole("button", { name: "Start thread" })).toBeDisabled();
  await user.clear(message);
  await user.type(message, "Fixture draft");

  const briefToggle = within(dialog).getByRole("checkbox", { name: "Investigation brief" });
  await user.click(briefToggle);
  expect(message.value).toContain("Investigate this issue.");
  await user.clear(message);
  await user.type(message, "Fixture brief");

  await user.click(briefToggle);
  expect(message.value).toBe("Fixture draft");
  await user.click(briefToggle);
  expect(message.value).toBe("Fixture brief");
  expect(mock.writes).toEqual([]);

  fireEvent(dialog, new Event("cancel", { cancelable: true }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(opener).toHaveFocus();
});

it("restores focus to First message after pointer Try again and stays inside the open dialog", async () => {
  const mock = createIssuesMock();
  mock.failNext("draft");
  setIssuesApi(mock);
  const issue = await mock.get(issueFixtures()[0]!);
  const user = userEvent.setup();

  const { opener, dialog } = await openFromTrigger(user, issue);
  const retry = await within(dialog).findByRole("button", { name: "Try again" });
  const message = within(dialog).getByRole("textbox", { name: "First message" }) as HTMLTextAreaElement;

  await user.click(retry);

  await waitFor(() => expect(within(dialog).queryByRole("button", { name: "Try again" })).toBeNull());
  expect(message).not.toHaveAttribute("readonly");
  expect(message).toHaveFocus();
  expect(mock.writes).toEqual([]);

  await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(opener).toHaveFocus();
});

function setupDelayedRetry(mock: ReturnType<typeof createIssuesMock>) {
  const realDraft = mock.draft.bind(mock);
  let calls = 0;
  let release!: () => Promise<void>;
  mock.draft = (target, signal) => {
    calls += 1;
    if (calls === 1) return Promise.reject(new ApiFailure("tracker_unavailable", "Initial failure.", 502));
    return new Promise((resolve) => {
      release = async () => {
        resolve(await realDraft(target, signal));
      };
    });
  };
  return {
    resetCalls: () => { calls = 0; },
    release: () => release(),
  };
}

it("keeps focus on Try again across a repeated failure and moves focus to First message when a subsequent retry succeeds", async () => {
  const mock = createIssuesMock();
  const realDraft = mock.draft.bind(mock);
  let calls = 0;
  mock.draft = (target, signal) => {
    calls += 1;
    if (calls === 1) return Promise.reject(new ApiFailure("tracker_unavailable", "First draft failure.", 502));
    if (calls === 2) return Promise.reject(new ApiFailure("tracker_unavailable", "Second draft failure.", 502));
    return realDraft(target, signal);
  };
  setIssuesApi(mock);
  const issue = await mock.get(issueFixtures()[0]!);
  const user = userEvent.setup();

  const { dialog } = await openFromTrigger(user, issue);
  expect(await within(dialog).findByText(/First draft failure\./)).toBeVisible();
  const retry = within(dialog).getByRole("button", { name: "Try again" });

  retry.focus();
  await user.keyboard("{Enter}");

  expect(await within(dialog).findByText(/Second draft failure\./)).toBeVisible();
  expect(calls).toBe(2);
  expect(within(dialog).getByRole("button", { name: "Try again" })).toHaveFocus();

  await user.keyboard("{Enter}");

  await waitFor(() => expect(within(dialog).queryByRole("button", { name: "Try again" })).toBeNull());
  expect(within(dialog).getByRole("textbox", { name: "First message" })).toHaveFocus();
});

it("respects a deliberate focus move to Cancel or Investigation brief while a retry request is in flight", async () => {
  const mock = createIssuesMock();
  const delayed = setupDelayedRetry(mock);
  setIssuesApi(mock);
  const issue = await mock.get(issueFixtures()[0]!);
  const user = userEvent.setup();

  const { dialog } = await openFromTrigger(user, issue);
  const retry = await within(dialog).findByRole("button", { name: "Try again" });
  retry.focus();
  await user.keyboard("{Enter}");

  const cancel = within(dialog).getByRole("button", { name: "Cancel" });
  cancel.focus();
  expect(cancel).toHaveFocus();

  await act(async () => { await delayed.release(); });
  await waitFor(() => expect(within(dialog).queryByRole("button", { name: "Try again" })).toBeNull());
  expect(cancel).toHaveFocus();

  // Also check moving focus to Investigation brief checkbox during a second slow retry.
  delayed.resetCalls();
  await user.click(cancel);
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());

  await user.keyboard("{Enter}");
  const reopened = await screen.findByRole("dialog", { name: `Start a thread from ${issue.display_key}` });
  const retryAgain = await within(reopened).findByRole("button", { name: "Try again" });
  retryAgain.focus();
  await user.keyboard("{Enter}");

  const briefToggle = within(reopened).getByRole("checkbox", { name: "Investigation brief" });
  await user.click(briefToggle);
  expect(briefToggle).toHaveFocus();

  await act(async () => { await delayed.release(); });
  await waitFor(() => expect(within(reopened).queryByRole("button", { name: "Try again" })).toBeNull());
  expect(briefToggle).toHaveFocus();
});

it("returns focus to the opener without stray focus if closed while a retry request is in flight", async () => {
  const mock = createIssuesMock();
  const delayed = setupDelayedRetry(mock);
  setIssuesApi(mock);
  const issue = await mock.get(issueFixtures()[0]!);
  const user = userEvent.setup();

  const { opener, dialog } = await openFromTrigger(user, issue);
  const retry = await within(dialog).findByRole("button", { name: "Try again" });
  retry.focus();
  await user.keyboard("{Enter}");

  fireEvent(dialog, new Event("cancel", { cancelable: true }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(opener).toHaveFocus();

  await act(async () => { await delayed.release(); });
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(opener).toHaveFocus();
  expect(mock.writes).toEqual([]);
});
