import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { installMockFetch, setViewportWidth } from "../../test-support";
import { holdFetch, wire, wireWrites } from "../../wire.test-support";
import { scanHistory } from "./api";
import type { EngineStatus } from "../../api/types";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { engineReadiness, WelcomeWizard } from "./WelcomeWizard";

const wizardWrites = () => wireWrites().filter((call) => call.path === "/api/settings/preferences");

const engine = (patch: Partial<EngineStatus>) => ({
  id: "claude", name: "Claude", tier: "managed", installed: true, auth: "logged_in", version: "2.1.0",
  manual_hint: "npm install -g claude", sign_in_command: "claude login",
  capabilities: { permission_modes: ["supervised", "auto_edits", "auto", "full_access"] }, ...patch,
}) as EngineStatus;

beforeEach(() => {
  installMockFetch();
  useUi.getState().setPrefs({ welcomeDone: false });
  useUi.getState().setWelcomeStep(0);
});
afterEach(() => vi.unstubAllGlobals());

it("names what each engine still needs", () => {
  expect(engineReadiness(engine({})).label).toBe("Ready");
  expect(engineReadiness(engine({ auth: "logged_out" }))).toMatchObject({ label: "Sign in needed", next: "claude login" });
  // The manual hint says how to update, which is no help before the engine exists.
  expect(engineReadiness(engine({ installed: false }))).toMatchObject({ label: "Not installed", next: null, step: "Install Claude, then check again." });
  expect(engineReadiness(engine({ support: "below_minimum", problem: "Version 0.9.2 is below minimum." }))).toMatchObject({ label: "Update needed", tone: "warn" });
  expect(engineReadiness(engine({ compatibility: { status: "broken", message: "Broken build." } }))).toMatchObject({ label: "Update needed", tone: "warn" });
  expect(engineReadiness(engine({ compatibility: { status: "graceful", message: "Graceful fallback." } }))).toMatchObject({ label: "Ready", tone: "accent" });
});

it("onboarding card declares the published design values", () => {
  const css = readFileSync(join(process.cwd(), "src/features/onboarding/styles/onboardingCard.css"), "utf8");
  expect(css).toMatch(/\.onboard-card\s*\{[^}]*border-radius:\s*16px;[^}]*box-shadow:\s*var\(--shadow-composer\);/s);
  expect(css).toMatch(/\.onboard-card h1\s*\{[^}]*font-size:\s*20px;/s);
  expect(css).toMatch(/\.onboard-card p\s*\{[^}]*font-size:\s*13\.5px;/s);
  expect(css).toMatch(/@media \(max-width: 520px\)\s*\{\s*\.onboard-card\s*\{\s*padding:\s*22px 18px;\s*\}\s*\}/s);
});

it("walks the overview, agents, projects and access, saving the chosen access mode", async () => {
  const user = userEvent.setup();
  useWorkspace.setState({
    engines: {
      data: [engine({ capabilities: { permission_modes: ["supervised", "auto", "full_access"] } as EngineStatus["capabilities"] }), engine({ id: "codex", name: "Codex", auth: "logged_out" })],
      error: null,
      loading: false,
    },
  });
  const onClose = vi.fn();
  render(<WelcomeWizard onClose={onClose} />);
  expect(screen.getByRole("heading", { name: "Chief of Staff" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Start chat" })).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Create my own" }));
  expect(screen.getByRole("img", { name: "Step 1 of 3" })).toBeInTheDocument();
  expect(screen.getByText("Ready")).toBeInTheDocument();
  // A signed-out agent shows the command to run, with a Copy action, and keeps Check again on offer.
  expect(screen.getByText("claude login")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Copy the Codex command" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Check again" })).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(screen.getByRole("img", { name: "Step 2 of 3" })).toBeInTheDocument();
  expect(screen.getByLabelText("Folder path")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: /Clone a repository/ })).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Skip for now" }));
  expect(screen.getByRole("img", { name: "Step 3 of 3" })).toBeInTheDocument();
  // Only the modes the chosen engine supports are offered, and Plan never is.
  expect(screen.getAllByRole("radio").map((radio) => radio.closest("label")?.querySelector("b")?.textContent)).toEqual(["Supervised", "Auto", "Full access"]);
  await user.click(screen.getByRole("radio", { name: /Supervised/ }));
  await user.click(screen.getByRole("button", { name: "Continue" }));
  // With saved history to bring in, access leads to the import step's ready state rather than closing at once.
  expect(await screen.findByRole("heading", { name: "Bring in your agent history" })).toBeInTheDocument();
  expect(wizardWrites()).toHaveLength(1);
  expect(wizardWrites()[0]).toMatchObject({ method: "PUT", body: { edits: { default_permission_mode: { op: "set", value: "supervised" } } } });
  // Nothing is imported until Import is pressed; pressing it switches to the progress view.
  await user.click(screen.getByRole("button", { name: "Import 2 sessions" }));
  await vi.waitFor(() => expect(screen.getByRole("button", { name: "Finish" })).toBeEnabled());
  await user.click(screen.getByRole("button", { name: "Finish" }));
  await vi.waitFor(() => expect(onClose).toHaveBeenCalled());
  expect(useUi.getState().welcomeDone).toBe(true);
  expect(useUi.getState().welcomeStep).toBeNull();
});

