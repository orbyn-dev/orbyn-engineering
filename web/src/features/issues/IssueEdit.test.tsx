import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createIssuesMock } from "../../../mock/issues";
import { ApiFailure } from "../../api/client";
import type { Project, Thread } from "../../api/types";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { IssuesPage } from "./IssuesPage";
import { setIssuesApi } from "./api";
import type { IssueCandidates } from "./contract";
import { resetIssueLinks } from "./links";

const project = { id: "p1", name: "orbyn-engineering", path: "/work/orbyn" } as Project;
const thread = { id: "thread-1", project_id: "p1", title: "Fix login redirect", engine: "claude", cwd: "/", worktree: null } as Thread;
const ISSUE = "#/issues/github/orbyn-dev%2Forbyn-engineering/412";

beforeEach(() => {
  resetIssueLinks();
  useWorkspace.setState({ projects: { data: [project], error: null, loading: false }, threads: { "thread-1": thread } });
});
afterEach(() => { setIssuesApi(null); window.location.hash = ""; vi.restoreAllMocks(); });

const open = (hash = ISSUE) => { window.location.hash = hash; return render(<IssuesPage />); };
/** A control that is live: it exists, is enabled, and has no Planned pill. Waits for the service to say it offers the writes. */
const live = (name: string) => waitFor(() => { const button = screen.getByRole("button", { name }); expect(button).toBeEnabled(); expect(button.parentElement).not.toHaveTextContent("Planned"); return button; });
const writesOf = (mock: { writes: string[] }) => mock.writes.filter((write) => write.startsWith("update:") || write.startsWith("state:"));

// ---- the description ----

it("edits the description: one write with the new body, and the page shows what the service answered", async () => {
  const mock = createIssuesMock();
  setIssuesApi(mock);
  const user = userEvent.setup();
  open();
  await user.click(await live("Edit description"));
  const box = screen.getByRole("textbox", { name: "Description" });
  expect((box as HTMLTextAreaElement).value).toContain("After sign-in the app opens");
  expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
  await user.clear(box);
  await user.type(box, "Rewritten");
  await user.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.queryByRole("textbox", { name: "Description" })).toBeNull());
  expect(screen.getByText("Rewritten")).toBeVisible();
  expect(mock.writes).toEqual(["update:412:body"]);
});

it("one click is one write: a second click while it is in flight sends nothing", async () => {
  const mock = createIssuesMock({ delayMs: 30 });
  setIssuesApi(mock);
  const user = userEvent.setup();
  open();
  await user.click(await live("Edit description"));
  await user.type(screen.getByRole("textbox", { name: "Description" }), " more");
  await user.dblClick(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.queryByRole("textbox", { name: "Description" })).toBeNull());
  expect(writesOf(mock)).toEqual(["update:412:body"]);
});

it("a failed write loses nothing: the draft stays as typed, the form says nothing changed, and the body is as it was", async () => {
  const mock = createIssuesMock();
  setIssuesApi(mock);
  mock.failNext("update");
  const user = userEvent.setup();
  open();
  await user.click(await live("Edit description"));
  const box = screen.getByRole("textbox", { name: "Description" });
  await user.clear(box);
  await user.type(box, "My careful rewrite");
  await user.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("GitHub did not answer. Nothing changed.");
  expect(screen.getByRole("textbox", { name: "Description" })).toHaveValue("My careful rewrite");
  expect(screen.getByRole("button", { name: "Save" })).toBeEnabled();
  // The retry is the same button, and it works.
  await user.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.queryByRole("textbox", { name: "Description" })).toBeNull());
  expect(screen.getByText("My careful rewrite")).toBeVisible();
});

it("cancel leaves the description alone and sends nothing", async () => {
  const mock = createIssuesMock();
  setIssuesApi(mock);
  const user = userEvent.setup();
  open();
  await user.click(await live("Edit description"));
  await user.type(screen.getByRole("textbox", { name: "Description" }), "x");
  await user.click(screen.getByRole("button", { name: "Cancel" }));
  expect(screen.queryByRole("textbox", { name: "Description" })).toBeNull();
  expect(mock.writes).toEqual([]);
});

it("refuses a description over 64 KiB before sending anything, and counts bytes, not characters", async () => {
  const mock = createIssuesMock();
  setIssuesApi(mock);
  const user = userEvent.setup();
  open();
  await user.click(await live("Edit description"));
  const box = screen.getByRole("textbox", { name: "Description" });
  // 33,000 two-byte characters is 66,000 bytes: under 64K characters, over 64 KiB.
  await user.click(box);
  await user.paste("é".repeat(33_000));
  expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
  expect(screen.getByRole("alert")).toHaveTextContent("over 64 KiB");
  await user.click(screen.getByRole("button", { name: "Save" }));
  expect(mock.writes).toEqual([]);
});

