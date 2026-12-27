import { Check, Copy, RefreshCw } from "lucide-react";
import { useEffect, useRef, useState, type Ref } from "react";
import { queryPreferences, scanHistory, updatePreferences } from "./api";
import { listHarnessProfiles } from "../../api/endpoints/harness";
import { toFailure } from "../../lib/useAsync";
import type { EngineStatus, PermissionMode, Project } from "../../api/types";
import type { HistorySession } from "../../generated/HistorySession";
import { isOrbynHarnessEngine } from "../../product/engines/harnessModel";
import { AgentsNone } from "./AgentsNone";
import { HistoryImportStep } from "./HistoryImportStep";
import { dropFailedImport, hasHistoryImportTask } from "./historyImport";
import { AddProjectPalette } from "../workspace";
import { ACCESS, offeredModes, shownAccess } from "../../product/composer/access";
import { navigate, routeHref } from "../../product/state/route";
import { useConnection } from "../../product/state/connection";
import { NoProjects } from "./NoProjects";
import { WELCOME_STEPS } from "../../product/state/welcomeSteps";
import { useUi } from "../../product/state/ui";
import { useVisibleProjects, useWorkspace } from "../../product/state/workspace";
import { ProviderLogo } from "../../product/ui/ProviderLogo";
import { NativeButton, StatusPill } from "../../ui/native";
import { isEngineVersionBlocked } from "./welcomeModel";
import "./onboarding.css";
import "./styles/onboardingCard.css";
import { BotFace, DEFAULT_BOT_FACE_STYLE } from "../crew";

/** Calm single-card onboarding (#3811, frame ux-onboarding-card); custom setup stays behind Create my own. */
export function ChiefStartCard({
  projectName,
  onStart,
  onCreate,
  titleRef,
}: {
  projectName: string | null;
  onStart(): void;
  onCreate(): void;
  titleRef?: Ref<HTMLHeadingElement>;
}) {
  return (
    <div className="onboard-wrap">
      <section className="onboard-card" aria-labelledby="onboard-title">
        <BotFace role="chief_of_staff" faceStyle={DEFAULT_BOT_FACE_STYLE} size={48} halo state="idle" label="Chief of Staff" />
        <h1 id="onboard-title" ref={titleRef} tabIndex={-1} data-page-title>Chief of Staff</h1>
        <p>{projectName ? `Coordinates tasks, code changes, and checks for ${projectName}.` : "Coordinates tasks, code changes, and checks for your projects."}</p>
        <div className="controls">
          <NativeButton variant="primary" size="sm" onClick={onStart}>Start chat</NativeButton><NativeButton variant="secondary" size="sm" onClick={onCreate}>Create my own</NativeButton>
        </div>
      </section>
    </div>
  );
}

/**
 * What a person needs to do before an engine can run, in the order they'd do it. `next`
 * is a command to copy. The service sends no install command, and its manual hint is
 * about updating, so a missing engine gets a plain step instead.
 */
export function engineReadiness(
  engine: EngineStatus,
  harnessUsableCount?: number | null,
): { label: string; tone: "accent" | "warn"; next: string | null; step?: string; actionHref?: string; actionLabel?: string } {
  if (!engine.installed) return { label: "Not installed", tone: "warn", next: null, step: `Install ${engine.name}, then check again.` };
  if (isOrbynHarnessEngine(engine.id)) {
    const configured =
      harnessUsableCount !== undefined && harnessUsableCount !== null
        ? harnessUsableCount > 0
        : engine.auth === "logged_in";
    if (!configured || engine.auth === "logged_out" || engine.start_issue?.kind === "signed_out") {
      return {
        label: "Set up API key",
        tone: "warn",
        next: null,
        step: "Connect an API key or local model server in Settings › Providers & Models.",
        actionHref: routeHref({ name: "settings", section: "harness" }),
        actionLabel: "Set up API key",
      };
    }
    return { label: "Ready", tone: "accent", next: null };
  }
  if (engine.auth === "logged_out" || engine.start_issue?.kind === "signed_out") return { label: "Sign in needed", tone: "warn", next: engine.sign_in_command };
  const problem = engine.problem?.trim() || null;
  if (isEngineVersionBlocked(engine)) {
    return {
      label: "Update needed",
      tone: "warn",
      next: engine.update_command,
      step: problem ?? engine.compatibility?.message?.trim() ?? engine.manual_hint ?? `Update ${engine.name}, then check again.`,
    };
  }
  if (problem || engine.start_issue?.kind === "failed") {
    return {
      label: "Needs attention",
      tone: "warn",
      next: null,
      step: problem ?? engine.start_issue?.message?.trim() ?? `Check ${engine.name} in Settings › Providers.`,
    };
  }
  return { label: "Ready", tone: "accent", next: null };
}

