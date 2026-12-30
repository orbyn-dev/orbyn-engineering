import { useCallback, useEffect, useId, useMemo, useRef, useState, type FormEvent } from "react";
import { ApiFailure } from "../../../api/client";
import { NativeButton, NativeSelect, StatusPill } from "../../../ui/native";
import { reposApi, useApiVersion } from "../api";
import { formatDurationMs, ORDER_META, OUTCOME_META, PAIR_META, parseCompatCommand, shortSha } from "./compatModel";
import type { CompatMatrix, CompatPairResult, RepoRow } from "../contract";
import { plain } from "../model";

const POLL_MS = 1000;

function accessLost(error: unknown) {
  return error instanceof ApiFailure && [401, 403, 404].includes(error.status);
}

function errorText(error: unknown): string {
  if (error instanceof ApiFailure) return plain(error.message);
  if (error instanceof Error) return plain(error.message);
  return "Request failed.";
}

function PairCell({ pair }: { pair: CompatPairResult }) {
  const meta = PAIR_META[pair.pair];
  const outcome = OUTCOME_META[pair.outcome];
  const duration = formatDurationMs(pair.duration_ms);
  return (
    <div className="compat-cell" role="listitem" data-pair={pair.pair} data-outcome={pair.outcome}>
      <div className="compat-cell-head">
        <span className="compat-cell-title">
          <strong>{meta.title}</strong>
          <span className="compat-cell-hint">{meta.roleHint}</span>
        </span>
        <span className="compat-cell-pills">
          {pair.stale ? <StatusPill tone="waiting" label="Stale" /> : null}
          <StatusPill tone={outcome.tone} label={outcome.label} />
        </span>
      </div>
      <div className="compat-cell-shas">
        <code>svc {shortSha(pair.service_sha)}</code>
        <span>·</span>
        <code>cli {shortSha(pair.client_sha)}</code>
        {pair.exit_code !== null ? <span>exit {pair.exit_code}</span> : null}
        {duration !== null ? <span>{duration}</span> : null}
      </div>
      {pair.stale_reason ? <p className="compat-stale-why">{plain(pair.stale_reason)}</p> : null}
      {pair.evidence ? (
        <details className="compat-evidence">
          <summary>Redacted evidence</summary>
          <pre>{plain(pair.evidence)}</pre>
        </details>
      ) : null}
    </div>
  );
}

