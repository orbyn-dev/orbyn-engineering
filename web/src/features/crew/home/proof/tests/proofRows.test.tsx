import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Project } from "../../../../../api/types";
import type { FlowCrewRow } from "../../../../../generated/FlowCrewRow";
import type { FlowRunCheck } from "../../../../../generated/FlowRunCheck";
import type { FlowRunPage } from "../../../../../generated/FlowRunPage";
import type { FlowTaskDetail } from "../../../../../generated/FlowTaskDetail";
import type { FlowTaskGates } from "../../../../../generated/FlowTaskGates";
import type { FlowTaskRow } from "../../../../../generated/FlowTaskRow";
import type { CrewReturnBriefing } from "../../../../../generated/CrewReturnBriefing";
import { pullsApi } from "../../../../../api/pulls";
import { flowApi } from "../../../flow/live/api";
import { taskDetail, runPage } from "../../../runpage/fixture";
import * as nextgenApi from "../../../nextgen/api";
import { ReturnBriefingCard, ProjectReturnBriefing } from "../../../nextgen/ReturnBriefingCard";
import { auditA11y } from "../../../shared/a11yAudit.test-support";
import { CrewActivityTab } from "../../CrewActivityTab";
import { buildActivityItems, type ActivityItem } from "../../crewActivityModel";
import { ActivityProofRows } from "../ProofRows";
import { buildProofRows, runProofHref, type ProofCandidate, type ProofRow } from "../proofRowsModel";
import { ApiFailure } from "../../../../../api/client";
import { MAX_PROOF_CANDIDATES, resetProofRows404Cache, useProjectProofRows } from "../useProjectProofRows";

const HEAD = "a41c9e2c0ffee0123456789abcdef0123456789a";
const STALE = "e7d03bb1e7d03bb1e7d03bb1e7d03bb1e7d03bb1";
const TS = "2026-12-14T06:00:00Z";

const passChecks = (n: number): FlowRunCheck[] => Array.from({ length: n }, (_, at) => ({
  label: `check ${at + 1}`, outcome: "pass", exit_code: 0, duration_ms: 1000, proves: "Holds.", commit: HEAD,
}));

const proofRun = (over: Partial<FlowRunPage> = {}): FlowRunPage => runPage({
  commit: HEAD,
  checks: passChecks(3),
  pull: { number: 142, branch: "crew/login-docs", commit: HEAD, head: HEAD, proof: { head: HEAD, outcome: "passed", at: "2026-11-07T12:52:00Z", checks: passChecks(3) } },
  ...over,
});

const failedRun = (): FlowRunPage => {
  const checks = [{ ...passChecks(1)[0]!, label: "pnpm lint" }, { ...passChecks(1)[0]!, label: "pnpm test", outcome: "fail", exit_code: 1 }];
  return proofRun({ checks, pull: { number: 142, branch: "crew/login-docs", commit: HEAD, head: HEAD, proof: { head: HEAD, outcome: "passed", at: "2026-11-07T12:52:00Z", checks } } });
};

const zeroRun = (): FlowRunPage => proofRun({ checks: [], pull: { number: 142, branch: "crew/login-docs", commit: HEAD, head: HEAD, proof: { head: HEAD, outcome: "passed", at: "2026-11-07T12:52:00Z", checks: [] } } });

const proofDetail = (taskId: string, name: string, over: Partial<FlowTaskDetail> = {}, owner = "worker-a369c52f"): FlowTaskDetail => {
  const base = taskDetail(over);
  return { ...base, row: { ...base.row, id: taskId, name, owner } };
};

const candidate = (taskId: string, name: string, currentHead: string | null | undefined, pullNumber = 142, owner = "worker-a369c52f"): ProofCandidate => ({
  detail: proofDetail(taskId, name, {}, owner),
  run: proofRun({ pull: { number: pullNumber, branch: "crew/login-docs", commit: HEAD, head: HEAD, proof: { head: HEAD, outcome: "passed", at: "2026-11-07T12:52:00Z", checks: passChecks(3) } } }),
  currentHead,
});