it("shows the import step only when a scan finds sessions to bring in (frame welcome-history-importing)", async () => {
  const user = userEvent.setup();
  useWorkspace.setState({ engines: { data: [engine({})], error: null, loading: false } });
  const mock = installMockFetch();
  // No readable history: the scan fails, so access closes the welcome with no import step.
  mock.fail("/api/history/sessions", 1);
  useUi.getState().setWelcomeStep(3);
  const onClose = vi.fn();
  render(<WelcomeWizard onClose={onClose} />);
  expect(screen.getByRole("img", { name: "Step 3 of 3" })).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Continue" }));
  await vi.waitFor(() => expect(onClose).toHaveBeenCalled());
  expect(screen.queryByRole("heading", { name: "Agent history" })).toBeNull();
  expect(useUi.getState().welcomeStep).toBeNull();
});

it("a project added in the Welcome flow makes its sessions importable at Continue (frame welcome-history-importing)", async () => {
  const user = userEvent.setup();
  useWorkspace.setState({ engines: { data: [engine({})], error: null, loading: false } });
  installMockFetch();
  // The scan the first-run person would have seen finds nothing to bring in (no trusted project yet);
  // the scan the wizard reads at Continue, after they added a project in step 2, finds one importable session.
  const importable = { engine: "claude", session_id: "h1", title: "Fix login redirect", cwd: "/Users/dev/code/app", updated_at: new Date().toISOString(), project_id: "p-app", importable: true, thread_id: null };
  let scanCall = 0;
  const service = fetch;
  vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => {
    if (String(url) === "/api/history/sessions" && (init?.method ?? "GET") === "GET") {
      const sessions = scanCall++ === 0 ? [{ ...importable, importable: false }] : [importable];
      return new Response(JSON.stringify({ truncated: false, sessions }), { status: 200 });
    }
    return service(url, init);
  }));
  // The first-run scan (call 0) sees nothing importable.
  await scanHistory();
  useUi.getState().setWelcomeStep(3);
  const onClose = vi.fn();
  render(<WelcomeWizard onClose={onClose} />);
  expect(screen.getByRole("img", { name: "Step 3 of 3" })).toBeInTheDocument();
  // Continue reads the scan fresh; this read (call 1) finds the newly-importable session, so the import step opens.
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByRole("heading", { name: "Bring in your agent history" })).toBeInTheDocument();
  expect(onClose).not.toHaveBeenCalled();
  expect(scanCall).toBe(2);
});

it("a scan that fails at Continue still finishes the welcome (frame welcome-history-importing)", async () => {
  const user = userEvent.setup();
  useWorkspace.setState({ engines: { data: [engine({})], error: null, loading: false } });
  installMockFetch();
  const pushToast = vi.fn();
  useUi.setState({ pushToast });
  // The fresh scan at Continue rejects; a failed read just skips the import step and finishes, with no toast.
  const service = fetch;
  vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => {
    if (String(url) === "/api/history/sessions" && (init?.method ?? "GET") === "GET") {
      return new Response(JSON.stringify({ code: "history_unreadable", message: "Couldn't read history." }), { status: 500 });
    }
    return service(url, init);
  }));
  useUi.getState().setWelcomeStep(3);
  const onClose = vi.fn();
  render(<WelcomeWizard onClose={onClose} />);
  expect(screen.getByRole("img", { name: "Step 3 of 3" })).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Continue" }));
  await vi.waitFor(() => expect(onClose).toHaveBeenCalled());
  expect(screen.queryByRole("heading", { name: "Agent history" })).toBeNull();
  expect(useUi.getState().welcomeStep).toBeNull();
  expect(pushToast).not.toHaveBeenCalled();
});

