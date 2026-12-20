import { ChevronRight } from "lucide-react";
import { type KeyboardEvent, type ReactNode, useEffect, useId, useRef, useState } from "react";
import { LinkButton } from "../../../ui/controls";
import { ConfirmDialog } from "../../../ui/Dialog";
import { NativeButton, NativeSelect, StatusPill, type NativeSelectOption, type StatusPillTone } from "../../../ui/native";
import { useCrewProfileWrites } from "../home/crewProfileStore";
import type { CrewExecutionPolicy } from "../home/crewProfileTypes";

/** Shared rows, controls and save feedback for the Crew settings page. */
export const TURN_LIMIT_OPTIONS = [12, 24, 40, 60] as const;
export const WORKTREE_CLEANUP_OPTIONS: readonly NativeSelectOption[] = [
  { value: "on_archive", label: "When thread is archived" },
  { value: "on_complete", label: "When task finishes" },
  { value: "manual", label: "Manually" },
];

export function SettingLine({ id, layout, title, description, scope, children }: { id?: string; layout?: "stacked"; title: string; description: string; scope?: string; children: ReactNode }) {
  return (
    <div id={id} tabIndex={id ? -1 : undefined} className="crew-setting-row" data-layout={layout}>
      <div className="crew-setting-text">
        <span className="crew-setting-title">{title}</span>
        <span className="crew-setting-desc">{description}</span>
        {scope ? <span className="crew-setting-desc">{scope}</span> : null}
      </div>
      <div className="crew-setting-control">{children}</div>
    </div>
  );
}

export function CrewSegmented<T extends string>({ label, value, options, onChange }: { label: string; value: T; options: readonly { value: T; label: string }[]; onChange(value: T): void }) {
  const listRef = useRef<HTMLDivElement>(null);
  const rafRef = useRef<number | null>(null);
  useEffect(() => () => {
    if (rafRef.current !== null) cancelAnimationFrame(rafRef.current);
  }, []);
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const step = event.key === "ArrowRight" || event.key === "ArrowDown" ? 1 : event.key === "ArrowLeft" || event.key === "ArrowUp" ? -1 : 0;
    if (step === 0) return;
    event.preventDefault();
    const currentIndex = Math.max(0, options.findIndex((option) => option.value === value));
    const nextOption = options[(currentIndex + step + options.length) % options.length];
    if (!nextOption || nextOption.value === value) return;
    onChange(nextOption.value);
    if (rafRef.current !== null) cancelAnimationFrame(rafRef.current);
    rafRef.current = requestAnimationFrame(() => {
      rafRef.current = null;
      listRef.current?.querySelector<HTMLElement>('[aria-selected="true"]')?.focus();
    });
  };

  return (
    <div ref={listRef} className="crew-segmented" role="tablist" aria-label={label} onKeyDown={onKeyDown}>
      {options.map((option, index) => {
        const selected = option.value === value;
        return (
          <button key={option.value} type="button" role="tab" aria-selected={selected} tabIndex={selected || (index === 0 && !options.some((entry) => entry.value === value)) ? 0 : -1} onClick={() => onChange(option.value)}>
            {option.label}
          </button>
        );
      })}
    </div>
  );
}

export function CrewAdvancedGroup({ id, label, summary, defaultOpen = false, children }: { id: string; label: string; summary: string; defaultOpen?: boolean; children: ReactNode }) {
  const bodyId = useId();
  const summaryId = useId();
  const [open, setOpen] = useState(defaultOpen);
  const rootRef = useRef<HTMLElement | null>(null);

  useEffect(() => {
    const node = rootRef.current;
    if (!node) return;
    const onReveal = () => setOpen(true);
    node.addEventListener("reveal-setting", onReveal);
    return () => node.removeEventListener("reveal-setting", onReveal);
  }, []);

  return (
    <section ref={rootRef} className="crew-adv" id={id}>
      <button type="button" className="crew-adv-toggle" aria-label={label} aria-describedby={summaryId} aria-expanded={open} aria-controls={bodyId} onClick={() => setOpen((was) => !was)}>
        <ChevronRight size={14} aria-hidden className="crew-adv-chevron" data-open={open || undefined} />
        <span className="crew-adv-label">{label}</span>
        <span id={summaryId} className="crew-adv-summary">{summary}</span>
      </button>
      <div id={bodyId} className="crew-adv-body" hidden={!open}>
        {children}
      </div>
    </section>
  );
}

