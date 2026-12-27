import { act, render, screen, waitFor, within } from "@testing-library/react";
import { StrictMode } from "react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { createIssuesMock } from "../../../../mock/issues";
import { IssueTrackersSettings } from "./TrackerTokens";
import { setIssuesApi } from "../api";
import type { TrackerRow } from "../contract";

afterEach(() => { setIssuesApi(null); vi.restoreAllMocks(); });

const GITLAB: TrackerRow[] = [{ tracker: "github", connected: true }, { tracker: "gitlab", connected: true, host: "https://gitlab.com" }, { tracker: "forgejo", connected: false }];
const FORGEJO: TrackerRow[] = [{ tracker: "github", connected: true }, { tracker: "gitlab", connected: false }, { tracker: "forgejo", connected: true, host: "https://git.orbyn.dev" }];
const SAID = "That scope is not part of this connection. Nothing changed.";
const repoRow = () => screen.findByText("Repository", { selector: ".sub" }).then((one) => one.closest("[role=row]") as HTMLElement);
const start = async (init: Parameters<typeof createIssuesMock>[0], project: string | null = "p1") => {
  const mock = createIssuesMock(init);
  setIssuesApi(mock);
  render(<IssueTrackersSettings projectId={project} />);
  await screen.findByRole("table", { name: "Issue trackers" });
  return mock;
};

it("draws a Repository row under a connected tracker: None chosen, Choose…, and the reason New issue is off", async () => {
  await start({ trackers: GITLAB });
  const row = await repoRow();
  expect(within(row).getByText("None chosen")).toBeVisible();
  expect(within(row).getByText("New issue stays off until a repository is chosen.")).toBeVisible();
  expect(within(row).getByRole("button", { name: /^Choose…/ })).toBeVisible();
  expect(screen.getAllByText("Repository", { selector: ".sub" })).toHaveLength(1);
});

it("names the project the Repository row targets when a project picker chooses it", async () => {
  setIssuesApi(createIssuesMock({ trackers: GITLAB }));
  render(<IssueTrackersSettings projectId="p1" projectName="billing" />);
  await screen.findByRole("table", { name: "Issue trackers" });
  const row = (await screen.findByText("Repository for billing", { selector: ".sub" })).closest("[role=row]") as HTMLElement;
  expect(within(row).getByText("None chosen")).toBeVisible();
});

it("draws no Repository row for GitHub, for a tracker that is not connected, or when no project is open", async () => {
  await start({ trackers: GITLAB }, null);
  await screen.findByText("GitLab", { selector: ".name" });
  expect(screen.queryByText("Repository", { selector: ".sub" })).toBeNull();
});

it("chooses one repository from the list: Save is off until the pick changes, one bind write, then the row shows it with Change… and Remove", async () => {
  const mock = await start({ trackers: GITLAB });
  const user = userEvent.setup();
  await user.click(within(await repoRow()).getByRole("button", { name: /^Choose…/ }));
  const list = await screen.findByRole("radiogroup", { name: "Repository" });
  expect(within(list).getAllByRole("radio")).toHaveLength(3);
  expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
  await user.click(within(list).getByRole("radio", { name: "group/web" }));
  await user.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(within(screen.getByText("Repository", { selector: ".sub" }).closest("[role=row]") as HTMLElement).getByText("group/web")).toBeVisible());
  expect(mock.writes.filter((one) => one.startsWith("bind:"))).toEqual(["bind:p1:gitlab:group/web"]);
  const row = await repoRow();
  expect(within(row).getByRole("button", { name: /^Change…/ })).toBeVisible();
  expect(within(row).getByRole("button", { name: /^Remove / })).toBeVisible();
});

it("filters the list by what is typed", async () => {
  await start({ trackers: GITLAB });
  const user = userEvent.setup();
  await user.click(within(await repoRow()).getByRole("button", { name: /^Choose…/ }));
  await user.type(await screen.findByRole("searchbox", { name: "Filter repositories" }), "infra");
  await waitFor(() => expect(screen.getAllByRole("radio")).toHaveLength(1));
  expect(screen.getByRole("radio", { name: "group/infra" })).toBeVisible();
});

it("a refused pick keeps the list open on the pick and says nothing changed", async () => {
  await start({ trackers: GITLAB, refuseScopes: ["group/web"] });
  const user = userEvent.setup();
  await user.click(within(await repoRow()).getByRole("button", { name: /^Choose…/ }));
  await user.click(await screen.findByRole("radio", { name: "group/web" }));
  await user.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByRole("alert")).toHaveTextContent(SAID);
  expect(screen.getByRole("radio", { name: "group/web" })).toBeChecked();
  expect(screen.getByRole("button", { name: "Save" })).toBeEnabled();
});

