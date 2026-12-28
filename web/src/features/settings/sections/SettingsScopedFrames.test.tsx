import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { createIssuesMock } from "../../../../mock/issues";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { setIssuesApi } from "../../issues/api";
import { setReposApi } from "../../repos";
import { WorktreeCleanup } from "../maintenance/WorktreeCleanup";
import { ProjectsSection } from "../projects/Projects";
import { ScopeSentence } from "../rows/ScopeSentence";
import { SettingsScopeProvider } from "../rows/SettingsScopeContext";
import { preferenceWrites, sentEdits } from "../rows/preferenceWrites.test-support";
import { SourceControlSection } from "./SourceControlSection";
import { WorktreesTab } from "./source-control/WorktreesTab";

/** The project-scoped Settings pages (frames s-projects, s-source, s-x-source-more, s-x-source-states, s-worktrees, s-x-worktrees-cleanup). */
let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
  window.location.hash = "";
});
afterEach(() => {
  vi.restoreAllMocks();
  setIssuesApi(null);
  setReposApi(null);
  useWorkspace.setState({ projects: { data: null, error: null, loading: false } });
  useConnection.setState({ offline: false });
});

/** Answers the host scan with this body, or never, and leaves every other request to the mock service. */
function serveForges(answer: unknown[] | "hang" | { status: number; message: string }) {
  const service = fetch;
  vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => {
    if (!String(url).startsWith("/api/forges")) return service(url, init);
    if (answer === "hang") return new Promise<Response>(() => undefined);
    if (!Array.isArray(answer)) {
      return new Response(JSON.stringify({ code: "internal", message: answer.message }), { status: answer.status, headers: { "content-type": "application/json" } });
    }
    return new Response(JSON.stringify(answer), { status: 200, headers: { "content-type": "application/json" } });
  }));
}
const forge = (id: string, name: string, patch: Record<string, unknown> = {}) =>
  ({ id, name, program: id, installed: true, version: "1.0.0", signed_in: false, enabled: true, accounts: [], problem: null, ...patch });

it("s-source: Git & Pull Requests draws 3 inner tabs, Writing style, Automatically pull, and Hosts under Forges & Accounts", async () => {
  const user = userEvent.setup();
  mock.handle("PUT", "/api/preferences", { values: { auto_pull: true } });
  serveForges([
    forge("github", "GitHub", { signed_in: true, accounts: ["sam-arden"] }),
    forge("gitlab", "GitLab"),
    forge("azure", "Azure DevOps", { installed: false, problem: "Install az and sign in to it to use this." }),
  ]);
  render(<SettingsScopeProvider section="source-control"><SourceControlSection /></SettingsScopeProvider>);
  expect(screen.getByRole("tab", { name: "Git & PRs" })).toHaveAttribute("aria-selected", "true");
  expect(screen.getByRole("tab", { name: "Worktrees" })).toHaveAttribute("aria-selected", "false");
  expect(screen.getByRole("tab", { name: "Forges & Accounts" })).toHaveAttribute("aria-selected", "false");
  expect(await screen.findByText("Writing style")).toBeVisible();
  expect(screen.getByText("How generated commit messages read")).toBeVisible();
  const writing = await screen.findByRole("button", { name: "Source control writing style" });
  await user.click(writing);
  for (const name of ["Repository conventions", "Conventional Commits", "Custom instructions"]) expect(screen.getByRole("option", { name })).toBeInTheDocument();
  await user.click(writing);
  expect(screen.getByRole("switch", { name: "Use PR / MR templates" })).toBeVisible();
  expect(screen.getByText("Automatically pull", { selector: ".setting-line-title" })).toBeVisible();
  expect(screen.getByText("Keep tracked branches up to date in the background")).toBeVisible();

  await user.click(screen.getByRole("tab", { name: "Forges & Accounts" }));
  expect(screen.getByText("Forge hosts on this device")).toBeVisible();
  expect(screen.getByRole("button", { name: "Rescan" })).toBeVisible();
  const table = await screen.findByRole("table", { name: "Hosts" });
  const github = within(table).getByText("GitHub").closest("[role=row]") as HTMLElement;
  expect(within(github).getByText("sam-arden")).toBeVisible();
  expect(within(github).getByText("Signed in")).toBeVisible();
  const gitlab = within(table).getByText("GitLab").closest("[role=row]") as HTMLElement;
  expect(within(gitlab).getByText("Not signed in")).toBeVisible();
  const azure = within(table).getByText("Azure DevOps").closest("[role=row]") as HTMLElement;
  expect(within(azure).getByText("Install az and sign in to it to use this.")).toBeVisible();
  expect(within(azure).getByText("Setup required")).toBeVisible();
  expect(within(azure).queryByText("Can’t reach Azure DevOps")).toBeNull();
});