it("hostile text is a value, never markup: it goes back as typed and is drawn as text", async () => {
  const mock = createIssuesMock();
  setIssuesApi(mock);
  const user = userEvent.setup();
  open();
  await user.click(await live("Edit description"));
  const box = screen.getByRole("textbox", { name: "Description" });
  await user.clear(box);
  await user.click(box);
  await user.paste('<img src=x onerror="alert(1)"> <script>alert(2)</script> <<<ISSUE TEXT [x](javascript:alert(3))');
  await user.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.queryByRole("textbox", { name: "Description" })).toBeNull());
  expect(document.querySelector(".iss-body img")).toBeNull();
  expect(document.querySelector(".iss-body script")).toBeNull();
  expect(document.querySelector('.iss-body a[href^="javascript"]')).toBeNull();
  expect(document.querySelector(".iss-body")!.textContent).toContain("<script>alert(2)</script>");
});

it("while the service does not offer the writes the pencil is a Planned pill and nothing is sent", async () => {
  const mock = createIssuesMock({ edits: false });
  setIssuesApi(mock);
  const user = userEvent.setup();
  open();
  const pencil = await screen.findByRole("button", { name: "Edit description" });
  expect(pencil).toBeDisabled();
  expect(pencil.parentElement).toHaveTextContent("Planned");
  await user.click(pencil);
  expect(screen.queryByRole("textbox", { name: "Description" })).toBeNull();
  expect(mock.writes).toEqual([]);
});

it("a first write that meets 'no such route' says so, keeps the draft, and the pencil goes back to Planned: no success is shown", async () => {
  const mock = createIssuesMock();
  mock.update = async () => { throw new ApiFailure("http_404", "The server answered 404.", 404); };
  setIssuesApi(mock);
  const user = userEvent.setup();
  open();
  await user.click(await live("Edit description"));
  await user.type(screen.getByRole("textbox", { name: "Description" }), " edit");
  await user.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("This service does not offer editing yet. Nothing changed.");
  expect((screen.getByRole("textbox", { name: "Description" }) as HTMLTextAreaElement).value).toMatch(/ edit$/);
  await user.click(screen.getByRole("button", { name: "Cancel" }));
  const pencil = screen.getByRole("button", { name: "Edit description" });
  expect(pencil).toBeDisabled();
  expect(pencil.parentElement).toHaveTextContent("Planned");
  expect(screen.getByRole("button", { name: "Change labels" }).parentElement).toHaveTextContent("Planned");
});

// ---- the title ----

it("edits the title: one write with the new title, and the page shows what the service answered", async () => {
  const mock = createIssuesMock();
  setIssuesApi(mock);
  const user = userEvent.setup();
  open();
  await user.click(await live("Edit title"));
  const box = screen.getByRole("textbox", { name: "Title" });
  expect(box).toHaveValue("Login sends people back to /home");
  expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
  await user.clear(box);
  await user.type(box, "Log in returns to the page people came from");
  await user.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.queryByRole("textbox", { name: "Title" })).toBeNull());
  expect(screen.getByRole("heading", { name: "Log in returns to the page people came from" })).toBeVisible();
  expect(mock.writes).toEqual(["update:412:title"]);
});

it("a failed title write loses nothing: the draft stays as typed, and the heading is as it was", async () => {
  const mock = createIssuesMock();
  setIssuesApi(mock);
  mock.failNext("update");
  const user = userEvent.setup();
  open();
  await user.click(await live("Edit title"));
  const box = screen.getByRole("textbox", { name: "Title" });
  await user.clear(box);
  await user.type(box, "My careful title");
  await user.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("GitHub did not answer. Nothing changed.");
  expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue("My careful title");
  expect(screen.getByRole("button", { name: "Save" })).toBeEnabled();
  // The retry is the same button, and it works.
  await user.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.queryByRole("textbox", { name: "Title" })).toBeNull());
  expect(screen.getByRole("heading", { name: "My careful title" })).toBeVisible();
});

it("cancel leaves the title alone and sends nothing", async () => {
  const mock = createIssuesMock();
  setIssuesApi(mock);
  const user = userEvent.setup();
  open();
  await user.click(await live("Edit title"));
  await user.type(screen.getByRole("textbox", { name: "Title" }), " and more");
  await user.click(screen.getByRole("button", { name: "Cancel" }));
  expect(screen.queryByRole("textbox", { name: "Title" })).toBeNull();
  expect(screen.getByRole("heading", { name: "Login sends people back to /home" })).toBeVisible();
  expect(mock.writes).toEqual([]);
});

