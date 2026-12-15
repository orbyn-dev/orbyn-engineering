import { ActionLeaveGuard } from "./actions/ActionLeaveGuard";
import { deferNavigation } from "../../../product/state/navigationGuard";
import { Plus } from "lucide-react";
import { useId, useLayoutEffect, useRef, useState } from "react";
import type { ProjectScript } from "../../../generated/ProjectScript";
import type { PreferenceEdit } from "../../../generated/PreferenceEdit";
import { ACTION_ICONS, ProjectActionIcon } from "../../../product/ui/ProjectActionIcon";
import { NativeButton, ToggleSwitch } from "../../../ui/native";
import { formatShortcut } from "../../../product/shell/shortcuts";
import { actionCommand } from "../../../product/composer/actionCommand";
import { readKeybindings } from "../api";
import { useAsync } from "../../../lib/useAsync";
import { ConfirmDialog, Dialog } from "../../../ui/Dialog";
import type { PreferenceControl, PreferenceSaveResult } from "../rows/preferenceTypes";
import { useActionKeybinding } from "./actionKeybinding";
import { toFailure } from "../../../lib/useAsync";
import { ApiFailure } from "../api";

function actionsFrom(value: unknown): ProjectScript[] {
  if (!Array.isArray(value)) return [];
  return value.flatMap((entry: unknown) => {
    if (!entry || typeof entry !== "object" || !("name" in entry) || !("command" in entry)
      || typeof entry.name !== "string" || typeof entry.command !== "string") return [];
    const fields = entry as Record<string, unknown>;
    return [{ ...fields, name: entry.name, command: entry.command,
      id: typeof fields.id === "string" ? fields.id : null,
      icon: typeof fields.icon === "string" ? fields.icon : null,
      run_on_worktree_create: fields.run_on_worktree_create === true,
      async: fields.async !== false, run_on_settle: fields.run_on_settle === true,
      preview_url: typeof fields.preview_url === "string" ? fields.preview_url : null,
      auto_open_preview: fields.auto_open_preview === true }];
  });
}

const empty = (): ProjectScript => ({ id: null, name: "", command: "", icon: "play", run_on_worktree_create: false,
  async: true, run_on_settle: false, preview_url: null, auto_open_preview: false });

/** The list stays with the scope that supplied its revision and mutation owner. */
export function ProjectActions({ value, control }: { value: unknown; control: PreferenceControl }) {
  const [editing, setEditing] = useState<{ original: string | null; draft: ProjectScript } | null>(null);
  const root = useRef<HTMLDivElement>(null);
  const opener = useRef<HTMLButtonElement>(null);
  const restoreFocus = useRef(false);
  useLayoutEffect(() => {
    if (!restoreFocus.current || editing || control.disabled) return;
    restoreFocus.current = false;
    // A rename replaces the edit button; Add action remains a useful return target.
    const target = opener.current?.isConnected ? opener.current : root.current?.querySelector("button");
    target?.focus();
  }, [editing, control.disabled]);
  const actions = actionsFrom(value);
  const keys = useAsync("action-keybindings", (signal) => readKeybindings(signal), { keep: true });
  const shortcut = (id: string | null) => id === null ? undefined
    : [...(keys.data?.rules ?? [])].reverse().find((rule) => !rule.remove && rule.command === actionCommand(id))?.key;
  return <div ref={root} className="project-actions">
    <div className="set-bh"><b>Actions</b><span>
      <NativeButton size="sm" icon={<Plus size={13} strokeWidth={1.5} aria-hidden />} disabled={control.disabled}
        onClick={(event) => { opener.current = event.currentTarget; setEditing({ original: null, draft: empty() }); }}>Add action</NativeButton>
    </span></div>
    {!control.mixed && (actions.length === 0 ? <p className="field-hint">No actions configured.</p> :
      <div className="set-tbl" role="table" aria-label="Actions">{actions.map((action) => {
        const key = shortcut(action.id);
        return <div key={action.name} role="row" className="set-tr" style={{ gridTemplateColumns: "28px minmax(0, 1fr) minmax(0, 1.2fr) auto" }}>
          <span role="cell"><ProjectActionIcon icon={action.icon} /></span>
          <span role="cell"><button type="button" className="set-link" aria-label={`Edit ${action.name}`} disabled={control.disabled}
            onClick={(event) => { opener.current = event.currentTarget; setEditing({ original: action.name, draft: { ...action } }); }}>{action.name}</button></span>
          <span role="cell"><span className="mono">{action.command}</span></span>
          <span role="cell">{key ? <span className="kc">{formatShortcut(key).replace(/\+/g, "")}</span> : <span className="t3">—</span>}</span>
        </div>;
      })}</div>)}
    {editing && <ActionDialog key={editing.original ?? "new"} initial={editing.draft} original={editing.original}
      disabled={control.disabled} commit={control.commit} onClose={() => { restoreFocus.current = true; setEditing(null); }} />}
  </div>;
}

