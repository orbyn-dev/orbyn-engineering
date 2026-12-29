import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import { useWorkspace } from "../../../../product/state/workspace";
import { DiffPanel } from "../DiffPanel";
import { REDIRECT, TEST, createFakeDiffServer, type FakeDiffServer } from "../support/fakeDiffServer";

let activeServer: FakeDiffServer | null = null;

function setup() {
  const server = createFakeDiffServer();
  activeServer = server;
  server.setDiff([REDIRECT, TEST]);
  useWorkspace.setState({
    threads: { t: { id: "t", cwd: "/repo", active_run: null, worktree: { path: "/repo", branch: "fix/login", base: "main" } } as never },
  });
  return server;
}

describe("FindBar close control and focus restoration", () => {
  afterEach(() => {
    activeServer?.restore();
    activeServer = null;
  });

  it("closes via the visible Close find button or Escape and restores focus without stealing external focus", async () => {
    const user = userEvent.setup();
    setup();
    render(<><button type="button">Outside</button><DiffPanel threadId="t" /></>);
    await screen.findByRole("button", { name: "Scope: Working tree" });

    // Closing via the visible Close find button clears matches and restores focus to Patch.
    const patch = screen.getByRole("group", { name: "Patch" });
    patch.focus();
    await user.keyboard("{Meta>}f{/Meta}");
    const input = await screen.findByRole("searchbox", { name: "Find in diff" });
    await user.type(input, "next");
    expect(screen.getByRole("group", { name: "Patch" }).querySelectorAll("mark.fhit")).toHaveLength(4);
    const closeBtn = screen.getByRole("button", { name: "Close find" });
    expect(closeBtn).toBeVisible();
    await user.click(closeBtn);
    expect(screen.queryByRole("searchbox", { name: "Find in diff" })).toBeNull();
    expect(screen.getByRole("group", { name: "Patch" }).querySelectorAll("mark.fhit")).toHaveLength(0);
    expect(screen.getByRole("group", { name: "Patch" })).toHaveFocus();

    // Switching files via a match and closing via Escape falls back to the active Patch.
    await user.keyboard("{Meta>}f{/Meta}");
    await user.type(await screen.findByRole("searchbox", { name: "Find in diff" }), "new test");
    await waitFor(() => expect(screen.getByRole("button", { name: /^Modified auth\/redirect\.test\.ts/ })).toHaveAttribute("aria-current", "true"));
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("searchbox", { name: "Find in diff" })).toBeNull();
    expect(screen.getByRole("group", { name: "Patch" })).toHaveFocus();

    // Closing while focus is held outside the find bar does not steal external focus.
    await user.keyboard("{Meta>}f{/Meta}");
    await screen.findByRole("searchbox", { name: "Find in diff" });
    const outside = screen.getByRole("button", { name: "Outside" });
    outside.focus();
    fireEvent.click(screen.getByRole("button", { name: "Close find" }));
    expect(screen.queryByRole("searchbox", { name: "Find in diff" })).toBeNull();
    expect(outside).toHaveFocus();
  });
});
