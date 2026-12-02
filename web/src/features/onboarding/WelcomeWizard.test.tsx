import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { installMockFetch } from "../../test-support";
import { holdFetch, wire, wireWrites } from "../../wire.test-support";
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
  expect(screen.getByRole("heading", { name: "Welcome to Orbyn Engineering" })).toBeInTheDocument();
  expect(screen.getByText("Supervised, Auto-accept edits, Auto or Full access")).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Start" }));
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
  await user.click(screen.getByRole("radio", { name: /Full access/ }));
  await user.click(screen.getByRole("button", { name: "Continue" }));
  // With saved history to bring in, access leads to the import step rather than closing at once.
  expect(await screen.findByRole("heading", { name: "Bringing in your agent history" })).toBeInTheDocument();
  expect(wizardWrites()).toHaveLength(1);
  expect(wizardWrites()[0]).toMatchObject({ method: "PUT", body: { edits: { default_permission_mode: { op: "set", value: "full_access" } } } });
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
  expect(screen.queryByRole("heading", { name: "Bringing in your agent history" })).toBeNull();
  expect(useUi.getState().welcomeStep).toBeNull();
});

it("opens the import step when the scan resolves while access.save() is running (frame welcome-history-importing)", async () => {
  const user = userEvent.setup();
  useWorkspace.setState({ engines: { data: [engine({})], error: null, loading: false } });
  installMockFetch();
  // Hold the scan so it is still pending at Continue, and hold the save so the scan can resolve mid-save.
  const scan = holdFetch("GET", "/api/history/sessions", { times: 1 });
  const save = holdFetch("PUT", /\/api\/settings\/preferences$/, { times: 1 });
  useUi.getState().setWelcomeStep(3);
  const onClose = vi.fn();
  render(<WelcomeWizard onClose={onClose} />);
  expect(screen.getByRole("img", { name: "Step 3 of 3" })).toBeInTheDocument();
  await waitFor(() => expect(scan.signals).toHaveLength(1));
  // Choose a mode other than the saved default so Continue runs access.save().
  await user.click(screen.getByRole("radio", { name: /Full access/ }));
  await user.click(screen.getByRole("button", { name: "Continue" }));
  // The save is in flight, holding the empty, still-pending scan it captured at click time. The save
  // request carries no abort signal, so its being sent is read from the wire rather than from save.signals.
  await waitFor(() => expect(wireWrites().some((call) => call.path === "/api/settings/preferences")).toBe(true));
  // The scan resolves with sessions while the save is still held; drain its continuation so the ref updates.
  await act(async () => {
    scan.release();
    await new Promise((resolve) => setTimeout(resolve, 0));
  });
  // The save returns last; the done handler reads the latest scan, so the import step opens, not close.
  await act(async () => {
    save.release();
    await new Promise((resolve) => setTimeout(resolve, 0));
  });
  expect(await screen.findByRole("heading", { name: "Bringing in your agent history" })).toBeInTheDocument();
  expect(onClose).not.toHaveBeenCalled();
});

it("keeps Continue off until a project is added, then lists it under Added and drops Skip for now", async () => {
  const user = userEvent.setup();
  useUi.getState().setWelcomeStep(2);
  render(<WelcomeWizard onClose={() => undefined} />);
  expect(screen.getByRole("button", { name: "Continue" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "Skip for now" })).toBeEnabled();
  expect(screen.getByText("You can import past agent sessions later in Settings › Providers.")).toBeInTheDocument();
  await user.type(screen.getByLabelText("Folder path"), "{Enter}");
  expect(await screen.findByText("Added")).toBeInTheDocument();
  expect(wire().filter((call) => call.path === "/api/projects/add")).toEqual([{ method: "POST", path: "/api/projects/add", body: { path: "/Users/dev" } }]);
  expect(screen.getByRole("button", { name: "Continue" })).toBeEnabled();
  expect(screen.queryByRole("button", { name: "Skip for now" })).toBeNull();
  // Adding does not leave the step: the wizard stays until Continue.
  expect(useUi.getState().welcomeStep).toBe(2);
});

