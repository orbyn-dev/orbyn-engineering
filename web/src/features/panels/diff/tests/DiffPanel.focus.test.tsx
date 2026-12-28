import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import type { FileDiff } from "../../../../api/types";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { DiffPanel } from "../DiffPanel";
import {
  REDIRECT,
  apiError,
  createFakeDiffServer,
  type DiffRequest,
  type FakeDiffServer,
  type HandlerResult,
} from "../support/fakeDiffServer";

let activeServer: FakeDiffServer | null = null;

function setup(
  handler: (req: DiffRequest) => HandlerResult<FileDiff[]>,
  width: number,
) {
  const server = createFakeDiffServer();
  activeServer = server;
  server.onDiff(handler);
  server.stubPanelWidth(width);
  useWorkspace.setState({
    threads: {
      t: {
        id: "t",
        cwd: "/repo",
        active_run: null,
        worktree: { path: "/repo", branch: "fix/login", base: "main" },
      } as never,
    },
  });
  return server;
}

afterEach(() => {
  activeServer?.restore();
  activeServer = null;
  useUi.setState({ diffFilesCollapsed: false });
});

describe("DiffPanel keyboard focus recovery (UX-536)", () => {
  it.each([390, 900])(
    "moves focus to the recovered patch after keyboard Try again at %d px",
    async (width) => {
      let attempt = 0;
      setup(() => {
        attempt += 1;
        return attempt === 1 ? apiError("internal", "temporary failure", 500) : [REDIRECT];
      }, width);
      const user = userEvent.setup();
      render(<DiffPanel threadId="t" />);

      const retry = await screen.findByRole("button", { name: "Try again" });
      retry.focus();
      expect(document.activeElement).toBe(retry);

      await user.keyboard("{Enter}");
      const patch = await screen.findByRole("group", { name: "Patch" });
      await waitFor(() => expect(document.activeElement).toBe(patch));
    },
  );

  it("falls back to Filter files after retry when Collapse all files hides the patch", async () => {
    useUi.setState({ diffFilesCollapsed: true });
    let attempt = 0;
    setup(() => {
      attempt += 1;
      return attempt === 1 ? apiError("internal", "temporary failure", 500) : [REDIRECT];
    }, 390);
    const user = userEvent.setup();
    render(<DiffPanel threadId="t" />);

    const retry = await screen.findByRole("button", { name: "Try again" });
    retry.focus();
    await user.keyboard("{Enter}");

    const filter = await screen.findByRole("searchbox", { name: "Filter files" });
    await waitFor(() => expect(document.activeElement).toBe(filter));
  });

  it.each([390, 900])(
    "moves focus to the replacement empty-state action after Show Branch changes at %d px",
    async (width) => {
      setup(() => [], width);
      const user = userEvent.setup();
      render(<DiffPanel threadId="t" />);

      const showBranch = await screen.findByRole("button", { name: "Show Branch changes" });
      showBranch.focus();
      expect(document.activeElement).toBe(showBranch);

      await user.keyboard("{Enter}");
      const showWorktree = await screen.findByRole("button", { name: "Show Working tree changes" });
      await waitFor(() => expect(document.activeElement).toBe(showWorktree));
    },
  );

  it("preserves deliberate focus moved elsewhere while a retry or scope switch is loading", async () => {
    let attempt = 0;
    let releaseRetry: ((files: FileDiff[]) => void) | null = null;
    setup((req) => {
      if (req.scope === "worktree") {
        attempt += 1;
        if (attempt === 1) return apiError("internal", "temporary failure", 500);
        return new Promise<FileDiff[]>((resolve) => {
          releaseRetry = resolve;
        });
      }
      return [];
    }, 900);
    const user = userEvent.setup();
    render(
      <>
        <button type="button">Outside target</button>
        <DiffPanel threadId="t" />
      </>,
    );

    const retry = await screen.findByRole("button", { name: "Try again" });
    retry.focus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(releaseRetry).not.toBeNull());

    const outside = screen.getByRole("button", { name: "Outside target" });
    outside.focus();
    expect(document.activeElement).toBe(outside);

    await act(async () => {
      releaseRetry!([REDIRECT]);
    });
    await screen.findByRole("group", { name: "Patch" });
    expect(document.activeElement).toBe(outside);
  });
});
