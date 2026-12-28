import { AlertCircle, Check, ChevronDown, ChevronRight, CircleDashed, Loader2, X } from "lucide-react";
import { useEffect, useId, useLayoutEffect, useRef, useState, type ComponentType } from "react";
import type { UpdateStatus } from "../../../api/types";
import {
  appHasUpdate,
  engineHasUpdate,
  useWorkspace,
  type UpdateRun,
  type UpdateRunStep,
} from "../../../product/state/workspace";
import { NativeButton } from "../../../ui/native";
import { IconButton } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { Logo, LogoTile } from "../../../product/ui/Logo";

let loadedMarkdown: ComponentType<{ text: string }> | null = null;
const preloadMarkdown = () => import("../../content").then((module) => {
  loadedMarkdown = module.Markdown;
  return module.Markdown;
}).catch(() => null);

const short = (value: string | null) =>
  value && /^[0-9a-f]{12,}$/.test(value) ? value.slice(0, 8) : (value ?? "Unknown");

/** Sources with a newer version. A configured app release counts only where the service can install it. */
function availableSources(status: UpdateStatus) {
  return {
    app: appHasUpdate(status) && status.app.can_apply ? 1 : 0,
    library: status.library.behind > 0 ? 1 : 0,
    engines: status.engines.filter(engineHasUpdate).length,
  };
}

/** The server's reason nothing can run now. A server's manual note isn't one. */
export function updateBlock(status: UpdateStatus): string | null {
  const reasons = [
    ...status.engines.filter(engineHasUpdate).map((engine) => engine.blocked_reason),
    status.library.behind > 0 ? status.library.blocked_reason : null,
    status.app.mode === "desktop" && appHasUpdate(status) ? status.app.blocked_reason : null,
  ];
  return reasons.find((reason) => reason !== null) ?? null;
}

function Versions({ current, latest }: { current: string | null; latest: string | null }) {
  return (
    <span className="update-versions">
      {short(current)} → {short(latest)}
    </span>
  );
}

function Steps({ steps }: { steps: UpdateRunStep[] }) {
  return (
    <ol className="update-steps" aria-label="Update progress">
      {steps.map((step) => (
        <li key={step.target} data-state={step.state}>
          {step.state === "done" ? (
            <Check size={16} aria-hidden />
          ) : step.state === "failed" ? (
            <AlertCircle size={16} aria-hidden />
          ) : step.state === "running" ? (
            <Loader2 size={16} className="spin" aria-hidden />
          ) : (
            <CircleDashed size={16} aria-hidden />
          )}
          <div>
            {step.label}
            <span className="sr-only"> ({step.state})</span>
            {step.error ? <p className="field-error">{step.error}</p> : null}
          </div>
        </li>
      ))}
    </ol>
  );
}

/** "What's new" for a row that has an update; the notes are shown only where the service sends them. */
function WhatsNew({ id, open, onToggle }: { id: string; open: boolean; onToggle(): void }) {
  const Chevron = open ? ChevronDown : ChevronRight;
  return (
    <button type="button" className="update-whatsnew" aria-expanded={open} aria-controls={id} onClick={onToggle}>
      <Chevron size={12} aria-hidden />
      What’s new
    </button>
  );
}

const failedStep = (run: UpdateRun | null) => run?.steps.find((step) => step.state === "failed") ?? null;

