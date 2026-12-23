import { ChevronRight } from "lucide-react";
import { type KeyboardEvent, type ReactNode, useEffect, useId, useRef, useState } from "react";
import type { Project } from "../../../api/types";
import { routeHref } from "../../../product/state/route";
import { LinkButton } from "../../../ui/controls";
import { ConfirmDialog } from "../../../ui/Dialog";
import { NativeButton, NativeSelect, StatusPill, type NativeSelectOption, type StatusPillTone } from "../../../ui/native";
import { isWriterBotRole } from "../home/botRole";
import { useCrewProfileWrites, type CrewRoleConfig, type ProjectCrewProfile } from "../home/crewProfileStore";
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

export function CrewAdvancedGroup({
  id,
  label,
  summary,
  defaultOpen = false,
  onOpenChange,
  children,
}: {
  id: string;
  label: string;
  summary: string;
  defaultOpen?: boolean;
  onOpenChange?: (open: boolean) => void;
  children: ReactNode;
}) {
  const bodyId = useId();
  const summaryId = useId();
  const [open, setOpen] = useState(defaultOpen);
  const rootRef = useRef<HTMLElement | null>(null);

  useEffect(() => {
    onOpenChange?.(open);
  }, [open, onOpenChange]);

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
  const wakeDescription = legacy
    ? `Kept from your saved ${wakeCeiling}-turn limit until you save.`
    : "Automatic Chief-of-Staff wakes in a row before pausing.";
  const turnDescription = unsupported
    ? "Used by the fail-safe Finite run."
    : continuous
      ? "Saved for Finite mode; unused while Continuous."
      : "Pause and ask before a bot passes this limit.";
  return (
    <section className="crew-policy-card" id="crew-execution-policy" tabIndex={-1} aria-labelledby={headingId}>
      <div className="crew-policy-head">
        <h2 id={headingId} className="crew-policy-heading">Execution policy &amp; wake limit</h2>
        <StatusPill tone={badge.tone} label={badge.label} />
      </div>
      <div className="crew-policy-choices" role="radiogroup" aria-label="Execution policy" aria-disabled={unsupported || undefined}>
        <label className={`crew-policy-choice${finite ? " is-selected" : ""}${unsupported ? " is-disabled" : ""}`}>
          <input type="radio" name={radioName} value="finite" checked={finite} disabled={unsupported} onChange={onFinite} />
          <span><b>Finite</b><small>Pause and ask before a bot passes its turn limit.</small></span>
        </label>
        <label className={`crew-policy-choice${continuous ? " is-selected" : ""}${unsupported ? " is-disabled" : ""}`}>
          <input type="radio" name={radioName} value="continuous" checked={continuous} disabled={unsupported} onChange={onContinuous} />
          <span><b>Continuous</b><small>Keep working past the turn limit while making progress. Can incur charges until you stop it or a provider or budget limit stops it.</small></span>
        </label>
      </div>
      {unsupported ? (
        <div className="crew-policy-callout crew-policy-callout-alert" role="alert">
          <b>Execution policy version {policy?.version ?? "?"} is not supported by this build.</b>
          <p>Running as Finite for safety. The saved policy is kept and omitted when saving other settings. Update Orbyn to change it.</p>
        </div>
      ) : legacy ? (
        <div className="crew-policy-callout" role="note">
          <b>Existing limits are kept</b>
          <p>Your saved turn limit acts as the wake ceiling until you save, which pins them separately.</p>
        </div>
      ) : null}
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
      <p className="crew-policy-lead">Pick a project above to switch between Finite (pauses at the turn limit) and Continuous (runs past the limit; can incur charges) or set its wake ceiling.</p>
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
        <p>Resetting removes this project’s saved Crew profile. Its roster and turn limit return to the global defaults, and execution resets to Continuous with the default wake ceiling.</p>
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
      <p>The {turnLimit}-turn limit is kept for Finite mode, and the {wakeCeiling}-wake ceiling still applies. Stop always ends the active run; recorded changes, checks and receipts are kept.</p>
    </ConfirmDialog>
  );
}

type ProjectRowMeta = {
  tone?: StatusPillTone;
  status: string;
  ctaLabel: string;
  primary?: boolean;
  needsSetup?: boolean;
};

function describeProjectTeam(profile: ProjectCrewProfile | undefined, globalRoles: readonly CrewRoleConfig[]): ProjectRowMeta {
  if (!profile || profile.status === "unconfigured") {
    return { tone: "waiting", status: "Not set up yet", ctaLabel: "Set up with Chief of Staff", primary: true, needsSetup: true };
  }
  if (profile.status === "stale") {
    return { tone: "waiting", status: "Needs re-check", ctaLabel: "Re-scan", needsSetup: true };
  }
  if (profile.status === "proposed" || profile.status === "probing") {
    return {
      tone: profile.status === "probing" ? "working" : "waiting",
      status: profile.status === "probing" ? "Scanning…" : "Proposal ready",
      ctaLabel: "Review setup",
      primary: true,
      needsSetup: true,
    };
  }
  if (profile.useGlobalDefaults) {
    const count = globalRoles.filter((role) => role.enabled).length;
    return { status: `Using global defaults · ${count} ${count === 1 ? "bot" : "bots"}`, ctaLabel: "Customize" };
  }
  const count = profile.roles.filter((role) => role.enabled).length;
  const isolated =
    profile.workMode === "isolated" ||
    profile.roles.some((role) => role.enabled && isWriterBotRole(role.role) && role.isolatedWorktree);
  return {
    status: `Custom team · ${count} ${count === 1 ? "bot" : "bots"}${isolated ? " · Isolated" : ""}`,
    ctaLabel: "Edit team",
  };
}

