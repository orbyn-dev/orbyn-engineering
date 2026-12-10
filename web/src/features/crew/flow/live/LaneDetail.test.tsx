import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { HOSTILE_MARKERS } from "../../../../../mock/hostile";
import type { FlowLaneDetail } from "../../../../generated/FlowLaneDetail";
import { useConnection } from "../../../../product/state/connection";
import { HOSTILE } from "../../runpage/fixture";
import { flowApi } from "./api";
import { LaneDetail } from "./LaneDetail";
import { validateDismissReason } from "./LaneFindingRow";
import { when } from "./model";

const answer = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });

const COMMIT = "a41c9e2c0ffee0123456789abcdef0123456789a";
const BASE = "0b1e5f00c0ffee0123456789abcdef0123456789b";

const laneDetail = (over: Partial<FlowLaneDetail> = {}): FlowLaneDetail => ({
  crew: "crew-redirect",
  task: "task-redirect",
  lane: {
    lane: "security",
    group: "security",
    task: "task-redirect-sec",
    round: 2,
    state: "passed",
    engine: "codex",
    model: "GPT-5.5",
    findings: 4,
    confirmed: 1,
    unconfirmed: 1,
    tier: "lead",
    commit: COMMIT,
    same_engine: false,
    same_engine_allowed_by: null,
  },
  given: {
    purpose: "Use next when it points inside the app",
    commit: COMMIT,
    checks_passed: 2,
    checks_of: 3,
    diff: {
      base: BASE,
      files: [{ path: "auth/redirect.ts", status: "modified", added: 12, removed: 3 }],
      files_total: 1,
      added: 12,
      removed: 3,
      truncated: false,
    },
    diff_absent: null,
    read_only_checkout: true,
    author_transcript_shared: false,
  },
  rule: {
    by_rule: true,
    locked: true,
    when_paths: ["**/auth/**", "**/keys/**"],
    rules: [
      {
        title: "security",
        source_path: ".orbyn/crew.json",
        locked: true,
        when_paths: ["**/auth/**", "**/keys/**"],
      },
    ],
  },
  rule_absent: null,
  findings: [
    {
      id: "f-unconfirmed",
      lane: "security",
      round: 1,
      severity: "low",
      path: "auth/login.ts",
      line: 12,
      claim: "Missing state check",
      evidence: "12  const next = url.searchParams.get('next');",
      check: "unconfirmed",
      status: "open",
      blocks: false,
      fix_task: null,
    },
    {
      id: "f-confirmed",
      lane: "security",
      round: 2,
      severity: "high",
      path: "auth/redirect.ts",
      line: 41,
      claim: "Allows //evil.com redirect",
      evidence: "41  return Response.redirect(next);",
      check: "confirmed",
      status: "open",
      blocks: true,
      fix_task: "task-fix-1",
    },
    {
      id: "f-dismissed",
      lane: "security",
      round: 1,
      severity: "medium",
      path: "auth/logout.ts",
      line: 9,
      claim: "Logout redirects without host check",
      evidence: "9  redirect(returnTo);",
      check: "confirmed",
      status: "dismissed",
      blocks: false,
      fix_task: null,
    },
    {
      id: "f-unchecked",
      lane: "security",
      round: 2,
      severity: "low",
      path: "auth/session.ts",
      line: 5,
      claim: "Cookie flag not set",
      evidence: "",
      check: "unchecked",
      status: "open",
      blocks: false,
      fix_task: null,
    },
  ],
  truncated: false,
  ...over,
});