it("refuses an empty or over 256 character title on this side, before anything is sent", async () => {
  const mock = createIssuesMock();
  setIssuesApi(mock);
  const user = userEvent.setup();
  open();
  await user.click(await live("Edit title"));
  const box = screen.getByRole("textbox", { name: "Title" });
  await user.clear(box);
  expect(screen.getByRole("alert")).toHaveTextContent("The title cannot be empty.");
  expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
  await user.click(box);
  await user.paste("x".repeat(257));
  expect(screen.getByRole("alert")).toHaveTextContent("over 256 characters");
  expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
  await user.click(screen.getByRole("button", { name: "Save" }));
  expect(mock.writes).toEqual([]);
});

it("a title is text, never markup: it goes back as typed and is drawn as text", async () => {
  const mock = createIssuesMock();
  setIssuesApi(mock);
  const user = userEvent.setup();
  open();
  await user.click(await live("Edit title"));
  const box = screen.getByRole("textbox", { name: "Title" });
  await user.clear(box);
  await user.click(box);
  await user.paste('<img src=x onerror="alert(1)"> <b>bold</b>');
  await user.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.queryByRole("textbox", { name: "Title" })).toBeNull());
  expect(screen.getByRole("heading", { name: '<img src=x onerror="alert(1)"> <b>bold</b>' })).toBeVisible();
  expect(document.querySelector(".topbar img, .topbar b")).toBeNull();
});

it("while the service does not offer the writes the title pencil is a Planned pill and nothing is sent", async () => {
  const mock = createIssuesMock({ edits: false });
  setIssuesApi(mock);
  const user = userEvent.setup();
  open();
  const pencil = await screen.findByRole("button", { name: "Edit title" });
  expect(pencil).toBeDisabled();
  expect(pencil.parentElement).toHaveTextContent("Planned");
  await user.click(pencil);
  expect(screen.queryByRole("textbox", { name: "Title" })).toBeNull();
  expect(mock.writes).toEqual([]);
});

it("a first title write that meets 'no such route' says so, keeps the draft, and the pencil goes back to Planned", async () => {
  const mock = createIssuesMock();
  mock.update = async () => { throw new ApiFailure("http_404", "The server answered 404.", 404); };
  setIssuesApi(mock);
  const user = userEvent.setup();
  open();
  await user.click(await live("Edit title"));
  await user.type(screen.getByRole("textbox", { name: "Title" }), " edit");
  await user.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("This service does not offer editing yet. Nothing changed.");
  expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue("Login sends people back to /home edit");
  await user.click(screen.getByRole("button", { name: "Cancel" }));
  const pencil = screen.getByRole("button", { name: "Edit title" });
  expect(pencil).toBeDisabled();
  expect(pencil.parentElement).toHaveTextContent("Planned");
});

// ---- labels and assignees ----

it("changes the labels: the picker reads the candidates when it opens, lists the current ones checked, and Apply is one write with the whole set", async () => {
  const mock = createIssuesMock();
  setIssuesApi(mock);
  const user = userEvent.setup();
  open();
  await screen.findByRole("group", { name: "Facts" });
  expect(mock.candidatesRead).toEqual([]);
  await user.click(await live("Change labels"));
  const picker = await screen.findByRole("group", { name: "Change labels" });
  await within(picker).findByRole("checkbox", { name: "docs" });
  expect(mock.candidatesRead).toEqual(["github orbyn-dev/orbyn-engineering"]);
  expect(within(picker).getByRole("checkbox", { name: "bug" })).toBeChecked();
  expect(within(picker).getByRole("checkbox", { name: "auth" })).toBeChecked();
  expect(within(picker).getByRole("button", { name: "Apply" })).toBeDisabled();
  await user.click(within(picker).getByRole("checkbox", { name: "docs" }));
  await user.click(within(picker).getByRole("checkbox", { name: "auth" }));
  await user.dblClick(within(picker).getByRole("button", { name: "Apply" }));
  await waitFor(() => expect(screen.queryByRole("group", { name: "Change labels" })).toBeNull());
  const facts = screen.getByRole("group", { name: "Facts" });
  expect(within(facts).getByText("docs")).toBeVisible();
  expect(within(facts).queryByText("auth")).toBeNull();
  expect(mock.writes).toEqual(["update:412:labels"]);
});

