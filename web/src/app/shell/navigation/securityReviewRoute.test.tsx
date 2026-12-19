import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  ApiFailure,
  securityApi,
  type SecurityReviewFinding,
  type SecurityReviewPreview,
  type SecurityReviewReport,
  type SecurityReviewSummary,
} from "../../../features/tools/security/securityApi";
import { useUi } from "../../../product/state/ui";
import { installMockFetch } from "../../../test-support";
import "../../../features/tools";
import "../../routeScreens.test-support";
import { App } from "../../App";

function makePreview(projectId = "p-app"): SecurityReviewPreview {
  return {
    project_id: projectId,
    project_name: "orbyn-engineering-app",
    base_ref: "HEAD",
    head_sha: "abc1234567890def",
    available_files: ["src/a.ts"],
    selected_files: [],
    omitted_files: [],
    provider_name: "Orbyn Local Static Analyzer",
    model_name: "defensive-static-v1",
    destination_summary: "On-device only",
    retention_terms: "Stored locally for 30 days or until deleted.",
    cost_estimate: null,
    snapshot_digest: "digest-route",
  };
}

function makeFinding(overrides: Partial<SecurityReviewFinding> = {}): SecurityReviewFinding {
  return {
    id: "find-low",
    severity: "low",
    title: "Low finding",
    impact: "A low finding impact.",
    path: "src/a.ts",
    line: 4,
    redacted_evidence: "const token = \"[hidden: API key]\";",
    confidence: "medium",
    suggested_fix: "Return a generic error.",
    source: "Orbyn Local Static Analyzer (defensive-static-v1)",
    disposition: "open",
    ...overrides,
  };
}

function makeReport(overrides: Partial<SecurityReviewReport> = {}): SecurityReviewReport {
  return {
    id: "rep-route",
    project_id: "p-app",
    project_name: "orbyn-engineering-app",
    reviewed_head_sha: "abc1234567890def",
    current_head_sha: "abc1234567890def",
    stale: false,
    provider_name: "Orbyn Local Static Analyzer",
    model_name: "defensive-static-v1",
    created_at: "2026-12-19T02:00:00Z",
    retention_days: 30,
    status: "completed",
    reviewed_files: ["src/a.ts"],
    omitted_files: [],
    findings: [],
    summary: "Reviewed 1 selected file.",
    ...overrides,
  };
}

function makeSummary(report: SecurityReviewReport): SecurityReviewSummary {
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

beforeEach(() => {
  installMockFetch();
  useUi.setState({ projectFolders: true });
  useUi.getState().setPrefs({ welcomeDone: true });
  window.location.hash = "";
});

afterEach(() => {
  window.location.hash = "";
  vi.restoreAllMocks();
});

describe("SecurityReviewPage on the app route", () => {
  it("shows opening while a deep-linked finding resolves and never flashes start", async () => {
    const finding = makeFinding({ id: "find-route", title: "Deep-linked finding" });
    const report = makeReport({ findings: [finding] });
    let resolveReport!: (report: SecurityReviewReport) => void;
    const pending = new Promise<SecurityReviewReport>((resolve) => {
      resolveReport = resolve;
    });
    const getReport = vi.spyOn(securityApi, "getReport").mockImplementation((projectId, reportId) => {
      if (projectId === "p-app" && reportId === report.id) return pending;
      return Promise.reject(new ApiFailure("not_found", "Report not found.", 404));
    });
    vi.spyOn(securityApi, "listReports").mockResolvedValue([makeSummary(report)]);
    vi.spyOn(securityApi, "previewScope").mockResolvedValue(makePreview());

    window.location.hash = `#/security-review/${report.id}/findings/${finding.id}`;
    render(<App />);

    expect(await screen.findByText("Opening report")).toBeInTheDocument();
    expect(screen.queryByText("Private security review")).toBeNull();
    await act(async () => {
      resolveReport(report);
      await Promise.resolve();
    });
    expect(await screen.findByRole("heading", { name: "Deep-linked finding" })).toBeInTheDocument();
    expect(screen.queryByText("Private security review")).toBeNull();
    expect(getReport).toHaveBeenCalledTimes(1);
  });

  it("keeps the screen mounted across report and finding routes without a second getReport", async () => {
    const lowFinding = makeFinding({ id: "find-low", severity: "low", title: "Low finding" });
    const highFinding = makeFinding({ id: "find-high", severity: "high", title: "High finding" });
    const report = makeReport({ findings: [lowFinding, highFinding] });
    const getReport = vi.spyOn(securityApi, "getReport").mockResolvedValue(report);
    vi.spyOn(securityApi, "listReports").mockResolvedValue([makeSummary(report)]);
    vi.spyOn(securityApi, "previewScope").mockResolvedValue(makePreview());
    const user = userEvent.setup();

    window.location.hash = `#/security-review/${report.id}`;
    render(<App />);

    expect(await screen.findByRole("heading", { name: "Private review report" })).toBeInTheDocument();
    expect(getReport).toHaveBeenCalledTimes(1);
    await user.click(screen.getByLabelText("Filter by severity"));
    await user.click(screen.getByRole("option", { name: "Low" }));
    expect(screen.getByText("Low finding")).toBeInTheDocument();
    expect(screen.queryByText("High finding")).toBeNull();

    await user.click(screen.getByRole("button", { name: /Low finding/ }));
    expect(await screen.findByRole("heading", { name: "Low finding" })).toBeInTheDocument();
    expect(window.location.hash).toBe(`#/security-review/${report.id}/findings/${lowFinding.id}`);
    expect(getReport).toHaveBeenCalledTimes(1);

    await user.click(screen.getByRole("button", { name: "Back to report" }));
    expect(await screen.findByLabelText("Filter by severity")).toHaveTextContent("Low");
    expect(getReport).toHaveBeenCalledTimes(1);
    expect(screen.queryByText("Private security review")).toBeNull();
  });

  it.each([401, 403])("shows a %i access-loss error for a deep-linked report instead of spinning", async (status) => {
    vi.spyOn(securityApi, "getReport").mockRejectedValue(
      new ApiFailure(status === 401 ? "unauthorized" : "forbidden", "Access denied.", status),
    );
    vi.spyOn(securityApi, "listReports").mockResolvedValue([]);
    vi.spyOn(securityApi, "previewScope").mockResolvedValue(makePreview());

    window.location.hash = `#/security-review/${status}-report`;
    render(<App />);

    expect(await screen.findByText("Access denied.")).toBeInTheDocument();
    expect(screen.queryByText("Opening report")).toBeNull();
    expect(screen.getByRole("heading", { name: "Private security review" })).toBeInTheDocument();
  });
});