it("a bound tracker shows its scope; Change… preselects it with Save off, and Remove unbinds with one write", async () => {
  const mock = await start({ trackers: GITLAB, bound: { tracker: "gitlab", scope: "group/app" } });
  const user = userEvent.setup();
  const row = await repoRow();
  expect(await within(row).findByText("group/app")).toBeVisible();
  await user.click(within(row).getByRole("button", { name: /^Change…/ }));
  expect(await screen.findByRole("radio", { name: "group/app" })).toBeChecked();
  expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
  await user.click(screen.getByRole("button", { name: "Cancel" }));
  await user.click(within(await repoRow()).getByRole("button", { name: /^Remove / }));
  await waitFor(() => expect(within(screen.getByText("Repository", { selector: ".sub" }).closest("[role=row]") as HTMLElement).getByText("None chosen")).toBeVisible());
  expect(mock.writes.filter((one) => one.startsWith("bind:"))).toEqual(["bind:p1:none:"]);
});

it("where the service cannot list, a text field takes owner/repo: Save is off while it is empty, and the helper says why", async () => {
  const mock = await start({ trackers: FORGEJO });
  const user = userEvent.setup();
  await user.click(within(await repoRow()).getByRole("button", { name: /^Choose…/ }));
  const field = await screen.findByRole("textbox", { name: "Repository" });
  expect(field).toHaveAttribute("placeholder", "owner/repo");
  expect(screen.getByText("Forgejo cannot list its repositories, so type it as owner/repo.")).toBeVisible();
  expect(screen.queryByRole("radio")).toBeNull();
  expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
  await user.type(field, "orbyn-dev/orbyn-engineering");
  await user.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(mock.writes.filter((one) => one.startsWith("bind:"))).toEqual(["bind:p1:forgejo:orbyn-dev/orbyn-engineering"]));
});

it("a refused typed scope keeps the text and says nothing changed", async () => {
  await start({ trackers: FORGEJO, refuseScopes: ["orbyn-dev/orbyn-enginering"] });
  const user = userEvent.setup();
  await user.click(within(await repoRow()).getByRole("button", { name: /^Choose…/ }));
  const field = await screen.findByRole("textbox", { name: "Repository" });
  await user.type(field, "orbyn-dev/orbyn-enginering");
  await user.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByRole("alert")).toHaveTextContent(SAID);
  expect(field).toHaveValue("orbyn-dev/orbyn-enginering");
});

it("one click is one bind: a second press while it is on its way sends nothing", async () => {
  const mock = await start({ trackers: GITLAB, delayMs: 30 });
  const user = userEvent.setup();
  await user.click(within(await repoRow()).getByRole("button", { name: /^Choose…/ }));
  await user.click(await screen.findByRole("radio", { name: "group/app" }));
  await user.dblClick(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.queryByRole("radiogroup")).toBeNull());
  expect(mock.writes.filter((one) => one.startsWith("bind:"))).toHaveLength(1);
});

it("says the list is cut when the read is truncated, and the filter takes at most 64 characters", async () => {
  const mock = createIssuesMock({ trackers: GITLAB });
  const read = mock.scopesOf;
  mock.scopesOf = async (tracker, search, signal) => ({ ...(await read(tracker, search, signal)), truncated: true });
  setIssuesApi(mock);
  render(<IssueTrackersSettings projectId="p1" />);
  const user = userEvent.setup();
  await user.click(within(await repoRow()).getByRole("button", { name: /^Choose…/ }));
  expect(await screen.findByText("Showing the first 100. Type to narrow the list.")).toBeVisible();
  expect(screen.getByRole("searchbox", { name: "Filter repositories" })).toHaveAttribute("maxlength", "64");
});

// ---- the four states of the list (issue-tracker-repository-loading, -read-failed, -no-match, -none) ----

it("says Loading repositories… while the read is on its way, and offers no Save yet", async () => {
  const mock = createIssuesMock({ trackers: GITLAB });
  let release: (() => void) | undefined;
  const read = mock.scopesOf;
  mock.scopesOf = async (tracker, search, signal) => { await new Promise<void>((resolve) => { release = resolve; }); return read(tracker, search, signal); };
  setIssuesApi(mock);
  render(<IssueTrackersSettings projectId="p1" />);
  const user = userEvent.setup();
  await user.click(within(await repoRow()).getByRole("button", { name: /^Choose…/ }));
  expect(await screen.findByRole("status")).toHaveTextContent("Loading repositories…");
  expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
  release?.();
  expect(await screen.findByRole("radio", { name: "group/app" })).toBeVisible();
  expect(screen.queryByText("Loading repositories…")).toBeNull();
});

