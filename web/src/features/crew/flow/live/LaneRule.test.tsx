import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { FlowLaneDetail } from "../../../../generated/FlowLaneDetail";
import { readLane } from "./api";
import { LaneRule } from "./LaneRule";

const answer = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });

const COMMIT = "a41c9e2c0ffee0123456789abcdef0123456789a";

/** One reviewer lane in full: a Security lane a locked repository rule asked for, over the two paths it names. */
const laneDetail = (over: Partial<FlowLaneDetail> = {}): FlowLaneDetail => ({
  crew: "crew-redirect",
  task: "task-redirect",
  lane: {
    lane: "security",
    group: "security",
    task: "task-redirect",
    round: 1,
    state: "passed",
    engine: "codex",
    model: "GPT-5.5",
    findings: 0,
    confirmed: 0,
    unconfirmed: 0,
    tier: "lead",
    commit: COMMIT,
    same_engine: false,
    same_engine_allowed_by: null,
  },
  given: {
    purpose: "Use next when it points inside the app",
    commit: COMMIT,
    checks_passed: 3,
    checks_of: 3,
    diff: null,
    diff_absent: "unreadable",
    read_only_checkout: true,
    author_transcript_shared: false,
  },
  rule: {
    by_rule: true,
    locked: true,
    when_paths: ["**/auth/**", "**/keys/**"],
    rules: [{ title: "security", source_path: ".orbyn/crew.json", locked: true, when_paths: ["**/auth/**", "**/keys/**"] }],
  },
  rule_absent: null,
  findings: [],
  truncated: false,
  ...over,
});

afterEach(() => vi.unstubAllGlobals());

const stub = (body: unknown, status = 200) => {
  const fetch = vi.fn((_input: RequestInfo | URL, _init?: RequestInit) => Promise.resolve(answer(body, status)));
  vi.stubGlobal("fetch", fetch);
  return fetch;
};

/** A real pause: asserts that nothing is drawn after a read has had time to settle; there is no event to wait for. */
const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 20)));

describe("readLane", () => {
  it("reads one reviewer lane on its own route, with the task and the lane encoded", async () => {
    const fetch = stub(laneDetail());
    const read = await readLane("task/one two", "security");
    expect(read.lane.lane).toBe("security");
    expect(read.rule).toEqual({
      by_rule: true,
      locked: true,
      when_paths: ["**/auth/**", "**/keys/**"],
      rules: [{ title: "security", source_path: ".orbyn/crew.json", locked: true, when_paths: ["**/auth/**", "**/keys/**"] }],
    });
    expect(read.given.purpose).toBe("Use next when it points inside the app");
    expect(read.given.read_only_checkout).toBe(true);
    expect(read.given.author_transcript_shared).toBe(false);
    expect(fetch).toHaveBeenCalledTimes(1);
    expect(fetch.mock.calls[0]![0]).toBe("/api/crew/flow/tasks/task%2Fone%20two/lanes/security");
  });

  it("keeps the read's own reason for a rule it could not read", async () => {
    stub(laneDetail({ rule: null, rule_absent: "no_base" }));
    const read = await readLane("task-redirect", "security");
    expect(read.rule).toBeNull();
    expect(read.rule_absent).toBe("no_base");
  });
});

describe("LaneRule", () => {
  it("asks for no lane read until the rule is opened", async () => {
    const fetch = stub(laneDetail());
    const user = userEvent.setup();
    render(<LaneRule task="task-redirect" lane="security" />);
    expect(screen.getByRole("button", { name: "Rule" })).toHaveAttribute("aria-expanded", "false");
    await settle();
    expect(fetch).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: "Rule" }));
    await waitFor(() => expect(fetch).toHaveBeenCalledTimes(1));
    expect(screen.getByRole("button", { name: "Hide rule" })).toHaveAttribute("aria-expanded", "true");
  });

  it("draws a rule-added lane's file, its lock and the paths the rule names", async () => {
    stub(laneDetail());
    const user = userEvent.setup();
    render(<LaneRule task="task-redirect" lane="security" />);
    await user.click(screen.getByRole("button", { name: "Rule" }));
    expect(await screen.findByText(/Added by a repository rule in/)).toBeVisible();
    expect(screen.getByText(".orbyn/crew.json")).toBeVisible();
    expect(screen.getByText(/The rule locks this lane/)).toBeVisible();
    expect(screen.getByText(/Runs when the change touches/)).toHaveTextContent("**/auth/** or **/keys/**");
  });

  it("says no rule names the lane when the read says the review call asked for it", async () => {
    stub(laneDetail({ lane: { ...laneDetail().lane, lane: "licence", group: "code" }, rule: { by_rule: false, locked: false, when_paths: null, rules: [] } }));
    const user = userEvent.setup();
    render(<LaneRule task="task-redirect" lane="licence" />);
    await user.click(screen.getByRole("button", { name: "Rule" }));
    expect(await screen.findByText(/No rule in/)).toBeVisible();
    expect(screen.queryByText(/The rule locks this lane/)).toBeNull();
    expect(screen.queryByText(/Runs when the change touches/)).toBeNull();
  });

  it("says a rule asks for the lane on every change when it names no paths", async () => {
    stub(laneDetail({ rule: { by_rule: true, locked: false, when_paths: null, rules: [{ title: "security", source_path: ".orbyn/crew.json", locked: false, when_paths: null }] } }));
    const user = userEvent.setup();
    render(<LaneRule task="task-redirect" lane="security" />);
    await user.click(screen.getByRole("button", { name: "Rule" }));
    expect(await screen.findByText("The rule asks for this lane on every change.")).toBeVisible();
  });

  it("draws the read's own reason when the task has no base commit to read rules at", async () => {
    stub(laneDetail({ rule: null, rule_absent: "no_base" }));
    const user = userEvent.setup();
    render(<LaneRule task="task-redirect" lane="security" />);
    await user.click(screen.getByRole("button", { name: "Rule" }));
    expect(await screen.findByText(/The commit this task started from is not recorded/)).toBeVisible();
  });

  it("claims no rule when the service has no lane read", async () => {
    const fetch = stub({ code: "not_found", message: "route not found" }, 404);
    const user = userEvent.setup();
    const view = render(<LaneRule task="task-redirect" lane="security" />);
    await user.click(screen.getByRole("button", { name: "Rule" }));
    await waitFor(() => expect(fetch).toHaveBeenCalledTimes(1));
    await settle();
    expect(view.container).toHaveTextContent("Hide rule");
    expect(view.container.querySelector("p")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("claims no rule when the read fails", async () => {
    const fetch = stub({ code: "internal", message: "the lane could not be read" }, 500);
    const user = userEvent.setup();
    const view = render(<LaneRule task="task-redirect" lane="security" />);
    await user.click(screen.getByRole("button", { name: "Rule" }));
    await waitFor(() => expect(fetch).toHaveBeenCalledTimes(1));
    await settle();
    expect(view.container.querySelector("p")).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("says nothing about a lane the service answered for another lane", async () => {
    const fetch = stub(laneDetail({ lane: { ...laneDetail().lane, lane: "licence" } }));
    const user = userEvent.setup();
    const view = render(<LaneRule task="task-redirect" lane="security" />);
    await user.click(screen.getByRole("button", { name: "Rule" }));
    await waitFor(() => expect(fetch).toHaveBeenCalledTimes(1));
    await settle();
    expect(view.container.querySelector("p")).toBeNull();
  });
});