export function CrewProjectsSummary({
  projects,
  profiles,
  globalRoles,
  selectedProject,
  onSelectProject,
}: {
  projects: readonly Project[];
  profiles: Record<string, ProjectCrewProfile | undefined>;
  globalRoles: readonly CrewRoleConfig[];
  selectedProject: Project | null;
  onSelectProject(projectId: string): void;
}) {
  const bodyId = useId();
  const [open, setOpen] = useState(false);
  const rootRef = useRef<HTMLElement | null>(null);

  useEffect(() => {
    const node = rootRef.current;
    if (!node) return;
    const onReveal = () => setOpen(true);
    node.addEventListener("reveal-setting", onReveal);
    return () => node.removeEventListener("reveal-setting", onReveal);
  }, []);

  if (selectedProject) {
    const meta = describeProjectTeam(profiles[selectedProject.id], globalRoles);
    const setupHref = routeHref({ name: "crew", tab: "setup", repo: selectedProject.id });
    return (
      <section id="crew-per-project-teams" tabIndex={-1} className="crew-projects-compact" aria-label="Project team setup">
        <div className="crew-project-info">
          <span className="crew-project-name">{selectedProject.name}</span>
          {meta.tone ? <StatusPill tone={meta.tone} label={meta.status} /> : <span className="crew-project-status">{meta.status}</span>}
        </div>
        <div className="crew-project-cta">
          <LinkButton tone={meta.primary ? "primary" : undefined} small href={setupHref}>{meta.ctaLabel}</LinkButton>
        </div>
      </section>
    );
  }

  if (projects.length === 0) {
    return (
      <section id="crew-per-project-teams" tabIndex={-1} className="crew-projects-empty" aria-label="Per-project teams">
        No projects yet. Open a project to set up its team or customize global defaults.
      </section>
    );
  }

  const entries = projects.map((project) => ({ project, meta: describeProjectTeam(profiles[project.id], globalRoles) }));
  const needsSetup = entries.filter((entry) => entry.meta.needsSetup);
  const unconfigured = entries.filter(({ project }) => {
    const status = profiles[project.id]?.status;
    return !status || status === "unconfigured";
  });
  const customCount = entries.filter((entry) => !entry.meta.needsSetup && profiles[entry.project.id] && !profiles[entry.project.id]?.useGlobalDefaults).length;
  const globalCount = entries.length - needsSetup.length - customCount;
  const parts: string[] = [];
  if (customCount > 0) parts.push(`${customCount} custom`);
  if (globalCount > 0) parts.push(`${globalCount} using defaults`);
  if (needsSetup.length > 0) {
    parts.push(unconfigured.length === needsSetup.length ? `${unconfigured.length} not set up` : `${needsSetup.length} need setup`);
  }
  const summary = parts.join(" · ");
  const firstSetup = unconfigured[0] ?? needsSetup[0];
  const firstSetupLabel = firstSetup
    ? needsSetup.length > 1
      ? `${firstSetup.meta.ctaLabel === "Re-scan" ? "Re-scan" : firstSetup.meta.ctaLabel === "Review setup" ? "Review" : "Set up"} ${firstSetup.project.name}`
      : firstSetup.meta.ctaLabel
    : null;

  return (
    <section ref={rootRef} id="crew-per-project-teams" tabIndex={-1} className="crew-adv" aria-label="Per-project teams">
      <div className="crew-projects-bar">
        <button
          type="button"
          className="crew-adv-toggle crew-projects-toggle"
          aria-expanded={open}
          aria-controls={bodyId}
          onClick={() => setOpen((was) => !was)}
        >
          <ChevronRight size={14} aria-hidden className="crew-adv-chevron" data-open={open || undefined} />
          <span className="crew-adv-label">Per-project teams</span>
          <span className="crew-adv-summary">{summary}</span>
        </button>
        {firstSetup && firstSetupLabel ? (
          <LinkButton
            tone={firstSetup.meta.primary ? "primary" : undefined}
            small
            title={firstSetup.project.name}
            href={routeHref({ name: "crew", tab: "setup", repo: firstSetup.project.id })}
          >
            {firstSetupLabel}
          </LinkButton>
        ) : null}
      </div>
      <div id={bodyId} className="crew-projects-list" hidden={!open}>
        {entries.map(({ project, meta }) => (
          <div key={project.id} className="crew-project-row">
            <div className="crew-project-info">
              <span className="crew-project-name">{project.name}</span>
              {meta.tone ? <StatusPill tone={meta.tone} label={meta.status} /> : <span className="crew-project-status">{meta.status}</span>}
            </div>
            <div className="crew-project-cta">
              <NativeButton variant="ghost" size="sm" aria-label={`Edit overrides for ${project.name}`} onClick={() => onSelectProject(project.id)}>
                Select
              </NativeButton>
              <LinkButton tone={meta.primary ? "primary" : undefined} small href={routeHref({ name: "crew", tab: "setup", repo: project.id })}>
                {meta.ctaLabel}
              </LinkButton>
            </div>
          </div>
        ))}
      </div>
    </section>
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
