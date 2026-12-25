import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createIssuesMock } from "../../../../mock/issues";
import { ApiFailure, NETWORK_ERROR } from "../../../api/client";
import type { Project, Thread } from "../../../api/types";
import { useWorkspace } from "../../../product/state/workspace";
import { QueueScope } from "../../../lib/useQueueReturn";
import { setViewportWidth } from "../../../test-support";
import { IssuesPage } from "../list/IssuesPage";
import { IssueDetail } from "./IssueDetail";
import { setIssuesApi } from "../api";
import { resetIssueLinks } from "../model/links";

const project = { id: "p1", name: "orbyn-engineering", path: "/work/orbyn" } as Project;
const thread = { id: "thread-1", project_id: "p1", title: "Fix login redirect", engine: "claude", cwd: "/", worktree: null } as Thread;
const ISSUE = "#/issues/github/orbyn-dev%2Forbyn-engineering/412";

beforeEach(() => {
  resetIssueLinks();
  useWorkspace.setState({ projects: { data: [project], error: null, loading: false }, threads: { "thread-1": thread } });
});
afterEach(() => { setIssuesApi(null); window.location.hash = ""; vi.restoreAllMocks(); });

const open = () => { window.location.hash = ISSUE; return render(<IssuesPage />); };
const box = async () => (await screen.findByRole("textbox", { name: "Comment" })) as HTMLTextAreaElement;
const commentButton = () => screen.getByRole("button", { name: "Comment" });

it("shows the comments as the activity so far and posts one comment with one write", async () => {
  const mock = createIssuesMock();
  setIssuesApi(mock);
  const user = userEvent.setup();
  open();
  // The tracker's comments are the activity, oldest first, under the description.
  expect(await screen.findByText("Reproduced. The redirect reads", { exact: false })).toBeVisible();
  expect(screen.getByText("The picker has the same problem", { exact: false })).toBeVisible();
  expect(screen.getAllByRole("article")).toHaveLength(3);
  const area = await box();
  // An untouched box is not a mistake, and there is nothing to send.
  expect(commentButton()).toBeDisabled();
  expect(screen.queryByRole("alert")).toBeNull();
  await user.type(area, "Fixed on main.");
  expect(commentButton()).toBeEnabled();
  await user.click(commentButton());
  await waitFor(() => expect(area.value).toBe(""));
  expect(mock.writes).toEqual(["comment:412:Fixed on main."]);
  // The comment the service answered joins the activity, after the tracker's own.
  await waitFor(() => expect(screen.getAllByRole("article")).toHaveLength(4));
  expect(screen.getAllByRole("article")[3]).toHaveTextContent("Fixed on main.");
});

it("one click is one write: a second click while it is in flight sends nothing", async () => {
  const mock = createIssuesMock({ delayMs: 30 });
  setIssuesApi(mock);
  const user = userEvent.setup();
  open();
  await user.type(await box(), "Once");
  await user.dblClick(commentButton());
  await waitFor(() => expect(mock.writes).toEqual(["comment:412:Once"]));
});

it("two submits in the same tick are one write: the page's own guard refuses the second, whatever the button shows", async () => {
  const mock = createIssuesMock({ delayMs: 30 });
  setIssuesApi(mock);
  const user = userEvent.setup();
  open();
  await user.type(await box(), "Once");
  const form = screen.getByRole("form", { name: "Comment" });
  // Both fire before React re-renders the busy button, as Enter held down or a double submit can.
  act(() => { fireEvent.submit(form); fireEvent.submit(form); });
  await waitFor(() => expect(mock.writes).toEqual(["comment:412:Once"]));
  await new Promise((done) => setTimeout(done, 80));
  expect(mock.writes).toEqual(["comment:412:Once"]);
});

it("sends the comment exactly as typed: the contract refuses a blank body and does not trim a real one", async () => {
  const mock = createIssuesMock();
  setIssuesApi(mock);
  const user = userEvent.setup();
  open();
  await user.type(await box(), "  hi  ");
  await user.click(commentButton());
  await waitFor(() => expect(mock.writes).toEqual(["comment:412:  hi  "]));
});

