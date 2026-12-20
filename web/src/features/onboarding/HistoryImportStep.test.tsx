import { render, screen, waitFor, within } from "@testing-library/react";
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

const imports = () => wireWrites().filter((call) => call.path === "/api/history/import");

let mock: ReturnType<typeof installMockFetch>;
beforeEach(() => {
  mock = installMockFetch();
});

it("welcome-history: opening the import step writes nothing until Import is pressed (frame welcome-history-importing)", async () => {
  const user = userEvent.setup();
  render(<HistoryImportStep onScanAgain={async () => undefined} sessions={[session("h1"), session("h2")]} onBack={() => undefined} onFinish={() => undefined} />);
  // The ready state is on screen, its heading has focus, and no import has run.
  expect(screen.getByRole("heading", { name: "Bring in your agent history" })).toHaveFocus();
  expect(imports()).toEqual([]);
  // Pressing Import starts the task: one call per session, in order.
  await user.click(screen.getByRole("button", { name: "Import 2 sessions" }));
  await waitFor(() =>
    expect(imports()).toEqual([
      { method: "POST", path: "/api/history/import", body: { engine: "claude", session_id: "h1" } },
      { method: "POST", path: "/api/history/import", body: { engine: "claude", session_id: "h2" } },
    ]),
  );
});

it("welcome-history: the ready step says the agents kept the sessions, names no engine and says nothing is changed", () => {
  render(<HistoryImportStep onScanAgain={async () => undefined} sessions={[session("h1"), session("h2")]} onBack={() => undefined} onFinish={() => undefined} />);
  expect(screen.getByText("Choose past agent sessions to import as threads. Original agent history stays unchanged.")).toBeInTheDocument();
  expect(screen.queryByText(/Claude|Codex/)).toBeNull();
});

it("Skip finishes the welcome without importing (frame welcome-history-importing)", async () => {
  const user = userEvent.setup();
  const onFinish = vi.fn();
  render(<HistoryImportStep onScanAgain={async () => undefined} sessions={[session("h1"), session("h2")]} onBack={() => undefined} onFinish={onFinish} />);
  await user.click(screen.getByRole("button", { name: "Skip" }));
  expect(onFinish).toHaveBeenCalledTimes(1);
  expect(imports()).toEqual([]);
});

it("Back from the ready state starts nothing (frame welcome-history-importing)", async () => {
  const user = userEvent.setup();
  const onBack = vi.fn();
  render(<HistoryImportStep onScanAgain={async () => undefined} sessions={[session("h1"), session("h2")]} onBack={onBack} onFinish={() => undefined} />);
  await user.click(screen.getByRole("button", { name: "Back" }));
  expect(onBack).toHaveBeenCalledTimes(1);
  expect(imports()).toEqual([]);
});