it("a failed label write keeps the picker and the selection, and says nothing changed", async () => {
  const mock = createIssuesMock();
  setIssuesApi(mock);
  const user = userEvent.setup();
  open();
  await user.click(await live("Change labels"));
  const picker = await screen.findByRole("group", { name: "Change labels" });
  await user.click(await within(picker).findByRole("checkbox", { name: "docs" }));
  mock.failNext("update");
  await user.click(within(picker).getByRole("button", { name: "Apply" }));
  expect(await within(picker).findByRole("alert")).toHaveTextContent("Nothing changed.");
  expect(within(picker).getByRole("checkbox", { name: "docs" })).toBeChecked();
  expect([...document.querySelectorAll(".iss-label")].map((one) => one.textContent)).toEqual(["bug", "auth"]);
});

it("refuses more than 50 labels on this side, before anything is sent", async () => {
  const labels = Array.from({ length: 60 }, (_, at) => ({ name: `label-${at}` }));
  const mock = createIssuesMock({ candidates: { labels, assignees: [], truncated: false } });
  setIssuesApi(mock);
  const user = userEvent.setup();
  open();
  await user.click(await live("Change labels"));
  const picker = await screen.findByRole("group", { name: "Change labels" });
  await within(picker).findByRole("checkbox", { name: "label-0" });
  const boxes = [...picker.querySelectorAll<HTMLInputElement>('input[type="checkbox"]')].filter((box) => !box.checked);
  for (const box of boxes.slice(0, 49)) fireEvent.click(box);
  // bug and auth are already on the issue: 2 + 49 = 51.
  expect(within(picker).getByRole("alert")).toHaveTextContent("at most 50 labels");
  expect(within(picker).getByRole("button", { name: "Apply" })).toBeDisabled();
  expect(mock.writes).toEqual([]);
});

it("filters the candidates and says when the list was cut short", async () => {
  setIssuesApi(createIssuesMock({ truncateCandidates: true }));
  const user = userEvent.setup();
  open();
  await user.click(await live("Change labels"));
  const picker = await screen.findByRole("group", { name: "Change labels" });
  await within(picker).findByRole("checkbox", { name: "docs" });
  expect(within(picker).getByText(/The list is cut short/)).toBeVisible();
  await user.type(within(picker).getByRole("searchbox", { name: "Filter labels" }), "doc");
  expect(within(picker).getAllByRole("checkbox").map((box) => box.getAttribute("aria-label") ?? box.parentElement!.textContent)).toEqual(["docs"]);
  await user.clear(within(picker).getByRole("searchbox", { name: "Filter labels" }));
  await user.type(within(picker).getByRole("searchbox", { name: "Filter labels" }), "zzz");
  expect(within(picker).getByText("No labels match.")).toBeVisible();
});

it("a candidates read that fails says so with Retry, and the retry reads again", async () => {
  const mock = createIssuesMock();
  setIssuesApi(mock);
  mock.failNext("candidates");
  const user = userEvent.setup();
  open();
  await user.click(await live("Change labels"));
  const picker = await screen.findByRole("group", { name: "Change labels" });
  expect(await within(picker).findByRole("alert")).toHaveTextContent("Couldn’t read the labels.");
  expect(within(picker).getByRole("button", { name: "Apply" })).toBeDisabled();
  await user.click(within(picker).getByRole("button", { name: "Retry" }));
  expect(await within(picker).findByRole("checkbox", { name: "docs" })).toBeVisible();
});

it("a tracker that cannot edit says so in its own words at the label picker (issue-write-tracker-not-supported)", async () => {
  const mock = createIssuesMock({ unsupportedCandidates: ["github"] });
  setIssuesApi(mock);
  const user = userEvent.setup();
  open();
  await user.click(await live("Change labels"));
  const picker = await screen.findByRole("group", { name: "Change labels" });
  expect(await within(picker).findByRole("alert")).toHaveTextContent("Couldn’t read the labels. GitHub issue edits arrive in a later update.");
  expect(within(picker).getByRole("button", { name: "Apply" })).toBeDisabled();
  // Reading the candidates wrote nothing.
  expect(mock.writes).toEqual([]);
});

