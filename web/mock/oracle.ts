import type { OracleReportResponse } from "../src/generated/OracleReportResponse.ts";
import type { OracleRun } from "../src/generated/OracleRun.ts";
import type { OracleRunnerKind } from "../src/generated/OracleRunnerKind.ts";
import type { OracleState } from "../src/generated/OracleState.ts";
import type { OracleTaskReport } from "../src/generated/OracleTaskReport.ts";
import type { MockResponse, Scenario } from "./api.ts";

const T = 1_793_923_200;

export function createOracleMock() {
  let enabled = false;
  let runnerKind: OracleRunnerKind = "mutation_runner";
  let engineId: string | null = null;
  let toolCommand: string | null = null;
  let gateEnabled = false;
  let rounds = 2;
  let settingsSaved = false;
  let toolInstalled = true;
  let refuseSave = false;
  let hasRuns = false;

  const sampleRun = (project = "p-app"): OracleRun => ({
    id: "or-sample-1",
    project,
    task_id: "t-oracle-1",
    commit: "5d2e1a8b9c0d1e2f3a4b5c6d7e8f901234567890",
    runner_kind: runnerKind,
    status: toolInstalled ? "failed" : "not_installed",
    tool_name: "cargo-mutants",
    tool_version: toolInstalled ? "25.0.0" : null,
    author_engine: "codex",
    author_family: "codex",
    author_model: "GPT-5.5",
    builder_engine: "claude",
    builder_family: "claude",
    builder_model: "Sonnet 5.5",
    independence: "another_vendor",
    made: toolInstalled ? 18 : 0,
    killed: toolInstalled ? 15 : 0,
    survived: toolInstalled ? 3 : 0,
    round: 1,
    max_rounds: rounds,
    summary: toolInstalled ? "15 of 18 mutants killed; 3 survived." : "Oracle tool not installed",
    setup_hint: toolInstalled ? null : "cargo install cargo-mutants",
    survivors: toolInstalled
      ? [
          { id: "m7", file: "auth/rate-limit.ts", line: 41, change: "count > limit -> count >= limit" },
          { id: "m12", file: "auth/rate-limit.ts", line: 58, change: "resetAt = now + 60_000 -> removed" },
        ]
      : [],
    checks: [],
    blocks_merge: toolInstalled && gateEnabled,
    created_unix: T,
    finished_unix: T + 12,
  });

  const statusLabel = (): string => {
    if (!enabled) return "Off";
    if (!toolInstalled) return "Oracle tool not installed";
    return gateEnabled ? "On · Gating" : "On · Report only";
  };

  const state = (project = "p-app"): OracleState => ({
    project,
    enabled,
    runner_kind: runnerKind,
    engine_id: engineId,
    tool_command: toolCommand,
    gate_enabled: gateEnabled,
    rounds,
    settings_saved: settingsSaved,
    status_label: statusLabel(),
    setup_hint: enabled && !toolInstalled ? "cargo install cargo-mutants" : null,
    tools: [
      {
        language: "Rust",
        tool_name: "cargo-mutants",
        status: toolInstalled ? "installed" : "not_installed",
        version: toolInstalled ? "25.0.0" : null,
        message: toolInstalled ? "Installed" : "Oracle tool not installed",
        setup_hint: toolInstalled ? null : "cargo install cargo-mutants",
      },
      {
        language: "TypeScript",
        tool_name: "Stryker",
        status: "installed",
        version: "8.6",
        message: "Installed",
        setup_hint: null,
      },
    ],
    available_engines: [
      { id: "claude", name: "Claude Code", family: "claude", signed_in: true, installed: true },
      { id: "codex", name: "Codex", family: "codex", signed_in: true, installed: true },
    ],
  });

  const report = (project = "p-app", days = 60): OracleReportResponse => {
    const runs = hasRuns ? [sampleRun(project)] : [];
    return {
      project,
      window_days: days,
      enabled,
      gate_enabled: gateEnabled,
      total_runs: runs.length,
      independent_runs: runs.length,
      passed: 0,
      failed: runs.filter((r) => r.status === "failed").length,
      not_installed: runs.filter((r) => r.status === "not_installed").length,
      not_measured: 0,
      stopped: 0,
      by_author: runs.length > 0 ? [{ engine: "codex", model: "GPT-5.5", family: "codex", runs: 1 }] : [],
      by_language: runs.length > 0 ? [{ language: "Rust", tool_name: "cargo-mutants", gates: toolInstalled ? 1 : 0, made: toolInstalled ? 18 : 0, killed: toolInstalled ? 15 : 0, not_measured: toolInstalled ? 0 : 1 }] : [],
      recent: runs,
    };
  };

  function reset(next: Scenario) {
    enabled = next === "crew-oracle-missing" || next === "crew-oracle-report";
    runnerKind = "mutation_runner";
    engineId = null;
    toolCommand = null;
    gateEnabled = next === "crew-oracle-report";
    rounds = 2;
    settingsSaved = enabled;
    toolInstalled = next !== "crew-oracle-missing";
    refuseSave = next === "crew-oracle-save-fails";
    hasRuns = next === "crew-oracle-report";
  }

  function handle(scenario: Scenario, method: string, path: string, params: URLSearchParams, body: unknown): MockResponse | null {
    if (!(scenario === "crew" || scenario.startsWith("crew-")) || !path.startsWith("/api/crew/oracle")) return null;
    const project = params.get("project") ?? "p-app";
    if (path === "/api/crew/oracle" && method === "GET") {
      return { status: 200, body: state(project) };
    }
    if (path === "/api/crew/oracle/report" && method === "GET") {
      const days = Number(params.get("days") ?? "60");
      return { status: 200, body: report(project, days === 30 || days === 90 ? days : 60) };
    }
    const taskMatch = /^\/api\/crew\/oracle\/tasks\/([^/]+)$/.exec(path);
    if (taskMatch && method === "GET") {
      const taskId = decodeURIComponent(taskMatch[1] ?? "t-1");
      const runs = hasRuns ? [{ ...sampleRun(project), task_id: taskId }] : [];
      const answer: OracleTaskReport = {
        project,
        task_id: taskId,
        enabled,
        gate_enabled: gateEnabled,
        latest: runs[0] ?? null,
        runs,
      };
      return { status: 200, body: answer };
    }
    if (path === "/api/crew/oracle/settings" && method === "POST") {
      if (refuseSave) {
        return { status: 403, body: { code: "person_required", message: "Only a person can change this." } };
      }
      const input = body as {
        project?: string;
        enabled?: boolean;
        runner_kind?: OracleRunnerKind;
        engine_id?: string | null;
        tool_command?: string | null;
        gate_enabled?: boolean;
        rounds?: number | null;
      } | null;
      if (!input || typeof input.enabled !== "boolean" || typeof input.gate_enabled !== "boolean") {
        return { status: 400, body: { code: "invalid", message: "the request body is not an oracle settings write" } };
      }
      enabled = input.enabled;
      runnerKind = input.runner_kind === "second_engine" ? "second_engine" : "mutation_runner";
      engineId = input.engine_id ?? null;
      toolCommand = input.tool_command ?? null;
      gateEnabled = input.gate_enabled;
      rounds = typeof input.rounds === "number" ? input.rounds : 2;
      settingsSaved = true;
      return { status: 200, body: state(input.project ?? project) };
    }
    const runMatch = /^\/api\/crew\/oracle\/tasks\/([^/]+)\/run$/.exec(path);
    if (runMatch && method === "POST") {
      if (refuseSave) {
        return { status: 403, body: { code: "person_required", message: "Only a person can change this." } };
      }
      const taskId = decodeURIComponent(runMatch[1] ?? "t-1");
      hasRuns = true;
      return { status: 200, body: { ...sampleRun(project), task_id: taskId } };
    }
    return null;
  }

  return { reset, handle };
}
