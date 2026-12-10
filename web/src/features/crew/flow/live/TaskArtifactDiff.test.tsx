import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useUi } from "../../../../product/state/ui/store";
import { useWorkspace } from "../../../../product/state/workspace";
import { HOSTILE } from "../../runpage/fixture";
import { taskArtifactDiff } from "./fixture";
import { TaskArtifactDiff } from "./TaskArtifactDiff";

const answer = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });

afterEach(() => {
  vi.unstubAllGlobals();
  useWorkspace.setState({ threads: {}, projects: { data: null, error: null, loading: false } });
  useUi.setState({ lastThreadId: null });
  vi.restoreAllMocks();
});

describe("the artifact diff view", () => {
  it("asks for /artifacts/diff and renders metadata and read-only unified diff lines", async () => {
    const fetch = vi.fn((_input: RequestInfo | URL, _init?: RequestInit) => Promise.resolve(answer(taskArtifactDiff())));
    vi.stubGlobal("fetch", fetch);
    render(<TaskArtifactDiff id="task-redirect" name="Use next in the auth redirect" onBack={() => undefined} />);
    await waitFor(() => expect(fetch).toHaveBeenCalledTimes(1));
    expect(fetch.mock.calls[0]![0]).toBe("/api/crew/flow/tasks/task-redirect/artifacts/diff");

    const view = await screen.findByRole("region", { name: "Artifact diff" });
    expect(view).toHaveTextContent("Pinned to");
    expect(view).toHaveTextContent("0b1e5f0");
    expect(view).toHaveTextContent("a41c9e2");
    expect(view).toHaveTextContent("2 files · +2 −1");
    expect(view).toHaveTextContent("worker-01");
    expect(view).toHaveTextContent("crew/redirect-fix");
    expect(view).toHaveTextContent("auth/**");
    // No stale banner when head === checked_commit.
    expect(view.querySelector(".fv-stale-banner")).toBeNull();
    // Read-only diff lines (no editable inputs, textareas, or staging checkboxes).
    expect(view).toHaveTextContent("export function safeNext");
    expect(view).toHaveTextContent("Binary file — patch not shown.");
    expect(view.querySelector("textarea, input")).toBeNull();
  });

  it("shows a muted stale banner when head has moved past checked_commit", async () => {
    const stale = taskArtifactDiff({
      head: "9f9f9f9f0000000000000000000000000000000a",
      checked_commit: "a41c9e2c0ffee0123456789abcdef0123456789a",
    });
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer(stale))));
    render(<TaskArtifactDiff id="task-redirect" onBack={() => undefined} />);
    await screen.findByRole("region", { name: "Pinned diff summary" });
    const banner = screen.getByRole("status");
    expect(banner.className).toContain("fv-stale-banner");
    expect(banner).toHaveTextContent("Stale:");
    expect(banner).toHaveTextContent("9f9f9f9");
    expect(banner).toHaveTextContent("a41c9e2");
  });

  it("notes an absent head without falsely claiming the diff is stale", async () => {
    const absent = taskArtifactDiff({ head: null, head_absent: "no_checkout" });
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer(absent))));
    render(<TaskArtifactDiff id="task-redirect" onBack={() => undefined} />);
    const view = await screen.findByRole("region", { name: "Artifact diff" });
    expect(view.querySelector(".fv-stale-banner")).toBeNull();
    expect(view).toHaveTextContent("Head not read (no checkout)");
  });

  it("links a file into Changes when a matching local thread exists, and disables with a tooltip when none does", async () => {
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer(taskArtifactDiff()))));

    // 1. No local thread -> disabled button with clear tooltip.
    const noThread = render(<TaskArtifactDiff id="task-redirect" onBack={() => undefined} />);
    const disabledBtns = await screen.findAllByRole("button", { name: "Open in Changes" });
    expect(disabledBtns[0]).toBeDisabled();
    expect(disabledBtns[0]).toHaveAttribute("title", "No active local thread is available to open this file in Changes.");
    noThread.unmount();

    // 2. Active local thread in workspace -> reveals diff and navigates to thread.
    const revealDiff = vi.fn();
    useUi.setState({ revealDiff, lastThreadId: "thread-local" });
    useWorkspace.setState({
      threads: {
        "thread-local": {
          id: "thread-local",
          project_id: "p-app",
          title: "Local",
          engine: "claude",
          model: null,
          cwd: "/workspace/app",
          worktree: null,
          skill_profile: null,
          active_run: null,
          last_run_state: null,
          created_at: "2026-11-07T10:00:00Z",
          updated_at: "2026-11-07T14:00:00Z",
          scratch: false,
        },
      },
    });
    const user = userEvent.setup();
    render(<TaskArtifactDiff id="task-redirect" onBack={() => undefined} />);
    const enabledBtns = await screen.findAllByRole("button", { name: "Open in Changes" });
    expect(enabledBtns[0]).toBeEnabled();
    await user.click(enabledBtns[0]!);
    expect(revealDiff).toHaveBeenCalledWith("auth/redirect.ts", { threadId: "thread-local", cwd: "/workspace/app" });
    expect(window.location.hash).toBe("#/threads/thread-local");
  });

  it("handles 404, 503 with Retry, and escapes hostile XSS strings", async () => {
    const user = userEvent.setup();
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer({ code: "not_found", message: "not found" }, 404))));
    const missing = render(<TaskArtifactDiff id="task-redirect" onBack={() => undefined} />);
    expect(await screen.findByText("This service has no artifact diff read")).toBeVisible();
    expect(screen.getByText("Diff is not available for this artifact.")).toBeVisible();
    expect(screen.queryByText(/Planned/)).toBeNull();
    missing.unmount();

    const fetchRetry = vi.fn()
      .mockResolvedValueOnce(answer({ code: "unavailable", message: "Diff service busy." }, 503))
      .mockResolvedValueOnce(answer(taskArtifactDiff({
        author: HOSTILE,
        branch: HOSTILE,
        lease: [HOSTILE],
        files: [{
          path: HOSTILE,
          status: "modified",
          added: 1,
          removed: 0,
          binary: false,
          patch: `diff --git a/x b/x\n@@ -1,1 +1,2 @@\n+${HOSTILE}`,
        }],
      })));
    vi.stubGlobal("fetch", fetchRetry);
    const { container } = render(<TaskArtifactDiff id="task-redirect" onBack={() => undefined} />);
    expect(await screen.findByRole("alert")).toHaveTextContent("Can’t read this task’s diff");
    await user.click(screen.getByRole("button", { name: "Retry" }));
    await screen.findByRole("region", { name: "Pinned diff summary" });
    expect(container.querySelector("img, script")).toBeNull();
    expect(container.innerHTML).not.toContain("<img src=x");
    expect(container).toHaveTextContent(HOSTILE);
  });
});