type PolicyMode = "finite" | "continuous";

export function CrewExecutionPolicyCard({
  projectName,
  policy,
  mode,
  unsupported,
  legacy,
  wakeCeiling,
  turnLimit,
  turnLimitOptions,
  updatesHref,
  onFinite,
  onContinuous,
  onCeilingChange,
  onTurnLimitChange,
}: {
  projectName: string;
  policy: CrewExecutionPolicy | null;
  mode: PolicyMode;
  unsupported: boolean;
  legacy: boolean;
  wakeCeiling: number;
  turnLimit: number;
  turnLimitOptions: readonly number[];
  updatesHref: string;
  onFinite(): void;
  onContinuous(): void;
  onCeilingChange(next: number): void;
  onTurnLimitChange(next: number): void;
}) {
  const headingId = useId();
  const radioName = useId();
  const continuous = !unsupported && mode === "continuous";
  const finite = !unsupported && mode === "finite";
  const badge: { label: string; tone: StatusPillTone } = unsupported
    ? { label: "Policy not supported · read-only", tone: "failed" }
    : continuous
      ? { label: "Continuous · default", tone: "waiting" }
      : legacy
        ? { label: "Existing project · legacy limits", tone: "idle" }
        : { label: `Finite · saved for ${projectName}`, tone: "done" };
  const lead = unsupported
    ? "This project’s saved execution policy is newer than this build. The policy controls are read-only; the saved policy is kept and other settings still save."
    : continuous
      ? "Bots keep working while steps make progress, past the saved turn limit, until you stop them or a provider, budget or permission limit stops them."
      : legacy
        ? "This project has no saved execution policy or separate wake ceiling. It stays Finite with its saved turn limit."
        : "Choose whether bots stop at the turn limit or may keep working while steps make progress. New projects start Continuous and can incur charges; Finite pauses at the turn limit.";
  const wakeDescription = unsupported || (!continuous && !legacy)
    ? "How many automatic Chief-of-Staff wakes in a row are allowed before it pauses and asks you. Separate from the turn limit."
    : continuous
      ? "How many automatic Chief-of-Staff wakes in a row are allowed before it pauses and asks you. Still applies while Continuous."
      : `Kept from your saved ${wakeCeiling}-turn limit. Saving sets a separate ceiling; later turn-limit changes won’t move it.`;
  const turnDescription = unsupported
    ? "Saved turn limit. The fail-safe Finite run uses it."
    : continuous
      ? "Saved for when this project switches back to Finite. Not used while Continuous."
      : legacy
        ? "Saved turn limit; the existing value is kept."
        : "Pause and ask you before a bot runs past this limit. Used while Finite.";
  const cardNote = unsupported
    ? `No silent downgrade: there is no switch to Finite here; the saved version ${policy?.version ?? "?"} policy stays stored.`
    : continuous
      ? `Continuous is saved for ${projectName} only. New projects start Continuous; existing projects keep their saved policy.`
      : legacy
        ? "Existing projects without a saved policy stay Finite. Nothing is raised or rewritten silently."
        : `Execution policy and wake ceiling are saved for ${projectName}. Other projects keep their own; global defaults don’t set them.`;
  return (
    <section className="crew-policy-card" id="crew-execution-policy" tabIndex={-1} aria-labelledby={headingId}>
      <div className="crew-policy-head">
        <h2 id={headingId} className="crew-policy-heading">Execution policy &amp; wake limit</h2>
        <StatusPill tone={badge.tone} label={badge.label} />
      </div>
      <p className="crew-policy-lead">{lead}</p>
      <div className="crew-policy-choices" role="radiogroup" aria-label="Execution policy" aria-disabled={unsupported || undefined}>
        <label className={`crew-policy-choice${finite ? " is-selected" : ""}${unsupported ? " is-disabled" : ""}`}>
          <input type="radio" name={radioName} value="finite" checked={finite} disabled={unsupported} onChange={onFinite} />
          <span><b>Finite</b><small>Pause and ask you before a bot runs past its turn limit.</small></span>
        </label>
        <label className={`crew-policy-choice${continuous ? " is-selected" : ""}${unsupported ? " is-disabled" : ""}`}>
          <input type="radio" name={radioName} value="continuous" checked={continuous} disabled={unsupported} onChange={onContinuous} />
          <span><b>Continuous</b><small>Keep working past the turn limit while steps make progress. Continuous work can incur charges until you stop it or a provider or budget limit stops it.</small></span>
        </label>
      </div>
      {unsupported ? <div className="crew-policy-readout"><span>Saved policy</span><b>Version {policy?.version ?? "?"} · mode not supported</b></div> : null}
      {unsupported ? (
        <div className="crew-policy-callout crew-policy-callout-alert" role="alert">
          <b>This project uses execution policy version {policy?.version ?? "?"}, which this build doesn’t support.</b>
          <p>Running as Finite for safety. The saved policy is kept, and other settings still save; the saved policy is not sent when you change other settings. Update Orbyn to change this project’s execution policy.</p>
        </div>
      ) : continuous ? (
        <div className="crew-policy-callout" role="status">
          <b>Continuous can incur charges</b>
          <p>Bots keep working past the saved turn limit while steps make progress. Continuous can keep running until you stop it or a provider, budget or permission limit stops it. Stop always ends the active run; recorded changes, checks and receipts are kept.</p>
        </div>
      ) : legacy ? (
        <div className="crew-policy-callout" role="note">
          <b>Existing limits are kept</b>
          <p>Your saved turn limit is the effective wake ceiling until you save. Saving pins the wake ceiling separately; later turn-limit changes won’t move it.</p>
        </div>
      ) : (
        <p className="crew-policy-note"><b>Finite is saved for this project.</b> New projects start Continuous with a 20-wake ceiling. Existing projects keep their saved policy and turn limit.</p>
      )}
      <div className="crew-policy-lines">
        <div className="crew-policy-row" id="crew-chief-wake-ceiling">
          <div className="crew-setting-text">
            <span className="crew-setting-title">Chief wake ceiling</span>
            <span className="crew-setting-desc">{wakeDescription}</span>
          </div>
          <div className="crew-policy-field">
            <div className="crew-stepper" role="group" aria-label="Chief wake ceiling">
              <button type="button" className="crew-stepper-btn" aria-label="Decrease Chief wake ceiling" disabled={wakeCeiling <= 1} onClick={() => onCeilingChange(Math.max(1, wakeCeiling - 1))}>−</button>
              <span className="crew-stepper-val" aria-live="polite">{wakeCeiling}</span>
              <button type="button" className="crew-stepper-btn" aria-label="Increase Chief wake ceiling" onClick={() => onCeilingChange(wakeCeiling + 1)}>+</button>
            </div>
            <span className="crew-policy-unit">wakes</span>
            {legacy ? <span className="crew-policy-field-badge">Kept from saved turn limit</span> : null}
          </div>
        </div>
        <div className="crew-policy-row" id="crew-turn-limit-per-task">
          <div className="crew-setting-text">
            <span className="crew-setting-title">Turn limit per task</span>
            <span className="crew-setting-desc">{turnDescription}</span>
          </div>
          <div className="crew-policy-field">
            <NativeSelect
              ariaLabel="Turn limit per task"
              options={turnLimitOptions.map((turns) => ({ value: String(turns), label: `${turns} turns` }))}
              value={String(turnLimit)}
              onChange={(value) => onTurnLimitChange(Number(value))}
            />
          </div>
        </div>
      </div>
      <p className="crew-policy-note">{cardNote}</p>
      {unsupported ? <div className="crew-policy-actions"><LinkButton small href={updatesHref}>Open app updates</LinkButton></div> : null}
    </section>
  );
}