it("welcome-history-importing: imports each session, shows progress and the heading takes focus (frame welcome-history-importing)", async () => {
  const user = userEvent.setup();
  // Deliberately supply oldest first so this also verifies newest-first import order.
  const older = { ...session("h2"), updated_at: "2026-11-01T09:00:00Z" };
  const newer = { ...session("h1"), updated_at: "2026-11-01T10:00:00Z" };
  render(<HistoryImportStep onScanAgain={async () => undefined} sessions={[older, newer]} onBack={() => undefined} onFinish={() => undefined} />);
  await user.click(screen.getByRole("button", { name: "Import 2 sessions" }));
  // Focus moves to the progress-step heading for screen-reader and keyboard users.
  expect(screen.getByRole("heading", { name: "Agent history" })).toHaveFocus();
  const bar = screen.getByRole("progressbar", { name: "Import progress" });
  await waitFor(() => expect(bar).toHaveAttribute("aria-valuenow", "100"));
  expect(screen.getByText("2 of 2")).toBeInTheDocument();
  expect(screen.getByText("Import complete")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Run in background" })).toBeNull();
  expect(imports()).toEqual([
    { method: "POST", path: "/api/history/import", body: { engine: "claude", session_id: "h1" } },
    { method: "POST", path: "/api/history/import", body: { engine: "claude", session_id: "h2" } },
  ]);
});

it("keeps Finish off until the import settles, then calls onFinish (frame welcome-history-importing)", async () => {
  const user = userEvent.setup();
  const onFinish = vi.fn();
  const held = holdFetch("POST", "/api/history/import", { times: 1 });
  render(<HistoryImportStep onScanAgain={async () => undefined} sessions={[session("h1")]} onBack={() => undefined} onFinish={onFinish} />);
  await user.click(screen.getByRole("button", { name: "Import 1 session" }));
  await user.tab();
  expect(screen.getByRole("button", { name: "Back" })).toHaveFocus();
  await user.tab();
  expect(screen.getByRole("button", { name: "Run in background" })).toHaveFocus();
  held.release();
  await screen.findByText("Import complete");
  expect(screen.getByRole("button", { name: "Finish" })).toHaveFocus();
  await waitFor(() => expect(screen.getByRole("button", { name: "Finish" })).toBeEnabled());
  await user.click(screen.getByRole("button", { name: "Finish" }));
  expect(onFinish).toHaveBeenCalledTimes(1);
});

it("Run in background closes the welcome while the import carries on (frame welcome-history-importing)", async () => {
  const user = userEvent.setup();
  const onFinish = vi.fn();
  const held = holdFetch("POST", "/api/history/import", { times: 1 });
  render(<HistoryImportStep onScanAgain={async () => undefined} sessions={[session("h1"), session("h2")]} onBack={() => undefined} onFinish={onFinish} />);
  await user.click(screen.getByRole("button", { name: "Import 2 sessions" }));
  expect(screen.getByText("Importing sessions as threads. You can keep working.")).toHaveAttribute("aria-live", "polite");
  expect(screen.getByRole("button", { name: "Finish" })).toBeDisabled();
  await user.click(screen.getByRole("button", { name: "Run in background" }));
  held.release();
  await screen.findByText("Import complete");
  expect(onFinish).toHaveBeenCalledTimes(1);
});

it("imports each session once and keeps the progress when the step is left and re-entered (frame welcome-history-importing)", async () => {
  const user = userEvent.setup();
  // Hold the first import's reply so the step is left (Back) mid-import and re-entered (Continue).
  const held = holdFetch("POST", "/api/history/import", { times: 1 });
  const sessions = [session("h1"), session("h2")];
  const first = render(<HistoryImportStep onScanAgain={async () => undefined} sessions={sessions} onBack={() => undefined} onFinish={() => undefined} />);
  // Press Import, then the first session's import is on its way, held before its reply lands.
  await user.click(screen.getByRole("button", { name: "Import 2 sessions" }));
  await waitFor(() => expect(imports()).toHaveLength(1));
  // Back: the step unmounts while the import runs on in the store.
  first.unmount();
  held.release();
  // Continue: a fresh step over the same scan observes the running task instead of starting another,
  // so it shows the progress view directly, never the ready state.
  render(<HistoryImportStep onScanAgain={async () => undefined} sessions={sessions} onBack={() => undefined} onFinish={() => undefined} />);
  expect(screen.getByRole("heading", { name: "Agent history" })).toBeInTheDocument();
  await waitFor(() => expect(screen.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "100"));
  // Each session was imported exactly once across both mounts; the progress carried on, it did not restart.
  expect(imports()).toEqual([
    { method: "POST", path: "/api/history/import", body: { engine: "claude", session_id: "h1" } },
    { method: "POST", path: "/api/history/import", body: { engine: "claude", session_id: "h2" } },
  ]);
  expect(screen.getByText("2 of 2")).toBeInTheDocument();
});

it("counts a failed session and names where to retry it (frame welcome-history-importing)", async () => {
  const user = userEvent.setup();
  mock.fail("/api/history/import", 1);
  render(<HistoryImportStep onScanAgain={async () => undefined} sessions={[session("h1"), session("h2")]} onBack={() => undefined} onFinish={() => undefined} />);
  await user.click(screen.getByRole("button", { name: "Import 2 sessions" }));
  await waitFor(() => expect(screen.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "100"));
  expect(screen.getByText("1 session couldn't be imported. Retry in Settings › Providers.")).toBeInTheDocument();
  expect(screen.getByText("Import finished with errors")).toBeInTheDocument();
  // Finish is still offered once everything has settled, failures and all.
  expect(screen.getByRole("button", { name: "Finish" })).toBeEnabled();
});

/** Five sessions across two projects and two engines, newest first by the numbers in their ids. */
const five = (): HistorySession[] =>
  [1, 2, 3, 4, 5].map((n) => ({
    ...session(`s${n}`),
    engine: n === 2 ? "pi" : "claude",
    title: `Task ${n}`,
    cwd: n % 2 === 0 ? "/Users/dev/code/orbyn-engine" : "/Users/dev/code/orbyn-engineering-app",
    updated_at: new Date(Date.UTC(2026, 10, 10 - n)).toISOString(),
  }));
const renderReady = (sessions: HistorySession[], onFinish = () => undefined) =>
  render(<HistoryImportStep onScanAgain={async () => undefined} sessions={sessions} onBack={() => undefined} onFinish={onFinish} />);

it("welcome-history: lists the sessions in a table with Session, Project and Last used columns", () => {
  renderReady(five());
  const table = screen.getByRole("table", { name: "Sessions to import" });
  expect(within(table).getAllByRole("columnheader").map((cell) => cell.textContent)).toEqual(["", "Session", "Project", "Last used"]);
  // Header plus five rows; each row carries the folder name, not the whole path.
  expect(within(table).getAllByRole("row")).toHaveLength(6);
  const first = screen.getByRole("checkbox", { name: "Import Task 1" }).closest("[role=row]") as HTMLElement;
  expect(within(first).getByText("Task 1")).toBeInTheDocument();
  expect(within(first).getByText("orbyn-engineering-app")).toBeInTheDocument();
});

it("welcome-history: the three most recent sessions start chosen and the button counts them", () => {
  // Handed over oldest first on purpose: the table orders by recency itself.
  renderReady(five().reverse());
  const names = screen.getAllByRole("checkbox").map((box) => [box.getAttribute("aria-label"), (box as HTMLInputElement).checked]);
  expect(names).toEqual([
    ["Import Task 1", true],
    ["Import Task 2", true],
    ["Import Task 3", true],
    ["Import Task 4", false],
    ["Import Task 5", false],
  ]);
  expect(screen.getByRole("button", { name: "Import 3 sessions" })).toBeEnabled();
});

it("welcome-history: the footer counts the sessions, the projects and the ones chosen, with real numbers", async () => {
  const user = userEvent.setup();
  renderReady(five());
  const footer = "Found 5 sessions in 2 projects. 3 chosen. You can import more later in Settings › Providers.";
  expect(screen.getByText(footer)).toBeInTheDocument();
  await user.click(screen.getByRole("checkbox", { name: "Import Task 4" }));
  expect(screen.getByText("Found 5 sessions in 2 projects. 4 chosen. You can import more later in Settings › Providers.")).toBeInTheDocument();
});

it("welcome-history: a single session reads in the singular", () => {
  renderReady([session("only")]);
  expect(screen.getByText("Found 1 session in 1 project. 1 chosen. You can import more later in Settings › Providers.")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Import 1 session" })).toBeEnabled();
});

it("welcome-history: Import sends only the chosen sessions, Pi rows included", async () => {
  const user = userEvent.setup();
  renderReady(five());
  // Drop Task 1, add Task 5: Task 2 is a Pi session and stays chosen.
  await user.click(screen.getByRole("checkbox", { name: "Import Task 1" }));
  await user.click(screen.getByRole("checkbox", { name: "Import Task 5" }));
  await user.click(screen.getByRole("button", { name: "Import 3 sessions" }));
  await waitFor(() => expect(screen.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "100"));
  expect(imports()).toEqual([
    { method: "POST", path: "/api/history/import", body: { engine: "pi", session_id: "s2" } },
    { method: "POST", path: "/api/history/import", body: { engine: "claude", session_id: "s3" } },
    { method: "POST", path: "/api/history/import", body: { engine: "claude", session_id: "s5" } },
  ]);
  expect(screen.getByText("3 of 3")).toBeInTheDocument();
});

it("welcome-history: with nothing chosen the Import button is disabled and starts nothing", async () => {
  const user = userEvent.setup();
  renderReady([session("a"), session("b")]);
  await user.click(screen.getByRole("checkbox", { name: "Import Session a" }));
  await user.click(screen.getByRole("checkbox", { name: "Import Session b" }));
  const button = screen.getByRole("button", { name: "Import 0 sessions" });
  expect(button).toBeDisabled();
  await user.click(button);
  expect(imports()).toEqual([]);
  expect(screen.getByText(/0 chosen/)).toBeInTheDocument();
});

it("welcome-history: Select all and Scan again stay in Settings, not in the ready step", () => {
  renderReady(five());
  expect(screen.queryByRole("button", { name: "Select all" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Scan again" })).toBeNull();
});

it("welcome-history: a row is chosen from the keyboard with Space and the tab order runs table, then Back, Skip, Import", async () => {
  const user = userEvent.setup();
  renderReady(five());
  const task4 = screen.getByRole("checkbox", { name: "Import Task 4" });
  task4.focus();
  await user.keyboard(" ");
  expect(task4).toBeChecked();
  expect(screen.getByRole("button", { name: "Import 4 sessions" })).toBeEnabled();
  // The last checkbox is followed by the footer buttons in reading order.
  screen.getByRole("checkbox", { name: "Import Task 5" }).focus();
  await user.tab();
  expect(screen.getByRole("button", { name: "Back" })).toHaveFocus();
  await user.tab();
  expect(screen.getByRole("button", { name: "Skip" })).toHaveFocus();
  await user.tab();
  expect(screen.getByRole("button", { name: "Import 4 sessions" })).toHaveFocus();
});

it("welcome-history: a long list sits in one scrolling area with every row still reachable", () => {
  const many = Array.from({ length: 42 }, (_, n) => ({ ...session(`m${n}`), updated_at: new Date(Date.UTC(2026, 10, 1, 0, 0, 42 - n)).toISOString() }));
  renderReady(many);
  const table = screen.getByRole("table", { name: "Sessions to import" });
  expect(table.parentElement).toHaveClass("welcome-history-scroll");
  expect(within(table).getAllByRole("checkbox")).toHaveLength(42);
  expect(screen.getByText(/Found 42 sessions in 1 project\. 3 chosen\./)).toBeInTheDocument();
});

it("welcome-history: the chosen count announces itself politely to screen readers", () => {
  renderReady(five());
  expect(screen.getByText(/3 chosen/)).toHaveAttribute("aria-live", "polite");
});
