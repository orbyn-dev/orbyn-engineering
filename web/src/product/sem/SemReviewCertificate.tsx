import { AlertTriangle, Check, ChevronRight, Lock, ShieldCheck } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import { semCertify } from "../../api/sem";
import type { SemCertifyResponse } from "../../generated/SemCertifyResponse";
import type { SemEntityRef } from "../../generated/SemEntityRef";
import { semChangeKindBadge, semLocalDigest, semShortEntityType } from "./semFormat";
import "./semCertificate.css";

export interface SemReviewCertificateProps {
  projectId: string;
  threadId?: string;
  range?: string;
  animated?: boolean;
  onJumpToCaller?: (caller: SemEntityRef) => void;
  compact?: boolean;
  /** Optional avatar/icon slot (e.g. `<BotFace role="reviewer" size={24} halo animated={animated} />`). */
  icon?: ReactNode;
}

type CertState =
  | { kind: "loading" }
  | { kind: "ready"; cert: SemCertifyResponse }
  | { kind: "unavailable"; reason: string };

function isAbortError(error: unknown): boolean {
  return error instanceof DOMException && error.name === "AbortError";
}

function formatCallerLocation(caller: SemEntityRef): string {
  return caller.start_line !== null && caller.start_line !== undefined
    ? `${caller.file_path}:${caller.start_line}`
    : caller.file_path;
}