export function CrewGlobalPolicyNote() {
  const headingId = useId();
  return (
    <section className="crew-policy-card" id="crew-execution-policy" tabIndex={-1} aria-labelledby={headingId}>
      <div className="crew-policy-head">
        <h2 id={headingId} className="crew-policy-heading">Execution policy &amp; wake limit</h2>
        <StatusPill tone="idle" label="Set per project" />
      </div>
      <p className="crew-policy-lead">Execution policy and Chief wake ceiling are saved for each project, not in the global defaults. Select a project under “Applying settings for” to choose Finite or Continuous and set its wake ceiling.</p>
      <p className="crew-policy-note">New projects start Continuous with a 20-wake ceiling. Existing projects keep their saved policy and turn limit.</p>
      <details className="crew-policy-examples">
        <summary>Execution policy examples</summary>
        <div className="crew-policy-examples-body">
          <dl>
            <dt>Finite</dt>
            <dd>Pause and ask you before a bot runs past its turn limit.</dd>
            <dt>Continuous</dt>
            <dd>Keep working past the turn limit while steps make progress. Continuous work can incur charges until you stop it or a provider or budget limit stops it.</dd>
          </dl>
          <p>Execution policy and Chief wake ceiling are saved for each project, not in the global defaults.</p>
        </div>
      </details>
    </section>
  );
}

