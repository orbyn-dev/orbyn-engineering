import { ArrowUp, Folder, FolderOpen, SquareCheck } from "lucide-react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { api, readPreferences } from "../api";
import type { Project } from "../../../api/types";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { draftProjectSelection } from "../../../product/state/draftStore";
import { useUi } from "../../../product/state/ui";
import { navigate } from "../../../product/state/route";
import { useWorkspace } from "../../../product/state/workspace";
import { Button } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { FolderBrowser } from "../../../product/ui/FolderBrowser";
import { dropTrailingSlash, expandHome, homePrefix, pathName, replaceHomePrefix, samePath, shortenHome, shortParentPath, splitPath, withSlash } from "./pathInput";
import { CurrentFolderStrip, PathBreadcrumbs, SecondaryActionsFooter, SubfolderRow } from "./FolderPickerParts";
import { trackClone } from "../app-chrome/CloneJobs";
import { canPickFolder, pickFolder, PublishDialog, type RepoRow } from "../../repos";
import { checkCloneSource, cloneAddress } from "../../../product/git/cloneSource";
import { NewProjectDialog } from "./NewProjectDialog";
import "../addProject.css";

export type AddProjectView = "folders" | "new" | "clone";

/** A folder this dialog hands Git as typed: a drive path, home, the current folder or a UNC share. */
const isLocalPath = (address: string) => /^(?:[A-Za-z]:[\\/]|\\\\|~[\\/]|\/|\.{1,2}[\\/])/.test(address);