it("drops Check again once every agent is ready", async () => {
  const user = userEvent.setup();
  useWorkspace.setState({ engines: { data: [engine({})], error: null, loading: false } });
  render(<WelcomeWizard onClose={() => undefined} />);
  await user.click(screen.getByRole("button", { name: "Start" }));
  expect(screen.queryByRole("button", { name: "Check again" })).toBeNull();
});

it("skips from the overview and remembers it", async () => {
  const user = userEvent.setup();
  render(<WelcomeWizard onClose={() => undefined} />);
  await user.click(screen.getByRole("button", { name: "Skip for now" }));
  expect(useUi.getState().welcomeDone).toBe(true);
  expect(useUi.getState().welcomeStep).toBeNull();
});

const ifMatch = (call?: { body?: unknown }) => ((call?.body as { if_match?: { default_permission_mode?: string } } | undefined)?.if_match ?? {}).default_permission_mode;
const savedValue = (call?: { body?: unknown }) => ((call?.body as { edits?: { default_permission_mode?: { value?: string } } } | undefined)?.edits ?? {}).default_permission_mode?.value;

it("returning from the history step to a new choice writes it against the latest revision (frame welcome-history-importing)", async () => {
  const user = userEvent.setup();
  useWorkspace.setState({ engines: { data: [engine({})], error: null, loading: false } });
  installMockFetch();
  useUi.getState().setWelcomeStep(3);
  render(<WelcomeWizard onClose={() => undefined} />);
  // Access step opens on the saved default (supervised). Choose Full access, Continue.
  await vi.waitFor(() => expect(screen.getByRole("radio", { name: /Supervised/ })).toBeChecked());
  await user.click(screen.getByRole("radio", { name: /Full access/ }));
  await user.click(screen.getByRole("button", { name: "Continue" }));
  // The history step opens because the scan found importable sessions.
  expect(await screen.findByRole("heading", { name: "Bringing in your agent history" })).toBeInTheDocument();
  await vi.waitFor(() => expect(wizardWrites()).toHaveLength(1));
  // Back returns to the access step, after the first save.
  await user.click(screen.getByRole("button", { name: "Back" }));
  expect(await screen.findByRole("radio", { name: /Supervised/ })).toBeInTheDocument();
  // Choose Supervised and Continue: a changed choice must write again.
  await user.click(screen.getByRole("radio", { name: /Supervised/ }));
  await user.click(screen.getByRole("button", { name: "Continue" }));
  await vi.waitFor(() => expect(wizardWrites()).toHaveLength(2));
  const [first, second] = wizardWrites();
  expect(savedValue(first)).toBe("full_access");
  expect(savedValue(second)).toBe("supervised");
  // The second write fences on the revision the first write returned (which embeds full_access),
  // not the original supervised revision the first write used.
  expect(ifMatch(second)).not.toBe(ifMatch(first));
  expect(ifMatch(second)).toContain("full_access");
});

it("continuing without changing the choice after returning does not write again (frame welcome-history-importing)", async () => {
  const user = userEvent.setup();
  useWorkspace.setState({ engines: { data: [engine({})], error: null, loading: false } });
  installMockFetch();
  useUi.getState().setWelcomeStep(3);
  render(<WelcomeWizard onClose={() => undefined} />);
  await vi.waitFor(() => expect(screen.getByRole("radio", { name: /Supervised/ })).toBeChecked());
  await user.click(screen.getByRole("radio", { name: /Full access/ }));
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByRole("heading", { name: "Bringing in your agent history" })).toBeInTheDocument();
  await vi.waitFor(() => expect(wizardWrites()).toHaveLength(1));
  // Back, then Continue with the choice unchanged: the saved value now matches, so no second write.
  await user.click(screen.getByRole("button", { name: "Back" }));
  expect(await screen.findByRole("radio", { name: /Full access/ })).toBeChecked();
  await user.click(screen.getByRole("button", { name: "Continue" }));
  await screen.findByRole("heading", { name: "Bringing in your agent history" });
  await new Promise((resolve) => setTimeout(resolve, 0));
  expect(wizardWrites()).toHaveLength(1);
});
