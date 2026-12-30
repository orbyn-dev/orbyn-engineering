import { StrictMode } from "react";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import * as fixtures from "../../../../mock/fixtures";
import { useModelStore } from "../../../product/state/modelStore";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import * as settingsApi from "../api";
import { ScheduledTasksPage } from "./ScheduledTasks";
import { TaskView } from "./TaskView";

afterEach(() => { vi.restoreAllMocks(); });

function ready() {
  useWorkspace.setState({
    projects: { data: fixtures.projects, error: null, loading: false },
    engines: { data: fixtures.engines, error: null, loading: false },
  });
}

async function openNewTask() {
  window.location.hash = "#/settings/tasks";
  const user = userEvent.setup();
  render(<ScheduledTasksPage />);
  await waitFor(() => expect(screen.queryByText("Loading tasks")).toBeNull());
  await user.click(await screen.findByRole("button", { name: "New task" }));
  const dialog = await screen.findByRole("dialog", { name: "New scheduled task" });
  await user.type(within(dialog).getByRole("textbox", { name: "Name" }), "Nightly triage");
  await user.type(within(dialog).getByRole("textbox", { name: "What should the agent do?" }), "Triage new issues.");
  return { user, dialog };
}

const taskPosts = () => vi.mocked(fetch).mock.calls.filter(([url, init]) =>
  String(url) === "/api/tasks" && init?.method === "POST");
const pick = async (user: ReturnType<typeof userEvent.setup>, dialog: HTMLElement, field: string, choice: string) => {
  await user.click(within(dialog).getByRole("button", { name: field }));
  await user.click(within(screen.getByRole("listbox")).getByRole("option", { name: choice }));
};

it("resets the model and an unsupported permission mode when the engine changes", async () => {
  ready();
  installMockFetch();
  const { user, dialog } = await openNewTask();
  await waitFor(() => expect(useModelStore.getState().byEngine.claude?.models.length).toBeGreaterThan(1));
  const chosen = useModelStore.getState().byEngine.claude!.models[1]!;
  await pick(user, dialog, "Model", chosen.label);
  await pick(user, dialog, "Permission mode", "Auto");
  expect(within(dialog).getByRole("button", { name: "Model" })).toHaveTextContent(chosen.label);
  await pick(user, dialog, "Engine", "DeepSeek Harness");
  expect(within(dialog).getByRole("button", { name: "Model" })).toHaveTextContent("Project default");
  expect(within(dialog).getByRole("button", { name: "Permission mode" })).toHaveTextContent("Project default");
  await user.click(within(dialog).getByRole("button", { name: "Permission mode" }));
  expect(within(screen.getByRole("listbox")).queryByRole("option", { name: "Auto" })).toBeNull();
  await user.click(within(screen.getByRole("listbox")).getByRole("option", { name: "Project default" }));
  await user.click(within(dialog).getByRole("button", { name: "Save task" }));
  await waitFor(() => {
    const call = taskPosts()[0];
    expect(call).toBeDefined();
    const body = JSON.parse(String(call?.[1]?.body)) as Record<string, unknown>;
    expect(body.engine).toBe("deepseek");
    expect("model" in body).toBe(false);
    expect("permission_mode" in body).toBe(false);
  });
});

it("clears a chosen model and permission mode back to project defaults", async () => {
  ready();
  installMockFetch();
  const { user, dialog } = await openNewTask();
  await waitFor(() => expect(useModelStore.getState().byEngine.claude?.models.length).toBeGreaterThan(1));
  const chosen = useModelStore.getState().byEngine.claude!.models[1]!;
  await pick(user, dialog, "Model", chosen.label);
  await pick(user, dialog, "Permission mode", "Auto");
  await pick(user, dialog, "Model", "Project default");
  await pick(user, dialog, "Permission mode", "Project default");
  await user.click(within(dialog).getByRole("button", { name: "Save task" }));
  await waitFor(() => {
    const body = JSON.parse(String(taskPosts()[0]?.[1]?.body)) as Record<string, unknown>;
    expect("model" in body).toBe(false);
    expect("permission_mode" in body).toBe(false);
  });
});

it("labels a task's no_approvals permission mode in its facts", () => {
  ready();
  installMockFetch();
  const task = { ...fixtures.scheduledTasks()[0]!, permission_mode: "no_approvals" as const };
  render(<TaskView task={task} onBack={() => undefined} onEdit={() => undefined} />);
  expect(screen.getByText("No approvals")).toBeVisible();
});