const activityItem = (taskId: string, outcome: ActivityItem["outcome"] = "finished"): ActivityItem => ({
  id: `task:${taskId}`, taskId, flowCrewId: "crew-redirect-0001", threadId: null,
  role: "custom", botRole: "custom", roleLabel: "Builder", botName: "Builder", title: `Task ${taskId}`,
  meta: "", plainStatus: "done", statusLabel: "Done", botState: "idle", active: false, outcome, errorMessage: null,
});

const sampleBriefing: CrewReturnBriefing = {
  projectId: "p-app",
  verifiedOutcomes: [{ id: "ledger-1", source: "ledger", title: "invoice-export unit suite", summary: "48/48 passing", severity: "info", updatedAt: TS }],
  unresolvedBlockers: [{ id: "ledger-2", source: "continuity", title: "Provider quota exhausted", summary: "Paused on feat/invoice-export", severity: "warn", updatedAt: TS }],
  decisionsNeedingAttention: [{ id: "ledger-3", source: "decisions", title: "Workspace theme rule v1", summary: "Challenged by replay", severity: "warn", updatedAt: TS }],
  pausedCheckpoints: [{ id: "ledger-4", source: "continuity", title: "ckpt-4f91a2", summary: "Waiting for owner", severity: "warn", updatedAt: TS }],
  discoveredRegressions: [{ id: "ledger-5", source: "maintenance", title: "Offline cold restart", summary: "Resets theme choice", severity: "error", updatedAt: TS }],
  recommendedNextActions: ["Review checkpoint ckpt-4f91a2 before resuming."],
  routines: [],
  generatedAt: "2026-12-14T06:20:00Z",
};

afterEach(() => { vi.restoreAllMocks(); });

describe("S4 proof rows model", () => {
  it("builds Fresh, Stale, Unknown and Not recorded rows from proofSummary with one shared Run-proof link", () => {
    const fresh = buildProofRows("p-app", [candidate("task-login", "Update the login docs", HEAD)])[0]!;
    expect(fresh.state).toBe("fresh");
    expect(fresh.statusLabel).toBe("Fresh");
    expect(fresh.historical).toBe(false);
    expect(fresh.title).toBe("Proof · Update the login docs");
    expect(fresh.activityMeta).toBe("3 checks passed · current head a41c9e2 · Fresh · 1 reviewer lane");
    expect(fresh.briefingLabel).toBe("Verified outcomes");
    expect(fresh.briefingMeta).toBe("3 checks passed · current head a41c9e2 · Fresh");
    expect(fresh.briefingAction).toBe("Open proof");
    expect(fresh.claimPassed).toBe(true);
    expect(fresh.passClaim).toBe("passed");
    expect(fresh.pillTone).toBe("fresh");
    expect(fresh.href).toBe("#/pulls/p-app/142?run=1");
    expect(fresh.href).toBe(runProofHref("p-app", 142));
    expect("green" in fresh).toBe(false);

    const stale = buildProofRows("p-app", [candidate("task-docs", "Update docs", STALE)])[0]!;
    expect(stale.state).toBe("stale");
    expect(stale.statusLabel).toBe("Stale");
    expect(stale.historical).toBe(true);
    expect(stale.activityMeta).toBe("Stale · 3 checks passed covers a41c9e2; current head e7d03bb");
    expect(stale.briefingLabel).toBe("Stale receipt");
    expect(stale.briefingMeta).toBe("3 checks passed covers a41c9e2; current head e7d03bb");
    expect(stale.href).toBe("#/pulls/p-app/142?run=1");

    const unknown = buildProofRows("p-app", [candidate("task-unknown", "Read the log", null)])[0]!;
    expect(unknown.state).toBe("unknown");
    expect(unknown.statusLabel).toBe("Unknown");
    expect(unknown.activityMeta).toBe("Current head unavailable · 3 checks passed");
    expect(unknown.briefingMeta).toBe("Current head unavailable · 3 checks passed");
    expect(unknown.activityMeta).not.toContain("Fresh");
    expect(unknown.briefingLabel).toBe("Proof unknown");
    expect(unknown.historical).toBe(false);

    const absent = buildProofRows("p-app", [{ detail: proofDetail("task-absent", "No receipt"), run: runPage({ commit: null, pull: { number: 142, branch: "crew/login-docs" }, checks: [] }), currentHead: HEAD }])[0]!;
    expect(absent.state).toBe("not-recorded");
    expect(absent.statusLabel).toBe("Not recorded");
    expect(absent.briefingLabel).toBe("Not recorded");
    expect(absent.activityMeta).toBe("Not recorded · no run proof or commit recorded");
    expect(absent.claimFailed).toBe(false);
  });

  it("never labels failed or zero-check fresh rows as Verified outcomes or Fresh; no PR number means no row", () => {
    const failed = buildProofRows("p-app", [{ detail: proofDetail("task-failed", "Rename the helper"), run: failedRun(), currentHead: HEAD }])[0]!;
    expect(failed.state).toBe("fresh");
    expect(failed.claimFailed).toBe(true);
    expect(failed.claimPassed).toBe(false);
    expect(failed.passClaim).toBe("failed");
    expect(failed.statusLabel).toBe("Failed");
    expect(failed.briefingLabel).toBe("Failed receipt");
    expect(failed.pillTone).toBe("failed");
    expect(failed.checksText).toBe("1 of 2 checks passed");
    expect(failed.activityMeta).toBe("1 of 2 checks passed · current head a41c9e2 · Failed");
    expect(failed.briefingMeta).toBe("1 of 2 checks passed · current head a41c9e2 · Failed");
    expect(failed.briefingLabel).not.toBe("Verified outcomes");
    expect(failed.activityMeta).not.toContain("Fresh");

    const zero = buildProofRows("p-app", [{ detail: proofDetail("task-zero", "No checks"), run: zeroRun(), currentHead: HEAD }])[0]!;
    expect(zero.checksText).toBe("No checks recorded");
    expect(zero.state).toBe("fresh");
    expect(zero.claimPassed).toBe(false);
    expect(zero.claimFailed).toBe(false);
    expect(zero.passClaim).toBe("no-checks");
    expect(zero.statusLabel).toBe("No checks recorded");
    expect(zero.briefingLabel).toBe("No checks recorded");
    expect(zero.pillTone).toBe("not-passed");
    expect(zero.activityMeta).toBe("No checks recorded · current head a41c9e2");
    expect(zero.briefingMeta).toBe("No checks recorded · current head a41c9e2");
    expect(zero.briefingLabel).not.toBe("Verified outcomes");
    expect(zero.activityMeta).not.toContain("Fresh");
    expect(zero.href).toBe("#/pulls/p-app/142?run=1");

    expect(buildProofRows("p-app", [{ detail: proofDetail("task-no-pr", "No PR"), run: runPage({ pull: null }), currentHead: HEAD }])).toEqual([]);
    expect(buildProofRows("p-app", [candidate("task-dup", "Dup", HEAD), candidate("task-dup", "Dup", HEAD)])).toHaveLength(1);
  });
});

