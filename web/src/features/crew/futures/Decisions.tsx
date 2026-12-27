import { AlertTriangle, Trash2 } from "lucide-react";
import { useEffect, useId, useRef, useState, type RefObject } from "react";
import type { CrewDecision } from "../../../generated/CrewDecision";
import type { CrewDecisionVersion } from "../../../generated/CrewDecisionVersion";
import type { DecisionSaveKind } from "../../../generated/DecisionSaveKind";
import type { SupersedeDecisionRequest } from "../../../generated/SupersedeDecisionRequest";
import { Button, Field } from "../../../ui/controls";

export type EvidenceStatus = {
  label: "Verified" | "Contradicted" | "Unknown";
  tone: "ink" | "danger" | "amber";
  stale: boolean;
};

export function currentDecisionVersion(decision: CrewDecision): CrewDecisionVersion | undefined {
  if (decision.currentVersion) return decision.currentVersion;
  if (decision.currentVersionId) {
    const found = decision.versions.find((v) => v.id === decision.currentVersionId);
    if (found) return found;
  }
  return decision.versions[decision.versions.length - 1];
}

export function versionBadgeText(decision: CrewDecision, version?: CrewDecisionVersion): string {
  const current = version ?? currentDecisionVersion(decision);
  if (!current) return "v1";
  const num = Number(current.versionNum);
  if (current.predecessorVersionId) {
    const pred = decision.versions.find((v) => v.id === current.predecessorVersionId);
    const predNum = pred ? Number(pred.versionNum) : num > 1 ? num - 1 : null;
    if (predNum !== null) return `v${num} · Supersedes v${predNum}`;
  } else if (num > 1) {
    return `v${num} · Supersedes v${num - 1}`;
  }
  return `v${num}`;
}

export function evidenceSummary(version?: CrewDecisionVersion): EvidenceStatus {
  if (!version) return { label: "Unknown", tone: "amber", stale: false };
  const latest = version.evidence[0];
  if (version.lifecycleState === "contradicted" || latest?.result === "fail") {
    return { label: "Contradicted", tone: "danger", stale: false };
  }
  if (latest?.result === "pass") {
    const stale = Boolean(version.originRevision && latest.testedRevision && latest.testedRevision !== version.originRevision);
    if (stale) return { label: "Unknown", tone: "amber", stale: true };
    return { label: "Verified", tone: "ink", stale: false };
  }
  return { label: "Unknown", tone: "amber", stale: false };
}

export type DecisionConflictGroup = {
  scope: string;
  label: string;
  decisions: Array<{ decision: CrewDecision; version: CrewDecisionVersion }>;
};

export function findDecisionConflicts(decisions: CrewDecision[]): DecisionConflictGroup[] {
  const groups = new Map<string, { label: string; items: Array<{ decision: CrewDecision; version: CrewDecisionVersion }> }>();
  for (const decision of decisions) {
    if (decision.deletedAt) continue;
    const version = currentDecisionVersion(decision);
    if (!version || version.lifecycleState === "superseded") continue;
    const rawKey = decision.settingKey?.trim() || decision.domain.trim();
    if (!rawKey) continue;
    const scope = rawKey.toLowerCase();
    const existing = groups.get(scope);
    if (existing) existing.items.push({ decision, version });
    else groups.set(scope, { label: rawKey, items: [{ decision, version }] });
  }
  const conflicts: DecisionConflictGroup[] = [];
  for (const [scope, { label, items }] of groups) {
    if (items.length < 2) continue;
    const first = items[0];
    if (!first) continue;
    const hasConflict = items.slice(1).some(({ version }) =>
      version.choiceKind !== first.version.choiceKind ||
      (version.choiceKind === "custom" && version.ruleSummary !== first.version.ruleSummary),
    );
    if (hasConflict) conflicts.push({ scope, label, decisions: items });
  }
  return conflicts;
}

export function findLinkedDecision(decisions: CrewDecision[], experimentId: string): CrewDecision | undefined {
  return decisions.find((decision) =>
    !decision.deletedAt &&
    (decision.currentVersion?.sourceRefId === experimentId ||
      decision.versions.some((v) => v.sourceRefId === experimentId)),
  );
}

export function SaveKindSelector({ value, disabled, onChange }: {
  value: DecisionSaveKind;
  disabled: boolean;
  onChange(kind: DecisionSaveKind): void;
}) {
  const name = useId();
  return (
    <fieldset className="futures-kind-fieldset" disabled={disabled}>
      <legend>Save as</legend>
      <div className="futures-kind-grid">
        <label className={`futures-kind-opt${value === "project_rule" ? " is-selected" : ""}`}>
          <span className="futures-kind-row">
            <input
              type="radio"
              name={name}
              value="project_rule"
              checked={value === "project_rule"}
              onChange={() => onChange("project_rule")}
            />
            Project rule
          </span>
          <small>Binding · applies to later Team work and affected-decision checks.</small>
        </label>
        <label className={`futures-kind-opt${value === "example" ? " is-selected" : ""}`}>
          <span className="futures-kind-row">
            <input
              type="radio"
              name={name}
              value="example"
              checked={value === "example"}
              onChange={() => onChange("example")}
            />
            Example
          </span>
          <small>Stays informational only. Does not bind later Team work.</small>
        </label>
      </div>
    </fieldset>
  );
}