function MatrixCard({
  projectId,
  matrix,
  disabled,
  onFailed,
  onUpdated,
  onDeleted,
}: {
  projectId: string;
  matrix: CompatMatrix;
  disabled: boolean;
  onFailed(error: unknown): void;
  onUpdated(next: CompatMatrix): void;
  onDeleted(id: string): void;
}) {
  const [busy, setBusy] = useState(false);
  const [editing, setEditing] = useState(false);
  const [svcCurRef, setSvcCurRef] = useState(matrix.service_current_ref);
  const [svcCandRef, setSvcCandRef] = useState(matrix.service_candidate_ref);
  const [cliCurRef, setCliCurRef] = useState(matrix.client_current_ref);
  const [cliCandRef, setCliCandRef] = useState(matrix.client_candidate_ref);


  const running = matrix.pairs.some((p) => p.outcome === "running");
  const incomplete = matrix.pairs.some((pair) => pair.stale || pair.outcome === "running" || pair.outcome === "pending");
  const rollout = ORDER_META[matrix.recommendation.rollout_order];
  const rollback = ORDER_META[matrix.recommendation.rollback_order];

  const act = async (fn: () => Promise<void>) => {
    setBusy(true);

    try {
      await fn();
    } catch (err) {
      onFailed(err);
    } finally {
      setBusy(false);
    }
  };

  const submitUpdate = (event: FormEvent) => {
    event.preventDefault();
    if (disabled || busy) return;
    void act(async () => {
      const api = reposApi();
      if (!api.updateCompat) return;
      const next = await api.updateCompat(projectId, matrix.id, {
        service_current_ref: svcCurRef.trim() || null,
        service_candidate_ref: svcCandRef.trim() || null,
        client_current_ref: cliCurRef.trim() || null,
        client_candidate_ref: cliCandRef.trim() || null,
        check: null,
      });
      setEditing(false);
      onUpdated(next);
    });
  };

  return (
    <article className="compat-card" aria-label={`Compatibility matrix ${plain(matrix.check.name)}`}>
      <div className="compat-card-head">
        <div className="compat-card-meta">
          <strong>{plain(matrix.check.name)}</strong>
          <span className="compat-card-sub">
            {plain(matrix.service_repo_name)} ({plain(matrix.service_current_ref)} → {plain(matrix.service_candidate_ref)})
            {" × "}
            {plain(matrix.client_repo_name)} ({plain(matrix.client_current_ref)} → {plain(matrix.client_candidate_ref)})
            {" · gen "}
            {matrix.generation}
          </span>
          <code className="compat-cmd">{plain(matrix.check.command.join(" "))}</code>
        </div>
        <div className="compat-card-actions">
          {running ? (
            <NativeButton
              size="sm"
              disabled={disabled || busy}
              onClick={() => void act(async () => {
                const next = await reposApi().cancelCompat?.(projectId, matrix.id);
                if (next) onUpdated(next);
              })}
            >
              Cancel
            </NativeButton>
          ) : (
            <NativeButton
              size="sm"
              disabled={disabled || busy}
              onClick={() => void act(async () => {
                const next = await reposApi().runCompat?.(projectId, matrix.id);
                if (next) onUpdated(next);
              })}
            >
              Run
            </NativeButton>
          )}
          <NativeButton
            size="sm"
            variant="ghost"
            disabled={disabled || busy}
            onClick={() => {
              setSvcCurRef(matrix.service_current_ref);
              setSvcCandRef(matrix.service_candidate_ref);
              setCliCurRef(matrix.client_current_ref);
              setCliCandRef(matrix.client_candidate_ref);
              setEditing((prev) => !prev);
            }}
          >
            Update revisions
          </NativeButton>
          <NativeButton
            size="sm"
            variant="ghost"
            disabled={disabled || busy}
            onClick={() => void act(async () => {
              await reposApi().deleteCompat?.(projectId, matrix.id);
              onDeleted(matrix.id);
            })}
          >
            Delete
          </NativeButton>
        </div>
      </div>

      {editing ? (
        <form className="compat-update-form" onSubmit={submitUpdate}>
          <label>
            Service current
            <input className="dialog-field" value={svcCurRef} onChange={(e) => setSvcCurRef(e.target.value)} />
          </label>
          <label>
            Service candidate
            <input className="dialog-field" value={svcCandRef} onChange={(e) => setSvcCandRef(e.target.value)} />
          </label>
          <label>
            Client current
            <input className="dialog-field" value={cliCurRef} onChange={(e) => setCliCurRef(e.target.value)} />
          </label>
          <label>
            Client candidate
            <input className="dialog-field" value={cliCandRef} onChange={(e) => setCliCandRef(e.target.value)} />
          </label>
          <div className="compat-update-btns">
            <NativeButton size="sm" type="submit" disabled={disabled || busy}>Save</NativeButton>
            <NativeButton size="sm" variant="ghost" onClick={() => setEditing(false)}>Close</NativeButton>
          </div>
        </form>
      ) : null}


      <div className="compat-grid" role="list" aria-label="Compatibility combinations">
        {matrix.pairs.map((pair) => (
          <PairCell key={pair.pair} pair={pair} />
        ))}
      </div>

      <div className="compat-recommendation">
        {incomplete ? <p role="status">Recheck current revisions before choosing an order.</p> : <>
        <div className="compat-order-row">
          <span className="compat-order-label">Rollout order</span>
          <StatusPill tone={rollout.tone} label={rollout.label} />
          <span className="compat-order-why">{plain(matrix.recommendation.rollout_reason)}</span>
        </div>
        <div className="compat-order-row">
          <span className="compat-order-label">Rollback order</span>
          <StatusPill tone={rollback.tone} label={rollback.label} />
          <span className="compat-order-why">{plain(matrix.recommendation.rollback_reason)}</span>
        </div>
        </>}
        <p className="compat-caveat" role="note">{plain(matrix.recommendation.stateful_caveat)}</p>
      </div>
    </article>
  );
}

