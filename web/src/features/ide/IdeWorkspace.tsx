import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { FolderOpen, RotateCw, X } from "lucide-react";
import { api } from "../../api/client";
import { canSendPersonKey } from "../../api/personKey";
import { followVcsBranch } from "../../api/vcsBranch";
import type { Project, Thread } from "../../api/types";
import type { ExplorerWorktrees } from "../../generated/ExplorerWorktrees";
import { AWAKE, useRefreshOn } from "../../lib/dataRefresh";
import { isMacClient } from "../../lib/platform";
import { useCommand } from "../../product/shell/shortcuts";
import { parseRoute } from "../../product/state/route";
import { useVisibleProjects, useWorkspace } from "../../product/state/workspace";
import { Button, IconButton } from "../../ui/controls";
import { NativeSelect } from "../../ui/native";
import { reposApi, useRepos } from "../repos";
import { codeRoots } from "./api";
import {
  formatCheckoutPill,
  resolveChatContextForCode,
  type CodeCheckoutOption,
  type CodeRepoOption,
  type InheritedChatContext,
} from "./chrome/chromeTypes";
import { SessionChromeSync } from "./chrome/SessionChromeSync";
import {
  errorText,
  pruneProjectSessions,
  pruneWorktreeSessions,
  rootKey,
  sessionFor,
} from "./session/codeSession";
import { useIdeMode, type OpenCodeLocation } from "./ideModeStore";
import { RootPicker } from "./RootPicker";
import { linkJump, useLinkFocus } from "./useLinkFocus";
import { Workbench } from "./Workbench";
import { handleNativeFileDrop, type ActiveDropCheckout } from "./workbench/nativeFileDrop";
import "./ideWorkspace.css";

import { previousSelection, remember as persist, type Selection } from "./session/codeRecovery";
let remembered: Selection | null = previousSelection();
const folders = new Map<string, Selection>();

function normalized(path: string) { return path.replaceAll("\\", "/").replace(/\/+$/, ""); }

function pickDefaultWorktree(rows: ExplorerWorktrees["worktrees"]) {
  return rows.find(item => item.is_main)
    ?? rows.find(item => item.is_subfolder)
    ?? rows.find(item => !!item.checkout_revision)
    ?? rows[0];
}

function pickFallbackWorktree(rows: ExplorerWorktrees["worktrees"]) {
  return rows.find(item => item.is_main && !!item.checkout_revision)
    ?? rows.find(item => item.is_subfolder && !!item.checkout_revision)
    ?? rows.find(item => !!item.checkout_revision)
    ?? pickDefaultWorktree(rows);
}

function activeRunSignature(threads: Record<string, Thread>): string {
  return Object.values(threads)
    .filter(thread => Boolean(thread.active_run))
    .map(thread => `${thread.id}:${thread.active_run?.id ?? ""}`)
    .sort()
    .join("|");
}

export function locate(rows: ExplorerWorktrees["worktrees"], request: OpenCodeLocation) {
  const file = normalized(request.path);
  const folder = request.worktreePath ? normalized(request.worktreePath) : "";
  const absolute = /^(?:[A-Za-z]:)?\//.test(file) ? file : folder ? folder + "/" + file : "";
  const row = request.worktreeId ? rows.find(item => item.id === request.worktreeId)
    : absolute ? [...rows].sort((a, b) => b.path.length - a.path.length)
      .find(item => absolute.startsWith(normalized(item.path) + "/"))
    : rows.find(item => item.is_main) ?? rows.find(item => item.is_subfolder) ?? (rows.length === 1 ? rows[0] : undefined);
  if (!row) return null;
  const root = normalized(row.path) + "/";
  if (absolute && !absolute.startsWith(root)) return null;
  const path = absolute ? absolute.slice(root.length) : file;
  if (!path || path.split("/").includes("..")) return null;
  return { row, path };
}

