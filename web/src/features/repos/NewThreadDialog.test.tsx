import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { createReposMock, repoFixtures } from "../../../mock/repos";
import { api, ApiFailure } from "../../api/client";
import { NewThreadDialog } from "./NewThreadDialog";
import { setReposApi } from "./api";

afterEach(() => { setReposApi(null); window.location.hash = ""; });

const open = async (mock = createReposMock(), note: string | null = null) => {
  setReposApi(mock);
  render(<NewThreadDialog projectId="p1" projectName="orbyn" start={{ engine: "claude", model: "opus", permission_mode: "auto_edits" }}
    engineControl={<button type="button">Claude Code · Opus</button>} permissionControl={<button type="button">Auto-accept edits</button>} note={note} onClose={() => {}} />);
  const dialog = await screen.findByRole("dialog", { name: /New thread in orbyn/ });
  await within(dialog).findAllByRole("checkbox");
  return { mock, dialog };
};

it("ticks the trusted repositories, dims an untrusted one, and counts the button", async () => {
  const { dialog } = await open();
  expect(within(dialog).getByRole("checkbox", { name: /orbyn-engineering/ })).toBeChecked();
  expect(within(dialog).getByRole("checkbox", { name: /orbyn-planner/ })).toBeChecked();
  const engine = within(dialog).getByRole("checkbox", { name: /orbyn-engine\b/ });
  expect(engine).not.toBeChecked();
  expect(engine).toBeDisabled();
  expect(within(dialog).getByText("Not trusted")).toBeVisible();
  expect(within(dialog).getByText(/orbyn-engine is not trusted, so it cannot be included. Trust it in Settings › Projects./)).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Start in 2 repositories" })).toBeEnabled();
});

const three = () => ["a", "b", "c"].map((id) => ({ ...repoFixtures()[0]!, id, name: id, primary: id === "a" }));

it("starts only in the ticked repositories, each from its chosen branch, with one write", async () => {
  const { mock, dialog } = await open(createReposMock({ repositories: three() }));
  const user = userEvent.setup();
  await user.click(within(dialog).getByRole("checkbox", { name: /^c/ }));
  expect(within(dialog).getByRole("button", { name: "Start in 2 repositories" })).toBeEnabled();
  await user.click(within(dialog).getByRole("button", { name: "Branch in a" }));
  await user.click(screen.getByRole("option", { name: "develop" }));
  expect(mock.writes).toEqual([]);
  await user.dblClick(within(dialog).getByRole("button", { name: "Start in 2 repositories" }));
  await waitFor(() => expect(mock.writes).toEqual(["start:a@develop,b@main"]));
  expect(window.location.hash).toMatch(/^#\/threads\//);
});

it("does not start in one repository: the service wants two or more, so the button is off and says why", async () => {
  const { mock, dialog } = await open();
  await userEvent.click(within(dialog).getByRole("checkbox", { name: /orbyn-planner/ }));
  expect(within(dialog).getByRole("button", { name: "Start in 1 repository" })).toBeDisabled();
  expect(within(dialog).getByText(/Choose two or more repositories/)).toBeVisible();
  await userEvent.click(within(dialog).getByRole("button", { name: "Start in 1 repository" }));
  expect(mock.writes).toEqual([]);
});

it("draws the Model and Permission rows the host hands in, styles First message as a dialog-field, and starts in one write", async () => {
  const { mock, dialog } = await open(createReposMock(), "Cursor does not ask before acting, so Supervised is not available here.");
  expect(within(dialog).getByText("Model")).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Claude Code · Opus" })).toBeVisible();
  expect(within(dialog).getByText("Permission")).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Auto-accept edits" })).toBeVisible();
  expect(within(dialog).getByText(/Supervised is not available here/)).toBeVisible();
  const textarea = within(dialog).getByRole("textbox", { name: "First message" });
  expect(textarea).toHaveClass("dialog-field");
  expect(within(dialog).getAllByRole("checkbox")[0]!.closest(".repos-pick-check")).not.toBeNull();
  const fieldsCss = readFileSync(join(process.cwd(), "src/product/ui/styles/fields-dialogs.css"), "utf8");
  expect(fieldsCss).toMatch(/\.dialog \.dialog-body textarea\.dialog-field\s*\{[^}]*border:\s*1px solid var\(--color-border\);[^}]*border-radius:\s*var\(--radius-10\);[^}]*background:\s*var\(--color-background\);/s);
  const draftCss = readFileSync(join(process.cwd(), "src/features/onboarding/styles/draftView.css"), "utf8");
  expect(draftCss).toMatch(/\.draft-stage \.composer \.composer-box textarea\s*\{/);
  const reposCss = readFileSync(join(process.cwd(), "src/features/repos/repos.css"), "utf8");
  expect(reposCss).toMatch(/\.repos-pick-check\s*\{[^}]*width:\s*24px;[^}]*height:\s*24px;/s);
  await userEvent.dblClick(within(dialog).getByRole("button", { name: "Start in 2 repositories" }));
  await waitFor(() => expect(mock.writes).toHaveLength(1));
  expect(mock.starts).toEqual([{ engine: "claude", model: "opus", permission_mode: "auto_edits" }]);
});

