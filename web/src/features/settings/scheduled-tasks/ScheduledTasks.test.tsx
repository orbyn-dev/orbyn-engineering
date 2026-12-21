import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import * as fixtures from "../../../../mock/fixtures";
import { api } from "../../../api/client";
import type { Project } from "../../../api/types";
import { useWorkspace } from "../../../product/state/workspace";
import { useModelStore } from "../../../product/state/modelStore";
import { wireWrites } from "../../../wire.test-support";
import { installMockFetch } from "../../../test-support";
import { ScheduledTaskDefaults, ScheduledTasksPage, ScheduledTasksSection } from "./ScheduledTasks";
import * as settingsApi from "../api";
import { cadence, nextFiring } from "./scheduleTime";

afterEach(() => { vi.restoreAllMocks(); });
function ready() {
  useWorkspace.setState({
    projects: { data: fixtures.projects, error: null, loading: false },
    engines: { data: fixtures.engines, error: null, loading: false },
  });
}

it("opens the linked task's page on its Runs tab, and the editor only from Edit", async () => {
  ready();
  window.location.hash = "#/settings/tasks?task=task-review";
  installMockFetch();
  const user = userEvent.setup();
  render(<ScheduledTasksSection />);

  expect(await screen.findByRole("heading", { name: "Daily review" })).toBeVisible();
  expect(screen.getByRole("tab", { name: "Runs", selected: true })).toBeVisible();
  expect(screen.queryByRole("dialog", { name: "Edit scheduled task" })).toBeNull();
  await user.click(screen.getByRole("button", { name: "Edit" }));
  expect(await screen.findByRole("dialog", { name: "Edit scheduled task" })).toBeVisible();
});

it("opens the editor straight away from an Edit link", async () => {
  ready();
  window.location.hash = "#/settings/tasks?task=task-review&edit=1";
  installMockFetch();
  render(<ScheduledTasksSection />);
  expect(await screen.findByRole("dialog", { name: "Edit scheduled task" })).toBeVisible();
});

it.each(["#/settings/tasks", "#/tasks"])("keeps the linked task from %s in Work after Edit, Cancel and reload", async (base) => {
  ready();
  const detail = `${base}?task=task-review`;
  window.location.hash = detail;
  installMockFetch();
  const user = userEvent.setup();
  const Page = ScheduledTasksPage;
  const canonical = "#/tasks?task=task-review";
  const view = render(<Page />);
  expect(await screen.findByRole("heading", { name: "Daily review" })).toBeVisible();
  expect(window.location.hash).toBe(detail);
  await user.click(screen.getByRole("button", { name: "Edit" }));
  const dialog = await screen.findByRole("dialog", { name: "Edit scheduled task" });
  expect(window.location.hash).toBe(`${canonical}&edit=1`);
  await user.type(within(dialog).getByLabelText("Name"), " draft");
  await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
  expect(window.location.hash).toBe(canonical);
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.getByRole("heading", { name: "Daily review" })).toBeVisible();
  view.unmount();
  render(<Page />);
  expect(await screen.findByRole("heading", { name: "Daily review" })).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Scheduled tasks" }));
  expect(await screen.findByRole("table", { name: "Tasks" })).toBeVisible();
  expect(window.location.hash).toBe("#/tasks");
  expect(wireWrites()).toEqual([]);
});

it.each(["", "&edit=1"])("explains unavailable tasks without silently changing the link (%s)", async (suffix) => {
  ready();
  const url = `#/settings/tasks?task=gone${suffix}`;
  window.location.hash = url;
  installMockFetch();
  const user = userEvent.setup();
  render(<ScheduledTasksSection />);
  expect(await screen.findByText("Task unavailable")).toBeVisible();
  expect(window.location.hash).toBe(url);
  expect(screen.queryByRole("dialog")).toBeNull();
  await user.click(screen.getByRole("button", { name: "Back to scheduled tasks" }));
  expect(window.location.hash).toBe("#/settings/tasks");
  expect(await screen.findByRole("table", { name: "Tasks" })).toBeVisible();
});