function CopyAction({ command, name }: { command: string; name: string }) {
  const [copied, setCopied] = useState(false);
  const resetTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      clearTimeout(resetTimer.current);
    };
  }, []);

  const copy = async () => {
    clearTimeout(resetTimer.current);
    try {
      await navigator.clipboard.writeText(command);
      if (!mounted.current) return;
      setCopied(true);
      resetTimer.current = setTimeout(() => {
        resetTimer.current = undefined;
        setCopied(false);
      }, 1500);
    } catch {
      if (mounted.current) setCopied(false);
    }
  };
  return (
    <NativeButton size="sm" aria-label={copied ? "Copied" : `Copy the ${name} command`} icon={copied ? <Check size={14} strokeWidth={1.5} aria-hidden /> : <Copy size={14} strokeWidth={1.5} aria-hidden />} onClick={() => void copy()}>
      {copied ? "Copied" : "Copy"}
    </NativeButton>
  );
}

/** The engine list has been read and not one agent is installed. A failed or pending read is not "none found". */
const noAgentFound = ({ data, loading, error }: { data: EngineStatus[] | null; loading: boolean; error: unknown }) =>
  data !== null && !loading && !error && data.every((engine) => !engine.installed);

function useHarnessUsableCount(engines: readonly EngineStatus[] | null, refreshTick: number): number | null {
  const hasHarness = (engines ?? []).some((engine) => isOrbynHarnessEngine(engine.id) && engine.installed);
  const [count, setCount] = useState<number | null>(null);
  useEffect(() => {
    if (!hasHarness) {
      setCount(null);
      return;
    }
    const controller = new AbortController();
    listHarnessProfiles(controller.signal).then(
      (res) => {
        if (controller.signal.aborted) return;
        const usable = res.profiles.filter(
          (p) => !p.credential_revoked && p.verification !== "restricted" && (p.auth_mode === "none_local_trusted" || p.has_credential === true),
        ).length;
        setCount(usable);
      },
      () => undefined,
    );
    return () => controller.abort();
  }, [hasHarness, engines, refreshTick]);
  return count;
}

