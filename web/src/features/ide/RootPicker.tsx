import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { ChevronRight, FolderOpen, GitFork } from "lucide-react";
import { api } from "../../api/client";
import type { Project } from "../../api/types";
import type { CloneJob } from "../../generated/CloneJob";
import { useWorkspace } from "../../product/state/workspace";
import { Logo } from "../../product/ui/Logo";
import { Dialog } from "../../ui/Dialog";
import { Button } from "../../ui/controls";
import { canPickFolder, pickFolder } from "../repos";
import { errorText } from "./session/codeSession";

type Choice = "folder" | "clone";
export function AddRoot({ onAdded, initial, onClose, fallbackFocus }: {
  onAdded(project: Project): void;
  initial: Choice;
  onClose(): void;
  fallbackFocus?: () => HTMLElement | null;
}) {
  const [value, setValue] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [job, setJob] = useState<CloneJob | null>(null);
  const inputId = useId();
  const clone = initial === "clone";
  const label = clone ? "Clone repository" : "Open folder";
  useEffect(() => {
    if (!job) return;
    const abort = new AbortController();
    let timer: ReturnType<typeof setTimeout>;
    async function check() {
      try {
        const state = (await api.clones(abort.signal)).find(row => row.id === job?.id);
        if (abort.signal.aborted) return;
        if (state?.state === "running") timer = setTimeout(check, 1500);
        else if (state?.project) onAdded(state.project);
        else {
          setError(state?.error || "Clone stopped.");
          setJob(null);
        }
      } catch (failure) {
        if (!abort.signal.aborted) { setError(errorText(failure)); setJob(null); }
      }
    }
    void check();
    return () => { abort.abort(); clearTimeout(timer); };
  }, [job, onAdded]);

  async function submit() {
    setBusy(true);
    setError("");
    try {
      if (job) {
        await api.cancelClone(job.id);
        setJob(null);
      } else if (clone) setJob(await api.startClone(value.trim()));
      else onAdded(await api.addProject(value.trim()));
    } catch (failure) { setError(errorText(failure)); }
    finally { setBusy(false); }
  }

  return <Dialog title={label} onClose={onClose} busy={busy} fallbackFocus={fallbackFocus} footer={<>
    <Button disabled={busy} onClick={onClose}>{job ? "Continue in background" : "Cancel"}</Button>
    <Button tone="primary" form="code-add-root" type="submit" busy={busy} disabled={!value.trim()}>{job ? "Cancel clone" : label}</Button>
  </>}>
    <form id="code-add-root" className="code-add-root" onSubmit={e => { e.preventDefault(); void submit(); }}>
      <div className="code-add-root-field">
        <label className="code-add-root-label" htmlFor={inputId}>{clone ? "Repository URL" : "Folder path"}</label>
        <div className="code-add-root-row">
          <input
            id={inputId}
            className="code-input"
            data-dialog-focus
            value={value}
            placeholder={clone ? "https://github.com/org/repo.git" : "/path/to/folder"}
            disabled={busy || !!job}
            onChange={e => setValue(e.target.value)}
          />
          {!clone && canPickFolder() && <Button small disabled={busy || !!job} onClick={() => {
            void pickFolder().then(path => { if (path) setValue(path); }).catch(failure => setError(errorText(failure)));
          }}>Browse folders</Button>}
        </div>
      </div>
      {job && <p className="code-add-root-status" role="status">Cloning repository…</p>}
      {error && <p className="field-error" role="alert">{error}</p>}
    </form>
  </Dialog>;
}

export function RootPicker({ projects, select, onClose }: {
  projects: Project[];
  select(id: string): void;
  onClose?(): void;
}) {
  const [add, setAdd] = useState<Choice | null>(null);
  const folderRef = useRef<HTMLButtonElement>(null);
  const cloneRef = useRef<HTMLButtonElement>(null);
  const restoreChoiceRef = useRef<Choice | null>(null);
  const loading = useWorkspace(state => state.projects.loading);
  const failure = useWorkspace(state => state.projects.error);
  const buttonFor = (choice: Choice) => (choice === "clone" ? cloneRef.current : folderRef.current);

  useLayoutEffect(() => {
    if (add !== null || restoreChoiceRef.current === null) return;
    const choice = restoreChoiceRef.current;
    restoreChoiceRef.current = null;
    const target = buttonFor(choice);
    if (target && target.isConnected && !target.disabled) target.focus();
  }, [add]);

  if (add) return <AddRoot initial={add} fallbackFocus={() => buttonFor(add)} onClose={() => {
    restoreChoiceRef.current = add;
    setAdd(null);
  }} onAdded={project => {
    restoreChoiceRef.current = null;
    useWorkspace.getState().putProject(project);
    select(project.id);
    setAdd(null);
  }} />;
  if (onClose) {
    return (
      <Dialog title="Switch folder" onClose={onClose}>
        <div className="code-roots">
          <div className="code-root-actions">
            <Button ref={folderRef} tone="primary" icon={<FolderOpen size={16} />} onClick={() => setAdd("folder")}>Open folder</Button>
            <Button ref={cloneRef} icon={<GitFork size={16} />} onClick={() => setAdd("clone")}>Clone repository</Button>
          </div>
          {loading && <p role="status">Loading folders…</p>}
          {failure && <p role="alert">{failure.message}</p>}
          {projects.length > 0 && <h3>Recent folders</h3>}
          {projects.map(project => (
            <button type="button" className="code-row" key={project.id} title={project.path} onClick={() => select(project.id)}>
              <FolderOpen size={15} /><span>{project.name}<bdi className="code-muted" dir="ltr">{project.path}</bdi></span>
            </button>
          ))}
        </div>
      </Dialog>
    );
  }
  return (
    <div className="code-center code-launchpad" data-launchpad="warm">
      <Logo size={48} />
      <h2>What are we working on today?</h2>
      <p>Open a local folder or jump straight back into a recent project.</p>
      <div className="code-launchpad-actions">
        <Button ref={folderRef} tone="primary" icon={<FolderOpen size={16} />} onClick={() => setAdd("folder")}>Open a folder</Button>
        <Button ref={cloneRef} tone="quiet" icon={<GitFork size={15} />} onClick={() => setAdd("clone")}>Clone repository</Button>
      </div>
      {loading && <p role="status">Loading folders…</p>}
      {failure && <p role="alert">{failure.message}</p>}
      {projects.length > 0 && (
        <section className="code-launchpad-recent" aria-label="Recent projects">
          <h3>Recent projects</h3>
          <div className="code-launchpad-grid">
            {projects.map(project => (
              <button
                type="button"
                className="code-launchpad-card"
                key={project.id}
                title={project.path}
                onClick={() => select(project.id)}
              >
                <span className="code-launchpad-card-head">
                  <FolderOpen size={15} aria-hidden />
                  <strong>{project.name}</strong>
                  <ChevronRight size={14} className="code-launchpad-card-chev" aria-hidden />
                </span>
                <bdi className="code-muted" dir="ltr">{project.path}</bdi>
              </button>
            ))}
          </div>
        </section>
      )}
    </div>
  );
}