it("s-x-source-more: a host with two accounts lists both on Forges & Accounts, and a custom writing style opens its instructions", async () => {
  const user = userEvent.setup();
  serveForges([forge("github", "GitHub", { signed_in: true, accounts: ["sam-arden", "sam-work"] })]);
  render(<SettingsScopeProvider section="source-control"><SourceControlSection /></SettingsScopeProvider>);
  const style = await screen.findByRole("button", { name: "Source control writing style" });
  await user.click(style);
  await user.click(screen.getByRole("option", { name: "Custom instructions" }));
  expect(await screen.findByRole("textbox", { name: "Custom source control writing instructions" })).toBeVisible();
  await user.click(screen.getByRole("tab", { name: "Forges & Accounts" }));
  expect(await screen.findByText("sam-arden, sam-work")).toBeVisible();
  expect(screen.getByText("Signed in")).toBeVisible();
  // The design also draws Sign in and Sign out buttons marked Planned; the app signs in through each host's own command line tool.
  expect(screen.queryByRole("button", { name: /^Sign (in|out)$/ })).toBeNull();
});

it("s-x-source-states: scanning, no hosts, a failed check and offline each say so in their own words", async () => {
  serveForges("hang");
  const scanning = render(<SettingsScopeProvider section="source-control"><SourceControlSection initialTab="forges" /></SettingsScopeProvider>);
  expect(await screen.findByText("Rescanning your remotes…")).toBeInTheDocument();
  scanning.unmount();

  serveForges([]);
  const none = render(<SettingsScopeProvider section="source-control"><SourceControlSection initialTab="forges" /></SettingsScopeProvider>);
  expect(await screen.findByText("No Git hosts found")).toBeVisible();
  expect(screen.getByText("Add a project with a remote and they appear here.")).toBeVisible();
  expect(screen.getAllByRole("button", { name: "Rescan" })).toHaveLength(2);
  none.unmount();

  serveForges({ status: 500, message: "The scan failed." });
  const failed = render(<SettingsScopeProvider section="source-control"><SourceControlSection initialTab="forges" /></SettingsScopeProvider>);
  expect(await screen.findByText("Couldn't check source control")).toBeVisible();
  expect(screen.getByRole("button", { name: "Retry" })).toBeVisible();
  failed.unmount();

  serveForges([forge("github", "GitHub", { signed_in: true, accounts: ["you"] })]);
  useConnection.setState({ offline: true });
  render(<SettingsScopeProvider section="source-control"><SourceControlSection initialTab="forges" /></SettingsScopeProvider>);
  expect(await screen.findByText(/^You’re offline\. Showing the last scan( from \d{2}:\d{2})?\. Rescan and sign-in are unavailable\.$/)).toBeVisible();
  expect(screen.getByRole("button", { name: "Rescan" })).toBeDisabled();
});

it("ForgesTab records last scan time only when a scan completes, not on unrelated online re-renders", async () => {
  const nowSpy = vi.spyOn(Date, "now").mockReturnValue(Date.parse("2026-12-01T10:15:00Z"));
  try {
    serveForges([forge("github", "GitHub", { signed_in: true, accounts: ["you"] })]);
    useConnection.setState({ offline: false });
    const view = render(<SettingsScopeProvider section="source-control"><SourceControlSection initialTab="forges" /></SettingsScopeProvider>);
    expect(await screen.findByText("GitHub")).toBeVisible();
    const expectedTime = new Date(Date.parse("2026-12-01T10:15:00Z")).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hour12: false });

    // Advance clock and trigger an unrelated online re-render (no rescan).
    nowSpy.mockReturnValue(Date.parse("2026-12-01T14:45:00Z"));
    view.rerender(<SettingsScopeProvider section="source-control"><SourceControlSection initialTab="forges" /></SettingsScopeProvider>);

    act(() => { useConnection.setState({ offline: true }); });
    expect(await screen.findByText(`You’re offline. Showing the last scan from ${expectedTime}. Rescan and sign-in are unavailable.`)).toBeVisible();
  } finally {
    nowSpy.mockRestore();
  }
});

