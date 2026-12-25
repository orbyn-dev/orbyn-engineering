import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createLibraryMock, libraryFixtures } from "../../../mock/library";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { auditA11y } from "../crew/shared/a11yAudit.test-support";
import { LibraryPanel } from "./LibraryPanel";
import { setLibraryApi } from "./api";
import type { WorkflowEntry } from "./contract";

const typed = (_thread: string, _text: string) => true;

beforeEach(() => {
  useWorkspace.setState({ threads: { t1: { id: "t1", project_id: "p1" } as never } });
  useUi.getState().setDraft("t1", "");
});

afterEach(() => {
  setLibraryApi(null);
  vi.restoreAllMocks();
});

async function mount(mock = createLibraryMock()) {
  setLibraryApi(mock);
  const user = userEvent.setup();
  const rendered = render(<LibraryPanel threadId="t1" typeIntoTerminal={typed} />);
  await screen.findByRole("tablist", { name: "Library" });
  return { user, mock, ...rendered };
}

async function openPersonalItem(user: ReturnType<typeof userEvent.setup>, name: string) {
  await user.click(await screen.findByRole("tab", { name: /^Personal/ }));
  await user.click(await screen.findByRole("button", { name: new RegExp(`^${name}`) }));
}

describe("workflow-env-apply", () => {
  it("applies a stored env set to a terminal, showing present and missing key names without leaking secret values", async () => {
    const mock = createLibraryMock();
    mock.vault.set("01je0000000000000000000001/API_BASE", "https://secret-api.internal/v1");
    const apply = vi.spyOn(mock, "applyEnvSet");
    const { user, container } = await mount(mock);

    await openPersonalItem(user, "work-laptop");
    const trigger = screen.getByRole("button", { name: "Apply to a terminal…" });
    expect(trigger).toBeEnabled();
    await user.click(trigger);

    const dialog = await screen.findByRole("dialog", { name: "Apply “work-laptop” to a terminal" });
    expect(within(dialog).getByTestId("apply-present-keys")).toHaveTextContent("1 of 2 will be set: API_BASE");
    expect(within(dialog).getByTestId("apply-missing-keys")).toHaveTextContent("1 variable has no value here: API_TOKEN. It will not be set.");
    expect(dialog.textContent).not.toContain("secret-api.internal");
    expect(auditA11y(container)).toEqual([]);

    await user.dblClick(within(dialog).getByRole("button", { name: "Apply" }));
    await waitFor(() => expect(apply).toHaveBeenCalledTimes(1));
    expect(apply).toHaveBeenCalledWith("01je0000000000000000000001", { thread_id: "t1" });
    expect(await within(dialog).findByRole("status")).toHaveTextContent("Started a terminal with these variables. Their values are masked in its output.");
    expect(mock.writes).toEqual(["env_set.apply:01je0000000000000000000001:thread=t1"]);
    expect(document.body.textContent).not.toContain("secret-api.internal");
  });

  it("shows an accessible alert and keeps the dialog open when applying an env set fails", async () => {
    const mock = createLibraryMock();
    mock.vault.set("01je0000000000000000000001/API_BASE", "https://secret-api.internal/v1");
    const { user } = await mount(mock);

    await openPersonalItem(user, "work-laptop");
    await user.click(screen.getByRole("button", { name: "Apply to a terminal…" }));
    const dialog = await screen.findByRole("dialog", { name: "Apply “work-laptop” to a terminal" });
    mock.failNext("folder_untrusted");

    await user.click(within(dialog).getByRole("button", { name: "Apply" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent(/folder is not trusted yet/);
    expect(within(dialog).getByRole("button", { name: "Apply" })).toBeEnabled();
  });

  it("disables Apply to a terminal when no variable has a saved value", async () => {
    const fixtures = libraryFixtures();
    fixtures.envSets[0]!.keys = [{ name: "API_TOKEN", present: false }];
    const { user } = await mount(createLibraryMock({ fixtures }));

    await openPersonalItem(user, "work-laptop");
    const trigger = screen.getByRole("button", { name: "Apply to a terminal…" });
    expect(trigger).toBeDisabled();
    expect(trigger).toHaveAttribute("title", "Add at least one value before applying to a terminal.");
  });

  it("shows attached env sets and key names on WorkflowPage and allows per-run env set selection in UseDialog without modifying the workflow", async () => {
    const fixtures = libraryFixtures();
    fixtures.workflows[0]!.params = [];
    fixtures.workflows[0]!.command = "npm test";
    fixtures.workflows[0]!.env_set_ids = [];
    const mock = createLibraryMock({ fixtures });
    mock.vault.set("01je0000000000000000000001/API_BASE", "https://secret-api.internal/v1");
    const runSpy = vi.spyOn(mock, "runWorkflow");
    const { user } = await mount(mock);

    await openPersonalItem(user, "Test one package");
    await user.click(screen.getByRole("button", { name: "Run…" }));
    const dialog = await screen.findByRole("dialog", { name: "Run “Test one package”" });
    await waitFor(() => expect(within(dialog).getByTestId("rendered")).toHaveTextContent("npm test"));

    const checkbox = within(dialog).getByRole("switch", { name: /work-laptop/ });
    expect(checkbox).not.toBeChecked();
    await user.click(checkbox);

    const summary = within(dialog).getByLabelText("Selected environment keys");
    expect(summary).toHaveTextContent("Will set 1 variable: API_BASE.");
    expect(summary).toHaveTextContent("1 variable has no value here: API_TOKEN.");
    expect(dialog.textContent).not.toContain("secret-api.internal");

    await user.click(within(dialog).getByRole("button", { name: "Run" }));
    const confirm = await screen.findByRole("dialog", { name: "Run “Test one package”?" });
    expect(within(confirm).getByText("work-laptop")).toBeVisible();
    expect(within(confirm).getByText("API_BASE")).toBeVisible();
    expect(within(confirm).getByText("API_TOKEN")).toBeVisible();
    await user.click(within(confirm).getByRole("button", { name: "Run anyway" }));

    await waitFor(() => expect(runSpy).toHaveBeenLastCalledWith("01jw0000000000000000000001", {}, { thread_id: "t1" }, ["env_values"], ["01je0000000000000000000001"]));
    expect(await within(dialog).findByText(/Started in a terminal/)).toBeVisible();

    const saved = (await mock.workflows()).find((one) => one.id === "01jw0000000000000000000001")!;
    expect(saved.env_set_ids).toEqual([]);
  });

  it("shows attached env set keys on WorkflowPage and inside ItemForm configuration without secret values", async () => {
    const fixtures = libraryFixtures();
    fixtures.workflows[0]!.env_set_ids = ["01je0000000000000000000001"];
    const mock = createLibraryMock({ fixtures });
    mock.vault.set("01je0000000000000000000001/API_BASE", "https://secret-api.internal/v1");
    const { user } = await mount(mock);

    await openPersonalItem(user, "Test one package");
    const preview = screen.getByRole("list", { name: "Applied environment sets" });
    expect(preview).toHaveTextContent("work-laptop: API_BASE, API_TOKEN (not set)");
    expect(document.body.textContent).not.toContain("secret-api.internal");

    await user.click(screen.getByRole("button", { name: "Edit" }));
    const dialog = await screen.findByRole("dialog", { name: "Edit workflow" });
    expect(within(dialog).getByRole("switch", { name: /work-laptop \(API_BASE, API_TOKEN\)/ })).toBeChecked();
  });
});

describe("workflow-readonly", () => {
  it("renders a built-in or managed workflow read-only with disabled Edit/Delete, clear reason, and Duplicate to edit", async () => {
    const fixtures = libraryFixtures();
    const managed: WorkflowEntry = {
      ...fixtures.workflows[0]!,
      managed: true,
      read_only_reason: "Managed by workspace policy. Duplicate to Personal to customize it.",
    };
    fixtures.workflows[0] = managed;
    const mock = createLibraryMock({ fixtures });
    const updateSpy = vi.spyOn(mock, "updateWorkflow");
    const deleteSpy = vi.spyOn(mock, "deleteWorkflow");
    const { user, container } = await mount(mock);

    await openPersonalItem(user, "Test one package");
    expect(screen.getByText("Read-only")).toBeVisible();
    expect(screen.getByText("Managed by workspace policy. Duplicate to Personal to customize it.")).toBeVisible();

    const edit = screen.getByRole("button", { name: "Edit" });
    const remove = screen.getByRole("button", { name: "Delete" });
    expect(edit).toBeDisabled();
    expect(remove).toBeDisabled();
    expect(edit).toHaveAttribute("title", "Managed by workspace policy. Duplicate to Personal to customize it.");
    expect(remove).toHaveAttribute("title", "Managed by workspace policy. Duplicate to Personal to customize it.");
    expect(screen.getByRole("button", { name: "Run…" })).toBeEnabled();
    expect(auditA11y(container)).toEqual([]);

    await user.click(screen.getByRole("button", { name: "Duplicate to edit" }));
    await waitFor(() => expect(mock.writes).toEqual(["workflow.create:Test one package (copy)"]));
    expect(await screen.findByRole("status")).toHaveTextContent("Duplicated Test one package (copy) to Personal. You can edit it now.");
    expect(screen.getByRole("button", { name: "Edit" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Delete" })).toBeEnabled();
    expect(updateSpy).not.toHaveBeenCalled();
    expect(deleteSpy).not.toHaveBeenCalled();
  });

  it("renders a UseDialog render failure once as an alert instead of duplicating it in field-hint", async () => {
    const fixtures = libraryFixtures();
    fixtures.workflows[0]!.params = [];
    const mock = createLibraryMock({ fixtures });
    vi.spyOn(mock, "renderWorkflow").mockRejectedValue(new Error("Render preview failed."));
    const { user } = await mount(mock);

    await openPersonalItem(user, "Test one package");
    await user.click(screen.getByRole("button", { name: "Run…" }));
    const dialog = await screen.findByRole("dialog");
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Couldn’t build the text.");
    expect(within(dialog).getAllByText("Couldn’t build the text.")).toHaveLength(1);
  });
});
