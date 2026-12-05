import { Check, Copy, RefreshCw } from "lucide-react";
import { useEffect, useState } from "react";
import { api, queryPreferences, scanHistory, updatePreferences } from "./api";
import { toFailure, useAsync } from "../../lib/useAsync";
import type { EngineStatus, PermissionMode, Project } from "../../api/types";
import type { HistorySession } from "../../generated/HistorySession";
import { AgentsNone } from "./AgentsNone";
import { HistoryImportStep } from "./HistoryImportStep";
import { dropFailedImport, hasHistoryImportTask } from "./historyImport";
import { AddProjectPalette } from "../workspace";
import { ACCESS, offeredModes, shownAccess } from "../../product/composer/access";
import { navigate, routeHref } from "../../product/state/route";
import { WELCOME_STEPS } from "../../product/state/welcomeSteps";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { Button } from "../../ui/controls";
import "./onboarding.css";

/**
 * What a person needs to do before an engine can run, in the order they'd do it. `next`
 * is a command to copy. The service sends no install command, and its manual hint is
 * about updating, so a missing engine gets a plain step instead.
 */
export function engineReadiness(engine: EngineStatus): { label: string; tone: "accent" | "warn"; next: string | null; step?: string } {
  if (!engine.installed) return { label: "Not installed", tone: "warn", next: null, step: `Install ${engine.name}, then check again.` };
  if (engine.auth === "logged_out") return { label: "Sign in needed", tone: "warn", next: engine.sign_in_command };
  return { label: "Ready", tone: "accent", next: null };
}

const OVERVIEW = [
  { title: "Connect an agent", text: "Claude Code, Codex or any ACP agent" },
  { title: "Add a project", text: "A folder on this computer, or clone one" },
  { title: "Choose how agents ask", text: "Supervised, Auto-accept edits, Auto or Full access" },
] as const;

function Overview() {
  // Only a confirmed library earns the claim, and the count is the library's own: no count, no notice.
  const ready = useWorkspace((state) => state.managed.data?.configured === true);
  const library = useAsync("welcome-skills", (signal) => api.skills(signal));
  const count = ready ? library.data?.skills.length : undefined;
  return (
    <>
      <ol className="welcome-steps">
        {OVERVIEW.map((step, at) => (
          <li key={step.title} data-first={at === 0 || undefined}>
            <small>Step {at + 1}</small>
            <b>{step.title}</b>
            <span>{step.text}</span>
          </li>
        ))}
      </ol>
      {!count ? null : (
        <p className="welcome-note">
          <Check size={14} aria-hidden />
          Orbyn skills library ready · {count} {count === 1 ? "skill" : "skills"}
        </p>
      )}
    </>
  );
}

function CopyAction({ command, name }: { command: string; name: string }) {
  const [copied, setCopied] = useState(false);
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(command);
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    } catch {
      setCopied(false);
    }
  };
  return (
    <Button small aria-label={copied ? "Copied" : `Copy the ${name} command`} icon={copied ? <Check size={14} aria-hidden /> : <Copy size={14} aria-hidden />} onClick={() => void copy()}>
      {copied ? "Copied" : "Copy"}
    </Button>
  );
}

/** The engine list has been read and not one agent is installed. A failed or pending read is not "none found". */
const noAgentFound = ({ data, loading, error }: { data: EngineStatus[] | null; loading: boolean; error: unknown }) =>
  data !== null && !loading && !error && data.every((engine) => !engine.installed);