function isFocusLost(): boolean {
  const active = document.activeElement;
  return !active || active === document.body || active === document.documentElement || !active.isConnected;
}

export function ProjectDecisions({ decisions, busy, disconnected = false, error, fallbackFocusRef, onSupersede, onDelete }: {
  decisions: CrewDecision[];
  busy: boolean;
  disconnected?: boolean;
  error?: string;
  fallbackFocusRef?: RefObject<HTMLElement | null>;
  onSupersede(decisionId: string, body: SupersedeDecisionRequest): Promise<boolean>;
  onDelete(decisionId: string): void;
}) {
  const [revisingId, setRevisingId] = useState<string | null>(null);
  const [draftSummary, setDraftSummary] = useState("");
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);
  const sectionRef = useRef<HTMLElement>(null);
  const headingRef = useRef<HTMLHeadingElement>(null);
  const reviseInputRef = useRef<HTMLInputElement>(null);
  const keepBtnRef = useRef<HTMLButtonElement>(null);
  const reviseBtnRefs = useRef<Map<string, HTMLButtonElement>>(new Map());
  const deleteBtnRefs = useRef<Map<string, HTMLButtonElement>>(new Map());
  const focusTargetRef = useRef<null | { kind: "revise-input" | "keep-btn" } | { kind: "revise-btn" | "delete-btn"; id: string }>(null);
  const pendingDeleteRef = useRef<{ id: string; index: number; seenBusy: boolean } | null>(null);

  useEffect(() => {
    if (disconnected) setConfirmDeleteId(null);
  }, [disconnected]);

  const active = decisions.filter((decision) => !decision.deletedAt);
  const activeIdsKey = active.map((decision) => decision.id).join("\0");
  const conflicts = findDecisionConflicts(active);

  useEffect(() => {
    const target = focusTargetRef.current;
    if (!target || busy) return;
    focusTargetRef.current = null;
    if (!isFocusLost() && !sectionRef.current?.contains(document.activeElement)) return;
    if (target.kind === "revise-input" && revisingId) reviseInputRef.current?.focus();
    else if (target.kind === "revise-btn" && revisingId === null) reviseBtnRefs.current.get(target.id)?.focus();
    else if (target.kind === "keep-btn" && confirmDeleteId) keepBtnRef.current?.focus();
    else if (target.kind === "delete-btn" && confirmDeleteId === null) deleteBtnRefs.current.get(target.id)?.focus();
  }, [revisingId, confirmDeleteId, busy]);

  useEffect(() => {
    const pending = pendingDeleteRef.current;
    if (!pending) return;
    if (busy) { pending.seenBusy = true; return; }
    const ids = activeIdsKey ? activeIdsKey.split("\0") : [];
    if (ids.includes(pending.id)) {
      if (!pending.seenBusy) return;
      pendingDeleteRef.current = null;
      if (isFocusLost()) deleteBtnRefs.current.get(pending.id)?.focus();
      return;
    }
    pendingDeleteRef.current = null;
    if (!isFocusLost()) return;
    const nextId = ids[Math.min(pending.index, ids.length - 1)];
    if (nextId) reviseBtnRefs.current.get(nextId)?.focus();
    else (headingRef.current ?? fallbackFocusRef?.current)?.focus();
  }, [activeIdsKey, busy, fallbackFocusRef]);

  if (!error && active.length === 0) return null;

  const startRevise = (decision: CrewDecision, version?: CrewDecisionVersion) => {
    focusTargetRef.current = { kind: "revise-input" };
    setConfirmDeleteId(null);
    setRevisingId(decision.id);
    setDraftSummary(version?.ruleSummary ?? "");
  };

  const submitRevise = async (decision: CrewDecision, version?: CrewDecisionVersion) => {
    const trimmed = draftSummary.trim();
    if (!trimmed) return;
    const saved = await onSupersede(decision.id, {
      ruleSummary: trimmed,
      choiceKind: version?.choiceKind ?? "custom",
      rationale: version?.rationale,
      originRevision: version?.originRevision,
    });
    if (saved) {
      focusTargetRef.current = { kind: "revise-btn", id: decision.id };
      setRevisingId(null);
      setDraftSummary("");
    }
  };

  return (
    <section ref={sectionRef} className="futures-decisions" aria-label="Project rules">
      <div className="futures-line">
        <h3 tabIndex={-1} ref={headingRef}>Project rules</h3>
        {conflicts.length > 0 && <span className="futures-tag futures-tag-amber">Needs resolution</span>}
      </div>
      {error && <div role="alert">{error}</div>}
      {conflicts.map((conflict) => (
        <div key={conflict.scope} className="futures-conflict" role="status" aria-label="Conflicting project rules">
          <div className="futures-callout-head">
            <span className="futures-callout-title">
              <AlertTriangle size={14} aria-hidden />
              Conflicting project rules
            </span>
            <span className="futures-tag futures-tag-amber">{conflict.decisions.length} active rules</span>
          </div>
          <small>Both active rules apply to {conflict.label}. Crew shows both without silently choosing one.</small>
          <div className="futures-conflict-pair">
            {conflict.decisions.map(({ decision, version }) => {
              const ev = evidenceSummary(version);
              return (
                <div key={decision.id} className="futures-conflict-card">
                  <strong>{decision.title} · v{String(version.versionNum)}</strong>
                  <div className="futures-tags">
                    <span className="futures-tag futures-tag-ink">Project rule</span>
                    {Number(version.versionNum) > 1 && (
                      <span className="futures-tag futures-tag-muted">{versionBadgeText(decision, version)}</span>
                    )}
                    <span className={`futures-tag futures-tag-${ev.tone}`}>Evidence: {ev.label}</span>
                  </div>
                  <div>{version.ruleSummary}</div>
                  <small>{decision.domain} · Evidence: {ev.label}</small>
                  <div>
                    <Button small aria-label={`Revise rule ${decision.title}`} disabled={busy} onClick={() => startRevise(decision, version)}>
                      Revise rule
                    </Button>
                  </div>
                </div>
              );
            })}
          </div>
        </div>
      ))}
      {active.map((decision, index) => {
        const version = currentDecisionVersion(decision);
        const ev = evidenceSummary(version);
        const isRevising = revisingId === decision.id;
        const isDeleting = confirmDeleteId === decision.id;
        return (
          <div key={decision.id} className="futures-decision-item">
            <div className="futures-line">
              <strong>{decision.title}</strong>
              <div className="futures-tags">
                <span className="futures-tag futures-tag-ink">Project rule</span>
                <span className="futures-tag futures-tag-muted">{versionBadgeText(decision, version)}</span>
                <span className={`futures-tag futures-tag-${ev.tone}`}>Evidence: {ev.label}</span>
              </div>
            </div>
            {version && <p>{version.ruleSummary}</p>}
            {ev.stale && (
              <small className="futures-stale-note">
                The restart check passed on the previous revision. The new format has not been checked.
              </small>
            )}
            {isRevising ? (
              <div className="futures-revise-form">
                <Field label="Updated rule" hint="Supersedes the current version without erasing prior history.">
                  {(props) => (
                    <input
                      ref={reviseInputRef}
                      {...props}
                      value={draftSummary}
                      maxLength={400}
                      disabled={busy}
                      onChange={(event) => setDraftSummary(event.target.value)}
                    />
                  )}
                </Field>
                <div className="futures-actions">
                  <Button small aria-label={`Cancel revising ${decision.title}`} disabled={busy} onClick={() => {
                    focusTargetRef.current = { kind: "revise-btn", id: decision.id };
                    setRevisingId(null);
                  }}>Cancel</Button>
                  <Button small tone="primary" aria-label={`Save revision for ${decision.title}`} disabled={busy || !draftSummary.trim()}
                    onClick={() => void submitRevise(decision, version)}>
                    Save revision
                  </Button>
                </div>
              </div>
            ) : isDeleting ? (
              <div className="futures-line">
                <span>Delete this project rule permanently?</span>
                <div className="futures-actions">
                  <Button ref={keepBtnRef} small aria-label={`Keep ${decision.title}`} disabled={busy} onClick={() => {
                    focusTargetRef.current = { kind: "delete-btn", id: decision.id };
                    setConfirmDeleteId(null);
                  }}>Keep</Button>
                  <Button small tone="danger" aria-label={`Delete permanently: ${decision.title}`} disabled={busy} onClick={() => {
                    pendingDeleteRef.current = { id: decision.id, index, seenBusy: false };
                    setConfirmDeleteId(null);
                    onDelete(decision.id);
                  }}>
                    Delete permanently
                  </Button>
                </div>
              </div>
            ) : (
              <div className="futures-line">
                <small>{decision.domain}{version?.originRevision ? ` · Revision ${version.originRevision.slice(0, 12)}` : ""}</small>
                <div className="futures-actions">
                  <Button ref={(el) => { if (el) reviseBtnRefs.current.set(decision.id, el); else reviseBtnRefs.current.delete(decision.id); }} small tone="quiet" aria-label={`Revise rule ${decision.title}`} disabled={busy} onClick={() => startRevise(decision, version)}>
                    Revise rule
                  </Button>
                  <Button ref={(el) => { if (el) deleteBtnRefs.current.set(decision.id, el); else deleteBtnRefs.current.delete(decision.id); }} small tone="quiet" aria-label={`Delete ${decision.title}`} icon={<Trash2 size={14} aria-hidden />} disabled={busy}
                    onClick={() => { focusTargetRef.current = { kind: "keep-btn" }; setRevisingId(null); setConfirmDeleteId(decision.id); }}>
                    Delete
                  </Button>
                </div>
              </div>
            )}
          </div>
        );
      })}
    </section>
  );
}