it("s-worktrees: Worktrees tab folds folder into subtitle and draws Start from origin, Submodules, Branch naming, prefix, and cleanup", async () => {
  window.location.hash = "#/settings/source-control?tab=worktrees&project=mock%3Ap-app&checkout=p-app";
  mock.handle("PUT", "/api/preferences", { values: { branch_naming_mode: "semantic", branch_name_prefix: "orbyn" } });
  render(<SettingsScopeProvider section="source-control"><WorktreesTab /></SettingsScopeProvider>);
  expect(screen.queryByText("Worktree folder")).toBeNull();
  expect(screen.getByText("<project>-wt/<purpose>")).toBeVisible();
  expect(await screen.findByText("Start from origin", { selector: ".setting-line-title" })).toBeVisible();
  expect(screen.getByText("Base new worktrees on the remote branch, not the local one")).toBeVisible();
  expect(screen.getByText("Submodules")).toBeVisible();
  expect(screen.getByText("Initialise submodules in each new worktree")).toBeVisible();
  expect(screen.getByRole("button", { name: "Submodules" })).toBeVisible();
  const naming = await screen.findByRole("radiogroup", { name: "Branch naming" });
  for (const name of ["Static", "From the thread", "Custom"]) expect(within(naming).getByRole("radio", { name })).toBeVisible();
  expect(await screen.findByText("Named from the thread automatically.")).toBeVisible();
  expect(screen.getByText("Branch prefix")).toBeVisible();
  expect(screen.getByText("Added in front of every branch Orbyn creates. A / is added after the prefix, so orbyn gives orbyn/fix-login.")).toBeVisible();
  expect(screen.getByRole("textbox", { name: "Branch prefix" })).toHaveValue("orbyn");
  const cleanupDisclosure = await screen.findByRole("button", { name: "Automatic worktree cleanup" });
  expect(cleanupDisclosure).toBeVisible();
  expect(cleanupDisclosure).toHaveAttribute("aria-expanded", "false");
  // Delete settled worktrees is always drawn here too, beside the cleanup rule.
  expect(await screen.findByText("Delete settled worktrees", { selector: ".setting-line-title" })).toBeVisible();
});

it("s-worktrees-all: Worktrees tucks per-project Automatic worktree cleanup inside a collapsed disclosure", async () => {
  const user = userEvent.setup();
  render(<SettingsScopeProvider section="source-control"><WorktreesTab /></SettingsScopeProvider>);
  const toggle = await screen.findByRole("button", { name: "Automatic worktree cleanup" });
  expect(toggle).toHaveAttribute("aria-expanded", "false");
  expect(screen.queryByRole("table", { name: "Automatic worktree cleanup by project" })).toBeNull();
  await user.click(toggle);
  expect(toggle).toHaveAttribute("aria-expanded", "true");
  expect(await screen.findByRole("table", { name: "Automatic worktree cleanup by project" })).toBeVisible();
});

it("s-x-worktrees-cleanup: with every project in scope, cleanup shows global default plus one rule per project", async () => {
  render(<SettingsScopeProvider section="source-control"><WorktreeCleanup /></SettingsScopeProvider>);
  const table = await screen.findByRole("table", { name: "Automatic worktree cleanup by project" });
  expect(within(table).getByRole("columnheader", { name: "Project and cleanup rules" })).toBeVisible();
  expect(within(table).getByRole("columnheader", { name: "Automatic worktree cleanup" })).toBeVisible();
  // Each project row has a mode select named for its project, beside the rule rows' own selects.
  await waitFor(() => expect(within(table).getAllByRole("button", { name: /^Automatic worktree cleanup for / }).length).toBeGreaterThan(0));
});