export function CompatibilitySection({
  projectId,
  repos,
  disabled = false,
}: {
  projectId: string;
  repos: RepoRow[];
  disabled?: boolean;
}) {
  const apiVersion = useApiVersion();
  const trustedGit = useMemo(() => repos.filter((r) => r.trusted && r.is_git), [repos]);
  const scope = JSON.stringify([projectId, apiVersion, trustedGit.map((repo) => [repo.id, repo.path])]);
  return <ScopedCompatibility key={scope} projectId={projectId} trustedGit={trustedGit} disabled={disabled} />;
}

function initialRepoSelection(trustedGit: RepoRow[]) {
  const first = trustedGit[0];
  const second = first ? (trustedGit.find((r) => r.id !== first.id) ?? trustedGit[1]) : undefined;
  return {
    svcRepoId: first?.id ?? "",
    cliRepoId: second?.id ?? "",
    svcCurRef: first?.branch ?? "main",
    svcCandRef: first?.branch ?? "HEAD",
    cliCurRef: second?.branch ?? "main",
    cliCandRef: second?.branch ?? "HEAD",
  };
}

function ScopedCompatibility({ projectId, trustedGit, disabled }: {
  projectId: string;
  trustedGit: RepoRow[];
  disabled: boolean;
}) {
  const pending = useRef<AbortController | null>(null);
  const inScope = useCallback((matrix: CompatMatrix) =>
    matrix.project_id === projectId && matrix.service_repo_id !== matrix.client_repo_id &&
    trustedGit.some((r) => r.id === matrix.service_repo_id) &&
    trustedGit.some((r) => r.id === matrix.client_repo_id), [projectId, trustedGit]);
  const [matrices, setMatrices] = useState<CompatMatrix[] | null>(null);
  const [readFailed, setReadFailed] = useState(false);
  const [actionError, setActionError] = useState<string | null>(null);
  const [showForm, setShowForm] = useState(false);
  const [initialRepos] = useState(() => initialRepoSelection(trustedGit));
  const [svcRepoId, setSvcRepoId] = useState(initialRepos.svcRepoId);
  const [cliRepoId, setCliRepoId] = useState(initialRepos.cliRepoId);
  const [svcCurRef, setSvcCurRef] = useState(initialRepos.svcCurRef);
  const [svcCandRef, setSvcCandRef] = useState(initialRepos.svcCandRef);
  const [cliCurRef, setCliCurRef] = useState(initialRepos.cliCurRef);
  const [cliCandRef, setCliCandRef] = useState(initialRepos.cliCandRef);
  const [checkName, setCheckName] = useState("Contract check");
  const [commandText, setCommandText] = useState("");
  const [timeoutSecs, setTimeoutSecs] = useState("60");
  const [statefulChanges, setStatefulChanges] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [formError, setFormError] = useState<string | null>(null);
  const [clientRoleError, setClientRoleError] = useState<string | null>(null);
  const [serviceSwapNote, setServiceSwapNote] = useState<string | null>(null);
  const clientRoleNoteId = useId();
  const serviceRoleNoteId = useId();

  const cancelRead = useCallback(() => {
    pending.current?.abort();
    pending.current = null;
  }, []);
  const load = useCallback(() => {
    const fn = reposApi().listCompat;
    if (!fn || trustedGit.length < 2 || pending.current) return;
    const controller = new AbortController();
    pending.current = controller;
    fn(projectId, controller.signal).then(
      (list) => {
        if (controller.signal.aborted) return;
        setReadFailed(false);
        setMatrices(list?.filter(inScope) ?? null);
      },
      (error) => {
        if (controller.signal.aborted) return;
        if (accessLost(error)) setMatrices(null);
        setReadFailed(true);
      },
    ).finally(() => {
      if (pending.current === controller) pending.current = null;
    });
  }, [projectId, trustedGit.length, inScope]);

  useEffect(() => {
    load();
    return cancelRead;
  }, [load, cancelRead]);

  const anyRunning = matrices?.some((m) => m.pairs.some((p) => p.outcome === "running")) ?? false;
  useEffect(() => {
    if (!anyRunning) return;
    const timer = setInterval(() => {
      if (!document.hidden) load();
    }, POLL_MS);
    return () => clearInterval(timer);
  }, [anyRunning, load]);

  const failedAction = (error: unknown) => {
    cancelRead();
    const lost = accessLost(error);
    if (lost) setMatrices(null);
    setReadFailed(true);
    setActionError(lost ? null : errorText(error));
    if (!lost) load();
  };

  if (readFailed) return (
    <div className="compat-section">
      <p role="alert">Compatibility results unavailable. Refresh to check the current revisions.</p>
      <NativeButton size="sm" onClick={() => load()}>Retry</NativeButton>
      {matrices?.filter((m) => m.pairs.some((pair) => pair.outcome === "running")).map((m) => (
        <NativeButton key={m.id} size="sm" disabled={disabled || submitting} onClick={async () => {
          setSubmitting(true);
          cancelRead();
          try {
            await reposApi().cancelCompat?.(projectId, m.id);
            load();
          } catch (error) {
            failedAction(error);
          } finally {
            setSubmitting(false);
          }
        }}>Cancel {plain(m.check.name)}</NativeButton>
      ))}
    </div>
  );
  if (trustedGit.length < 2 || matrices === null) return null;

  const repoOptions = trustedGit.map((r) => ({ value: r.id, label: plain(r.name) }));
  const formOpen = showForm || matrices.length === 0;

  const handleClientRepoChange = (nextCliId: string) => {
    setServiceSwapNote(null);
    if (nextCliId === svcRepoId) {
      const svcName = plain(trustedGit.find((r) => r.id === svcRepoId)?.name ?? "Service");
      setClientRoleError(`Service and client must be different repositories; ${svcName} is selected as Service.`);
      return;
    }
    if (!trustedGit.some((r) => r.id === nextCliId)) return;
    setClientRoleError(null);
    setFormError(null);
    setCliRepoId(nextCliId);
  };

  const handleServiceRepoChange = (nextSvcId: string) => {
    setClientRoleError(null);
    setFormError(null);
    if (!trustedGit.some((r) => r.id === nextSvcId)) return;
    if (nextSvcId === cliRepoId) {
      if (svcRepoId && svcRepoId !== nextSvcId && trustedGit.some((r) => r.id === svcRepoId)) {
        const prevSvcName = plain(trustedGit.find((r) => r.id === svcRepoId)?.name ?? "the previous repository");
        setSvcRepoId(nextSvcId);
        setCliRepoId(svcRepoId);
        setServiceSwapNote(`Moved Client to ${prevSvcName} because Service and client must be different repositories.`);
      }
      return;
    }
    setServiceSwapNote(null);
    setSvcRepoId(nextSvcId);
  };

  const handleCreate = async (event: FormEvent) => {
    event.preventDefault();
    if (disabled || submitting) return;
    const createCompat = reposApi().createCompat;
    if (!createCompat) return;
    const command = parseCompatCommand(commandText);
    const timeout = Number(timeoutSecs);
    if (!command) {
      setFormError("Enter an authorized check command and arguments.");
      return;
    }
    if (!Number.isInteger(timeout) || timeout < 1 || timeout > 600) {
      setFormError("Timeout must be a whole number from 1 to 600 seconds.");
      return;
    }
    if (svcRepoId === cliRepoId) {
      setFormError("Service and client repositories must be distinct.");
      return;
    }
    setSubmitting(true);
    setFormError(null);
    setClientRoleError(null);
    setServiceSwapNote(null);
    try {
      const created = await createCompat(projectId, {
        service_repo_id: svcRepoId,
        client_repo_id: cliRepoId,
        service_current_ref: svcCurRef.trim(),
        service_candidate_ref: svcCandRef.trim(),
        client_current_ref: cliCurRef.trim(),
        client_candidate_ref: cliCandRef.trim(),
        check: {
          name: checkName.trim(),
          command,
          timeout_secs: timeout,
          stateful_changes: statefulChanges,
        },
      });
      cancelRead();
      if (!inScope(created)) throw new Error("The new matrix is outside this project.");
      setMatrices((prev) => prev && [created, ...prev.filter((m) => m.id !== created.id)]);
      setShowForm(false);
    } catch (err) {
      setFormError(errorText(err));
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <div className="compat-section" aria-label="Cross-Repository Compatibility">
      <div className="compat-head">
        <div>
          <strong>Cross-Repo Compatibility</strong>
          <p className="field-hint">Verify all four service × client combinations in isolated worktrees.</p>
        </div>
        {matrices.length > 0 ? (
          <NativeButton size="sm" variant="ghost" disabled={disabled} onClick={() => setShowForm((v) => !v)}>
            {showForm ? "Hide form" : "New matrix"}
          </NativeButton>
        ) : null}
      </div>

      {actionError ? <p className="compat-error" role="alert">{actionError}</p> : null}
      {formOpen ? (
        <form className="compat-form" onSubmit={(e) => void handleCreate(e)}>
          <div className="compat-form-grid">
            <div className="compat-field">
              <label>
                Service repository
                <NativeSelect
                  aria-label="Service repository"
                  aria-describedby={serviceSwapNote ? serviceRoleNoteId : undefined}
                  options={repoOptions}
                  value={svcRepoId}
                  onChange={handleServiceRepoChange}
                  disabled={disabled || submitting}
                />
              </label>
              {serviceSwapNote ? (
                <p id={serviceRoleNoteId} className="field-hint compat-role-note" role="status">
                  {serviceSwapNote}
                </p>
              ) : null}
            </div>
            <div className="compat-field">
              <label>
                Client repository
                <NativeSelect
                  aria-label="Client repository"
                  aria-describedby={clientRoleError ? clientRoleNoteId : undefined}
                  options={repoOptions}
                  value={cliRepoId}
                  onChange={handleClientRepoChange}
                  disabled={disabled || submitting}
                />
              </label>
              {clientRoleError ? (
                <p id={clientRoleNoteId} className="compat-error" role="alert">
                  {clientRoleError}
                </p>
              ) : null}
            </div>
            <label>
              Service current ref
              <input className="dialog-field" value={svcCurRef} onChange={(e) => setSvcCurRef(e.target.value)} disabled={disabled || submitting} />
            </label>
            <label>
              Service candidate ref
              <input className="dialog-field" value={svcCandRef} onChange={(e) => setSvcCandRef(e.target.value)} disabled={disabled || submitting} />
            </label>
            <label>
              Client current ref
              <input className="dialog-field" value={cliCurRef} onChange={(e) => setCliCurRef(e.target.value)} disabled={disabled || submitting} />
            </label>
            <label>
              Client candidate ref
              <input className="dialog-field" value={cliCandRef} onChange={(e) => setCliCandRef(e.target.value)} disabled={disabled || submitting} />
            </label>
            <label>
              Check name
              <input className="dialog-field" value={checkName} onChange={(e) => setCheckName(e.target.value)} disabled={disabled || submitting} />
            </label>
            <label>
              Timeout (seconds)
              <input className="dialog-field" type="number" min={1} max={600} value={timeoutSecs} onChange={(e) => setTimeoutSecs(e.target.value)} disabled={disabled || submitting} />
            </label>
          </div>
          <label className="compat-cmd-field">
            Authorized check command
            <input
              className="dialog-field"
              placeholder="e.g. node scripts/verify-contract.mjs"
              value={commandText}
              onChange={(e) => setCommandText(e.target.value)}
              disabled={disabled || submitting}
            />
          </label>
          <label className="compat-checkbox">
            <input type="checkbox" checked={statefulChanges} onChange={(e) => setStatefulChanges(e.target.checked)} disabled={disabled || submitting} />
            <span>Includes stateful or schema changes</span>
          </label>
          {formError ? <p className="compat-error" role="alert">{formError}</p> : null}
          <div className="compat-form-actions">
            <NativeButton size="sm" type="submit" disabled={disabled || submitting}>Create matrix</NativeButton>
          </div>
        </form>
      ) : null}

      <div className="compat-list">
        {matrices.map((matrix) => (
          <MatrixCard
            key={matrix.id}
            projectId={projectId}
            matrix={matrix}
            disabled={disabled}
            onFailed={failedAction}
            onUpdated={(next) => {
              setActionError(null);
              cancelRead();
              if (!inScope(next) || next.id !== matrix.id) {
                setMatrices(null);
                return;
              }
              setMatrices((prev) => prev && prev.map((m) => m.id === next.id && next.generation >= m.generation ? next : m));
            }}
            onDeleted={(id) => {
              setActionError(null);
              cancelRead();
              setMatrices((prev) => prev && prev.filter((m) => m.id !== id));
            }}
          />
        ))}
      </div>
    </div>
  );
}
