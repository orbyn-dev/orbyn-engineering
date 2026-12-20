import { AlertTriangle, Trash2 } from "lucide-react";
import { useEffect, useId, useState } from "react";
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

export function ProjectDecisions({ decisions, busy, disconnected = false, error, onSupersede, onDelete }: {
  decisions: CrewDecision[];
  busy: boolean;
  disconnected?: boolean;
  error?: string;
  onSupersede(decisionId: string, body: SupersedeDecisionRequest): Promise<boolean>;
  onDelete(decisionId: string): void;
}) {
  const [revisingId, setRevisingId] = useState<string | null>(null);
  const [draftSummary, setDraftSummary] = useState("");
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);

  useEffect(() => {
    if (disconnected) setConfirmDeleteId(null);
  }, [disconnected]);

  const active = decisions.filter((decision) => !decision.deletedAt);
  const conflicts = findDecisionConflicts(active);

  if (!error && active.length === 0) return null;

  const startRevise = (decision: CrewDecision, version?: CrewDecisionVersion) => {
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
      setRevisingId(null);
      setDraftSummary("");
    }
  };

  return (
    <section className="futures-decisions" aria-label="Project rules">
      <div className="futures-line">
        <h3>Project rules</h3>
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
                    <Button small disabled={busy} onClick={() => startRevise(decision, version)}>
                      Revise rule
                    </Button>
                  </div>
                </div>
              );
            })}
          </div>
        </div>
      ))}
      {active.map((decision) => {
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
                      {...props}
                      value={draftSummary}
                      maxLength={400}
                      disabled={busy}
                      onChange={(event) => setDraftSummary(event.target.value)}
                    />
                  )}
                </Field>
                <div className="futures-actions">
                  <Button small disabled={busy} onClick={() => setRevisingId(null)}>Cancel</Button>
                  <Button small tone="primary" disabled={busy || !draftSummary.trim()}
                    onClick={() => void submitRevise(decision, version)}>
                    Save revision
                  </Button>
                </div>
              </div>
            ) : isDeleting ? (
              <div className="futures-line">
                <span>Delete this project rule permanently?</span>
                <div className="futures-actions">
                  <Button small disabled={busy} onClick={() => setConfirmDeleteId(null)}>Keep</Button>
                  <Button small tone="danger" disabled={busy} onClick={() => {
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
                  <Button small tone="quiet" disabled={busy} onClick={() => startRevise(decision, version)}>
                    Revise rule
                  </Button>
                  <Button small tone="quiet" icon={<Trash2 size={14} aria-hidden />} disabled={busy}
                    onClick={() => { setRevisingId(null); setConfirmDeleteId(decision.id); }}>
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