it("keeps the saved UTC offset when editing a fixed schedule on a different device", async () => {
  ready();
  window.location.hash = "#/settings/tasks?task=task-elsewhere&edit=1";
  vi.spyOn(Date.prototype, "getTimezoneOffset").mockReturnValue(-345);
  installMockFetch();
  const user = userEvent.setup();
  const view = render(<ScheduledTasksSection />);
  const dialog = await screen.findByRole("dialog", { name: "Edit scheduled task" });
  expect(within(dialog).getByText(/Fixed at UTC\+00:00/)).toBeVisible();
  await user.type(within(dialog).getByLabelText("Name"), " updated");
  await user.click(within(dialog).getByRole("button", { name: "Save changes" }));
  await waitFor(() => {
    const call = vi.mocked(fetch).mock.calls.find(([url, init]) => String(url).endsWith("/api/tasks/task-elsewhere") && init?.method === "PUT");
    expect(JSON.parse(String(call?.[1]?.body)).schedule).toMatchObject({ kind: "fixed_time", time: "09:00", utc_offset_minutes: 0 });
  });
  await waitFor(() => expect(dialog).not.toBeInTheDocument());
  expect(window.location.hash).toBe("#/tasks?task=task-elsewhere");
  expect(await screen.findByRole("heading", { name: "Explain the event log updated" })).toBeVisible();
  view.unmount();
  render(<ScheduledTasksSection />);
  await user.click(await screen.findByRole("button", { name: "Edit" }));
  const reopened = await screen.findByRole("dialog", { name: "Edit scheduled task" });
  expect(within(reopened).getByLabelText("Name")).toHaveValue("Explain the event log updated");
  expect(within(reopened).getByText(/Fixed at UTC\+00:00/)).toBeVisible();
});

it("displays a fixed offset and shifts the supplied next instant across midnight", () => {
  const task = fixtures.scheduledTasks().find((entry) => entry.schedule.kind === "fixed_time")!;
  task.schedule.utc_offset_minutes = -210;
  task.next_run_at = "2026-12-01T03:15:00Z";
  expect(cadence(task.schedule)).toBe("Weekdays at 09:00 · UTC−03:30");
  expect(nextFiring(task)).toBe("2026-11-30 23:45 UTC−03:30");
  expect(nextFiring({ ...task, enabled: false })).toBe("Paused");
  expect(nextFiring({ ...task, next_run_at: null })).toBe("Not reported");
});

it("s-x-task-edit: deletes a task only after the second question inside Edit", async () => {
  ready();
  window.location.hash = "#/settings/tasks";
  installMockFetch();
  const calls = { some: (test: (call: { method: string; path: string }) => boolean) => vi.mocked(fetch).mock.calls.map(([url, init]) => ({ method: (init as RequestInit | undefined)?.method ?? "GET", path: String(url) })).some(test) };
  const user = userEvent.setup();
  render(<ScheduledTasksSection />);
  await user.click(await screen.findByRole("button", { name: "Edit Daily review" }));
  await user.click(await screen.findByRole("button", { name: "Delete task…" }));
  expect(calls.some((call) => call.method === "DELETE")).toBe(false);
  const ask = await screen.findByRole("dialog", { name: "Delete Daily review?" });
  await user.click(within(ask).getByRole("button", { name: "Delete task" }));
  await waitFor(() => expect(calls.some((call) => call.method === "DELETE" && call.path.includes("task-review"))).toBe(true));
});

it("opens a task from its row and starts a run from there", async () => {
  ready();
  window.location.hash = "#/settings/tasks";
  installMockFetch();
  const calls = { some: (test: (call: { method: string; path: string }) => boolean) => vi.mocked(fetch).mock.calls.map(([url, init]) => ({ method: (init as RequestInit | undefined)?.method ?? "GET", path: String(url) })).some(test) };
  const user = userEvent.setup();
  render(<ScheduledTasksSection />);
  await user.click(await screen.findByRole("button", { name: "Open Daily review" }));
  expect(await screen.findByRole("heading", { name: "Daily review" })).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Run now" }));
  await waitFor(() => expect(calls.some((call) => call.method === "POST" && call.path.endsWith("/task-review/run"))).toBe(true));
});