it("changes the assignees by the id the candidates carry, not the login", async () => {
  const sent: unknown[] = [];
  const mock = createIssuesMock();
  const update = mock.update;
  mock.update = async (ref, input) => { sent.push(input); return update(ref, input); };
  setIssuesApi(mock);
  const user = userEvent.setup();
  open();
  await user.click(await live("Change assignees"));
  const picker = await screen.findByRole("group", { name: "Change assignees" });
  await user.click(await within(picker).findByRole("checkbox", { name: /^sam/ }));
  await user.click(within(picker).getByRole("button", { name: "Apply" }));
  await waitFor(() => expect(screen.queryByRole("group", { name: "Change assignees" })).toBeNull());
  expect(sent).toEqual([{ assignees: ["u-1", "u-3"] }]);
  expect(within(screen.getByRole("group", { name: "Facts" })).getByText("sam", { selector: "dd *" })).toBeVisible();
});

it("keeps a current assignee the candidates do not carry, written by its login, so Apply is not blocked", async () => {
  const sent: unknown[] = [];
  // The candidates read is cut short before riley, who is on the issue: GitHub addresses a person by login, so the issue's
  // own login still addresses her and the whole set goes out instead of Apply waiting for her to be unchecked.
  const candidates: IssueCandidates = { labels: [], assignees: [{ login: "sam", id: "u-3" }], truncated: true };
  const mock = createIssuesMock({ candidates });
  const update = mock.update;
  mock.update = async (ref, input) => { sent.push(input); return update(ref, input); };
  setIssuesApi(mock);
  const user = userEvent.setup();
  open();
  await user.click(await live("Change assignees"));
  const picker = await screen.findByRole("group", { name: "Change assignees" });
  const riley = await within(picker).findByRole("checkbox", { name: "riley" });
  expect(riley).toBeChecked();
  expect(within(picker).queryByRole("alert")).toBeNull();
  // She can be unchecked and checked again like any other row, and nothing else needs a decision.
  await user.click(riley);
  expect(riley).not.toBeChecked();
  await user.click(riley);
  expect(riley).toBeChecked();
  expect(within(picker).getByRole("button", { name: "Apply" })).toBeDisabled();
  await user.click(within(picker).getByRole("checkbox", { name: /^sam/ }));
  await user.click(within(picker).getByRole("button", { name: "Apply" }));
  await waitFor(() => expect(screen.queryByRole("group", { name: "Change assignees" })).toBeNull());
  expect(sent).toEqual([{ assignees: ["riley", "u-3"] }]);
  const facts = screen.getByRole("group", { name: "Facts" });
  expect(within(facts).getByText("sam", { selector: "dd *" })).toBeVisible();
  expect(within(facts).getByText("riley", { selector: "dd *" })).toBeVisible();
});

it("unchecking a current assignee the candidates do not carry removes it in the same one write", async () => {
  const sent: unknown[] = [];
  const candidates: IssueCandidates = { labels: [], assignees: [{ login: "sam", id: "u-3" }], truncated: true };
  const mock = createIssuesMock({ candidates });
  const update = mock.update;
  mock.update = async (ref, input) => { sent.push(input); return update(ref, input); };
  setIssuesApi(mock);
  const user = userEvent.setup();
  open();
  await user.click(await live("Change assignees"));
  const picker = await screen.findByRole("group", { name: "Change assignees" });
  await user.click(await within(picker).findByRole("checkbox", { name: "riley" }));
  await user.click(within(picker).getByRole("checkbox", { name: /^sam/ }));
  await user.click(within(picker).getByRole("button", { name: "Apply" }));
  await waitFor(() => expect(screen.queryByRole("group", { name: "Change assignees" })).toBeNull());
  // The whole set is what a write replaces, so unchecking her is a removal, not a silent drop.
  expect(sent).toEqual([{ assignees: ["u-3"] }]);
  const facts = screen.getByRole("group", { name: "Facts" });
  expect(within(facts).getByText("sam", { selector: "dd *" })).toBeVisible();
  expect(within(facts).queryByText("riley", { selector: "dd *" })).toBeNull();
});

