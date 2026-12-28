import { ApiFailure } from "../../../api/client";
import * as flow from "../flow/live/useFlow";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { MOTION } from "../../../lib/motion";
import { useUi } from "../../../product/state/ui";
import { HOSTILE, runPage, runningRunPage, taskDetail } from "./fixture";
import { RunPage } from "./RunPage";
import { RunTab } from "./RunTab";
import { REVOKE_AFTER_MS } from "../../../lib/download";
import { SAVED_ON_DEVICE, WITHHELD } from "./runExport";

const created: Blob[] = [];
let clicks: HTMLAnchorElement[] = [];

const answer = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });
/** The run read is absent by default: an older service answers 404, so the page keeps its Flow-based Planned marks. */
const noRunRead = () => Promise.resolve(answer({ code: "not_found", message: "task not found" }, 404));

beforeEach(() => {
  created.length = 0;
  clicks = [];
  vi.stubGlobal("fetch", vi.fn(noRunRead));
  URL.createObjectURL = vi.fn((blob: Blob) => { created.push(blob); return "blob:run-page"; });
  URL.revokeObjectURL = vi.fn();
  vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (this: HTMLAnchorElement) { clicks.push(this); });
  useUi.setState({ toasts: [] });
});
afterEach(() => { vi.useRealTimers(); vi.restoreAllMocks(); vi.unstubAllGlobals(); });

const toasts = () => useUi.getState().toasts.map((toast) => toast.text);

/** The page is drawn only once both of its reads answered (frame `runpage-loading`), so a test waits for its header rather
 * than asserting against the shape that stands in for it. */
const renderPage = async (element: Parameters<typeof render>[0]) => {
  const view = render(element);
  await waitFor(() => expect(view.container.querySelector(".rp-head")).not.toBeNull());
  return view;
};

/** A finished run whose checks all passed, for the green verified-proof cases (the default fixture keeps a failing check). */
const passingRun = () => runPage({ checks: runPage().checks.map((one) => ({ ...one, outcome: "pass", exit_code: 0 })) });

/** Save as file and Copy PR comment both open the panel (frame `runpage-publish-menu`); the action is then taken inside it. */
const panel = async (user: ReturnType<typeof userEvent.setup>, opener: string) => {
  await user.click(screen.getByRole("button", { name: opener }));
  return screen.getByRole("dialog", { name: "Save or copy this run" });
};
const publish = async (user: ReturnType<typeof userEvent.setup>, action: string) => {
  await user.click(within(await panel(user, action)).getByRole("button", { name: action }));
};