it.each([undefined, { kind: "branch_changed" }, { kind: "branch_changed", branch: "release/stable" }] as const)(
  "retains the saved prerequisite %j when renaming a schedule",
  async (prerequisite) => {
    ready();
    installMockFetch();
    const task = fixtures.scheduledTasks().find((entry) => entry.id === "task-review")!;
    vi.spyOn(settingsApi, "listScheduledTasks").mockResolvedValueOnce([{ ...task, prerequisite }]);
    window.location.hash = "#/tasks?task=task-review&edit=1";
    const user = userEvent.setup();
    render(<ScheduledTasksPage />);
    const dialog = await screen.findByRole("dialog", { name: "Edit scheduled task" });
    await user.type(within(dialog).getByLabelText("Name"), " updated");
    await user.click(within(dialog).getByRole("button", { name: "Save changes" }));
    const edits = vi.mocked(fetch).mock.calls.filter(([url, init]) =>
      String(url) === "/api/tasks/task-review" && init?.method === "PUT");
    expect(edits).toHaveLength(1);
    const body = JSON.parse(String(edits[0]![1]?.body));
    expect(body.name).toBe(task.name + " updated");
    expect(body.prerequisite).toEqual(prerequisite);
  },
);

it("shows Webhook deliveries tab only on webhook tasks and displays friendly engine labels", () => {
  ready();
  installMockFetch();
  const intervalTask = fixtures.scheduledTasks().find((entry) => entry.schedule.kind === "interval")!;
  const view = render(<TaskView task={intervalTask} onBack={() => undefined} onEdit={() => undefined} />);
  expect(screen.getAllByRole("tab").map((tab) => tab.textContent)).toEqual(["Runs"]);
  expect(screen.queryByRole("tab", { name: "Webhook deliveries" })).toBeNull();
  expect(screen.getByText("Engine").parentElement).toHaveTextContent("Claude Code");
  view.unmount();

  // Even before workspace engines finish loading, canonical provider labels replace raw ids.
  useWorkspace.setState({ engines: { data: null, error: null, loading: true } });
  const unloaded = render(<TaskView task={intervalTask} onBack={() => undefined} onEdit={() => undefined} />);
  expect(screen.getByText("Engine").parentElement).toHaveTextContent("Claude Code");
  unloaded.unmount();

  const webhookTask = fixtures.scheduledTasks().find((entry) => entry.schedule.kind === "webhook")!;
  render(<TaskView task={webhookTask} onBack={() => undefined} onEdit={() => undefined} />);
  expect(screen.getAllByRole("tab").map((tab) => tab.textContent)).toEqual(["Runs", "Webhook deliveries"]);
});

it("opens a fresh New scheduled task dialog under React StrictMode with zero premature validation errors", async () => {
  ready();
  window.location.hash = "#/tasks";
  installMockFetch();
  const user = userEvent.setup();
  render(
    <StrictMode>
      <ScheduledTasksPage />
    </StrictMode>,
  );
  await waitFor(() => expect(screen.queryByText("Loading tasks")).toBeNull());
  await user.click(await screen.findByRole("button", { name: "New task" }));
  const dialog = await screen.findByRole("dialog", { name: "New scheduled task" });
  expect(within(dialog).getByRole("textbox", { name: "Name" })).toHaveFocus();
  expect(within(dialog).queryByText("Give the task a name.")).toBeNull();
});

async function openBlankNewTask() {
  ready();
  window.location.hash = "#/tasks";
  installMockFetch();
  const user = userEvent.setup();
  render(<ScheduledTasksPage />);
  await waitFor(() => expect(screen.queryByText("Loading tasks")).toBeNull());
  await user.click(await screen.findByRole("button", { name: "New task" }));
  const dialog = await screen.findByRole("dialog", { name: "New scheduled task" });
  const name = within(dialog).getByRole("textbox", { name: "Name" });
  const schedule = within(dialog).getByRole("button", { name: "Schedule" });
  expect(name).toHaveFocus();
  return { user, dialog, name, schedule };
}