/** Add project accepts Git URLs and local paths with spaces, unlike the HTTPS-only Repositories dialog. */
export function cloneProblem(text: string): string | null {
  const address = cloneAddress(text);
  const checked = checkCloneSource(address);
  const local = isLocalPath(address);
  // eslint-disable-next-line no-control-regex
  const bad = /[\u0000-\u001f\u007f]/.test(address) || (!local && /\s/.test(address));
  if (!checked.ok && (address === "" || bad)) return checked.reason;
  // A scheme with nothing after it names no host and no path, so there is nothing to clone.
  if (!local && /^[A-Za-z][A-Za-z0-9+.-]*:\/\/*$/.test(address)) return "Enter the address to clone from.";
  return null;
}

/** The base directory setting, when the person has chosen one. */
function useBaseDirectory(): string | null {
  const preferences = useAsync("add-project-base-directory", (signal) => readPreferences(null, signal));
  const value = (Array.isArray(preferences.data) ? preferences.data : []).find((view) => view.key === "add_project_base_directory")?.value;
  return typeof value === "string" && value.trim() ? value : null;
}

/** Adding a project's state, and the two ways a flow ends: now, or after a dialog that must stay up for a moment. */
function useFinish(onClose: () => void, onAdded?: (project: Project) => void) {
  const mounted = useRef(false);
  useLayoutEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);
  const [selectDraftProject] = useState(draftProjectSelection);
  const putProject = useWorkspace((state) => state.putProject);
  const refreshThreads = useWorkspace((state) => state.refreshThreads);
  const refreshManaged = useWorkspace((state) => state.refreshManaged);
  const add = (project: Project) => {
    putProject(project);
    void refreshThreads(project.id);
    void refreshManaged();
  };
  const done = (project: Project) => {
    // Background jobs still update the workspace, but cannot dismiss a later picker.
    if (!mounted.current) return;
    // Where the add is one step of a longer flow, the caller keeps the person where they are.
    if (onAdded) {
      onAdded(project);
      return;
    }
    if (selectDraftProject && !selectDraftProject(project.id, project.trusted)) return;
    onClose();
    openProject(project);
  };
  const finish = (project: Project) => { add(project); done(project); };
  return { add, done, finish, mounted };
}

function openProject(project: Project) {
  const projectId = project.id;
  navigate(project.trusted ? { name: "new", projectId } : { name: "trust", projectId, threadId: null });
}

// Only an intentional auto-close may navigate after unmount. Visiting another screen or picker cancels it.
function cloneVisit() {
  const hash = window.location.hash;
  let active = true;
  const cancel = () => { active = false; unsubscribe(); window.removeEventListener("hashchange", cancel); };
  const unsubscribe = useUi.subscribe((ui, old) => { if (ui.palette && ui.palette !== old.palette) cancel(); });
  window.addEventListener("hashchange", cancel);
  return { cancel, current: () => active && window.location.hash === hash };
}

function Folders({ onNew, onClone, onBrowse, onClose, added, onAdded }: {
  onNew(): void;
  onClone(): void;
  /** Opens the in-app folder browser at `from`, the folder the palette field names (null when it is not known yet). */
  onBrowse(from: string | null): void;
  onClose(): void;
  added: readonly Project[];
  onAdded?(project: Project): void;
}) {
  const { finish } = useFinish(onClose, onAdded);
  const [home, setHome] = useState<string | null>(null);
  const [value, setValue] = useState("~/");
  const [active, setActive] = useState(-1);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [addingPath, setAddingPath] = useState<string | null>(null);
  const busyRef = useRef(false);
  const inputRef = useRef<HTMLInputElement>(null);
  const knownGitRef = useRef<Map<string, boolean>>(new Map());

  useEffect(() => {
    const abort = new AbortController();
    api.browse(null, abort.signal).then(
      (listing) => setHome(listing.path),
      (failure: unknown) => {
        if (!abort.signal.aborted) setError(toFailure(failure).message);
      },
    );
    return () => abort.abort();
  }, []);

  const { dir, leaf } = splitPath(value);
  const expanded = home === null ? null : expandHome(dir, home);
  // The `~` root is shown in the home folder's own style, so a Windows field reads `~\` and not `~/`.
  useEffect(() => {
    if (home === null) return;
    setValue((current) => (current === "~/" || current === "~\\" ? homePrefix(home) : current));
  }, [home]);
  const listing = useAsync(`palette-browse:${expanded ?? ""}`, (signal) =>
    expanded === null ? Promise.resolve(null) : api.browse(expanded, signal),
  );
  useEffect(() => {
    if (!listing.data) return;
    for (const entry of listing.data.entries) {
      knownGitRef.current.set(dropTrailingSlash(entry.path), entry.is_git);
    }
    if (listing.data.is_git !== undefined) {
      knownGitRef.current.set(dropTrailingSlash(listing.data.path), listing.data.is_git);
    }
  }, [listing.data]);
  const entries = useMemo(() => {
    const needle = leaf.toLowerCase();
    return (listing.data?.entries ?? []).filter((entry) => entry.name.toLowerCase().includes(needle));
  }, [listing.data, leaf]);
  const parent = listing.data?.parent ?? null;
  const folderRows = entries.length + (parent ? 1 : 0);
  // A folder with no subfolders says so, whether or not it also has a row going back up.
  const noFolders = listing.status === "ready" && listing.data !== null && entries.length === 0;
  const actions = [
    { key: "new", run: onNew },
    { key: "clone", run: onClone },
  ];
  const rows = folderRows + actions.length;

  const enter = (path: string) => {
    setValue(withSlash(home ? shortenHome(path, home) : path));
    setActive(-1);
    setError(null);
  };
  // In the desktop app the native folder dialog is the browser: it reaches every drive the system shows. What it picks only fills
  // the field, so adding is still the person's Enter; cancelling leaves the field and the location as they were. A plain browser
  // tab has no dialog, so it gets the in-app browser, opened at the folder the field already names.
  const browse = async () => {
    if (!canPickFolder()) {
      onBrowse(expanded);
      return;
    }
    if (busy) return;
    setError(null);
    try {
      const chosen = await pickFolder(expanded);
      if (chosen !== null) {
        enter(chosen);
        inputRef.current?.focus();
      }
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : "The folder dialog did not open. Type the path instead.");
    }
  };
  const add = async (path: string) => {
    if (busy || busyRef.current) return;
    busyRef.current = true;
    setBusy(true);
    setAddingPath(path);
    setError(null);
    try {
      finish(await api.addProject(path));
    } catch (failure) {
      setError(toFailure(failure).message);
    } finally {
      busyRef.current = false;
      setBusy(false);
      setAddingPath(null);
    }
  };
  const addTyped = () => {
    const typed = value.trim();
    if (busy || (home === null && typed.startsWith("~"))) return;
    void add(dropTrailingSlash(expandHome(typed, home ?? "")));
  };
  const folderAt = (at: number) => {
    if (parent && at === 0) return parent;
    return entries[at - (parent ? 1 : 0)]?.path ?? null;
  };
  const onWrapKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "o") {
      event.preventDefault();
      event.stopPropagation();
      void browse();
    }
  };
  const onKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      setActive(Math.min(rows - 1, Math.max(-1, active + (event.key === "ArrowDown" ? 1 : -1))));
    } else if (event.key === "Enter") {
      event.preventDefault();
      if (active >= folderRows) actions[active - folderRows]?.run();
      else if (active >= 0) {
        const path = folderAt(active);
        if (path && (event.metaKey || event.ctrlKey)) void add(path);
        else if (path) enter(path);
      } else addTyped();
    }
  };
  const isMac = /mac/i.test(navigator.platform);
  const currentListing = listing.status !== "error" ? listing.data : null;
  const currentIsGit = currentListing
    ? (currentListing.is_git ?? knownGitRef.current.get(dropTrailingSlash(currentListing.path)) ?? false)
    : false;
  const currentAlreadyAdded = currentListing ? added.some((project) => samePath(project.path, currentListing.path)) : false;

  return (
    <div className="add-project-wrap" onKeyDown={onWrapKeyDown}>
      <div className="add-project-topbar">
        <div className="palette-search add-project-search">
          <Folder size={15} aria-hidden />
          <input
            ref={inputRef}
            autoFocus
            className="add-project-path"
            aria-label="Folder path"
            placeholder="Enter a folder path"
            value={value}
            spellCheck={false}
            autoCapitalize="off"
            autoCorrect="off"
            onChange={(event) => {
              setValue(replaceHomePrefix(event.target.value));
              setActive(-1);
              setError(null);
            }}
            onKeyDown={onKeyDown}
          />
        </div>
        <button type="button" className="add-project-choose" disabled={busy} onClick={() => void browse()}>
          <FolderOpen size={15} aria-hidden />
          <span>Choose folder…</span>
          <kbd className="add-project-kbd">{isMac ? "⌘O" : "Ctrl O"}</kbd>
        </button>
      </div>
      {expanded !== null ? <PathBreadcrumbs dir={expanded} home={home} onSelect={enter} /> : null}
      {currentListing ? (
        <CurrentFolderStrip
          path={currentListing.path}
          home={home}
          isGit={currentIsGit}
          alreadyAdded={currentAlreadyAdded}
          adding={addingPath !== null && samePath(addingPath, currentListing.path)}
          busy={busy}
          onAdd={() => void add(currentListing.path)}
        />
      ) : null}
      {error ? (
        <p className="palette-error" role="alert">
          {error}
        </p>
      ) : null}
      <div className="palette-list add-project-list">
        {listing.status === "error" ? <p className="sidebar-empty">{listing.error.message}</p> : null}
        {added.length > 0 ? (
          <>
            <div className="palette-group">Added</div>
            {added.map((project) => {
              const parentLabel = shortParentPath(project.path, home);
              return (
                <div key={project.id} className="add-project-added">
                  <SquareCheck size={14} aria-hidden />
                  <span className="palette-title add-project-added-name">{pathName(project.path)}</span>
                  {parentLabel ? <span className="add-project-added-parent">{parentLabel}</span> : null}
                  <span className="add-project-git-badge">{project.is_git ? "Git repo" : "Folder"}</span>
                </div>
              );
            })}
            <div className="add-project-sep" role="separator" />
          </>
        ) : null}
        {folderRows > 0 ? <div className="palette-group">Folders</div> : null}
        {parent ? (
          <button type="button" className="add-project-up" data-active={active === 0 || undefined} onMouseMove={() => setActive(0)} onClick={() => enter(parent)}>
            <ArrowUp size={14} aria-hidden />
            <span className="palette-title">Up to {pathName(parent)}</span>
          </button>
        ) : null}
        {noFolders ? <p className="sidebar-empty">{leaf ? "No results" : "No folders here"}</p> : null}
        {entries.map((entry, at) => {
          const row = at + (parent ? 1 : 0);
          return (
            <SubfolderRow
              key={entry.path}
              entry={entry}
              shortPath={home ? shortenHome(entry.path, home) : entry.path}
              active={active === row}
              alreadyAdded={added.some((project) => samePath(project.path, entry.path))}
              adding={addingPath !== null && samePath(addingPath, entry.path)}
              busy={busy}
              onHover={() => setActive(row)}
              onOpen={() => enter(entry.path)}
              onAdd={() => void add(entry.path)}
            />
          );
        })}
      </div>
      <SecondaryActionsFooter
        activeIndex={active}
        baseIndex={folderRows}
        onHover={setActive}
        onNew={onNew}
        onClone={onClone}
      />
    </div>
  );
}