function matchInheritedWorktree(
  rows: ExplorerWorktrees["worktrees"],
  context: InheritedChatContext | null,
) {
  if (!context) return undefined;
  if (context.worktreePath) {
    const want = normalized(context.worktreePath);
    const byPath = rows.find(row => normalized(row.path) === want);
    if (byPath) return byPath;
  }
  if (context.worktreeName) {
    const byName = rows.find(row => row.name === context.worktreeName || row.branch === context.worktreeName);
    if (byName) return byName;
  }
  return undefined;
}

const NOOP = () => undefined;

export function IdeWorkspace({ hosted = false }: { hosted?: boolean } = {}) {
  const allProjects = useWorkspace(state => state.projects.data);
  const threads = useWorkspace(state => state.threads);
  const projects = useVisibleProjects();
  const request = useIdeMode(s => s.location);
  const topBarHosted = useIdeMode(s => s.topBarHosted);
  const inheritedContext = useIdeMode(s => s.inheritedContext);
  const unifiedTopBar = hosted || topBarHosted;
  const [choice, setChoice] = useState<Selection | null>(() => {
    const stored = previousSelection();
    const loaded = useWorkspace.getState().projects.data;
    const ids = loaded ? new Set(loaded.map(item => item.id)) : null;
    if (remembered && (!ids || ids.has(remembered.project))) return remembered;
    if (stored && (!ids || ids.has(stored.project))) return stored;
    return remembered ?? stored;
  });
  const [picker, setPicker] = useState(false);
  useEffect(() => {
    if (useWorkspace.getState().projects.data === null) void useWorkspace.getState().refreshProjects();
  }, []);
  // Evict orphaned sessions for removed/closed projects so invisible buffers cannot block quit.
  useEffect(() => {
    if (allProjects === null) return;
    const validIds = new Set(allProjects.map(item => item.id));
    pruneProjectSessions(validIds);
    for (const id of folders.keys()) {
      if (!validIds.has(id)) folders.delete(id);
    }
    if (remembered && !validIds.has(remembered.project)) remembered = null;
  }, [allProjects]);
  const fallbackContext = useMemo(() => {
    if (request?.project_id || inheritedContext || choice?.project || typeof window === "undefined") return null;
    return resolveChatContextForCode(parseRoute(window.location.hash), threads);
  }, [request?.project_id, inheritedContext, choice?.project, threads]);
  const activeContext = inheritedContext ?? fallbackContext;
  const available = projects ?? [];
  const projectId = request?.project_id ?? activeContext?.projectId ?? choice?.project;
  const project = available.find(item => item.id === projectId);
  const activeCheckoutRef = useRef<ActiveDropCheckout | null>(null);
  const availableRef = useRef(available);
  availableRef.current = available;
  useCommand(
    "ide.openFolder",
    () => {
      setPicker(true);
      return true;
    },
    () => !document.querySelector('dialog[open], [aria-modal="true"], .main-view[hidden] .code-workspace'),
  );
  // Handle native OS Finder / Explorer drops dispatched by Tauri on the main window.
  useEffect(() => {
    const onNativeDrop = (event: Event) => {
      const detail = (event as CustomEvent<{ paths?: unknown }>).detail;
      void handleNativeFileDrop(detail?.paths, activeCheckoutRef.current, availableRef.current);
    };
    window.addEventListener("orbyn:native-file-drop", onNativeDrop);
    return () => window.removeEventListener("orbyn:native-file-drop", onNativeDrop);
  }, []);
  // Prevent external Finder / OS file drops from navigating the webview to file:///.
  useEffect(() => {
    const isExternalFileDrag = (event: DragEvent) =>
      Array.from(event.dataTransfer?.types ?? []).includes("Files");
    const onDragOver = (event: DragEvent) => {
      if (!isExternalFileDrag(event)) return;
      event.preventDefault();
      if (event.dataTransfer) event.dataTransfer.dropEffect = "none";
    };
    const onDrop = (event: DragEvent) => {
      if (!isExternalFileDrag(event)) return;
      event.preventDefault();
    };
    window.addEventListener("dragover", onDragOver);
    window.addEventListener("drop", onDrop);
    return () => {
      window.removeEventListener("dragover", onDragOver);
      window.removeEventListener("drop", onDrop);
    };
  }, []);
  useEffect(() => {
    const open = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing || event.keyCode === 229 || event.altKey || event.shiftKey) return;
      const mac = isMacClient();
      const mod = mac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
      if (!mod || event.key.toLowerCase() !== "o") return;
      if (document.querySelector('dialog[open], [aria-modal="true"], [hidden] .code-workspace')) return;
      const inTerminal = (node: EventTarget | null) => node instanceof Element && Boolean(node.closest(".code-pty"));
      if (inTerminal(event.target) || inTerminal(document.activeElement)) return;
      event.preventDefault();
      if (project) setPicker(true);
    };
    window.addEventListener("keydown", open);
    return () => window.removeEventListener("keydown", open);
  }, [project]);
  const launchpadOwnerRef = useRef<symbol | null>(null);
  if (!launchpadOwnerRef.current) launchpadOwnerRef.current = Symbol("ide-launchpad-chrome");
  useLayoutEffect(() => {
    useIdeMode.setState({ projectName: project?.name ?? null });
    return () => {
      useIdeMode.setState({ projectName: null });
    };
  }, [project?.name]);
  const openFolderPicker = useCallback(() => setPicker(true), []);
  useLayoutEffect(() => {
    const owner = launchpadOwnerRef.current!;
    if (project) {
      useIdeMode.getState().clearChrome(owner);
      return undefined;
    }
    useIdeMode.getState().setChrome(
      {
        projectId: null,
        projectName: null,
        projectPath: null,
        branch: null,
        isMainWorktree: true,
        repos: [],
        checkouts: [],
        explorerOpen: false,
        terminalOpen: false,
        browserReadOnly: !canSendPersonKey(),
        activeFile: null,
        switchFolder: openFolderPicker,
        selectRepo: NOOP,
        selectCheckout: NOOP,
        refreshCheckout: NOOP,
        toggleExplorer: NOOP,
        toggleTerminal: NOOP,
        openExplorer: NOOP,
        openEditor: NOOP,
        openTerminal: NOOP,
        openQuickOpen: NOOP,
        readSelection: () => null,
      },
      owner,
    );
    return () => {
      useIdeMode.getState().clearChrome(owner);
    };
  }, [project, openFolderPicker]);
  const rememberSelection = useCallback((next: Selection) => {
    remembered = next;
    persist("root", next);
    folders.set(next.project, next);
    setChoice(next);
  }, []);
  function select(id: string) {
    useIdeMode.getState().clearInheritedContext();
    useIdeMode.setState({ location: request && !request.project_id ? { ...request, project_id: id } : null });
    remembered = folders.get(id) ?? { project: id };
    setChoice(remembered);
    setPicker(false);
  }
  return <section className="code-workspace" aria-label="Code workspace" tabIndex={-1}>
    {project ? <ProjectRoot key={project.id} project={project} request={request}
      inheritedContext={activeContext?.projectId === project.id ? activeContext : null}
      unifiedTopBar={unifiedTopBar}
      choice={choice?.project === project.id ? choice : { project: project.id }}
      remember={rememberSelection}
      switchFolder={openFolderPicker}
      activeCheckoutRef={activeCheckoutRef} />
      : <>
        {projectId && projects && !project && <p role="alert">This folder is no longer available. Choose another folder.</p>}
        <RootPicker projects={available} select={select} />
      </>}
    {picker && <RootPicker projects={available} select={select} onClose={() => setPicker(false)} />}
  </section>;
}