it("a failed write loses nothing: the draft stays, the form says nothing changed, and the retry works", async () => {
  const mock = createIssuesMock();
  setIssuesApi(mock);
  vi.spyOn(mock, "comment").mockRejectedValueOnce(new ApiFailure("invalid", "Comment rejected.", 422));
  const user = userEvent.setup();
  open();
  const area = await box();
  await user.type(area, "My careful reply");
  await user.click(commentButton());
  expect(await screen.findByRole("alert")).toHaveTextContent("Comment rejected. Nothing changed.");
  expect(area).toHaveValue("My careful reply");
  await user.click(commentButton());
  await waitFor(() => expect(area.value).toBe(""));
  expect(screen.getByText("My careful reply")).toBeVisible();
});

it("a blank comment sends nothing, and the empty mistake is said only after something was typed", async () => {
  const mock = createIssuesMock();
  setIssuesApi(mock);
  const user = userEvent.setup();
  open();
  const area = await box();
  expect(screen.queryByRole("alert")).toBeNull();
  expect(commentButton()).toBeDisabled();
  await user.type(area, "   ");
  expect(screen.getByRole("alert")).toHaveTextContent("The comment cannot be empty.");
  expect(commentButton()).toBeDisabled();
  await user.click(commentButton());
  expect(mock.writes).toEqual([]);
});

it("refuses a comment over 64 KiB before sending anything", async () => {
  const mock = createIssuesMock();
  setIssuesApi(mock);
  open();
  const area = await box();
  fireEvent.change(area, { target: { value: "x".repeat(65_537) } });
  expect(screen.getByRole("alert")).toHaveTextContent("The comment is over 64 KiB.");
  expect(commentButton()).toBeDisabled();
  // At the limit it may go.
  fireEvent.change(area, { target: { value: "x".repeat(65_536) } });
  expect(screen.queryByRole("alert")).toBeNull();
  expect(commentButton()).toBeEnabled();
  expect(mock.writes).toEqual([]);
});

it("a first write that meets 'no such route' disables the comment box with calm neutral copy and no Planned badge: no success is shown", async () => {
  const mock = createIssuesMock({ noComment: true });
  setIssuesApi(mock);
  const user = userEvent.setup();
  open();
  await user.type(await box(), "Trying anyway");
  await user.click(commentButton());
  expect(await screen.findByText("Commenting is not available in this version.")).toBeVisible();
  expect(screen.queryByText("Planned")).toBeNull();
  expect(commentButton()).toBeDisabled();
  expect(await box()).toBeDisabled();
  expect(mock.writes).toEqual(["comment:412:Trying anyway"]);
  await user.click(commentButton());
  expect(mock.writes).toEqual(["comment:412:Trying anyway"]);
});

it("restores an unposted comment when returning to the issue in this queue", async () => {
  const mock = createIssuesMock();
  setIssuesApi(mock);
  window.location.hash = ISSUE;
  const view = render(<QueueScope><IssuesPage /></QueueScope>);
  fireEvent.change(await box(), { target: { value: "Keep this note" } });
  view.rerender(<QueueScope>{null}</QueueScope>);
  view.rerender(<QueueScope><IssuesPage /></QueueScope>);
  expect(await box()).toHaveValue("Keep this note");
  expect(mock.writes).toEqual([]);
});

