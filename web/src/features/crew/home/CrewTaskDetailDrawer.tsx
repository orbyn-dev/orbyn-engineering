import { X } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type JSX } from "react";
import { ApiFailure } from "../../../api/client";
import type { FlowCell } from "../../../generated/FlowCell";
import type { FlowStage } from "../../../generated/FlowStage";
import type { FlowTaskDetail } from "../../../generated/FlowTaskDetail";
import { useActivityReconnect, visibleTaskWrite } from "../writes/useActivityReconnect";
import { useConnection } from "../../../product/state/connection";
import { navigate, routeHref } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { ErrorState, Loading } from "../../../product/ui/states";
import { Button, IconButton } from "../../../ui/controls";
import { tabbables } from "../../../ui/focusReturn";
import { BotFace, type BotFaceStyle, type BotRole as CanonicalBotRole } from "../bot-faces";
import { ReviewConsents } from "../flow/live/ReviewConsent";
import { taskFinal } from "../flow/live/model";
import { useFlowTask } from "../flow/live/useFlow";
import { ConfirmWrite, WriteStatus } from "../writes/TaskWrite";
import { runWrite, useWrites } from "../writes/store";
import {
  PLAIN_STATUS,
  botStateForPlainStatus,
  formatScrubbedError,
  friendlyBotName,
  friendlyTaskTitle,
  inferCanonicalBotRole,
  type PlainStatusKey,
} from "./crewFormat";
import { isClickableCrewPath, openCrewPathInCode } from "../runpage/link";
import { resolveConfiguredBotAvatar, useCrewProfiles } from "./crewProfileStore";

export interface CrewTaskDetailDrawerProps {
  taskId: string | null;
  projectId: string | null;
  threadId?: string | null;
  botRole?: CanonicalBotRole;
  botFaceStyle?: BotFaceStyle;
  botName?: string;
  triggerEl?: HTMLElement | null;
  onClose(): void;
  onReload?(): void;
}

const STAGE_LABEL: Record<FlowStage, string> = {
  brief: "Brief",
  route: "Route",
  build: "Build",
  checks: "Checks",
  code: "Code review",
  security: "Security review",
  finding: "Finding check",
  merge: "Merge queue",
  main: "Main",
  you: "You",
};

function plainStatusForDetail(detail: FlowTaskDetail): PlainStatusKey {
  const { row, you } = detail;
  if (row.state === "failed" || row.state === "stopped" || row.could_not_start) {
    return "failed";
  }
  if (
    row.state === "needs_person" ||
    you?.review_state === "waiting" ||
    row.cells.some((cell) => cell.state === "needs_you" || cell.state === "review_waiting") ||
    detail.review_consents?.some((consent) => consent.state === "waiting")
  ) {
    return "waiting";
  }
  if (row.state === "passed" || row.state === "cancelled") {
    return "done";
  }
  return "working";
}

function stageToneAndCopy(cell: FlowCell): {
  tone: PlainStatusKey;
  label: string;
} {
  const checksSummary =
    cell.stage === "checks" && cell.passed != null && cell.of != null
      ? `${cell.passed} of ${cell.of}`
      : null;
  if (cell.state === "failed") {
    return {
      tone: "failed",
      label: checksSummary ? `Failed (${checksSummary})` : "Failed",
    };
  }
  if (cell.state === "needs_you" || cell.state === "review_waiting") {
    return { tone: "waiting", label: "Waiting on you" };
  }
  if (cell.state === "running") {
    return {
      tone: "working",
      label: checksSummary ? `Working (${checksSummary})` : "Working",
    };
  }
  return {
    tone: "done",
    label: checksSummary ? `${checksSummary} passed` : "Done",
  };
}

function detailNotice(detail: FlowTaskDetail, status: PlainStatusKey): string | null {
  const needsPerson = formatScrubbedError(detail.you?.needs_person);
  if (needsPerson) return needsPerson;
  if (detail.row.stop_detail === "worker_stopped_twice") {
    return "Worker stopped again after resuming once.";
  }
  if (detail.row.could_not_start) {
    return "Task could not start on the routed engine.";
  }
  if (status === "failed") {
    if (taskFinal(detail.row.state)) {
      const gateReason = detail.gates.find(
        (gate) => gate.reason && (gate.decision === "fail" || gate.decision === "confirmed"),
      )?.reason;
      const scrubbed = formatScrubbedError(gateReason);
      if (scrubbed) return scrubbed;
    }
    return "Task stopped before completing.";
  }
  if (detail.you?.review_state === "waiting") {
    return "Merged and waiting for your review.";
  }
  return null;
}

