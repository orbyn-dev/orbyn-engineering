import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import "../../../styles/toolcalls.css";
import "../../../styles/tools.css";
import { navigate, useRoute } from "../../../product/state/route";
import { useWorkspace } from "../../../product/state/workspace";
import { Loading } from "../../../product/ui/states";
import {
  ApiFailure,
  securityApi,
  type SecurityFindingDisposition,
  type SecurityReviewPreview,
  type SecurityReviewReport as ReportModel,
  type SecurityReviewSummary,
} from "./securityApi";
import { SecurityReviewFinding } from "./SecurityReviewFinding";
import {
  SecurityReviewReport,
  type DispositionFilter,
  type SeverityFilter,
} from "./SecurityReviewReport";
import { SecurityReviewStart, type SecurityProjectOption } from "./SecurityReviewStart";
import {
  ACCESS_REVOKED_MESSAGE,
  ACCESS_UNAVAILABLE_MESSAGE,
  EMPTY_PATHS,
  errorMessage,
  formatSummarySha,
  isAccessLoss,
  makeIdempotencyKey,
  normalizeSummaries,
  reportSummaryFromReport,
  togglePathSelection,
} from "./securityReviewHelpers";
import "./securityReview.css";

export interface SecurityReviewPageProps {
  /** Optional explicit project list (used by tests or standalone hosts); defaults to workspace projects. */
  projects?: SecurityProjectOption[];
  initialProjectId?: string;
}

type ViewMode = "start" | "report" | "finding";