it("Back then Continue while the import runs reopens the step on the same sessions and imports each once (frame welcome-history-importing)", async () => {
  const user = userEvent.setup();
  useWorkspace.setState({ engines: { data: [engine({})], error: null, loading: false } });
  installMockFetch();
  // Hold the first import's reply so the task is still running when the step is left and re-entered.
  const held = holdFetch("POST", "/api/history/import", { times: 1 });
  useUi.getState().setWelcomeStep(3);
  render(<WelcomeWizard onClose={() => undefined} />);
  // Continue reads the scan fresh and opens the step's ready state; pressing Import starts the task.
  await user.click(screen.getByRole("button", { name: "Continue" }));
  await user.click(await screen.findByRole("button", { name: "Import 2 sessions" }));
  expect(screen.getByRole("heading", { name: "Agent history" })).toBeInTheDocument();
  await waitFor(() => expect(wireWrites().filter((call) => call.path === "/api/history/import")).toHaveLength(1));
  // Back to the access step, then Continue again while the import runs on.
  await user.click(screen.getByRole("button", { name: "Back" }));
  expect(await screen.findByRole("img", { name: "Step 3 of 3" })).toBeInTheDocument();
  held.release();
  await user.click(screen.getByRole("button", { name: "Continue" }));
  // The step reopens on the same task, not a rescanned list, so the loop carries on to completion.
  expect(await screen.findByRole("heading", { name: "Agent history" })).toBeInTheDocument();
  await waitFor(() => expect(screen.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "100"));
  // Each session imported exactly once across both entries; no rescan, so no second task restarted the loop.
  expect(wireWrites().filter((call) => call.path === "/api/history/import")).toEqual([
    { method: "POST", path: "/api/history/import", body: { engine: "claude", session_id: "h1" } },
    { method: "POST", path: "/api/history/import", body: { engine: "claude", session_id: "h2" } },
  ]);
  // No access mode was changed, so the welcome wrote no preferences.
  expect(wizardWrites()).toHaveLength(0);
});