it.each(["success", "failure"])("keeps a pending comment locked across A → B → A and reconciles %s", async (result) => {
  setViewportWidth(1400);
  const mock = createIssuesMock();
  const post = mock.comment;
  let release!: () => void;
  const pending = new Promise<void>((resolve) => { release = resolve; });
  const comment = vi.spyOn(mock, "comment").mockImplementationOnce(async (...args) => {
    await pending;
    if (result === "failure") mock.failNext("comment");
    else await mock.update(args[0], { title: "Updated elsewhere during the post" });
    return post(...args);
  });
  setIssuesApi(mock);
  const user = userEvent.setup();
  window.location.hash = ISSUE;
  render(<QueueScope><IssuesPage /></QueueScope>);
  const select = async (name: string) => {
    await user.click(await screen.findByRole("button", { name }));
    await screen.findByRole("heading", { name });
  };
  await user.type(await box(), "One reply");
  await user.click(commentButton());
  await select("Project icon picker is not reachable by keyboard");
  await user.type(await box(), "Other draft");
  await select("Login sends people back to /home");
  expect(await box()).toHaveValue("One reply");
  fireEvent.submit(screen.getByRole("form", { name: "Comment" }));
  expect(comment).toHaveBeenCalledTimes(1);
  expect(await box()).toBeDisabled();
  await act(async () => { release(); });
  if (result === "failure") {
    expect(await screen.findByRole("alert")).toHaveTextContent("No matching comment is visible yet.");
    expect(await box()).toHaveValue("One reply");
    await user.click(commentButton());
  }
  await waitFor(() => expect(screen.getByRole("textbox", { name: "Comment" })).toHaveValue(""));
  expect(await screen.findByText("One reply")).toBeVisible();
  if (result === "success") {
    expect(await screen.findByRole("heading", { name: "Updated elsewhere during the post" })).toBeVisible();
  }
  expect(comment).toHaveBeenCalledTimes(result === "failure" ? 2 : 1);
  await select("Project icon picker is not reachable by keyboard");
  expect(await box()).toHaveValue("Other draft");
});

it("keeps drafts separate for the same tracker, scope and number on different hosts", async () => {
  setIssuesApi(createIssuesMock());
  const view = (host: string) => (
    <QueueScope>
      <IssueDetail key={host} host={host} tracker="github" scope="orbyn-dev/orbyn-engineering" issueKey="412" />
    </QueueScope>
  );
  const { rerender } = render(view("first.example"));
  fireEvent.change(await box(), { target: { value: "First host only" } });
  rerender(view("second.example"));
  expect(await box()).toHaveValue("");
  fireEvent.change(await box(), { target: { value: "Second host only" } });
  rerender(view("first.example"));
  expect(await box()).toHaveValue("First host only");
});

it.each([false, true])("rechecks a lost reply without repeating a committed POST (first read fails: %s)", async (failRead) => {
  const mock = createIssuesMock();
  const post = mock.comment;
  const comment = vi.spyOn(mock, "comment").mockImplementationOnce(async (...args) => {
    await post(...args);
    if (failRead) mock.failNext("get");
    throw new ApiFailure(NETWORK_ERROR, "Connection lost.", 0);
  });
  setIssuesApi(mock);
  const user = userEvent.setup();
  open();
  const area = await box();
  await user.type(area, "Do not repeat this");
  await user.click(commentButton());
  const check = await screen.findByRole("button", { name: "Check again" });
  expect(screen.getByRole("alert")).not.toHaveTextContent("Nothing changed.");
  expect(area).toHaveValue("Do not repeat this");
  await user.click(check);
  expect(await screen.findByText(/A matching comment appeared/)).toBeVisible();
  expect(screen.getAllByRole("article").at(-1)).toHaveTextContent("Do not repeat this");
  expect(area).toHaveValue("Do not repeat this");
  expect(comment).toHaveBeenCalledTimes(1);
});

it.each([false, true])("keeps a resize selection unless focus moved during the detail read (moved %s)", async (moved) => {
  setViewportWidth(1400);
  const mock = createIssuesMock();
  setIssuesApi(mock);
  window.location.hash = ISSUE;
  const page = () => <QueueScope><button data-sidebar-toggle>Show sidebar</button><IssuesPage /></QueueScope>;
  const view = render(page());
  const original = await box();
  fireEvent.change(original, { target: { value: "One reply" } });
  original.focus();
  original.setSelectionRange(1, 5, "backward");
  let release!: () => void;
  const pending = new Promise<void>((resolve) => { release = resolve; });
  const read = mock.get;
  const get = vi.spyOn(mock, "get").mockImplementationOnce(async (...args) => {
    await pending;
    return read(...args);
  });
  setViewportWidth(375);
  view.rerender(page());
  await waitFor(() => expect(get).toHaveBeenCalled());
  const toggle = screen.getByRole("button", { name: "Show sidebar" });
  const replacement = await box();
  expect(replacement).not.toBe(original);
  expect(replacement).toHaveFocus();
  expect([replacement.selectionStart, replacement.selectionEnd, replacement.selectionDirection]).toEqual([1, 5, "backward"]);
  expect(commentButton()).toBeDisabled();
  fireEvent.submit(replacement.closest("form")!);
  expect(mock.writes).toEqual([]);
  const user = userEvent.setup();
  if (moved) await user.click(toggle);
  else await user.keyboard("ur r");
  await act(async () => { release(); });
  await waitFor(() => expect(commentButton()).toBeEnabled());
  expect(await box()).toBe(replacement);
  expect(mock.writes).toEqual([]);
  if (moved) expect(toggle).toHaveFocus();
  else {
    expect(replacement).toHaveFocus();
    expect(replacement).toHaveValue("Our reply");
    expect(replacement.selectionStart).toBe(5);
  }
});