it("s-x-task-edit-error: puts Name first, typed by the person, and refuses to save without one", async () => {
  ready();
  window.location.hash = "#/settings/tasks?task=task-review";
  installMockFetch();
  const user = userEvent.setup();
  render(<ScheduledTasksSection />);
  await user.click(await screen.findByRole("button", { name: "Edit" }));
  const dialog = await screen.findByRole("dialog", { name: "Edit scheduled task" });
  const name = within(dialog).getByRole("textbox", { name: "Name" });
  expect(dialog.querySelector("input, textarea, select")).toBe(name);
  expect(within(dialog).queryByText("Give the task a name.")).toBeNull();
  await user.clear(name);
  expect(within(dialog).getByText("Give the task a name.")).toBeVisible();
  expect(name).toHaveAttribute("aria-invalid", "true");
  expect(within(dialog).getByRole("button", { name: "Save changes" })).toBeDisabled();
  await user.type(name, "Morning review");
  expect(within(dialog).queryByText("Give the task a name.")).toBeNull();
  expect(within(dialog).getByRole("button", { name: "Save changes" })).toBeEnabled();
});

async function openIncomingHook() {
  ready();
  window.location.hash = "#/settings/tasks";
  installMockFetch();
  const user = userEvent.setup();
  render(<ScheduledTasksSection />);
  await user.click(await screen.findByText("Incoming hook"));
  expect(await screen.findByRole("heading", { name: "Incoming hook" })).toBeVisible();
  return user;
}

it("opens the task page from a row click, with Edit and Run now in its header and Runs first among its tabs", async () => {
  const user = await openIncomingHook();
  expect(screen.queryByRole("button", { name: "History" })).toBeNull();
  expect(screen.getByRole("button", { name: "Run now" })).toBeVisible();
  expect(screen.getByText("Handle the webhook.")).toBeVisible();
  expect(screen.getByText("Webhook", { selector: "p" })).toBeVisible();
  expect(screen.getAllByRole("tab").map((tab) => tab.textContent)).toEqual(["Runs", "Webhook deliveries"]);
  await user.click(screen.getByRole("button", { name: "Edit" }));
  expect(await screen.findByRole("dialog", { name: "Edit scheduled task" })).toBeVisible();
});

it("s-x-task-history: names each of the eight outcomes and gives a refused or skipped run its reason", async () => {
  await openIncomingHook();
  const runs = await screen.findByRole("table", { name: "Runs" });
  const results = within(runs).getAllByRole("row").slice(1).map((row) => within(row).getAllByRole("cell")[2]?.textContent);
  expect(results).toEqual(["Queued", "Running", "Completed", "Failed", "Cancelled", "Interrupted", "Refused · webhook answer 401", "Skipped · limit window 92% used"]);
  expect(screen.getByText("Last 50 runs")).toBeVisible();
});

it("draws Interrupted, Refused and Skipped as neutral marks: only Failed is red and Running blue", async () => {
  await openIncomingHook();
  const runs = await screen.findByRole("table", { name: "Runs" });
  const pill = (label: string) => within(runs).getByText(label).closest(".native-status-pill");
  for (const label of ["Interrupted", "Refused", "Skipped", "Cancelled", "Queued"]) expect(pill(label)).toHaveAttribute("data-tone", "idle");
  expect(pill("Failed")).toHaveAttribute("data-tone", "failed");
  expect(pill("Running")).toHaveAttribute("data-tone", "working");
});

it("s-x-tasks-list: lists each task with when it runs and nothing under it but the schedule", async () => {
  ready();
  window.location.hash = "#/settings/tasks";
  installMockFetch();
  render(<ScheduledTasksSection />);
  const row = (await screen.findByRole("button", { name: "Open Daily review" })).closest("[role=row]") as HTMLElement;
  expect(within(row).getAllByRole("cell")[1]).toHaveTextContent(/^Every 30 min$/);
});

it("s-x-task-history-deliveries: shows who sent each delivery as the sender's own claim, cut at 80 characters, and nothing when it names none", async () => {
  const user = await openIncomingHook();
  await user.click(screen.getByRole("tab", { name: "Webhook deliveries" }));
  const table = await screen.findByRole("table", { name: "Deliveries" });
  expect(within(table).getByRole("columnheader", { name: "Sent by" })).toBeVisible();
  expect(within(table).getByText("From GitHub")).toHaveAttribute("title", "As reported by the sender");
  const long = within(table).getByText(/^From Mozilla/);
  expect(long.textContent).toBe(`From ${"Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36".slice(0, 80)}…`);
  const rows = within(table).getAllByRole("row");
  expect(within(rows[4] as HTMLElement).getAllByRole("cell")[1]).toBeEmptyDOMElement();
  expect(screen.queryByText("From", { exact: true })).toBeNull();
});

