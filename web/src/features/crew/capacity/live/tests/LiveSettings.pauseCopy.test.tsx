import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Project } from "../../../../../api/types";
import type { CapacityState } from "../../../../../generated/CapacityState";
import { useConnection } from "../../../../../product/state/connection";
import { useWorkspace } from "../../../../../product/state/workspace";
import { LiveCapacity } from "../LiveCapacity";

const project = { id: "p-app", name: "orbyn-engineering", trusted: true, is_git: true, path: "/fixture/app" } as Project;

const makeState = (over: Partial<CapacityState> = {}): CapacityState => ({
  project: "p-app",
  waiting: 3,
  limit: 8,
  sampling: "off",
  pause_enabled: false,
  settings_saved: true,
  picked: [],
  plan: [
    { from: 1, to: 4, sampled: 1 },
    { from: 5, to: 8, sampled: 2 },
  ],
  held: [],
  ...over,
});

describe("LiveSettings pause guidance copy (UX-237)", () => {
  let savedResponse: CapacityState;

  beforeEach(() => {
    savedResponse = makeState({ pause_enabled: true });
    useConnection.setState({ crewPreview: true });
    useWorkspace.setState({ projects: { data: [project], loading: false, error: null } });
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: string, init?: RequestInit) => {
        const url = String(input);
        if (init?.method === "POST") {
          return new Response(JSON.stringify(savedResponse), { status: 200 });
        }
        if (url.includes("/api/crew/capacity")) {
          return new Response(JSON.stringify(makeState()), { status: 200 });
        }
        return new Response(null, { status: 404 });
      }),
    );
  });

  it("updates the pause guidance across saved Off, draft On, Cancel, and saved On", async () => {
    const user = userEvent.setup();
    const { container } = render(<LiveCapacity view="settings" />);
    expect(await screen.findByText("8 changes")).toBeInTheDocument();

    // Saved Off: explains pausing is off instead of promising a pause.
    expect(container.textContent).toContain("Off: Crew keeps starting work even when the queue passes your limit.");
    expect(container.textContent).not.toContain("Crew doesn’t begin new Low-priority tasks it started itself.");
    expect(container.textContent).not.toContain("Paused starts begin by themselves");

    // Draft On: toggling the switch previews the active pause guidance.
    await user.click(screen.getByRole("button", { name: "Change the limit" }));
    await user.click(screen.getByRole("switch", { name: "Pause new Low-priority starts" }));
    expect(container.textContent).toContain("Crew doesn’t begin new Low-priority tasks it started itself.");
    expect(container.textContent).toContain("Paused starts begin by themselves when the queue is back at the limit or under it.");

    // Cancel: reverts to Off guidance without saving.
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(container.textContent).toContain("Off: Crew keeps starting work even when the queue passes your limit.");
    expect(container.textContent).not.toContain("Paused starts begin by themselves");

    // Saved On: persists the active pause guidance.
    await user.click(screen.getByRole("button", { name: "Change the limit" }));
    await user.click(screen.getByRole("switch", { name: "Pause new Low-priority starts" }));
    await user.click(screen.getByRole("button", { name: "Save" }));
    await screen.findByRole("button", { name: "Change the limit" });
    expect(screen.getByText("Pause new Low-priority starts")).toBeInTheDocument();
    expect(container.textContent).toContain("Crew doesn’t begin new Low-priority tasks it started itself.");
    expect(container.textContent).toContain("Paused starts begin by themselves when the queue is back at the limit or under it.");
  });
});