export function CrewTaskDetailDrawer({
  taskId,
  projectId,
  threadId,
  botRole,
  botFaceStyle,
  botName,
  triggerEl,
  onClose,
  onReload,
}: CrewTaskDetailDrawerProps): JSX.Element | null {
  const enabled = Boolean(taskId);
  const read = useFlowTask(taskId ?? "", enabled);
  // A failed refresh retains the previous payload in useAsync. Never offer actions on that snapshot.
  const detail = read.status === "ready" && read.data.row.id === taskId ? read.data : null;
  const globalProfile = useCrewProfiles((state) => state.global);
  const botAnimations = globalProfile.botAnimations;
  const projectProfile = useCrewProfiles((state) => (projectId ? state.projects[projectId] : undefined));
  const uiAnimations = useUi((state) => state.botAnimations);
  const animated = uiAnimations && botAnimations !== "off";
  const remote = useConnection((state) => state.remote);
  const ops = useWrites((state) => state.ops);
  const op = taskId ? ops[taskId] : undefined;
  const offline = useActivityReconnect(enabled ? read.reloadNow : undefined);
  const busy = offline || read.refreshing || op?.phase === "busy";
  const [retryTarget, setRetryTarget] = useState<string | null>(null);
  const confirmRetry = Boolean(retryTarget && retryTarget === taskId && !busy && !remote && detail?.row.could_not_start);
  useEffect(() => {
    if (retryTarget && !confirmRetry) setRetryTarget(null);
  }, [retryTarget, confirmRetry]);

  const closeBtnRef = useRef<HTMLButtonElement>(null);
  const drawerRef = useRef<HTMLElement>(null);
  const restoreTargetRef = useRef<HTMLElement | null>(null);
  const wasOpenRef = useRef(false);
  const consentReloadRef = useRef(false);

  const restoreFocus = useCallback(() => {
    const target = restoreTargetRef.current;
    restoreTargetRef.current = null;
    wasOpenRef.current = false;
    if (target && target.isConnected) {
      target.focus();
    }
  }, []);

  const handleClose = useCallback(() => {
    setRetryTarget(null);
    consentReloadRef.current = false;
    restoreFocus();
    onClose();
  }, [onClose, restoreFocus]);

  useEffect(() => {
    if (taskId) {
      if (!wasOpenRef.current) {
        wasOpenRef.current = true;
        restoreTargetRef.current =
          triggerEl ?? (document.activeElement instanceof HTMLElement ? document.activeElement : null);
        closeBtnRef.current?.focus();
      } else if (triggerEl) {
        restoreTargetRef.current = triggerEl;
      }
      return;
    }
    setRetryTarget(null);
    consentReloadRef.current = false;
    if (wasOpenRef.current) {
      restoreFocus();
    }
  }, [taskId, triggerEl, restoreFocus]);

  useLayoutEffect(() => {
    if (!consentReloadRef.current) return;
    consentReloadRef.current = false;
    if (taskId && !drawerRef.current?.contains(document.activeElement)) {
      closeBtnRef.current?.focus();
    }
  }, [taskId, detail, read.status]);

  useEffect(() => {
    return () => {
      if (wasOpenRef.current) {
        restoreFocus();
      }
    };
  }, [restoreFocus]);

  useEffect(() => {
    if (!taskId) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      if (event.key === "Escape") {
        if (confirmRetry) return;
        event.preventDefault();
        handleClose();
        return;
      }
      if (event.key !== "Tab" || confirmRetry) return;
      const drawer = drawerRef.current;
      if (!drawer) return;
      const nestedDialog = event.target instanceof Element ? event.target.closest("dialog[open]") : null;
      if (nestedDialog) return;
      const items = tabbables(drawer);
      if (items.length === 0) {
        event.preventDefault();
        return;
      }
      const first = items[0]!;
      const last = items[items.length - 1]!;
      const active = document.activeElement;
      if (event.shiftKey) {
        if (active === first || !drawer.contains(active)) {
          event.preventDefault();
          last.focus();
        }
      } else if (active === last || !drawer.contains(active)) {
        event.preventDefault();
        first.focus();
      }
    };
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [taskId, confirmRetry, handleClose]);

  if (!taskId) return null;

  const missing = read.status === "error" && read.error instanceof ApiFailure && [401, 403, 404].includes(read.error.status);
  const plainStatus: PlainStatusKey = detail ? plainStatusForDetail(detail) : read.status === "error" ? "failed" : "working";
  const statusInfo = PLAIN_STATUS[plainStatus];
  const resolvedRole: CanonicalBotRole =
    botRole ??
    inferCanonicalBotRole(botName ?? detail?.row.owner ?? detail?.row.kind, "builder");
  const resolvedBotName = friendlyBotName(botName ?? detail?.row.owner, resolvedRole);
  const resolvedAvatar = resolveConfiguredBotAvatar(
    globalProfile,
    projectProfile,
    resolvedRole,
    undefined,
    { botName: botName ?? detail?.row.owner, ...(botFaceStyle ? { face_style: botFaceStyle } : {}) },
  );
  const title = detail ? friendlyTaskTitle(detail.row.name, "Team task") : "Task details";

  const setupHref = routeHref({
    name: "crew",
    tab: "setup",
    ...(projectId ? { repo: projectId } : {}),
  });

  const isActive = detail
    ? !["passed", "stopped", "cancelled"].includes(detail.row.state)
    : false;
  const canRetry = Boolean(detail?.row.could_not_start);

  const meaningfulCells = detail
    ? detail.row.cells.filter(
        (cell) => cell.state !== "pending" && cell.state !== "skipped",
      )
    : [];

  const runtimeParts = detail
    ? [detail.route?.engine ?? detail.row.engine ?? null, detail.route?.model ?? null].filter(
        (part): part is string => Boolean(part && part.trim()),
      )
    : [];
  const summaryLine = [resolvedBotName, ...runtimeParts].join(" · ");
  const notice = detail ? detailNotice(detail, plainStatus) : null;
  const purpose = detail ? formatScrubbedError(detail.brief.purpose) : null;
  const remoteWhy = remote ? "Not available from another computer" : offline ? "Reconnect to continue" : undefined;

  const triggerReload = () => {
    void read.reload();
    onReload?.();
  };

  const handleConsentChanged = () => {
    // The answered card unmounts once the reload lands; rescue focus into the drawer if it drops.
    consentReloadRef.current = true;
    triggerReload();
  };

  return (
    <div
      className="ch-drawer-backdrop"
      onClick={(event) => {
        if (event.target === event.currentTarget) handleClose();
      }}
    >
      <aside
        ref={drawerRef}
        className="ch-drawer"
        role="dialog"
        aria-modal="true"
        aria-label={title}
      >
        <header className="ch-drawer-head">
          <div className="ch-drawer-title-group">
            <BotFace
              role={resolvedRole}
              faceStyle={resolvedAvatar.faceStyle}
              shape={resolvedAvatar.silhouetteShape}
              color={resolvedAvatar.color}
              sunglasses={resolvedAvatar.sunglasses}
              phaseSeed={botName ?? detail?.row.owner ?? resolvedRole}
              state={detail ? botStateForPlainStatus(plainStatus) : "idle"}
              size={28}
              halo
              animated={animated}
            />
            <div className="ch-drawer-titles">
              <h2 className="ch-drawer-title">{title}</h2>
              {detail ? (
                <span className="ch-status-pill" data-tone={statusInfo.key}>
                  {detail.row.state === "stopped" ? "Stopped" : statusInfo.label}
                </span>
              ) : null}
            </div>
          </div>
          <IconButton
            ref={closeBtnRef}
            label="Close"
            onClick={handleClose}
          >
            <X size={16} aria-hidden />
          </IconButton>
        </header>

        <div className="ch-drawer-body">
          {read.status === "loading" ? (
            <Loading label="Reading task details" rows={3} />
          ) : !detail ? (
            <div className="ch-drawer-missing">
              {read.status !== "error" || missing ? (
                <p className="ch-drawer-empty-copy">
                  This task is no longer available
                </p>
              ) : (
                <ErrorState
                  title="Can’t read task details"
                  failure={read.error}
                  onRetry={() => void read.reload()}
                />
              )}
              <Button tone="secondary" small onClick={handleClose}>
                Back to Activity
              </Button>
            </div>
          ) : (
            <>
              <p className="ch-drawer-summary">{summaryLine}</p>

              {purpose ? (
                <section className="ch-drawer-section" aria-label="Goal">
                  <h3 className="ch-drawer-label">Goal</h3>
                  <p className="ch-drawer-copy">{purpose}</p>
                </section>
              ) : null}

              {detail.brief.files.length > 0 ? (
                <section className="ch-drawer-section" aria-label="Files">
                  <h3 className="ch-drawer-label">Files</h3>
                  <p className="ch-drawer-copy">
                    {detail.brief.files.map((file, index) => (
                      <span key={`${file}:${index}`}>
                        {index > 0 ? ", " : null}
                        {isClickableCrewPath(file) ? (
                          <button
                            type="button"
                            className="linkish"
                            title={`Open ${file} in Code`}
                            onClick={() => openCrewPathInCode(file, { projectId, threadId })}
                          >
                            <code>{file}</code>
                          </button>
                        ) : (
                          <code>{file}</code>
                        )}
                      </span>
                    ))}
                  </p>
                </section>
              ) : null}

              {detail.findings.length > 0 ? (
                <section className="ch-drawer-section" aria-label="Findings">
                  <h3 className="ch-drawer-label">Findings</h3>
                  <ul className="ch-drawer-stages">
                    {detail.findings.slice(0, 6).map((finding) => {
                      const where = `${finding.path}${finding.line > 0 ? `:${finding.line}` : ""}`;
                      return (
                        <li key={finding.id} className="ch-drawer-stage">
                          <span className="ch-drawer-stage-name">{finding.claim}</span>
                          {finding.path && isClickableCrewPath(finding.path) ? (
                            <button
                              type="button"
                              className="linkish"
                              title={`Open ${where} in Code`}
                              onClick={() =>
                                openCrewPathInCode(finding.path, {
                                  projectId,
                                  threadId,
                                  line: finding.line > 0 ? finding.line : null,
                                })
                              }
                            >
                              <code>{where}</code>
                            </button>
                          ) : (
                            <code>{where}</code>
                          )}
                        </li>
                      );
                    })}
                  </ul>
                </section>
              ) : null}

              {notice ? (
                <div
                  className={
                    plainStatus === "failed" ? "ch-pv-error" : "ch-drawer-notice"
                  }
                  role={plainStatus === "failed" ? "alert" : "status"}
                >
                  <span>{notice}</span>
                </div>
              ) : null}

              <ReviewConsents
                consents={detail.review_consents}
                onChanged={handleConsentChanged}
              />

              {meaningfulCells.length > 0 ? (
                <section className="ch-drawer-section" aria-label="Progress">
                  <h3 className="ch-drawer-label">Progress</h3>
                  <ul className="ch-drawer-stages">
                    {meaningfulCells.map((cell) => {
                      const stageInfo = stageToneAndCopy(cell);
                      return (
                        <li key={cell.stage} className="ch-drawer-stage">
                          <span className="ch-drawer-stage-name">
                            {STAGE_LABEL[cell.stage]}
                          </span>
                          <span
                            className="ch-status-pill"
                            data-tone={stageInfo.tone}
                          >
                            {stageInfo.label}
                          </span>
                        </li>
                      );
                    })}
                  </ul>
                </section>
              ) : null}

              <WriteStatus id={detail.row.id} op={visibleTaskWrite(op, detail.row.state)} />

              <div className="ch-drawer-actions">
                {threadId ? (
                  <Button
                    tone="primary"
                    small
                    onClick={() => {
                      handleClose();
                      navigate({ name: "thread", id: threadId });
                    }}
                  >
                    Open parent thread
                  </Button>
                ) : null}
                {isActive ? (
                  <Button
                    tone="danger"
                    small
                    disabled={busy || remote}
                    title={remoteWhy}
                    aria-description={remoteWhy}
                    onClick={() =>
                      void runWrite("cancel", detail.row.id, "", triggerReload)
                    }
                  >
                    Stop
                  </Button>
                ) : null}
                {canRetry ? (
                  <Button
                    tone="quiet"
                    small
                    disabled={busy || remote}
                    title={remoteWhy}
                    aria-description={remoteWhy}
                    onClick={() => setRetryTarget(taskId)}
                  >
                    Retry
                  </Button>
                ) : null}
                <a className="btn btn-quiet btn-small" href={setupHref}>
                  Team setup
                </a>
              </div>

              <details className="ch-drawer-tech">
                <summary>Technical details</summary>
                <p>
                  Task reference: <code>{taskId}</code>
                </p>
              </details>
            </>
          )}
        </div>

        {confirmRetry && detail ? (
          <ConfirmWrite
            kind="retry"
            name={title}
            onClose={() => setRetryTarget(null)}
            onConfirm={(reason) => {
              setRetryTarget(null);
              void runWrite("retry", detail.row.id, reason, triggerReload);
            }}
          />
        ) : null}
      </aside>
    </div>
  );
}