export function SemReviewCertificate({
  projectId,
  threadId,
  range,
  onJumpToCaller,
  compact = false,
  icon,
}: SemReviewCertificateProps) {
  const [state, setState] = useState<CertState>({ kind: "loading" });

  useEffect(() => {
    const controller = new AbortController();
    setState({ kind: "loading" });
    void semCertify(projectId, { threadId, range }, controller.signal).then(
      (cert) => {
        if (controller.signal.aborted) return;
        setState({ kind: "ready", cert });
      },
      (error: unknown) => {
        if (controller.signal.aborted || isAbortError(error)) return;
        setState({
          kind: "unavailable",
          reason: "Local semantic certification is unavailable for this checkout.",
        });
      },
    );
    return () => controller.abort();
  }, [projectId, threadId, range]);

  const headerIcon = icon ?? (
    <span className="sem-cert-badge" aria-hidden="true">
      <ShieldCheck size={14} />
    </span>
  );

  const rootClass = compact ? "sem-cert is-compact" : "sem-cert";

  if (state.kind === "loading") {
    return (
      <article className={rootClass} aria-label="Review Certificate" aria-busy="true">
        <div className="sem-cert-hd">
          <div className="sem-cert-who">
            {headerIcon}
            <b>Review Certificate</b>
            <span className="sem-cert-local-pill">Local sem</span>
          </div>
        </div>
        <div className="sem-cert-loading">Computing local review certificate…</div>
      </article>
    );
  }

  if (state.kind === "unavailable" || !state.cert.available) {
    const reason =
      state.kind === "unavailable"
        ? state.reason
        : state.cert.fallback_reason || "Local semantic certification is unavailable for this checkout.";
    return (
      <article className={rootClass} aria-label="Review Certificate">
        <div className="sem-cert-hd">
          <div className="sem-cert-who">
            {headerIcon}
            <b>Review Certificate</b>
            <span className="sem-cert-local-pill">Local sem</span>
          </div>
        </div>
        <div className="sem-cert-fallback">
          <p className="sem-cert-note">{reason}</p>
        </div>
        <div className="sem-cert-foot">
          <span className="sem-cert-foot-l">
            <Lock size={12} aria-hidden="true" />
            <span>
              Local <code>sem certify</code> — zero uploads
            </span>
          </span>
        </div>
      </article>
    );
  }

  const { cert } = state;
  const entityCount = cert.changed_entities.length;
  const testCount = cert.affected_tests.length;
  const callerCount = cert.untouched_callers.length;
  const digest = semLocalDigest(cert);

  return (
    <article className={rootClass} aria-label="Review Certificate">
      <div className="sem-cert-hd">
        <div className="sem-cert-who">
          {headerIcon}
          <b>Review Certificate</b>
          <span className="sem-cert-local-pill">Local sem</span>
        </div>
        <div className="sem-cert-hd-r">
          <span className="sem-cert-sum">
            {entityCount} {entityCount === 1 ? "entity" : "entities"} · {testCount}{" "}
            {testCount === 1 ? "test" : "tests"}
          </span>
          {callerCount > 0 ? (
            <span className="sem-cert-signoff is-warn">
              {callerCount} {callerCount === 1 ? "caller warning" : "caller warnings"}
            </span>
          ) : (
            <span className="sem-cert-signoff is-ok">Verified</span>
          )}
        </div>
      </div>

      <div className="sem-cert-sec">
        <div className="sem-cert-lbl">Changed entities</div>
        {entityCount === 0 ? (
          <p className="sem-cert-note">No structural entity changes detected.</p>
        ) : (
          cert.changed_entities.map((entity, index) => {
            const badge = semChangeKindBadge(entity.change_type);
            return (
              <div
                key={`${entity.file_path}:${entity.entity_type}:${entity.entity_name}:${entity.entity_id || index}:${index}`}
                className="sem-cert-crow"
              >
                <span className="sem-cert-ekind">{semShortEntityType(entity.entity_type)}</span>
                <span className="sem-cert-ename">{entity.entity_name}</span>
                <span className="sem-cert-cfile">{entity.file_path}</span>
                <span className={`sem-cert-ck ${badge.toneClass}`}>{badge.label}</span>
              </div>
            );
          })
        )}
      </div>

      {callerCount > 0 ? (
        <div className="sem-cert-warn" role="status">
          <div className="sem-cert-warn-head">
            <AlertTriangle size={14} className="sem-cert-warn-ic" aria-hidden="true" />
            <b>
              {callerCount} untouched static {callerCount === 1 ? "caller" : "callers"} left behind
            </b>
          </div>
          {cert.untouched_callers.map((caller, index) => (
            <div
              key={`${caller.entity_id ?? caller.name}:${caller.file_path}:${caller.start_line ?? index}`}
              className="sem-cert-warn-row"
            >
              <span className="sem-cert-warn-tx">
                <code>{formatCallerLocation(caller)}</code> · <code>{caller.name}</code>
              </span>
              {onJumpToCaller && caller.file_path.trim().length > 0 ? (
                <button
                  type="button"
                  className="sem-cert-warn-act"
                  onClick={() => onJumpToCaller(caller)}
                >
                  Jump to caller
                  <ChevronRight size={11} aria-hidden="true" />
                </button>
              ) : null}
            </div>
          ))}
        </div>
      ) : null}

      <div className="sem-cert-sec sem-cert-sec-last">
        <div className="sem-cert-lbl">Affected tests</div>
        {cert.no_test_reaches ? (
          <p className="sem-cert-note">No tests reach these changes</p>
        ) : testCount === 0 ? (
          <p className="sem-cert-note">No affected tests listed</p>
        ) : (
          cert.affected_tests.map((testPath, index) => (
            <div key={`${testPath}:${index}`} className="sem-cert-trow">
              <span className="sem-cert-tfile">{testPath}</span>
              <span className="sem-cert-test-tag">
                <Check size={12} aria-hidden="true" />
                reaches change
              </span>
            </div>
          ))
        )}
      </div>

      <div className="sem-cert-foot">
        <span className="sem-cert-foot-l">
          <Lock size={12} aria-hidden="true" />
          <span>
            Local <code>sem certify</code> — zero uploads
          </span>
        </span>
        <span className="sem-cert-digest" title="Local certificate digest">
          digest {digest}
        </span>
      </div>
    </article>
  );
}