it("s-projects: a selected project draws its unified icon button, name, checkouts, actions, defaults and the Danger group", async () => {
  window.location.hash = "#/settings/projects?project=mock:p-app&checkout=p-app";
  render(<SettingsScopeProvider section="projects"><ProjectsSection /></SettingsScopeProvider>);
  expect(await screen.findByText("Project icon")).toBeVisible();
  expect(screen.getByText("Emoji, an icon or your own image")).toBeVisible();
  expect(screen.getByRole("button", { name: "Change icon…" })).toBeVisible();
  expect(screen.getByText("Name")).toBeVisible();
  expect(screen.getByText("Checkouts")).toBeVisible();
  expect(screen.getByText("Folders for this project")).toBeVisible();
  expect((await screen.findAllByText("Actions")).length).toBeGreaterThan(0);
  expect(await screen.findByRole("button", { name: "Add action" })).toBeVisible();
  expect(screen.getByText("Fallback model")).toBeVisible();
  expect(screen.getByText("Danger")).toBeVisible();
  expect(screen.getByText("Remove project")).toBeVisible();
  expect(screen.getByText("Stops tracking it in Orbyn. Files on disk stay.")).toBeVisible();
  expect(screen.getByRole("button", { name: "Remove…" })).toBeVisible();
  // The design draws a Planned Add checkout button next to the folders; the app has none.
  expect(screen.queryByRole("button", { name: "Add checkout" })).toBeNull();
});

it("hides the redundant Checkouts row when Repositories shows the exact same single repository", async () => {
  const projectPath = (mock.handle("GET", "/api/projects").body as { path: string }[])[0]!.path;
  setReposApi({
    list: async () => ({
      project_id: "p-app",
      clone_directory: "/Users/dev/code",
      repositories: [
        { id: "r-1", name: "app", path: projectPath, branch: "main", trusted: true, is_git: true, has_remote: true, clone: null },
      ],
    }),
  } as never);
  window.location.hash = "#/settings/projects?project=mock:p-app&checkout=p-app";
  render(<SettingsScopeProvider section="projects"><ProjectsSection /></SettingsScopeProvider>);
  expect(await screen.findByRole("region", { name: "Repositories" })).toBeVisible();
  await waitFor(() => expect(screen.queryByText("Checkouts")).toBeNull());
});

it("s-x-projects-general: a project's Default model, Effort and options and Fallback model say they override General, and the Danger group ends the page with Remove project", async () => {
  window.location.hash = "#/settings/projects?project=mock:p-app&checkout=p-app";
  render(<SettingsScopeProvider section="projects"><ProjectsSection /></SettingsScopeProvider>);
  expect(await screen.findByText("Default model")).toBeVisible();
  expect(screen.getByText("Default for new threads in this project.")).toBeVisible();
  expect(screen.getByText("Effort and options")).toBeVisible();
  const fallback = await screen.findByRole("button", { name: "Fallback model" });
  expect(screen.getByText("Used when the default model is unavailable")).toBeVisible();
  expect(screen.getByRole("button", { name: "Remove…" })).toBeVisible();
  // The page order: Default model, then its effort and options, then Fallback model, then the Danger group.
  const order = ["Default model", "Effort and options", "Fallback model", "Danger", "Remove project"].map((text) => screen.getByText(text, { selector: "*" }));
  for (let at = 1; at < order.length; at += 1) {
    expect(order[at - 1]!.compareDocumentPosition(order[at]!) & Node.DOCUMENT_POSITION_FOLLOWING, order[at]!.textContent ?? "").toBeTruthy();
  }
  expect(fallback).toBeVisible();
  expect(screen.getByText("Stops tracking it in Orbyn. Files on disk stay.")).toBeVisible();
  // The design shows Provider, Model, Effort and Options as four rows; the app draws a model picker and one Effort and options row.
  // The design has no Workspace row, and neither does the app.
  expect(screen.queryByText("Workspace")).toBeNull();
});