it("s-x-task-deliveries-outcomes: answers a delivery as 202 Accepted or 200 with a recorded outcome, each explained, and only Failed in the failed style", async () => {
  const delivery = (id: string, status: string) => ({ id, task_id: "task-hook", status, received_at: "2026-10-30T10:00:00Z", headers: {}, body: "{}", prompt: null, thread_id: null });
  vi.spyOn(api, "taskDeliveries").mockResolvedValue(["accepted", "bad_signature", "filtered", "duplicate", "stale", "disabled", "skipped", "failed"].map((status, at) => delivery(`d${at}`, status)));
  const user = await openIncomingHook();
  await user.click(screen.getByRole("tab", { name: "Webhook deliveries" }));
  const table = await screen.findByRole("table", { name: "Deliveries" });
  const answers = ["202 Accepted", "200 Bad signature", "200 Filtered out", "200 Duplicate", "200 Stale", "200 Disabled", "200 Skipped", "200 Failed"];
  expect(answers.map((text) => within(table).getByText(text).textContent)).toEqual(answers);
  const deliveryPill = (text: string) => within(table).getByText(text).closest(".native-status-pill") as HTMLElement;
  expect(deliveryPill("200 Bad signature").closest("[title]")).toHaveAttribute("title", "The signature didn’t match. Nothing ran.");
  expect(deliveryPill("200 Stale").closest("[title]")).toHaveAttribute("title", "Too old to run. Nothing ran.");
  expect(deliveryPill("200 Failed").closest("[title]")).toHaveAttribute("title", "The task could not start. Check Runs for details.");
  expect(deliveryPill("200 Failed")).toHaveAttribute("data-tone", "failed");
  expect(deliveryPill("200 Bad signature")).not.toHaveAttribute("data-tone", "failed");
});

it("s-x-task-webhook-none: with no address yet, the deliveries tab says there are none and how to get some", async () => {
  vi.spyOn(api, "taskWebhook").mockResolvedValue({ configured: false, path_prefix: "/hooks/task-hook/" });
  vi.spyOn(api, "taskDeliveries").mockResolvedValue([]);
  const user = await openIncomingHook();
  await user.click(screen.getByRole("tab", { name: "Webhook deliveries" }));
  expect(await screen.findByText("No deliveries yet.")).toBeVisible();
  expect(await screen.findByText("Create an address to receive them.")).toBeVisible();
});

it("Run now reloads the Runs tab as well as the task list", async () => {
  const runs = vi.spyOn(api, "taskRuns").mockResolvedValue([]);
  vi.spyOn(api, "runTask").mockResolvedValue(undefined as never);
  const user = await openIncomingHook();
  await waitFor(() => expect(runs).toHaveBeenCalledTimes(1));
  await user.click(screen.getByRole("button", { name: "Run now" }));
  await waitFor(() => expect(runs).toHaveBeenCalledTimes(2));
});

it("s-x-task-webhook, s-x-task-webhook-created: shows the stored webhook address as configured, and the full address with Copy only right after it is regenerated", async () => {
  const user = await openIncomingHook();
  expect(await screen.findByText("Configured · /hooks/task-hook/…")).toBeVisible();
  expect(screen.getByText("Anyone with this address can start the task. Keep it private.")).toBeVisible();
  expect(screen.queryByRole("button", { name: "Copy" })).toBeNull();
  await user.click(screen.getByRole("button", { name: "Regenerate address" }));
  expect(await screen.findByRole("button", { name: "Copy" })).toBeVisible();
  expect(screen.getByText("Copy it now. It isn’t shown again.")).toBeVisible();
  expect(screen.getByText(/\/hooks\/task-hook\/tok\d+x9f$/)).toBeVisible();
  expect(screen.queryByRole("button", { name: "Regenerate address" })).toBeNull();
});

it("s-x-task-webhook-none: offers Create address while a webhook task has none, and Regenerate address once it does", async () => {
  vi.spyOn(api, "taskWebhook").mockResolvedValue({ configured: false, path_prefix: "/hooks/task-hook/" });
  const user = await openIncomingHook();
  expect(await screen.findByText("No webhook address yet.")).toBeVisible();
  expect(screen.queryByRole("button", { name: "Regenerate address" })).toBeNull();
  vi.mocked(api.taskWebhook).mockResolvedValue({ configured: true, path_prefix: "/hooks/task-hook/" });
  await user.click(screen.getByRole("button", { name: "Create address" }));
  expect(await screen.findByRole("button", { name: "Copy" })).toBeVisible();
  expect(screen.getByText("Copy it now. It isn’t shown again.")).toBeVisible();
});

