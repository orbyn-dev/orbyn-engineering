import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  ApiFailure,
  securityApi,
  type SecurityReviewFinding,
  type SecurityReviewPreview,
  type SecurityReviewReport,
} from "./securityApi";
import { SecurityReviewPage } from "./SecurityReviewPage";
import type { SecurityProjectOption } from "./SecurityReviewStart";

const PROJECTS: SecurityProjectOption[] = [
  { id: "proj-alpha", name: "alpha", trusted: true },
  { id: "proj-beta", name: "beta", trusted: true },
  { id: "proj-untrusted", name: "untrusted", trusted: false },
];

function makePreview(overrides: Partial<SecurityReviewPreview> = {}): SecurityReviewPreview {
  return {
    project_id: "proj-alpha",
    project_name: "alpha",
    base_ref: "HEAD",
    head_sha: "abc1234567890def",
    available_files: ["src/a.ts", "src/b.ts"],
    selected_files: [],
    omitted_files: [
      { path: "assets/logo.bin", reason: "Binary file excluded" },
      { path: "src/a.ts", reason: "Not selected" },
      { path: "src/b.ts", reason: "Not selected" },
    ],
    provider_name: "Orbyn Local Static Analyzer",
    model_name: "defensive-static-v1",
    destination_summary: "On-device only",
    retention_terms: "Stored locally for 30 days or until deleted.",
    cost_estimate: null,
    snapshot_digest: "digest-empty",
    ...overrides,
  };
}

function makeFinding(overrides: Partial<SecurityReviewFinding> = {}): SecurityReviewFinding {
  return {
    id: "find-1",
    severity: "low",
    title: "Excess diagnostic detail exposed",
    impact: "Stack traces can leak internal paths.",
    path: "src/a.ts",
    line: 12,
    redacted_evidence: "console.log(err.stack); // [hidden: API key]",
    confidence: "medium",
    suggested_fix: "Advice only: return a concise generic error message.",
    source: "Orbyn Local Static Analyzer (defensive-static-v1)",
    disposition: "open",
    ...overrides,
  };
}

function makeReport(overrides: Partial<SecurityReviewReport> = {}): SecurityReviewReport {
  return {
    id: "rep-1",
    project_id: "proj-alpha",
    project_name: "alpha",
    reviewed_head_sha: "abc1234567890def",
    current_head_sha: "abc1234567890def",
    stale: false,
    provider_name: "Orbyn Local Static Analyzer",
    model_name: "defensive-static-v1",
    created_at: "2026-12-14T02:00:00Z",
    retention_days: 30,
    status: "completed",
    reviewed_files: ["src/a.ts"],
    omitted_files: [{ path: "assets/logo.bin", reason: "Binary file excluded" }],
    findings: [],
    summary: "Reviewed 1 selected file.",
    ...overrides,
  };
}

afterEach(() => {
  vi.restoreAllMocks();
  window.location.hash = "";
});