describe("the Run page", () => {
  it("draws the task's own records without Planned marks", async () => {
    await renderPage(<RunPage detail={taskDetail()} pull={142} />);
    expect(screen.getByRole("heading", { name: "Use next in the auth redirect" })).toBeInTheDocument();
    expect(screen.getByText("3 of 3 passed")).toBeInTheDocument();
    expect(screen.getByText("next accepts //host as a path")).toBeInTheDocument();
    expect(screen.queryByText(/Planned/)).toBeNull();
    expect(screen.queryByText(/7F3A|crew-result/)).toBeNull();
    expect(screen.getByRole("button", { name: "Verify" })).toBeEnabled();
  });

  it("puts untrusted text on the page as text", async () => {
    const { container } = await renderPage(<RunPage detail={taskDetail({ row: { ...taskDetail().row, name: HOSTILE } })} pull={null} />);
    expect(container.querySelector("img, script")).toBeNull();
  });

  it("Save as file is one click and one download: a blob and an anchor, then the URL is revoked, nothing sent", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
    await renderPage(<RunPage detail={taskDetail()} pull={142} />);
    await publish(user, "Save as file");
    expect(URL.createObjectURL).toHaveBeenCalledTimes(1);
    expect(clicks).toHaveLength(1);
    expect(clicks[0]!.download).toBe("use-next-in-the-auth-redirect-run.html");
    expect(clicks[0]!.getAttribute("href")).toBe("blob:run-page");
    const text = await created[0]!.text();
    expect(text).toContain("<!doctype html>");
    expect(text).not.toMatch(/<script/i);
    expect(toasts()).toContain("Download started");
    expect(URL.revokeObjectURL).not.toHaveBeenCalled();
    act(() => { vi.advanceTimersByTime(REVOKE_AFTER_MS); });
    expect(URL.revokeObjectURL).toHaveBeenCalledWith("blob:run-page");
    // Saving is local: the only requests are the reads that drew the page, never a write.
    for (const [url, init] of vi.mocked(fetch).mock.calls) {
      expect(String(url)).toMatch(/^\/api\/crew\/flow\/tasks\/[^/]+\/(?:run|artifacts)$/);
      expect(init?.method ?? "GET").toBe("GET");
    }
  });

  it("Copy PR comment copies the Markdown once and says to paste it yourself", async () => {
    const write = vi.fn((_text: string) => Promise.resolve());
    const user = userEvent.setup();
    Object.defineProperty(navigator, "clipboard", { value: { writeText: write }, configurable: true });
    await renderPage(<RunPage detail={taskDetail({ row: { ...taskDetail().row, name: HOSTILE } })} pull={142} />);
    await publish(user, "Copy PR comment");
    expect(write).toHaveBeenCalledTimes(1);
    const text = write.mock.calls[0]![0];
    expect(text).toContain("#142");
    expect(text).not.toMatch(/@octocat|\]\(/);
    expect(await screen.findByText(/Copied to the clipboard/)).toHaveTextContent("Paste it into a comment on pull request #142 yourself");
    // Copying is local: the only request is the read that drew the page, never a write.
    for (const [, init] of vi.mocked(fetch).mock.calls) expect(init?.method ?? "GET").toBe("GET");
  });

  it("shows a clipboard failure instead of claiming a copy", async () => {
    const user = userEvent.setup();
    Object.defineProperty(navigator, "clipboard", { value: { writeText: vi.fn(() => Promise.reject(new Error("denied"))) }, configurable: true });
    await renderPage(<RunPage detail={taskDetail()} pull={null} />);
    await publish(user, "Copy PR comment");
    expect(await screen.findByText(/Couldn.t copy/)).toBeInTheDocument();
    expect(screen.queryByText(/Copied to the clipboard/)).toBeNull();
  });

  it("a failed run says so first", async () => {
    await renderPage(<RunPage detail={taskDetail({ row: { ...taskDetail().row, state: "failed", cells: [{ stage: "checks", state: "failed", passed: 2, of: 3 }] } })} pull={null} />);
    expect(screen.getByRole("alert")).toHaveTextContent("did not pass");
    expect(screen.getByText("2 of 3 passed")).toBeInTheDocument();
  });

  it("uses the run read for the prompt, checks, not-verified lines, commit and pull request", async () => {
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer(runPage()))));
    render(<RunPage detail={taskDetail()} pull={142} />);
    expect(await screen.findByText("Return people to the page they came from. Add tests.")).toBeInTheDocument();
    expect(screen.getByText("pnpm lint")).toBeInTheDocument();
    expect(screen.getByText("pnpm test auth")).toBeInTheDocument();
    expect(screen.getByText("pass")).toBeInTheDocument();
    expect(screen.getByText("fail")).toBeInTheDocument();
    expect(screen.getAllByText("exit 0")).not.toHaveLength(0);
    expect(screen.getByText("4 s")).toBeInTheDocument();
    expect(screen.getByText("The changed files follow the style rules.")).toBeInTheDocument();
    expect(screen.getByText("The mobile app’s redirect: no check covers it.")).toBeInTheDocument();
    expect(screen.getAllByText("a41c9e2").length).toBeGreaterThan(0);
    expect(screen.getByText("#142")).toBeInTheDocument();
    expect(screen.getByText("crew/task-redirect")).toBeInTheDocument();
    expect(screen.queryByTitle("The Flow read carries the brief's purpose only")).toBeNull();
    expect(screen.queryByTitle("The Flow read carries counts, never a check")).toBeNull();
    expect(screen.getByText("No plan was reported.")).toBeInTheDocument();
    expect(screen.queryByTitle("The read has no pull request URL or head")).toBeNull();
    expect(screen.queryByText("Planned")).toBeNull();
    expect(screen.queryByTitle("Signing the result is not in the beta")).toBeNull();
    expect(screen.queryByTitle("The page is built from this device's records")).toBeNull();
    expect(screen.getByRole("button", { name: "Verify" })).toBeEnabled();
  });

  it("draws a skipped page check as the service wrote it, in the row and under Not verified", async () => {
    const limit = "A preview needs the app's browser engine, which lives in app/transport, and a decision on who serves the page and what counts as a console error.";
    const label = `preview: not run by this version. ${limit}`;
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer(runPage({
      checks: [{ label, outcome: "skipped", duration_ms: 0, proves: "The login page loads with no console errors.", commit: "a41c9e2", kind: "preview", limit }],
      not_verified: [label],
    })))));
    render(<RunPage detail={taskDetail()} pull={142} />);
    expect(await screen.findByText("skipped")).toBeInTheDocument();
    // The label carries the kind and the limit, so the row and the Not verified line read the same sentence.
    expect(screen.getAllByText(label)).toHaveLength(2);
    expect(screen.getByText("no exit code")).toBeInTheDocument();
    expect(screen.getByText("The login page loads with no console errors.")).toBeInTheDocument();
  });

  it("draws a page check's evidence on its row, an error row as the service wrote it, and nothing for older evidence", async () => {
    const error = "preview: The browser could not load the page.";
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer(runPage({
      checks: [
        { label: "preview: login page", outcome: "fail", duration_ms: 3000, proves: "The login page loads cleanly.", commit: "a41c9e2", kind: "preview", page: { kind: "preview", status: 200, console_errors: 1, first_errors: ["Uncaught TypeError: x is undefined"], truncated: false } },
        { label: "accessibility_audit: login page", outcome: "fail", duration_ms: 2000, proves: "No serious violations.", commit: "a41c9e2", kind: "accessibility_audit", page: { kind: "accessibility", violations: 2, minor: 0, moderate: 0, serious: 2, critical: 0, rules: ["color-contrast"], truncated: false } },
        { label: error, outcome: "error", duration_ms: 1000, proves: "The page loads.", commit: "a41c9e2", kind: "preview" },
        { label: "pnpm lint", outcome: "pass", exit_code: 0, duration_ms: 4000, proves: "Style.", commit: "a41c9e2" },
      ],
      not_verified: [error],
    })))));
    render(<RunPage detail={taskDetail()} pull={142} />);
    expect(await screen.findByText("Console: Uncaught TypeError: x is undefined")).toBeInTheDocument();
    expect(screen.getByText("The page answered 200.")).toBeInTheDocument();
    expect(screen.getByText("Serious 2")).toBeInTheDocument();
    expect(screen.getByText("Rules: color-contrast")).toBeInTheDocument();
    // The error row says what the service wrote, in the row and under Not verified, with no evidence lines of its own.
    expect(screen.getAllByText(error)).toHaveLength(2);
    expect(screen.getAllByLabelText("What the page check saw")).toHaveLength(2);
    expect(screen.queryByRole("button", { name: /Open image/ })).toBeNull();
  });

  it("says a value was hidden and the brief was cut beside the prompt", async () => {
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer(runPage({ prompt: { text: "A short brief.", hidden: true, truncated: true } })))));
    render(<RunPage detail={taskDetail()} pull={null} />);
    expect(await screen.findByText("A short brief.")).toBeInTheDocument();
    expect(screen.getByText(/A value was hidden because it looked like a key/)).toHaveTextContent("cut at this page’s length");
  });

  it("keeps the Flow-based page when the run read fails, with an error and Retry", async () => {
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer({ code: "internal", message: "the run could not be read" }, 500))));
    render(<RunPage detail={taskDetail()} pull={142} />);
    expect(await screen.findByRole("alert")).toHaveTextContent("Can’t read this run’s details");
    expect(screen.getByRole("alert")).toHaveTextContent("the run could not be read");
    expect(screen.getByRole("button", { name: "Retry" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Use next in the auth redirect" })).toBeInTheDocument();
    expect(screen.getByText("3 of 3 passed")).toBeInTheDocument();
  });

  it("treats a 404 as no run read and omits unbuilt placeholder rows", async () => {
    render(<RunPage detail={taskDetail()} pull={142} />);
    await waitFor(() => expect(fetch).toHaveBeenCalled());
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.queryByText("Planned")).toBeNull();
    expect(screen.queryByText(/Prompt and plan/)).toBeNull();
    expect(screen.queryByText(/Each check's command/)).toBeNull();
    expect(screen.queryByText("Return people to the page they came from. Add tests.")).toBeNull();
  });

  it("shows a withheld check's outcome, exit code and duration while its command waits for the run to finish", async () => {
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer(runningRunPage()))));
    render(<RunPage detail={taskDetail({ row: { ...taskDetail().row, state: "verifying" } })} pull={null} />);
    expect(await screen.findAllByText(WITHHELD)).toHaveLength(4);
    expect(screen.getByText("pass")).toBeInTheDocument();
    expect(screen.getByText("fail")).toBeInTheDocument();
    expect(screen.getAllByText("4 s").length).toBeGreaterThan(0);
    expect(screen.getAllByText("22 s").length).toBeGreaterThan(0);
  });

  it("draws a check that broke before the ones that passed (frame `runpage-failed`)", async () => {
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer(runPage()))));
    const { container } = render(<RunPage detail={taskDetail()} pull={142} />);
    await screen.findByText("pnpm test auth");
    const drawn = [...container.querySelectorAll(".rp-sec li code")].map((one) => one.textContent);
    expect(drawn.indexOf("pnpm test auth")).toBeLessThan(drawn.indexOf("pnpm lint"));
  });

  it("says the run page was saved on this device in the PR comment, and never the path", async () => {
    const write = vi.fn((_text: string) => Promise.resolve());
    const user = userEvent.setup();
    Object.defineProperty(navigator, "clipboard", { value: { writeText: write }, configurable: true });
    await renderPage(<RunPage detail={taskDetail()} pull={142} />);
    await publish(user, "Copy PR comment");
    expect(write.mock.calls[0]![0]).not.toContain(SAVED_ON_DEVICE);
    await publish(user, "Save as file");
    await publish(user, "Copy PR comment");
    expect(write).toHaveBeenCalledTimes(2);
    expect(write.mock.calls[1]![0]).toContain(SAVED_ON_DEVICE);
    expect(write.mock.calls[1]![0]).not.toMatch(/[A-Za-z]:\\|\/Users\/|\/home\//);
  });
});

