import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { installMockFetch } from "../../test-support";
import type { EngineStatus, Project } from "../../api/types";
import { GeneralSection } from "../settings/sections/GeneralSection";
import { CommandPalette } from "../workspace/palette/CommandPalette";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { resetHistoryImportForTests } from "./historyImport";
import { WelcomeHost } from "./WelcomeWizard";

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

it("welcome-reopen: Settings General lists the unfinished steps and the finished ones with a check", async () => {
  seed([engine], []);
  render(<GeneralSection />);
  expect(await screen.findByText("Welcome steps")).toBeInTheDocument();
  expect(screen.getByText("Two steps are unfinished: Add a project and Agent history.")).toBeInTheDocument();
  expect(screen.getByText("Finished steps")).toBeInTheDocument();
  expect(screen.getByText("Agents")).toBeInTheDocument();
  expect(screen.getByRole("img", { name: "Finished" })).toBeInTheDocument();
});

it("welcome-reopen: Continue where I left off opens the first unfinished step on home", async () => {
  const user = userEvent.setup();
  seed([engine], []);
  render(<GeneralSection />);
  await user.click(await screen.findByRole("button", { name: "Continue where I left off" }));
  expect(useUi.getState().welcomeStep).toBe(2);
  expect(window.location.hash).toBe("#/");
});

it("welcome-reopen: reopened at the history step the steps read the scan before saying anything", async () => {
  const user = userEvent.setup();
  seed([engine], [project]);
  render(<GeneralSection />);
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
  render(<GeneralSection />);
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