it("cannot start with nothing ticked", async () => {
  const { dialog } = await open();
  const user = userEvent.setup();
  await user.click(within(dialog).getByRole("checkbox", { name: /orbyn-engineering/ }));
  await user.click(within(dialog).getByRole("checkbox", { name: /orbyn-planner/ }));
  expect(within(dialog).getByRole("button", { name: "Start in 0 repositories" })).toBeDisabled();
});

it("stops ticking at the service's limit", async () => {
  const many = ["a", "b", "c"].map((id) => ({ ...repoFixtures()[0]!, id, name: id }));
  const { dialog } = await open(createReposMock({ repositories: many, maxPerThread: 2 }));
  expect(within(dialog).getByRole("checkbox", { name: /^b/ })).toBeChecked();
  expect(within(dialog).getByRole("checkbox", { name: /^c/ })).toBeDisabled();
  expect(within(dialog).getByText("A thread works in up to 2 repositories.")).toBeVisible();
});

it("keeps the dialog open when the service refuses", async () => {
  const mock = createReposMock();
  const { dialog } = await open(mock);
  mock.failNext("start");
  await userEvent.click(within(dialog).getByRole("button", { name: "Start in 2 repositories" }));
  expect(await within(dialog).findByRole("alert")).toHaveTextContent("The service could not do that.");
});