describe("Verify signed proof (frame `runpage-verify`)", () => {
  it("shows green Run proof: Verified on this device (signed at {time}) when the service verifies the proof", async () => {
    const user = userEvent.setup();
    vi.stubGlobal("fetch", vi.fn((url: string, init?: RequestInit) => {
      if (init?.method === "POST" && String(url).endsWith("/api/crew/flow/runs/task-redirect/verify")) {
        return Promise.resolve(answer({ status: "verified", signed_at: "2026-11-07T14:58:00Z" }));
      }
      return Promise.resolve(answer(passingRun()));
    }));
    await renderPage(<RunPage detail={taskDetail()} pull={142} currentHead="a41c9e2" />);
    await user.click(screen.getByRole("button", { name: "Verify" }));
    const status = await screen.findByText("Run proof: Verified on this device (signed at 2026-11-07 14:58 UTC)");
    expect(status).toHaveClass("rp-verify-ok");
    expect(screen.getByText("Return people to the page they came from. Add tests.")).toBeInTheDocument();
  });

  it("shows red Proof does not match on mismatch without blocking reading", async () => {
    const user = userEvent.setup();
    vi.stubGlobal("fetch", vi.fn((url: string, init?: RequestInit) => {
      if (init?.method === "POST" && String(url).endsWith("/verify")) {
        return Promise.resolve(answer({ status: "mismatch", signed_at: null }));
      }
      return Promise.resolve(answer(runPage()));
    }));
    await renderPage(<RunPage detail={taskDetail()} pull={142} />);
    await user.click(screen.getByRole("button", { name: "Verify" }));
    const status = await screen.findByText("Proof does not match");
    expect(status).toHaveClass("rp-verify-bad");
    expect(screen.getByText("pnpm lint")).toBeInTheDocument();
  });

  it("shows muted Not signed on this device when unsigned or on 404", async () => {
    const user = userEvent.setup();
    vi.stubGlobal("fetch", vi.fn((url: string, init?: RequestInit) => {
      if (init?.method === "POST" && String(url).endsWith("/verify")) {
        return Promise.resolve(answer({ status: "unsigned", signed_at: null }));
      }
      return Promise.resolve(answer(runPage()));
    }));
    await renderPage(<RunPage detail={taskDetail()} pull={142} />);
    await user.click(screen.getByRole("button", { name: "Verify" }));
    const status = await screen.findByText("Not signed on this device");
    expect(status).toHaveClass("rp-muted");

    vi.stubGlobal("fetch", vi.fn((url: string, init?: RequestInit) => {
      if (init?.method === "POST" && String(url).endsWith("/verify")) {
        return Promise.resolve(answer({ code: "not_found", message: "No such route." }, 404));
      }
      return Promise.resolve(answer(runPage()));
    }));
    await user.click(screen.getByRole("button", { name: "Verify" }));
    expect(await screen.findByText("Not signed on this device")).toHaveClass("rp-muted");
  });

  it("never blocks reading while verifying or when verify fails", async () => {
    const user = userEvent.setup();
    let resolveVerify: (value: Response) => void = () => {};
    vi.stubGlobal("fetch", vi.fn((url: string, init?: RequestInit) => {
      if (init?.method === "POST" && String(url).endsWith("/verify")) {
        return new Promise<Response>((resolve) => { resolveVerify = resolve; });
      }
      return Promise.resolve(answer(runPage()));
    }));
    await renderPage(<RunPage detail={taskDetail()} pull={142} />);
    await user.click(screen.getByRole("button", { name: "Verify" }));
    expect(screen.getByRole("button", { name: "Verify" })).toBeDisabled();
    expect(screen.getByText("pnpm lint")).toBeInTheDocument();
    resolveVerify(answer({ code: "internal", message: "Verify check failed." }, 500));
    expect(await screen.findByText("Verify check failed.")).toHaveClass("rp-verify-bad");
    expect(screen.getByText("pnpm lint")).toBeInTheDocument();
  });

  it("clears previous verified status when a retry verify fails", async () => {
    const user = userEvent.setup();
    let shouldFail = false;
    vi.stubGlobal("fetch", vi.fn((url: string, init?: RequestInit) => {
      if (init?.method === "POST" && String(url).endsWith("/verify")) {
        return shouldFail
          ? Promise.resolve(answer({ code: "internal", message: "Verify retry failed." }, 500))
          : Promise.resolve(answer({ status: "verified", signed_at: "2026-11-07T14:58:00Z" }));
      }
      return Promise.resolve(answer(passingRun()));
    }));
    await renderPage(<RunPage detail={taskDetail()} pull={142} currentHead="a41c9e2" />);
    await user.click(screen.getByRole("button", { name: "Verify" }));
    expect(await screen.findByText("Run proof: Verified on this device (signed at 2026-11-07 14:58 UTC)")).toHaveClass("rp-verify-ok");

    shouldFail = true;
    await user.click(screen.getByRole("button", { name: "Verify" }));
    expect(await screen.findByText("Verify retry failed.")).toHaveClass("rp-verify-bad");
    expect(screen.queryByText(/Verified/)).toBeNull();
  });

  it("aborts and ignores in-flight verify responses when switching tasks", async () => {
    const user = userEvent.setup();
    let resolveTaskA: (value: Response) => void = () => {};
    let verifySignal: AbortSignal | undefined;
    vi.stubGlobal("fetch", vi.fn((url: string, init?: RequestInit) => {
      if (init?.method === "POST" && String(url).endsWith("/verify")) {
        verifySignal = init.signal ?? undefined;
        return new Promise<Response>((resolve) => { resolveTaskA = resolve; });
      }
      return Promise.resolve(answer(runPage({ task: String(url).includes("task-a") ? "task-a" : "task-b" })));
    }));
    const taskA = taskDetail({ row: { ...taskDetail().row, id: "task-a" } });
    const taskB = taskDetail({ row: { ...taskDetail().row, id: "task-b" } });
    const { rerender } = render(<RunPage detail={taskA} pull={142} />);
    await screen.findByText("pnpm lint");

    await user.click(screen.getByRole("button", { name: "Verify" }));
    expect(verifySignal?.aborted).toBe(false);

    rerender(<RunPage detail={taskB} pull={142} />);
    expect(verifySignal?.aborted).toBe(true);
    expect(await screen.findByRole("button", { name: "Verify" })).toBeEnabled();

    await act(async () => {
      resolveTaskA(answer({ status: "verified", signed_at: "2026-11-07T14:58:00Z" }));
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(screen.queryByText(/Verified/)).toBeNull();
    expect(screen.queryByRole("status")).toBeNull();
  });
});

describe("opening a saved run page from another device (frame `runpage-other-device`)", () => {
  it("renders read-only snapshot with muted banner and disabled live actions when task_id is absent", async () => {
    const savedDetail = taskDetail({ row: { ...taskDetail().row, id: "" } });
    const savedRun = runPage({
      task: "",
      pull: { number: 142, branch: "crew/task-redirect", commit: "a41c9e2", url: "https://forge.example/acme/app/pull/142", head: `a41c9e2${"0".repeat(33)}` },
    });
    render(
      <RunPage
        detail={savedDetail}
        savedRun={savedRun}
        fromSavedFile
        pull={142}
        currentHead={`e7d03bb${"1".repeat(33)}`}
      />,
    );
    expect(screen.getByText("Opened from a saved file · live task not on this device")).toHaveClass("rp-other-device");
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByText("Return people to the page they came from. Add tests.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Verify" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Verify" })).toHaveAttribute("title", "Live task not on this device");
    expect(screen.getByRole("button", { name: "Run the checks again" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Run the checks again" })).toHaveAttribute("title", "Live task not on this device");
    expect(screen.getByRole("button", { name: "Save as file" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Copy PR comment" })).toBeEnabled();
    expect(fetch).not.toHaveBeenCalled();
  });

  it("shows the saved snapshot without an error alert when the live task is 404 on this device", async () => {
    vi.stubGlobal("fetch", vi.fn(noRunRead));
    render(
      <RunTab
        task="task-other-device"
        pull={142}
        saved={{ detail: taskDetail({ row: { ...taskDetail().row, id: "task-other-device" } }), run: runPage({ task: "task-other-device" }) }}
      />,
    );
    expect(await screen.findByText("Opened from a saved file · live task not on this device")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByText("pnpm lint")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Verify" })).toBeDisabled();
  });
});

// A stalled fetch still aborts on unmount, releasing its shared Crew request slot for the next test.
const stalledRead = (_url: string, { signal }: RequestInit) => new Promise<Response>((_, reject) => {
  const abort = () => reject(new DOMException("Aborted", "AbortError"));
  if (signal?.aborted) abort();
  else signal?.addEventListener("abort", abort, { once: true });
});

describe("the Run tab while it reads (frame `runpage-loading`)", () => {
  it("draws no page for the first 400 ms, then the shape with the proof being checked", () => {
    vi.useFakeTimers();
    vi.stubGlobal("fetch", vi.fn(stalledRead));
    const { container } = render(<RunTab task="task-redirect" pull={142} />);
    // The label is read at once; the page itself is not drawn before the wait, so a quick read does not flash.
    expect(screen.getByRole("status")).toHaveTextContent("Reading the run");
    expect(container.querySelectorAll(".rp-skel")).toHaveLength(0);
    expect(screen.queryByText("Signed proof")).toBeNull();
    act(() => { vi.advanceTimersByTime(MOTION.wait); });
    expect(container.querySelectorAll(".rp-skel").length).toBeGreaterThan(0);
    expect(screen.getByText("Signed proof")).toBeInTheDocument();
    expect(screen.getByText("Checking…")).toBeInTheDocument();
    // The labels that do not change stay, and no control the page cannot answer yet is drawn.
    expect(screen.getByText("On this device. Nothing is uploaded.")).toBeInTheDocument();
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("keeps its shape while a quick task read waits on a slow run read", async () => {
    vi.useFakeTimers();
    // The task read answers at once; the run read never does. The page is built from both, so the shape stands in for it.
    vi.stubGlobal("fetch", vi.fn((url: string, init: RequestInit) => String(url).endsWith("/run") ? stalledRead(url, init) : Promise.resolve(answer(taskDetail()))));
    const { container } = render(<RunTab task="task-redirect" pull={142} />);
    await act(async () => { await vi.advanceTimersByTimeAsync(1); });
    act(() => { vi.advanceTimersByTime(MOTION.wait); });
    expect(container.querySelectorAll(".rp-skel").length).toBeGreaterThan(0);
    // No page yet: none of its claims stand before the run read answers.
    expect(screen.queryByText("No check result yet.")).toBeNull();
    expect(screen.queryByRole("heading", { name: "Checks" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Save as file" })).toBeNull();
  });

  it("keeps one 400 ms wait across both reads, so the shape does not restart when the page takes over", async () => {
    vi.useFakeTimers();
    let answerTask: (value: Response) => void = () => {};
    const taskRead = new Promise<Response>((resolve) => { answerTask = resolve; });
    // The task read answers by hand; the run read never does, so the page asks for the shape again for its own read.
    vi.stubGlobal("fetch", vi.fn((url: string, init: RequestInit) => String(url).endsWith("/run") ? stalledRead(url, init) : taskRead));
    const { container } = render(<RunTab task="task-redirect" pull={142} />);
    act(() => { vi.advanceTimersByTime(MOTION.wait + 200); });
    expect(container.querySelectorAll(".rp-skel").length).toBeGreaterThan(0);
    await act(async () => { answerTask(answer(taskDetail())); await Promise.resolve(); await Promise.resolve(); });
    // The wait belongs to the tab and is not restarted by the swap, so the shape stays drawn past 400 ms.
    expect(container.querySelectorAll(".rp-skel").length).toBeGreaterThan(0);
    expect(screen.queryByText("No check result yet.")).toBeNull();
  });

  it("draws the page itself, and no skeleton at all, when the read answers inside the wait", async () => {
    vi.useFakeTimers();
    vi.stubGlobal("fetch", vi.fn((url: string) => Promise.resolve(answer(String(url).endsWith("/run") ? runPage() : taskDetail()))));
    const { container } = render(<RunTab task="task-redirect" pull={142} />);
    await act(async () => { await vi.advanceTimersByTimeAsync(1); });
    expect(screen.getByRole("heading", { name: "Use next in the auth redirect" })).toBeInTheDocument();
    expect(container.querySelectorAll(".rp-skel")).toHaveLength(0);
    act(() => { vi.advanceTimersByTime(MOTION.wait); });
    expect(container.querySelectorAll(".rp-skel")).toHaveLength(0);
  });
});

it.each([403, 404])("retires retained evidence on a failed live read (%i) but allows a saved snapshot", async (status) => {
  const detail = taskDetail();
  detail.findings[0]!.evidence = "Saved review observation";
  const original = flow.useRunPage;
  let denied = false;
  const data = runPage();
  vi.spyOn(flow, "useRunPage").mockImplementation((id) => {
    const state = original(id, false);
    return denied
      ? { ...state, data, status: "error", error: new ApiFailure("not_found", "Unavailable", status) }
      : { ...state, data, status: "ready", error: null };
  });
  const view = await renderPage(<RunPage detail={detail} />);
  expect(screen.getByText("Saved review observation")).toBeVisible();
  await userEvent.setup().click(screen.getByRole("button", { name: "Show finding · f1" }));
  expect(screen.getByText(detail.findings[0]!.claim).closest("li")).toHaveFocus();
  denied = true;
  view.rerender(<RunPage detail={detail} />);
  expect(screen.queryByText("Saved review observation")).toBeNull();
  view.rerender(<RunPage detail={detail} savedRun={data} fromSavedFile liveTaskAbsent />);
  expect(screen.getByText("Saved review observation")).toBeVisible();
});
