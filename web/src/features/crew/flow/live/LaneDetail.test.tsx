import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { HOSTILE_MARKERS } from "../../../../../mock/hostile";
import type { FlowLaneDetail } from "../../../../generated/FlowLaneDetail";
import { HOSTILE } from "../../runpage/fixture";
import { LaneDetail } from "./LaneDetail";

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

afterEach(() => vi.unstubAllGlobals());

describe("LaneDetail", () => {
  it("asks for the lane path route and shows a loading state", async () => {
    const fetch = vi.fn((_input: RequestInfo | URL, _init?: RequestInit) => new Promise<Response>(() => undefined));
    vi.stubGlobal("fetch", fetch);
    render(<LaneDetail id="task/one two" lane="security" name="Use next" onBack={() => undefined} />);
    expect(screen.getByRole("status")).toHaveTextContent("Reading this reviewer lane");
    await waitFor(() => expect(fetch).toHaveBeenCalledTimes(1));
    expect(fetch.mock.calls[0]![0]).toBe("/api/crew/flow/tasks/task%2Fone%20two/lanes/security");
  });

  it("renders lane-anatomy, read-only lane-rules, Author transcript not shared, and finding lifecycle pills without write controls", async () => {
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer(laneDetail()))));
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

    // Dismissed: muted pill, resolved
    expect(items[2]).toHaveTextContent("Dismissed");
    expect(items[2]).toHaveTextContent("round 1 · Dismissed · Resolved");
    const dismissedPill = within(items[2]!).getByText("Dismissed", { selector: "span.fv-st" });
    expect(dismissedPill).toHaveClass("fv-st");
    expect(dismissedPill).not.toHaveClass("fv-st-err");

    // Not checked yet: muted pill
    const uncheckedPill = within(items[3]!).getByText("Not checked yet");
    expect(uncheckedPill).toHaveClass("fv-st");
    expect(uncheckedPill).not.toHaveClass("fv-st-err");

    // Strictly read-only: only the Task back button exists (no commit, dismiss, add, or edit buttons).
    const buttons = within(view).getAllByRole("button");
    expect(buttons).toHaveLength(1);
    expect(buttons[0]).toHaveAccessibleName("Task");
    expect(screen.queryByRole("button", { name: /dismiss|commit|add|remove|edit/i })).toBeNull();
    await user.click(buttons[0]!);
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
          body: HOSTILE_MARKERS[0],
          text: HOSTILE_MARKERS[1],
          value: HOSTILE_MARKERS[2],
        },
      ],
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
});
