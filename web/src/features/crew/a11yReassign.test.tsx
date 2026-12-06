import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Project, Thread } from "../../api/types";
import type { CrewClassesView } from "../../generated/CrewClassesView";
import { engines as fixtureEngines } from "../../../mock/fixtures";
import { useConnection } from "../../product/state/connection";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { installMockFetch } from "../../test-support";
import { PathClasses } from "./autopilot/approvals/PathClasses";
import { useWrites } from "./writes/store";
import { BoardView } from "./board/BoardView";
import { auditA11y } from "./shared/a11yAudit.test-support";

/** The structural audit over the board's Reassign confirm (with its menu) and the Path classes read-only banner. */
beforeEach(() => {
  window.location.hash = "";
  useConnection.setState({ remote: false, crewPreview: true });
  useWrites.setState({ ops: {} });
  useWorkspace.setState({ engines: { data: [{ ...fixtureEngines[0]!, id: "claude", name: "claude" }, { ...fixtureEngines[0]!, id: "opencode", name: "opencode" }], error: null, loading: false } });
});

describe("the Reassign picker and confirm", () => {
  it("passes the audit with the menu, the picker and the confirm open, and the confirm names the task and engine", async () => {
    installMockFetch().reset("crew-could-not-start");
    const user = userEvent.setup();
    render(<BoardView />);
    const needs = await screen.findByRole("region", { name: /^Needs you/ });
    await user.click(await within(needs).findByRole("button", { name: /^Actions for Rename returnTo/ }));
    await screen.findByRole("menuitem", { name: "Reassign engine" });
    expect(auditA11y(document.body)).toEqual([]);
    await user.click(screen.getByRole("menuitem", { name: "Reassign engine" }));
    const picker = await screen.findByRole("dialog", { name: "Reassign engine" });
    expect(auditA11y(document.body)).toEqual([]);
    await user.click(within(picker).getByRole("radio", { name: /^opencode/ }));
    await user.click(within(picker).getByRole("button", { name: "Reassign" }));
    const dialog = await screen.findByRole("dialog");
    expect(dialog).toHaveAccessibleName("Start this task on another engine?");
    expect(dialog).toHaveTextContent("on opencode");
    expect(auditA11y(document.body)).toEqual([]);
  });

  it("passes the audit for an active task's Stop and reassign confirm", async () => {
    installMockFetch().reset("crew");
    const user = userEvent.setup();
    render(<BoardView />);
    const running = await screen.findByRole("region", { name: /^Running/ });
    await user.click(await within(running).findByRole("button", { name: /^Actions for Use next/ }));
    await user.click(await screen.findByRole("menuitem", { name: "Reassign engine" }));
    const picker = await screen.findByRole("dialog", { name: "Reassign engine" });
    await user.click(within(picker).getByRole("radio", { name: /^opencode/ }));
    await user.click(within(picker).getByRole("button", { name: "Reassign" }));
    const dialog = await screen.findByRole("dialog");
    expect(dialog).toHaveAccessibleName("Stop and reassign this task?");
    expect(dialog).toHaveTextContent("on opencode");
    expect(auditA11y(document.body)).toEqual([]);
  });
});

describe("the Path classes read-only banner", () => {
  it("passes the audit, as a named note", async () => {
    const mock = installMockFetch();
    mock.reset("crew-classes");
    const view: CrewClassesView = { built_in: "Everything else", rules: [], problems: [], notes: [], working_copy_differs: false, worktree: "feat/crew-map", linked_worktree: true };
    const original = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (input, init) =>
      String(input).includes("/api/crew/classes?") ? new Response(JSON.stringify(view), { status: 200 }) : original(input, init));
    useWorkspace.setState({
      projects: { data: [{ id: "p-app", name: "orbyn-app" } as Project], error: null, loading: false },
      threads: { "t-1": { id: "t-1", project_id: "p-app", cwd: "/work/orbyn-app", worktree: { path: "/wt/other", branch: "feat/other", base: "main" } } as Thread },
    });
    useUi.setState({ lastThreadId: "t-1" });
    const { container } = render(<PathClasses />);
    await screen.findByRole("note", { name: "Read-only" });
    expect(auditA11y(container)).toEqual([]);
  });
});