it("s-projects-all: All projects renders a clickable list of workspace projects, Base directory, and no stray inheritance icons when nothing is overridden", async () => {
  const user = userEvent.setup();
  render(<SettingsScopeProvider section="projects"><ProjectsSection /></SettingsScopeProvider>);
  const projectsGroup = await screen.findByRole("region", { name: "Projects" });
  expect(projectsGroup).toBeVisible();
  expect(await screen.findByRole("textbox", { name: "Base directory" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Choose…" })).toBeVisible();
  const manageButtons = await screen.findAllByRole("button", { name: /^Manage / });
  // Project management and model defaults load independently.
  const defaultModelRow = (await screen.findByText("Default model")).closest(".setting-line") as HTMLElement;
  expect(defaultModelRow.querySelectorAll(".setting-inheritance-actions .icon-btn")).toHaveLength(0);
  const effortRow = (await screen.findByText("Effort and options")).closest(".setting-line") as HTMLElement;
  expect(effortRow.querySelectorAll(".setting-inheritance-actions .icon-btn")).toHaveLength(0);
  await user.click(manageButtons[0]!);
  expect(await screen.findByText("Project icon")).toBeVisible();
});

it("keeps automatic pull usable when the service rejects attribution and retries only that read", async () => {
  const user = userEvent.setup();
  serveForges([]);
  const service = fetch;
  const reads: string[][] = [];
  let supported = false;
  vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => {
    if (url === "/api/settings/preferences/query") {
      const { keys } = JSON.parse(String(init?.body)) as { keys: string[] };
      reads.push(keys);
      if (!supported && keys.includes("orbyn_coauthor_attribution")) {
        return new Response(JSON.stringify({ code: "invalid_input", message: "Unknown setting orbyn_coauthor_attribution" }),
          { status: 400, headers: { "content-type": "application/json" } });
      }
    }
    return service(url, init);
  }));
  render(<SettingsScopeProvider section="source-control"><SourceControlSection /></SettingsScopeProvider>);
  const failure = await screen.findByText("Unknown setting orbyn_coauthor_attribution");
  expect(screen.queryByRole("button", { name: "Agent attribution" })).toBeNull();
  expect(sentEdits()).toEqual([]);
  const row = (await screen.findByText("Automatically pull", { selector: ".setting-line-title" })).closest(".setting-line") as HTMLElement;
  const toggle = within(row).getByRole("switch");
  const next = toggle.getAttribute("aria-checked") !== "true";
  await user.click(toggle);
  await waitFor(() => expect(sentEdits()).toEqual([{ auto_pull: { op: "set", value: next } }]));
  await waitFor(() => expect(within(row).getByRole("switch")).toBeEnabled());
  supported = true;
  reads.length = 0;
  await user.click(within(failure.closest('[role="alert"]') as HTMLElement).getByRole("button", { name: "Retry" }));
  expect(await screen.findByRole("button", { name: "Agent attribution" })).toBeVisible();
  expect(reads).toEqual([["orbyn_coauthor_attribution", "remove_agent_credits_on_merge"]]);
  expect(sentEdits()).toHaveLength(1);
});

it("s-source-coauthor: unified Agent attribution reconciles coauthor + strip-on-merge with standard scoped inheritance", async () => {
  const user = userEvent.setup();
  serveForges([]);
  const globalView = render(<SettingsScopeProvider section="source-control"><SourceControlSection /></SettingsScopeProvider>);
  const select = await screen.findByRole("button", { name: "Agent attribution" });
  expect(select).toHaveTextContent("Include in commits & PRs");
  await user.click(select);
  await user.click(screen.getByRole("option", { name: "Off" }));
  await waitFor(() => expect(sentEdits()).toEqual([
    { orbyn_coauthor_attribution: { op: "set", value: false }, remove_agent_credits_on_merge: { op: "set", value: true } },
  ]));
  await waitFor(() => expect(screen.getByRole("button", { name: "Agent attribution" })).toHaveTextContent("Off"));
  globalView.unmount();

  window.location.hash = "#/settings/source-control?project=mock%3Ap-app&checkout=p-app";
  render(<SettingsScopeProvider section="source-control"><SourceControlSection /></SettingsScopeProvider>);
  const scopedSelect = await screen.findByRole("button", { name: "Agent attribution" });
  expect(scopedSelect).toHaveTextContent("Off");
  expect(screen.queryByRole("radiogroup", { name: "Co-authored attribution" })).toBeNull();

  await user.click(scopedSelect);
  await user.click(screen.getByRole("option", { name: "Include while working, strip on merge" }));
  await waitFor(() => expect(sentEdits().at(-1)).toEqual({
    orbyn_coauthor_attribution: { op: "set", value: true },
    remove_agent_credits_on_merge: { op: "set", value: true },
  }));
  await waitFor(() => expect(screen.getByRole("button", { name: "Agent attribution" })).toHaveTextContent("Include while working, strip on merge"));

  await user.click(await screen.findByRole("button", { name: "Use inherited value for Agent attribution" }));
  await waitFor(() => expect(sentEdits().at(-1)).toEqual({
    orbyn_coauthor_attribution: { op: "inherit" },
    remove_agent_credits_on_merge: { op: "inherit" },
  }));
  await waitFor(() => expect(screen.getByRole("button", { name: "Agent attribution" })).toHaveTextContent("Off"));
});

it("honors ScopeSentence for IssueTrackersSettings without spooky mutation from RepositoryAccess, and hides second Project dropdown when scoped", async () => {
  const user = userEvent.setup();
  serveForges([]);
  useWorkspace.setState({
    projects: {
      data: [
        { id: "p-app", name: "orbyn-engineering-app", path: "/Users/dev/code/app", trusted: true, is_git: true, managed: false, scratch: false, created_at: "2026-10-01T00:00:00Z" },
        { id: "p-site", name: "marketing-site", path: "/Users/dev/code/site", trusted: true, is_git: true, managed: false, scratch: false, created_at: "2026-10-02T00:00:00Z" },
      ],
      error: null,
      loading: false,
    },
  });
  const issues = createIssuesMock({
    trackers: [
      { tracker: "github", connected: true },
      { tracker: "linear", connected: true, host: "https://api.linear.app", scope: "ORB" },
    ],
    scopes: {
      linear: { scopes: ["Orbyn team", "Platform"], can_list: true },
    },
  });
  setIssuesApi(issues);

  render(
    <SettingsScopeProvider section="source-control">
      <ScopeSentence />
      <SourceControlSection initialTab="forges" />
    </SettingsScopeProvider>,
  );

  expect(await screen.findByRole("button", { name: "Project scope: All projects" })).toBeEnabled();
  const repoAccess = await screen.findByRole("region", { name: "Repository access" });
  expect(repoAccess).toBeVisible();
  expect(repoAccess).toHaveAttribute("id", "source-control-repository-access");
  // In All projects scope with >= 2 projects, RepositoryAccess has a local Project picker,
  // and switching it does NOT mutate IssueTrackersSettings.
  const projectPicker = within(repoAccess).getByRole("button", { name: "Project" });
  expect(projectPicker).toHaveTextContent("orbyn-engineering-app");
  expect(screen.queryByText(/Repository for /)).toBeNull();
  await user.click(projectPicker);
  await user.click(screen.getByRole("option", { name: "marketing-site" }));
  expect(projectPicker).toHaveTextContent("marketing-site");
  expect(screen.queryByText(/Repository for /)).toBeNull();

  // Selecting a project in ScopeSentence eliminates the second Project dropdown in RepositoryAccess
  // and scopes IssueTrackersSettings directly to that project.
  await user.click(screen.getByRole("button", { name: "Project scope: All projects" }));
  await user.click(screen.getByRole("menuitemradio", { name: "orbyn-engineering-app" }));
  await waitFor(() => expect(within(screen.getByRole("region", { name: "Repository access" })).queryByRole("button", { name: "Project" })).toBeNull());
  expect(await screen.findByText("None chosen")).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Choose… Linear repository" }));
  await user.click(await screen.findByRole("radio", { name: "Orbyn team" }));
  await user.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(issues.writes).toContain("bind:p-app:linear:Orbyn team"));
});

