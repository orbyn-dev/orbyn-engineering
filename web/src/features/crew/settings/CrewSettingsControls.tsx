import { ChevronRight } from "lucide-react";
import { type KeyboardEvent, type ReactNode, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import type { Project } from "../../../api/types";
import { routeHref } from "../../../product/state/route";
import { LinkButton } from "../../../ui/controls";
import { NativeButton, NativeSelect, StatusPill, type NativeSelectOption, type StatusPillTone } from "../../../ui/native";
import {
  BotFaceStyleButton,
  normalizeBotSilhouette,
  resolveBotColor,
  type BotFaceShape,
  type BotFaceStyle,
} from "../bot-faces";
import {
  CUSTOM_BOT_ROLE_OPTIONS,
  isWriterBotRole,
  toCanonicalBotRole,
  type CustomBotRole,
} from "../home/botRole";
import { useCrewProfileWrites, type CrewRoleConfig, type ProjectCrewProfile } from "../home/crewProfileStore";

/** Shared rows, controls and save feedback for the Crew settings page. */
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
              <NativeButton variant="ghost" size="sm" aria-label={`Select ${project.name} to edit overrides`} onClick={() => onSelectProject(project.id)}>
                Select
              </NativeButton>
              <LinkButton tone={meta.primary ? "primary" : undefined} small aria-label={`${meta.ctaLabel} for ${project.name}`} href={routeHref({ name: "crew", tab: "setup", repo: project.id })}>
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

export type NewRoleFaceDraft = {
  faceStyle?: BotFaceStyle;
  face_shape?: BotFaceShape;
  face_color?: string;
} | null;

/** Single "+ Add custom role" trigger that opens a tidy inline role type + avatar creation bar. */
export function AddCustomRoleControl({
  defaultFaceStyle,
  animated,
  onAdd,
}: {
  defaultFaceStyle: BotFaceStyle;
  animated: boolean;
  onAdd(roleType: CustomBotRole, face: NewRoleFaceDraft): void;
}) {
  const [open, setOpen] = useState(false);
  const [roleType, setRoleType] = useState<CustomBotRole>("build");
  const [face, setFace] = useState<NewRoleFaceDraft>(null);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const barRef = useRef<HTMLDivElement>(null);
  const pendingFocusRef = useRef<"open" | "close" | null>(null);

  useLayoutEffect(() => {
    const mode = pendingFocusRef.current;
    if (!mode) return;
    pendingFocusRef.current = null;
    const active = document.activeElement;
    if (mode === "open" && open) {
      if (active === null || active === document.body || active === triggerRef.current) {
        const firstField = barRef.current?.querySelector<HTMLElement>(
          'button:not(:disabled), select:not(:disabled), input:not(:disabled), [tabindex]:not([tabindex="-1"])',
        );
        firstField?.focus({ preventScroll: true });
      }
    } else if (mode === "close" && !open) {
      if (active === null || active === document.body) {
        triggerRef.current?.focus({ preventScroll: true });
      }
    }
  }, [open]);

  if (!open) {
    return (
      <NativeButton
        ref={triggerRef}
        variant="secondary"
        size="sm"
        onClick={() => {
          pendingFocusRef.current = "open";
          setOpen(true);
        }}
      >
        + Add custom role
      </NativeButton>
    );
  }
  const canonical = toCanonicalBotRole(roleType);
  const color = resolveBotColor(face?.face_color, canonical);
  return (
    <div ref={barRef} className="crew-add-role-bar" role="group" aria-label="Add custom role">
      <BotFaceStyleButton
        role={canonical}
        value={face?.faceStyle ?? defaultFaceStyle}
        shape={normalizeBotSilhouette(face?.face_shape, canonical)}
        color={color.id ?? color.bg}
        botName="New role"
        ariaLabel="Customize avatar for new role"
        size={24}
        animated={animated}
        onChange={(faceStyle) => setFace((prev) => ({ ...prev, faceStyle }))}
        onAvatarChange={({ face_shape, face_color, faceStyle }) =>
          setFace({ face_shape, face_color, faceStyle })
        }
      />
      <NativeSelect
        className="crew-role-type-add"
        ariaLabel="New role type"
        options={CUSTOM_BOT_ROLE_OPTIONS}
        value={roleType}
        onChange={(value) => {
          setRoleType(value as CustomBotRole);
          setFace(null);
        }}
      />
      <NativeButton
        variant="primary"
        size="sm"
        onClick={() => {
          pendingFocusRef.current = "close";
          onAdd(roleType, face);
          setFace(null);
          setOpen(false);
        }}
      >
        Add role
      </NativeButton>
      <NativeButton
        variant="ghost"
        size="sm"
        onClick={() => {
          pendingFocusRef.current = "close";
          setFace(null);
          setOpen(false);
        }}
      >
        Cancel
      </NativeButton>
    </div>
  );
}
