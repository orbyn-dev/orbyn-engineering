import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import { installMockFetch } from "../../test-support";
import { holdFetch, wireWrites } from "../../wire.test-support";
import type { HistorySession } from "../../generated/HistorySession";
import { HistoryImportStep } from "./HistoryImportStep";

const session = (id: string): HistorySession => ({
  engine: "claude",
  session_id: id,
  title: `Session ${id}`,
  cwd: "/Users/dev/code/orbyn-engineering-app",
  updated_at: new Date().toISOString(),
  project_id: "p-app",
  importable: true,
  thread_id: null,
});

let mock: ReturnType<typeof installMockFetch>;
beforeEach(() => {
  mock = installMockFetch();
});

it("imports each session, shows progress and the heading takes focus (frame welcome-history-importing)", async () => {
  render(<HistoryImportStep sessions={[session("h1"), session("h2")]} onBack={() => undefined} onFinish={() => undefined} />);
  // Focus moves to the step heading for screen-reader and keyboard users.
  expect(screen.getByRole("heading", { name: "Bringing in your agent history" })).toHaveFocus();
  expect(screen.getByText("Importing 2 sessions as threads. You can keep using Orbyn while this runs.")).toBeInTheDocument();
  const bar = screen.getByRole("progressbar", { name: "Import progress" });
  await waitFor(() => expect(bar).toHaveAttribute("aria-valuenow", "100"));
  expect(screen.getByText("2 of 2")).toBeInTheDocument();
  expect(wireWrites().filter((call) => call.path === "/api/history/import")).toEqual([
    { method: "POST", path: "/api/history/import", body: { engine: "claude", session_id: "h1" } },
    { method: "POST", path: "/api/history/import", body: { engine: "claude", session_id: "h2" } },
  ]);
});

it("keeps Finish off until the import settles, then calls onFinish (frame welcome-history-importing)", async () => {
  const user = userEvent.setup();
  const onFinish = vi.fn();
  render(<HistoryImportStep sessions={[session("h1")]} onBack={() => undefined} onFinish={onFinish} />);
  await waitFor(() => expect(screen.getByRole("button", { name: "Finish" })).toBeEnabled());
  await user.click(screen.getByRole("button", { name: "Finish" }));
  expect(onFinish).toHaveBeenCalledTimes(1);
});

it("Run in background closes the welcome while the import carries on (frame welcome-history-importing)", async () => {
  const user = userEvent.setup();
  const onFinish = vi.fn();
  render(<HistoryImportStep sessions={[session("h1"), session("h2")]} onBack={() => undefined} onFinish={onFinish} />);
  // Run in background is always available: it does not wait for the import to settle.
  await user.click(screen.getByRole("button", { name: "Run in background" }));
  expect(onFinish).toHaveBeenCalledTimes(1);
});

it("imports each session once and keeps the progress when the step is left and re-entered (frame welcome-history-importing)", async () => {
  // Hold the first import's reply so the step is left (Back) mid-import and re-entered (Continue).
  const held = holdFetch("POST", "/api/history/import", { times: 1 });
  const sessions = [session("h1"), session("h2")];
  const first = render(<HistoryImportStep sessions={sessions} onBack={() => undefined} onFinish={() => undefined} />);
  // The first session's import is on its way, held before its reply lands.
  await waitFor(() => expect(wireWrites().filter((call) => call.path === "/api/history/import")).toHaveLength(1));
  // Back: the step unmounts while the import runs on in the store.
  first.unmount();
  held.release();
  // Continue: a fresh step over the same scan observes the running task instead of starting another.
  render(<HistoryImportStep sessions={sessions} onBack={() => undefined} onFinish={() => undefined} />);
  await waitFor(() => expect(screen.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "100"));
  // Each session was imported exactly once across both mounts; the progress carried on, it did not restart.
  expect(wireWrites().filter((call) => call.path === "/api/history/import")).toEqual([
    { method: "POST", path: "/api/history/import", body: { engine: "claude", session_id: "h1" } },
    { method: "POST", path: "/api/history/import", body: { engine: "claude", session_id: "h2" } },
  ]);
  expect(screen.getByText("2 of 2")).toBeInTheDocument();
});

it("counts a failed session and names where to retry it (frame welcome-history-importing)", async () => {
  mock.fail("/api/history/import", 1);
  render(<HistoryImportStep sessions={[session("h1"), session("h2")]} onBack={() => undefined} onFinish={() => undefined} />);
  await waitFor(() => expect(screen.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "100"));
  expect(screen.getByText(/1 session couldn't be imported/)).toBeInTheDocument();
  expect(screen.getByText("Done, with some left")).toBeInTheDocument();
  // Finish is still offered once everything has settled, failures and all.
  expect(screen.getByRole("button", { name: "Finish" })).toBeEnabled();
});