it("shows why a permission mode the engine does not offer was refused, and keeps the dialog open to try again", async () => {
  const mock = createReposMock({ permissionModes: { claude: ["supervised"] } });
  const { dialog } = await open(mock);
  await userEvent.click(within(dialog).getByRole("button", { name: "Start in 2 repositories" }));
  const alert = await within(dialog).findByRole("alert");
  expect(alert).toHaveTextContent("This engine does not offer that permission.");
  expect(alert).toHaveTextContent("claude does not offer the auto_edits permission mode.");
  expect(screen.getByRole("dialog", { name: /New thread in orbyn/ })).toBeVisible();
  expect(window.location.hash).not.toMatch(/^#\/threads\//);
  expect(within(dialog).getByRole("button", { name: "Start in 2 repositories" })).toBeEnabled();
});

it("never offers an untrusted repository: it cannot be ticked and is not sent", async () => {
  const { mock, dialog } = await open();
  await userEvent.click(within(dialog).getByRole("checkbox", { name: /orbyn-engine\b/ }));
  await userEvent.click(within(dialog).getByRole("button", { name: "Start in 2 repositories" }));
  await waitFor(() => expect(mock.writes).toEqual(["start:orbyn-engineering@main,orbyn-planner@feat/calendar"]));
});

it("shows the branch name only when two or more repositories are ticked", async () => {
  const { dialog } = await open();
  const user = userEvent.setup();
  const input = within(dialog).getByRole("textbox", { name: "Branch name (optional)" });
  expect(input).toBeVisible();
  expect(input).toHaveAttribute("placeholder", "Leave blank to generate one name");
  expect(within(dialog).getByText("Same branch name is cut across every chosen repository")).toBeVisible();
  await user.click(within(dialog).getByRole("checkbox", { name: /orbyn-planner/ }));
  expect(within(dialog).queryByRole("textbox", { name: /Branch name/ })).toBeNull();
});

it("sends one validated branch name for every repository, and none when it is left empty", async () => {
  const first = await open();
  await userEvent.type(within(first.dialog).getByRole("textbox", { name: "Branch name (optional)" }), " feat/login-fix ");
  await userEvent.click(within(first.dialog).getByRole("button", { name: "Start in 2 repositories" }));
  await waitFor(() => expect(first.mock.branchNames).toEqual(["feat/login-fix"]));
});

it("starts without a branch name when the field is empty", async () => {
  const { mock, dialog } = await open();
  await userEvent.click(within(dialog).getByRole("button", { name: "Start in 2 repositories" }));
  await waitFor(() => expect(mock.branchNames).toEqual([undefined]));
});

it("sends the first message it is given, trimmed, in the same start", async () => {
  const { mock, dialog } = await open();
  await userEvent.type(within(dialog).getByRole("textbox", { name: "First message" }), "  Fix the login redirect  ");
  expect(mock.writes).toEqual([]);
  await userEvent.click(within(dialog).getByRole("button", { name: "Start in 2 repositories" }));
  await waitFor(() => expect(mock.starts).toEqual([{ engine: "claude", model: "opus", permission_mode: "auto_edits", message: "Fix the login redirect" }]));
});

it("starts without a first message when the field is left empty", async () => {
  const { mock, dialog } = await open();
  expect(within(dialog).getByRole("textbox", { name: "First message" })).toHaveValue("");
  await userEvent.click(within(dialog).getByRole("button", { name: "Start in 2 repositories" }));
  await waitFor(() => expect(mock.writes).toHaveLength(1));
  expect(mock.starts).toEqual([{ engine: "claude", model: "opus", permission_mode: "auto_edits" }]);
});

it("refuses a branch name Git would refuse, inline inside the Branch name field, and clears when edited", async () => {
  const { mock, dialog } = await open();
  const user = userEvent.setup();
  const input = within(dialog).getByRole("textbox", { name: "Branch name (optional)" });
  await user.type(input, "bad name");
  expect(input).toHaveAttribute("aria-invalid", "true");
  const field = input.closest(".field") as HTMLElement;
  expect(field).not.toBeNull();
  expect(within(field).getByRole("alert")).toHaveTextContent(/cannot hold spaces/);
  expect(within(dialog).getAllByRole("alert")).toHaveLength(1);
  expect(within(dialog).getByRole("button", { name: "Start in 2 repositories" })).toBeDisabled();
  expect(mock.writes).toEqual([]);

  await user.clear(input);
  await user.type(input, "feat/good-name");
  expect(input).not.toHaveAttribute("aria-invalid");
  expect(within(dialog).queryByRole("alert")).toBeNull();
  expect(within(dialog).getByRole("button", { name: "Start in 2 repositories" })).toBeEnabled();
});

it.each([
  ["repo_limit", 409, "A thread works in at most 8 repositories."],
  ["not_git", 409, "orbyn-planner is not a Git repository."],
  ["invalid", 400, "orbyn-planner already has a branch named feat/login-fix."],
  ["invalid", 400, "main is not a branch of orbyn-planner."],
  ["not_found", 404, "No such repository in this project."],
] as const)("shows the service's own message for %s (%i) and keeps the dialog open", async (code, status, message) => {
  const mock = createReposMock();
  const { dialog } = await open(mock);
  mock.rejectNext("start", new ApiFailure(code, message, status));
  await userEvent.click(within(dialog).getByRole("button", { name: "Start in 2 repositories" }));
  expect(await within(dialog).findByRole("alert")).toHaveTextContent(message);
  expect(within(dialog).getByRole("button", { name: "Start in 2 repositories" })).toBeEnabled();
  expect(window.location.hash).not.toMatch(/^#\/threads\//);
  expect(within(dialog).queryByRole("button", { name: /^Trust/ })).toBeNull();
});

it("offers the trust dialog for a repository the service says is not trusted, and starts nothing on its own", async () => {
  const mock = createReposMock();
  const { dialog } = await open(mock);
  mock.distrust("orbyn-planner");
  const user = userEvent.setup();
  await user.click(within(dialog).getByRole("button", { name: "Start in 2 repositories" }));
  expect(await within(dialog).findByRole("alert")).toHaveTextContent("Trust orbyn-planner before starting a thread in it.");
  await user.click(await within(dialog).findByRole("button", { name: "Trust orbyn-planner…" }));
  const trust = await screen.findByRole("dialog", { name: /Trust orbyn-planner/ });
  expect(mock.writes).toEqual(["start:orbyn-engineering@main,orbyn-planner@feat/calendar"]);
  await user.click(within(trust).getByRole("button", { name: /^Trust/ }));
  await waitFor(() => expect(mock.writes).toEqual(["start:orbyn-engineering@main,orbyn-planner@feat/calendar", "trust:orbyn-planner"]));
  await waitFor(() => expect(screen.queryByRole("dialog", { name: /Trust orbyn-planner/ })).toBeNull());
  // Trusting is not starting: the person starts again.
  expect(window.location.hash).not.toMatch(/^#\/threads\//);
  expect(within(dialog).queryByRole("button", { name: "Trust orbyn-planner…" })).toBeNull();
});

it("does not offer Select all or Select none when only one repository is listed", async () => {
  const [single] = repoFixtures();
  const { dialog } = await open(createReposMock({ repositories: [single!] }));
  expect(within(dialog).getAllByRole("checkbox")).toHaveLength(1);
  expect(within(dialog).queryByRole("button", { name: "Select all" })).toBeNull();
  expect(within(dialog).queryByRole("button", { name: "Select none" })).toBeNull();
});

it("offers Select all and Select none as type=button in the Repositories header, with Select all disabled when all joinable repositories are selected", async () => {
  const { dialog } = await open();
  const group = within(dialog).getByRole("group", { name: "Repository selection" });
  const selectAll = within(group).getByRole("button", { name: "Select all" });
  const selectNone = within(group).getByRole("button", { name: "Select none" });
  expect(selectAll).toHaveAttribute("type", "button");
  expect(selectNone).toHaveAttribute("type", "button");
  expect(selectAll).toBeDisabled();
  expect(selectNone).toBeEnabled();
  expect(within(dialog).getByRole("list", { name: "Repositories" })).toBeVisible();
});

it("Select none clears all repositories including primary, disables submit and hides Branch name; Select all restores joinable repositories only", async () => {
  const { mock, dialog } = await open();
  const user = userEvent.setup();
  const selectAll = within(dialog).getByRole("button", { name: "Select all" });
  const selectNone = within(dialog).getByRole("button", { name: "Select none" });

  await user.click(selectNone);
  expect(within(dialog).getByRole("checkbox", { name: /orbyn-engineering/ })).not.toBeChecked();
  expect(within(dialog).getByRole("checkbox", { name: /orbyn-planner/ })).not.toBeChecked();
  expect(within(dialog).getByRole("checkbox", { name: /orbyn-engine\b/ })).not.toBeChecked();
  expect(within(dialog).getByRole("checkbox", { name: /orbyn-notes/ })).not.toBeChecked();
  expect(selectNone).toBeDisabled();
  expect(selectAll).toBeEnabled();
  expect(within(dialog).queryByRole("textbox", { name: /Branch name/ })).toBeNull();
  expect(within(dialog).getByText(/Choose two or more repositories/)).toBeVisible();
  const zeroBtn = within(dialog).getByRole("button", { name: "Start in 0 repositories" });
  expect(zeroBtn).toBeDisabled();
  await user.click(zeroBtn);
  expect(mock.writes).toEqual([]);

  await user.click(selectAll);
  expect(within(dialog).getByRole("checkbox", { name: /orbyn-engineering/ })).toBeChecked();
  expect(within(dialog).getByRole("checkbox", { name: /orbyn-planner/ })).toBeChecked();
  expect(within(dialog).getByRole("checkbox", { name: /orbyn-engine\b/ })).not.toBeChecked();
  expect(within(dialog).getByRole("checkbox", { name: /orbyn-engine\b/ })).toBeDisabled();
  expect(within(dialog).getByRole("checkbox", { name: /orbyn-notes/ })).not.toBeChecked();
  expect(within(dialog).getByRole("checkbox", { name: /orbyn-notes/ })).toBeDisabled();
  expect(selectAll).toBeDisabled();
  expect(selectNone).toBeEnabled();
  expect(within(dialog).getByRole("textbox", { name: "Branch name (optional)" })).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Start in 2 repositories" })).toBeEnabled();
});

it("Select all checks unchecked repositories from a partial selection, keeps chosen branches, and submits all joinable repositories", async () => {
  const { mock, dialog } = await open(createReposMock({ repositories: three() }));
  const user = userEvent.setup();
  const selectAll = within(dialog).getByRole("button", { name: "Select all" });
  const selectNone = within(dialog).getByRole("button", { name: "Select none" });

  await user.click(within(dialog).getByRole("button", { name: "Branch in a" }));
  await user.click(screen.getByRole("option", { name: "develop" }));
  await user.click(within(dialog).getByRole("checkbox", { name: /^c/ }));
  expect(selectAll).toBeEnabled();
  expect(selectNone).toBeEnabled();
  expect(within(dialog).getByRole("button", { name: "Start in 2 repositories" })).toBeEnabled();

  await user.click(selectAll);
  expect(within(dialog).getByRole("checkbox", { name: /^a/ })).toBeChecked();
  expect(within(dialog).getByRole("checkbox", { name: /^b/ })).toBeChecked();
  expect(within(dialog).getByRole("checkbox", { name: /^c/ })).toBeChecked();
  expect(selectAll).toBeDisabled();

  await user.click(within(dialog).getByRole("button", { name: "Start in 3 repositories" }));
  await waitFor(() => expect(mock.writes).toEqual(["start:a@develop,b@main,c@main"]));
});

it("Select all respects maxPerThread after Select none clears selections", async () => {
  const many = ["a", "b", "c"].map((id) => ({ ...repoFixtures()[0]!, id, name: id }));
  const { dialog } = await open(createReposMock({ repositories: many, maxPerThread: 2 }));
  const user = userEvent.setup();
  const selectAll = within(dialog).getByRole("button", { name: "Select all" });
  const selectNone = within(dialog).getByRole("button", { name: "Select none" });

  expect(selectAll).toBeDisabled();
  await user.click(selectNone);
  expect(selectAll).toBeEnabled();
  expect(selectNone).toBeDisabled();
  expect(within(dialog).getByRole("checkbox", { name: /^c/ })).toBeEnabled();

  await user.click(selectAll);
  expect(within(dialog).getByRole("checkbox", { name: /^a/ })).toBeChecked();
  expect(within(dialog).getByRole("checkbox", { name: /^b/ })).toBeChecked();
  expect(within(dialog).getByRole("checkbox", { name: /^c/ })).not.toBeChecked();
  expect(within(dialog).getByRole("checkbox", { name: /^c/ })).toBeDisabled();
  expect(selectAll).toBeDisabled();
  expect(within(dialog).getByRole("button", { name: "Start in 2 repositories" })).toBeEnabled();
});

it("disables both Select all and Select none when multiple repositories exist but none can join", async () => {
  const blocked = repoFixtures().slice(2);
  const { dialog } = await open(createReposMock({ repositories: blocked }));
  expect(within(dialog).getByRole("button", { name: "Select all" })).toBeDisabled();
  expect(within(dialog).getByRole("button", { name: "Select none" })).toBeDisabled();
  expect(within(dialog).getByRole("button", { name: "Start in 0 repositories" })).toBeDisabled();
});

it("shows server 400 branch-already-used error inline in the Branch name field, keeps inputs and base branches, and clears on edit", async () => {
  const mock = createReposMock({ takenBranches: { "orbyn-planner": ["feat/login-fix"] } });
  const { dialog } = await open(mock);
  const user = userEvent.setup();
  const baseSelect = within(dialog).getByRole("button", { name: "Branch in orbyn-engineering" });
  const branchInput = within(dialog).getByRole("textbox", { name: "Branch name (optional)" });
  const messageInput = within(dialog).getByRole("textbox", { name: "First message" });

  await user.click(baseSelect);
  await user.click(screen.getByRole("option", { name: "develop" }));
  await user.type(branchInput, "feat/login-fix");
  await user.type(messageInput, "Fix redirect");
  await user.click(within(dialog).getByRole("button", { name: "Start in 2 repositories" }));

  const field = branchInput.closest(".field") as HTMLElement;
  const alert = await within(field).findByRole("alert");
  expect(alert).toHaveTextContent("orbyn-planner already has a branch named feat/login-fix.");
  expect(within(dialog).getAllByRole("alert")).toHaveLength(1);
  expect(branchInput).toHaveAttribute("aria-invalid", "true");
  expect(baseSelect).toHaveTextContent("develop");
  expect(branchInput).toHaveValue("feat/login-fix");
  expect(messageInput).toHaveValue("Fix redirect");
  expect(window.location.hash).not.toMatch(/^#\/threads\//);
  expect(within(dialog).getByRole("button", { name: "Start in 2 repositories" })).toBeEnabled();

  await user.type(branchInput, "-v2");
  expect(branchInput).not.toHaveAttribute("aria-invalid");
  expect(within(dialog).queryByRole("alert")).toBeNull();
});

it("clears the inline server branch error when repository selection changes", async () => {
  const mock = createReposMock({ repositories: three(), takenBranches: { b: ["feat/login-fix"] } });
  const { dialog } = await open(mock);
  const user = userEvent.setup();
  const branchInput = within(dialog).getByRole("textbox", { name: "Branch name (optional)" });

  await user.type(branchInput, "feat/login-fix");
  await user.click(within(dialog).getByRole("button", { name: "Start in 3 repositories" }));
  expect(await within(branchInput.closest(".field") as HTMLElement).findByRole("alert")).toHaveTextContent("b already has a branch named feat/login-fix.");
  expect(branchInput).toHaveAttribute("aria-invalid", "true");

  await user.click(within(dialog).getByRole("checkbox", { name: /^b/ }));
  expect(branchInput).not.toHaveAttribute("aria-invalid");
  expect(within(dialog).queryByRole("alert")).toBeNull();
});

it("keeps non-branch 400 errors in the dialog error slot rather than on the Branch name input", async () => {
  const mock = createReposMock();
  const { dialog } = await open(mock);
  mock.rejectNext("start", new ApiFailure("invalid", "main is not a branch of orbyn-planner.", 400));
  await userEvent.click(within(dialog).getByRole("button", { name: "Start in 2 repositories" }));

  const alert = await within(dialog).findByRole("alert");
  expect(alert).toHaveTextContent("main is not a branch of orbyn-planner.");
  const branchInput = within(dialog).getByRole("textbox", { name: "Branch name (optional)" });
  expect(branchInput).not.toHaveAttribute("aria-invalid");
  expect(within(branchInput.closest(".field") as HTMLElement).queryByRole("alert")).toBeNull();
});

it("deletes the half-started thread when routing the first message admits it but the run refuses", async () => {
  const mock = createReposMock();
  setReposApi(mock);
  const started = vi.spyOn(mock, "startThread");
  const deleted = vi.spyOn(api, "deleteThread").mockResolvedValue(undefined);
  const startRun = vi.spyOn(api, "startRun").mockRejectedValue(new ApiFailure("invalid", "The engine is not ready.", 409));
  try {
    render(<NewThreadDialog projectId="p1" projectName="orbyn" start={{ engine: "claude", model: "opus", permission_mode: "auto_edits" }}
      engineControl={<button type="button">Claude Code · Opus</button>} permissionControl={<button type="button">Auto-accept edits</button>}
      crew={{
        crewEnabled: true,
        blockedMessage: "",
        modeToggle: null,
        setupBanner: null,
        isBlockedFor: () => false,
        preflightCheck: async () => null,
        rememberForThread: () => {},
        routeChannelPost: async () => "admit",
      }}
      onClose={() => {}} />);
    const dialog = await screen.findByRole("dialog", { name: /New thread in orbyn/ });
    await within(dialog).findAllByRole("checkbox");
    await userEvent.type(within(dialog).getByRole("textbox", { name: "First message" }), "Build the settings page");
    await userEvent.click(within(dialog).getByRole("button", { name: "Start in 2 repositories" }));

    await waitFor(() => expect(deleted).toHaveBeenCalledTimes(1));
    const thread = await started.mock.results[0]!.value;
    expect(deleted).toHaveBeenCalledWith(thread.id);
    expect(startRun).toHaveBeenCalledWith(thread.id, "Build the settings page", []);
    expect(await within(dialog).findByText("The engine is not ready.")).toBeVisible();
    expect(screen.getByRole("dialog", { name: /New thread in orbyn/ })).toBeVisible();
  } finally {
    startRun.mockRestore();
    deleted.mockRestore();
    started.mockRestore();
  }
});

it("forwards selectedEngine to preflightCheck and forwards effort and options to startThread and startRun", async () => {
  const mock = createReposMock();
  setReposApi(mock);
  const preflightCheck = vi.fn(async () => null);
  const startRun = vi.spyOn(api, "startRun").mockResolvedValue({ id: "run-1" } as Awaited<ReturnType<typeof api.startRun>>);
  try {
    render(
      <NewThreadDialog
        projectId="p1"
        projectName="orbyn"
        start={{ engine: "codex", model: "gpt-5", effort: "off", options: { service_tier: "priority" }, permission_mode: "auto_edits" }}
        engineControl={<button type="button">Codex · GPT-5</button>}
        permissionControl={<button type="button">Auto-accept edits</button>}
        crew={{
          crewEnabled: true,
          blockedMessage: "",
          modeToggle: null,
          setupBanner: null,
          isBlockedFor: () => false,
          preflightCheck,
          rememberForThread: () => {},
          routeChannelPost: async () => "admit",
        }}
        onClose={() => {}}
      />,
    );
    const dialog = await screen.findByRole("dialog", { name: /New thread in orbyn/ });
    await within(dialog).findAllByRole("checkbox");
    await userEvent.type(within(dialog).getByRole("textbox", { name: "First message" }), "Fix login");
    await userEvent.click(within(dialog).getByRole("button", { name: "Start in 2 repositories" }));

    await waitFor(() => expect(startRun).toHaveBeenCalledTimes(1));
    expect(preflightCheck).toHaveBeenCalledWith("Fix login", false, "codex");
    expect(mock.starts).toEqual([{
      engine: "codex",
      model: "gpt-5",
      effort: "off",
      options: { service_tier: "priority" },
      permission_mode: "auto_edits",
    }]);
    expect(startRun).toHaveBeenCalledWith(expect.any(String), "Fix login", [], {
      effort: "off",
      options: { service_tier: "priority" },
    });
  } finally {
    startRun.mockRestore();
  }
});