const FIELD_ID = "add-project-field";
/** A stable id for the dialog's one error line, so the field can describe itself by it. */
const ERROR_ID = `${FIELD_ID}-error`;

/** One field, Cancel and the confirm: the design's New project and Clone dialogs. */
function AddDialog({
  title,
  label,
  confirm,
  mono,
  hint,
  check,
  submit,
  onCancel,
}: {
  title: string;
  label: string;
  confirm: string;
  mono?: boolean;
  hint: ReactNode;
  /** What is wrong with the typed value, or null when it may be sent: an answer keeps the dialog open and sends nothing. */
  check?(value: string): string | null;
  submit(value: string): Promise<void>;
  onCancel(): void;
}) {
  const [value, setValue] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const field = useRef<HTMLInputElement>(null);
  const live = useRef(true);
  // Set on every mount: StrictMode runs mount, cleanup, mount, and a guard only cleared on cleanup would stay false.
  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
    };
  }, []);
  const send = async () => {
    const text = value.trim();
    // The confirm is disabled while the field is empty, so an empty value never reaches this guard.
    if (!text || busy) return;
    const problem = check?.(text) ?? null;
    if (problem !== null) {
      // The dialog answers with the reason and stays open; nothing is sent and the field takes
      // the focus back, so the address can be fixed where the message points.
      setError(problem);
      field.current?.focus();
      return;
    }
    setBusy(true);
    setError(null);
    try {
      await submit(text);
    } catch (failure) {
      if (live.current) setError(toFailure(failure).message);
    } finally {
      if (live.current) setBusy(false);
    }
  };
  return (
    <Dialog
      title={title}
      onClose={onCancel}
      busy={busy}
      className="add-project-dialog"
      footer={
        <>
          <Button onClick={onCancel} disabled={busy}>
            Cancel
          </Button>
          <Button tone="primary" busy={busy} disabled={!value.trim()} onClick={() => void send()}>
            {confirm}
          </Button>
        </>
      }
    >
      <form
        className="add-project-form"
        onSubmit={(event) => {
          event.preventDefault();
          void send();
        }}
      >
        <label htmlFor={FIELD_ID}>{label}</label>
        <input
          id={FIELD_ID}
          ref={field}
          className={mono ? "dialog-field dialog-field-mono" : "dialog-field"}
          data-dialog-focus
          value={value}
          autoComplete="off"
          spellCheck={false}
          autoCapitalize="off"
          autoCorrect="off"
          aria-invalid={error ? true : undefined}
          aria-describedby={error ? ERROR_ID : undefined}
          onChange={(event) => {
            setValue(event.target.value);
            if (error !== null) setError(null);
          }}
        />
        {error ? (
          <p id={ERROR_ID} className="field-error" role="alert">
            {error}
          </p>
        ) : hint ? (
          <span className="add-project-note">{hint}</span>
        ) : null}
      </form>
    </Dialog>
  );
}

