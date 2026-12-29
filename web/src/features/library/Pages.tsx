import { Copy, Lock, Pencil, Terminal, Trash2 } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { ApiFailure } from "../../api/client";
import { NativeButton, StatusPill } from "../../ui/native";
import { ConfirmDialog } from "../../ui/Dialog";
import { libraryApi } from "./api";
import { ApplyEnvSetDialog } from "./ApplyEnvSetDialog";
import type { EnvSet, Param, Prompt, RepoEnvSet, RepoPrompt, RepoWorkflow, WorkflowEntry } from "./contract";
import { capped, describeAppliedSets, keychainNote, kindLabel, plain, sourceLabel, workflowReadOnlyState } from "./model";
import { ValueForm } from "./ValueForm";

export const MASK = "••••••••";

function ParamTable({ params }: { params: readonly Param[] }) {
  if (params.length === 0) return <p className="field-hint">No parameters.</p>;
  return (
    <div className="lib-table-wrap">
      <table className="lib-table">
        <thead><tr><th>Name</th><th>Type</th><th>Default</th><th>Required</th></tr></thead>
        <tbody>
          {params.map((param) => (
            <tr key={param.name}>
              <td><code>{plain(param.name, 32)}</code></td>
              <td>{kindLabel(param.kind)}{param.kind === "choice" ? `: ${(param.choices ?? []).map((choice) => plain(choice, 60)).join(", ")}` : ""}</td>
              <td>{param.default ? plain(param.default, 80) : "–"}</td>
              <td>{param.required ? "Yes" : "No"}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

const Source = ({ repo }: { repo: boolean }) => (
  <p className="lib-source">{repo ? <>From this repository’s <code>.orbyn/</code> <StatusPill tone="idle" label="Read-only" /> Orbyn reads it and does not write it.</> : "Only on this computer. Not in the repository."}</p>
);

/** Frame `workflow-detail` & `workflow-readonly`: the command (as text, with `{{name}}` marked), parameter table, env sets and actions. */
export function WorkflowPage({ workflow, repo, sets, hasThread, onUse, onEdit, onDelete, onCopy, onDuplicate, busyCopy, busyDuplicate, readOnly, readOnlyReason }: {
  workflow: WorkflowEntry | RepoWorkflow;
  repo: boolean;
  sets: readonly EnvSet[];
  hasThread: boolean;
  onUse(mode: "run" | "terminal" | "composer" | "copy"): void;
  onEdit(): void;
  onDelete(): void;
  onCopy(): void;
  onDuplicate?: () => void;
  busyCopy: boolean;
  busyDuplicate?: boolean;
  readOnly?: boolean;
  readOnlyReason?: string;
}) {
  const shown = capped(workflow.command, 4200);
  // A saved workflow lists sets by id; a repository entry names them (`env_set_names`).
  const isPersonal = "env_set_ids" in workflow;
  const attached = isPersonal ? workflow.env_set_ids.map((id) => sets.find((set) => set.id === id)?.name ?? "a set that is gone") : workflow.env_set_names;
  const resolvedSets = isPersonal
    ? describeAppliedSets(sets, workflow.env_set_ids).sets
    : workflow.env_set_names.flatMap((name) => {
        const match = sets.find((set) => set.name.trim().toLowerCase() === name.trim().toLowerCase());
        return match ? [match] : [];
      });
  const from = "source" in workflow ? sourceLabel(workflow.source) : null;
  const detected = workflowReadOnlyState(workflow, repo);
  const locked = !repo && (readOnly ?? detected.readOnly);
  const lockReason = readOnlyReason ?? detected.reason ?? "This workflow is read-only. Duplicate to Personal to edit it.";
  return (
    <div className="lib-page">
      <h3 className="lib-h">{plain(workflow.name, 60)}{from ? <StatusPill tone="idle" label={from} /> : null}{locked ? <StatusPill tone="idle" label="Read-only" /> : null}</h3>
      {locked ? (
        <div className="lib-readonly-note" role="note">
          <Lock size={14} strokeWidth={1.5} aria-hidden />
          <span>{lockReason}</span>
        </div>
      ) : null}
      {workflow.description ? <p className="field-hint">{plain(workflow.description, 200)}</p> : null}
      <div className="field"><span className="lib-label">Command</span><pre className="lib-pre" data-testid="command">{shown.text}{shown.cut ? "…" : ""}</pre></div>
      <div className="field"><span className="lib-label">Parameters</span><ParamTable params={workflow.params} /></div>
      {attached.length > 0 ? (
        <div className="field">
          <p className="field-hint">Environment: {attached.map((name) => plain(name, 40)).join(", ")}. Applied by the run; values are masked in the output when they match exactly.</p>
          {resolvedSets.some((set) => set.keys.length > 0) ? (
            <ul className="lib-env-preview" aria-label="Applied environment sets">
              {resolvedSets.map((set) => (
                <li key={set.id}>
                  <strong>{plain(set.name, 40)}</strong>
                  {set.keys.length > 0 ? (
                    <span>: {set.keys.map((key) => `${plain(key.name, 60)}${set.status === "stored" && key.present ? "" : " (not set)"}`).join(", ")}</span>
                  ) : null}
                </li>
              ))}
            </ul>
          ) : null}
        </div>
      ) : null}
      <Source repo={repo} />
      {"needs_ack" in workflow && workflow.needs_ack ? <p className="field-hint" role="note">This command came from outside this device. Its next run asks you to confirm first.</p> : null}
      <div className="lib-actions">
        {repo ? <NativeButton variant="primary" busy={busyCopy} onClick={onCopy}>Copy to Personal</NativeButton> : (
          <>
            <NativeButton variant="primary" disabled={!hasThread} title={hasThread ? undefined : "Open a thread to run it in its checkout."} onClick={() => onUse("run")}>Run…</NativeButton>
            <NativeButton variant="secondary" disabled={!hasThread} onClick={() => onUse("terminal")}>Insert into the terminal line</NativeButton>
            <NativeButton variant="secondary" onClick={() => onUse("composer")}>Insert into the composer</NativeButton>
            <NativeButton variant="secondary" icon={<Copy size={14} strokeWidth={1.5} aria-hidden />} onClick={() => onUse("copy")}>Copy the command</NativeButton>
            {locked && onDuplicate ? <NativeButton variant="secondary" busy={busyDuplicate} onClick={onDuplicate}>Duplicate to edit</NativeButton> : null}
            <NativeButton variant="ghost" icon={<Pencil size={14} strokeWidth={1.5} aria-hidden />} disabled={locked} title={locked ? lockReason : undefined} onClick={locked ? undefined : onEdit}>Edit</NativeButton>
            <NativeButton variant="ghost" icon={<Trash2 size={14} strokeWidth={1.5} aria-hidden />} disabled={locked} title={locked ? lockReason : undefined} onClick={locked ? undefined : onDelete}>Delete</NativeButton>
          </>
        )}
      </div>
      {repo ? <p className="field-hint">Run needs a copy in Personal first: a run starts a library item, not a file.</p> : null}
    </div>
  );
}

/** Frame `workflow-prompt`: text is not run; its main action is Insert into the composer. */
export function PromptPage({ prompt, repo, onUse, onEdit, onDelete, onCopy, busyCopy }: {
  prompt: Prompt | RepoPrompt;
  repo: boolean;
  onUse(mode: "composer" | "copy"): void;
  onEdit(): void;
  onDelete(): void;
  onCopy(): void;
  busyCopy: boolean;
}) {
  const shown = capped(prompt.body, 33_000);
  const from = "source" in prompt ? sourceLabel(prompt.source) : null;
  return (
    <div className="lib-page">
      <h3 className="lib-h">{plain(prompt.name, 60)}{from ? <StatusPill tone="idle" label={from} /> : null}</h3>
      {prompt.description ? <p className="field-hint">{plain(prompt.description, 200)}</p> : null}
      <div className="field"><span className="lib-label">Prompt</span><pre className="lib-pre lib-prose" data-testid="body">{shown.text}{shown.cut ? "…" : ""}</pre></div>
      <div className="field"><span className="lib-label">Parameters</span><ParamTable params={prompt.params} /></div>
      <p className="field-hint">A prompt is plain text sent to the engine, not run as a command.</p>
      <Source repo={repo} />
      <div className="lib-actions">
        {repo ? <NativeButton variant="primary" busy={busyCopy} onClick={onCopy}>Copy to Personal</NativeButton> : (
          <>
            <NativeButton variant="primary" onClick={() => onUse("composer")}>Insert into the composer</NativeButton>
            <NativeButton variant="secondary" icon={<Copy size={14} strokeWidth={1.5} aria-hidden />} onClick={() => onUse("copy")}>Copy the text</NativeButton>
            <NativeButton variant="ghost" icon={<Pencil size={14} strokeWidth={1.5} aria-hidden />} onClick={onEdit}>Edit</NativeButton>
            <NativeButton variant="ghost" icon={<Trash2 size={14} strokeWidth={1.5} aria-hidden />} onClick={onDelete}>Delete</NativeButton>
          </>
        )}
      </div>
    </div>
  );
}

/**
 * Frame `workflow-env`: the variables of a set, each saying whether a value is kept on this computer. A value is never shown, not even
 * masked to its length: `present` draws the same fixed mask. Add value opens the one-field form of `ValueForm`; Remove value deletes
 * the keychain item and keeps the name. Not drawn (the contract has no route): plain values from the repo, Apply to a terminal. Reveal here is rejected: a keychain secret is never shown again.
 */
export function EnvSetPage({ set, repo, threadId, hasThread, onChanged, onEdit, onDelete, onCopy, busyCopy }: {
  set: EnvSet | RepoEnvSet;
  repo: boolean;
  threadId?: string;
  hasThread?: boolean;
  onChanged(): void;
  onEdit(): void;
  onDelete(): void;
  onCopy(): void;
  busyCopy: boolean;
}) {
  const [adding, setAdding] = useState<string | null>(null);
  const [removing, setRemoving] = useState<string | null>(null);
  const [applying, setApplying] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  // The service’s own words when a value save answered `keychain_unavailable`: a Planned state, not an error.
  const [plannedNote, setPlannedNote] = useState<string | null>(null);
  const pending = useRef(false);
  const headingRef = useRef<HTMLHeadingElement>(null);
  const editorFormRef = useRef<HTMLFormElement>(null);
  const openerRefs = useRef<Map<string, HTMLButtonElement>>(new Map());
  const restoreFocusTarget = useRef<{ setId: string; key: string } | null>(null);
  const stored = "status" in set;
  const setIdentity = stored ? set.id : `repo:${set.name}`;
  const lastSetIdentity = useRef(setIdentity);
  const names = stored ? set.keys.map((key) => ({ name: key.name, present: key.present })) : set.keys.map((name) => ({ name, present: false }));
  const note = stored ? keychainNote(set) : null;
  const hasSavedValues = stored && set.status === "stored" && names.some((key) => key.present);
  const canOpenApply = Boolean(threadId && (hasThread ?? true) && hasSavedValues);
  const applyReason = !hasSavedValues
    ? (stored && set.status === "planned" ? "Values are not stored on this computer yet." : "Add at least one value before applying to a terminal.")
    : !(hasThread ?? true)
      ? "Open a thread to apply this environment set to a terminal."
      : undefined;

  useEffect(() => {
    if (lastSetIdentity.current === setIdentity) return;
    lastSetIdentity.current = setIdentity;
    restoreFocusTarget.current = null;
    setAdding(null);
  }, [setIdentity]);

  useEffect(() => {
    if (adding !== null) return;
    const target = restoreFocusTarget.current;
    if (target === null) return;
    restoreFocusTarget.current = null;
    if (!stored || target.setId !== set.id) return;
    const exact = openerRefs.current.get(target.key);
    if (exact && !exact.disabled) {
      exact.focus();
      return;
    }
    const nextOpener = Array.from(openerRefs.current.values()).find((button) => !button.disabled);
    if (nextOpener) {
      nextOpener.focus();
      return;
    }
    headingRef.current?.focus();
  }, [adding, stored, set]);

  const closeEditor = (key: string) => {
    const active = document.activeElement;
    const editorOwnsFocus =
      active === null ||
      active === document.body ||
      (editorFormRef.current !== null && editorFormRef.current.contains(active));
    restoreFocusTarget.current = editorOwnsFocus && stored ? { setId: set.id, key } : null;
    setAdding(null);
  };

  const remove = async (key: string) => {
    if (pending.current || !stored) return;
    pending.current = true;
    setRemoving(key);
    setProblem(null);
    try {
      await libraryApi().removeKey(set.id, key);
      onChanged();
    } catch (error) {
      if (error instanceof ApiFailure && error.code === "keychain_blocked") {
        setProblem("The keychain is locked or the prompt was cancelled. Unlock it, then try again.");
      } else if (error instanceof ApiFailure && error.code === "keychain_access_denied") {
        setProblem("macOS refused this build access to the saved value. Allow Orbyn in Keychain Access, then try again.");
      } else {
        setProblem("Couldn’t remove the value. Try again.");
      }
    } finally {
      pending.current = false;
      setRemoving(null);
    }
  };

  return (
    <div className="lib-page">
      <h3 ref={headingRef} tabIndex={-1} className="lib-h">{plain(set.name, 60)}{stored && set.status === "planned" ? <StatusPill tone="idle" label="Names only" /> : null}</h3>
      {set.description ? <p className="field-hint">{plain(set.description, 200)}</p> : null}
      <div className="field">
        <span className="lib-label">Variables · {names.length}</span>
        <ul className="lib-keys" aria-label="Variables">
          {names.map((key) => {
            const keyLabel = plain(key.name, 128);
            return (
            <li key={key.name} className="lib-key">
              <code>{keyLabel}</code>
              {repo ? <span className="field-hint">Name only</span> : key.present ? <span className="lib-masked" aria-label="A value is set">{MASK}</span> : <span className="field-hint">No value on this computer</span>}
              {!repo && stored && set.status === "stored" ? (
                <span className="lib-key-actions">
                  <NativeButton
                    ref={(element) => {
                      if (element) openerRefs.current.set(key.name, element);
                      else openerRefs.current.delete(key.name);
                    }}
                    size="sm"
                    variant="ghost"
                    disabled={adding !== null || removing !== null}
                    aria-label={`${key.present ? "Replace value" : "Add value"} for ${keyLabel}`}
                    onClick={() => setAdding(key.name)}
                  >
                    {key.present ? "Replace value" : "Add value"}
                  </NativeButton>
                  {key.present ? (
                    <NativeButton
                      size="sm"
                      variant="ghost"
                      busy={removing === key.name}
                      disabled={adding !== null || removing !== null}
                      aria-label={`Remove value for ${keyLabel}`}
                      onClick={() => void remove(key.name)}
                    >
                      Remove value
                    </NativeButton>
                  ) : null}
                </span>
              ) : null}
            </li>
            );
          })}
        </ul>
        {adding !== null && stored ? (
          <ValueForm
            key={adding}
            formRef={editorFormRef}
            setId={set.id}
            keyName={adding}
            replacing={names.find((key) => key.name === adding)?.present ?? false}
            onDone={() => { closeEditor(adding); onChanged(); }}
            onPlanned={(message) => { closeEditor(adding); setPlannedNote(message); onChanged(); }}
            onCancel={() => closeEditor(adding)}
          />
        ) : null}
        {problem ? <p className="field-error" role="alert">{problem}</p> : null}
      </div>
      {note ? <p className="field-hint" role="note">{note}</p> : plannedNote ? <p className="field-hint" role="note">{plannedNote}</p> : null}
      <p className="field-hint">Secret values stay on this computer, never shown again, and are masked in workflow output when matched.</p>
      <Source repo={repo} />
      <div className="lib-actions">
        {repo ? <NativeButton variant="primary" busy={busyCopy} onClick={onCopy}>Copy to Personal</NativeButton> : (
          <>
            {stored && set.status === "stored" && threadId ? (
              <NativeButton variant="primary" icon={<Terminal size={14} strokeWidth={1.5} aria-hidden />} disabled={!canOpenApply} title={applyReason} onClick={() => setApplying(true)}>Apply to a terminal…</NativeButton>
            ) : null}
            <NativeButton variant="ghost" icon={<Pencil size={14} strokeWidth={1.5} aria-hidden />} onClick={onEdit}>Edit names</NativeButton>
            <NativeButton variant="ghost" icon={<Trash2 size={14} strokeWidth={1.5} aria-hidden />} onClick={onDelete}>Delete</NativeButton>
          </>
        )}
      </div>
      {applying && stored && threadId ? <ApplyEnvSetDialog set={set} threadId={threadId} onClose={() => setApplying(false)} /> : null}
    </div>
  );
}

/** One confirm for a delete. A set also removes its keychain items; a failed removal leaves the set as it was. */
export function DeleteItem({ kind, id, name, onDone, onClose }: { kind: "workflow" | "prompt" | "env_set"; id: string; name: string; onDone(): void; onClose(): void }) {
  const pending = useRef(false);
  return (
    <ConfirmDialog
      title={`Delete ${plain(name, 40)}?`}
      confirmLabel="Delete"
      tone="danger"
      cancelFocus
      keepOpen
      onClose={onClose}
      onConfirm={async () => {
        if (pending.current) return;
        pending.current = true;
        try {
          const api = libraryApi();
          if (kind === "workflow") await api.deleteWorkflow(id); else if (kind === "prompt") await api.deletePrompt(id); else await api.deleteEnvSet(id);
          onDone();
        } catch (error) {
          if (error instanceof ApiFailure && error.code === "keychain_failed") throw new ApiFailure("keychain_failed", "The saved values could not all be removed, so nothing was deleted. Try again.", 502);
          throw error;
        } finally {
          pending.current = false;
        }
      }}
    >
      <p>{kind === "env_set" ? "Removes the set and its local values. " : ""}Can’t be undone.</p>
    </ConfirmDialog>
  );
}