it("on GitLab refuses an apply that would have to send a login as an id, instead of dropping her or reassigning the issue", async () => {
  const sent: unknown[] = [];
  // riley is on the issue and the candidates do not carry her: her only mark here is a login, and GitLab keys a person by the
  // numeric member id, so there is no id to keep her with and no id to send for her (docs/issues.md, "candidates").
  const candidates: IssueCandidates = { labels: [], assignees: [{ login: "sam", id: "42" }], truncated: true };
  const gitlabIssue = {
    tracker: "gitlab" as const, scope: "group/app", key: "7", display_key: "#7", title: "A GitLab issue", url: "https://gitlab.com/group/app/-/issues/7",
    author: { login: "mika" }, state: { category: "open" as const, name: "Open" }, created_at: "2026-11-01T00:00:00Z", updated_at: "2026-11-02T00:00:00Z",
    closed_at: null, assignees: [{ login: "riley" }], labels: [], comment_count: 0,
  };
  const mock = createIssuesMock({ trackers: [{ tracker: "gitlab", connected: true, scope: "group/app", host: null, detail: null }], issues: [gitlabIssue], candidates });
  const update = mock.update;
  mock.update = async (ref, input) => { sent.push(input); return update(ref, input); };
  setIssuesApi(mock);
  const user = userEvent.setup();
  open("#/issues/gitlab/group%2Fapp/7");
  await user.click(await live("Change assignees"));
  const picker = await screen.findByRole("group", { name: "Change assignees" });
  expect(await within(picker).findByRole("checkbox", { name: "riley" })).toBeChecked();
  await user.click(await within(picker).findByRole("checkbox", { name: /^sam/ }));
  await user.click(within(picker).getByRole("button", { name: "Apply" }));
  // Nothing is sent: the whole set would go out as ["riley", "42"], and GitLab would refuse it or address the wrong member.
  expect(await within(picker).findByRole("alert")).toHaveTextContent(/no id for riley/i);
  expect(sent).toEqual([]);
  expect(screen.getByRole("group", { name: "Change assignees" })).toBeVisible();
  // Unchecking her is the person saying to remove her, and that is a write the tracker can take.
  await user.click(within(picker).getByRole("checkbox", { name: "riley" }));
  await user.click(within(picker).getByRole("button", { name: "Apply" }));
  await waitFor(() => expect(screen.queryByRole("group", { name: "Change assignees" })).toBeNull());
  expect(sent).toEqual([{ assignees: ["42"] }]);
});

/** A Linear issue with one assignee, in a scope the candidates below are read for. Linear holds one assignee at most. */
const linearIssue = {
  tracker: "linear" as const, scope: "ORB", key: "ORB-7", display_key: "ORB-7", title: "A Linear issue", url: "https://linear.app/orbyn/issue/ORB-7",
  author: { login: "mika" }, state: { category: "open" as const, name: "Open" }, created_at: "2026-11-01T00:00:00Z", updated_at: "2026-11-02T00:00:00Z",
  closed_at: null, assignees: [{ login: "riley" }], labels: [], comment_count: 0,
};
const linearMock = (candidates: IssueCandidates) => createIssuesMock({
  trackers: [{ tracker: "linear", connected: true, scope: "ORB", host: null, detail: null }], issues: [linearIssue], candidates,
});

it("on Linear refuses an apply for a display name two members carry, instead of assigning one of them", async () => {
  const sent: unknown[] = [];
  // On Linear a candidate's `login` is the display name a read reports (`crates/orbyn-core/src/issues/linear_edit.rs:283-284`),
  // so two members can carry "sam" with different workspace user ids, and neither id can say which of them the person picked.
  const candidates: IssueCandidates = {
    labels: [],
    assignees: [
      { login: "sam", name: "sam", id: "6f1d2c3a-0b1e-4b8f-9a55-0c2d3e4f5a6b" },
      { login: "sam", name: "sam", id: "9c8b7a65-4d3e-42f1-8a09-7b6c5d4e3f2a" },
    ],
    truncated: false,
  };
  const mock = linearMock(candidates);
  const update = mock.update;
  mock.update = async (ref, input) => { sent.push(input); return update(ref, input); };
  setIssuesApi(mock);
  const user = userEvent.setup();
  open("#/issues/linear/ORB/ORB-7");
  await user.click(await live("Change assignees"));
  const picker = await screen.findByRole("group", { name: "Assign one person" });
  await user.click(await within(picker).findByRole("radio", { name: /^sam/ }));
  await user.click(within(picker).getByRole("button", { name: "Apply" }));
  // Nothing is sent: one of those two ids is a different member, and the whole set the write replaces would assign them.
  expect(sent).toEqual([]);
  expect(await within(picker).findByRole("alert")).toHaveTextContent(/more than one sam/i);
  expect(screen.getByRole("group", { name: "Assign one person" })).toBeVisible();
});

it("on Linear still applies a display name only one candidate carries", async () => {
  const sent: unknown[] = [];
  const candidates: IssueCandidates = { labels: [], assignees: [{ login: "sam", name: "sam", id: "6f1d2c3a-0b1e-4b8f-9a55-0c2d3e4f5a6b" }], truncated: false };
  const mock = linearMock(candidates);
  const update = mock.update;
  mock.update = async (ref, input) => { sent.push(input); return update(ref, input); };
  setIssuesApi(mock);
  const user = userEvent.setup();
  open("#/issues/linear/ORB/ORB-7");
  await user.click(await live("Change assignees"));
  const picker = await screen.findByRole("group", { name: "Assign one person" });
  await user.click(await within(picker).findByRole("radio", { name: /^sam/ }));
  await user.click(within(picker).getByRole("button", { name: "Apply" }));
  await waitFor(() => expect(screen.queryByRole("group", { name: "Assign one person" })).toBeNull());
  expect(sent).toEqual([{ assignees: ["6f1d2c3a-0b1e-4b8f-9a55-0c2d3e4f5a6b"] }]);
});

