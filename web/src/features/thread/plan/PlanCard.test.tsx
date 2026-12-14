import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import { installMockFetch } from "../../../test-support";
import { useUi } from "../../../product/state/ui";
import { Toasts } from "../../../product/ui/Toasts";
import { wireWrites } from "../../../wire.test-support";
import { PlanCard } from "./PlanCard";
import { TimelineThread } from "../timeline/timelineThread";

const plan = `# Test plan

Add a guard to the redirect handler and cover it with a focused test.
`;

const longPlan = `# Long plan\n\n${Array.from({ length: 24 }, (_, at) => `Step ${at + 1}: check the redirect and its fallback.`).join("\n")}`;

beforeEach(() => {
  useUi.setState({ toasts: [] });
});

/** The mock service, answering the plan save the way the service does for a new or replaced file. */
function installSaveMock(failure?: { message: string }) {
  const mock = installMockFetch();
  const base = globalThis.fetch;
  let fail = failure !== undefined;
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string, init?: RequestInit) => {
      if (String(input) !== "/api/threads/th/files/content" || init?.method !== "PUT") return base(input, init);
      if (fail) {
        fail = false;
        return new Response(JSON.stringify({ code: "read_only", message: failure!.message }), { status: 500 });
      }
      return new Response(
        JSON.stringify({ path: "docs/saved.md", content: "", revision: "r2", size: 0, binary: false, truncated: false }),
        { status: 200 },
      );
    }),
  );
  return mock;
}

const openActions = async () => {
  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: "Plan actions" }));
  return user;
};

it("shows the plan's title and body without offering to expand a short plan", () => {
  render(<PlanCard text={plan} />);
  expect(screen.getByRole("region", { name: "Proposed plan" })).toBeInTheDocument();
  expect(screen.getByText("Test plan")).toBeInTheDocument();
  expect(screen.getByText(/Add a guard to the redirect handler/)).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Expand plan" })).toBeNull();
});

it("opens a long plan from its clipped state and closes it again", async () => {
  const user = userEvent.setup();
  render(<PlanCard text={longPlan} />);
  const expand = screen.getByRole("button", { name: "Expand plan" });
  await user.click(expand);
  expect(screen.getByRole("button", { name: "Collapse plan" })).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Collapse plan" }));
  expect(screen.getByRole("button", { name: "Expand plan" })).toBeInTheDocument();
});

it("copies the whole plan and says so", async () => {
  installMockFetch();
  render(
    <>
      <PlanCard text={plan} />
      <Toasts />
    </>,
  );
  const user = await openActions();
  await user.click(await screen.findByRole("menuitem", { name: "Copy plan" }));
  expect(await screen.findByText("Copied plan")).toBeVisible();
});

it("downloads the plan as a named markdown file", async () => {
  const user = userEvent.setup();
  const create = vi.spyOn(URL, "createObjectURL").mockReturnValue("blob:plan");
  const revoke = vi.spyOn(URL, "revokeObjectURL").mockImplementation(() => undefined);
  const click = vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => undefined);
  render(<PlanCard text={plan} />);
  await openActions();
  await user.click(await screen.findByRole("menuitem", { name: "Download as markdown" }));
  expect(create).toHaveBeenCalledOnce();
  const anchor = click.mock.instances[0] as HTMLAnchorElement;
  expect(anchor.download).toBe("test-plan.md");
  expect(anchor.href).toBe("blob:plan");
  expect(revoke).toHaveBeenCalledWith("blob:plan");
  create.mockRestore();
  revoke.mockRestore();
  click.mockRestore();
});

it("offers no save outside a thread and names an untitled plan", async () => {
  render(<PlanCard text="Just a loose idea." />);
  expect(screen.getByText("Proposed plan")).toBeInTheDocument();
  await openActions();
  expect(await screen.findByRole("menu", { name: "Plan actions" })).toBeInTheDocument();
  expect(screen.queryByRole("menuitem", { name: "Save to workspace" })).toBeNull();
});

it("saves the plan at the edited path and confirms it", async () => {
  installSaveMock();
  const user = userEvent.setup();
  render(
    <TimelineThread value="th">
      <PlanCard text={plan} />
      <Toasts />
    </TimelineThread>,
  );
  await openActions();
  await user.click(await screen.findByRole("menuitem", { name: "Save to workspace" }));
  const dialog = await screen.findByRole("dialog", { name: "Save plan to workspace" });
  const path = within(dialog).getByLabelText("Path");
  expect(path).toHaveValue("test-plan.md");
  await user.clear(path);
  await user.type(path, "docs/test-plan.md");
  await user.click(within(dialog).getByRole("button", { name: "Save" }));
  expect(await screen.findByText("Saved docs/test-plan.md")).toBeVisible();
  await waitFor(() => expect(screen.queryByRole("dialog", { name: "Save plan to workspace" })).toBeNull());
  expect(wireWrites()).toEqual([
    {
      method: "PUT",
      path: "/api/threads/th/files/content",
      body: { path: "docs/test-plan.md", content: plan, base_revision: null },
    },
  ]);
});

it("keeps a save failure in the dialog with the error and what was typed", async () => {
  installSaveMock({ message: "The file is read-only." });
  const user = userEvent.setup();
  render(
    <TimelineThread value="th">
      <PlanCard text={plan} />
    </TimelineThread>,
  );
  await openActions();
  await user.click(await screen.findByRole("menuitem", { name: "Save to workspace" }));
  const dialog = await screen.findByRole("dialog", { name: "Save plan to workspace" });
  const path = within(dialog).getByLabelText("Path");
  await user.clear(path);
  await user.type(path, "docs/owned.md");
  await user.click(within(dialog).getByRole("button", { name: "Save" }));
  expect(await within(dialog).findByRole("alert")).toHaveTextContent("Couldn't save the plan. The file is read-only.");
  expect(path).toHaveValue("docs/owned.md");
  expect(within(dialog).getByRole("button", { name: "Save" })).toBeEnabled();
});

it("refuses to save a blank path and cancels without sending anything", async () => {
  installSaveMock();
  const user = userEvent.setup();
  render(
    <TimelineThread value="th">
      <PlanCard text={plan} />
    </TimelineThread>,
  );
  await openActions();
  await user.click(await screen.findByRole("menuitem", { name: "Save to workspace" }));
  const dialog = await screen.findByRole("dialog", { name: "Save plan to workspace" });
  const path = within(dialog).getByLabelText("Path");
  await user.clear(path);
  expect(within(dialog).getByRole("button", { name: "Save" })).toBeDisabled();
  await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
  expect(screen.queryByRole("dialog", { name: "Save plan to workspace" })).toBeNull();
  expect(wireWrites()).toEqual([]);
});