it("UX-633: opens Schedule on the first pointer click from blank focused Name without pointer-down shift", async () => {
  const { dialog, name, schedule } = await openBlankNewTask();
  const nameField = name.closest(".field") as HTMLElement;
  expect(nameField.querySelector(".field-error-placeholder")).toHaveAttribute("aria-hidden", "true");
  expect(within(dialog).queryByText("Give the task a name.")).toBeNull();

  // Simulate pointer press -> mousedown -> Name blur before pointerup/click.
  fireEvent.pointerDown(schedule);
  fireEvent.mouseDown(schedule);
  fireEvent.blur(name);

  // While the pointer is held down, validation stays deferred so wrapping cannot shift Schedule.
  expect(within(dialog).queryByText("Give the task a name.")).toBeNull();
  expect(name).not.toHaveAttribute("aria-invalid");
  expect(nameField.querySelector(".field-error-placeholder")).not.toBeNull();

  fireEvent.pointerUp(schedule);
  fireEvent.mouseUp(schedule);
  fireEvent.click(schedule);

  expect(schedule).toHaveAttribute("aria-expanded", "true");
  const listbox = screen.getByRole("listbox", { name: "Schedule" });
  expect(listbox).toBeVisible();
  expect(within(listbox).getAllByRole("option").map((option) => option.textContent)).toEqual([
    "Every few minutes", "At a time", "From a webhook", "After another thread",
  ]);
  const alert = within(dialog).getByRole("alert");
  expect(alert).toHaveTextContent("Give the task a name.");
  expect(name).toHaveAttribute("aria-invalid", "true");
  expect(name).toHaveAccessibleDescription("Give the task a name.");
  expect(nameField.querySelector(".field-error-placeholder")).toBeNull();
});

it("UX-633: opens Schedule on the first userEvent click from blank focused Name and preserves the error", async () => {
  const { user, dialog, name, schedule } = await openBlankNewTask();
  await user.click(schedule);
  expect(schedule).toHaveAttribute("aria-expanded", "true");
  expect(screen.getByRole("listbox", { name: "Schedule" })).toBeVisible();
  expect(within(dialog).getByRole("alert")).toHaveTextContent("Give the task a name.");
  expect(name).toHaveAttribute("aria-invalid", "true");
  expect(name).toHaveAccessibleDescription("Give the task a name.");
});

it("UX-633: commits deferred Name validation if a pointer press is released without clicking Schedule", async () => {
  const { dialog, name, schedule } = await openBlankNewTask();
  fireEvent.pointerDown(schedule);
  fireEvent.mouseDown(schedule);
  fireEvent.blur(name);
  expect(within(dialog).queryByText("Give the task a name.")).toBeNull();

  fireEvent.mouseUp(document.body);
  await waitFor(() => expect(within(dialog).getByRole("alert")).toHaveTextContent("Give the task a name."));
  expect(name).toHaveAttribute("aria-invalid", "true");
  expect(screen.queryByRole("listbox")).toBeNull();
});

it("UX-633: opens Schedule cleanly when blank Name was previously blurred or when Name is filled", async () => {
  const first = await openBlankNewTask();
  await first.user.tab();
  expect(within(first.dialog).getByRole("alert")).toHaveTextContent("Give the task a name.");
  expect(first.name).toHaveAttribute("aria-invalid", "true");
  await first.user.click(first.schedule);
  expect(first.schedule).toHaveAttribute("aria-expanded", "true");
  expect(screen.getByRole("listbox", { name: "Schedule" })).toBeVisible();
  expect(within(first.dialog).getByRole("alert")).toHaveTextContent("Give the task a name.");

  await first.user.click(within(first.dialog).getByRole("button", { name: "Cancel" }));
  await first.user.click(await screen.findByRole("button", { name: "New task" }));
  const reopened = await screen.findByRole("dialog", { name: "New scheduled task" });
  const filledName = within(reopened).getByRole("textbox", { name: "Name" });
  const filledSchedule = within(reopened).getByRole("button", { name: "Schedule" });
  await first.user.type(filledName, "Nightly audit");
  await first.user.click(filledSchedule);
  expect(filledSchedule).toHaveAttribute("aria-expanded", "true");
  expect(screen.getByRole("listbox", { name: "Schedule" })).toBeVisible();
  expect(within(reopened).queryByText("Give the task a name.")).toBeNull();
  expect(filledName).not.toHaveAttribute("aria-invalid");
  expect((filledName.closest(".field") as HTMLElement).querySelector(".field-error-placeholder")).not.toBeNull();
});

it("UX-633: never traps Tab validation after a secondary-button contextmenu press inside the dialog", async () => {
  const { user, dialog, name } = await openBlankNewTask();
  fireEvent.pointerDown(name, { button: 2 });
  fireEvent.mouseDown(name, { button: 2 });
  fireEvent.contextMenu(name);
  await user.tab();
  expect(within(dialog).getByRole("alert")).toHaveTextContent("Give the task a name.");
  expect(name).toHaveAttribute("aria-invalid", "true");
  expect(name).toHaveAccessibleDescription("Give the task a name.");
});