function AgentsStep({ harnessUsableCount }: { harnessUsableCount: number | null }) {
  const loadable = useWorkspace((state) => state.engines);
  const refresh = useWorkspace((state) => state.refreshEngines);
  const known = listedEngines(loadable.data ?? []);
  if (noAgentFound(loadable)) return <AgentsNone engines={known} onCheckAgain={() => void refresh()} />;
  return (
    <>
      {known.length === 0 ? <p role="status" className="welcome-note">Looking for agents…</p> : null}
      <ul className="welcome-agents" aria-label="Agents on this computer">
        {known.map((engine) => {
          const ready = engineReadiness(engine, isOrbynHarnessEngine(engine.id) ? harnessUsableCount : undefined);
          return (
            <li key={engine.id}>
              <span className="welcome-avatar" aria-hidden>
                <ProviderLogo engine={engine} size={16} decorative />
              </span>
              <span className="welcome-agent-name">
                <b>{engine.name}</b>
                <small>
                  {isOrbynHarnessEngine(engine.id)
                    ? "Built-in Rust agent"
                    : !engine.installed
                      ? "Not installed"
                      : engine.version
                        ? `${engine.version} · installed`
                        : "Installed"}
                </small>
              </span>
              {ready.next ? (
                <code className="welcome-agent-next">{ready.next}</code>
              ) : engine.installed && ready.step ? (
                <span className="welcome-agent-next welcome-agent-text">{ready.step}</span>
              ) : null}
              <span className="welcome-agent-act">
                {ready.label === "Ready" ? (
                  <StatusPill tone="done" label="Ready" />
                ) : ready.actionHref && ready.actionLabel ? (
                  <a
                    className="native-btn native-btn-secondary native-btn-sm"
                    href={ready.actionHref}
                    onClick={(event) => {
                      if (!event.metaKey && !event.ctrlKey && !event.shiftKey && !event.altKey) {
                        event.preventDefault();
                        navigate({ name: "settings", section: "harness" });
                      }
                    }}
                  >
                    {ready.actionLabel}
                  </a>
                ) : ready.next ? (
                  <CopyAction command={ready.next} name={engine.name} />
                ) : engine.installed ? (
                  <StatusPill tone="waiting" label={ready.label} />
                ) : null}
              </span>
            </li>
          );
        })}
        <li>
          <span className="welcome-avatar" aria-hidden>
            <ProviderLogo provider="custom" size={16} decorative />
          </span>
          <span className="welcome-agent-name">
            <b>ACP registry</b>
            <small>Agents that speak ACP</small>
          </span>
          <span className="welcome-agent-next welcome-agent-text">In Settings · Providers</span>
          <span className="welcome-agent-act">
            <a className="native-btn native-btn-secondary native-btn-sm" href={routeHref({ name: "settings", section: "providers" })}>
              Open
            </a>
          </span>
        </li>
      </ul>
    </>
  );
}

/** The agents worth listing: every managed one, and an ACP one once it is installed. */
const listedEngines = (engines: EngineStatus[]) => engines.filter((engine) => engine.tier !== "acp" || engine.installed);

/** Add a project: the add-project palette's path field, Folders and actions, laid out inline. */
function ProjectsStep({ added, onAdded }: { added: readonly Project[]; onAdded(project: Project): void }) {
  return (
    <>
      <div className="welcome-menu">
        <AddProjectPalette onClose={() => undefined} onSubdialog={() => undefined} added={added} onAdded={onAdded} />
      </div>
      <p className="welcome-quiet">You can import past agent sessions later in Settings › Providers.</p>
    </>
  );
}

/** The default access mode for new threads, read and saved as the Settings · Chat row does. */
function useDefaultAccess() {
  const [saved, setSaved] = useState<PermissionMode>("full_access");
  const [revision, setRevision] = useState<{ version: string; row: string } | null>(null);
  useEffect(() => {
    const abort = new AbortController();
    queryPreferences({ scope: {}, keys: ["default_permission_mode"] }, abort.signal).then(
      (result) => {
        const row = result.rows?.find((entry) => entry.key === "default_permission_mode");
        if (!row || abort.signal.aborted) return;
        if (typeof row.value === "string" && row.value in ACCESS) setSaved(row.value as PermissionMode);
        setRevision({ version: result.catalog.version, row: row.revision });
      },
      () => undefined,
    );
    return () => abort.abort();
  }, []);
  const save = async (mode: PermissionMode) => {
    if (!revision) return;
    const result = await updatePreferences({
      scope: {},
      membership_version: revision.version,
      if_match: { default_permission_mode: revision.row },
      edits: { default_permission_mode: { op: "set", value: mode } },
    });
    useUi.getState().bumpPreferencesRevision();
    // Track what the service now holds, so returning to a different choice writes it, an
    // unchanged choice does not write again, and the next write fences on the latest revision.
    const row = result.rows?.find((entry) => entry.key === "default_permission_mode");
    setSaved(mode);
    if (row) setRevision({ version: result.catalog.version, row: row.revision });
  };
  return { saved, save, loaded: revision !== null };
}

