import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createMockApi } from "../../../../mock/api";
import { setViewportWidth } from "../../../test-support";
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
    expect(screen.getByText("Omitted files (1)")).toBeInTheDocument();
    expect(screen.queryByText("Not selected")).toBeNull();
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

  it("R10: handles non-array or malformed listReports payloads and missing reviewed_head_sha without crashing", async () => {
    vi.spyOn(securityApi, "previewScope").mockResolvedValue(makePreview());
    vi.spyOn(securityApi, "listReports").mockResolvedValueOnce({ unexpected: true } as unknown as never);
    const first = render(<SecurityReviewPage projects={PROJECTS} initialProjectId="proj-alpha" />);
    expect(await screen.findByText("No saved reports yet.")).toBeInTheDocument();
    first.unmount();

    vi.spyOn(securityApi, "listReports").mockResolvedValueOnce([
      { id: "not-a-summary", name: "proj-alpha", path: "/tmp/a" },
      { id: "rep-missing-sha", project_id: "proj-alpha", reviewed_head_sha: undefined, status: "completed", created_at: "2026-12-14T02:00:00Z", finding_count: 1, stale: false },
    ] as unknown as never);
    render(<SecurityReviewPage projects={PROJECTS} initialProjectId="proj-alpha" />);
    expect(await screen.findByText("—")).toBeInTheDocument();
    expect(screen.getByText("1 concern")).toBeInTheDocument();
  });

  it("R11: renders h1 with data-page-title, tabIndex=-1, and NarrowBack on phone across start and report views", async () => {
    setViewportWidth(390);
    const user = userEvent.setup();
    vi.spyOn(securityApi, "listReports").mockResolvedValue([
      { id: "rep-1", project_id: "proj-alpha", reviewed_head_sha: "abc1234567890def", status: "completed", created_at: "2026-12-14T02:00:00Z", finding_count: 0, stale: false },
    ]);
    vi.spyOn(securityApi, "previewScope").mockResolvedValue(makePreview());
    vi.spyOn(securityApi, "getReport").mockResolvedValue(makeReport());

    render(<SecurityReviewPage projects={PROJECTS} initialProjectId="proj-alpha" />);
    const startH1 = await screen.findByRole("heading", { level: 1, name: "Private security review" });
    expect(startH1).toHaveAttribute("data-page-title");
    expect(startH1).toHaveAttribute("tabindex", "-1");
    expect(screen.getByRole("link", { name: "Back to threads" })).toHaveAttribute("href", "#/");

    await user.click(await screen.findByRole("button", { name: /abc1234567/ }));
    const reportH1 = await screen.findByRole("heading", { level: 1, name: "Private review report" });
    expect(reportH1).toHaveAttribute("data-page-title");
    expect(reportH1).toHaveAttribute("tabindex", "-1");
    expect(screen.getByRole("link", { name: "Back to threads" })).toHaveAttribute("href", "#/");
    setViewportWidth(1200);
  });

  it("R12: mock workspace routes answer security-reviews list, detail, and preview without falling through to projects", () => {
    const api = createMockApi();
    const list = api.handle("GET", "/api/projects/p-app/security-reviews");
    expect(list.status).toBe(200);
    const summaries = list.body as Array<{ id: string; reviewed_head_sha: string }>;
    expect(Array.isArray(summaries)).toBe(true);
    expect(summaries.length).toBeGreaterThan(0);
    expect(typeof summaries[0]!.reviewed_head_sha).toBe("string");

    const detail = api.handle("GET", `/api/projects/p-app/security-reviews/${summaries[0]!.id}`);
    expect(detail.status).toBe(200);
    expect((detail.body as { id: string }).id).toBe(summaries[0]!.id);

    const preview = api.handle("POST", "/api/projects/p-app/security-reviews/preview", {
      project_id: "p-app",
      selected_paths: ["web/src/api/client.ts"],
    });
    expect(preview.status).toBe(200);
    expect((preview.body as { selected_files: unknown[] }).selected_files).toHaveLength(1);

    // Deleting a report and creating another never reuses an existing report ID.
    const createPayload = {
      project_id: "p-app",
      selected_paths: ["web/src/api/client.ts"],
      snapshot_digest: "sha256:test",
      confirmed: true,
      idempotency_key: "k-1",
    };
    const createdA = api.handle("POST", "/api/projects/p-app/security-reviews", createPayload);
    expect(createdA.status).toBe(201);
    const idA = (createdA.body as { id: string }).id;
    expect(idA).not.toBe(summaries[0]!.id);
    expect(api.handle("DELETE", `/api/projects/p-app/security-reviews/${summaries[0]!.id}`).status).toBe(204);
    const createdB = api.handle("POST", "/api/projects/p-app/security-reviews", { ...createPayload, idempotency_key: "k-2" });
    expect(createdB.status).toBe(201);
    expect((createdB.body as { id: string }).id).not.toBe(idA);
  });

  it("R13: moves focus to Cancel in delete alertdialog, restores focus to Delete report on Cancel and Escape, and does not steal external focus", async () => {
    const user = userEvent.setup();
    vi.spyOn(securityApi, "listReports").mockResolvedValue([
      {
        id: "rep-focus",
        project_id: "proj-alpha",
        reviewed_head_sha: "abc1234567890def",
        status: "completed",
        created_at: "2026-12-14T02:00:00Z",
        finding_count: 0,
        stale: false,
      },
    ]);
    vi.spyOn(securityApi, "previewScope").mockResolvedValue(makePreview());
    vi.spyOn(securityApi, "getReport").mockResolvedValue(makeReport({ id: "rep-focus" }));

    render(<SecurityReviewPage projects={PROJECTS} initialProjectId="proj-alpha" />);
    await user.click(await screen.findByRole("button", { name: /abc1234567/i }));
    const deleteTrigger = await screen.findByRole("button", { name: "Delete report" });

    // Opening delete confirmation focuses Cancel inside alertdialog
    await user.click(deleteTrigger);
    const alertDialog = screen.getByRole("alertdialog", { name: "Confirm report deletion" });
    const cancelBtn = screen.getByRole("button", { name: "Cancel" });
    expect(alertDialog).toContainElement(cancelBtn);
    await waitFor(() => expect(cancelBtn).toHaveFocus());

    // Clicking Cancel closes alertdialog and restores focus to Delete report
    await user.click(cancelBtn);
    expect(screen.queryByRole("alertdialog")).toBeNull();
    await waitFor(() => expect(screen.getByRole("button", { name: "Delete report" })).toHaveFocus());

    // Pressing Escape inside alertdialog dismisses it and restores focus to Delete report
    await user.click(screen.getByRole("button", { name: "Delete report" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Cancel" })).toHaveFocus());
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("alertdialog")).toBeNull();
    await waitFor(() => expect(screen.getByRole("button", { name: "Delete report" })).toHaveFocus());

    // Dismissing while focus is outside the alertdialog does not steal external focus
    await user.click(screen.getByRole("button", { name: "Delete report" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Cancel" })).toHaveFocus());
    const newReviewBtn = screen.getByRole("button", { name: "New review" });
    newReviewBtn.focus();
    expect(newReviewBtn).toHaveFocus();
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(newReviewBtn).toHaveFocus();
  });
});