it("a wizard that remounts while the import runs observes the running task and never replaces it with an empty one (frame welcome-history-importing)", async () => {
  const user = userEvent.setup();
  useWorkspace.setState({ engines: { data: [engine({})], error: null, loading: false } });
  installMockFetch();
  // Hold the first import so the task is still running when the wizard is torn down and mounted again.
  const held = holdFetch("POST", "/api/history/import", { times: 1 });
  useUi.getState().setWelcomeStep(3);
  const firstWizard = render(<WelcomeWizard onClose={() => undefined} />);
  // Continue opens the import step's ready state over the default scan's sessions; Import starts the task.
  await user.click(screen.getByRole("button", { name: "Continue" }));
  await user.click(await screen.findByRole("button", { name: "Import 2 sessions" }));
  expect(screen.getByRole("heading", { name: "Agent history" })).toBeInTheDocument();
  await waitFor(() => expect(wireWrites().filter((call) => call.path === "/api/history/import")).toHaveLength(1));
  // WelcomeHost tears the wizard down and mounts a fresh one; the step stays open (welcomeStep is in the store),
  // so the new wizard renders the import step with its own empty toImport before any scan at Continue.
  firstWizard.unmount();
  held.release();
  render(<WelcomeWizard onClose={() => undefined} />);
  expect(await screen.findByRole("heading", { name: "Agent history" })).toBeInTheDocument();
  // The remount observed the running task instead of replacing it with an empty one, so the loop completes.
  await waitFor(() => expect(screen.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "100"));
  expect(screen.getByText("2 of 2")).toBeInTheDocument();
  expect(screen.getByText("Import complete")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Run in background" })).toBeNull();
  expect(wireWrites().filter((call) => call.path === "/api/history/import")).toEqual([
    { method: "POST", path: "/api/history/import", body: { engine: "claude", session_id: "h1" } },
    { method: "POST", path: "/api/history/import", body: { engine: "claude", session_id: "h2" } },
  ]);
});

it("Back is unavailable while Continue is still reading the scan (frame welcome-history-importing)", async () => {
  const user = userEvent.setup();
  useWorkspace.setState({ engines: { data: [engine({})], error: null, loading: false } });
  installMockFetch();
  // Hold the scan so Continue's handler stays in flight, with the person still on the access step.
  const scan = holdFetch("GET", "/api/history/sessions", { times: 1 });
  useUi.getState().setWelcomeStep(3);
  const onClose = vi.fn();
  render(<WelcomeWizard onClose={onClose} />);
  await user.click(screen.getByRole("button", { name: "Continue" }));
  // While the scan is pending, Back is disabled so a late scan cannot override the person's navigation.
  await waitFor(() => expect(scan.signals.length + wire().filter((call) => call.path === "/api/history/sessions").length).toBeGreaterThan(0));
  expect(screen.getByRole("button", { name: "Back" })).toBeDisabled();
  // The scan returns importable sessions, so the flow completes on the access-step path: the import step's ready state opens.
  scan.release();
  expect(await screen.findByRole("heading", { name: "Bring in your agent history" })).toBeInTheDocument();
  expect(onClose).not.toHaveBeenCalled();
});

it("welcome-add-project, welcome-add-project-added: keeps Continue off until a project is added, then lists it under Added and drops Skip for now", async () => {
  const user = userEvent.setup();
  useUi.getState().setWelcomeStep(2);
  render(<WelcomeWizard onClose={() => undefined} />);
  expect(screen.getByRole("img", { name: "Step 2 of 3" })).toBeInTheDocument();
  expect(screen.getByRole("heading", { name: "Add a project" })).toBeInTheDocument();
  expect(screen.getByText("Open a local folder in place or clone a repo.")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: /New project/ })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: /Clone a repository/ })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Back" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "Continue" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "Skip for now" })).toBeEnabled();
  expect(screen.getByText("You can import past agent sessions later in Settings › Providers.")).toBeInTheDocument();
  await user.type(screen.getByLabelText("Folder path"), "{Enter}");
  expect(await screen.findByText("Added", { selector: ".palette-group" })).toBeInTheDocument();
  expect(wire().filter((call) => call.path === "/api/projects/add")).toEqual([{ method: "POST", path: "/api/projects/add", body: { path: "/Users/dev" } }]);
  expect(screen.getByRole("button", { name: "Continue" })).toBeEnabled();
  expect(screen.queryByRole("button", { name: "Skip for now" })).toBeNull();
  // Adding does not leave the step: the wizard stays until Continue.
  expect(useUi.getState().welcomeStep).toBe(2);
});