it("a failed read says it could not read, with the service's words, and Retry reads again", async () => {
  const mock = createIssuesMock({ trackers: GITLAB });
  const read = mock.scopesOf;
  let fails = true;
  mock.scopesOf = async (tracker, search, signal) => {
    if (fails) throw new Error("GitLab did not answer.");
    return read(tracker, search, signal);
  };
  setIssuesApi(mock);
  render(<IssueTrackersSettings projectId="p1" />);
  const user = userEvent.setup();
  await user.click(within(await repoRow()).getByRole("button", { name: /^Choose…/ }));
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("Couldn’t read the repositories. GitLab did not answer.");
  expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
  fails = false;
  await user.click(within(alert).getByRole("button", { name: "Retry" }));
  expect(await screen.findByRole("radio", { name: "group/app" })).toBeVisible();
  expect(screen.queryByRole("alert")).toBeNull();
});

it("says No repository matches. when the filter finds nothing, and keeps the filter", async () => {
  await start({ trackers: GITLAB });
  const user = userEvent.setup();
  await user.click(within(await repoRow()).getByRole("button", { name: /^Choose…/ }));
  await user.type(await screen.findByRole("searchbox", { name: "Filter repositories" }), "zzzz");
  expect(await screen.findByText("No repository matches.")).toBeVisible();
  expect(screen.getByRole("searchbox", { name: "Filter repositories" })).toHaveValue("zzzz");
  expect(screen.queryByRole("radio")).toBeNull();
});

it("says No repository to choose from. when the connection has none, and Save stays off", async () => {
  await start({ trackers: GITLAB, scopes: { gitlab: { scopes: [], can_list: true } } });
  const user = userEvent.setup();
  await user.click(within(await repoRow()).getByRole("button", { name: /^Choose…/ }));
  expect(await screen.findByText("No repository to choose from.")).toBeVisible();
  expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
});

it("under StrictMode (mount, cleanup, mount) a 200 bind still closes the editor and shows the repository", async () => {
  const mock = createIssuesMock({ trackers: GITLAB });
  setIssuesApi(mock);
  render(<StrictMode><IssueTrackersSettings projectId="p1" /></StrictMode>);
  await screen.findByRole("table", { name: "Issue trackers" });
  const user = userEvent.setup();
  await user.click(within(await repoRow()).getByRole("button", { name: /^Choose…/ }));
  await user.click(await screen.findByRole("radio", { name: "group/web" }));
  await user.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(within(screen.getByText("Repository", { selector: ".sub" }).closest("[role=row]") as HTMLElement).getByText("group/web")).toBeVisible());
  expect(screen.queryByRole("radiogroup")).toBeNull();
  expect(mock.writes.filter((one) => one.startsWith("bind:"))).toEqual(["bind:p1:gitlab:group/web"]);
});

it("under StrictMode a refused bind still shows its words and Save works again", async () => {
  setIssuesApi(createIssuesMock({ trackers: GITLAB, refuseScopes: ["group/web"] }));
  render(<StrictMode><IssueTrackersSettings projectId="p1" /></StrictMode>);
  await screen.findByRole("table", { name: "Issue trackers" });
  const user = userEvent.setup();
  await user.click(within(await repoRow()).getByRole("button", { name: /^Choose…/ }));
  await user.click(await screen.findByRole("radio", { name: "group/web" }));
  await user.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByRole("alert")).toHaveTextContent(SAID);
  expect(screen.getByRole("button", { name: "Save" })).toBeEnabled();
});

it("focuses the repository input on open and restores trigger focus on close without stealing external focus", async () => {
  const mock = createIssuesMock({ trackers: GITLAB });
  setIssuesApi(mock);
  const user = userEvent.setup();
  render(<div><button type="button">Outside</button><IssueTrackersSettings projectId="p1" /></div>);
  await screen.findByRole("table", { name: "Issue trackers" });
  const row = await repoRow();
  await user.click(within(row).getByRole("button", { name: /^Choose…/ }));
  expect(await screen.findByRole("searchbox", { name: "Filter repositories" })).toHaveFocus();
  await user.keyboard("{Escape}");
  expect(within(row).getByRole("button", { name: /^Choose…/ })).toHaveFocus();

  let release!: () => void;
  const bind = mock.bind.bind(mock);
  vi.spyOn(mock, "bind").mockImplementationOnce(async (...args) => { await new Promise<void>((r) => { release = r; }); return bind(...args); });
  await user.click(within(row).getByRole("button", { name: /^Choose…/ }));
  await user.click(await screen.findByRole("radio", { name: "group/web" }));
  await user.click(screen.getByRole("button", { name: "Save" }));
  const outside = screen.getByRole("button", { name: "Outside" });
  outside.focus();
  await act(async () => { release(); });
  await waitFor(() => expect(within(row).getByRole("button", { name: /^Change…/ })).toBeVisible());
  expect(outside).toHaveFocus();
});
