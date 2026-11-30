import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { createProfilesMock } from "../../../../mock/profiles";
import { installMockFetch } from "../../../test-support";
import { wireWrites } from "../../../wire.test-support";
import type { FlowCard } from "../../../generated/FlowCard";
import { useUi } from "../../../product/state/ui";
import { setProfilesApi } from "../../profiles";
import { StartCrewDialog } from "./StartCrewDialog";
import type { CrewBriefBlock, CrewBriefProject } from "./model";

const project: CrewBriefProject = { id: "p-app", name: "Orbyn" };
const block = (over: Partial<CrewBriefBlock> = {}): CrewBriefBlock => ({
  command: "npm test", exitCode: 1, thread: "th", terminal: "main", block: "b1", lineCount: 3, failingTest: null, ...over,
});
const goal = "Fix npm test, which exited 1";
const brief = "npm test exited with code 1 in Orbyn. Find the cause, fix it, and show that the command passes.";
const card: FlowCard = {
  id: "task-card-1", name: "Fix npm test", kind: "implement", owner: "Lead", state: "briefed",
  updated_at: "2026-11-22T00:00:00Z", could_not_start: false, can_cancel: true, can_rerun: false,
};

let mock: MockApi;
const mount = (over: Partial<CrewBriefBlock> = {}) => {
  const onClose = vi.fn();
  render(<StartCrewDialog project={project} block={block(over)} onClose={onClose} />);
  return onClose;
};
const request = async (user: ReturnType<typeof userEvent.setup>) => {
  await user.click(screen.getByRole("button", { name: "Start crew" }));
  await waitFor(() => expect(wireWrites()).toHaveLength(1));
  return wireWrites()[0];
};