it("allows clicking into a Git repo, adding it via the current-folder strip, and adding a second project", async () => {
  const user = userEvent.setup();
  const service = fetch;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (url: string, init?: RequestInit) => {
      if (String(url).startsWith("/api/fs")) {
        const path = new URL(String(url), "http://localhost").searchParams.get("path")?.replace(/\/+$/, "") || "/Users/dev";
        if (path === "/Users/dev") {
          return new Response(
            JSON.stringify({
              path: "/Users/dev",
              parent: "/Users",
              entries: [
                { name: "orbyn-compute", path: "/Users/dev/orbyn-compute", is_dir: true, is_git: true },
                { name: "orbyn-planner", path: "/Users/dev/orbyn-planner", is_dir: true, is_git: true },
              ],
            }),
            { status: 200 },
          );
        }
        return new Response(JSON.stringify({ path, parent: "/Users/dev", entries: [], is_git: true }), { status: 200 });
      }
      return service(url, init);
    }),
  );

  useUi.getState().setWelcomeStep(2);
  render(<WelcomeWizard onClose={() => undefined} />);

  await user.click(await screen.findByRole("button", { name: /^orbyn-compute/ }));
  const addStripBtn = await screen.findByRole("button", { name: /Add [“"]orbyn-compute[”"]/ });
  const strip = addStripBtn.closest(".add-project-current") as HTMLElement;
  expect(within(strip).getByText("Git repo")).toBeVisible();

  await user.click(addStripBtn);
  await waitFor(() =>
    expect(wire().filter((call) => call.path === "/api/projects/add")).toEqual([
      { method: "POST", path: "/api/projects/add", body: { path: "/Users/dev/orbyn-compute" } },
    ]),
  );
  expect(within(strip).getByText("Added")).toBeVisible();
  expect(await screen.findByText("Added", { selector: ".palette-group" })).toBeVisible();
  expect(screen.queryByRole("button", { name: "Skip for now" })).toBeNull();
  expect(screen.getByRole("button", { name: "Continue" })).toBeEnabled();

  await user.click(screen.getByRole("button", { name: "Up to dev" }));
  await user.click(await screen.findByRole("button", { name: "Add orbyn-planner" }));
  await waitFor(() =>
    expect(wire().filter((call) => call.path === "/api/projects/add")).toEqual([
      { method: "POST", path: "/api/projects/add", body: { path: "/Users/dev/orbyn-compute" } },
      { method: "POST", path: "/api/projects/add", body: { path: "/Users/dev/orbyn-planner" } },
    ]),
  );
});

it("drops Check again once every agent is ready", async () => {
  const user = userEvent.setup();
  useWorkspace.setState({ engines: { data: [engine({})], error: null, loading: false } });
  render(<WelcomeWizard onClose={() => undefined} />);
  await user.click(screen.getByRole("button", { name: "Create my own" }));
  expect(screen.queryByRole("button", { name: "Check again" })).toBeNull();
});

it("keeps the added project and picked access across Back to the card and Create my own", async () => {
  const user = userEvent.setup();
  useWorkspace.setState({ engines: { data: [engine({})], error: null, loading: false } });
  installMockFetch();
  render(<WelcomeWizard onClose={() => undefined} />);
  await user.click(screen.getByRole("button", { name: "Create my own" }));
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(screen.getByRole("button", { name: "Continue" })).toBeDisabled();
  await user.type(screen.getByLabelText("Folder path"), "{Enter}");
  await screen.findByText("Added", { selector: ".palette-group" });
  expect(screen.getByRole("button", { name: "Continue" })).toBeEnabled();
  await user.click(screen.getByRole("button", { name: "Continue" }));
  await user.click(screen.getByRole("radio", { name: /Supervised/ }));
  await user.click(screen.getByRole("button", { name: "Back" }));
  await user.click(screen.getByRole("button", { name: "Back" }));
  await user.click(screen.getByRole("button", { name: "Back" }));
  await user.click(screen.getByRole("button", { name: "Create my own" }));
  await user.click(screen.getByRole("button", { name: "Continue" }));
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(screen.getByRole("radio", { name: /Supervised/ })).toBeChecked();
});

const ifMatch = (call?: { body?: unknown }) => ((call?.body as { if_match?: { default_permission_mode?: string } } | undefined)?.if_match ?? {}).default_permission_mode;
const savedValue = (call?: { body?: unknown }) => ((call?.body as { edits?: { default_permission_mode?: { value?: string } } } | undefined)?.edits ?? {}).default_permission_mode?.value;

