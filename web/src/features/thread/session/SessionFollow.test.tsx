import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { SessionPlan } from "../../../generated/SessionPlan";
import { installMockFetch } from "../../../test-support";
import { SessionFollowTitle, useSessionFollow } from "./SessionFollow";
import { ThreadHeaderMenu } from "../header/ThreadHeaderMenu";
import * as operations from "../api";

const path = "/api/threads/t-done/session-plan";
const plan: SessionPlan = {
  id: "", title: "Invoice exports", markdown: "Private plan notes", constraints: "",
  steps: [
    { id: "dates", title: "Check dates", completed: true },
    { id: "csv", title: "Verify download", completed: false },
  ],
};
let mock: ReturnType<typeof installMockFetch>;
beforeEach(() => { mock = installMockFetch(); });
afterEach(() => { vi.restoreAllMocks(); });

function Header({ id = "t-done", project = "p-app", narrow = false }: {
  id?: string; project?: string | null; narrow?: boolean;
}) {
  const summary = useSessionFollow(id, project);
  const thread = mock.threads.find((item) => item.id === id)!;
  return <>
    <SessionFollowTitle thread={thread} summary={summary} narrow={narrow} />
    {narrow && <ThreadHeaderMenu thread={thread} sessionHint={summary} />}
  </>;
}

it("opens Session from a saved checklist and follows revisions and detach without a remount", async () => {
  const user = userEvent.setup();
  render(<Header />);
  await waitFor(() => expect(fetch).toHaveBeenCalled());
  expect(screen.queryByRole("button")).toBeNull();
  await act(async () => { await operations.updateSessionPlan("t-done", { expected_revision: 0, plan }); });
  const line = await screen.findByRole("button", { name: "Open Session · Invoice exports · 1/2 · Verify download" });
  expect(screen.queryByText(plan.markdown)).toBeNull();
  await user.click(line);
  const dialog = await screen.findByRole("dialog");
  expect(await within(dialog).findByText("1 of 2 complete")).toBeVisible();
  await user.click(within(dialog).getByRole("button", { name: "Revise plan" }));
  await user.click(screen.getByRole("checkbox", { name: "Complete step 2" }));
  await user.click(screen.getByRole("button", { name: "Save revision" }));
  expect(await screen.findByText("Invoice exports · 2/2 · All steps checked")).toBeInTheDocument();
  await user.keyboard("{Escape}");
  await act(async () => { await operations.updateSessionPlan("t-done", { expected_revision: 2, plan: null }); });
  await waitFor(() => expect(screen.queryByText(/Invoice exports ·/)).toBeNull());
});

it("uses the existing Session menu on a phone, including when there is no checklist", async () => {
  const user = userEvent.setup();
  mock.handle("POST", path, { expected_revision: 0, plan: { ...plan, steps: [] } });
  render(<Header narrow />);
  expect(await screen.findByText("Invoice exports")).toBeVisible();
  expect(screen.getAllByRole("button")).toHaveLength(1);
  expect(screen.getByRole("button", { name: "Thread menu" })).toHaveAttribute("aria-description", "Session · Invoice exports");
  await user.click(screen.getByRole("button", { name: "Thread menu" }));
  const entry = await screen.findByRole("menuitem", { name: "Session" });
  expect(entry).toHaveTextContent("Invoice exports");
  await user.click(entry);
  expect(await screen.findByText("Current revision 1")).toBeVisible();
});

it("rejects late reads across moves, thread changes and unavailable projects", async () => {
  let finish!: () => void;
  const read = vi.spyOn(operations, "readSessionPlan")
    .mockResolvedValueOnce({ revision: 1, plan })
    .mockImplementationOnce(() => new Promise((resolve) => { finish = () => resolve({ revision: 2, plan }); }))
    .mockResolvedValueOnce({ revision: 0, plan: null });
  const view = render(<Header />);
  expect(await screen.findByText(/Invoice exports ·/)).toBeVisible();
  view.rerender(<Header project="moved" />);
  expect(screen.queryByText(/Invoice exports ·/)).toBeNull();
  view.rerender(<Header id="t-approval" />);
  await act(async () => { finish(); });
  expect(screen.queryByText(/Invoice exports ·/)).toBeNull();
  view.rerender(<Header project={null} />);
  expect(read).toHaveBeenCalledTimes(3);
});

it("lets the person reopen Session after a failed read and hides inaccessible reports", async () => {
  const user = userEvent.setup();
  mock.fail(path, 1, 503, "unavailable", "Unavailable");
  const view = render(<Header />);
  await user.click(await screen.findByRole("button", { name: "Open Session · Plan unavailable" }));
  expect(await screen.findByText("No plan attached")).toBeVisible();
  view.unmount();
  mock.fail(path, 1, 403, "forbidden", "Private");
  render(<Header />);
  await waitFor(() => expect(vi.mocked(fetch).mock.calls.filter(([url]) => url === path)).toHaveLength(3));
  expect(screen.queryByRole("button")).toBeNull();
});

