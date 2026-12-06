import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { HOSTILE } from "../../runpage/fixture";
import { emptyTaskArtifacts, prunedTaskArtifacts, taskArtifactDiff, taskArtifacts } from "./fixture";
import { TaskArtifacts } from "./TaskArtifacts";

const answer = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });
const read = () => Promise.resolve(answer(taskArtifacts()));

afterEach(() => vi.unstubAllGlobals());

describe("the artifacts view", () => {
  it("asks for the task's own read and says it is reading", async () => {
    const fetch = vi.fn((_input: RequestInfo | URL, _init?: RequestInit) => new Promise<Response>(() => undefined));
    vi.stubGlobal("fetch", fetch);
    render(<TaskArtifacts id="task-redirect" onBack={() => undefined} />);
    expect(screen.getByRole("status")).toHaveTextContent("Reading the task’s artifacts");
    await waitFor(() => expect(fetch).toHaveBeenCalledTimes(1));
    expect(fetch.mock.calls[0]![0]).toBe("/api/crew/flow/tasks/task-redirect/artifacts");
  });

  it("flow-artifact-diff: draws the diff pinned to the commit the task started from with its file and line counts, beside the checks and the artifacts they named", async () => {
    vi.stubGlobal("fetch", vi.fn(read));
    render(<TaskArtifacts id="task-redirect" name="Use next in the auth redirect" onBack={() => undefined} />);
    const view = await screen.findByRole("region", { name: "Artifacts" });
    expect(view).toHaveTextContent("Artifacts");
    expect(view).toHaveTextContent("Use next in the auth redirect");
    // The checks bar: each row by its kind and id, never a check's own text, and the commit the checks read.
    expect(view).toHaveTextContent("On commit");
    expect(view).toHaveTextContent("a41c9e2");
    expect(view).toHaveTextContent("Check 1 of 2");
    expect(view).toHaveTextContent("test · check-1 · pass");
    expect(view).toHaveTextContent("Check 2 of 2");
    expect(view).toHaveTextContent("lint · check-2 · fail");
    // The artifacts those rows named, with the hash the store keeps instead of the bytes.
    expect(view).toHaveTextContent("log · pnpm-test-auth.log");
    expect(view).toHaveTextContent("sha256:7e1c4b94a");
    // The diff, pinned to the base commit, as counts.
    expect(view).toHaveTextContent("Pinned to");
    expect(view).toHaveTextContent("0b1e5f0");
    expect(view).toHaveTextContent("2 files · +18 −4");
    // What this read does not carry stays Planned instead of being filled in.
    expect(view).toHaveTextContent("Author");
    expect(view).toHaveTextContent("worker-01");
    expect(view).toHaveTextContent("crew/redirect-fix");
    expect(screen.queryByTitle("This task's run has not published a branch yet")).toBeNull();
    expect(screen.getByTitle("The artifacts read carries no file lease")).toBeInTheDocument();
    expect(screen.getByTitle("The artifacts read carries the checks, the artifacts and the change, never the brief")).toBeInTheDocument();
    expect(screen.getByTitle("The artifacts read carries no findings")).toBeInTheDocument();
    expect(screen.getByTitle("The artifacts read carries no pull request")).toBeInTheDocument();
    // The hash-only rule is shown without a Planned chip, and the unpruned artifact has no pruned notice.
    expect(view).toHaveTextContent("An artifact keeps its hash only; its bytes are not served.");
    expect(screen.queryByTitle(/Nothing records that an artifact’s bytes were pruned/)).toBeNull();
    expect(view).not.toHaveTextContent("Pruned after 30 days (not stored on this device)");
    expect(view).toHaveTextContent("Rules for every artifact");
    expect(view).toHaveTextContent("Pinned to a commit.");
    // With no head served, nothing is claimed stale: the Rules card says the head was not read.
    expect(screen.getByTitle("The read did not report the checkout’s head this time, so no row can be marked stale")).toBeInTheDocument();
    expect(screen.queryByText("Stale")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("marks a check stale when its commit is behind the checkout’s head", async () => {
    // The checkout has moved on to a new head; check-1 ran on the old commit, check-2 on the new one.
    const stale = taskArtifacts({
      head: "9f9f9f9f0000000000000000000000000000000a",
      checks: [
        { id: "check-1", kind: "test", task: "task-redirect", outcome: "pass", exit_code: 0, duration_ms: 4000, commit: "a41c9e2c0ffee0123456789abcdef0123456789a", artifacts: [] },
        { id: "check-2", kind: "lint", task: "task-redirect", outcome: "pass", exit_code: 0, duration_ms: 4000, commit: "9f9f9f9f0000000000000000000000000000000a", artifacts: [] },
      ],
    });
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer(stale))));
    render(<TaskArtifacts id="task-redirect" onBack={() => undefined} />);
    const view = await screen.findByRole("region", { name: "Artifacts" });
    // Exactly one check is stale: the one whose commit differs from the head.
    const marks = screen.getAllByText("Stale");
    expect(marks).toHaveLength(1);
    // The Rules card names the current head, not the Planned placeholder.
    expect(view).toHaveTextContent("the checkout is on");
    expect(screen.queryByTitle("The read did not report the checkout’s head this time, so no row can be marked stale")).toBeNull();
  });

  it("marks nothing stale when every check ran on the current head", async () => {
    const fresh = taskArtifacts({
      head: "a41c9e2c0ffee0123456789abcdef0123456789a", // equals both checks' commit
    });
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer(fresh))));
    render(<TaskArtifacts id="task-redirect" onBack={() => undefined} />);
    await screen.findByRole("region", { name: "Artifacts" });
    expect(screen.queryByText("Stale")).toBeNull();
  });

  it("says a read with no check and no checkout is empty, and keeps the Planned marks", async () => {
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer(emptyTaskArtifacts()))));
    render(<TaskArtifacts id="task-redirect" onBack={() => undefined} />);
    const view = await screen.findByRole("region", { name: "Artifacts" });
    expect(view).toHaveTextContent("No check has run for this build yet.");
    expect(view).toHaveTextContent("This task has no checkout, so there is no change to read.");
    expect(view).not.toHaveTextContent("Check 1 of");
    expect(screen.getAllByText("Planned").length).toBeGreaterThan(3);
  });

  it("keeps the author and branch Planned for a task that published neither, and never draws a patch", async () => {
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer(taskArtifacts({ author: null, branch: null })))));
    render(<TaskArtifacts id="task-redirect" onBack={() => undefined} />);
    const view = await screen.findByRole("region", { name: "Artifacts" });
    expect(screen.getByTitle("The artifacts read names no author for this task")).toBeInTheDocument();
    expect(screen.getByTitle("This task's run has not published a branch yet")).toBeInTheDocument();
    expect(view).toHaveTextContent("2 files · +18 −4");
    expect(view.querySelector("pre, .fv-patch")).toBeNull();
  });

  it("says a list was cut at the read's cap", async () => {
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer(taskArtifacts({ truncated: true })))));
    render(<TaskArtifacts id="task-redirect" onBack={() => undefined} />);
    expect(await screen.findByRole("note")).toHaveTextContent("A list was cut at this read’s cap; the newest are shown.");
  });

  it("says a service without the read has none, without an error, and keeps the Planned marks", async () => {
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer({ code: "not_found", message: "not found" }, 404))));
    render(<TaskArtifacts id="task-redirect" onBack={() => undefined} />);
    expect(await screen.findByText("This service has no artifacts read")).toBeVisible();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByText(/stay Planned/)).toBeVisible();
  });

  it("reports any other failure beside the task and Retry reads it again", async () => {
    const user = userEvent.setup();
    const fetch = vi.fn()
      .mockResolvedValueOnce(answer({ code: "unavailable", message: "The artifacts service is busy." }, 503))
      .mockResolvedValueOnce(answer(taskArtifacts()));
    vi.stubGlobal("fetch", fetch);
    render(<TaskArtifacts id="task-redirect" onBack={() => undefined} />);
    expect(await screen.findByRole("alert")).toHaveTextContent("Can’t read this task’s artifacts");
    expect(screen.getByRole("alert")).toHaveTextContent("The artifacts service is busy.");
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("Check 1 of 2")).toBeInTheDocument();
    expect(fetch).toHaveBeenCalledTimes(2);
  });

  it("puts a hostile check id or artifact name on the page as text", async () => {
    const hostile = taskArtifacts({
      checks: [{ id: HOSTILE, kind: "test", task: "task-redirect", outcome: "pass", duration_ms: 1, commit: "a41c9e2", artifacts: [{ kind: "log", name: HOSTILE, hash: "sha256:abc" }] }],
    });
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer(hostile))));
    const { container } = render(<TaskArtifacts id="task-redirect" onBack={() => undefined} />);
    await screen.findByText("Check 1 of 1");
    expect(container.querySelector("img, script")).toBeNull();
    expect(container.innerHTML).not.toContain("<img src=x");
    expect(container).toHaveTextContent(HOSTILE);
  });

  it("hides check text while open and displays scrubbed command and proves once closed, escaping hostile text", async () => {
    const leaked = taskArtifacts({
      finished: false,
      checks: [
        { id: "check-1", kind: "test", task: "task-redirect", outcome: "pass", exit_code: 0, duration_ms: 4000, commit: "a41c9e2c0ffee0123456789abcdef0123456789a", label: "pnpm test hidden", proves: "Hidden proves line.", artifacts: [] },
      ],
    });
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer(leaked))));
    const open = render(<TaskArtifacts id="task-redirect" onBack={() => undefined} />);
    await screen.findByText("Check 1 of 1");
    expect(open.container).not.toHaveTextContent("pnpm test hidden");
    expect(open.container).not.toHaveTextContent("Hidden proves line.");
    open.unmount();

    const closed = taskArtifacts({
      finished: true,
      checks: [
        { id: "check-1", kind: "test", task: "task-redirect", outcome: "pass", exit_code: 0, duration_ms: 4000, commit: "a41c9e2c0ffee0123456789abcdef0123456789a", label: HOSTILE, proves: "The auth redirect rejects external hosts.", artifacts: [] },
      ],
    });
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer(closed))));
    const done = render(<TaskArtifacts id="task-redirect" onBack={() => undefined} />);
    await screen.findByText("The auth redirect rejects external hosts.");
    expect(done.container.querySelector("img, script")).toBeNull();
    expect(done.container.innerHTML).not.toContain("<img src=x");
    expect(done.container).toHaveTextContent(HOSTILE);
  });

  it("renders neutral muted retention metadata for pruned artifacts (retention and manual), shows 'No artifact captured' when none named, and escapes hostile values", async () => {
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer(prunedTaskArtifacts("retention", "2026-10-28T12:00:00Z")))));
    const retention = render(<TaskArtifacts id="task-redirect" onBack={() => undefined} />);
    const notice = await screen.findByText("Pruned after 30 days (not stored on this device)");
    expect(notice).toHaveClass("fv-muted", "fv-artifact-pruned");
    expect(notice).toHaveAttribute("title", "Pruned 2026-10-28T12:00:00Z (retention)");
    expect(notice.className).not.toMatch(/warn|stale|alert|danger/i);
    expect(retention.container).toHaveTextContent("log · pnpm-test-auth.log");
    expect(retention.container).toHaveTextContent("sha256:7e1c4b94a");
    expect(screen.queryByRole("alert")).toBeNull();
    retention.unmount();

    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer(prunedTaskArtifacts("manual", "2026-11-01T09:15:00Z")))));
    const manual = render(<TaskArtifacts id="task-redirect" onBack={() => undefined} />);
    const manualNotice = await screen.findByText("Pruned after 30 days (not stored on this device)");
    expect(manualNotice).toHaveClass("fv-muted", "fv-artifact-pruned");
    expect(manualNotice).toHaveAttribute("title", "Pruned 2026-11-01T09:15:00Z (manual)");
    manual.unmount();

    const noneNamed = taskArtifacts({
      checks: [
        { id: "check-1", kind: "test", task: "task-redirect", outcome: "pass", exit_code: 0, duration_ms: 4000, commit: "a41c9e2c0ffee0123456789abcdef0123456789a", artifacts: [] },
      ],
    });
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer(noneNamed))));
    const emptyArtifacts = render(<TaskArtifacts id="task-redirect" onBack={() => undefined} />);
    await screen.findByText("Check 1 of 1");
    expect(emptyArtifacts.container).toHaveTextContent("No artifact captured");
    expect(emptyArtifacts.container).not.toHaveTextContent("No check named an artifact.");
    emptyArtifacts.unmount();

    const hostilePruned = taskArtifacts({
      checks: [
        {
          id: "check-1",
          kind: "command",
          task: "task-redirect",
          outcome: "fail",
          duration_ms: 10,
          commit: "a41c9e2",
          artifacts: [
            {
              kind: "log",
              name: HOSTILE,
              hash: "sha256:deadbeef",
              pruned_at: HOSTILE,
              pruned_reason: "manual",
            },
          ],
        },
      ],
    });
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer(hostilePruned))));
    const hostile = render(<TaskArtifacts id="task-redirect" onBack={() => undefined} />);
    const hostileNotice = await screen.findByText("Pruned after 30 days (not stored on this device)");
    expect(hostileNotice).toHaveAttribute("title", `Pruned ${HOSTILE} (manual)`);
    expect(hostile.container.querySelector("img, script")).toBeNull();
    expect(hostile.container.querySelector(".fv-artifacts li > span")!.innerHTML).not.toContain("<img src=x");
    expect(hostile.container).toHaveTextContent(HOSTILE);
  });

  it("goes back to the task", async () => {
    vi.stubGlobal("fetch", vi.fn(read));
    const onBack = vi.fn();
    const user = userEvent.setup();
    render(<TaskArtifacts id="task-redirect" onBack={onBack} />);
    await user.click(await screen.findByRole("button", { name: "Task" }));
    expect(onBack).toHaveBeenCalledTimes(1);
  });

  it("opens the pinned unified diff view from Open the diff and returns to Artifacts", async () => {
    const fetch = vi.fn((input: RequestInfo | URL) => {
      const url = String(input);
      if (url.endsWith("/artifacts/diff")) return Promise.resolve(answer(taskArtifactDiff()));
      return Promise.resolve(answer(taskArtifacts()));
    });
    vi.stubGlobal("fetch", fetch);
    const user = userEvent.setup();
    render(<TaskArtifacts id="task-redirect" name="Use next in the auth redirect" onBack={() => undefined} />);
    await user.click(await screen.findByRole("button", { name: "Open the diff" }));
    const diffView = await screen.findByRole("region", { name: "Artifact diff" });
    expect(diffView).toHaveTextContent("auth/redirect.ts");
    await user.click(screen.getByRole("button", { name: "Artifacts" }));
    expect(await screen.findByRole("region", { name: "Artifacts" })).toBeVisible();
  });
});