beforeEach(() => {
  useConnection.setState({ remote: false });
  window.location.hash = "";
  vi.stubGlobal("__ORBYN_PREVIEWS__", true);
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("LaneDetail", () => {
  it("asks for the lane path route and shows a loading state", async () => {
    const fetch = vi.fn((_input: RequestInfo | URL, _init?: RequestInit) => new Promise<Response>(() => undefined));
    vi.stubGlobal("fetch", fetch);
    render(<LaneDetail id="task/one two" lane="security" name="Use next" onBack={() => undefined} />);
    expect(screen.getByRole("status")).toHaveTextContent("Reading this reviewer lane");
    await waitFor(() => expect(fetch).toHaveBeenCalledTimes(1));
    expect(fetch.mock.calls[0]![0]).toBe("/api/crew/flow/tasks/task%2Fone%20two/lanes/security");
  });

  it("renders lane-anatomy, lane-rules, Author transcript not shared, and finding lifecycle pills with zero mutation before confirmation", async () => {
    const fetch = vi.fn((_input: RequestInfo | URL, _init?: RequestInit) => Promise.resolve(answer(laneDetail())));
    vi.stubGlobal("fetch", fetch);
    const onBack = vi.fn();
    const user = userEvent.setup();
    render(<LaneDetail id="task-redirect" lane="security" name="Use next" onBack={onBack} />);

    const view = await screen.findByRole("region", { name: "Lane security" });
    const anatomy = within(view).getByRole("region", { name: "Lane anatomy" });
    expect(anatomy).toHaveTextContent("security");
    expect(anatomy).toHaveTextContent("passed");
    expect(anatomy).toHaveTextContent("codex · GPT-5.5");
    expect(anatomy).toHaveTextContent("lead tier");
    expect(anatomy).toHaveTextContent("Different engine from the author");
    expect(anatomy).toHaveTextContent("read a41c9e2");
    expect(anatomy).toHaveTextContent("Read-only checkout");
    expect(anatomy).toHaveTextContent("Use next when it points inside the app");
    expect(anatomy).toHaveTextContent("1 file · +12 −3");
    expect(anatomy).toHaveTextContent("0b1e5f0");
    expect(anatomy).toHaveTextContent("2 of 3 checks passed");
    expect(anatomy).toHaveTextContent("Author transcript not shared");

    const rules = within(view).getByRole("region", { name: "Lane rules" });
    expect(rules).toHaveTextContent("security");
    expect(rules).toHaveTextContent(".orbyn/crew.json");
    expect(rules).toHaveTextContent("Locked");
    expect(rules).toHaveTextContent("**/auth/**, **/keys/**");

    const findings = within(view).getByRole("region", { name: "Lane findings" });
    const items = within(findings).getAllByRole("listitem");
    expect(items).toHaveLength(4);

    // Unconfirmed: muted pill, does not block
    expect(items[0]).toHaveTextContent("low");
    expect(items[0]).toHaveTextContent("Missing state check");
    expect(items[0]).toHaveTextContent("auth/login.ts:12");
    expect(items[0]).toHaveTextContent("12 const next = url.searchParams.get('next');");
    expect(items[0]).toHaveTextContent("round 1 · Open · Does not block");
    const unconfirmedPill = within(items[0]!).getByText("Unconfirmed");
    expect(unconfirmedPill).toHaveClass("fv-st");
    expect(unconfirmedPill).not.toHaveClass("fv-st-err");

    // Confirmed: red pill, blocks / loops back to Build
    expect(items[1]).toHaveTextContent("high");
    expect(items[1]).toHaveTextContent("Allows //evil.com redirect");
    expect(items[1]).toHaveTextContent("auth/redirect.ts:41");
    expect(items[1]).toHaveTextContent("round 2 · Open · Blocks · loops back to Build");
    const confirmedPill = within(items[1]!).getByText("Confirmed");
    expect(confirmedPill).toHaveClass("fv-st", "fv-st-err");

    // Dismissed: muted pill, resolved, no dismiss trigger
    expect(items[2]).toHaveTextContent("Dismissed");
    expect(items[2]).toHaveTextContent("round 1 · Dismissed · Resolved");
    const dismissedPill = within(items[2]!).getByText("Dismissed", { selector: "span.fv-st" });
    expect(dismissedPill).toHaveClass("fv-st");
    expect(dismissedPill).not.toHaveClass("fv-st-err");
    expect(within(items[2]!).queryByRole("button", { name: "Mark as not a problem" })).toBeNull();

    // Not checked yet: muted pill
    const uncheckedPill = within(items[3]!).getByText("Not checked yet");
    expect(uncheckedPill).toHaveClass("fv-st");
    expect(uncheckedPill).not.toHaveClass("fv-st-err");

    // Clicking "Mark as not a problem" opens the confirmation dialog without sending any POST before confirm.
    expect(within(findings).getAllByRole("button", { name: "Mark as not a problem" })).toHaveLength(3);
    expect(screen.queryByRole("button", { name: /commit|add|remove|edit/i })).toBeNull();
    await user.click(within(items[1]!).getByRole("button", { name: "Mark as not a problem" }));
    expect(await screen.findByRole("heading", { name: "Mark as not a problem?" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(fetch).toHaveBeenCalledTimes(1);

    await user.click(within(view).getByRole("button", { name: "Task" }));
    expect(onBack).toHaveBeenCalledTimes(1);
  });

  it("draws diff_absent and rule_absent reasons when diff or rule cannot be read", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(() =>
        Promise.resolve(
          answer(
            laneDetail({
              given: {
                purpose: "Fix parser",
                commit: null,
                checks_passed: null,
                checks_of: null,
                diff: null,
                diff_absent: "no_commit",
                read_only_checkout: true,
                author_transcript_shared: false,
              },
              rule: null,
              rule_absent: "no_base",
              findings: [],
            }),
          ),
        ),
      ),
    );
    render(<LaneDetail id="task-redirect" lane="security" onBack={() => undefined} />);
    const view = await screen.findByRole("region", { name: "Lane security" });
    expect(view).toHaveTextContent("This lane has no recorded commit yet, so there is no change to read.");
    expect(view).toHaveTextContent("No checks recorded");
    expect(view).toHaveTextContent("The commit this task started from is not recorded, so the repository’s rules cannot be read.");
    expect(view).toHaveTextContent("No findings.");
  });

  it("renders a 404 without an alert error state", async () => {
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer({ code: "not_found", message: "lane not found" }, 404))));
    render(<LaneDetail id="task-redirect" lane="security" onBack={() => undefined} />);
    expect(await screen.findByText("This lane isn’t available")).toBeVisible();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("shows an error state on failure and retries on Retry", async () => {
    const fetch = vi
      .fn<() => Promise<Response>>()
      .mockResolvedValueOnce(answer({ code: "unavailable", message: "Service busy." }, 503))
      .mockResolvedValueOnce(answer(laneDetail()));
    vi.stubGlobal("fetch", fetch);
    const user = userEvent.setup();
    render(<LaneDetail id="task-redirect" lane="security" onBack={() => undefined} />);
    expect(await screen.findByText("Can’t read this lane")).toBeVisible();
    expect(screen.getByText("Service busy.")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("region", { name: "Lane anatomy" })).toBeVisible();
    expect(fetch).toHaveBeenCalledTimes(2);
  });

  it("escapes hostile text and never renders uncontracted HOSTILE_MARKERS in text or attributes", async () => {
    const base = laneDetail();
    const hostilePayload = {
      ...base,
      lane: { ...base.lane, thread: HOSTILE_MARKERS[3], worktree: HOSTILE_MARKERS[4], tokens: HOSTILE_MARKERS[5], level: HOSTILE_MARKERS[6] },
      given: { ...base.given, purpose: HOSTILE },
      rule: {
        by_rule: true,
        locked: false,
        when_paths: [HOSTILE],
        rules: [{ title: HOSTILE, source_path: ".orbyn/crew.json", locked: false, when_paths: [HOSTILE] }],
      },
      findings: [
        {
          ...base.findings[0]!,
          claim: HOSTILE,
          evidence: HOSTILE,
          dismissed: { reason: HOSTILE, at: 1794060600 },
          status: "dismissed",
          body: HOSTILE_MARKERS[0],
          text: HOSTILE_MARKERS[1],
          value: HOSTILE_MARKERS[2],
        },
      ],
      worker_branch: HOSTILE,
      worker_thread_id: "thread-w",
      worker_thread_title: HOSTILE,
      lane_thread_id: "thread-l",
      lane_thread_title: HOSTILE,
      route: {
        engine: "codex",
        model: "GPT-5.5",
        tier: "lead",
        rejected: [{ engine: "claude", why: "same_engine_refused", reason: HOSTILE }],
      },
    };
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer(hostilePayload))));
    const view = render(<LaneDetail id="task-redirect" lane="security" onBack={() => undefined} />);
    const region = await screen.findByRole("region", { name: "Lane security" });
    expect(region).toHaveTextContent(HOSTILE);
    expect(view.container.querySelector("script, img")).toBeNull();
    for (const marker of HOSTILE_MARKERS) {
      expect(document.body.innerHTML, marker).not.toContain(marker);
    }
  });

  it("renders security Author’s run vs Security review run split, branch truncation, thread navigation, and route rejections", async () => {
    const longBranch = "crew/very-long-worker-branch-name-that-should-truncate-with-tooltip";
    vi.stubGlobal(
      "fetch",
      vi.fn(() =>
        Promise.resolve(
          answer(
            laneDetail({
              worker_branch: longBranch,
              worker_thread_id: "t-worker-1",
              worker_thread_title: "Author implementation thread",
              lane_thread_id: "t-lane-1",
              lane_thread_title: "Security review thread",
              route: {
                engine: "codex",
                model: "GPT-5.5",
                tier: "lead",
                rejected: [
                  { engine: "claude", why: "same_engine_refused", reason: "Author used claude." },
                  { engine: "opencode", why: "tier_below_lead", reason: "Model tier is worker." },
                ],
              },
            }),
          ),
        ),
      ),
    );
    const user = userEvent.setup();
    render(<LaneDetail id="task-redirect" lane="security" name="Use next" onBack={() => undefined} />);

    const anatomy = await screen.findByRole("region", { name: "Lane anatomy" });
    const authorRun = within(anatomy).getByLabelText("Author’s run");
    expect(authorRun).toHaveTextContent("Different from reviewer");
    const branchEl = within(authorRun).getByText(longBranch);
    expect(branchEl).toHaveAttribute("title", longBranch);
    expect(branchEl).toHaveClass("fv-branch-trunc");

    const workerLink = within(authorRun).getByRole("link", { name: /Author implementation thread/ });
    expect(workerLink).toHaveAttribute("href", "#/threads/t-worker-1");

    const secRun = within(anatomy).getByLabelText("Security review run");
    expect(secRun).toHaveTextContent("codex · GPT-5.5");
    expect(secRun).toHaveTextContent("Read-only at a41c9e2");
    const laneLink = within(secRun).getByRole("link", { name: /Security review thread/ });
    expect(laneLink).toHaveAttribute("href", "#/threads/t-lane-1");

    const routeRegion = screen.getByRole("region", { name: "Route" });
    expect(routeRegion).toHaveTextContent("codex");
    expect(routeRegion).toHaveTextContent("GPT-5.5");
    expect(routeRegion).toHaveTextContent("lead");
    expect(routeRegion).toHaveTextContent("Rejected");
    expect(routeRegion).toHaveTextContent("claude");
    expect(routeRegion).toHaveTextContent("same engine refused");
    expect(routeRegion).toHaveTextContent("Author used claude.");
    expect(routeRegion).toHaveTextContent("opencode");
    expect(routeRegion).toHaveTextContent("tier below lead");
    expect(routeRegion).toHaveTextContent("Model tier is worker.");

    await user.click(workerLink);
    expect(window.location.hash).toBe("#/threads/t-worker-1");
    await user.click(laneLink);
    expect(window.location.hash).toBe("#/threads/t-lane-1");
  });

  it("falls back to Open worker’s thread and Open lane’s thread labels when thread titles are absent", async () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(() =>
        Promise.resolve(
          answer(
            laneDetail({
              lane: { ...laneDetail().lane, lane: "Correctness", group: "code" },
              worker_thread_id: "t-w-fallback",
              worker_thread_title: null,
              lane_thread_id: "t-l-fallback",
              lane_thread_title: null,
              worker_branch: "crew/fix-branch",
            }),
          ),
        ),
      ),
    );
    render(<LaneDetail id="task-redirect" lane="Correctness" onBack={() => undefined} />);
    const anatomy = await screen.findByRole("region", { name: "Lane anatomy" });
    expect(within(anatomy).getByRole("link", { name: "Open worker's thread" })).toHaveAttribute("href", "#/threads/t-w-fallback");
    expect(within(anatomy).getByRole("link", { name: "Open lane's thread" })).toHaveAttribute("href", "#/threads/t-l-fallback");
    expect(within(anatomy).getByText("crew/fix-branch")).toHaveAttribute("title", "crew/fix-branch");
  });

  it("copies full finding.commit SHA via clipboard and reports clipboard unavailability cleanly", async () => {
    const user = userEvent.setup();
    const writeText = vi.fn().mockResolvedValueOnce(undefined).mockRejectedValueOnce(new Error("denied"));
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    vi.stubGlobal(
      "fetch",
      vi.fn(() =>
        Promise.resolve(
          answer(
            laneDetail({
              findings: [{ ...laneDetail().findings[1]!, commit: COMMIT }],
            }),
          ),
        ),
      ),
    );
    render(<LaneDetail id="task-redirect" lane="security" onBack={() => undefined} />);
    const copyBtn = await screen.findByRole("button", { name: "Copy commit a41c9e2" });
    await user.click(copyBtn);
    expect(writeText).toHaveBeenCalledWith(COMMIT);
    expect(await screen.findByRole("button", { name: "Copied commit a41c9e2" })).toHaveTextContent("Copied");

    await user.click(screen.getByRole("button", { name: "Copied commit a41c9e2" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t copy. The clipboard is unavailable.");
  });

  it("displays dismissal badge, reason, and formatted timestamp on already-dismissed findings", async () => {
    const dismissedAt = 1794060600;
    vi.stubGlobal(
      "fetch",
      vi.fn(() =>
        Promise.resolve(
          answer(
            laneDetail({
              findings: [
                {
                  ...laneDetail().findings[2]!,
                  dismissed: { reason: "False positive in test fixture.", at: dismissedAt },
                },
              ],
            }),
          ),
        ),
      ),
    );
    render(<LaneDetail id="task-redirect" lane="security" onBack={() => undefined} />);
    const findings = await screen.findByRole("region", { name: "Lane findings" });
    expect(findings).toHaveTextContent("Dismissed");
    expect(findings).toHaveTextContent(`Dismissed ${when(new Date(dismissedAt * 1000).toISOString())}`);
    expect(findings).toHaveTextContent("False positive in test fixture.");
    expect(within(findings).queryByRole("button", { name: "Mark as not a problem" })).toBeNull();
  });

  it("disables Mark as not a problem for remote viewers, browser tabs without desktop shell, and finding_check findings", async () => {
    useConnection.setState({ remote: true });
    const base = laneDetail({
      findings: [
        { ...laneDetail().findings[1]!, id: "f-normal" },
        { ...laneDetail().findings[1]!, id: "f-check", lane: "finding_check", check: "finding_check" },
      ],
    });
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer(base))));
    const view = render(<LaneDetail id="task-redirect" lane="security" onBack={() => undefined} />);
    const btnsRemote = await screen.findAllByRole("button", { name: "Mark as not a problem" });
    expect(btnsRemote[0]).toBeDisabled();
    expect(btnsRemote[0]).toHaveAttribute("title", "Not available from another computer");

    useConnection.setState({ remote: false });
    vi.stubGlobal("__ORBYN_PREVIEWS__", false);
    view.rerender(<LaneDetail id="task-redirect" lane="security" name="trigger" onBack={() => undefined} />);
    const btnsNoDesktop = screen.getAllByRole("button", { name: "Mark as not a problem" });
    expect(btnsNoDesktop[0]).toBeDisabled();
    expect(btnsNoDesktop[0]).toHaveAttribute("title", "Desktop required");

    vi.stubGlobal("__ORBYN_PREVIEWS__", true);
    view.rerender(<LaneDetail id="task-redirect" lane="security" name="local" onBack={() => undefined} />);
    const btnsLocal = screen.getAllByRole("button", { name: "Mark as not a problem" });
    expect(btnsLocal[0]).toBeEnabled();
    expect(btnsLocal[1]).toBeDisabled();
    expect(btnsLocal[1]).toHaveAttribute("title", "Finding check findings cannot be dismissed.");
  });

  it("confirms finding dismissal with optional single-line reason, guards double-submit, preserves reason on error, and reloads on success", async () => {
    const initial = laneDetail({
      findings: [{ ...laneDetail().findings[1]!, id: "sha256:" + "a".repeat(64) }],
    });
    const dismissedAt = 1794060600;
    const afterDismiss = laneDetail({
      findings: [
        {
          ...initial.findings[0]!,
          status: "dismissed",
          check: "unchecked",
          blocks: false,
          dismissed: { reason: "Safe after middleware guard.", at: dismissedAt },
        },
      ],
    });
    let releasePost!: () => void;
    const postGate = new Promise<void>((resolve) => {
      releasePost = resolve;
    });
    const fetch = vi
      .fn<() => Promise<Response>>()
      .mockResolvedValueOnce(answer(initial))
      .mockResolvedValueOnce(answer({ code: "invalid", message: "Could not save dismissal." }, 500))
      .mockImplementationOnce(async () => {
        await postGate;
        return answer({
          task: "task-redirect",
          finding: initial.findings[0]!.id,
          lane: "security",
          dismissal: { reason: "Safe after middleware guard.", at: dismissedAt },
        });
      })
      .mockResolvedValueOnce(answer(afterDismiss));
    vi.stubGlobal("fetch", fetch);

    const onChanged = vi.fn().mockResolvedValue(undefined);
    const user = userEvent.setup();
    render(<LaneDetail id="task-redirect" lane="security" onBack={() => undefined} onChanged={onChanged} />);

    await user.click(await screen.findByRole("button", { name: "Mark as not a problem" }));
    const dialog = screen.getByRole("dialog");
    expect(within(dialog).getByRole("heading", { name: "Mark as not a problem?" })).toBeVisible();
    expect(dialog).toHaveTextContent(
      "“Mark as not a problem” is yours to use; it takes the finding off the gate and records that you did.",
    );

    const input = within(dialog).getByRole("textbox", { name: "Reason (optional)" });
    expect(input).toHaveAttribute("maxlength", "200");

    // Rejects over-limit input client-side without sending a request or clearing input
    const overLimit = "x".repeat(201);
    fireEvent.change(input, { target: { value: overLimit } });
    await user.click(within(dialog).getByRole("button", { name: "Mark as not a problem" }));
    expect(within(dialog).getByRole("alert")).toHaveTextContent("Keep the reason to 200 characters or fewer.");
    expect(input).toHaveValue(overLimit);
    expect(fetch).toHaveBeenCalledTimes(1);

    // API failure keeps typed reason intact and shows inline alert
    await user.clear(input);
    await user.type(input, "Safe after middleware guard.");
    await user.click(within(dialog).getByRole("button", { name: "Mark as not a problem" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Could not save dismissal.");
    expect(input).toHaveValue("Safe after middleware guard.");
    expect(onChanged).not.toHaveBeenCalled();

    // Double-click while in flight sends only one POST, then reloads and notifies parent
    await user.dblClick(within(dialog).getByRole("button", { name: "Mark as not a problem" }));
    releasePost();

    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(onChanged).toHaveBeenCalledTimes(1);
    expect(await screen.findByText("Safe after middleware guard.", { exact: false })).toBeVisible();
    expect(fetch).toHaveBeenCalledTimes(4);
    const [postUrl, postInit] = fetch.mock.calls[2]! as unknown as [string, RequestInit];
    expect(postUrl).toBe(`/api/crew/flow/findings/${encodeURIComponent(initial.findings[0]!.id)}/dismiss`);
    expect(JSON.parse(String(postInit.body))).toEqual({ reason: "Safe after middleware guard." });
  });

  it("validates dismiss reason single-line and 200-codepoint rules", () => {
    expect(validateDismissReason("")).toBeNull();
    expect(validateDismissReason("Safe after guard")).toBeNull();
    expect(validateDismissReason("line 1\nline 2")).toBe("Reason must be a single line.");
    expect(validateDismissReason("line 1\rline 2")).toBe("Reason must be a single line.");
    expect(validateDismissReason("x".repeat(200))).toBeNull();
    expect(validateDismissReason("x".repeat(201))).toBe("Keep the reason to 200 characters or fewer.");
  });

  it("validates findingId before sending dismissFinding requests", async () => {
    const fetch = vi.fn(() => Promise.resolve(answer({ task: "t", finding: "f-confirmed", lane: "security", dismissal: { reason: null, at: 1 } })));
    vi.stubGlobal("fetch", fetch);
    for (const bad of ["", "../etc", "a/b", "a..b"]) {
      expect(() => flowApi.dismissFinding(bad)).toThrow();
    }
    expect(fetch).not.toHaveBeenCalled();
    await flowApi.dismissFinding("f-confirmed", "   ");
    expect(fetch).toHaveBeenCalledTimes(1);
    expect((fetch.mock.calls[0]! as unknown as [string, RequestInit])[0]).toBe("/api/crew/flow/findings/f-confirmed/dismiss");
    expect(JSON.parse(String((fetch.mock.calls[0]! as unknown as [string, RequestInit])[1].body))).toEqual({});
  });
});