it("s-x-task-history-empty: says so when a task has no runs yet", async () => {
  vi.spyOn(api, "taskRuns").mockResolvedValue([]);
  await openIncomingHook();
  expect(await screen.findByText("No runs yet.")).toBeVisible();
  expect(screen.getByText("Runs appear here once the task has run.")).toBeVisible();
});

it("s-tasks: shows the two task defaults on the settings page, with Run while closed gone", async () => {
  ready();
  window.location.hash = "#/settings/tasks";
  installMockFetch();
  render(<ScheduledTaskDefaults />);
  expect(screen.queryByRole("button", { name: "New task" })).toBeNull();
  expect(screen.queryByRole("table", { name: "Tasks" })).toBeNull();
  expect(await screen.findByRole("switch", { name: "Skip a run when a limit is near" })).toBeVisible();
  expect(screen.getByText("Waits when Codex’s usage window reaches 90%+. Applies to scheduled and follow-up runs.")).toBeVisible();
  expect(screen.getByRole("switch", { name: "Notify when a run finishes or fails" })).toBeChecked();
  expect(screen.queryByText(/while closed/i)).toBeNull();
});

/** Opens New scheduled task from the task list the mock serves. */
async function openNewTask() {
  window.location.hash = "#/settings/tasks";
  const user = userEvent.setup();
  render(<ScheduledTasksSection />);
  // The list settles from its loading state into rows or the empty state; a click on the button
  // that settle replaces would be lost.
  await waitFor(() => expect(screen.queryByText("Loading tasks")).toBeNull());
  await user.click(await screen.findByRole("button", { name: "New task" }));
  const dialog = await screen.findByRole("dialog", { name: "New scheduled task" });
  return { user, dialog };
}

it("clamps an interval below one minute on blur and when saving without blur", async () => {
  ready();
  installMockFetch();
  const { user, dialog } = await openNewTask();
  await user.type(within(dialog).getByRole("textbox", { name: "Name" }), "Check");
  await user.type(within(dialog).getByRole("textbox", { name: "What should the agent do?" }), "Review");
  const interval = within(dialog).getByRole("spinbutton", { name: "Every (minutes)" });
  for (const value of ["-3", "0", ""]) {
    fireEvent.change(interval, { target: { value } });
    fireEvent.blur(interval);
    expect(interval).toHaveValue(1);
  }
  fireEvent.change(interval, { target: { value: "12" } });
  fireEvent.blur(interval);
  expect(interval).toHaveValue(12);
  fireEvent.change(interval, { target: { value: "-3" } });
  fireEvent.click(within(dialog).getByRole("button", { name: "Save task" }));
  await waitFor(() => {
    const call = vi.mocked(fetch).mock.calls.find(([url, init]) => String(url).endsWith("/api/tasks") && init?.method === "POST");
    expect(call).toBeDefined();
    const body = JSON.parse(String(call![1]?.body));
    expect(body.schedule.every_minutes).toBe(1);
  });
});

it("restores the last valid interval when editing clears or enters a fractional value", async () => {
  ready();
  window.location.hash = "#/settings/tasks?task=task-review&edit=1";
  installMockFetch();
  render(<ScheduledTasksSection />);
  const dialog = await screen.findByRole("dialog", { name: "Edit scheduled task" });
  const interval = within(dialog).getByRole("spinbutton", { name: "Every (minutes)" });
  expect(interval).toHaveValue(30);
  fireEvent.change(interval, { target: { value: "" } });
  fireEvent.blur(interval);
  expect(interval).toHaveValue(30);
  fireEvent.change(interval, { target: { value: "15" } });
  fireEvent.change(interval, { target: { value: "1.5" } });
  fireEvent.blur(interval);
  expect(interval).toHaveValue(15);
  fireEvent.change(interval, { target: { value: "4294967296" } });
  fireEvent.blur(interval);
  expect(interval).toHaveValue(15);
  fireEvent.change(interval, { target: { value: "" } });
  fireEvent.click(within(dialog).getByRole("button", { name: "Save changes" }));
  await waitFor(() => {
    const call = vi.mocked(fetch).mock.calls.find(([url, init]) => String(url).endsWith("/api/tasks/task-review") && init?.method === "PUT");
    expect(call).toBeDefined();
    const body = JSON.parse(String(call![1]?.body));
    expect(body.schedule.every_minutes).toBe(15);
  });
});