function HookHarness({ items, enabled = true }: { items: readonly ActivityItem[]; enabled?: boolean }) {
  const { rows } = useProjectProofRows("p-app", items, enabled);
  return (
    <ul>
      {rows.map((row) => (
        <li key={row.id} data-state={row.state} data-label={row.briefingLabel} data-href={row.href} data-role={row.botRole}>{row.activityMeta}</li>
      ))}
    </ul>
  );
}

function ProofRowsHarness({ items }: { items: readonly ActivityItem[] }) {
  const { rows } = useProjectProofRows("p-app", items);
  return <ActivityProofRows rows={rows} />;
}

describe("S4 bounded proof reads", () => {
  it("reads at most four recent non-running tasks, joins PR head and detail role, and keeps unread heads Unknown", async () => {
    const items = [
      activityItem("t-run", "running"),
      activityItem("t1", "finished"),
      activityItem("t2", "finished"),
      activityItem("t3", "finished"),
      activityItem("t4", "finished"),
      activityItem("t5", "finished"),
    ];
    const run = vi.spyOn(flowApi, "run").mockImplementation(async (id) => {
      if (id === "t1") return proofRun();
      if (id === "t2") return proofRun({ pull: { number: 143, branch: "crew/t2", commit: HEAD, head: HEAD, proof: { head: HEAD, outcome: "passed", at: "2026-11-07T12:52:00Z", checks: passChecks(3) } } });
      if (id === "t3") return proofRun({ pull: { number: 144, branch: "crew/t3", commit: HEAD, head: HEAD, proof: { head: HEAD, outcome: "passed", at: "2026-11-07T12:52:00Z", checks: passChecks(3) } } });
      return proofRun({ pull: null });
    });
    const task = vi.spyOn(flowApi, "task").mockImplementation(async (id) => proofDetail(
      id,
      `Task ${id}`,
      {},
      id === "t1" ? "worker-a369c52f" : id === "t2" ? "designer-4f5a6b7c" : "reviewer-8a9b0c1d",
    ));
    const gates = vi.spyOn(flowApi, "gates").mockResolvedValue({ crew: "crew-redirect-0001", task: "", finished: true, truncated: false, gates: [] } as FlowTaskGates);
    const pull = vi.spyOn(pullsApi, "detail").mockImplementation(async (_project, number) => {
      if (number === 142) return { head_sha: HEAD } as never;
      if (number === 143) return { head_sha: STALE } as never;
      throw new Error("current head unreadable");
    });

    const { container } = render(<HookHarness items={items} />);
    await waitFor(() => expect(container.querySelectorAll("li")).toHaveLength(3));
    expect(MAX_PROOF_CANDIDATES).toBe(4);
    expect(run.mock.calls.map((call) => call[0]).sort()).toEqual(["t1", "t2", "t3", "t4"]);
    expect(task.mock.calls.map((call) => call[0]).sort()).toEqual(["t1", "t2", "t3"]);
    expect(gates).toHaveBeenCalledTimes(3);
    expect(pull.mock.calls.map((call) => call[1]).sort()).toEqual([142, 143, 144]);
    const rows = Array.from(container.querySelectorAll("li"));
    expect(rows.map((row) => [row.getAttribute("data-state"), row.getAttribute("data-label")])).toEqual([
      ["fresh", "Verified outcomes"],
      ["stale", "Stale receipt"],
      ["unknown", "Proof unknown"],
    ]);
    expect(rows[0]).toHaveAttribute("data-href", "#/pulls/p-app/142?run=1");
    expect(rows[0]).toHaveAttribute("data-role", "builder");
    expect(rows[1]).toHaveAttribute("data-href", "#/pulls/p-app/143?run=1");
    expect(rows[1]).toHaveAttribute("data-role", "designer");
    expect(rows[2]).toHaveAttribute("data-role", "reviewer");
    expect(rows[2]?.textContent).toContain("Current head unavailable");
  });

  it("memoizes 404 task run endpoints per session so remounting does not repeat 404 requests", async () => {
    resetProofRows404Cache();
    const run = vi.spyOn(flowApi, "run").mockRejectedValue(new ApiFailure("not_found", "Not found", 404));
    const items = [activityItem("t-missing-404", "finished")];
    const first = render(<HookHarness items={items} />);
    await waitFor(() => expect(run).toHaveBeenCalledTimes(1));
    first.unmount();

    const second = render(<HookHarness items={items} />);
    await waitFor(() => expect(second.container.querySelectorAll("li")).toHaveLength(0));
    expect(run).toHaveBeenCalledTimes(1);
    second.unmount();
    resetProofRows404Cache();
  });

  it("does not read when disabled", async () => {
    const run = vi.spyOn(flowApi, "run");
    const { container } = render(<HookHarness items={[activityItem("t1")]} enabled={false} />);
    await waitFor(() => expect(container.querySelectorAll("li")).toHaveLength(0));
    expect(run).not.toHaveBeenCalled();
  });

  it("keeps task ids containing separators intact when reading their proof row", async () => {
    const item = activityItem("task:one,two", "finished");
    const run = vi.spyOn(flowApi, "run").mockResolvedValue(proofRun());
    vi.spyOn(flowApi, "task").mockImplementation(async (id) => proofDetail(id, `Task ${id}`, {}, "designer-4f5a6b7c"));
    vi.spyOn(flowApi, "gates").mockResolvedValue({ crew: "crew-redirect-0001", task: "", finished: true, truncated: false, gates: [] } as FlowTaskGates);
    vi.spyOn(pullsApi, "detail").mockResolvedValue({ head_sha: HEAD } as never);
    const { container } = render(<HookHarness items={[item]} />);
    await waitFor(() => expect(container.querySelectorAll("li")).toHaveLength(1));
    expect(run.mock.calls.map((call) => call[0])).toEqual(["task:one,two"]);
    expect(container.querySelector("li")).toHaveAttribute("data-role", "designer");
    expect(container.querySelector("li")?.textContent).toContain("current head a41c9e2");
  });

  it("flows a finished FlowTaskRow through buildActivityItems into ProofRows with its real role", async () => {
    const crew: FlowCrewRow = { id: "crew-redirect-0001", label: "Crew", tasks: 2, finished: 2, updated_at: TS };
    const finishedTask = (id: string, name: string, owner: string): FlowTaskRow => ({
      id, name, kind: "implement", engine: "claude", owner, state: "passed", could_not_start: false,
      resumed: false, round: 1, cells: [], created_at: TS, updated_at: TS,
    });
    const items = buildActivityItems([crew], null, {
      flowTasksByCrew: {
        [crew.id]: [
          finishedTask("task-builder", "Update the login docs", "worker-a369c52f"),
          finishedTask("task-reviewer", "Review the redirect", "reviewer-8a9b0c1d"),
        ],
      },
    });
    // Finished flow tasks have no live bot active_task_id, so ActivityItem.botRole is custom.
    expect(items.map((item) => [item.taskId, item.outcome, item.botRole])).toEqual([
      ["task-builder", "finished", "custom"],
      ["task-reviewer", "finished", "custom"],
    ]);
    vi.spyOn(flowApi, "run").mockImplementation(async (id) => proofRun({
      pull: {
        number: id === "task-builder" ? 142 : 143, branch: "crew/login-docs", commit: HEAD, head: HEAD,
        proof: { head: HEAD, outcome: "passed", at: "2026-11-07T12:52:00Z", checks: passChecks(3) },
      },
    }));
    vi.spyOn(flowApi, "task").mockImplementation(async (id) => proofDetail(
      id,
      `Task ${id}`,
      {},
      id === "task-builder" ? "worker-a369c52f" : "reviewer-8a9b0c1d",
    ));
    vi.spyOn(flowApi, "gates").mockResolvedValue({ crew: "crew-redirect-0001", task: "", finished: true, truncated: false, gates: [] } as FlowTaskGates);
    vi.spyOn(pullsApi, "detail").mockResolvedValue({ head_sha: HEAD } as never);
    const { container } = render(<ProofRowsHarness items={items} />);
    await waitFor(() => expect(container.querySelectorAll(".ch-proof-row")).toHaveLength(2));
    expect(Array.from(container.querySelectorAll(".ch-proof-row .bf-root")).map((el) => el.getAttribute("data-role"))).toEqual([
      "builder", "reviewer",
    ]);
    expect(Array.from(container.querySelectorAll(".ch-proof-row")).map((row) => row.textContent)).toEqual([
      expect.stringContaining("Proof · Task task-builder"),
      expect.stringContaining("Proof · Task task-reviewer"),
    ]);
  });
});