/** The engine a new thread would start on: the first one that is installed and signed in. */
function useChosenEngine(harnessUsableCount: number | null): EngineStatus | null {
  const engines = useWorkspace((state) => state.engines.data) ?? [];
  return engines.find((engine) => engineReadiness(engine, isOrbynHarnessEngine(engine.id) ? harnessUsableCount : undefined).label === "Ready") ?? null;
}

function AccessStep({ choice, onChoose, modes }: { choice: PermissionMode; onChoose(mode: PermissionMode): void; modes: PermissionMode[] }) {
  return (
    <div className="welcome-choices" role="radiogroup" aria-label="How agents ask">
      {modes.map((mode) => (
        <label key={mode} className="welcome-choice" data-on={choice === mode || undefined}>
          <input type="radio" name="welcome-access" className="welcome-radio" checked={choice === mode} onChange={() => onChoose(mode)} />
          <span>
            <b>{ACCESS[mode].label}</b>
            <small>{ACCESS[mode].description}</small>
          </span>
        </label>
      ))}
    </div>
  );
}

const STEPS = [
  { title: "Welcome to Orbyn Engineering", lede: "Agents in your projects, under your control." },
  { title: "Connect an agent", lede: "Pick at least one. You can add more in Settings · Providers." },
  {
    title: "Add a project",
    lede: "Open a local folder in place or clone a repo.",
  },
  {
    title: "Choose how agents ask",
    lede: "Sets the default access mode for new threads.",
  },
] as const;

/** The step after access, shown only when the scan found sessions to bring in. It is the last step either way. */
const HISTORY_STEP = STEPS.length;
// Settings and the command palette reopen the welcome at this number; keep it the one the wizard shows last.
if (WELCOME_STEPS[2].at !== HISTORY_STEP) throw new Error("The welcome's history step moved; update WELCOME_STEPS.");

/** The sessions the import step would bring in: in a trusted project and not already a thread. */
const importableSessions = (sessions: readonly HistorySession[] | undefined): HistorySession[] =>
  (sessions ?? []).filter((session) => session.importable && !session.thread_id);

function Stepper({ step }: { step: number }) {
  return (
    <div className="welcome-stepper" role="img" aria-label={`Step ${step} of 3`}>
      {[1, 2, 3].map((at) => (
        <i key={at} data-on={at <= step || undefined} />
      ))}
      <span aria-hidden>Step {step} of 3</span>
    </div>
  );
}