it("re-reads only the affected thread after another editor wins a save", async () => {
  const planRead = vi.spyOn(operations, "readSessionPlan");
  render(<Header />);
  const reads = () => vi.mocked(fetch).mock.calls.filter(([url, init]) => url === path && (init?.method ?? "GET") === "GET");
  await waitFor(() => expect(reads()).toHaveLength(1));
  await act(async () => { await operations.updateSessionPlan("t-approval", { expected_revision: 0, plan }); });
  expect(reads()).toHaveLength(1);
  mock.handle("POST", path, { expected_revision: 0, plan });
  await act(async () => {
    await expect(operations.updateSessionPlan("t-done", { expected_revision: 0, plan: null })).rejects.toMatchObject({ status: 409 });
  });
  expect(await screen.findByText("Invoice exports · 1/2 · Verify download")).toBeVisible();
  expect(reads()).toHaveLength(2);
  await act(async () => {
    await operations.updateSessionPlan("t-done", { expected_revision: 1, plan: null });
  });
  await waitFor(() => expect(screen.queryByText(/Invoice exports ·/)).toBeNull());
  expect(reads()).toHaveLength(3);
  expect(planRead.mock.calls.map(([, , options]) => options?.share)).toEqual([true, false, false]);
});

it.each(["menu", "follow"])("keeps a draft and its conflict choice across layout changes from the %s", async (entry) => {
  const user = userEvent.setup();
  mock.handle("POST", path, { expected_revision: 0, plan });
  const thread = mock.threads.find((item) => item.id === "t-done")!;
  const header = (narrow: boolean) => <>
    <SessionFollowTitle thread={thread} summary={plan.title} narrow={narrow} />
    <ThreadHeaderMenu thread={thread} sessionHint={narrow ? plan.title : null} />
  </>;
  const startsNarrow = entry === "menu";
  const view = render(header(startsNarrow));
  if (startsNarrow) {
    expect(screen.queryByRole("button", { name: "Session" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Thread menu" }));
    await user.click(await screen.findByRole("menuitem", { name: "Session" }));
  } else {
    await user.click(screen.getByRole("button", { name: "Open Session · Invoice exports" }));
  }
  await user.click(await screen.findByRole("button", { name: "Revise plan" }));
  const title = screen.getByLabelText("Title");
  await user.type(title, " draft");
  view.rerender(header(!startsNarrow));
  expect(screen.getByLabelText("Title")).toBe(title);
  expect(title).toHaveValue("Invoice exports draft");
  const saved = mock.handle("GET", path).body as { plan: SessionPlan };
  mock.handle("POST", path, { expected_revision: 1, plan: { ...saved.plan, title: "Other version" } });
  await user.click(screen.getByRole("button", { name: "Save revision" }));
  await user.click(await screen.findByRole("button", { name: "Review combined draft" }));
  const choice = screen.getByRole("radio", { name: "Your draft" });
  await user.click(choice);
  view.rerender(header(startsNarrow));
  view.rerender(header(!startsNarrow));
  expect(screen.getByRole("radio", { name: "Your draft" })).toBe(choice);
  expect(choice).toBeChecked();
  await user.click(screen.getByRole("button", { name: "Use combined draft" }));
  expect(screen.getByLabelText("Title")).toHaveValue("Invoice exports draft");
  expect(mock.handle("GET", path).body).toMatchObject({ revision: 2, plan: { title: "Other version" } });
});

it("omits plan.title from the subtitle when it matches thread.title (trimmed, case-insensitive) and keeps distinct plan titles", () => {
  const thread = { id: "t-match", title: "  Explain how the event log resumes  " };
  const view = render(
    <SessionFollowTitle
      thread={thread}
      summary="explain how the event log resumes · 3/10 · Trace replay from the last recorded event"
      narrow={false}
    />,
  );
  const matchingBtn = screen.getByRole("button", {
    name: "Open Session · 3/10 · Trace replay from the last recorded event",
  });
  expect(matchingBtn).toHaveTextContent("3/10 · Trace replay from the last recorded event");
  expect(matchingBtn).not.toHaveTextContent(/explain how the event log resumes/i);

  view.rerender(
    <SessionFollowTitle
      thread={thread}
      summary="Invoice exports · 1/2 · Verify download"
      narrow={false}
    />,
  );
  const distinctBtn = screen.getByRole("button", {
    name: "Open Session · Invoice exports · 1/2 · Verify download",
  });
  expect(distinctBtn).toHaveTextContent("Invoice exports · 1/2 · Verify download");

  view.rerender(
    <SessionFollowTitle
      thread={thread}
      summary="EXPLAIN HOW THE EVENT LOG RESUMES"
      narrow={false}
    />,
  );
  const exactMatchBtn = screen.getByRole("button", { name: "Open Session · Session plan" });
  expect(exactMatchBtn).toHaveTextContent("Session plan");

  view.rerender(
    <SessionFollowTitle
      thread={{ id: "t-empty", title: "" }}
      summary="Invoice exports · 1/2 · Verify download"
      narrow={false}
    />,
  );
  const emptyTitleBtn = screen.getByRole("button", {
    name: "Open Session · Invoice exports · 1/2 · Verify download",
  });
  expect(emptyTitleBtn).toHaveTextContent("Invoice exports · 1/2 · Verify download");
});