it("draws hostile candidate names as text and survives a login called __proto__", async () => {
  const candidates: IssueCandidates = {
    labels: [{ name: "<img src=x onerror=alert(1)>" }, { name: "x".repeat(400) }],
    assignees: [{ login: "__proto__", name: "<b>Bob</b>", id: "u-9" }, { login: "constructor", id: "u-8" }],
    truncated: false,
  };
  setIssuesApi(createIssuesMock({ candidates }));
  const user = userEvent.setup();
  open();
  await user.click(await live("Change labels"));
  const labels = await screen.findByRole("group", { name: "Change labels" });
  expect(await within(labels).findByText("<img src=x onerror=alert(1)>")).toBeVisible();
  expect(labels.querySelector("img")).toBeNull();
  await user.click(within(labels).getByRole("button", { name: "Cancel" }));
  await user.click(await live("Change assignees"));
  const people = await screen.findByRole("group", { name: "Change assignees" });
  expect(await within(people).findByText("__proto__ · <b>Bob</b>")).toBeVisible();
  expect([...people.querySelectorAll("b")].some((one) => one.textContent === "Bob")).toBe(false);
  await user.click(within(people).getByRole("checkbox", { name: /^__proto__/ }));
  // riley is on the issue and not among the candidates: unchecking her still sends only the candidate's id.
  await user.click(within(people).getByRole("checkbox", { name: "riley" }));
  await user.click(within(people).getByRole("button", { name: "Apply" }));
  await waitFor(() => expect(screen.queryByRole("group", { name: "Change assignees" })).toBeNull());
  expect(Object.prototype.hasOwnProperty.call(Object.prototype, "u-9")).toBe(false);
});

// ---- the State row and the page's one-write-at-a-time guard ----

it("a state change is one write with the state's name, and the page shows the issue the service answered", async () => {
  const mock = createIssuesMock({ delayMs: 20 });
  setIssuesApi(mock);
  const user = userEvent.setup();
  open();
  await user.click(await screen.findByRole("button", { name: "State: Open" }));
  const menu = await screen.findByRole("menu", { name: "Change the state" });
  await user.dblClick(within(menu).getByRole("menuitem", { name: "Closed" }));
  await waitFor(() => expect(screen.getByRole("button", { name: "State: Closed" })).toBeVisible());
  expect(mock.writes).toEqual(["state:412:Closed:completed"]);
});

it("a state that meets 'no such route' says nothing changed, and the row goes back to Planned", async () => {
  const mock = createIssuesMock();
  mock.setState = async () => { throw new ApiFailure("http_404", "The server answered 404.", 404); };
  setIssuesApi(mock);
  const user = userEvent.setup();
  open();
  await user.click(await screen.findByRole("button", { name: "State: Open" }));
  await user.click(within(await screen.findByRole("menu")).getByRole("menuitem", { name: "Closed" }));
  await waitFor(() => expect(useUi.getState().toasts.some((toast) => /does not offer state changes yet\. Nothing changed\./.test(toast.text))).toBe(true));
  expect(screen.queryByRole("button", { name: /^State:/ })).toBeNull();
  const facts = screen.getByRole("group", { name: "Facts" });
  expect(within(facts).getByText("State", { selector: "dt" }).nextElementSibling).toHaveTextContent("Planned");
});

it("a tracker with no state to offer shows the state as text, with no button and no Planned pill", async () => {
  setIssuesApi(createIssuesMock({ fixedState: ["github"] }));
  open();
  const facts = await screen.findByRole("group", { name: "Facts" });
  expect(screen.queryByRole("button", { name: /^State:/ })).toBeNull();
  expect(within(facts).getByText("State", { selector: "dt" }).nextElementSibling).not.toHaveTextContent("Planned");
});

