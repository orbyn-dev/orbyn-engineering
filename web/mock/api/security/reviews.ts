import type {
  SecurityFindingDisposition,
  SecurityReviewPreview,
  SecurityReviewReport,
  SecurityReviewSummary,
} from "../../../src/features/tools/security/securityApi.ts";
import type { MockContext } from "../state.ts";
import { err, type MockResponse } from "../types.ts";

const MOCK_HEAD_SHA = "328dc9b363ef84cccb1af65ad8b1e8c65b38bc47";

const MOCK_FILES: Record<string, { preview: string; redactedCount: number }> = {
  "crates/orbyn-core/src/run_owner.rs": {
    preview: [
      "pub fn expire_pending_approvals(&mut self, run_id: &str) {",
      "    if let Some(pending) = self.pending.remove(run_id) {",
      "        pending.deny(ApprovalOutcome::Expired);",
      "    }",
      "}",
    ].join("\n"),
    redactedCount: 0,
  },
  "web/src/api/client.ts": {
    preview: [
      "const headers: Record<string, string> = {",
      '  "X-Orbyn-Token": "[hidden: API key]",',
      "};",
    ].join("\n"),
    redactedCount: 1,
  },
};

const reportsByContext = new WeakMap<MockContext, Map<string, SecurityReviewReport[]>>();

function seedReports(projectId: string, projectName: string, nowIso: string): SecurityReviewReport[] {
  if (projectId !== "p-app") return [];
  return [
    {
      id: "psr-mock-1",
      project_id: projectId,
      project_name: projectName,
      reviewed_head_sha: MOCK_HEAD_SHA,
      current_head_sha: MOCK_HEAD_SHA,
      stale: false,
      provider_name: "Orbyn Local Static Analyzer",
      model_name: "defensive-static-v1",
      created_at: nowIso,
      retention_days: 30,
      status: "completed",
      reviewed_files: ["crates/orbyn-core/src/run_owner.rs", "web/src/api/client.ts"],
      omitted_files: [{ path: "assets/icon.png", reason: "Binary file excluded" }],
      findings: [
        {
          id: "psr-finding-1",
          severity: "medium",
          title: "Verbose error detail logged on approval timeout",
          impact: "Diagnostic logs could capture internal run metadata if forwarded externally.",
          path: "crates/orbyn-core/src/run_owner.rs",
          line: 42,
          redacted_evidence: 'tracing::warn!("approval expired: [hidden: session token]");',
          confidence: "high",
          suggested_fix: "Log only the structured run_id and timeout status without raw payload fields.",
          source: "Orbyn Local Static Analyzer (defensive-static-v1)",
          disposition: "open",
        },
      ],
      summary: "Reviewed 2 selected files.",
    },
  ];
}

function projectReports(ctx: MockContext, projectId: string, projectName: string): SecurityReviewReport[] {
  let byProject = reportsByContext.get(ctx);
  if (!byProject) {
    byProject = new Map();
    reportsByContext.set(ctx, byProject);
  }
  let list = byProject.get(projectId);
  if (!list) {
    list = seedReports(projectId, projectName, ctx.now());
    byProject.set(projectId, list);
  }
  return list;
}

function toSummary(report: SecurityReviewReport): SecurityReviewSummary {
  return {
    id: report.id,
    project_id: report.project_id,
    reviewed_head_sha: report.reviewed_head_sha,
    status: report.status,
    created_at: report.created_at,
    finding_count: report.findings.length,
    stale: report.stale,
  };
}