it("returning from the history step to a new choice writes it against the latest revision (frame welcome-history-importing)", async () => {
  const user = userEvent.setup();
  useWorkspace.setState({ engines: { data: [engine({})], error: null, loading: false } });
  installMockFetch();
  useUi.getState().setWelcomeStep(3);
  render(<WelcomeWizard onClose={() => undefined} />);
  // Access step opens on the saved default (full_access). Choose Supervised, Continue.
  await vi.waitFor(() => expect(screen.getByRole("radio", { name: /Full access/ })).toBeChecked());
  await user.click(screen.getByRole("radio", { name: /Supervised/ }));
  await user.click(screen.getByRole("button", { name: "Continue" }));
  // The history step's ready state opens because the scan found importable sessions.
  expect(await screen.findByRole("heading", { name: "Bring in your agent history" })).toBeInTheDocument();
  await vi.waitFor(() => expect(wizardWrites()).toHaveLength(1));
  // Back returns to the access step, after the first save.
  await user.click(screen.getByRole("button", { name: "Back" }));
  expect(await screen.findByRole("radio", { name: /Full access/ })).toBeInTheDocument();
  // Choose Full access and Continue: a changed choice must write again.
  await user.click(screen.getByRole("radio", { name: /Full access/ }));
  await user.click(screen.getByRole("button", { name: "Continue" }));
  await vi.waitFor(() => expect(wizardWrites()).toHaveLength(2));
  const [first, second] = wizardWrites();
  expect(savedValue(first)).toBe("supervised");
  expect(savedValue(second)).toBe("full_access");
  // The second write fences on the revision the first write returned (which embeds supervised),
  // not the original full_access revision the first write used.
  expect(ifMatch(second)).not.toBe(ifMatch(first));
  expect(ifMatch(second)).toContain("supervised");
});

it("continuing without changing the choice after returning does not write again (frame welcome-history-importing)", async () => {
  const user = userEvent.setup();
  useWorkspace.setState({ engines: { data: [engine({})], error: null, loading: false } });
  installMockFetch();
  useUi.getState().setWelcomeStep(3);
  render(<WelcomeWizard onClose={() => undefined} />);
  await vi.waitFor(() => expect(screen.getByRole("radio", { name: /Full access/ })).toBeChecked());
  await user.click(screen.getByRole("radio", { name: /Supervised/ }));
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByRole("heading", { name: "Bring in your agent history" })).toBeInTheDocument();
  await vi.waitFor(() => expect(wizardWrites()).toHaveLength(1));
  // Back, then Continue with the choice unchanged: the saved value now matches, so no second write.
  await user.click(screen.getByRole("button", { name: "Back" }));
  expect(await screen.findByRole("radio", { name: /Supervised/ })).toBeChecked();
  await user.click(screen.getByRole("button", { name: "Continue" }));
  await screen.findByRole("heading", { name: "Bring in your agent history" });
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();
  });
  expect(wizardWrites()).toHaveLength(1);
});