it("keeps the sole project's repository access and tracker bindings while the scope catalog loads", async () => {
  serveForges([]);
  useWorkspace.setState({
    projects: {
      data: [
        { id: "p-app", name: "orbyn-engineering-app", path: "/Users/dev/code/app", trusted: true, is_git: true, managed: false, scratch: false, created_at: "2026-10-01T00:00:00Z" },
      ],
      error: null,
      loading: false,
    },
  });
  const issues = createIssuesMock({
    trackers: [
      { tracker: "github", connected: true },
      { tracker: "linear", connected: true, host: "https://api.linear.app", scope: "ORB" },
    ],
    bound: { tracker: "linear", scope: "Orbyn team" },
  });
  const asked: string[] = [];
  const binding = issues.binding;
  issues.binding = async (projectId, signal) => { asked.push(projectId); return binding(projectId, signal); };
  setIssuesApi(issues);
  const service = fetch;
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
    if (String(input) === "/api/settings/project-scopes") return new Promise<Response>(() => undefined);
    return service(input, init);
  }));
  render(
    <SettingsScopeProvider section="source-control">
      <ScopeSentence />
      <SourceControlSection initialTab="forges" />
    </SettingsScopeProvider>,
  );
  expect(await screen.findByRole("button", { name: "Project scope: Loading projects…" })).toBeDisabled();
  expect(await screen.findByRole("region", { name: "Repository access" })).toBeVisible();
  const row = (await screen.findByText("Repository", { selector: ".sub" })).closest("[role=row]") as HTMLElement;
  expect(await within(row).findByText("Orbyn team")).toBeVisible();
  expect(asked).toEqual(["p-app"]);
});