it("while one write is in flight no other control on the page can start one", async () => {
  const mock = createIssuesMock({ delayMs: 60 });
  setIssuesApi(mock);
  const user = userEvent.setup();
  open();
  await user.click(await screen.findByRole("button", { name: "State: Open" }));
  await user.click(within(await screen.findByRole("menu")).getByRole("menuitem", { name: "Closed" }));
  expect(screen.getByRole("button", { name: "Edit title" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "Edit description" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "Change labels" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "Change assignees" })).toBeDisabled();
  await waitFor(() => expect(screen.getByRole("button", { name: "Edit description" })).toBeEnabled());
  expect(writesOf(mock)).toHaveLength(1);
});

// ---- one assignee: Azure DevOps and Linear (issue-write-assignee-single-none, -one, -replace) ----

const LINEAR = "#/issues/linear/Orbyn%20team/ORB-87";
const openSingle = async () => {
  const sent: unknown[] = [];
  const mock = createIssuesMock();
  const update = mock.update;
  mock.update = async (ref, input) => { sent.push(input); return update(ref, input); };
  setIssuesApi(mock);
  const user = userEvent.setup();
  open(LINEAR);
  await user.click(await live("Change assignees"));
  const picker = await screen.findByRole("group", { name: "Assign one person" });
  return { sent, user, picker };
};

it("on Linear with nobody assigned: radio rows, no Unassign row, nothing selected and Apply off", async () => {
  const { picker } = await openSingle();
  expect(await within(picker).findAllByRole("radio")).toHaveLength(4);
  expect(within(picker).queryByRole("checkbox")).toBeNull();
  expect(within(picker).queryByRole("radio", { name: "Unassign" })).toBeNull();
  for (const one of within(picker).getAllByRole("radio")) expect(one).not.toBeChecked();
  expect(within(picker).getByRole("button", { name: "Apply" })).toBeDisabled();
});

it("choosing a person selects only that one and Apply writes the one candidate id", async () => {
  const { sent, user, picker } = await openSingle();
  await user.click(await within(picker).findByRole("radio", { name: /^sam/ }));
  await user.click(within(picker).getByRole("radio", { name: /^mika/ }));
  expect(within(picker).getByRole("radio", { name: /^sam/ })).not.toBeChecked();
  await user.click(within(picker).getByRole("button", { name: "Apply" }));
  await waitFor(() => expect(screen.queryByRole("group", { name: "Assign one person" })).toBeNull());
  expect(sent).toEqual([{ assignees: ["u-2"] }]);
});

it("with one assigned: that person is selected, Unassign is offered, Apply is off until the pick changes, and a new pick says it replaces", async () => {
  const { sent, user, picker } = await openSingle();
  await user.click(await within(picker).findByRole("radio", { name: /^riley/ }));
  await user.click(within(picker).getByRole("button", { name: "Apply" }));
  await waitFor(() => expect(screen.queryByRole("group", { name: "Assign one person" })).toBeNull());

  await user.click(await live("Change assignees"));
  const again = await screen.findByRole("group", { name: "Assign one person" });
  expect(await within(again).findByRole("radio", { name: /^riley/ })).toBeChecked();
  expect(within(again).getByRole("radio", { name: "Unassign" })).not.toBeChecked();
  expect(within(again).getByRole("button", { name: "Apply" })).toBeDisabled();
  expect(again).not.toHaveTextContent("replaces");

  await user.click(within(again).getByRole("radio", { name: /^sam/ }));
  expect(again).toHaveTextContent("Choosing sam replaces riley. Only one person can be assigned on Linear.");
  expect(within(again).getByRole("button", { name: "Apply" })).toBeEnabled();
  await user.click(within(again).getByRole("button", { name: "Apply" }));
  await waitFor(() => expect(screen.queryByRole("group", { name: "Assign one person" })).toBeNull());
  expect(sent).toEqual([{ assignees: ["u-1"] }, { assignees: ["u-3"] }]);

  await user.click(await live("Change assignees"));
  const last = await screen.findByRole("group", { name: "Assign one person" });
  await user.click(await within(last).findByRole("radio", { name: "Unassign" }));
  expect(last).not.toHaveTextContent("replaces");
  await user.click(within(last).getByRole("button", { name: "Apply" }));
  await waitFor(() => expect(screen.queryByRole("group", { name: "Assign one person" })).toBeNull());
  expect(sent.at(-1)).toEqual({ assignees: [] });
});

it("GitHub keeps the multiple-choice picker", async () => {
  setIssuesApi(createIssuesMock());
  const user = userEvent.setup();
  open();
  await user.click(await live("Change assignees"));
  const picker = await screen.findByRole("group", { name: "Change assignees" });
  expect((await within(picker).findAllByRole("checkbox")).length).toBeGreaterThan(1);
  expect(within(picker).queryByRole("radio")).toBeNull();
});