it("welcome: opens on the single Chief of Staff card, and Create my own goes to the agents", async () => {
  const user = userEvent.setup();
  render(<WelcomeWizard onClose={() => undefined} />);
  expect(screen.getByRole("heading", { name: "Chief of Staff" })).toBeInTheDocument();
  expect(screen.queryByRole("img", { name: /Step \d of 3/ })).toBeNull();
  expect(screen.queryByRole("button", { name: "Back" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Skip for now" })).toBeNull();
  await user.click(screen.getByRole("button", { name: "Create my own" }));
  expect(screen.getByRole("img", { name: "Step 1 of 3" })).toBeInTheDocument();
});

it("welcome-agents: lists each installed agent with its readiness and the command to run, and leaves out an ACP agent that is not installed", async () => {
  const user = userEvent.setup();
  useWorkspace.setState({
    engines: {
      data: [
        engine({}),
        engine({ id: "codex", name: "Codex", auth: "logged_out", version: "0.166.0", sign_in_command: "codex login" }),
        engine({ id: "cursor", name: "Cursor", tier: "acp", installed: false, version: null }),
      ],
      error: null,
      loading: false,
    },
  });
  useUi.getState().setWelcomeStep(1);
  render(<WelcomeWizard onClose={() => undefined} />);
  expect(screen.getByRole("img", { name: "Step 1 of 3" })).toBeInTheDocument();
  expect(screen.getByRole("heading", { name: "Connect an agent" })).toBeInTheDocument();
  expect(screen.getByText("Pick at least one. You can add more in Settings · Providers.")).toBeInTheDocument();
  const list = screen.getByRole("list", { name: "Agents on this computer" });
  const rows = Array.from(list.children);
  expect(rows).toHaveLength(3);
  expect(rows[0]).toHaveTextContent("Claude2.1.0 · installedReady");
  expect(rows[1]).toHaveTextContent("Codex0.166.0 · installedcodex login");
  expect(screen.getByRole("button", { name: "Copy the Codex command" })).toBeInTheDocument();
  expect(rows[2]).toHaveTextContent("ACP registryAgents that speak ACPIn Settings · ProvidersOpen");
  expect(screen.queryByText("Cursor")).toBeNull();
  // Skipping an agent is allowed: Continue stays on, Back returns to the overview, and Check again looks once more.
  expect(screen.getByRole("button", { name: "Continue" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "Check again" })).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Back" }));
  expect(screen.getByRole("heading", { name: "Chief of Staff" })).toBeInTheDocument();
});

it("welcome-agents-checking: says it is looking for agents, and Continue stays available", () => {
  useWorkspace.setState({ engines: { data: [], error: null, loading: true } });
  useUi.getState().setWelcomeStep(1);
  render(<WelcomeWizard onClose={() => undefined} />);
  expect(screen.getByRole("status")).toHaveTextContent("Looking for agents…");
  expect(screen.getByRole("button", { name: "Continue" })).toBeEnabled();
});

it("welcome-access: offers the four access modes with the composer's descriptions, Full access chosen, and no Plan", async () => {
  useWorkspace.setState({ engines: { data: [engine({})], error: null, loading: false } });
  useUi.getState().setWelcomeStep(3);
  render(<WelcomeWizard onClose={() => undefined} />);
  expect(screen.getByRole("img", { name: "Step 3 of 3" })).toBeInTheDocument();
  expect(screen.getByRole("heading", { name: "Choose how agents ask" })).toBeInTheDocument();
  expect(screen.getByText("Sets the default access mode for new threads.")).toBeInTheDocument();
  const group = screen.getByRole("radiogroup", { name: "How agents ask" });
  const choices = Array.from(group.querySelectorAll("label")).map((choice) => [choice.querySelector("b")?.textContent, choice.querySelector("small")?.textContent]);
  expect(choices).toEqual([
    ["Supervised", "Ask before commands and file changes."],
    ["Auto-accept edits", "Auto-approve edits, ask before other actions."],
    ["Auto", "Supported engines approve routine actions; others still ask."],
    ["Full access", "Runs all commands without restrictions."],
  ]);
  expect(screen.getByRole("radio", { name: /Full access/ })).toBeChecked();
  expect(screen.queryByRole("radio", { name: /Plan/ })).toBeNull();
  expect(screen.getByRole("button", { name: "Back" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "Continue" })).toBeEnabled();
});

it("connect-agent: lists Claude Code ready, Codex with its sign-in command and the ACP registry, with Check again, Back and Continue", async () => {
  useWorkspace.setState({
    engines: {
      data: [
        engine({ name: "Claude Code", version: "2.1.318" }),
        engine({ id: "codex", name: "Codex", auth: "logged_out", version: "0.166.0", sign_in_command: "codex login" }),
      ],
      error: null,
      loading: false,
    },
  });
  useUi.getState().setWelcomeStep(1);
  render(<WelcomeWizard onClose={() => undefined} />);
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();
  });
  expect(screen.getByRole("img", { name: "Step 1 of 3" })).toBeInTheDocument();
  expect(screen.getByRole("heading", { name: "Connect an agent" })).toBeInTheDocument();
  expect(screen.getByText("Pick at least one. You can add more in Settings · Providers.")).toBeInTheDocument();
  const rows = Array.from(screen.getByRole("list", { name: "Agents on this computer" }).children);
  expect(rows).toHaveLength(3);
  expect(rows[0]).toHaveTextContent("Claude Code2.1.318 · installedReady");
  expect(rows[1]).toHaveTextContent("Codex0.166.0 · installedcodex login");
  expect(within(rows[1] as HTMLElement).getByRole("button", { name: "Copy the Codex command" })).toHaveTextContent("Copy");
  expect(rows[2]).toHaveTextContent("ACP registryAgents that speak ACPIn Settings · ProvidersOpen");
  expect(screen.getByRole("button", { name: "Check again" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Back" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Continue" })).toBeEnabled();
});

it("connect-agent-ready: with every agent ready there is no Check again, and Continue is the forward step", async () => {
  useWorkspace.setState({
    engines: {
      data: [
        engine({ name: "Claude Code", version: "2.1.318" }),
        engine({ id: "codex", name: "Codex", version: "0.166.0", sign_in_command: "codex login" }),
      ],
      error: null,
      loading: false,
    },
  });
  useUi.getState().setWelcomeStep(1);
  render(<WelcomeWizard onClose={() => undefined} />);
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();
  });
  const rows = Array.from(screen.getByRole("list", { name: "Agents on this computer" }).children);
  expect(rows[0]).toHaveTextContent("Claude Code2.1.318 · installedReady");
  expect(rows[1]).toHaveTextContent("Codex0.166.0 · installedReady");
  expect(rows[2]).toHaveTextContent("ACP registryAgents that speak ACPIn Settings · ProvidersOpen");
  expect(screen.queryByRole("button", { name: "Check again" })).toBeNull();
  expect(screen.getByRole("button", { name: "Back" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Continue" })).toBeEnabled();
});

it("welcome-agents-narrow: renders Step 1 agents with Ready, Copy command and ACP registry, and declares the 640 px layout rules in onboarding.css", async () => {
  const priorWidth = window.innerWidth;
  setViewportWidth(640);
  try {
    useWorkspace.setState({
      engines: {
        data: [
          engine({ name: "Claude Code", version: "2.1.318" }),
          engine({ id: "codex", name: "Codex", auth: "logged_out", version: "0.166.0", sign_in_command: "codex login" }),
        ],
        error: null,
        loading: false,
      },
    });
    useUi.getState().setWelcomeStep(1);
    render(<WelcomeWizard onClose={() => undefined} />);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(screen.getByRole("img", { name: "Step 1 of 3" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Connect an agent" })).toBeInTheDocument();
    expect(screen.getByText("Pick at least one. You can add more in Settings · Providers.")).toBeInTheDocument();
    const rows = Array.from(screen.getByRole("list", { name: "Agents on this computer" }).children);
    expect(rows).toHaveLength(3);
    expect(rows[0]).toHaveTextContent("Claude Code2.1.318 · installedReady");
    expect(rows[1]).toHaveTextContent("Codex0.166.0 · installedcodex login");
    expect(within(rows[1] as HTMLElement).getByRole("button", { name: "Copy the Codex command" })).toHaveTextContent("Copy");
    expect(rows[2]).toHaveTextContent("ACP registryAgents that speak ACPIn Settings · ProvidersOpen");
    expect(screen.getByRole("button", { name: "Check again" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Back" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Continue" })).toBeEnabled();

    const css = readFileSync(join(process.cwd(), "src/features/onboarding/onboarding.css"), "utf8");
    const narrowBlock = [...css.matchAll(/@media\s*\(max-width:\s*640px\)\s*\{(?:[^{}]|\{[^}]*\})*\}/g)].map((match) => match[0]).join("\n");
    expect(narrowBlock).toMatch(/\.welcome-agents li\s*\{[^}]*grid-template-columns:\s*28px minmax\(0, 1fr\) auto;/s);
    expect(narrowBlock).toMatch(/\.welcome-agent-next\s*\{[^}]*grid-column:\s*2 \/ -1;[^}]*grid-row:\s*2;/s);
  } finally {
    Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: priorWidth });
  }
});

it("shows Set up API key linking to #/settings/harness when Orbyn Harness has 0 configured profiles", async () => {
  const unconfigured = engine({ id: "orbyn-harness", name: "Orbyn Harness", auth: "logged_out", sign_in_command: null, version: "native" });
  expect(engineReadiness(unconfigured, 0)).toMatchObject({ label: "Set up API key", actionHref: "#/settings/harness", actionLabel: "Set up API key" });
  expect(engineReadiness({ ...unconfigured, auth: "not_applicable" }, 0)).toMatchObject({ label: "Set up API key", actionHref: "#/settings/harness" });
  expect(engineReadiness({ ...unconfigured, auth: "logged_in" }, 1)).toMatchObject({ label: "Ready" });

  useWorkspace.setState({ engines: { data: [unconfigured], error: null, loading: false } });
  useUi.getState().setWelcomeStep(1);
  render(<WelcomeWizard onClose={() => undefined} />);
  const link = await screen.findByRole("link", { name: "Set up API key" });
  expect(link).toHaveAttribute("href", "#/settings/harness");
  expect(screen.queryByText("Ready")).toBeNull();
});