it("keeps the sole project's repository access and tracker bindings after the scope catalog fails", async () => {
  serveForges([]);
  useWorkspace.setState({
    projects: {
      data: [
        { id: "p-app", name: "orbyn-engineering-app", path: "/Users/dev/code/app", trusted: true, is_git: true, managed: false, scratch: false, created_at: "2026-10-01T00:00:00Z" },
      ],
      error: null,
      loading: false,
    },
  });
  const issues = createIssuesMock({
    trackers: [
      { tracker: "github", connected: true },
      { tracker: "linear", connected: true, host: "https://api.linear.app", scope: "ORB" },
    ],
    bound: { tracker: "linear", scope: "Orbyn team" },
  });
  const asked: string[] = [];
  const binding = issues.binding;
  issues.binding = async (projectId, signal) => { asked.push(projectId); return binding(projectId, signal); };
  setIssuesApi(issues);
  mock.fail("/api/settings/project-scopes", 1, 503, "unavailable", "The service is unavailable.");
  render(
    <SettingsScopeProvider section="source-control">
      <ScopeSentence />
      <SourceControlSection initialTab="forges" />
    </SettingsScopeProvider>,
  );
  expect(await screen.findByRole("alert")).toHaveTextContent("The service is unavailable.");
  expect(await screen.findByRole("region", { name: "Repository access" })).toBeVisible();
  const row = (await screen.findByText("Repository", { selector: ".sub" })).closest("[role=row]") as HTMLElement;
  expect(await within(row).findByText("Orbyn team")).toBeVisible();
  expect(asked).toEqual(["p-app"]);
});

it("resolves no project while the scope catalog loads or fails when >= 2 projects exist", async () => {
  serveForges([]);
  useWorkspace.setState({
    projects: {
      data: [
        { id: "p-app", name: "orbyn-engineering-app", path: "/Users/dev/code/app", trusted: true, is_git: true, managed: false, scratch: false, created_at: "2026-10-01T00:00:00Z" },
        { id: "p-site", name: "marketing-site", path: "/Users/dev/code/site", trusted: true, is_git: true, managed: false, scratch: false, created_at: "2026-10-02T00:00:00Z" },
      ],
      error: null,
      loading: false,
    },
  });
  const issues = createIssuesMock({
    trackers: [
      { tracker: "github", connected: true },
      { tracker: "linear", connected: true, host: "https://api.linear.app", scope: "ORB" },
    ],
    bound: { tracker: "linear", scope: "Orbyn team" },
  });
  const asked: string[] = [];
  const binding = issues.binding;
  issues.binding = async (projectId, signal) => { asked.push(projectId); return binding(projectId, signal); };
  setIssuesApi(issues);
  const service = fetch;
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
    if (String(input) === "/api/settings/project-scopes") return new Promise<Response>(() => undefined);
    return service(input, init);
  }));
  const loading = render(
    <SettingsScopeProvider section="source-control">
      <ScopeSentence />
      <SourceControlSection initialTab="forges" />
    </SettingsScopeProvider>,
  );
  expect(await screen.findByRole("button", { name: "Project scope: Loading projects…" })).toBeDisabled();
  await screen.findByText("Linear", { selector: ".name" });
  expect(screen.queryByRole("region", { name: "Repository access" })).toBeNull();
  expect(screen.queryByText("Repository", { selector: ".sub" })).toBeNull();
  expect(asked).toEqual([]);
  loading.unmount();
  vi.stubGlobal("fetch", service);

  mock.fail("/api/settings/project-scopes", 1, 503, "unavailable", "The service is unavailable.");
  render(
    <SettingsScopeProvider section="source-control">
      <ScopeSentence />
      <SourceControlSection initialTab="forges" />
    </SettingsScopeProvider>,
  );
  expect(await screen.findByRole("alert")).toHaveTextContent("The service is unavailable.");
  await screen.findByText("Linear", { selector: ".name" });
  expect(screen.queryByRole("region", { name: "Repository access" })).toBeNull();
  expect(screen.queryByText("Repository", { selector: ".sub" })).toBeNull();
  expect(asked).toEqual([]);
});