beforeEach(() => {
  setProfilesApi(null);
  mock = installMockFetch();
  useUi.setState({ toasts: [] });
  window.location.hash = "";
});
afterEach(() => {
  setProfilesApi(null);
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

describe("the Start a crew dialog", () => {
  it("prefills the goal and brief from the failed command and names the evidence", () => {
    mount();
    expect(screen.getByRole("heading", { name: "Start a crew" })).toBeVisible();
    expect(screen.getByLabelText("Goal")).toHaveValue(goal);
    expect(screen.getByLabelText("Brief")).toHaveValue(brief);
    expect(screen.getByText("Terminal output · npm test · exit 1 · 3 lines")).toBeVisible();
    expect(screen.getByText("Secrets are hidden before this is sent.")).toBeVisible();
    expect(screen.getByText(/Workers run as you, with your machine's permissions\./)).toBeVisible();
    expect(screen.getByText("Preview")).toBeVisible();
    expect(wireWrites()).toEqual([]);
    expect(screen.getByRole("button", { name: "Cancel" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Start crew" })).toBeEnabled();
  });

  it("uses the block's failing test name in the goal, and leaves the line count off when it is unknown", () => {
    mount({ failingTest: "auth redirect > returns to the page after sign-in", lineCount: null });
    expect(screen.getByLabelText("Goal")).toHaveValue("Fix auth redirect > returns to the page after sign-in, which exited 1");
    expect(screen.getByLabelText("Brief")).toHaveValue(brief);
    expect(screen.getByText("Terminal output · npm test · exit 1")).toBeVisible();
  });

  it("collapses whitespace and cuts a long goal at a word boundary under 200 characters", () => {
    const command = ["npm", "\ttest", "\n", ...Array.from({ length: 80 }, (_, at) => `word${at}`)].join(" ");
    mount({ command });
    const value = (screen.getByLabelText("Goal") as HTMLInputElement).value;
    expect(value.length).toBeLessThanOrEqual(200);
    expect(value).toMatch(/^Fix npm test /);
    expect(value).toMatch(/, which exited 1$/);
    expect(value).not.toContain("word79");
    expect((screen.getByLabelText("Brief") as HTMLTextAreaElement).value).not.toContain("\n");
  });

  it("sends project, goal, brief and evidence ids only, with no profile when none was chosen", async () => {
    const user = userEvent.setup();
    mount();
    await request(user);
    expect(wireWrites()[0]).toEqual({
      method: "POST",
      path: "/api/crew/tasks",
      body: {
        project: "p-app",
        goal,
        brief,
        evidence: { kind: "terminal_block", thread: "th", terminal: "main", block: "b1" },
      },
    });
    expect(wireWrites()[0]?.body).not.toHaveProperty("profile");
    expect(mock.crewBrief.lastBody).toMatchObject({ project: "p-app", goal, brief });
  });

  it("sends no evidence when the chip is removed", async () => {
    const user = userEvent.setup();
    mount();
    await user.click(screen.getByRole("button", { name: "Remove terminal output" }));
    expect(screen.queryByText(/Terminal output/)).toBeNull();
    await request(user);
    expect(wireWrites()[0]?.body).not.toHaveProperty("evidence");
  });

  it("sends the chosen profile", async () => {
    setProfilesApi(createProfilesMock());
    const user = userEvent.setup();
    mount();
    await screen.findByRole("option", { name: "Night shift" });
    await user.selectOptions(screen.getByLabelText("Profile"), "01j0000000000000000000a001");
    await request(user);
    expect(wireWrites()[0]?.body).toMatchObject({ profile: "01j0000000000000000000a001" });
  });

  it("hides the Profile row when the service does not offer profiles", () => {
    mount();
    expect(screen.queryByLabelText("Profile")).toBeNull();
    expect(screen.queryByRole("option", { name: "No profile" })).toBeNull();
  });

  it("closes and shows one toast with a board link when the task has no card", async () => {
    const user = userEvent.setup();
    const onClose = mount();
    await request(user);
    expect(onClose).toHaveBeenCalledTimes(1);
    const toasts = useUi.getState().toasts;
    expect(toasts).toHaveLength(1);
    expect(toasts[0]?.text).toBe("Crew started.");
    expect(toasts[0]?.action?.label).toBe("Open on the board");
    toasts[0]?.action?.run();
    expect(window.location.hash).toBe("#/crew/flow/task/task-mock-1");
  });

  it("shows the same toast and link when the answer carries a card", async () => {
    mock.crewBrief.setAnswer({ task_id: "task-card-1", card });
    const user = userEvent.setup();
    mount();
    await request(user);
    expect(useUi.getState().toasts).toHaveLength(1);
    expect(useUi.getState().toasts[0]?.text).toBe("Crew started.");
    useUi.getState().toasts[0]?.action?.run();
    expect(window.location.hash).toBe("#/crew/flow/task/task-card-1");
  });

  it("keeps what was typed when a start is refused", async () => {
    mock.fail("/api/crew/tasks", 1, 404, "not_found", "terminal block", "POST");
    const user = userEvent.setup();
    mount();
    await user.clear(screen.getByLabelText("Goal"));
    await user.type(screen.getByLabelText("Goal"), "Fix the flaky sign-in test");
    await user.clear(screen.getByLabelText("Brief"));
    await user.type(screen.getByLabelText("Brief"), "It fails one time in five.");
    await user.click(screen.getByRole("button", { name: "Start crew" }));
    expect(await screen.findByText("That terminal output is no longer available. Remove the attachment or run the command again.")).toBeVisible();
    expect(screen.getByLabelText("Goal")).toHaveValue("Fix the flaky sign-in test");
    expect(screen.getByLabelText("Brief")).toHaveValue("It fails one time in five.");
  });

  const failures: [number, string, string, string][] = [
    [400, "invalid_input", "The brief is 1 to 8000 characters.", "Keep the goal to one line of 200 characters or fewer, and the brief under 8,000."],
    [400, "invalid_input", "That profile is not one this app knows.", "That profile is not one this app knows."],
    [404, "not_found", "terminal block", "That terminal output is no longer available. Remove the attachment or run the command again."],
    [403, "folder_untrusted", "This folder is not trusted.", "Trust this folder before changing files in it."],
    [404, "crew_off", "No route.", "Crew Preview is off. Turn it on in Settings > Crew to start a crew."],
    [403, "policy_denied", "The crew’s turn budget is used up.", "The crew’s turn budget is used up."],
    [500, "internal", "The disk is full.", "The disk is full."],
    [500, "internal", "", "Could not start the crew. Try again."],
  ];
  it.each(failures)("maps %s %s to the approved sentence", async (status, code, message, expected) => {
    mock.fail("/api/crew/tasks", 1, status, code, message, "POST");
    const user = userEvent.setup();
    mount();
    await user.click(screen.getByRole("button", { name: "Start crew" }));
    expect(await screen.findByText(expected)).toBeVisible();
  });

  it("shows confirm_required as an inline note with no confirm button", async () => {
    mock.fail("/api/crew/tasks", 1, 409, "confirm_required", "This profile needs your confirmation.", "POST");
    const user = userEvent.setup();
    mount();
    await user.click(screen.getByRole("button", { name: "Start crew" }));
    expect(await screen.findByText("This profile allows more than your current settings. Pick another profile or No profile to start.")).toBeVisible();
    expect(screen.queryByRole("button", { name: /confirm/i })).toBeNull();
    expect(screen.getByRole("button", { name: "Start crew" })).toBeEnabled();
  });

  it("keeps Start crew disabled for five seconds after too_soon", async () => {
    vi.useFakeTimers();
    mock.fail("/api/crew/tasks", 1, 409, "too_soon", "Too soon.", "POST");
    mount();
    fireEvent.click(screen.getByRole("button", { name: "Start crew" }));
    await act(async () => { await vi.advanceTimersByTimeAsync(100); });
    expect(screen.getByText("A crew was just started in this project. Wait a few seconds and try again.")).toBeVisible();
    expect(screen.getByRole("button", { name: "Start crew" })).toBeDisabled();
    await act(async () => { await vi.advanceTimersByTimeAsync(4_000); });
    expect(screen.getByRole("button", { name: "Start crew" })).toBeDisabled();
    await act(async () => { await vi.advanceTimersByTimeAsync(1_100); });
    expect(screen.getByRole("button", { name: "Start crew" })).toBeEnabled();
  });
});