it.each([["", 30], ["1.5", 30], ["4294967296", 30]])(
  "saves a safe interval for %s without relying on blur",
  async (value, expected) => {
    ready();
    window.location.hash = "#/settings/tasks?task=task-review&edit=1";
    installMockFetch();
    render(<ScheduledTasksSection />);
    const dialog = await screen.findByRole("dialog", { name: "Edit scheduled task" });
    fireEvent.change(within(dialog).getByRole("spinbutton", { name: "Every (minutes)" }), { target: { value } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save changes" }));
    await waitFor(() => {
      const call = vi.mocked(fetch).mock.calls.find(([url, init]) => String(url).endsWith("/api/tasks/task-review") && init?.method === "PUT");
      expect(call).toBeDefined();
      expect(JSON.parse(String(call![1]?.body)).schedule.every_minutes).toBe(expected);
    });
  },
);

it("offers the projects the rest of the app lists, choosing the first", async () => {
  installMockFetch();
  await useWorkspace.getState().refreshAll();
  const { user, dialog } = await openNewTask();
  const picker = within(dialog).getByRole("button", { name: "Project" });
  expect(picker).toHaveTextContent(fixtures.projects[0]!.name);
  await user.click(picker);
  expect(within(screen.getByRole("listbox")).getAllByRole("option").map((option) => option.textContent)).toEqual(
    fixtures.projects.map((project) => project.name),
  );
  await user.click(within(screen.getByRole("listbox")).getByRole("option", { name: fixtures.projects[0]!.name }));
});

it("offers engine, model and permission-mode pickers and saves the chosen target", async () => {
  ready();
  installMockFetch();
  const { user, dialog } = await openNewTask();
  await user.type(within(dialog).getByRole("textbox", { name: "Name" }), "Nightly triage");
  await user.type(within(dialog).getByRole("textbox", { name: "What should the agent do?" }), "Triage new issues.");
  await user.click(within(dialog).getByRole("button", { name: "Engine" }));
  await user.click(within(screen.getByRole("listbox")).getByRole("option", { name: "Codex" }));
  await waitFor(() => expect(useModelStore.getState().byEngine.codex?.models.length).toBeGreaterThan(1));
  const chosen = useModelStore.getState().byEngine.codex!.models[1]!;
  await user.click(within(dialog).getByRole("button", { name: "Model" }));
  await user.click(within(screen.getByRole("listbox")).getByRole("option", { name: chosen.label }));
  await user.click(within(dialog).getByRole("button", { name: "Permission mode" }));
  await user.click(within(screen.getByRole("listbox")).getByRole("option", { name: "Auto" }));
  await user.click(within(dialog).getByRole("button", { name: "Save task" }));
  await waitFor(() => {
    const call = vi.mocked(fetch).mock.calls.find(([url, init]) => String(url) === "/api/tasks" && init?.method === "POST");
    expect(call).toBeDefined();
    expect(JSON.parse(String(call?.[1]?.body))).toMatchObject({ engine: "codex", model: chosen.id, permission_mode: "auto" });
  });
});

it("keeps Save off and never posts an empty engine while no providers are available", async () => {
  useWorkspace.setState({
    projects: { data: fixtures.projects, error: null, loading: false },
    engines: { data: [], error: null, loading: false },
  });
  installMockFetch();
  const { user, dialog } = await openNewTask();
  expect(within(dialog).getByRole("button", { name: "Engine" })).toHaveTextContent("No providers yet");
  await user.type(within(dialog).getByRole("textbox", { name: "Name" }), "Nightly triage");
  await user.type(within(dialog).getByRole("textbox", { name: "What should the agent do?" }), "Triage new issues.");
  const save = within(dialog).getByRole("button", { name: "Save task" });
  expect(save).toBeDisabled();
  expect(save).toHaveAccessibleDescription("Save task needs a provider.");
  expect(vi.mocked(fetch).mock.calls.some(([url, init]) => String(url) === "/api/tasks" && init?.method === "POST")).toBe(false);
});

it("leaves the skills library and scratch projects out of the Project list, as every other list does", async () => {
  const library: Project = { ...fixtures.projects[0]!, id: "p-library", name: "Skills library", library: true };
  const scratch: Project = { ...fixtures.projects[1]!, id: "p-scratch", name: "Scratch", scratch: true };
  useWorkspace.setState({
    projects: { data: [...fixtures.projects, library, scratch], error: null, loading: false },
    engines: { data: fixtures.engines, error: null, loading: false },
  });
  installMockFetch();
  const { user, dialog } = await openNewTask();
  const picker = within(dialog).getByRole("button", { name: "Project" });
  await user.click(picker);
  expect(within(screen.getByRole("listbox")).getAllByRole("option").map((option) => option.textContent)).toEqual(
    fixtures.projects.map((project) => project.name),
  );
});

it("keeps an edited task's own project, and Save, even when that project is not in the list", async () => {
  const hidden: Project = { ...fixtures.projects[0]!, id: "p-app", name: "Skills library", library: true };
  useWorkspace.setState({
    projects: { data: [hidden, ...fixtures.projects.slice(1).filter((entry) => entry.id !== "p-app")], error: null, loading: false },
    engines: { data: fixtures.engines, error: null, loading: false },
  });
  window.location.hash = "#/settings/tasks?task=task-review&edit=1";
  installMockFetch();
  render(<ScheduledTasksSection />);
  const dialog = await screen.findByRole("dialog", { name: "Edit scheduled task" });
  expect(within(dialog).getByRole("button", { name: "Save changes" })).toBeEnabled();
  expect(within(dialog).getByRole("button", { name: "Project" })).toHaveTextContent("This task's project");
});

it("uses the projects when the workspace read answers after the dialog opens, and says it is still reading until then", async () => {
  useWorkspace.setState({
    projects: { data: null, error: null, loading: true },
    engines: { data: fixtures.engines, error: null, loading: false },
  });
  installMockFetch();
  const { user, dialog } = await openNewTask();
  const picker = within(dialog).getByRole("button", { name: "Project" });
  expect(picker).toHaveTextContent("Loading projects…");
  const save = within(dialog).getByRole("button", { name: "Save task" });
  expect(save).toBeDisabled();
  expect(save).toHaveAccessibleDescription("Save task needs a name, what the agent should do and a project.");

  act(() => useWorkspace.setState({ projects: { data: fixtures.projects, error: null, loading: false } }));
  await waitFor(() => expect(picker).toHaveTextContent(fixtures.projects[0]!.name));
  await user.click(picker);
  expect(within(screen.getByRole("listbox")).getAllByRole("option").map((option) => option.textContent)).toEqual(
    fixtures.projects.map((project) => project.name),
  );
});

it("with no projects, says to add one first and keeps Save's reason visible and accessible", async () => {
  const mock = installMockFetch();
  mock.reset("empty");
  await useWorkspace.getState().refreshAll();
  const { user, dialog } = await openNewTask();
  const picker = within(dialog).getByRole("button", { name: "Project" });
  expect(picker).toHaveTextContent("No projects yet");
  expect(within(dialog).getByText("No projects yet. Add one in Settings › Projects, then come back.")).toBeVisible();
  const save = within(dialog).getByRole("button", { name: "Save task" });
  expect(save).toBeDisabled();
  expect(save).toHaveAccessibleDescription("Save task needs a name, what the agent should do, a project and a provider.");

  await user.type(within(dialog).getByRole("textbox", { name: "Name" }), "Nightly triage");
  await user.type(within(dialog).getByRole("textbox", { name: "What should the agent do?" }), "Triage new issues.");
  expect(save).toBeDisabled();
  expect(save).toHaveAccessibleDescription("Save task needs a project and a provider.");
});

it("names what Save still needs instead of disabling silently", async () => {
  ready();
  installMockFetch();
  const { user, dialog } = await openNewTask();
  const save = within(dialog).getByRole("button", { name: "Save task" });
  const reason = "Save task needs a name and what the agent should do.";
  expect(save).toBeDisabled();
  expect(save).toHaveAccessibleDescription(reason);
  expect(within(dialog).getByText(reason)).toBeVisible();

  await user.type(within(dialog).getByRole("textbox", { name: "What should the agent do?" }), "Triage new issues.");
  expect(save).toHaveAccessibleDescription("Save task needs a name.");

  await user.type(within(dialog).getByRole("textbox", { name: "Name" }), "Nightly triage");
  expect(save).toBeEnabled();
  expect(save).not.toHaveAccessibleDescription();
  expect(within(dialog).queryByText(/^Save task needs/)).toBeNull();
});

it("s-x-tasks-states: shows New task once while the list is empty (the empty state's) and in the header once tasks exist", async () => {
  ready();
  window.location.hash = "#/settings/tasks";
  installMockFetch();
  const mockFetch = globalThis.fetch;
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) =>
    input === "/api/tasks" && (init?.method ?? "GET") === "GET"
      ? new Response("[]", { status: 200, headers: { "content-type": "application/json" } })
      : mockFetch(input, init)));
  const empty = render(<ScheduledTasksSection />);
  expect(await screen.findByText("No scheduled tasks")).toBeVisible();
  expect(screen.getAllByRole("button", { name: "New task" })).toHaveLength(1);
  empty.unmount();
  vi.stubGlobal("fetch", mockFetch);
  render(<ScheduledTasksSection />);
  await screen.findByRole("table", { name: "Tasks" });
  expect(screen.getAllByRole("button", { name: "New task" })).toHaveLength(1);
});