function AgentsStep() {
  const loadable = useWorkspace((state) => state.engines);
  const refresh = useWorkspace((state) => state.refreshEngines);
  const known = listedEngines(loadable.data ?? []);
  if (noAgentFound(loadable)) return <AgentsNone engines={known} onCheckAgain={() => void refresh()} />;
  return (
    <>
      {known.length === 0 ? <p role="status" className="welcome-note">Looking for agents…</p> : null}
      <ul className="welcome-agents" aria-label="Agents on this computer">
        {known.map((engine) => {
          const ready = engineReadiness(engine);
          return (
            <li key={engine.id}>
              <span className="welcome-avatar" aria-hidden>
                {engine.name.slice(0, 1).toUpperCase()}
              </span>
              <span className="welcome-agent-name">
                <b>{engine.name}</b>
                <small>{!engine.installed ? "Not installed" : engine.version ? `${engine.version} · installed` : "Installed"}</small>
              </span>
              <code className="welcome-agent-next">{ready.next}</code>
              <span className="welcome-agent-act">
                {ready.label === "Ready" ? (
                  <span className="welcome-ready">
                    <Check size={14} aria-hidden />
                    Ready
                  </span>
                ) : ready.next ? (
                  <CopyAction command={ready.next} name={engine.name} />
                ) : null}
              </span>
            </li>
          );
        })}
        <li>
          <span className="welcome-avatar" aria-hidden>
            A
          </span>
          <span className="welcome-agent-name">
            <b>ACP registry</b>
            <small>Agents that speak ACP</small>
          </span>
          <span className="welcome-agent-next welcome-agent-text">In Settings · Providers</span>
          <span className="welcome-agent-act">
            <a className="btn btn-small" href={routeHref({ name: "settings", section: "providers" })}>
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
  const [saved, setSaved] = useState<PermissionMode>("supervised");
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
function useChosenEngine(): EngineStatus | null {
  const engines = useWorkspace((state) => state.engines.data) ?? [];
  return engines.find((engine) => engine.installed && engine.auth !== "logged_out") ?? null;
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
  { title: "Welcome to Orbyn Engineering", lede: "Agents that work in your projects while you stay in control. Set up in a minute." },
  { title: "Connect an agent", lede: "Pick at least one. You can add more in Settings · Providers." },
  {
    title: "Add a project",
    lede: "A folder on this computer, or clone one. Type a path to add any folder in place; nothing is copied or installed into it. You can add more later from the sidebar.",
  },
  {
    title: "Choose how agents ask",
    lede: "This sets the access mode new threads start in. You can change it for any thread, and later in Settings · Chat.",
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
  const engines = useWorkspace((state) => state.engines.data) ?? [];
  const refresh = useWorkspace((state) => state.refreshEngines);
  const access = useDefaultAccess();
  const engine = useChosenEngine();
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
  const first = step === 0;
  const enginesRead = useWorkspace((state) => state.engines);
  const none = noAgentFound(enginesRead);
  // A read that failed leaves Check again on the step too, whatever list it kept.
  const missing = !none && (enginesRead.error !== null || listedEngines(engines).some((entry) => engineReadiness(entry).label !== "Ready"));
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
  useEffect(() => {
    if (onHistory && !scanned && !hasHistoryImportTask()) void scanAgain();
    // Runs when the step opens; scanAgain only reads state setters and the scan.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [onHistory]);
  if (step === HISTORY_STEP && !scanned && !hasHistoryImportTask()) {
    // Reopened straight at this step: the scan has not been read yet, so say so rather than claim there is nothing.
    return (
      <section className="welcome-wizard" data-step={3} aria-labelledby="welcome-title">
        <Stepper step={3} />
        <h2 id="welcome-title">Bring in your agent history</h2>
        <p role="status" className="welcome-quiet">
          Looking for past sessions…
        </p>
      </section>
    );
  }
  if (step === HISTORY_STEP) {
    return (
      <section className="welcome-wizard" data-step={3} aria-labelledby="welcome-title">
        <Stepper step={3} />
        <HistoryImportStep sessions={toImport} onBack={() => setStep(STEPS.length - 1)} onFinish={finalize} onScanAgain={scanAgain} scanFailed={scanFailed} />
      </section>
    );
  }
  return (
    <section className="welcome-wizard" data-step={step} aria-labelledby="welcome-title">
      {first ? null : <Stepper step={step} />}
      <h2 id="welcome-title">{STEPS[step]?.title}</h2>
      <p className="welcome-lede" aria-live="polite">
        {step === 1 && none ? "Orbyn didn’t find an agent on this computer yet." : STEPS[step]?.lede}
      </p>
      {step === 0 ? (
        <Overview />
      ) : step === 1 ? (
        <AgentsStep />
      ) : step === 2 ? (
        <ProjectsStep added={added} onAdded={(project) => setAdded((list) => (list.some((entry) => entry.id === project.id) ? list : [...list, project]))} />
      ) : (
        <AccessStep choice={choice} onChoose={setPicked} modes={modes} />
      )}
      <div className="welcome-wizard-actions">
        {first ? null : step === 1 ? (
          missing ? (
            <Button small icon={<RefreshCw size={14} aria-hidden />} onClick={() => void refresh()}>
              Check again
            </Button>
          ) : (
            <span />
          )
        ) : (
          <Button small disabled={saving} onClick={() => setStep(step - 1)}>
            Back
          </Button>
        )}
        <span className="welcome-actions-end">
          {first ? <Button small onClick={finish}>Skip for now</Button> : null}
          {step === 1 ? (
            <Button small onClick={() => setStep(0)}>
              Back
            </Button>
          ) : null}
          {step === 2 && added.length === 0 ? (
            <Button small onClick={() => setStep(3)}>
              Skip for now
            </Button>
          ) : null}
          <Button
            small
            tone="primary"
            busy={saving}
            disabled={step === 2 && added.length === 0}
            onClick={() => (last ? void done() : setStep(step + 1))}
          >
            {first ? "Start" : "Continue"}
          </Button>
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
  const welcomeDone = useUi((state) => state.welcomeDone);
  const setWelcomeStep = useUi((state) => state.setWelcomeStep);
  // A new device with nothing to work on opens the steps once.
  useEffect(() => {
    if (needsProject && !welcomeDone && useUi.getState().welcomeStep === null) setWelcomeStep(0);
  }, [needsProject, welcomeDone, setWelcomeStep]);
  return step === null ? null : <WelcomeWizard onClose={() => undefined} />;
}