describe("S4 proof row surfaces", () => {
  const rows = (): ProofRow[] => [
    ...buildProofRows("p-app", [candidate("task-fresh", "Update the login docs", HEAD, 142, "worker-a369c52f")]),
    ...buildProofRows("p-app", [candidate("task-stale", "Refresh the docs", STALE, 143, "designer-4f5a6b7c")]),
    ...buildProofRows("p-app", [candidate("task-unknown", "Read the log", null, 144, "reviewer-8a9b0c1d")]),
    ...buildProofRows("p-app", [candidate("task-absent", "No receipt", HEAD, 145, "Helper")]).map((row) => ({ ...row, state: "not-recorded" as const, statusLabel: "Not recorded" as const, briefingLabel: "Not recorded" as const, briefingMeta: "Not recorded · no run proof or commit recorded", activityMeta: "Not recorded · no run proof or commit recorded", historical: false })),
  ];

  it("Activity rows show actual worker BotFace roles (falling back cleanly to custom), title/meta/state pills, shared proof links and no green claim", () => {
    const { container } = render(<ActivityProofRows rows={rows()} />);
    const list = screen.getByRole("list", { name: "Run proof" });
    expect(within(list).getAllByRole("listitem")).toHaveLength(4);
    expect(Array.from(list.querySelectorAll(".bf-root")).map((el) => el.getAttribute("data-role"))).toEqual([
      "builder", "designer", "reviewer", "custom",
    ]);
    expect(within(list).getByText("Proof · Update the login docs")).toBeVisible();
    expect(within(list).getByText("3 checks passed · current head a41c9e2 · Fresh · 1 reviewer lane")).toBeVisible();
    expect(within(list).getByText("Stale · 3 checks passed covers a41c9e2; current head e7d03bb")).toBeVisible();
    expect(within(list).getByText("Current head unavailable · 3 checks passed")).toBeVisible();
    expect(list.querySelectorAll(".bf-root[data-shape]")).toHaveLength(4);
    expect(within(list).getByText("Not recorded · no run proof or commit recorded")).toBeVisible();
    expect(within(list).getByText("Fresh")).toBeVisible();
    expect(within(list).getByText("Stale")).toBeVisible();
    expect(within(list).getAllByText("Historical")).toHaveLength(1);
    expect(within(list).getByText("Unknown")).toBeVisible();
    expect(within(list).getByText("Not recorded")).toBeVisible();
    const links = within(list).getAllByRole("link", { name: "Open proof" });
    expect(links.map((link) => link.getAttribute("href"))).toEqual([
      "#/pulls/p-app/142?run=1", "#/pulls/p-app/143?run=1", "#/pulls/p-app/144?run=1", "#/pulls/p-app/145?run=1",
    ]);
    expect(container.querySelector(".ch-proof-pill[data-tone='done'], .ch-proof-green, .rp-proof-green")).toBeNull();
    expect(within(list).queryByText(/Verified on this device|Run proof: Verified/)).toBeNull();
    expect(auditA11y(container)).toEqual([]);
  });

  it("Return Briefing keeps the Run proof block separate from the ledger card; only task receipts use Verified outcomes", () => {
    const { container } = render(<ReturnBriefingCard briefing={sampleBriefing} proofRows={rows()} />);
    const proof = screen.getByRole("group", { name: "Run proof" });
    const ledger = screen.getByText("LLM-free · Ledger only").closest(".cng-card") as HTMLElement;
    expect(proof.compareDocumentPosition(ledger) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(within(proof).getByText("Verified outcomes")).toBeVisible();
    expect(within(proof).getByText("Stale receipt")).toBeVisible();
    expect(within(proof).getByText("Proof unknown")).toBeVisible();
    expect(within(proof).getByText("Not recorded", { selector: "strong" })).toBeVisible();
    expect(within(proof).getAllByRole("link", { name: "Open proof" })).toHaveLength(4);
    expect(within(proof).queryByRole("link", { name: "Evidence" })).toBeNull();
    expect(within(proof).queryByText("invoice-export unit suite")).toBeNull();
    expect(within(ledger).getByText("Ledger outcomes")).toBeVisible();
    expect(within(ledger).queryByText("Verified outcomes")).toBeNull();
    expect(within(ledger).getByText(/invoice-export unit suite/)).toBeVisible();
    expect(within(ledger).getByText("Unresolved blockers")).toBeVisible();
    expect(within(ledger).getByText("Challenged decisions")).toBeVisible();
    expect(within(ledger).getByText("Paused checkpoints")).toBeVisible();
    expect(within(ledger).getByText("Discovered regressions")).toBeVisible();
    expect(within(ledger).queryByText(/3 checks passed/)).toBeNull();
    expect(container.querySelector(".ch-proof-pill[data-tone='done'], .cng-proof-green, .rp-proof-green")).toBeNull();
    expect(auditA11y(container)).toEqual([]);
  });

  it("keeps the Run proof block when the ledger has nothing, and opens the proof link from While you were away", async () => {
    vi.spyOn(nextgenApi, "getBriefing").mockResolvedValue({ ...sampleBriefing, verifiedOutcomes: [], unresolvedBlockers: [], decisionsNeedingAttention: [], pausedCheckpoints: [], discoveredRegressions: [], recommendedNextActions: [], routines: [] });
    render(<ProjectReturnBriefing projectId="p-app" proofRows={rows().slice(0, 1)} />);
    await screen.findByRole("group", { name: "Run proof" });
    expect(screen.getByText("Verified outcomes")).toBeVisible();
    expect(screen.getByRole("link", { name: "Open proof" })).toHaveAttribute("href", "#/pulls/p-app/142?run=1");
    expect(screen.queryByText("No updates yet.")).toBeNull();
  });

  it("wires the same stable rows into the Activity feed and the Return Briefing card", async () => {
    vi.spyOn(nextgenApi, "getBriefing").mockResolvedValue(sampleBriefing);
    const project: Project = { id: "p-app", name: "orbyn-engineering-app", path: "/fixture/p-app", trusted: true, is_git: true, managed: false, scratch: false, created_at: TS };
    const user = userEvent.setup();
    render(
      <CrewActivityTab
        project={project}
        flowCrews={{ status: "ready", data: [], reload: vi.fn() } as never}
        bgRead={null}
        proofRows={rows().slice(0, 2)}
        activityData={{ items: [activityItem("task-fresh")], goals: {}, flowTasksError: null, unavailable: 0, loading: false, hasMore: false, truncated: false, loadOlder: vi.fn(), reload: vi.fn() }}
      />,
    );
    const activityList = screen.getByRole("list", { name: "Run proof" });
    expect(within(activityList).getAllByRole("listitem")).toHaveLength(2);
    await user.click(await screen.findByRole("button", { name: "Review while you were away" }));
    const briefing = await screen.findByRole("group", { name: "Run proof" });
    expect(within(briefing).getByText("Verified outcomes")).toBeVisible();
    expect(within(briefing).getByText("Stale receipt")).toBeVisible();
    expect(within(briefing).getAllByRole("link", { name: "Open proof" }).map((link) => link.getAttribute("href"))).toEqual([
      "#/pulls/p-app/142?run=1", "#/pulls/p-app/143?run=1",
    ]);
    expect(screen.getByText("Ledger outcomes")).toBeVisible();
  });

  it("fresh failed and zero-check receipts are not Verified outcomes and never carry a blue Fresh pill", () => {
    const rows = [
      ...buildProofRows("p-app", [{ detail: proofDetail("task-failed-row", "Rename the helper"), run: failedRun(), currentHead: HEAD }]),
      ...buildProofRows("p-app", [{ detail: proofDetail("task-zero-row", "No checks"), run: zeroRun(), currentHead: HEAD }]),
    ];
    const activity = render(<ActivityProofRows rows={rows} />);
    const list = screen.getByRole("list", { name: "Run proof" });
    expect(within(list).queryByText("Verified outcomes")).toBeNull();
    expect(within(list).queryByText("Fresh")).toBeNull();
    const failed = within(list).getByText("Failed").closest(".ch-proof-row") as HTMLElement;
    expect(failed).toHaveAttribute("data-proof-claim", "failed");
    expect(failed).toHaveTextContent("1 of 2 checks passed · current head a41c9e2 · Failed");
    expect(failed.querySelector("[data-tone='failed']")).not.toBeNull();
    expect(failed.querySelector("[data-tone='fresh']")).toBeNull();
    const zero = within(list).getByText("No checks recorded", { selector: ".ch-proof-pill" }).closest(".ch-proof-row") as HTMLElement;
    expect(zero).toHaveAttribute("data-proof-claim", "no-checks");
    expect(zero).toHaveTextContent("No checks recorded · current head a41c9e2");
    expect(zero.querySelector("[data-tone='not-passed']")).not.toBeNull();
    expect(zero.querySelector("[data-tone='fresh']")).toBeNull();
    expect(activity.container.querySelector(".ch-proof-pill[data-tone='done'], .ch-proof-green, .rp-proof-green")).toBeNull();
    activity.unmount();

    render(<ReturnBriefingCard briefing={sampleBriefing} proofRows={rows} />);
    const proof = screen.getByRole("group", { name: "Run proof" });
    expect(within(proof).getByText("Failed receipt")).toBeVisible();
    expect(within(proof).getByText("No checks recorded", { selector: "strong" })).toBeVisible();
    expect(within(proof).queryByText("Verified outcomes")).toBeNull();
    expect(within(proof).queryByText("Fresh")).toBeNull();
    expect(proof.querySelector("[data-proof-claim='failed'] [data-tone='failed']")).not.toBeNull();
    expect(proof.querySelector("[data-proof-claim='no-checks'] [data-tone='not-passed']")).not.toBeNull();
    expect(proof.querySelector("[data-tone='fresh']")).toBeNull();
  });
});