function ActionDialog({ initial, original, disabled, commit, onClose }: {
  initial: ProjectScript; original: string | null; disabled: boolean;
  commit(edit: PreferenceEdit): Promise<PreferenceSaveResult>; onClose(): void;
}) {
  const id = useId();
  const [draft, setDraft] = useState(initial);
  const [savedDraft, setSavedDraft] = useState(initial);
  const [storedName, setStoredName] = useState(original);
  const binding = useActionKeybinding(initial.id);
  const [busy, setBusy] = useState(false);
  const pending = useRef(false);
  const [error, setError] = useState<string | null>(null);
  const [deleting, setDeleting] = useState(false);
  const picker = useRef<HTMLDetailsElement>(null);
  const nameInput = useRef<HTMLInputElement>(null);
  // Focus after the child Dialog enters the top layer; earlier focus is inert.
  useLayoutEffect(() => { nameInput.current?.focus(); }, []);
  const change = <K extends keyof ProjectScript>(key: K, value: ProjectScript[K]) => setDraft((current) => ({ ...current, [key]: value }));
  const write = async (edit: PreferenceEdit) => {
    if (pending.current || disabled) return;
    pending.current = true;
    setBusy(true); setError(null);
    let actionSaved = false;
    try {
      const result = await commit(edit);
      if (!result.saved) {
        if (result.error) { setError(result.error); throw new ApiFailure("action_save_failed", result.error, 0); }
        return;
      }
      if (edit.op === "remove_project_script") { onClose(); return; }
      if (edit.op !== "add_project_script" && edit.op !== "update_project_script") return;
      actionSaved = true;
      setStoredName(edit.script.name);
      const value = result.row?.mixed ? result.row.members[0]?.view.value : result.row?.value;
      const saved = actionsFrom(value).find((action) => action.name === edit.script.name);
      if (!saved?.id) throw new Error("The saved action identity is unavailable.");
      setDraft(saved);
      setSavedDraft(saved);
      await binding.save(saved.id);
      onClose();
    } catch (failure) {
      // A shortcut-file failure must leave an already-created action in edit mode.
      if (actionSaved) setError(`Action saved. ${toFailure(failure).message}`);
      throw failure;
    } finally { pending.current = false; setBusy(false); }
  };
  const submit = (event: React.FormEvent) => {
    event.preventDefault();
    const script = { ...draft, name: draft.name.trim(), command: draft.command.trim(),
      preview_url: draft.preview_url?.trim() || null,
      auto_open_preview: Boolean(draft.preview_url?.trim()) && draft.auto_open_preview,
      async: !draft.run_on_worktree_create || draft.async };
    const edit: PreferenceEdit = storedName === null ? { op: "add_project_script", script }
      : { op: "update_project_script", name: storedName, script };
    // The form owns the visible save error; deletion has its confirmation owner.
    void write(edit).catch(() => undefined);
  };
  const dirty = draft !== savedDraft && JSON.stringify(draft) !== JSON.stringify(savedDraft) || binding.dirty;
  const close = () => {
    if (!dirty || !deferNavigation(() => undefined)) onClose();
  };
  return <>
    <Dialog title={storedName === null ? "Add Action" : "Edit Action"} busy={busy} onClose={close} footer={<>
      {storedName !== null && <NativeButton variant="danger" disabled={busy || disabled} onClick={() => setDeleting(true)}>Delete</NativeButton>}
      <NativeButton disabled={busy} onClick={close}>Cancel</NativeButton>
      <NativeButton type="submit" form={id} variant="primary" busy={busy} disabled={disabled || (!binding.ready && !binding.error) || !draft.name.trim() || !draft.command.trim()}>
        {storedName === null ? "Save action" : "Save changes"}</NativeButton>
    </>}>
      <form id={id} onSubmit={submit}>
        <fieldset className="form" disabled={busy || disabled}>
          <div className="field"><label htmlFor={`${id}-name`}>Name</label>
            <div className="project-action-name">
              <details ref={picker} className="project-action-icons" onKeyDown={(event) => {
                if (busy || disabled) { event.preventDefault(); return; }
                if (event.key === "Escape" && picker.current?.open) { event.preventDefault(); event.stopPropagation(); picker.current.open = false; }
              }}><summary aria-label="Choose icon" aria-disabled={busy || disabled} onClick={(event) => { if (busy || disabled) event.preventDefault(); }}><ProjectActionIcon icon={draft.icon} /></summary>
                <div role="group" aria-label="Action icons">{ACTION_ICONS.map((icon) => <button key={icon.value} type="button"
                  aria-label={icon.label} aria-pressed={draft.icon === icon.value} onClick={() => {
                    change("icon", icon.value); if (picker.current) { picker.current.open = false; picker.current.querySelector("summary")?.focus(); }
                  }}><ProjectActionIcon icon={icon.value} /><span>{icon.label}</span></button>)}</div>
              </details>
              <input ref={nameInput} id={`${id}-name`} required value={draft.name} onChange={(event) => change("name", event.target.value)} />
            </div>
          </div>
          <div className="field"><label htmlFor={`${id}-keybinding`}>Keybinding</label>
            <input id={`${id}-keybinding`} readOnly placeholder="Press shortcut" disabled={!binding.ready || Boolean(binding.error)}
              value={binding.value} onKeyDown={binding.capture} />
            <p className="field-hint">Press a shortcut. Use <code>Backspace</code> to clear. Shortcuts are environment-wide. Projects using the same action share its shortcut.</p>
            {binding.error && <p className="field-error" role="alert">{binding.error}</p>}
          </div>
          <div className="field"><label htmlFor={`${id}-command`}>Command</label>
            <textarea id={`${id}-command`} required rows={3} value={draft.command} onChange={(event) => change("command", event.target.value)} /></div>
          <div className="field"><label htmlFor={`${id}-preview`}>Preview URL (optional)</label>
            <input id={`${id}-preview`} value={draft.preview_url ?? ""} placeholder="http://localhost:5173" onChange={(event) => change("preview_url", event.target.value)} />
            <p className="field-hint">Open this URL in the in-app preview when this action runs.</p></div>
          <ToggleSwitch checked={draft.run_on_worktree_create} onChange={(checked) => change("run_on_worktree_create", checked)} label="Run automatically on worktree creation" />
          <ToggleSwitch disabled={!draft.run_on_worktree_create} checked={!draft.async} onChange={(checked) => change("async", !checked)} label="Wait for it to finish before the agent starts" />
          <ToggleSwitch checked={draft.run_on_settle} onChange={(checked) => change("run_on_settle", checked)} label="Run in the thread's worktree when the thread settles" />
          <ToggleSwitch disabled={!draft.preview_url?.trim()} checked={draft.auto_open_preview} onChange={(checked) => change("auto_open_preview", checked)} label="Open preview automatically when this action runs" />
          {error && <p className="field-error" role="alert">{error}</p>}
        </fieldset>
      </form>
    </Dialog>
    {dirty && <ActionLeaveGuard busy={busy} discard={onClose} />}
    {deleting && storedName !== null && <ConfirmDialog title={`Delete action "${storedName}"?`} confirmLabel="Delete action" tone="danger" keepOpen
      onClose={() => setDeleting(false)} onConfirm={() => write({ op: "remove_project_script", name: storedName })}>
      This action cannot be undone.
    </ConfirmDialog>}
  </>;
}