export function UpdateEverythingDialog({ onClose }: { onClose(): void }) {
  const status = useWorkspace((state) => state.updates.data);
  const run = useWorkspace((state) => state.updateRun);
  const engineList = useWorkspace((state) => state.engines.data);
  const runAllUpdates = useWorkspace((state) => state.runAllUpdates);
  const [expanded, setExpanded] = useState<string | null>(null);
  const [MarkdownSync, setMarkdownSync] = useState<ComponentType<{ text: string }> | null>(() => loadedMarkdown);
  const notesId = useId();
  useEffect(() => {
    if (MarkdownSync) return;
    let live = true;
    void preloadMarkdown().then((component) => { if (live && component) setMarkdownSync(() => component); });
    return () => { live = false; };
  }, [MarkdownSync]);

  if (!status) return null;
  const applying = run?.running === true;
  const failed = failedStep(run);
  const blocked = updateBlock(status);
  const locked = blocked !== null || applying;
  const sources = availableSources(status);
  const count = sources.app + sources.library + sources.engines;
  const engines = status.engines.filter(engineHasUpdate);
  const appAvailable = appHasUpdate(status);

  const incoming = status.library.behind > 0 ? status.library.incoming : [];
  const appNotes = appAvailable ? (status.app.notes?.trim() ?? "") : "";
  const hasNotes = (key: string) => (key === "app" ? appNotes !== "" : key === "library" ? incoming.length > 0 : false);

  const rows: { key: string; name: string; current: string | null; latest: string | null; kind: string }[] = [
    ...(appAvailable
      ? [{ key: "app", name: "Orbyn Engineering", current: status.app.current, latest: status.app.latest, kind: "Restarts the app" }]
      : []),
    ...engines.map((engine) => ({
      key: engine.id,
      name: engineList?.find((e) => e.id === engine.id)?.name ?? engine.id,
      current: engine.current,
      latest: engine.latest,
      kind: "CLI",
    })),
    // The row is always there once the library has a version: the change, or that it is current.
    ...(status.library.current
      ? [
          {
            key: "library",
            name: "Skills library",
            current: status.library.current,
            latest: status.library.behind > 0 ? status.library.latest : null,
            kind: "Library",
          },
        ]
      : []),
  ];

  return (
    <Dialog
      title="Update everything"
      onClose={onClose}
      className="update-dialog"
      footer={
        <>
          <NativeButton onClick={onClose}>Not now</NativeButton>
          <NativeButton
            variant="primary"
            busy={applying}
            disabled={locked || (count === 0 && !failed)}
            onClick={() => void runAllUpdates()}
          >
            {failed ? "Retry" : "Update everything"}
          </NativeButton>
        </>
      }
    >
      <p className="update-intro">
        {sources.app ? "Save Code files before the app restarts. Unsaved edits pause installation." : "Updates install one at a time. Running agents use the updated CLI on their next turn."}
      </p>
      {blocked ? <p className="update-reason">{blocked}</p> : null}
      {run ? <Steps steps={run.steps} /> : null}
      {run?.error ? (
        <p className="field-error" role="alert">
          {run.error}
        </p>
      ) : null}
      {rows.length > 0 ? (
        <div className="update-table" role="list">
          {rows.map((row) => (
            <div key={row.key} role="listitem" className="update-row">
              <div className="update-item">
                <span className="update-who">
                  {/* The design draws the tile on the app row only; the CLI and library rows have none. */}
                  {row.key === "app" ? <LogoTile size={28} /> : null}
                  <span>
                    <b className="update-name">{row.name}</b>
                    <br />
                    {row.latest === null && row.key === "library" ? (
                      <span className="update-versions">{short(row.current)} · Up to date</span>
                    ) : (
                      <Versions current={row.current} latest={row.latest} />
                    )}
                    {hasNotes(row.key) ? (
                      <>
                        <br />
                        <WhatsNew
                          id={`${notesId}-${row.key}`}
                          open={expanded === row.key}
                          onToggle={() => setExpanded(expanded === row.key ? null : row.key)}
                        />
                      </>
                    ) : null}
                  </span>
                </span>
                <span className="update-kind">{row.kind}</span>
              </div>
              {expanded === row.key && hasNotes(row.key) ? (
                <div id={`${notesId}-${row.key}`} className="update-notes">
                  {row.key === "library" ? (
                    <>
                      <b>
                        {incoming.length} new {incoming.length === 1 ? "change" : "changes"}
                      </b>
                      <ul>
                        {incoming.map((commit) => (
                          <li key={commit.sha}>
                            <span className="mono">{commit.sha.slice(0, 7)}</span> {commit.subject}
                          </li>
                        ))}
                      </ul>
                    </>
                  ) : MarkdownSync ? (
                    <MarkdownSync text={appNotes} />
                  ) : null}
                </div>
              ) : null}
            </div>
          ))}
        </div>
      ) : null}
      {status.app.mode === "server" && appAvailable && status.app.blocked_reason ? (
        <p className="update-reason">{status.app.blocked_reason}</p>
      ) : null}
      {count === 0 && !run && !appAvailable ? <p>Everything is up to date.</p> : null}
    </Dialog>
  );
}

const FOCUSABLE_SIBLING = 'button:not(:disabled), a[href], input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex="-1"])';