/** Adding a project: a path to add in place, a new empty folder or a clone. Folders stay where they are. */
export function AddProjectPalette({
  initialView = "folders", onClose, onSubdialog, added = [], onAdded,
}: {
  initialView?: AddProjectView;
  /** Projects this flow has already added, listed under "Added". */
  added?: readonly Project[];
  /** Keeps the person in place after an add, instead of opening the project. */
  onAdded?(project: Project): void;
  onClose(): void;
  /** True while a dialog sits over the palette, which hides itself meanwhile. */
  onSubdialog(open: boolean): void;
}) {
  const [view, setView] = useState<AddProjectView>(initialView);
  const [browsing, setBrowsing] = useState(false);
  const [browseFrom, setBrowseFrom] = useState<string | null>(null);
  const [browseError, setBrowseError] = useState<string | null>(null);
  const [publishFor, setPublishFor] = useState<{ project: Project; repo: RepoRow } | null>(null);
  const { add, done, finish: finishAdd, mounted } = useFinish(onClose, onAdded);
  // A dialog that added something is done; where the flow goes on, the palette is what is left.
  const finish = (project: Project) => {
    setView("folders");
    setBrowsing(false);
    finishAdd(project);
  };
  // A failure after the create keeps the dialog up: the project is added, and Done ends the flow later.
  const doneWith = (project: Project) => {
    setView("folders");
    setBrowsing(false);
    done(project);
  };
  const startPublish = (project: Project, repo: RepoRow) => {
    add(project);
    setView("folders");
    setBrowsing(false);
    setPublishFor({ project, repo });
  };
  const closePublish = () => {
    const current = publishFor;
    setPublishFor(null);
    if (current) doneWith(current.project);
  };
  const base = useBaseDirectory();
  const home = useAsync("add-project-home", (signal) => api.browse(null, signal)).data?.path ?? null;
  const sub = view !== "folders" || browsing || publishFor !== null;
  useEffect(() => {
    onSubdialog(sub);
    return () => onSubdialog(false);
  }, [sub, onSubdialog]);
  // Closing a dialog opened from outside the palette (the empty home) ends the add flow.
  const cancel = () => (initialView === "folders" ? setView("folders") : onClose());
  return (
    <>
      <Folders
        onNew={() => setView("new")}
        onClone={() => setView("clone")}
        onBrowse={(from) => {
          setBrowseFrom(from);
          setBrowseError(null);
          setBrowsing(true);
        }}
        onClose={onClose}
        added={added}
        onAdded={onAdded}
      />
      {view === "new" ? (
        <NewProjectDialog
          base={base}
          home={home}
          onCancel={cancel}
          onAdd={add}
          onFinish={finish}
          onDone={doneWith}
          onPublish={startPublish}
        />
      ) : null}
      {view === "clone" ? (
        <AddDialog
          title="Clone a repository"
          label="Git URL or owner/name"
          confirm="Clone"
          mono
          hint={
            <>
              Any Git URL works, or an owner/name on GitHub.{" "}
              {base ? (
                <>
                  It is cloned into <span className="mono">{base}</span>;{" "}
                </>
              ) : (
                "It is cloned into your base directory; "
              )}
              progress shows in the sidebar until it finishes.
            </>
          }
          check={cloneProblem}
          submit={async (url) => {
            const visit = cloneVisit();
            const job = await api.startClone(cloneAddress(url)).catch((error) => { visit.cancel(); throw error; });
            if (!mounted.current || !visit.current()) { visit.cancel(); trackClone(job, add); return; }
            if (onAdded) { visit.cancel(); setView("folders"); trackClone(job, finish); return; }
            const fromDraft = useUi.getState().palette === "add-draft-project";
            onClose();
            if (fromDraft) { visit.cancel(); trackClone(job, add); return; }
            trackClone(job, (project) => {
              add(project);
              if (visit.current() && !useUi.getState().palette) openProject(project);
              visit.cancel();
            });
          }}
          onCancel={cancel}
        />
      ) : null}
      {publishFor ? (
        <PublishDialog
          projectId={publishFor.project.id}
          repo={publishFor.repo}
          startAtRepository
          onClose={closePublish}
          onDone={() => undefined}
        />
      ) : null}
      {browsing ? (
        <Dialog
          title="Browse this computer"
          onClose={() => {
            setBrowsing(false);
            setBrowseError(null);
          }}
          className="add-project-dialog"
        >
          {browseError ? (
            <p className="field-error" role="alert">
              {browseError}
            </p>
          ) : null}
          <FolderBrowser
            start={browseFrom}
            actionLabel="Add this folder"
            onChoose={(path) => {
              setBrowseError(null);
              api.addProject(path).then(finish, (failure: unknown) => setBrowseError(toFailure(failure).message));
            }}
          />
        </Dialog>
      ) : null}
    </>
  );
}