export function SecurityReviewPage({
  projects: explicitProjects,
  initialProjectId,
}: SecurityReviewPageProps = {}) {
  const workspaceProjects = useWorkspace((state) => state.projects.data);
  const route = useRoute();
  const projectsLoaded = explicitProjects !== undefined || workspaceProjects !== null;
  const routeReportId = route.name === "security-review" ? route.reportId : undefined;
  const routeFindingId = route.name === "security-review" ? route.findingId : undefined;

  const projects = useMemo<SecurityProjectOption[]>(() => {
    if (explicitProjects) return explicitProjects;
    return (workspaceProjects ?? [])
      .filter((p) => !p.scratch && !p.library)
      .map((p) => ({ id: p.id, name: p.name, trusted: p.trusted }));
  }, [explicitProjects, workspaceProjects]);

  const [selectedProjectId, setSelectedProjectId] = useState<string>(
    () => initialProjectId ?? projects[0]?.id ?? "",
  );
  const [view, setView] = useState<ViewMode>("start");
  const [selectedPaths, setSelectedPaths] = useState<string[]>(EMPTY_PATHS);
  const [preview, setPreview] = useState<SecurityReviewPreview | null>(null);
  const [loadingPreview, setLoadingPreview] = useState(false);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const [previewSuspended, setPreviewSuspended] = useState(false);
  const [confirmed, setConfirmed] = useState(false);
  const [idempotencyKey, setIdempotencyKey] = useState<string>(makeIdempotencyKey);
  const [submitting, setSubmitting] = useState(false);
  const [cancelRequested, setCancelRequested] = useState(false);
  const [submitError, setSubmitError] = useState<string | null>(null);

  const [summaries, setSummaries] = useState<SecurityReviewSummary[]>([]);
  const [activeReport, setActiveReport] = useState<ReportModel | null>(null);
  const [activeFindingId, setActiveFindingId] = useState<string | null>(null);
  const [severityFilter, setSeverityFilter] = useState<SeverityFilter>("all");
  const [dispositionFilter, setDispositionFilter] = useState<DispositionFilter>("all");
  const [reportError, setReportError] = useState<string | null>(null);
  const [deleting, setDeleting] = useState(false);
  const [updatingFinding, setUpdatingFinding] = useState(false);
  const [refreshNonce, setRefreshNonce] = useState(0);
  const [routeError, setRouteError] = useState<string | null>(null);

  const listAbortRef = useRef<AbortController | null>(null);
  const previewAbortRef = useRef<AbortController | null>(null);
  const submitAbortRef = useRef<AbortController | null>(null);
  const reportAbortRef = useRef<AbortController | null>(null);
  const submitLockRef = useRef(false);
  const activeReportIdRef = useRef<string | null>(null);
  activeReportIdRef.current = activeReport?.id ?? null;

  // Ensure selectedProjectId stays valid when the project list arrives or shrinks.
  useEffect(() => {
    if (projects.length === 0) {
      if (selectedProjectId !== "") setSelectedProjectId("");
      return;
    }
    if (!projects.some((p) => p.id === selectedProjectId)) {
      setSelectedProjectId(projects[0]?.id ?? "");
    }
  }, [projects, selectedProjectId]);

  const selectedProject = useMemo(
    () => projects.find((p) => p.id === selectedProjectId) ?? null,
    [projects, selectedProjectId],
  );
  const selectedProjectIdValue = selectedProject?.id ?? null;
  const selectedProjectTrusted = selectedProject?.trusted ?? false;

  const abortPendingRequests = useCallback(() => {
    listAbortRef.current?.abort();
    previewAbortRef.current?.abort();
    submitAbortRef.current?.abort();
    reportAbortRef.current?.abort();
  }, []);

  const clearPrivateState = useCallback(() => {
    abortPendingRequests();
    submitLockRef.current = false;
    setPreview(null);
    setLoadingPreview(false);
    setSelectedPaths((prev) => (prev.length === 0 ? prev : EMPTY_PATHS));
    setConfirmed(false);
    setIdempotencyKey(makeIdempotencyKey());
    setSubmitting(false);
    setCancelRequested(false);
    setPreviewError(null);
    setSubmitError(null);
    setSummaries([]);
    setActiveReport(null);
    setActiveFindingId(null);
    setSeverityFilter("all");
    setDispositionFilter("all");
    setReportError(null);
    setView("start");
  }, [abortPendingRequests]);

  const suspendPreviewOnAccessLoss = useCallback(
    (message = ACCESS_UNAVAILABLE_MESSAGE) => {
      if (activeReportIdRef.current !== null) navigate({ name: "security-review" });
      clearPrivateState();
      setPreviewSuspended(true);
      setPreviewError(message);
    },
    [clearPrivateState],
  );

  // Abort any outstanding private requests when the page unmounts.
  useEffect(() => abortPendingRequests, [abortPendingRequests]);

  // Clear all private state on project switch or when project trust changes.
  useEffect(() => {
    clearPrivateState();
    setPreviewSuspended(false);
    setRouteError(null);
  }, [selectedProjectId, selectedProjectTrusted, clearPrivateState]);

  // Load report history when a trusted project is selected.
  useEffect(() => {
    if (!selectedProjectIdValue || !selectedProjectTrusted) return;
    listAbortRef.current?.abort();
    const controller = new AbortController();
    listAbortRef.current = controller;
    securityApi
      .listReports(selectedProjectIdValue, controller.signal)
      .then((items) => {
        if (!controller.signal.aborted) setSummaries(normalizeSummaries(items));
      })
      .catch((error) => {
        if (controller.signal.aborted) return;
        if (isAccessLoss(error)) {
          suspendPreviewOnAccessLoss();
        }
      });
    return () => controller.abort();
  }, [selectedProjectIdValue, selectedProjectTrusted, suspendPreviewOnAccessLoss]);

  // Fetch exact redacted preview whenever project, selected paths, or manual refresh changes,
  // unless preview is suspended after access loss until explicit retry or access change.
  useEffect(() => {
    if (!selectedProjectIdValue || !selectedProjectTrusted || previewSuspended) return;
    previewAbortRef.current?.abort();
    const controller = new AbortController();
    previewAbortRef.current = controller;
    setLoadingPreview(true);
    setPreviewError(null);

    securityApi
      .previewScope(selectedProjectIdValue, selectedPaths, controller.signal)
      .then((nextPreview) => {
        if (controller.signal.aborted) return;
        if (!nextPreview || typeof nextPreview !== "object") { setPreview(null); setConfirmed(false); setPreviewError("Could not read security review preview."); return; }
        setPreview((prev) => {
          if (
            !prev ||
            prev.snapshot_digest !== nextPreview.snapshot_digest ||
            prev.provider_name !== nextPreview.provider_name ||
            prev.model_name !== nextPreview.model_name
          ) {
            setConfirmed(false);
            setIdempotencyKey(makeIdempotencyKey());
          }
          return nextPreview;
        });
      })
      .catch((error) => {
        if (controller.signal.aborted) return;
        if (isAccessLoss(error)) {
          suspendPreviewOnAccessLoss();
        } else {
          setPreview(null);
          setConfirmed(false);
          setPreviewError(errorMessage(error));
        }
      })
      .finally(() => {
        if (!controller.signal.aborted) setLoadingPreview(false);
      });

    return () => controller.abort();
  }, [selectedProjectIdValue, selectedProjectTrusted, selectedPaths, refreshNonce, previewSuspended, suspendPreviewOnAccessLoss]);

  // A deep link names a saved report and optionally one finding of it. The report id is
  // resolved on the selected trusted project first (the common case), then across the
  // other trusted projects' report lists; switching project clears private state and the
  // next pass loads the report on its project.
  useEffect(() => {
    if (route.name !== "security-review" || !route.reportId || activeReportIdRef.current === route.reportId) return;
    if (!projectsLoaded) return;
    const controller = new AbortController();
    const reportId = route.reportId;
    setRouteError(null);
    void (async () => {
      if (selectedProject?.trusted) {
        try {
          const report = await securityApi.getReport(selectedProject.id, reportId, controller.signal);
          if (controller.signal.aborted) return;
          const findings = Array.isArray(report?.findings) ? report.findings : [];
          const finding = routeFindingId ? findings.find((item) => item.id === routeFindingId) : undefined;
          setActiveReport(report);
          setActiveFindingId(finding?.id ?? null);
          setView(finding ? "finding" : "report");
          setReportError(routeFindingId && !finding ? "That finding was not found in this report." : null);
          setRouteError(null);
          return;
        } catch (error) {
          if (controller.signal.aborted) return;
          if (isAccessLoss(error)) {
            clearPrivateState();
            setPreviewSuspended(true);
            setRouteError(errorMessage(error));
            return;
          }
          if (!(error instanceof ApiFailure) || error.status !== 404) {
            setRouteError(errorMessage(error));
            return;
          }
        }
      }
      let lookupError: unknown = null;
      for (const project of projects) {
        if (!project.trusted || project.id === selectedProject?.id) continue;
        try {
          const items = normalizeSummaries(await securityApi.listReports(project.id, controller.signal));
          if (controller.signal.aborted) return;
          if (items.some((item) => item.id === reportId)) {
            setSelectedProjectId(project.id);
            return;
          }
        } catch (error) {
          if (controller.signal.aborted) return;
          if (isAccessLoss(error)) continue;
          lookupError = error;
        }
      }
      if (!controller.signal.aborted) {
        setRouteError(lookupError ? errorMessage(lookupError) : "That report was not found in a trusted project.");
      }
    })();
    return () => controller.abort();
  }, [route, routeFindingId, projectsLoaded, projects, selectedProject, clearPrivateState]);

  useEffect(() => {
    if (route.name !== "security-review" || routeReportId) return;
    setView("start");
    setActiveFindingId(null);
    setReportError(null);
    setRouteError(null);
  }, [route.name, routeReportId]);

  useEffect(() => {
    if (route.name !== "security-review" || !routeReportId || !activeReport) return;
    if (routeReportId !== activeReport.id) return;
    if (routeFindingId) {
      const findings = Array.isArray(activeReport.findings) ? activeReport.findings : [];
      const finding = findings.find((item) => item.id === routeFindingId);
      if (finding) {
        setActiveFindingId(finding.id);
        setView("finding");
        setReportError(null);
      } else {
        setActiveFindingId(null);
        setView("report");
        setReportError("That finding was not found in this report.");
      }
      return;
    }
    setActiveFindingId(null);
    setView("report");
    setReportError(null);
  }, [route.name, routeReportId, routeFindingId, activeReport]);

  const handleTogglePath = useCallback((path: string) => {
    setConfirmed(false);
    setSubmitError(null);
    setIdempotencyKey(makeIdempotencyKey());
    setSelectedPaths((prev) => togglePathSelection(prev, path));
  }, []);

  const handleRefreshPreview = useCallback(() => {
    setPreviewSuspended(false);
    setRefreshNonce((n) => n + 1);
  }, []);

  const handleRequestReview = useCallback(async () => {
    if (!selectedProject || !selectedProject.trusted || !preview || !confirmed) return;
    if (submitLockRef.current || submitting) return;

    submitLockRef.current = true;
    setSubmitting(true);
    setCancelRequested(false);
    setSubmitError(null);

    const controller = new AbortController();
    submitAbortRef.current = controller;

    try {
      const report = await securityApi.startReview(
        {
          project_id: selectedProject.id,
          selected_paths: (Array.isArray(preview.selected_files) ? preview.selected_files : []).map((f) => f.path),
          snapshot_digest: preview.snapshot_digest,
          confirmed: true,
          idempotency_key: idempotencyKey,
        },
        controller.signal,
      );
      if (controller.signal.aborted) return;
      setActiveReport(report);
      setActiveFindingId(null);
      setSeverityFilter("all");
      setDispositionFilter("all");
      setReportError(null);
      setConfirmed(false);
      setIdempotencyKey(makeIdempotencyKey());
      setView("report");
      navigate({ name: "security-review", reportId: report.id });
      setSummaries((prev) => [
        reportSummaryFromReport(report),
        ...prev.filter((item) => item.id !== report.id),
      ]);
    } catch (error) {
      if (error instanceof DOMException && error.name === "AbortError") {
        setSubmitError(
          "Cancellation requested locally. No automatic retry was performed; refresh history to verify whether a report was recorded.",
        );
      } else if (isAccessLoss(error)) {
        suspendPreviewOnAccessLoss(ACCESS_REVOKED_MESSAGE);
      } else {
        setSubmitError(errorMessage(error));
        if (error instanceof ApiFailure && error.status === 409) {
          setConfirmed(false);
          setIdempotencyKey(makeIdempotencyKey());
        }
      }
    } finally {
      submitLockRef.current = false;
      setSubmitting(false);
      setCancelRequested(false);
    }
  }, [selectedProject, preview, confirmed, submitting, idempotencyKey, suspendPreviewOnAccessLoss]);

  const handleCancelRequest = useCallback(() => {
    setCancelRequested(true);
    submitAbortRef.current?.abort();
  }, []);

  const handleOpenReport = useCallback(
    async (reportId: string) => {
      if (!selectedProject || !selectedProject.trusted) return;
      reportAbortRef.current?.abort();
      const controller = new AbortController();
      reportAbortRef.current = controller;
      setReportError(null);

      try {
        const report = await securityApi.getReport(selectedProject.id, reportId, controller.signal);
        if (controller.signal.aborted) return;
        setActiveReport(report);
        setActiveFindingId(null);
        setView("report");
        navigate({ name: "security-review", reportId: report.id });
      } catch (error) {
        if (controller.signal.aborted) return;
        if (isAccessLoss(error)) {
          suspendPreviewOnAccessLoss();
        } else {
          setReportError(errorMessage(error));
        }
      }
    },
    [selectedProject, suspendPreviewOnAccessLoss],
  );

  const handleUpdateDisposition = useCallback(
    async (disposition: SecurityFindingDisposition) => {
      if (!selectedProject || !activeReport || !activeFindingId) return;
      setUpdatingFinding(true);
      setReportError(null);
      try {
        const updated = await securityApi.updateFindingDisposition(
          selectedProject.id,
          activeReport.id,
          activeFindingId,
          disposition,
        );
        setActiveReport((prev) =>
          prev
            ? {
                ...prev,
                findings: (Array.isArray(prev.findings) ? prev.findings : []).map((f) => (f.id === updated.id ? updated : f)),
              }
            : null,
        );
      } catch (error) {
        if (isAccessLoss(error)) {
          suspendPreviewOnAccessLoss();
        } else {
          setReportError(errorMessage(error));
        }
      } finally {
        setUpdatingFinding(false);
      }
    },
    [selectedProject, activeReport, activeFindingId, suspendPreviewOnAccessLoss],
  );

  const handleDeleteReport = useCallback(async () => {
    if (!selectedProject || !activeReport) return;
    setDeleting(true);
    setReportError(null);
    try {
      await securityApi.deleteReport(selectedProject.id, activeReport.id);
      const deletedId = activeReport.id;
      setSummaries((prev) => prev.filter((item) => item.id !== deletedId));
      setActiveReport(null);
      setActiveFindingId(null);
      setView("start");
      navigate({ name: "security-review" });
    } catch (error) {
      if (isAccessLoss(error)) {
        suspendPreviewOnAccessLoss();
      } else {
        setReportError(errorMessage(error));
      }
    } finally {
      setDeleting(false);
    }
  }, [selectedProject, activeReport, suspendPreviewOnAccessLoss]);

  const activeFinding = useMemo(
    () => (Array.isArray(activeReport?.findings) ? activeReport.findings : []).find((f) => f.id === activeFindingId) ?? null,
    [activeReport, activeFindingId],
  );
  const resolvingRouteReport =
    route.name === "security-review" &&
    routeReportId !== undefined &&
    activeReport?.id !== routeReportId &&
    routeError === null && !previewSuspended;

  return (
    <div className="psr-page">
      <div className="psr-layout">
        <div className="psr-main">
          {routeError && (
            <div className="psr-banner psr-banner-danger" role="alert">
              {routeError}
            </div>
          )}
          {resolvingRouteReport ? (
            <Loading label="Opening report" rows={4} />
          ) : (
            <>
          {view === "start" && (
            <SecurityReviewStart
              projects={projects}
              selectedProjectId={selectedProjectId}
              selectedProject={selectedProject}
              preview={preview}
              selectedPaths={selectedPaths}
              loadingPreview={loadingPreview}
              previewError={previewError}
              confirmed={confirmed}
              submitting={submitting}
              cancelRequested={cancelRequested}
              submitError={submitError}
              onSelectProject={setSelectedProjectId}
              onTogglePath={handleTogglePath}
              onRefreshPreview={handleRefreshPreview}
              onConfirmedChange={setConfirmed}
              onRequestReview={handleRequestReview}
              onCancelRequest={handleCancelRequest}
            />
          )}

          {view === "report" && activeReport && (
            <SecurityReviewReport
              report={activeReport}
              severityFilter={severityFilter}
              dispositionFilter={dispositionFilter}
              deleting={deleting}
              error={reportError}
              onSeverityFilterChange={setSeverityFilter}
              onDispositionFilterChange={setDispositionFilter}
              onSelectFinding={(finding) => {
                setActiveFindingId(finding.id);
                setReportError(null);
                setView("finding");
                navigate({ name: "security-review", reportId: activeReport.id, findingId: finding.id });
              }}
              onDeleteReport={handleDeleteReport}
              onStartNewReview={() => {
                setActiveFindingId(null);
                setView("start");
                navigate({ name: "security-review" });
              }}
            />
          )}

          {view === "finding" && activeReport && activeFinding && (
            <SecurityReviewFinding
              finding={activeFinding}
              reviewedHeadSha={activeReport.reviewed_head_sha}
              stale={activeReport.stale}
              updating={updatingFinding}
              error={reportError}
              onBackToReport={() => {
                setActiveFindingId(null);
                setReportError(null);
                setView("report");
                navigate({ name: "security-review", reportId: activeReport.id });
              }}
              onUpdateDisposition={handleUpdateDisposition}
            />
          )}
            </>
          )}
        </div>

        <aside className="psr-history" aria-label="Saved private reports">
          <div className="psr-card">
            <h3 className="psr-section-title">Private reports</h3>
            <p className="psr-muted">
              Owner-only local reports for {selectedProject?.name ?? "this project"}.
            </p>
            {summaries.length === 0 ? (
              <p className="psr-muted">No saved reports yet.</p>
            ) : (
              <ul className="psr-history-list">
                {summaries.map((item) => {
                  const selected = activeReport?.id === item.id && view !== "start";
                  return (
                    <li key={item.id}>
                      <button
                        type="button"
                        className={`psr-history-item${selected ? " is-selected" : ""}`}
                        onClick={() => handleOpenReport(item.id)}
                      >
                        <span className="psr-mono">{formatSummarySha(item.reviewed_head_sha)}</span>
                        <span className="psr-history-meta">
                          {item.finding_count}{" "}
                          {item.finding_count === 1 ? "concern" : "concerns"}
                          {item.stale ? " · Stale" : ""}
                        </span>
                      </button>
                    </li>
                  );
                })}
              </ul>
            )}
          </div>
        </aside>
      </div>
    </div>
  );
}
