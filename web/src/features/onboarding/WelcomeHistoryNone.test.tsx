import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { installMockFetch } from "../../test-support";
import type { EngineStatus } from "../../api/types";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { resetHistoryImportForTests } from "./historyImport";
import { WelcomeWizard } from "./WelcomeWizard";

const engine = {
  id: "claude", name: "Claude", tier: "managed", installed: true, auth: "logged_in", version: "2.1.0",
  manual_hint: "", sign_in_command: "claude login", capabilities: { permission_modes: ["supervised"] },
} as unknown as EngineStatus;

const found = { engine: "claude", session_id: "h1", title: "Fix login redirect", cwd: "/Users/dev/code/app", updated_at: new Date().toISOString(), project_id: "p-app", importable: true, thread_id: null };

/** The history scan answers with each list in turn (the last repeats); everything else is the mock service. */
function scans(...lists: unknown[][]) {
  installMockFetch();
  const service = fetch;
  let call = 0;
  vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => {
    if (String(url) === "/api/history/sessions" && (init?.method ?? "GET") === "GET") {
      const sessions = lists[Math.min(call++, lists.length - 1)];
      return new Response(JSON.stringify({ truncated: false, sessions }), { status: 200 });
    }
    return service(url, init);
  }));
  return () => call;
}

beforeEach(() => {
  resetHistoryImportForTests();
  useWorkspace.setState({ engines: { data: [engine], error: null, loading: false } });
  useUi.getState().setPrefs({ welcomeDone: false, welcomeHistoryDone: false });
  useUi.getState().setWelcomeStep(3);
});
afterEach(() => vi.unstubAllGlobals());

it("welcome-history-none: an empty scan says so plainly instead of closing the welcome", async () => {
  const user = userEvent.setup();
  const calls = scans([]);
  const onClose = vi.fn();
  render(<WelcomeWizard onClose={onClose} />);
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByRole("heading", { name: "Bring in your agent history" })).toBeInTheDocument();
  expect(screen.getByRole("img", { name: "Step 3 of 3" })).toBeInTheDocument();
  expect(screen.getByText("Orbyn didn’t find past sessions from Claude Code or Codex on this computer. You can look again later in Settings › Providers.")).toBeInTheDocument();
  expect(screen.queryByRole("alert")).toBeNull();
  expect(screen.queryByRole("button", { name: /^Import/ })).toBeNull();
  expect(["Back", "Scan again", "Finish"].map((name) => screen.getByRole("button", { name }))).toHaveLength(3);
  expect(onClose).not.toHaveBeenCalled();
  expect(calls()).toBe(1);
});

it("welcome-history-none: Scan again reads the scan once more and opens the import step when it finds sessions", async () => {
  const user = userEvent.setup();
  const calls = scans([], [found]);
  render(<WelcomeWizard onClose={() => undefined} />);
  await user.click(screen.getByRole("button", { name: "Continue" }));
  await user.click(await screen.findByRole("button", { name: "Scan again" }));
  expect(await screen.findByRole("button", { name: "Import 1 session" })).toBeInTheDocument();
  expect(calls()).toBe(2);
});

it("welcome-history-none: Scan again that finds nothing stays on the empty step", async () => {
  const user = userEvent.setup();
  const calls = scans([]);
  render(<WelcomeWizard onClose={() => undefined} />);
  await user.click(screen.getByRole("button", { name: "Continue" }));
  await user.click(await screen.findByRole("button", { name: "Scan again" }));
  await vi.waitFor(() => expect(calls()).toBe(2));
  expect(await screen.findByRole("button", { name: "Scan again" })).toBeEnabled();
  expect(screen.getByText(/didn’t find past sessions/)).toBeInTheDocument();
});

it("welcome-history-none: Finish ends the welcome, and Back returns to the access step", async () => {
  const user = userEvent.setup();
  scans([]);
  const onClose = vi.fn();
  render(<WelcomeWizard onClose={onClose} />);
  await user.click(screen.getByRole("button", { name: "Continue" }));
  await user.click(await screen.findByRole("button", { name: "Back" }));
  expect(screen.getByRole("radiogroup", { name: "How agents ask" })).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Continue" }));
  await user.click(await screen.findByRole("button", { name: "Finish" }));
  expect(onClose).toHaveBeenCalled();
  expect(useUi.getState().welcomeDone).toBe(true);
  expect(useUi.getState().welcomeStep).toBeNull();
  // Finishing with nothing found never marks the history step done.
  expect(useUi.getState().welcomeHistoryDone).toBe(false);
});