describe("SecurityReviewPage", () => {
  it("R1: shows empty initial selection, omitted binary reason, redacted preview and Estimate unavailable without auto-submitting", async () => {
    const user = userEvent.setup();
    vi.spyOn(securityApi, "listReports").mockResolvedValue([]);
    const previewSpy = vi.spyOn(securityApi, "previewScope").mockImplementation(async (_pid, paths) => {
      if (paths.length === 0) return makePreview();
      return makePreview({
        selected_files: [
          {
            path: "src/a.ts",
            redacted_preview: 'export const token = "[hidden: API key]";',
            redacted_count: 1,
          },
        ],
        omitted_files: [
          { path: "assets/logo.bin", reason: "Binary file excluded" },
          { path: "src/b.ts", reason: "Not selected" },
        ],
        snapshot_digest: "digest-a",
      });
    });
    const startSpy = vi.spyOn(securityApi, "startReview").mockResolvedValue(makeReport());

    render(<SecurityReviewPage projects={PROJECTS} initialProjectId="proj-alpha" />);

    expect(await screen.findByText("Binary file excluded")).toBeInTheDocument();
    expect(screen.getByText("Estimate unavailable")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Request private review" })).toBeDisabled();
    expect(startSpy).not.toHaveBeenCalled();

    await user.click(screen.getByLabelText("src/a.ts"));
    expect(await screen.findByText('export const token = "[hidden: API key]";')).toBeInTheDocument();
    expect(screen.getByText("1 value redacted")).toBeInTheDocument();
    expect(previewSpy).toHaveBeenCalledWith("proj-alpha", ["src/a.ts"], expect.any(AbortSignal));
    expect(startSpy).not.toHaveBeenCalled();
  });

  it("R2: resets confirmation when selection changes, blocks untrusted project, and prevents double-submit", async () => {
    const user = userEvent.setup();
    vi.spyOn(securityApi, "listReports").mockResolvedValue([]);
    vi.spyOn(securityApi, "previewScope").mockImplementation(async (_pid, paths) =>
      makePreview({
        selected_files: paths.map((path) => ({
          path,
          redacted_preview: `// ${path}`,
          redacted_count: 0,
        })),
        snapshot_digest: `digest-${paths.join(",")}`,
      }),
    );

    let resolveStart!: (report: SecurityReviewReport) => void;
    const startSpy = vi.spyOn(securityApi, "startReview").mockImplementation(
      () => new Promise((resolve) => (resolveStart = resolve)),
    );

    render(<SecurityReviewPage projects={PROJECTS} initialProjectId="proj-alpha" />);

    await user.click(await screen.findByLabelText("src/a.ts"));
    const confirmBox = await screen.findByRole("checkbox", { name: /I confirm/i });
    await waitFor(() => expect(confirmBox).not.toBeDisabled());
    await user.click(confirmBox);
    expect(confirmBox).toBeChecked();

    // Changing selection resets confirmation immediately.
    await user.click(screen.getByLabelText("src/b.ts"));
    expect(confirmBox).not.toBeChecked();

    // Re-confirm and submit; rapid second click must not fire a second request.
    await waitFor(() => expect(confirmBox).not.toBeDisabled());
    await user.click(confirmBox);
    const submitBtn = screen.getByRole("button", { name: "Request private review" });
    await user.click(submitBtn);
    await user.click(submitBtn);
    expect(startSpy).toHaveBeenCalledTimes(1);
    expect(screen.getByText("Review requested")).toBeInTheDocument();

    resolveStart(makeReport());
    expect(await screen.findByText("No concerns reported in the reviewed changes")).toBeInTheDocument();

    // Switching to untrusted project blocks preview and shows untrusted banner.
    await user.click(screen.getByRole("button", { name: "New review" }));
    await user.click(screen.getByLabelText("Project"));
    await user.click(screen.getByRole("option", { name: "untrusted (Untrusted)" }));
    expect(await screen.findByText(/Project is untrusted/i)).toBeInTheDocument();
  });

  it("R3: distinguishes completed empty report from partial and cancelled states", async () => {
    const user = userEvent.setup();
    vi.spyOn(securityApi, "listReports").mockResolvedValue([
      {
        id: "rep-partial",
        project_id: "proj-alpha",
        reviewed_head_sha: "abc1234567890def",
        status: "partial",
        created_at: "2026-12-14T02:00:00Z",
        finding_count: 0,
        stale: false,
      },
      {
        id: "rep-cancelled",
        project_id: "proj-alpha",
        reviewed_head_sha: "abc1234567890def",
        status: "cancelled",
        created_at: "2026-12-14T01:00:00Z",
        finding_count: 0,
        stale: false,
      },
    ]);
    vi.spyOn(securityApi, "previewScope").mockResolvedValue(makePreview());
    vi.spyOn(securityApi, "getReport").mockImplementation(async (_pid, reportId) =>
      reportId === "rep-partial"
        ? makeReport({ id: "rep-partial", status: "partial", findings: [] })
        : makeReport({ id: "rep-cancelled", status: "cancelled", findings: [] }),
    );

    render(<SecurityReviewPage projects={PROJECTS} initialProjectId="proj-alpha" />);

    const historyButtons = await screen.findAllByRole("button", { name: /abc1234567/i });
    await user.click(historyButtons[0]!);
    expect(await screen.findByText(/Partial coverage\./i)).toBeInTheDocument();
    expect(screen.queryByText("No concerns reported in the reviewed changes")).toBeNull();

    await user.click(historyButtons[1]!);
    expect(await screen.findByText(/Review cancelled\./i)).toBeInTheDocument();
    expect(screen.queryByText("No concerns reported in the reviewed changes")).toBeNull();
  });

  it("R4: shows staleness banner, preserves filters on Back to report, and records Dismiss disposition", async () => {
    const user = userEvent.setup();
    const lowFinding = makeFinding({ id: "find-low", severity: "low", disposition: "open" });
    const highFinding = makeFinding({
      id: "find-high",
      severity: "high",
      title: "Dynamic code evaluation",
      disposition: "open",
    });

    vi.spyOn(securityApi, "listReports").mockResolvedValue([
      {
        id: "rep-stale",
        project_id: "proj-alpha",
        reviewed_head_sha: "1111111111aaaaaa",
        status: "completed",
        created_at: "2026-12-14T02:00:00Z",
        finding_count: 2,
        stale: true,
      },
    ]);
    vi.spyOn(securityApi, "previewScope").mockResolvedValue(makePreview());
    vi.spyOn(securityApi, "getReport").mockResolvedValue(
      makeReport({
        id: "rep-stale",
        reviewed_head_sha: "1111111111aaaaaa",
        current_head_sha: "2222222222bbbbbb",
        stale: true,
        findings: [lowFinding, highFinding],
      }),
    );
    const patchSpy = vi
      .spyOn(securityApi, "updateFindingDisposition")
      .mockResolvedValue({ ...lowFinding, disposition: "dismissed" });

    render(<SecurityReviewPage projects={PROJECTS} initialProjectId="proj-alpha" />);

    await user.click(await screen.findByRole("button", { name: /1111111111/i }));
    expect(await screen.findByText(/Changes since review\./i)).toBeInTheDocument();

    // Filter to Low severity only.
    await user.click(screen.getByLabelText("Filter by severity"));
    await user.click(screen.getByRole("option", { name: "Low" }));
    expect(screen.getByText("Excess diagnostic detail exposed")).toBeInTheDocument();
    expect(screen.queryByText("Dynamic code evaluation")).toBeNull();

    // Open finding detail, dismiss it, and go Back to report.
    await user.click(screen.getByRole("button", { name: /Excess diagnostic detail exposed/i }));
    expect(await screen.findByText(/Suggested defensive correction \(advice only\)/i)).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(patchSpy).toHaveBeenCalledWith("proj-alpha", "rep-stale", "find-low", "dismissed");
    expect(await screen.findByRole("button", { name: "Reopen" })).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Back to report" }));
    // Filter is preserved after Back to report.
    expect(screen.getByLabelText("Filter by severity")).toHaveTextContent("Low");
    expect(screen.queryByText("Dynamic code evaluation")).toBeNull();
  });

  it("R5: deletes report with confirmation and clears private state on project switch", async () => {
    const user = userEvent.setup();
    vi.spyOn(securityApi, "listReports").mockImplementation(async (projectId) =>
      projectId === "proj-alpha"
        ? [
            {
              id: "rep-del",
              project_id: "proj-alpha",
              reviewed_head_sha: "abc1234567890def",
              status: "completed",
              created_at: "2026-12-14T02:00:00Z",
              finding_count: 1,
              stale: false,
            },
          ]
        : [],
    );
    vi.spyOn(securityApi, "previewScope").mockImplementation(async (projectId) =>
      makePreview({
        project_id: projectId,
        project_name: projectId === "proj-alpha" ? "alpha" : "beta",
        available_files: projectId === "proj-alpha" ? ["src/a.ts"] : ["src/beta.ts"],
      }),
    );
    vi.spyOn(securityApi, "getReport").mockResolvedValue(
      makeReport({ id: "rep-del", findings: [makeFinding()] }),
    );
    const deleteSpy = vi.spyOn(securityApi, "deleteReport").mockResolvedValue(undefined);

    render(<SecurityReviewPage projects={PROJECTS} initialProjectId="proj-alpha" />);

    await user.click(await screen.findByRole("button", { name: /abc1234567/i }));
    expect(await screen.findByText("Excess diagnostic detail exposed")).toBeInTheDocument();

    // Delete report with confirmation.
    await user.click(screen.getByRole("button", { name: "Delete report" }));
    await user.click(screen.getByRole("button", { name: "Confirm delete" }));
    expect(deleteSpy).toHaveBeenCalledWith("proj-alpha", "rep-del");
    expect(await screen.findByText("No saved reports yet.")).toBeInTheDocument();

    // Switch project -> clears previous project's files and state.
    await user.click(screen.getByLabelText("Project"));
    await user.click(screen.getByRole("option", { name: "beta" }));
    expect(await screen.findByLabelText("src/beta.ts")).toBeInTheDocument();
    expect(screen.queryByLabelText("src/a.ts")).toBeNull();
  });

  it("R6: opens a deep-linked report and finding, resolves another project, and keeps the address in sync", async () => {
    const finding = makeFinding({ id: "find-route", title: "Deep-linked finding" });
    const report = makeReport({ id: "rep-route", findings: [finding] });
    vi.spyOn(securityApi, "listReports").mockImplementation(async (projectId) =>
      projectId === "proj-beta"
        ? [{
            id: report.id,
            project_id: "proj-beta",
            reviewed_head_sha: report.reviewed_head_sha,
            status: report.status,
            created_at: report.created_at,
            finding_count: 1,
            stale: false,
          }]
        : [],
    );
    const getReport = vi.spyOn(securityApi, "getReport").mockImplementation(async (projectId, reportId) => {
      if (projectId !== "proj-beta" || reportId !== report.id) {
        throw new ApiFailure("not_found", "Report not found.", 404);
      }
      return { ...report, project_id: "proj-beta", project_name: "beta" };
    });
    vi.spyOn(securityApi, "previewScope").mockResolvedValue(makePreview({ project_id: "proj-beta", project_name: "beta" }));

    window.location.hash = `#/security-review/${report.id}/findings/${finding.id}`;
    render(<SecurityReviewPage projects={PROJECTS} initialProjectId="proj-alpha" />);

    expect(await screen.findByText("Deep-linked finding")).toBeInTheDocument();
    expect(getReport).toHaveBeenCalledWith("proj-beta", report.id, expect.any(AbortSignal));

    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Back to report" }));
    expect(window.location.hash).toBe(`#/security-review/${report.id}`);
    expect(await screen.findByRole("button", { name: /Deep-linked finding/ })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: /Deep-linked finding/ }));
    expect(window.location.hash).toBe(`#/security-review/${report.id}/findings/${finding.id}`);
  });

  it("R7: reports a missing deep-linked report without showing a private report", async () => {
    vi.spyOn(securityApi, "listReports").mockResolvedValue([]);
    vi.spyOn(securityApi, "previewScope").mockResolvedValue(makePreview());
    const getReport = vi.spyOn(securityApi, "getReport").mockRejectedValue(
      new ApiFailure("not_found", "Report not found.", 404),
    );

    window.location.hash = "#/security-review/missing-report";
    render(<SecurityReviewPage projects={PROJECTS} initialProjectId="proj-alpha" />);

    expect(await screen.findByRole("alert")).toHaveTextContent("That report was not found in a trusted project.");
    expect(getReport).toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "Request private review" })).toBeInTheDocument();
  });

  it("R8: distinguishes a cross-project lookup failure from a missing report", async () => {
    vi.spyOn(securityApi, "listReports").mockImplementation(async (projectId) => {
      if (projectId === "proj-beta") {
        throw new ApiFailure("internal", "Lookup service unavailable.", 500);
      }
      return [];
    });
    vi.spyOn(securityApi, "previewScope").mockResolvedValue(makePreview());
    vi.spyOn(securityApi, "getReport").mockRejectedValue(
      new ApiFailure("not_found", "Report not found.", 404),
    );

    window.location.hash = "#/security-review/missing-report";
    render(<SecurityReviewPage projects={PROJECTS} initialProjectId="proj-alpha" />);

    expect(await screen.findByRole("alert")).toHaveTextContent("Lookup service unavailable.");
    expect(screen.queryByText("That report was not found in a trusted project.")).toBeNull();
  });

  it.each([401, 403])("R9: surfaces a %i access-loss error for a deep-linked report instead of loading forever", async (status) => {
    vi.spyOn(securityApi, "listReports").mockResolvedValue([]);
    vi.spyOn(securityApi, "previewScope").mockResolvedValue(makePreview());
    vi.spyOn(securityApi, "getReport").mockRejectedValue(
      new ApiFailure(status === 401 ? "unauthorized" : "forbidden", "Access denied.", status),
    );

    window.location.hash = "#/security-review/rep-denied";
    render(<SecurityReviewPage projects={PROJECTS} initialProjectId="proj-alpha" />);

    expect(await screen.findByText("Access denied.")).toBeInTheDocument();
    expect(screen.queryByText("Opening report")).toBeNull();
    expect(screen.getByRole("heading", { name: "Private security review" })).toBeInTheDocument();
  });
});
