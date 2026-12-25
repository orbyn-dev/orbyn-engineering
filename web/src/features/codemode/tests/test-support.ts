import { createElement } from "react";
import { render, screen } from "@testing-library/react";
import type { Approval } from "../../../api/types";
import type { ToolItem } from "../../../product/timeline/types";
import { CodeRunBlock } from "../RunBlock";
import type { CodeRunRecord } from "../types";

export const CODE_RUN_TOOL = "mcp__orbyn_engineering__orbyn_code_run";
export const CODE_RUN_STARTED = "2026-11-21T10:00:00.000Z";
export const CODE_RUN_ID = "run_7c41e2";

export const makeCodeRunRecord = (extra: Partial<CodeRunRecord> = {}): CodeRunRecord => ({
  calls: [],
  logs: [],
  pending: [],
  truncated: false,
  resumes: 0,
  crew_worker: false,
  run_id: CODE_RUN_ID,
  status: "running",
  script: "return 1;",
  started_at: CODE_RUN_STARTED,
  ended_at: null,
  ...extra,
});

export const makeCodeRunItem = (run: CodeRunRecord): ToolItem => ({
  kind: "tool",
  key: `tool:${run.run_id}`,
  callId: "c",
  seq: 1,
  runId: "r",
  ts: run.started_at,
  endedAt: run.ended_at ?? undefined,
  name: CODE_RUN_TOOL,
  args: JSON.stringify({ code: run.script ?? "return 1;" }),
  output: "",
  result: JSON.stringify({ status: run.status, runId: run.run_id }),
  done: run.status === "completed" || run.status === "error",
  exitCode: null,
});

export const showCodeRun = (run: CodeRunRecord) =>
  render(createElement(CodeRunBlock, { item: makeCodeRunItem(run), live: false, inspect: null }));
export const codeRunFooter = () => document.querySelector(".cf .tfm");
export const codeRunCancelButton = () => screen.queryByRole("button", { name: "Cancel run" });

export const makeCodeApproval = (extra: Partial<Approval> = {}): Approval => ({
  id: "a5",
  thread_id: "t",
  run_id: "r",
  kind: "tool",
  summary: "Use orbyn_thread_send",
  detail: { tool: "orbyn_thread_send", thread_id: "t_52" },
  state: "pending",
  decided_by: null,
  decided_at: null,
  via: null,
  created_at: "2026-11-21T10:00:42.000Z",
  ...extra,
});