export function CrewContinuousConfirm({
  turnLimit,
  wakeCeiling,
  reset = false,
  onClose,
  onConfirm,
}: {
  turnLimit: number;
  wakeCeiling: number;
  /** Reset-to-global-defaults copy: the DELETE drops the profile and returns continuous defaults. */
  reset?: boolean;
  onClose(): void;
  onConfirm(): Promise<void>;
}) {
  if (reset) {
    return (
      <ConfirmDialog
        title="Reset project to global defaults?"
        confirmLabel="Reset and turn on Continuous"
        cancelLabel="Keep project settings"
        cancelTone="primary"
        tone="secondary"
        cancelFocus
        className="crew-execution-dialog"
        onClose={onClose}
        onConfirm={onConfirm}
      >
        <p>Resetting removes this project’s saved Crew profile. Its roster and turn limit return to the global defaults; execution resets to Continuous with the default wake ceiling: bots can keep working past the turn limit while steps make progress.</p>
        <p>Continuous work can incur charges until you stop it or a provider or budget limit stops it. Stop always ends the active run; recorded changes, checks and receipts are kept.</p>
      </ConfirmDialog>
    );
  }
  return (
    <ConfirmDialog
      title="Turn on continuous execution?"
      confirmLabel="Turn on Continuous"
      cancelLabel="Keep Finite"
      cancelTone="primary"
      tone="secondary"
      cancelFocus
      className="crew-execution-dialog"
      onClose={onClose}
      onConfirm={onConfirm}
    >
      <p>Bots can keep working past the {turnLimit}-turn limit while steps make progress. Continuous work can incur charges until you stop it or a provider or budget limit stops it.</p>
      <p>The saved turn limit ({turnLimit} turns) is kept for when you switch back to Finite. The {wakeCeiling}-wake ceiling still applies.</p>
      <p>Stop always ends the active run; recorded changes, checks and receipts are kept.</p>
    </ConfirmDialog>
  );
}

export function CrewSaveFeedback({ projectId, label }: { projectId: string | null; label: string }) {
  const status = useCrewProfileWrites((writes) => writes.get(projectId));
  if (!status) return null;
  if (status.state === "failed") {
    return <div role="alert" className="field-error">
      Couldn’t save changes for {label}. <NativeButton variant="secondary" size="sm" onClick={status.retry}>Retry</NativeButton>
    </div>;
  }
  return <span role="status" className="crew-setting-desc">{label} · {status.state === "saving" ? "Saving…" : "Saved"}</span>;
}
