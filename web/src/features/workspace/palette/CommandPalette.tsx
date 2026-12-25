import { useLayoutWidth } from "../../../lib/useLayout";
import "../../../styles/thread-ask.css";
import "../../../styles/thread-panels.css";
import "../../../styles/panels/panel-surface.css";
import "../../../styles/toolcalls.css";
import "../../../styles/pages.css";
import { canFocusChat, useFocusView } from "../../../product/shell/focusView";
import { openProjectOverview } from "../overview/overviewState";
import { EyeOff, File, FolderPlus, GitPullRequest, LayoutDashboard, ListChecks, MessageSquare, RotateCcw, Search, Settings, Sparkles, SquarePen, SunMoon, TextSearch } from "lucide-react";
import { useScreenSharePrivacy } from "../../../lib/privacy/screenSharePrivacy";
import { Fragment, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { api } from "../api";
import { compactAge, dayStamp } from "../../../lib/format";
import { toFailure } from "../../../lib/useAsync";
import { useConnection, useConnectionKind } from "../../../product/state/connection";
import { navigate, parseRoute, SETTINGS_SECTIONS, useRoute, type Route } from "../../../product/state/route";
import { useUi, type PaletteStart } from "../../../product/state/ui";
import { useVisibleProjects, useWorkspace } from "../../../product/state/workspace";
import { reopenWelcome, useWelcomeProgress } from "../../../product/state/welcomeSteps";
import { ProjectBadge } from "../../../product/ui/badges";
import { NativeButton } from "../../../ui/native";
import { AddProjectPalette } from "./AddProjectPalette";
import { loadFrecency, rankEntries, recordUse, saveFrecency } from "./paletteRanking";
import { eligiblePlanThread } from "../../../product/state/planStep";
import { PlanStepSearch } from "./PlanStepSearch";
import { usePlanSearch } from "./usePlanSearch";
import { FilesNote, PullsNote, searchTitle, useCheckoutSearch, useMessageSearch, usePullSearch } from "./parts/paletteSearch";
import { resolvePaletteCommandContributions } from "./contributions/paletteCommandContributions";
import "./styles/palette.css";
import "./quickJump.css";

interface Entry {
  key: string;
  group: string;
  label: string;
  meta?: string;
  context?: string;
  icon: ReactNode;
  /** Extra words that find this entry, such as a thread's project and branch. */
  search?: string;
  /** Picking this row counts toward its frecency (threads and pull requests only). */
  track?: boolean;
  route:
    | Route
    | "add-project"
    | "new-in"
    | "project-overview"
    | "search-steps"
    | { overview: string }
    | "toggle-focus"
    | "toggle-privacy"
    | "toggle-theme"
    | "restart-session"
    | "welcome-steps"
    | { file: string; line: number | null; threadId: string; repoId?: string }
    | { message: string; thread: string };
}

const title = (section: string) =>
  section.charAt(0).toUpperCase() + section.slice(1);

export function CommandPalette({ start, onClose }: { start: PaletteStart; onClose(): void }) {
  const threads = useWorkspace((state) => state.threads);
  const allProjects = useWorkspace((state) => state.projects.data);
  const [adding, setAdding] = useState(start === "add-draft-project" || start === "add-project" || start === "add-project-url" || start === "add-project-new");
  const [subdialog, setSubdialog] = useState(false);
  const ref = useRef<HTMLDialogElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const [picker, setPicker] = useState<"new-in" | "project-overview" | null>(null);
  const pickingProject = picker !== null;
  const projects = useVisibleProjects();
  const [query, setQuery] = useState("");
  const route = useRoute();
  const layout = useLayoutWidth();
  const focused = useFocusView((state) => state.active);
  const { enabled: privacyMode, toggle: togglePrivacyMode } = useScreenSharePrivacy();
  const focusAllowed = start === "root" && canFocusChat(route.name === "thread" ? threads[route.id] : undefined, layout);
  const connection = useConnectionKind();
  const remote = useConnection((state) => state.remote);
  const projectId = useWorkspace((state) => route.name === "thread" ? eligiblePlanThread(state, route.id) : null);
  const canSearch = !!projectId && !connection && !remote;
  const [stepSource, setStepSource] = useState<{ id: string; project: string } | null>(null);
  const [active, setActive] = useState(0);

  useLayoutEffect(() => {
    const dialog = ref.current;
    if (!dialog) return;
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    dialog.showModal();
    searchRef.current?.focus();
    return () => {
      if (dialog.open) dialog.close();
      if (opener?.isConnected) opener.focus({ preventScroll: true });
    };
  }, []);

  const { found: fileFound, retry: retrySearch } = useCheckoutSearch(start, query);
  const messages = useMessageSearch(query, !searchTitle[start] && !pickingProject);
  const crewPreview = useConnection((state) => state.crewPreview);
  const welcome = useWelcomeProgress();
  const { pulls, status: pullStatus, retry: retryPulls } = usePullSearch(query, !searchTitle[start] && !pickingProject);
  const plans = usePlanSearch(start === "root" && !adding && !pickingProject && query.trim().length >= 2);
  const [book, setBook] = useState(() => loadFrecency());
  const chatIndex = useMemo(() => {
    if (start !== "root") return { recent: [], workers: new Set<string>() };
    const names = new Map<string, number>();
    for (const project of allProjects ?? []) names.set(project.name, (names.get(project.name) ?? 0) + 1);
    const projectLabels = new Map(allProjects?.map((project) => [
      project.id, (names.get(project.name) ?? 0) > 1 ? project.name + " · " + project.path : project.name,
    ]));
    const workers = new Set<string>();
    const rows = Object.values(threads).filter((thread) => {
      if (["side", "subagent", "crew"].includes(thread.lifecycle?.relation ?? "")) {
        workers.add(thread.id);
        return false;
      }
      return !thread.lifecycle?.archived_at;
    }).sort((a, b) => b.updated_at.localeCompare(a.updated_at));
    const repeats = new Set<string>();
    const seen = new Set<string>();
    const chats = rows.map((thread) => {
      const project = thread.scratch ? "No project" : projectLabels.get(thread.project_id) ?? "Project unavailable";
      const context = [project, thread.worktree?.branch].filter(Boolean).join(" · ");
      const key = JSON.stringify([thread.title, context]);
      if (seen.has(key)) repeats.add(key);
      seen.add(key);
      return { thread, context, key };
    });
    return { workers, recent: chats.map(({ thread, context, key }) => {
      const stamp = repeats.has(key) && !Number.isNaN(Date.parse(thread.updated_at)) ? dayStamp(thread.updated_at) : "";
      return {
        key: thread.id, track: true, group: "Chats", label: thread.title,
        meta: compactAge(thread.updated_at),
        context: stamp ? `${context} · ${stamp}` : context,
        search: context,
        icon: <MessageSquare size={16} aria-hidden />,
        route: { name: "thread", id: thread.id } as Route,
      };
    }) };
  }, [allProjects, threads, start]);
  const entries = useMemo<Entry[]>(() => {
    if (searchTitle[start]) {
      // Every row carries the repository and thread its read named, so picking one opens it there whatever the chip or the
      // route say by then.
      const { hits, scope } = fileFound;
      return hits.map((hit) => ({
        key: `${scope.threadId}:${scope.repoId ?? ""}:${hit.path}:${hit.line}`,
        group: searchTitle[start] ?? "",
        label: hit.text && start === "search" ? hit.text.trim() : hit.path,
        meta: start === "search" ? `${hit.path}:${hit.line}` : undefined,
        icon: <File size={16} aria-hidden />,
        route: {
          file: hit.path,
          line: hit.line || null,
          threadId: scope.threadId,
          ...(scope.repoId === undefined ? {} : { repoId: scope.repoId }),
        },
      }));
    }
    const optional = resolvePaletteCommandContributions({ crewPreview });
    const shortcuts: Entry[] = [
      { key: "new", group: "Commands", label: "New chat", icon: <SquarePen size={16} aria-hidden />, route: { name: "new", projectId: null } },
      { key: "add", group: "Commands", label: "Add project", icon: <FolderPlus size={16} aria-hidden />, route: "add-project" },
      { key: "welcome", group: "Navigate", label: "Project launcher", icon: <LayoutDashboard size={16} aria-hidden />, route: { name: "welcome" } },
      ...optional.commands.map((entry) => ({ ...entry, group: "Navigate" })),
    ];
    const actions: Entry[] = [
      ...(focusAllowed ? [{
        key: "focus", group: "Commands", label: focused ? "Exit Focus view" : "Focus view",
        meta: focused ? "Restore chat panes" : "Hide sidebar and side panel",
        icon: <MessageSquare size={16} aria-hidden />, route: "toggle-focus" as const,
      }] : []),
      {
        key: "privacy",
        group: "Commands",
        label: privacyMode ? "Turn off screen-sharing privacy mode" : "Turn on screen-sharing privacy mode",
        meta: privacyMode ? "On" : "Off",
        search: "privacy screen share redact hide mask sensitive",
        icon: <EyeOff size={16} aria-hidden />,
        route: "toggle-privacy",
      },
      { key: "theme", group: "Commands", label: "Toggle theme", icon: <SunMoon size={16} aria-hidden />, route: "toggle-theme" },
      { key: "new-in", group: "Commands", label: "New chat in...", icon: <SquarePen size={16} aria-hidden />, route: "new-in" },
      ...(projects?.length ? [{ key: "project-overview", group: "Commands", label: "Project overview", icon: <LayoutDashboard size={16} aria-hidden />, route: "project-overview" as const }] : []),
      ...(canSearch ? [{ key: "search-steps", group: "Commands", label: "Search plan steps", icon: <ListChecks size={16} aria-hidden />, route: "search-steps" as const }] : []),
      { key: "welcome-steps", group: "Commands", label: "Guided setup", search: "welcome steps", icon: <Sparkles size={16} aria-hidden />, route: "welcome-steps" },
      ...(parseRoute(window.location.hash).name === "thread"
        ? [
            { key: "restart", group: "Commands", label: "Restart agent session", icon: <RotateCcw size={16} aria-hidden />, route: "restart-session" as const },
          ]
        : []),
      ...optional.crew,
      ...SETTINGS_SECTIONS.map((section) => ({
        key: `settings:${section}`,
        group: "Settings",
        label: section === "crew" ? "Settings · Crew & Bots" : section === "harness" ? "Settings · Orbyn Harness" : section === "secrets" ? "Settings · Vault" : section === "safety" ? "Settings · Permissions & Safety" : section === "budgets" ? "Settings · Usage & Budgets" : section === "maintenance" ? "Settings · System & Shortcuts" : title(section),
        ...(section === "crew" ? { meta: "Team defaults and per-project overrides" } : section === "harness" ? { meta: "Built-in coding agent API keys and local models" } : {}),
        // The group's own word finds these, so "sett" and "settings" list the Settings pages.
        search: section === "crew" ? "settings preferences crew bots team" : section === "harness" ? "settings preferences harness orbyn harness api key openai anthropic deepseek gemini openrouter ollama local model custom endpoint" : section === "secrets" ? "settings preferences vault secrets privacy" : section === "safety" ? "settings preferences permissions safety" : section === "budgets" ? "settings preferences usage budgets spend caps" : section === "maintenance" ? "settings preferences system shortcuts keybindings projects account about" : "settings preferences",
        icon: <Settings size={16} aria-hidden />,
        route: { name: "settings", section } as Route,
      })),
    ];
    const { recent, workers } = chatIndex;
    const needle = query.trim().toLowerCase();
    const inProjects: Entry[] = (projects ?? []).map((project) => ({
      key: `in:${project.id}`,
      group: picker === "project-overview" ? "Project overview" : "Projects",
      label: project.name,
      context: picker === "new-in" ? undefined : project.path,
      search: project.path,
      icon: <ProjectBadge name={project.name} project={project} />,
      route: picker === "new-in" ? { name: "new", projectId: project.id }
        : picker === "project-overview" ? { overview: project.id } : { name: "project", projectId: project.id },
    }));
    const attached: Entry[] = plans.rows.filter(({ thread }) => !workers.has(thread.id)).map(({ plan, project, thread }) => ({
      key: `plan:${thread.id}:${plan.revision}`,
      group: "Attached plans",
      label: plan.title,
      context: `Open session · ${project} · ${thread.title}`,
      meta: plan.total_steps ? `${plan.completed_steps}/${plan.total_steps}` : undefined,
      icon: <ListChecks size={16} aria-hidden />,
      route: { name: "thread", id: thread.id },
    }));
    if (!needle && !pickingProject) {
      return [
        ...recent.slice(0, 3).map((entry) => ({ ...entry, group: "Recent chats" })),
        ...shortcuts,
        ...inProjects.slice(0, 6),
        ...recent.slice(3, 8).map((entry) => ({ ...entry, group: "More chats" })),
        ...actions.map((entry) => entry.group === "Commands" ? { ...entry, group: "More commands" } : entry),
      ];
    }
    const all = pickingProject ? inProjects : [...recent, ...inProjects, ...shortcuts, ...actions, ...attached];
    const words = needle.split(/\s+/).filter(Boolean);
    const found = (entry: Entry) => {
      const text = `${entry.label} ${entry.search ?? ""}`.toLowerCase();
      return words.every((word) => text.includes(word));
    };
    const inMessages: Entry[] = messages.filter((hit) => !workers.has(hit.thread_id)).map((hit) => ({
      key: `message:${hit.thread_id}:${hit.message_id}:${hit.seq}`,
      group: "Messages",
      label: hit.snippet,
      meta: hit.thread_title,
      icon: <TextSearch size={16} aria-hidden />,
      route: { message: hit.message_id, thread: hit.thread_id },
    }));
    const inPulls: Entry[] = pickingProject
      ? []
      : pulls.map(({ project_id, pull }) => ({
          key: `pull:${project_id}:${pull.number}`,
          track: true,
          group: "Pull requests",
          label: pull.title,
          meta: `#${pull.number}`,
          search: `${allProjects?.find((project) => project.id === project_id)?.name ?? ""} ${pull.head}`,
          icon: <GitPullRequest size={16} aria-hidden />,
          route: { name: "pulls", project: project_id, number: Number(pull.number) } as Route,
        }));
    const matching = needle ? [...all, ...inPulls].filter(found) : all;
    return [...rankEntries(matching, query, book, Date.now()).slice(0, 50), ...inMessages];
  }, [chatIndex, focusAllowed, focused, privacyMode, query, picker, pickingProject, projects, allProjects, fileFound, start, messages, crewPreview, pulls, book, plans.rows, canSearch]);

  useLayoutEffect(() => {
    ref.current?.querySelector<HTMLElement>("#palette-list button[data-active]")?.scrollIntoView?.({ block: "nearest" });
  }, [active, entries.length]);

  const choose = (entry: Entry | undefined) => {
    if (!entry) return;
    // Only a person's pick is remembered; opening the palette or listing rows writes nothing.
    if (entry.track) {
      const next = recordUse(book, entry.key, Date.now());
      setBook(next);
      saveFrecency(next);
    }
    if (entry.route === "toggle-focus") {
      if (!focusAllowed || route.name !== "thread") return;
      onClose();
      useFocusView.getState().toggle(route.id);
      return;
    }
    if (entry.route === "search-steps") {
      if (canSearch && route.name === "thread" && projectId) {
        setStepSource({ id: route.id, project: projectId });
        setQuery("");
        setActive(0);
      }
      return;
    }
    if (entry.route === "add-project") {
      setAdding(true);
      return;
    }
    if (entry.route === "restart-session") {
      onClose();
      const opened = parseRoute(window.location.hash);
      if (opened.name !== "thread") return;
      const { pushToast } = useUi.getState();
      api.restartSession(opened.id).then(
        () => pushToast("The next message starts a fresh agent session"),
        (failure: unknown) => pushToast(`Couldn't restart. ${toFailure(failure).message}`),
      );
      return;
    }
    if (entry.route === "welcome-steps") {
      onClose();
      reopenWelcome(welcome.next?.at ?? null);
      return;
    }
    if (entry.route === "toggle-privacy") {
      const next = togglePrivacyMode();
      useUi.getState().pushToast(next ? "Screen-sharing privacy mode on" : "Screen-sharing privacy mode off");
      onClose();
      return;
    }
    if (entry.route === "toggle-theme") {
      const { theme, setTheme } = useUi.getState();
      setTheme(theme === "dark" ? "light" : "dark");
      onClose();
      return;
    }
    if (typeof entry.route === "object" && "file" in entry.route) {
      // The row's own thread and repository, not the ones on screen now: the chip or the route can move before the list
      // drops the rows of the read that found it.
      const thread = useWorkspace.getState().threads[entry.route.threadId];
      if (thread) useUi.getState().revealFile(entry.route.file, entry.route.line, { threadId: thread.id, cwd: thread.cwd }, entry.route.repoId);
      onClose();
      return;
    }
    if (typeof entry.route === "object" && "message" in entry.route) {
      useUi.getState().revealMessage(entry.route.thread, entry.route.message);
      onClose();
      navigate({ name: "thread", id: entry.route.thread });
      return;
    }
    if (typeof entry.route === "object" && "overview" in entry.route) {
      onClose();
      openProjectOverview(entry.route.overview);
      return;
    }
    if (entry.route === "new-in" || entry.route === "project-overview") {
      setPicker(entry.route);
      setQuery("");
      setActive(0);
      return;
    }
    onClose();
    navigate(entry.route);
  };

  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      const step = event.key === "ArrowDown" ? 1 : -1;
      setActive((Math.min(active, entries.length - 1) + step + entries.length) % Math.max(entries.length, 1));
    } else if (event.key === "Enter") {
      event.preventDefault();
      choose(entries[Math.min(active, entries.length - 1)]);
    }
  };

  let group = "";
  return (
    <dialog
      ref={ref}
      className="palette"
      data-subdialog={subdialog || undefined}
      aria-label={start === "root" ? "Search chats" : "Command palette"}
      onCancel={(event) => {
        event.preventDefault();
        if (stepSource) setStepSource(null);
        else onClose();
      }}
      onClick={(event) => {
        if (event.target === ref.current) onClose();
      }}
    >
      {stepSource ? (
        <PlanStepSearch source={stepSource} onBack={() => setStepSource(null)} onClose={onClose}
          available={canSearch && route.name === "thread" && route.id === stepSource.id && projectId === stepSource.project} />
      ) : adding ? (
        <AddProjectPalette
          initialView={start === "add-project-url" ? "clone" : start === "add-project-new" ? "new" : "folders"}
          onClose={onClose}
          onSubdialog={setSubdialog}
        />
      ) : (
        <>
      <div className="palette-search">
        <Search size={16} aria-hidden />
        <input
          ref={searchRef}
          autoFocus
          role="combobox"
          aria-expanded
          aria-controls="palette-list"
          aria-label="Search"
          aria-activedescendant={entries.length ? "palette-entry-" + Math.min(active, entries.length - 1) : undefined}
          placeholder={searchTitle[start] ?? (pickingProject ? "Search projects" : "Search chats, projects and commands")}
          value={query}
          onChange={(event) => {
            setQuery(event.target.value);
            setActive(0);
          }}
          onKeyDown={(event) => {
            if (event.key === "Backspace" && pickingProject && query === "") setPicker(null);
            onKeyDown(event);
          }}
        />
      </div>
      <div className="palette-list" data-landing={start === "root" && !pickingProject && !query.trim() || undefined}>
        {fileFound.refused ? <FilesNote message={fileFound.refused.message} threadId={fileFound.scope.threadId} repoId={fileFound.scope.repoId} onRetry={retrySearch} /> : null}
        {plans.loading && <p className="sidebar-empty" role="status">Looking for attached plans…</p>}
        {plans.failed && <div className="palette-note" role="status">Couldn’t read attached plans. <NativeButton size="sm" variant="ghost" onClick={() => void plans.retry()}>Retry plans</NativeButton></div>}
        {entries.length === 0 && !plans.loading && pullStatus === "idle" && !fileFound.refused ? <p className="sidebar-empty">No results</p> : null}
        <div
          id="palette-list"
          role="listbox"
          aria-label={searchTitle[start] ?? (pickingProject ? "Projects" : "Search results")}
        >
          {entries.map((entry, at) => {
            const heading = entry.group !== group ? entry.group : null;
            const isActive = at === Math.min(active, entries.length - 1);
            group = entry.group;
            return (
              <Fragment key={entry.key}>
                {heading ? <div className="palette-group" role="presentation">{heading}</div> : null}
                <button
                  type="button"
                  role="option"
                  aria-selected={isActive}
                  tabIndex={-1}
                  id={"palette-entry-" + at}
                  aria-label={entry.context ? [entry.label, entry.context, entry.meta].filter(Boolean).join(" ") : undefined}
                  data-active={isActive || undefined}
                  onMouseEnter={() => setActive((prev) => (prev === at ? prev : at))}
                  onClick={() => choose(entry)}
                >
                  {entry.icon}
                  {entry.context ? (
                    <span className="palette-context">
                      <span className="palette-title">{entry.label}</span>
                      <small>{entry.context}</small>
                    </span>
                  ) : <span className="palette-title">{entry.label}</span>}
                  {entry.meta ? <span>{entry.meta}</span> : null}
                </button>
              </Fragment>
            );
          })}
        </div>
        {pullStatus !== "idle" ? <PullsNote status={pullStatus} heading={!entries.some((entry) => entry.group === "Pull requests")} onRetry={retryPulls} /> : null}
      </div>
      <footer className="palette-foot">
        <span>
          <kbd>↑</kbd>
          <kbd>↓</kbd> Navigate
        </span>
        <span>
          <kbd>Enter</kbd> Select
        </span>
        <span>
          <kbd>Esc</kbd> Close
        </span>
      </footer>
        </>
      )}
    </dialog>
  );
}