function ProjectRoot({ project, choice, remember, switchFolder, request, inheritedContext, unifiedTopBar, activeCheckoutRef }: {
  project: Project;
  choice: Selection;
  remember(next: Selection): void;
  switchFolder(): void;
  request: OpenCodeLocation | null;
  inheritedContext: InheritedChatContext | null;
  unifiedTopBar: boolean;
  activeCheckoutRef: { current: ActiveDropCheckout | null };
}) {
  const { view, reload } = useRepos(project.id);
  const repo = request ? request.repoId : choice.repo;
  const repos = useMemo(() => view?.repositories ?? [], [view?.repositories]);
  const selected = repos.find(row => row.id === repo);
  const trusted = project.trusted && selected?.trusted !== false;
  const desktopAllowed = canSendPersonKey();
  const [data, setData] = useState<{ repo?: string; rows: ExplorerWorktrees; refresh: number } | null>(null);
  const [message, setMessage] = useState("");
  const [refresh, setRefresh] = useState(0);
  const rows = data?.repo === repo ? data?.rows : undefined;
  const linkFocus = useLinkFocus(request);
  const located = rows && request ? locate(rows.worktrees, request) : null;
  const inheritedRow = !request && rows ? matchInheritedWorktree(rows.worktrees, inheritedContext) : undefined;
  const rememberedRow = !request && rows && choice.worktree
    ? rows.worktrees.find(row => row.id === choice.worktree)
    : undefined;
  const fellBack = Boolean(!request && !inheritedRow && rows && choice.worktree && !rememberedRow);
  const active = request
    ? located?.row
    : rows
      ? inheritedRow
        ?? (choice.worktree
          ? rememberedRow ?? pickFallbackWorktree(rows.worktrees)
          : pickDefaultWorktree(rows.worktrees))
      : undefined;
  const revision = active?.checkout_revision;
  const noRevisions = active && active.read_only_reason !== "missing" &&
    rows?.worktrees.every(row => !row.checkout_revision);
  const stale = !request && !inheritedRow && !fellBack && !!choice.revision && choice.revision !== revision;
  const root = useMemo(() => active && revision
    ? { projectId: project.id, repoId: repo, worktreeId: active.id, revision }
    : null, [active, revision, project.id, repo]);
  useEffect(() => {
    setMessage("");
  }, [project.id, repo]);
  useEffect(() => {
    if (!trusted) return;
    const ctrl = new AbortController();
    void codeRoots(project.id, repo, ctrl.signal).then(result => {
      if (ctrl.signal.aborted) return;
      pruneWorktreeSessions(project.id, repo, result.worktrees);
      setMessage("");
      setData({ repo, rows: result, refresh });
    }).catch(error => {
      // Keep the mounted Workbench alive on transient refresh failures instead of wiping data.
      if (!ctrl.signal.aborted) setMessage(errorText(error));
    });
    return () => ctrl.abort();
  }, [project.id, repo, refresh, trusted]);
  // Live two-way lock sync: refresh worktree ownership when agent runs start or finish.
  useEffect(() => {
    if (!trusted) return;
    let lastSignature = activeRunSignature(useWorkspace.getState().threads);
    return useWorkspace.subscribe(state => {
      const nextSignature = activeRunSignature(state.threads);
      if (nextSignature === lastSignature) return;
      lastSignature = nextSignature;
      setRefresh(value => value + 1);
    });
  }, [trusted]);
  useRefreshOn(
    trusted
      ? what => what === `explorer:${project.id}` || what === "explorer" || what === "workspace" || what === AWAKE
      : undefined,
    () => setRefresh(value => value + 1),
  );
  // The branch stream addresses primary-repository worktrees by project and checkout.
  const watched = trusted && !stale && !repo && rows?.git && revision ? active?.id : undefined;
  useEffect(() => {
    if (!watched) return;
    return followVcsBranch([[project.id, watched]], (event) => {
      if (event.project_id !== project.id || event.worktree_id !== watched) return;
      setData(previous => {
        if (!previous || previous.repo) return previous;
        const row = previous.rows.worktrees.find(item => item.id === watched);
        if (!row || row.checkout_revision !== revision ||
          (row.branch === event.branch && row.head === event.head && row.detached === event.detached)) return previous;
        const worktrees = previous.rows.worktrees.map(item => item === row
          ? { ...item, branch: event.branch, head: event.head, detached: event.detached } : item);
        return { ...previous, rows: { ...previous.rows, worktrees } };
      });
    });
  }, [project.id, watched, revision]);
  useEffect(() => {
    if (!trusted) return;
    if (fellBack && !root && rows) {
      remember({ project: project.id, repo });
      return;
    }
    if (!root || stale) return;
    if (request && located) {
      useIdeMode.setState({ location: null });
      const session = sessionFor(root);
      void session.open(located.path, true, linkJump(request, linkFocus.current));
    }
    if (request || inheritedRow || fellBack || !choice.revision || choice.worktree !== root.worktreeId) {
      remember({ project: project.id, repo, worktree: root.worktreeId, revision: root.revision });
      if (inheritedRow) useIdeMode.getState().clearInheritedContext();
    }
  }, [root, rows, request, located, linkFocus, stale, inheritedRow, fellBack, choice.revision, choice.worktree, remember, project.id, repo, trusted]);
  const refreshCheckout = useCallback(() => {
    if (root && !stale) sessionFor(root).refresh();
    setRefresh(value => value + 1);
  }, [root, stale]);
  const choose = useCallback((next: Selection) => {
    useIdeMode.getState().clearInheritedContext();
    useIdeMode.setState({ location: null });
    remember(next);
  }, [remember]);
  const selectRepo = useCallback((nextRepo: string | undefined) => {
    choose({ project: project.id, repo: nextRepo });
  }, [choose, project.id]);
  const selectCheckout = useCallback((worktreeId: string) => {
    choose({ project: project.id, repo, worktree: worktreeId });
  }, [choose, project.id, repo]);
  const repoOptions: CodeRepoOption[] = useMemo(
    () => repos.map(item => ({ id: item.id, name: item.name, disabled: !!item.clone })),
    [repos],
  );
  const checkoutOptions: CodeCheckoutOption[] = useMemo(
    () =>
      (rows?.worktrees ?? []).map(row => ({
        id: row.id,
        name: row.name,
        branch: row.branch,
        path: row.path,
        isMain: row.is_main,
        readOnlyReason: row.read_only_reason,
        disabled: !row.checkout_revision,
      })),
    [rows],
  );
  async function trust() {
    if (!desktopAllowed) return;
    try {
      if (!project.trusted) useWorkspace.getState().putProject(await api.trustProject(project.id));
      else if (selected) { await reposApi().trust(project.id, selected.id); reload(); }
    } catch (error) { setMessage(errorText(error)); }
  }
  const workbenchReady = Boolean(root && active && rows && !stale);
  useLayoutEffect(() => {
    if (trusted && workbenchReady && root && active && rows) {
      activeCheckoutRef.current = {
        projectId: project.id,
        repoId: repo,
        row: active,
        rows: rows.worktrees,
        session: sessionFor(root),
      };
      return () => {
        activeCheckoutRef.current = null;
      };
    }
    activeCheckoutRef.current = null;
    return undefined;
  }, [trusted, workbenchReady, root, active, rows, project.id, repo, activeCheckoutRef]);
  const gitActive = Boolean(rows?.git && active && !active.is_subfolder);
  const activeBranch = gitActive ? active?.branch || active?.head || null : null;
  const standalonePill = formatCheckoutPill({
    projectName: project.name,
    branch: activeBranch,
    repoName: selected?.name,
    worktreeName: active?.name,
    isMainWorktree: active?.is_main ?? true,
    repoCount: repos.length,
  });
  const pendingOwnerRef = useRef<symbol | null>(null);
  if (!pendingOwnerRef.current) pendingOwnerRef.current = Symbol("ide-pending-chrome");
  useLayoutEffect(() => {
    const owner = pendingOwnerRef.current!;
    if (workbenchReady) {
      useIdeMode.getState().clearChrome(owner);
      return undefined;
    }
    useIdeMode.getState().setChrome(
      {
        projectId: project.id,
        projectName: project.name,
        projectPath: project.path,
        branch: activeBranch,
        repoId: repo,
        repoName: selected?.name ?? null,
        worktreeId: active?.id,
        worktreeName: active?.name ?? null,
        isMainWorktree: active?.is_main ?? true,
        repos: repoOptions,
        checkouts: checkoutOptions,
        explorerOpen: false,
        terminalOpen: false,
        browserReadOnly: !desktopAllowed,
        activeFile: null,
        switchFolder,
        selectRepo,
        selectCheckout,
        refreshCheckout,
        toggleExplorer: NOOP,
        toggleTerminal: NOOP,
        openExplorer: NOOP,
        openEditor: NOOP,
        openTerminal: NOOP,
        openQuickOpen: NOOP,
        readSelection: () => null,
      },
      owner,
    );
    return () => {
      useIdeMode.getState().clearChrome(owner);
    };
  }, [
    workbenchReady,
    project.id,
    project.name,
    project.path,
    activeBranch,
    repo,
    selected?.name,
    active?.id,
    active?.name,
    active?.is_main,
    repoOptions,
    checkoutOptions,
    desktopAllowed,
    switchFolder,
    selectRepo,
    selectCheckout,
    refreshCheckout,
  ]);
  return <>
    {!unifiedTopBar && (
      <div className="code-title">
        <Button small tone="quiet" icon={<FolderOpen size={15} />} onClick={switchFolder} title={project.path}>
          {standalonePill.branch ? `${standalonePill.project} · ${standalonePill.branch}` : standalonePill.project}
        </Button>
        {repos.length > 1 && <NativeSelect aria-label="Repository" value={repo || project.id}
          options={repos.map(item => ({ label: item.name, value: item.id, disabled: !!item.clone }))}
          onChange={id => selectRepo(id === project.id ? undefined : id)} />}
        {rows && rows.worktrees.length > 1 && <NativeSelect aria-label="Checkout" value={active?.id ?? ""}
          options={rows.worktrees.map(row => ({ value: row.id, label: row.name, description: [row.branch ?? row.path, row.read_only_reason === "missing" ? "Missing" : row.read_only_reason === "locked" ? "Locked" : ""].filter(Boolean).join(" · "), disabled: !row.checkout_revision }))}
          onChange={id => selectCheckout(id)} />}
        <IconButton label="Refresh checkout" onClick={refreshCheckout}><RotateCw size={14} /></IconButton>
      </div>
    )}
    {!trusted ? <div className="code-center"><h2>Trust this folder?</h2>
      <p>{!project.trusted ? project.path : selected?.path}</p>
      <p>{desktopAllowed ? "Trust allows edits and shell commands here." : "Trusting folders requires the Orbyn desktop app."}</p>
      {message && <p role="alert">{message}</p>}
      <Button disabled={!desktopAllowed} onClick={() => void trust()}>Trust folder</Button></div>
    : workbenchReady && root && active && rows ? <>
      {message && <div className="code-banner" data-tone="error" role="alert">
        <span>Couldn’t refresh checkout: {message}</span>
        <span className="code-banner-actions">
          <Button small onClick={refreshCheckout}>Retry</Button>
          <IconButton label="Dismiss refresh error" onClick={() => setMessage("")}><X size={14} /></IconButton>
        </span>
      </div>}
      <div className="code-workbench-host">
        <Workbench key={rootKey(root)} session={sessionFor(root)} row={active} git={gitActive}
          refreshed={data?.refresh ?? 0} refreshCheckout={refreshCheckout} />
        <SessionChromeSync
          projectId={project.id}
          projectName={project.name}
          projectPath={project.path}
          repoId={repo}
          repoName={selected?.name ?? null}
          row={active}
          git={gitActive}
          repos={repoOptions}
          checkouts={checkoutOptions}
          session={sessionFor(root)}
          browserReadOnly={!desktopAllowed}
          switchFolder={switchFolder}
          selectRepo={selectRepo}
          selectCheckout={selectCheckout}
          refreshCheckout={refreshCheckout}
        />
      </div>
    </>
    : message || (rows && (!root || stale)) ? <div className="code-center">
      <h2>{message || "Checkout unavailable"}</h2>
      {!message && noRevisions && <p>Couldn’t load checkout. Refresh or update Orbyn.</p>}
      <p>Editing paused. Unsaved changes stay in this window.</p>
      <Button onClick={switchFolder}>Choose folder</Button>
      {message && <Button onClick={refreshCheckout}>Retry</Button>}
      {root && stale && <Button onClick={() => choose({ project: project.id, repo, worktree: root.worktreeId })}>Open replacement folder</Button>}
      {request && <Button onClick={() => useIdeMode.setState({ location: null })}>Cancel</Button>}
    </div>
    : <p className="code-center" role="status">Opening folder…</p>}
  </>;
}