/** First-run steps on the empty home, inline so the page stays usable: overview, agents, projects, then how agents ask. */
export function WelcomeWizard({ onClose }: { onClose(): void }) {
  const step = useUi((state) => state.welcomeStep) ?? 0;
  const setStep = useUi((state) => state.setWelcomeStep);
  const pushToast = useUi((state) => state.pushToast);
  const enginesData = useWorkspace((state) => state.engines.data);
  const engines = enginesData ?? [];
  const [recheckTick, setRecheckTick] = useState(0);
  const harnessUsableCount = useHarnessUsableCount(enginesData, recheckTick);
  const refresh = useWorkspace((state) => state.refreshEngines);
  const handleRecheck = () => {
    setRecheckTick((tick) => tick + 1);
    void refresh();
  };
  const projects = useVisibleProjects();
  const crewPreview = useConnection((state) => state.crewPreview);
  const access = useDefaultAccess();
  const engine = useChosenEngine(harnessUsableCount);
  const modes = offeredModes(engine);
  const [picked, setPicked] = useState<PermissionMode | null>(null);
  const choice = shownAccess(engine, picked ?? access.saved);
  const [saving, setSaving] = useState(false);
  // What step 2 has added so far; the last one is the project the app opens on.
  const [added, setAdded] = useState<Project[]>([]);
  // The sessions a fresh scan at Continue found to bring in. Filled by done() after the access save,
  // so a project added in step 2 counts; the import step reads it as its `sessions` prop.
  const [toImport, setToImport] = useState<HistorySession[]>([]);
  // Whether the scan was read for this wizard: the Continue path reads it before opening the step, so only a
  // wizard reopened straight at the history step still has to look.
  const [scanned, setScanned] = useState(false);
  // A failed read is not an empty result: the step says it could not look, and offers Scan again.
  const [scanFailed, setScanFailed] = useState(false);
  // A welcome opened again with a finished import that left sessions behind starts from a fresh scan, so the
  // step can offer them again instead of showing a dead end. Runs once, as the wizard mounts.
  useState(() => dropFailedImport());
  const finish = () => {
    useUi.getState().setPrefs({ welcomeDone: true });
    setStep(null);
    onClose();
  };
  // Close the welcome and open the project step 2 added, as the end of the flow does.
  const finalize = () => {
    finish();
    const opened = added.at(-1);
    navigate(
      opened
        ? opened.trusted
          ? { name: "new", projectId: opened.id }
          : { name: "trust", projectId: opened.id, threadId: null }
        : { name: "home" },
    );
  };
  const last = step === STEPS.length - 1;
  const enginesRead = useWorkspace((state) => state.engines);
  const none = noAgentFound(enginesRead);
  // A read that failed leaves Check again on the step too, whatever list it kept.
  const missing = !none && (enginesRead.error !== null || listedEngines(engines).some((entry) => engineReadiness(entry, isOrbynHarnessEngine(entry.id) ? harnessUsableCount : undefined).label !== "Ready"));
  const done = async () => {
    setSaving(true);
    try {
      if (choice !== access.saved) await access.save(choice);
      // Once an import has started, re-entering the step (Back then Continue) must reopen it on the same
      // sessions and observe that task, not rescan: those sessions now carry a thread_id, so a fresh scan
      // would return a shorter list with a different store key, start a second task and stop the first.
      if (hasHistoryImportTask()) {
        setStep(HISTORY_STEP);
        return;
      }
      // No import yet: read the scan fresh now, after the save. A project added in step 2 only makes its
      // sessions importable once it exists, and the mount-time read happened before that. Open the import
      // step only when this read finds eligible sessions; a failed read just skips it and finishes.
      let fresh: HistorySession[] = [];
      try {
        fresh = importableSessions((await scanHistory()).sessions);
      } catch {
        finalize();
        return;
      }
      setScanned(true);
      setScanFailed(false);
      setToImport(fresh);
      // An empty scan is not an error and not a reason to close: the step says so and offers Scan again.
      setStep(HISTORY_STEP);
    } catch (failure) {
      pushToast(`Couldn't save the access mode. ${toFailure(failure).message}`);
    } finally {
      setSaving(false);
    }
  };
  // Scan again, from the step's empty state or on reopening straight at the step. A failed read stays on the step.
  const scanAgain = async () => {
    try {
      setToImport(importableSessions((await scanHistory()).sessions));
      setScanFailed(false);
    } catch (failure) {
      setScanFailed(true);
      pushToast(`Couldn't scan for agent history. ${toFailure(failure).message}`);
    } finally {
      setScanned(true);
    }
  };
  const onHistory = step === HISTORY_STEP;
  const wizardRef = useRef<HTMLElement>(null);
  const titleRef = useRef<HTMLHeadingElement>(null);
  const prevStep = useRef(step);
  useEffect(() => {
    if (prevStep.current === step) return;
    prevStep.current = step;
    const active = document.activeElement;
    if (active === null || active === document.body || (wizardRef.current?.contains(active) ?? false)) {
      titleRef.current?.focus();
    }
  }, [step]);
  useEffect(() => {
    if (onHistory && !scanned && !hasHistoryImportTask()) void scanAgain();
    // Runs when the step opens; scanAgain only reads state setters and the scan.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [onHistory]);
  if (step === 0) {
    const project = projects?.[0];
    const start = () => { finish(); navigate({ name: "new", projectId: project?.id ?? null }); };
    const create = () => {
      if (!crewPreview || !project) return setStep(1);
      finish();
      navigate({ name: "crew", tab: "setup", repo: project.id });
    };
    return (
      <ChiefStartCard projectName={project?.name ?? null} onStart={start} onCreate={create} titleRef={titleRef} />
    );
  }
  if (step === HISTORY_STEP && !scanned && !hasHistoryImportTask()) {
    // Reopened straight at this step: the scan has not been read yet, so say so rather than claim there is nothing.
    return (
      <section ref={wizardRef} className="welcome-wizard" data-step={3} aria-labelledby="welcome-title">
        <Stepper step={3} />
        <h2 id="welcome-title" ref={titleRef} tabIndex={-1}>Bring in your agent history</h2>
        <p role="status" className="welcome-quiet">
          Looking for past sessions…
        </p>
      </section>
    );
  }
  if (step === HISTORY_STEP) {
    return (
      <section ref={wizardRef} className="welcome-wizard" data-step={3} aria-labelledby="welcome-title">
        <Stepper step={3} />
        <HistoryImportStep sessions={toImport} onBack={() => setStep(STEPS.length - 1)} onFinish={finalize} onScanAgain={scanAgain} scanFailed={scanFailed} />
      </section>
    );
  }
  return (
    <section ref={wizardRef} className="welcome-wizard" data-step={step} aria-labelledby="welcome-title">
      <Stepper step={step} />
      <h2 id="welcome-title" ref={titleRef} tabIndex={-1}>{STEPS[step]?.title}</h2>
      <p className="welcome-lede" aria-live="polite">
        {step === 1 && none ? "Orbyn didn’t find an agent on this computer yet." : STEPS[step]?.lede}
      </p>
      {step === 1 ? (
        <AgentsStep harnessUsableCount={harnessUsableCount} />
      ) : step === 2 ? (
        <ProjectsStep added={added} onAdded={(project) => setAdded((list) => (list.some((entry) => entry.id === project.id) ? list : [...list, project]))} />
      ) : (
        <AccessStep choice={choice} onChoose={setPicked} modes={modes} />
      )}
      <div className="welcome-wizard-actions">
        {step === 1 ? (
          missing ? (
            <NativeButton size="sm" icon={<RefreshCw size={14} strokeWidth={1.5} aria-hidden />} onClick={handleRecheck}>
              Check again
            </NativeButton>
          ) : (
            <span />
          )
        ) : (
          <NativeButton size="sm" disabled={saving} onClick={() => setStep(step - 1)}>
            Back
          </NativeButton>
        )}
        <span className="welcome-actions-end">
          {step === 1 ? (
            <NativeButton size="sm" variant="ghost" onClick={() => setStep(0)}>
              Back
            </NativeButton>
          ) : null}
          {step === 2 && added.length === 0 ? (
            <NativeButton size="sm" variant="ghost" onClick={() => setStep(3)}>
              Skip for now
            </NativeButton>
          ) : null}
          <NativeButton
            size="sm"
            variant="primary"
            busy={saving}
            disabled={step === 2 && added.length === 0}
            onClick={() => (last ? void done() : setStep(step + 1))}
          >
            Continue
          </NativeButton>
        </span>
      </div>
    </section>
  );
}

/**
 * Shows the welcome steps on home only, so a draft or the trust page stays clear. The
 * open step lives in the UI store, so adding or trusting a folder elsewhere doesn't
 * end them: they are back when home is.
 */
export function WelcomeHost({ needsProject }: { needsProject: boolean }) {
  const step = useUi((state) => state.welcomeStep);
  if (step !== null) return <WelcomeWizard onClose={() => undefined} />;
  return needsProject ? <NoProjects /> : null;
}
