import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useWelcomeProgress } from "../../product/state/welcomeSteps";
import { installMockFetch } from "../../test-support";
import type { EngineStatus, Project } from "../../api/types";
import { SettingsPage } from "../settings";
import { CommandPalette } from "../workspace";
import { useUi } from "../../product/state/ui";
import { useConnection } from "../../product/state/connection";
import { useWorkspace } from "../../product/state/workspace";
import { resetHistoryImportForTests, startHistoryImport, useHistoryImport } from "./historyImport";
import { ChiefStartCard, WelcomeHost } from "./WelcomeWizard";

const engine = {
  id: "claude", name: "Claude", tier: "managed", installed: true, auth: "logged_in", version: "2.1.0",
  manual_hint: "", sign_in_command: "claude login", capabilities: { permission_modes: ["supervised"] },
} as unknown as EngineStatus;
const project = { id: "p1", name: "app", path: "/Users/dev/app", scratch: false, trusted: true } as unknown as Project;

function seed(engines: EngineStatus[], projects: Project[]) {
  useWorkspace.setState({ engines: { data: engines, error: null, loading: false }, projects: { data: projects, error: null, loading: false } });
}

beforeEach(() => {
  installMockFetch();
  resetHistoryImportForTests();
  window.location.hash = "#/settings/general";
  useUi.getState().setPrefs({ welcomeDone: true, welcomeHistoryDone: false });
  useUi.getState().setWelcomeStep(null);
});
afterEach(() => vi.unstubAllGlobals());

it("welcome-reopen: Settings General lists the unfinished steps without a separate finished-steps row", async () => {
  seed([engine], []);
  render(<SettingsPage section="general" onClose={() => undefined} />);
  expect(await screen.findByText("Welcome steps")).toBeInTheDocument();
  expect(screen.getByText("Two steps are unfinished: Add a project and Agent history.")).toBeInTheDocument();
  expect(screen.queryByText("Finished steps")).not.toBeInTheDocument();
});

it("welcome-reopen: Continue where I left off opens the first unfinished step on home", async () => {
  const user = userEvent.setup();
  seed([engine], []);
  render(<SettingsPage section="general" onClose={() => undefined} />);
  await user.click(await screen.findByRole("button", { name: "Continue where I left off" }));
  expect(useUi.getState().welcomeStep).toBe(2);
  expect(window.location.hash).toBe("#/");
});

it("welcome-reopen: reopened at the history step the steps read the scan before saying anything", async () => {
  const user = userEvent.setup();
  seed([engine], [project]);
  render(<SettingsPage section="general" onClose={() => undefined} />);
  await user.click(await screen.findByRole("button", { name: "Continue where I left off" }));
  expect(useUi.getState().welcomeStep).toBe(4);
  render(<WelcomeHost needsProject={false} />);
  // The mock service holds sessions, so the scan opens the ready state rather than the empty one.
  expect(await screen.findByRole("button", { name: /^Import \d+ sessions?$/ })).toBeInTheDocument();
  expect(screen.getByRole("img", { name: "Step 3 of 3" })).toBeInTheDocument();
});

it("welcome-reopen: skipping never marks a step done, so a closed welcome still lists every step it left", async () => {
  seed([], []);
  useUi.getState().setPrefs({ welcomeDone: true });
  render(<SettingsPage section="general" onClose={() => undefined} />);
  expect(await screen.findByText("Three steps are unfinished: Agents, Add a project and Agent history.")).toBeInTheDocument();
  expect(screen.queryByText("Finished steps")).toBeNull();
});

it("welcome-reopen: the command palette has a Welcome steps command, and the Welcome command still opens the page", async () => {
  const user = userEvent.setup();
  seed([engine], [project]);
  const onClose = vi.fn();
  render(<CommandPalette start="root" onClose={onClose} />);
  await user.type(await screen.findByRole("combobox"), "welcome");
  expect(await screen.findByRole("button", { name: /^Welcome$/ })).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: /^Welcome steps/ }));
  expect(useUi.getState().welcomeStep).toBe(4);
  expect(onClose).toHaveBeenCalled();
  expect(window.location.hash).toBe("#/");
  window.location.hash = "#/settings/general";
  render(<CommandPalette start="root" onClose={onClose} />);
  await user.type((await screen.findAllByRole("combobox")).at(-1)!, "welcome");
  await user.click((await screen.findAllByRole("button", { name: /^Welcome$/ })).at(-1)!);
  expect(window.location.hash).toBe("#/welcome");
});

const found = { engine: "claude", session_id: "h1", title: "Fix login", cwd: "/Users/dev/app", updated_at: new Date().toISOString(), project_id: "p1", importable: true, thread_id: null };

/** The scan answers per call (a number is a failing status); imports fail when asked to. */
function history(scans: (unknown[] | number)[], importOk: boolean) {
  installMockFetch();
  const service = fetch;
  let call = 0;
  vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => {
    const method = init?.method ?? "GET";
    if (String(url) === "/api/history/sessions" && method === "GET") {
      const answer = scans[Math.min(call++, scans.length - 1)]!;
      return typeof answer === "number" ? new Response("{}", { status: answer }) : new Response(JSON.stringify({ truncated: false, sessions: answer }), { status: 200 });
    }
    if (String(url) === "/api/history/import" && !importOk) return new Response("{}", { status: 500 });
    return service(url, init);
  }));
}