it("task-new: switching Schedule to At a time reveals the Time input and Days checkboxes", async () => {
  ready();
  installMockFetch();
  const { user, dialog } = await openNewTask();
  const scope = within(dialog);
  const schedule = scope.getByRole("button", { name: "Schedule" });
  await user.click(schedule);
  expect(within(screen.getByRole("listbox")).getAllByRole("option").map((option) => option.textContent)).toEqual([
    "Every few minutes", "At a time", "From a webhook", "After another thread",
  ]);
  await user.click(within(screen.getByRole("listbox")).getByRole("option", { name: "At a time" }));
  expect(scope.getByLabelText("Time")).toHaveValue("09:00");
  const days = scope.getByRole("group", { name: "Days, none for every day" });
  expect(within(days).getAllByRole("checkbox").map((box) => box.parentElement?.textContent)).toEqual([
    "Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat",
  ]);
});

it("uses the offset at each interval firing across the repeated hour, while fixed schedules keep their own offset", () => {
  const prior = "2026-11-01T05:30:00Z";
  const after = "2026-11-01T06:30:00Z";
  vi.spyOn(Date.prototype, "getTimezoneOffset").mockImplementation(function (this: Date) {
    return this.getTime() < Date.parse("2026-11-01T06:00:00Z") ? 240 : 300;
  });
  const task = fixtures.scheduledTasks().find((entry) => entry.schedule.kind === "interval")!;
  expect(nextFiring({ ...task, next_run_at: prior })).toBe("2026-11-01 01:30 UTC−04:00");
  expect(nextFiring({ ...task, next_run_at: after })).toBe("2026-11-01 01:30 UTC−05:00");
  const fixed = { ...task.schedule, kind: "fixed_time" as const, time: "02:30", utc_offset_minutes: -240 };
  expect(nextFiring({ ...task, schedule: fixed, next_run_at: after })).toBe("2026-11-01 02:30 UTC−04:00");
});

it("shows the reason for a skipped firing, then keeps the schedule paused in its details without firing it", async () => {
  ready();
  window.location.hash = "#/tasks";
  installMockFetch();
  const tasks = fixtures.scheduledTasks();
  tasks.find((task) => task.id === "task-review")!.last_status = "skipped: near the usage limit";
  vi.spyOn(settingsApi, "listScheduledTasks").mockResolvedValueOnce(tasks);
  const user = userEvent.setup();
  render(<ScheduledTasksPage />);
  expect(await screen.findByText("Skipped · near the usage limit")).toBeVisible();
  const toggle = screen.getByRole("switch", { name: "Enable Daily review" });
  await user.click(toggle);
  await waitFor(() => expect(screen.getByRole("switch", { name: "Enable Daily review" })).not.toBeChecked());
  await user.click(screen.getByRole("button", { name: "Open Daily review" }));
  const next = await screen.findByText("Next run");
  expect(next.parentElement).toHaveTextContent("Paused");
  expect(wireWrites()).toEqual([{ method: "POST", path: "/api/tasks/task-review/enabled", body: { enabled: false } }]);
});
