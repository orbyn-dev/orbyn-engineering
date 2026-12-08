import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { createProfilesMock, profileFixtures } from "../../../../mock/profiles";
import { installMockFetch } from "../../../test-support";
import { wireWrites } from "../../../wire.test-support";
import type { FlowCard } from "../../../generated/FlowCard";
import { useUi } from "../../../product/state/ui";
import { setProfilesApi } from "../../profiles";
import { StartCrewDialog } from "./StartCrewDialog";
import type { CrewBriefBlock, CrewBriefProject } from "./model";

const project: CrewBriefProject = { id: "p-app", name: "Orbyn" };
const block = (over: Partial<CrewBriefBlock> = {}): CrewBriefBlock => ({
  command: "npm test", exitCode: 1, thread: "th", terminal: "main", block: "b1", lineCount: 3, ...over,
});
const goal = "Fix npm test, which exited 1";
const brief = "npm test exited with code 1 in Orbyn. Find the cause, fix it, and show that the command passes.";
const card: FlowCard = {
  id: "task-card-1", name: "Fix npm test", kind: "implement", owner: "Lead", state: "briefed",
  updated_at: "2026-11-22T00:00:00Z", could_not_start: false, can_cancel: true, can_rerun: false, can_reassign: true,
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

  it("leaves the line count off when it is unknown", () => {
    mount({ lineCount: null });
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

  it("sends the chosen profile and its seen_revision from the Profile menu", async () => {
    setProfilesApi(createProfilesMock());
    const user = userEvent.setup();
    mount();
    const trigger = await screen.findByLabelText("Profile");
    expect(trigger).toHaveTextContent("No profile");
    await user.click(trigger);
    const menu = await screen.findByRole("menu", { name: "Profiles" });
    await user.click(within(menu).getByRole("menuitem", { name: "Night shift" }));
    expect(trigger).toHaveTextContent("Night shift");
    await request(user);
    expect(wireWrites()[0]?.body).toMatchObject({
      profile: "01j0000000000000000000a001",
      seen_revision: 3,
    });
    expect(wireWrites()[0]?.body).not.toHaveProperty("ack_grants");
  });

  it("sorts built-in profiles before saved ones, disables non-startable profiles with reason/title, and clears with No profile", async () => {
    const all = profileFixtures();
    const savedFirst = [...all.filter((one) => !one.builtin), ...all.filter((one) => one.builtin)];
    setProfilesApi(createProfilesMock({ profiles: savedFirst, defaultProfileId: "builtin:fast" }));
    const user = userEvent.setup();
    mount();
    const trigger = await screen.findByRole("button", { name: "Profile: Fast" });
    await user.click(trigger);
    const menu = await screen.findByRole("menu", { name: "Profiles" });
    const items = within(menu).getAllByRole("menuitem");
    expect(items.map((item) => item.dataset.label)).toEqual([
      "No profile",
      "Careful",
      "Fast",
      "Cheap",
      "Night shift",
      "Codex builder",
      "Hands off",
    ]);
    expect(within(menu).getByRole("menuitem", { name: "Fast" })).toHaveAttribute("aria-current", "true");

    const disabled = within(menu).getByRole("menuitem", { name: "Codex builder" });
    expect(disabled).toBeDisabled();
    expect(disabled).toHaveAttribute("title", "Codex is not installed. Edit the profile to pick another engine.");
    expect(within(disabled).getByText("Codex is not installed.")).toBeVisible();
    await user.click(disabled);
    expect(trigger).toHaveTextContent("Fast");

    await user.click(within(menu).getByRole("menuitem", { name: "No profile" }));
    expect(trigger).toHaveTextContent("No profile");
    await request(user);
    expect(wireWrites()[0]?.body).not.toHaveProperty("profile");
    expect(wireWrites()[0]?.body).not.toHaveProperty("seen_revision");
  });

  it("pre-selects a startable default_profile_id and sends it with seen_revision", async () => {
    setProfilesApi(createProfilesMock({ defaultProfileId: "builtin:fast" }));
    const user = userEvent.setup();
    mount();
    expect(await screen.findByRole("button", { name: "Profile: Fast" })).toBeVisible();
    await request(user);
    expect(wireWrites()[0]?.body).toMatchObject({ profile: "builtin:fast", seen_revision: 1 });
  });

  it("skips a non-startable default_profile_id back to No profile", async () => {
    setProfilesApi(createProfilesMock({ defaultProfileId: "01j0000000000000000000a002" }));
    const user = userEvent.setup();
    mount();
    const trigger = await screen.findByLabelText("Profile");
    await user.click(trigger);
    expect(await screen.findByRole("menuitem", { name: "Codex builder" })).toBeDisabled();
    await user.keyboard("{Escape}");
    expect(trigger).toHaveTextContent("No profile");
    await request(user);
    expect(wireWrites()[0]?.body).not.toHaveProperty("profile");
  });

  it("hides the Profile row when the service does not offer profiles", () => {
    mount();
    expect(screen.queryByLabelText("Profile")).toBeNull();
    expect(screen.queryByRole("menu", { name: "Profiles" })).toBeNull();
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
    expect(window.location.hash).toBe("#/crew/activity?task=task-mock-1");
  });

  it("shows the same toast and link when the answer carries a card", async () => {
    mock.crewBrief.setAnswer({ task_id: "task-card-1", card });
    const user = userEvent.setup();
    mount();
    await request(user);
    expect(useUi.getState().toasts).toHaveLength(1);
    expect(useUi.getState().toasts[0]?.text).toBe("Crew started.");
    useUi.getState().toasts[0]?.action?.run();
    expect(window.location.hash).toBe("#/crew/activity?task=task-card-1");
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
    [404, "crew_off", "No route.", "Crew Preview is off. Turn it on in Settings › Crew to start a crew."],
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

  it("asks to confirm grant-raising profiles, writes nothing on Cancel, asks again next time, and sends ack_grants on confirm", async () => {
    setProfilesApi(createProfilesMock());
    const user = userEvent.setup();
    mount();
    const trigger = await screen.findByLabelText("Profile");
    await user.click(trigger);
    await user.click(within(await screen.findByRole("menu", { name: "Profiles" })).getByRole("menuitem", { name: "Hands off" }));

    await user.click(screen.getByRole("button", { name: "Start crew" }));
    const confirm = await screen.findByRole("dialog", { name: "Start with Hands off?" });
    expect(within(confirm).getByText("This profile grants:")).toBeVisible();
    expect(within(confirm).getByText("Full access: runs any command without asking.")).toBeVisible();
    expect(within(confirm).getByText("Autopilot Full: merges when checks pass.")).toBeVisible();
    expect(within(confirm).getByText("You are asked again the next time you apply it.")).toBeVisible();
    expect(within(confirm).getByRole("button", { name: "Cancel" })).toHaveFocus();
    expect(wireWrites()).toEqual([]);

    await user.click(within(confirm).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Start with Hands off?" })).toBeNull());
    expect(wireWrites()).toEqual([]);

    await user.click(screen.getByRole("button", { name: "Start crew" }));
    const again = await screen.findByRole("dialog", { name: "Start with Hands off?" });
    await user.click(within(again).getByRole("button", { name: "Start crew" }));
    await waitFor(() => expect(wireWrites()).toHaveLength(1));
    expect(wireWrites()[0]?.body).toMatchObject({
      profile: "01j0000000000000000000a003",
      seen_revision: 1,
      ack_grants: ["full_access", "autopilot_full"],
    });
  });

  it("opens the grant confirm dialog on defensive 409 confirm_required fallback and retries with ack_grants", async () => {
    setProfilesApi(createProfilesMock());
    mock.fail("/api/crew/tasks", 1, 409, "confirm_required", "Confirm what this profile grants.", "POST", { grants: ["full_access"] });
    const user = userEvent.setup();
    mount();
    const trigger = await screen.findByLabelText("Profile");
    await user.click(trigger);
    await user.click(within(await screen.findByRole("menu", { name: "Profiles" })).getByRole("menuitem", { name: "Careful" }));

    await user.click(screen.getByRole("button", { name: "Start crew" }));
    const confirm = await screen.findByRole("dialog", { name: "Start with Careful?" });
    expect(within(confirm).getByText("Full access: runs any command without asking.")).toBeVisible();
    expect(within(confirm).queryByText(/Autopilot Full/)).toBeNull();

    await user.click(within(confirm).getByRole("button", { name: "Start crew" }));
    await waitFor(() => expect(wireWrites()).toHaveLength(2));
    expect(wireWrites()[1]?.body).toMatchObject({
      profile: "builtin:careful",
      seen_revision: 1,
      ack_grants: ["full_access"],
    });
  });

  it("reloads profiles and clears selection on 409 revision_conflict", async () => {
    const profiles = createProfilesMock();
    const origList = profiles.list;
    let reloaded = false;
    profiles.list = async (signal) => {
      const res = await origList(signal);
      if (res?.profiles.some((p) => p.id === "01j0000000000000000000a001" && p.revision === 4)) {
        reloaded = true;
      }
      return res;
    };
    setProfilesApi(profiles);
    mock.fail("/api/crew/tasks", 1, 409, "revision_conflict", "This profile changed.", "POST");
    const user = userEvent.setup();
    mount();
    const trigger = await screen.findByLabelText("Profile");
    await user.click(trigger);
    await user.click(within(await screen.findByRole("menu", { name: "Profiles" })).getByRole("menuitem", { name: "Night shift" }));
    profiles.touch("01j0000000000000000000a001");

    await user.click(screen.getByRole("button", { name: "Start crew" }));
    expect(await screen.findByText("That profile changed. Pick it again before starting.")).toBeVisible();
    expect(trigger).toHaveTextContent("No profile");
    await waitFor(() => expect(reloaded).toBe(true));

    await user.click(trigger);
    await user.click(within(await screen.findByRole("menu", { name: "Profiles" })).getByRole("menuitem", { name: "Night shift" }));
    await user.click(screen.getByRole("button", { name: "Start crew" }));
    await waitFor(() => expect(wireWrites()).toHaveLength(2));
    expect(wireWrites()[1]?.body).toMatchObject({
      profile: "01j0000000000000000000a001",
      seen_revision: 4,
    });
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

  it("styles the Profile trigger button like a dialog-field box", () => {
    const css = readFileSync(join(process.cwd(), "src/features/crew/brief/brief.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
    const rule = /button\.dialog-field\.start-crew-profile-trigger\s*\{([^}]*)\}/.exec(css)?.[1] ?? "";
    expect(rule).toMatch(/(?:^|;|\s)height:\s*36px\s*;/);
    expect(rule).toMatch(/(?:^|;|\s)border:\s*1px solid var\(--color-borderStrong\)\s*;/);
    expect(rule).toMatch(/(?:^|;|\s)border-radius:\s*var\(--radius-10\)\s*;/);
    expect(rule).toMatch(/(?:^|;|\s)background:\s*var\(--color-background\)\s*;/);
    expect(css).toMatch(/\.start-crew-profile-trigger:focus-visible\s*\{[^}]*outline:\s*2px solid var\(--color-focus\)/);
    expect(css).toMatch(/\.start-crew-profile-trigger:disabled\s*\{[^}]*opacity:\s*0\.55/);
  });
});