it("allows typing but blocks a comment on a cached issue until the fresh read succeeds", async () => {
  const mock = createIssuesMock();
  setIssuesApi(mock);
  const cached = () => (
    <QueueScope>
      <IssueDetail tracker="github" scope="orbyn-dev/orbyn-engineering" issueKey="412" cacheScope="comment-refresh" />
    </QueueScope>
  );
  const { rerender } = render(cached());
  fireEvent.change(await box(), { target: { value: "Local draft" } });
  rerender(<QueueScope>{null}</QueueScope>);
  const get = mock.get;
  let release!: () => void;
  const gate = new Promise<void>((resolve) => { release = resolve; });
  vi.spyOn(mock, "get").mockImplementationOnce(async (...args) => {
    await gate;
    return get(...args);
  });
  rerender(cached());
  const field = await box();
  expect(field).toHaveValue("Local draft");
  expect(field).toBeEnabled();
  fireEvent.change(field, { target: { value: "Updated draft" } });
  expect(commentButton()).toBeDisabled();
  fireEvent.submit(field.closest("form")!);
  expect(mock.writes).toEqual([]);
  await act(async () => { release(); });
  await waitFor(() => expect(commentButton()).toBeEnabled());
  expect(await box()).toHaveValue("Updated draft");
  expect(mock.writes).toEqual([]);
});

it.each([
  { status: 404, code: "not_found", message: "No such issue.", hint: "This issue isn’t available. Your draft is kept here so you can copy it.", retryable: false },
  { status: 409, code: "wrong_issue", message: "This answer belongs to another issue.", hint: "Retry loading the issue to post.", retryable: true },
])("replaces the loading hint on a failed resize reload ($status) without nesting .iss-main", async ({ status, code, message, hint, retryable }) => {
  setViewportWidth(1400);
  const mock = createIssuesMock();
  setIssuesApi(mock);
  window.location.hash = ISSUE;
  const page = () => <QueueScope><button data-sidebar-toggle>Show sidebar</button><IssuesPage /></QueueScope>;
  const view = render(page());
  const original = await box();
  expect(view.container.querySelectorAll(".iss-main")).toHaveLength(1);
  expect(view.container.querySelector(".iss-main .iss-main")).toBeNull();
  fireEvent.change(original, { target: { value: "Unsaved reply" } });
  original.focus();

  let fail!: (error: ApiFailure) => void;
  const pending = new Promise<never>((_, reject) => { fail = reject; });
  const get = vi.spyOn(mock, "get").mockImplementationOnce(() => pending);
  setViewportWidth(375);
  view.rerender(page());
  await waitFor(() => expect(get).toHaveBeenCalled());
  expect(await screen.findByText("You can post once this issue loads.")).toBeVisible();

  await act(async () => { fail(new ApiFailure(code, message, status)); });
  expect(await screen.findByRole("alert")).toBeVisible();
  expect(screen.queryByText("You can post once this issue loads.")).toBeNull();
  expect(await box()).toHaveValue("Unsaved reply");
  expect(screen.getByRole("status")).toHaveTextContent(hint);
  expect(commentButton()).toBeDisabled();

  if (retryable) {
    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(commentButton()).toBeEnabled());
    expect(await box()).toHaveValue("Unsaved reply");
    expect(screen.queryByRole("status")).toBeNull();
    expect(view.container.querySelectorAll(".iss-main")).toHaveLength(1);
    expect(view.container.querySelector(".iss-main .iss-main")).toBeNull();
  } else {
    fireEvent.change(await box(), { target: { value: "" } });
    expect(screen.queryByRole("textbox", { name: "Comment" })).toBeNull();
  }
});