function buildPreview(projectId: string, projectName: string, selectedPaths: string[]): SecurityReviewPreview {
  const available = Object.keys(MOCK_FILES);
  const chosen = available.filter((path) => selectedPaths.includes(path));
  const selected_files = chosen.map((path) => ({
    path,
    redacted_preview: MOCK_FILES[path]!.preview,
    redacted_count: MOCK_FILES[path]!.redactedCount,
  }));
  const omitted_files = [
    { path: "assets/icon.png", reason: "Binary file excluded" },
    ...available
      .filter((path) => !chosen.includes(path))
      .map((path) => ({ path, reason: "Not selected" })),
  ];
  return {
    project_id: projectId,
    project_name: projectName,
    base_ref: "origin/main",
    head_sha: MOCK_HEAD_SHA,
    available_files: available,
    selected_files,
    omitted_files,
    provider_name: "Orbyn Local Static Analyzer",
    model_name: "defensive-static-v1",
    destination_summary: "On-device only",
    retention_terms: "Stored locally for 30 days or until deleted.",
    cost_estimate: "$0.00 (local)",
    snapshot_digest: `sha256:${MOCK_HEAD_SHA.slice(0, 12)}-${chosen.length}`,
  };
}

export function handleSecurityReviewRoute(
  ctx: MockContext,
  key: string,
  seg: string[],
  data: Record<string, unknown>,
): MockResponse | null {
  if (seg[0] !== "api" || seg[1] !== "projects" || seg[3] !== "security-reviews") return null;
  const project = ctx.projects.find((entry) => entry.id === seg[2]);
  if (!project) return err(404, "not_found", "Project not found.");
  if (!project.trusted) return err(403, "untrusted_project", "Trust this project before running a private security review.");

  if (key === "GET /api/projects" && seg.length === 4) {
    return { status: 200, body: projectReports(ctx, project.id, project.name).map(toSummary) };
  }
  if (key === "GET /api/projects" && seg.length === 5) {
    const report = projectReports(ctx, project.id, project.name).find((entry) => entry.id === seg[4]);
    return report ? { status: 200, body: structuredClone(report) } : err(404, "not_found", "Report not found.");
  }
  if (key === "POST /api/projects" && seg.length === 5 && seg[4] === "preview") {
    const selectedPaths = Array.isArray(data.selected_paths)
      ? data.selected_paths.filter((item): item is string => typeof item === "string")
      : [];
    return { status: 200, body: buildPreview(project.id, project.name, selectedPaths) };
  }
  if (key === "POST /api/projects" && seg.length === 4) {
    const selectedPaths = Array.isArray(data.selected_paths)
      ? data.selected_paths.filter((item): item is string => typeof item === "string")
      : [];
    if (selectedPaths.length === 0 || data.confirmed !== true) {
      return err(400, "invalid_input", "Confirm at least one selected file to start a review.");
    }
    const list = projectReports(ctx, project.id, project.name);
    const created: SecurityReviewReport = {
      id: ctx.nextId("psr"),
      project_id: project.id,
      project_name: project.name,
      reviewed_head_sha: MOCK_HEAD_SHA,
      current_head_sha: MOCK_HEAD_SHA,
      stale: false,
      provider_name: "Orbyn Local Static Analyzer",
      model_name: "defensive-static-v1",
      created_at: ctx.now(),
      retention_days: 30,
      status: "completed",
      reviewed_files: selectedPaths,
      omitted_files: [{ path: "assets/icon.png", reason: "Binary file excluded" }],
      findings: [],
      summary: `Reviewed ${selectedPaths.length} selected ${selectedPaths.length === 1 ? "file" : "files"}.`,
    };
    list.unshift(created);
    return { status: 201, body: structuredClone(created) };
  }
  if (key === "DELETE /api/projects" && seg.length === 5) {
    const list = projectReports(ctx, project.id, project.name);
    const index = list.findIndex((entry) => entry.id === seg[4]);
    if (index < 0) return err(404, "not_found", "Report not found.");
    list.splice(index, 1);
    return { status: 204 };
  }
  if (key === "PATCH /api/projects" && seg.length === 7 && seg[5] === "findings") {
    const report = projectReports(ctx, project.id, project.name).find((entry) => entry.id === seg[4]);
    const finding = report?.findings.find((entry) => entry.id === seg[6]);
    if (!finding) return err(404, "not_found", "Finding not found.");
    const disposition = data.disposition as SecurityFindingDisposition;
    if (disposition !== "open" && disposition !== "dismissed") {
      return err(400, "invalid_input", "Disposition must be open or dismissed.");
    }
    finding.disposition = disposition;
    return { status: 200, body: structuredClone(finding) };
  }
  return null;
}