it("welcome-reopen: a failed scan on reopening says it could not look, not that nothing exists, and Scan again recovers", async () => {
  const user = userEvent.setup();
  history([500, [found]], true);
  seed([engine], [project]);
  useUi.getState().setWelcomeStep(4);
  render(<WelcomeHost needsProject={false} />);
  expect(await screen.findByText(/couldn’t look for past sessions/)).toBeInTheDocument();
  expect(screen.queryByText(/No past agent sessions found/)).toBeNull();
  expect(screen.getByRole("button", { name: "Finish" })).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Scan again" }));
  expect(await screen.findByRole("button", { name: "Import 1 session" })).toBeInTheDocument();
});

it("welcome-reopen: reopening after an import that left sessions behind scans again so they can be retried", async () => {
  history([[found]], false);
  seed([engine], [project]);
  startHistoryImport([found as never]);
  const task = renderHook(() => useHistoryImport());
  await waitFor(() => expect(task.result.current?.complete).toBe(true));
  expect(task.result.current?.failed).toBe(1);
  useUi.getState().setWelcomeStep(4);
  render(<WelcomeHost needsProject={false} />);
  expect(await screen.findByRole("button", { name: "Import 1 session" })).toBeInTheDocument();
});

it("welcome-reopen: the skills library alone does not finish the project step", () => {
  const library = { ...project, id: "lib", name: "skills", path: "/Users/dev/skills", library: true } as unknown as Project;
  seed([engine], [library]);
  const progress = renderHook(() => useWelcomeProgress());
  expect(progress.result.current.steps.find((step) => step.id === "project")?.done).toBe(false);
  useWorkspace.setState({ projects: { data: [library, project], error: null, loading: false } });
  const both = renderHook(() => useWelcomeProgress());
  expect(both.result.current.steps.find((step) => step.id === "project")?.done).toBe(true);
});

it("welcome-reopen: Back after a failed reopened scan, then Continue with a successful empty scan, says nothing was found rather than that it could not look", async () => {
  const user = userEvent.setup();
  history([500, []], true);
  seed([engine], [project]);
  useUi.getState().setWelcomeStep(4);
  render(<WelcomeHost needsProject={false} />);
  expect(await screen.findByText(/couldn’t look for past sessions/)).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Back" }));
  await user.click(await screen.findByRole("button", { name: "Continue" }));
  expect(await screen.findByText(/No past agent sessions found/)).toBeInTheDocument();
  expect(screen.queryByText(/couldn’t look for past sessions/)).toBeNull();
});

it("onboarding card: draws one calm Chief of Staff card with Start chat and Create my own", async () => {
  const start = vi.fn();
  const create = vi.fn();
  render(<ChiefStartCard projectName="Atlas" onStart={start} onCreate={create} />);
  expect(screen.getByRole("heading", { name: "Chief of Staff" })).toBeVisible();
  expect(screen.getByText("Coordinates tasks, code changes, and checks for Atlas.")).toBeVisible();
  expect(screen.getByRole("img", { name: "Chief of Staff" })).toBeVisible();
  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: "Start chat" }));
  await user.click(screen.getByRole("button", { name: "Create my own" }));
  expect(start).toHaveBeenCalledOnce();
  expect(create).toHaveBeenCalledOnce();
});

it("onboarding card: Start chat opens a new chat, and Create my own opens guided or Crew setup", async () => {
  const user = userEvent.setup();
  seed([engine], [project]);
  useUi.setState({ welcomeStep: 0, welcomeDone: false });
  const view = render(<WelcomeHost needsProject={false} />);
  expect(screen.getByRole("heading", { name: "Chief of Staff" })).toBeVisible();
  expect(screen.queryByRole("img", { name: /Step 1 of 3/ })).toBeNull();
  await user.click(screen.getByRole("button", { name: "Start chat" }));
  expect(useUi.getState().welcomeStep).toBeNull();
  expect(useUi.getState().welcomeDone).toBe(true);
  expect(window.location.hash).toBe("#/new/p1");

  useUi.setState({ welcomeStep: 0, welcomeDone: false });
  view.rerender(<WelcomeHost needsProject={false} />);
  await user.click(screen.getByRole("button", { name: "Create my own" }));
  expect(useUi.getState().welcomeStep).toBe(1);

  useConnection.setState({ crewPreview: true });
  try {
    useUi.setState({ welcomeStep: 0, welcomeDone: false });
    view.rerender(<WelcomeHost needsProject={false} />);
    await user.click(screen.getByRole("button", { name: "Create my own" }));
    expect(useUi.getState().welcomeStep).toBeNull();
    expect(window.location.hash).toContain("/crew/setup");
  } finally {
    useConnection.setState({ crewPreview: false });
  }
});