it("edits a project override after choosing the project in the scope selector", async () => {
  const user = userEvent.setup();
  serveForges([]);
  window.location.hash = "#/settings/source-control";
  render(
    <SettingsScopeProvider section="source-control">
      <ScopeSentence />
      <SourceControlSection />
    </SettingsScopeProvider>,
  );
  await user.click(await screen.findByRole("button", { name: "Project scope: All projects" }));
  await user.click(screen.getByRole("menuitemradio", { name: "orbyn-engineering-app" }));
  expect(await screen.findByRole("button", { name: "Project scope: orbyn-engineering-app" })).toBeEnabled();
  const select = await screen.findByRole("button", { name: "Agent attribution" });
  await user.click(select);
  await user.click(screen.getByRole("option", { name: "Off" }));
  await waitFor(() => expect(sentEdits().at(-1)).toEqual({
    orbyn_coauthor_attribution: { op: "set", value: false },
    remove_agent_credits_on_merge: { op: "set", value: true },
  }));
  expect(preferenceWrites().at(-1)?.scope).toEqual({ selection: { kind: "project_group", group_key: "mock:p-app" } });
});

it("formats Agent attribution provenance with unified mode labels and explains legacy (false, false) accurately", async () => {
  const user = userEvent.setup();
  serveForges([]);
  mock.handle("PUT", "/api/projects/p-app/preferences", {
    values: { orbyn_coauthor_attribution: true, remove_agent_credits_on_merge: true },
  });
  window.location.hash = "#/settings/source-control";
  const allView = render(<SettingsScopeProvider section="source-control"><SourceControlSection /></SettingsScopeProvider>);
  const select = await screen.findByRole("button", { name: "Agent attribution" });
  const row = select.closest(".setting-line") as HTMLElement;
  await user.click(within(row).getByRole("button", { name: "Default" }));
  const dialog = await screen.findByRole("dialog", { name: "Agent attribution" });
  expect(within(dialog).getByText("Include while working, strip on merge")).toBeVisible();
  expect(within(dialog).queryByText("On")).toBeNull();
  allView.unmount();

  mock.handle("PUT", "/api/preferences", {
    values: { orbyn_coauthor_attribution: false, remove_agent_credits_on_merge: false },
  });
  render(<SettingsScopeProvider section="source-control"><SourceControlSection /></SettingsScopeProvider>);
  expect(await screen.findByText(/Do not add co-author trailers\. Saving Off also strips agent credit lines when merging PRs\./)).toBeVisible();
});

it("syncs activeTab back to Git & PRs when navigating from ?tab=worktrees back to bare #/settings/source-control", async () => {
  const user = userEvent.setup();
  serveForges([]);
  window.location.hash = "#/settings/source-control?tab=worktrees";
  render(<SettingsScopeProvider section="source-control"><SourceControlSection /></SettingsScopeProvider>);
  expect(screen.getByRole("tab", { name: "Worktrees" })).toHaveAttribute("aria-selected", "true");
  window.location.hash = "#/settings/source-control";
  window.dispatchEvent(new HashChangeEvent("hashchange"));
  await waitFor(() => expect(screen.getByRole("tab", { name: "Git & PRs" })).toHaveAttribute("aria-selected", "true"));
  await user.click(screen.getByRole("tab", { name: "Forges & Accounts" }));
  expect(window.location.hash).toBe("#/settings/providers?tab=forges");
});