function adjacentFocusable(node: HTMLElement | null): HTMLElement | null {
  if (!node?.parentElement) return null;
  const pick = (el: Element | null): HTMLElement | null => {
    if (!(el instanceof HTMLElement)) return null;
    return el.matches(FOCUSABLE_SIBLING) ? el : el.querySelector<HTMLElement>(FOCUSABLE_SIBLING);
  };
  for (let cur = node.nextElementSibling; cur; cur = cur.nextElementSibling) {
    const found = pick(cur);
    if (found) return found;
  }
  for (let cur = node.previousElementSibling; cur; cur = cur.previousElementSibling) {
    const found = pick(cur);
    if (found) return found;
  }
  return null;
}

/** Appears only when there's something to do, and carries progress and failure. */
export function UpdatePill() {
  const status = useWorkspace((state) => state.updates.data);
  const run = useWorkspace((state) => state.updateRun);
  const dismissUpdateRun = useWorkspace((state) => state.dismissUpdateRun);
  const [open, setOpen] = useState(false);
  const failedRowRef = useRef<HTMLDivElement>(null);
  const pillRef = useRef<HTMLButtonElement>(null);
  const pendingDismissFocusRef = useRef<{ fallback: HTMLElement | null } | null>(null);
  const failed = failedStep(run) !== null || Boolean(run?.error);

  useLayoutEffect(() => {
    if (failed || !pendingDismissFocusRef.current) return;
    const { fallback } = pendingDismissFocusRef.current;
    pendingDismissFocusRef.current = null;
    const active = document.activeElement;
    if (active && active !== document.body && active !== document.documentElement) return;
    const target = pillRef.current ?? (fallback?.isConnected ? fallback : null);
    target?.focus({ preventScroll: true });
  }, [failed, status, run]);

  if (!status) return null;
  const { app, library, engines } = availableSources(status);
  const sources = [
    app ? { label: "App 1", spoken: "1 app" } : null,
    engines ? { label: `Engines ${engines}`, spoken: `${engines} ${engines === 1 ? "engine" : "engines"}` } : null,
    library ? { label: "Library 1", spoken: "1 Skills library" } : null,
  ].filter((source) => source !== null);
  // An app update this build cannot apply here (a server, or runs still active) has no count; the dialog keeps its reason.
  const manualOnly = appHasUpdate(status) && !app;
  if (!sources.length && !manualOnly && !run?.running && !failed) return null;

  const label = sources.length ? sources.map((source) => source.label).join(" · ") : "App update";
  const total = app + engines + library;
  const spoken = sources.length ? `Updates available: ${sources.map((source) => source.spoken).join(", ")}` : label;

  const steps = run?.steps ?? [];
  const done = steps.filter((step) => step.state === "done").length;
  const dismissFailure = () => {
    const active = document.activeElement;
    const hadFocus = !active || active === document.body || active === document.documentElement || Boolean(failedRowRef.current?.contains(active));
    if (hadFocus && !run?.running) pendingDismissFocusRef.current = { fallback: adjacentFocusable(failedRowRef.current) };
    dismissUpdateRun();
    setOpen(false);
  };
  return (
    <>
      {failed ? (
        <div ref={failedRowRef} className="update-pill-failed">
          <button type="button" className="nav-row" data-failed aria-label="Update failed" title="Update failed — open Update everything" onClick={() => setOpen(true)}>
            <AlertCircle size={14} aria-hidden />
            <span className="nav-row-label">Update failed</span>
          </button>
          <IconButton label="Dismiss update failure" onClick={dismissFailure}>
            <X size={14} aria-hidden />
          </IconButton>
        </div>
      ) : run?.running ? (
        <button ref={pillRef} type="button" className="nav-row" data-running aria-label={`Updating ${done + 1}/${steps.length}`} title={`Updating ${done + 1}/${steps.length}`} onClick={() => setOpen(true)}>
          <Loader2 size={14} className="spin" aria-hidden />
          <span className="nav-row-label">Updating {done + 1}/{steps.length}</span>
        </button>
      ) : (
        <button ref={pillRef} type="button" className="nav-row" aria-label={spoken} title={`Update everything — ${label}`} onClick={() => setOpen(true)}>
          <Logo size={16} />
          <span className="nav-row-label">{total ? "Updates" : label}</span>
          {total ? <span className="nav-count" aria-hidden>{total}</span> : null}
        </button>
      )}
      {open ? <UpdateEverythingDialog onClose={() => setOpen(false)} /> : null}
    </>
  );
}
