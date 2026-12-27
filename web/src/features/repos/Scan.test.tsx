import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { ApiFailure } from "../../api/client";
import { createReposMock } from "../../../mock/repos";
import { setReposApi } from "./api";
import type { RepoScan } from "./contract";
import { ScanDialog, type ScanMode } from "./Scan";

const shell = vi.hoisted(() => ({ attached: false }));
vi.mock("../../api/shell", () => ({ inDesktopApp: () => shell.attached }));

const bridgeWith = (invoke?: (command: string) => unknown) => {
  (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = invoke ? { invoke } : undefined;
};

afterEach(() => {
  setReposApi(null);
  vi.unstubAllGlobals();
  bridgeWith();
  shell.attached = false;
});

const open = (mode: ScanMode = "folder", mock = createReposMock(), projectName = "orbyn") => {
  setReposApi(mock);
  const changed = vi.fn();
  const closed = vi.fn();
  render(<ScanDialog projectId="p1" projectName={projectName} mode={mode} onClose={closed} onChanged={changed} />);
  return {
    mock,
    changed,
    closed,
    dialog: screen.getByRole("dialog", { name: "Scan a folder for repositories" }),
  };
};

const scanOf = async (dialog: HTMLElement, path: string) => {
  const user = userEvent.setup();
  await user.type(within(dialog).getByRole("textbox", { name: "Folder or .code-workspace file" }), path);
  await user.click(within(dialog).getByRole("button", { name: "Scan" }));
  return { user, results: await within(dialog).findByRole("region", { name: "Scan results" }) };
};

it("scans only when asked, renders batch checklist rows with pills, and writes nothing", async () => {
  const { mock, dialog } = open();
  expect(mock.scans).toEqual([]);
  expect(within(dialog).getByText(/Nothing is added or trusted until you confirm/)).toBeVisible();
  expect(within(dialog).getByText("orbyn")).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Add 0 repositories" })).toBeDisabled();

  const { results } = await scanOf(dialog, "/work");
  expect(mock.scans).toEqual(["scan:/work"]);
  expect(mock.writes).toEqual([]);

  const docsCheck = within(results).getByRole("checkbox", { name: /orbyn-docs/ });
  const plannerCheck = within(results).getByRole("checkbox", { name: /orbyn-planner/ });
  const notesCheck = within(results).getByRole("checkbox", { name: /notes/ });

  expect(docsCheck).toBeChecked();
  expect(docsCheck).toBeEnabled();
  expect(plannerCheck).toBeChecked();
  expect(plannerCheck).toBeDisabled();
  expect(plannerCheck.closest("li")).toHaveAttribute("data-dim", "true");
  expect(notesCheck).toBeChecked();
  expect(notesCheck).toBeEnabled();

  const docsRow = docsCheck.closest("li") as HTMLElement;
  expect(within(docsRow).getByText("Git")).toBeVisible();
  expect(within(docsRow).getByText("Child")).toBeVisible();

  const plannerRow = plannerCheck.closest("li") as HTMLElement;
  expect(within(plannerRow).getByText("In project")).toBeVisible();
  expect(within(plannerRow).getByText("Child")).toBeVisible();

  const notesRow = notesCheck.closest("li") as HTMLElement;
  expect(within(notesRow).getByText("Plain folder")).toBeVisible();
  expect(within(notesRow).getByText("Child")).toBeVisible();

  expect(within(dialog).getByText("2 selected · asks to trust after adding")).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Add 2 repositories" })).toBeEnabled();
});

it("updates the selected count and primary button label when rows are toggled", async () => {
  const { dialog } = open();
  const { user, results } = await scanOf(dialog, "/work");

  await user.click(within(results).getByRole("checkbox", { name: /notes/ }));
  expect(within(dialog).getByText("1 selected · asks to trust after adding")).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Add 1 repository" })).toBeEnabled();

  await user.click(within(results).getByRole("checkbox", { name: /orbyn-docs/ }));
  expect(within(dialog).queryByText(/asks to trust after adding/)).toBeNull();
  const zeroBtn = within(dialog).getByRole("button", { name: "Add 0 repositories" });
  expect(zeroBtn).toBeDisabled();
  expect(zeroBtn).toHaveAttribute("aria-disabled", "true");
});

it("shows workspace helper note, Workspace badges, Refused pills, and truncated warning banner", async () => {
  const scan = (): RepoScan => ({
    path: "~/Documents/Github/orbyn.code-workspace",
    is_git: false,
    code_workspace_file: "~/Documents/Github/orbyn.code-workspace",
    truncated: true,
    folders: [
      { name: "orbyn-engine", path: "~/Documents/Github/orbyn-engine", is_git: true, source: "code_workspace", in_project: false, refused: null },
      { name: "../shared-secrets", path: "~/Documents/shared-secrets", is_git: true, source: "code_workspace", in_project: false, refused: "outside" },
      { name: "orbyn-legacy", path: "~/Documents/Github/orbyn-legacy", is_git: false, source: "code_workspace", in_project: false, refused: "missing" },
      { name: "README.md", path: "~/Documents/Github/README.md", is_git: false, source: "code_workspace", in_project: false, refused: "not_directory" },
    ],
  });
  const { dialog } = open("workspace", createReposMock({ scan }));
  expect(within(dialog).queryByRole("button", { name: "Browse…" })).toBeNull();

  const { results } = await scanOf(dialog, "~/Documents/Github/orbyn.code-workspace");

  expect(within(dialog).getByText(/Workspace file:/)).toBeVisible();
  expect(within(dialog).getByText("orbyn.code-workspace")).toBeVisible();
  expect(within(dialog).getByText(/Scanned folders start untrusted\./)).toBeVisible();

  const banner = within(results).getByRole("status");
  expect(banner).toHaveTextContent("Showing the first 64 folders found (truncated at 64). Narrow the path if a repository is missing.");

  const engineRow = within(results).getByRole("checkbox", { name: /orbyn-engine/ }).closest("li") as HTMLElement;
  expect(within(engineRow).getByText("Git")).toBeVisible();
  expect(within(engineRow).getByText("Workspace")).toBeVisible();

  for (const [name, reason, note] of [
    ["../shared-secrets", "Refused · outside", "Resolves outside the workspace file’s folder; pick it with Add folder."],
    ["orbyn-legacy", "Refused · missing", "Folder does not exist on disk."],
    ["README.md", "Refused · not_directory", "Path points to a file, not a folder."],
  ] as const) {
    const check = within(results).getByRole("checkbox", { name: new RegExp(name.replace(".", "\\.")) });
    expect(check).not.toBeChecked();
    expect(check).toBeDisabled();
    const row = check.closest("li") as HTMLElement;
    expect(row).toHaveAttribute("data-dim", "true");
    expect(within(row).getByText(reason)).toBeVisible();
    expect(within(row).getByText(note)).toBeVisible();
    expect(within(row).getByText("Workspace")).toBeVisible();
  }

  expect(within(dialog).getByText("1 selected · asks to trust after adding")).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Add 1 repository" })).toBeEnabled();
});

it("shows a plain raised empty-scan message (not an alert) and disabled Add 0 repositories", async () => {
  const scan = (): RepoScan => ({ path: "/empty-sandbox", is_git: false, code_workspace_file: null, truncated: false, folders: [] });
  const { dialog } = open("folder", createReposMock({ scan }));
  const { results } = await scanOf(dialog, "/empty-sandbox");

  expect(within(dialog).queryByRole("alert")).toBeNull();
  expect(within(results).getByText(/No folders found in/)).toBeVisible();
  expect(within(results).getByText("/empty-sandbox")).toBeVisible();
  expect(within(results).getByText(/Pick another folder or/)).toBeVisible();

  const btn = within(dialog).getByRole("button", { name: "Add 0 repositories" });
  expect(btn).toBeDisabled();
  expect(btn).toHaveAttribute("aria-disabled", "true");
});

it("offers Browse… in the desktop app and fills the field without scanning or writing", async () => {
  shell.attached = true;
  const invoke = vi.fn(() => "/Users/me/workspace");
  bridgeWith(invoke);
  const { mock, dialog } = open();
  const user = userEvent.setup();
  await user.click(within(dialog).getByRole("button", { name: "Browse…" }));
  await waitFor(() =>
    expect(within(dialog).getByRole("textbox", { name: "Folder or .code-workspace file" })).toHaveValue("/Users/me/workspace"),
  );
  expect(invoke).toHaveBeenCalledExactlyOnceWith("pick_folder");
  expect(mock.scans).toEqual([]);
  expect(mock.writes).toEqual([]);
});

it("does not offer the folder-only Browse… button in .code-workspace mode on desktop, while keeping manual path scan working", async () => {
  shell.attached = true;
  const invoke = vi.fn(() => "/Users/me/not-a-workspace-file");
  bridgeWith(invoke);
  const { mock, dialog } = open("workspace");
  expect(within(dialog).queryByRole("button", { name: "Browse…" })).toBeNull();
  expect(invoke).not.toHaveBeenCalled();

  const { results } = await scanOf(dialog, "~/Documents/Github/orbyn.code-workspace");
  expect(within(results).getByText("orbyn-docs")).toBeVisible();
  expect(mock.scans).toEqual(["scan:~/Documents/Github/orbyn.code-workspace"]);
  expect(invoke).not.toHaveBeenCalled();
});

it("batch-adds selected repositories once on double click, prompts to trust each untrusted one, and then closes", async () => {
  const { mock, changed, closed, dialog } = open();
  const { user } = await scanOf(dialog, "/work");

  await user.dblClick(within(dialog).getByRole("button", { name: "Add 2 repositories" }));
  await waitFor(() => expect(mock.writes).toEqual(["add:/work/orbyn-docs", "add:/work/notes"]));
  expect(changed).toHaveBeenCalledTimes(1);

  const firstPrompt = await screen.findByRole("dialog", { name: "Trust orbyn-docs?" });
  expect(mock.writes).toEqual(["add:/work/orbyn-docs", "add:/work/notes"]);
  await user.click(within(firstPrompt).getByRole("button", { name: "Trust folder" }));
  await waitFor(() => expect(mock.writes).toEqual(["add:/work/orbyn-docs", "add:/work/notes", "trust:orbyn-docs"]));

  const secondPrompt = await screen.findByRole("dialog", { name: "Trust notes?" });
  await user.click(within(secondPrompt).getByRole("button", { name: "Don’t trust" }));
  await waitFor(() => expect(closed).toHaveBeenCalledTimes(1));
  expect(mock.writes).toEqual(["add:/work/orbyn-docs", "add:/work/notes", "trust:orbyn-docs"]);
});

it("shows why an add failed on partial batch failure, marks succeeded rows, and allows retrying the rest", async () => {
  const mock = createReposMock();
  const realAdd = mock.addFolder;
  let calls = 0;
  mock.addFolder = async (projectId, path) => {
    calls += 1;
    if (calls === 2) throw new ApiFailure("repo_failed", "The service could not do that.", 502);
    return realAdd(projectId, path);
  };

  const { changed, closed, dialog } = open("folder", mock);
  const { user, results } = await scanOf(dialog, "/work");

  await user.click(within(dialog).getByRole("button", { name: "Add 2 repositories" }));

  expect(await within(dialog).findByRole("alert")).toHaveTextContent("Couldn't add notes. The service could not do that.");
  expect(mock.writes).toEqual(["add:/work/orbyn-docs"]);
  expect(changed).toHaveBeenCalledTimes(1);
  expect(closed).not.toHaveBeenCalled();

  const docsRow = within(results).getByRole("checkbox", { name: /orbyn-docs/ }).closest("li") as HTMLElement;
  expect(within(docsRow).getByText("Added, not trusted")).toBeVisible();
  expect(within(docsRow).getByRole("button", { name: "Trust… orbyn-docs" })).toBeEnabled();

  expect(within(dialog).getByRole("button", { name: "Add 1 repository" })).toBeEnabled();
  await user.click(within(dialog).getByRole("button", { name: "Add 1 repository" }));
  await waitFor(() => expect(mock.writes).toEqual(["add:/work/orbyn-docs", "add:/work/notes"]));

  const trustNotes = await screen.findByRole("dialog", { name: "Trust notes?" });
  await user.click(within(trustNotes).getByRole("button", { name: "Don’t trust" }));
  await waitFor(() => expect(closed).toHaveBeenCalledTimes(1));
});

it("keeps the newest scan when an older one answers late", async () => {
  let release: (value: RepoScan | null) => void = () => {};
  const slow = new Promise<RepoScan | null>((resolve) => { release = resolve; });
  const mock = createReposMock();
  const real = mock.scan;
  let calls = 0;
  mock.scan = (project, path, signal) => (++calls === 1 ? slow : real(project, path, signal));
  const { dialog } = open("folder", mock);
  const user = userEvent.setup();
  const field = within(dialog).getByRole("textbox", { name: "Folder or .code-workspace file" });
  await user.type(field, "/old");
  await user.click(within(dialog).getByRole("button", { name: "Scan" }));
  await user.clear(field);
  await user.type(field, "/new");
  await user.click(within(dialog).getByRole("button", { name: "Scan" }));
  const results = await within(dialog).findByRole("region", { name: "Scan results" });
  await act(async () => {
    release({
      path: "/old",
      is_git: false,
      code_workspace_file: null,
      truncated: false,
      folders: [{ name: "stale", path: "/old/stale", is_git: true, source: "child", in_project: false, refused: null }],
    });
    await Promise.resolve();
  });
  expect(within(results).queryByText("stale")).toBeNull();
  expect(within(results).getByText("orbyn-docs")).toBeVisible();
});

it("renders hostile service text as text", async () => {
  const scan = (): RepoScan => ({
    path: "/w",
    is_git: false,
    code_workspace_file: null,
    truncated: false,
    folders: [
      { name: "<img src=x onerror=alert(1)>", path: "/w/<b>x</b>", is_git: true, source: "child", in_project: false, refused: null },
    ],
  });
  const { dialog } = open("folder", createReposMock({ scan }));
  const { results } = await scanOf(dialog, "/w");
  expect(within(results).getByText("<img src=x onerror=alert(1)>")).toBeVisible();
  expect(results.querySelector("img, b")).toBeNull();
});

it("says so, with no error, when the service has no scan route", async () => {
  const fetching = vi.fn(async () => new Response(JSON.stringify({ code: "not_found", message: "x" }), { status: 404 }));
  vi.stubGlobal("fetch", fetching);
  setReposApi(null);
  render(<ScanDialog projectId="p1" mode="folder" onClose={() => {}} onChanged={() => {}} />);
  const dialog = screen.getByRole("dialog", { name: "Scan a folder for repositories" });
  const user = userEvent.setup();
  await user.type(within(dialog).getByRole("textbox", { name: "Folder or .code-workspace file" }), "/w");
  await user.click(within(dialog).getByRole("button", { name: "Scan" }));
  expect(await within(dialog).findByRole("status")).toHaveTextContent("cannot scan a folder");
  expect(within(dialog).queryByRole("alert")).toBeNull();
});

it("disables Add N repositories while a re-scan is in flight", async () => {
  let release: (value: RepoScan | null) => void = () => {};
  const second = new Promise<RepoScan | null>((resolve) => { release = resolve; });
  const mock = createReposMock();
  const real = mock.scan;
  let calls = 0;
  mock.scan = (project, path, signal) => (++calls === 2 ? second : real(project, path, signal));

  const { dialog } = open("folder", mock);
  const { user, results } = await scanOf(dialog, "/work");
  const addBtn = within(dialog).getByRole("button", { name: "Add 2 repositories" });
  expect(addBtn).toBeEnabled();

  const field = within(dialog).getByRole("textbox", { name: "Folder or .code-workspace file" });
  await user.clear(field);
  await user.type(field, "/second");
  await user.click(within(dialog).getByRole("button", { name: "Scan" }));

  expect(within(dialog).getByRole("status")).toHaveTextContent("Reading…");
  expect(addBtn).toBeDisabled();
  expect(addBtn).toHaveAttribute("aria-disabled", "true");
  expect(within(results).getByRole("checkbox", { name: /orbyn-docs/ })).toBeDisabled();
  expect(mock.writes).toEqual([]);

  await act(async () => {
    release({
      path: "/second",
      is_git: false,
      code_workspace_file: null,
      truncated: false,
      folders: [{ name: "fresh-repo", path: "/second/fresh-repo", is_git: true, source: "child", in_project: false, refused: null }],
    });
    await Promise.resolve();
  });

  expect(within(dialog).queryByText("Reading…")).toBeNull();
  expect(await within(dialog).findByRole("button", { name: "Add 1 repository" })).toBeEnabled();
});

it("closes cleanly without TrustDialog when added folders are already trusted", async () => {
  const mock = createReposMock();
  const realAdd = mock.addFolder;
  mock.addFolder = async (projectId, path) => ({ ...(await realAdd(projectId, path)), trusted: true });

  const { changed, closed, dialog } = open("folder", mock);
  const { user } = await scanOf(dialog, "/work");

  await user.click(within(dialog).getByRole("button", { name: "Add 2 repositories" }));
  await waitFor(() => expect(closed).toHaveBeenCalledTimes(1));
  expect(changed).toHaveBeenCalledTimes(1);
  expect(mock.writes).toEqual(["add:/work/orbyn-docs", "add:/work/notes"]);
  expect(screen.queryByRole("dialog", { name: /^Trust / })).toBeNull();
});

it("submits a scan when pressing Enter in the path field", async () => {
  const { mock, dialog } = open();
  const user = userEvent.setup();
  const field = within(dialog).getByRole("textbox", { name: "Folder or .code-workspace file" });
  await user.type(field, "/work{Enter}");

  const results = await within(dialog).findByRole("region", { name: "Scan results" });
  expect(within(results).getByText("orbyn-docs")).toBeVisible();
  expect(mock.scans).toEqual(["scan:/work"]);
  expect(mock.writes).toEqual([]);
});
