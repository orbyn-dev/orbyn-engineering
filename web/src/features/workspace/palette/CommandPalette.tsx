import { openProjectOverview } from "../overview/overviewState";
import { Activity, LayoutDashboard, File, FolderPlus, GitPullRequest, Inbox, ListChecks, MessageSquare, RotateCcw, Search, Settings, ShieldCheck, SlidersHorizontal, Sparkles, SquarePen, SunMoon, TextSearch, TriangleAlert, Users } from "lucide-react";
import { useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent, type ReactNode } from "react";
import { api, pullsApi } from "../api";
import { compactAge } from "../../../lib/format";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useConnection, useConnectionKind } from "../../../product/state/connection";
import { navigate, parseRoute, SETTINGS_SECTIONS, useRoute, type Route } from "../../../product/state/route";
import { useUi, type PaletteStart } from "../../../product/state/ui";
import { useVisibleProjects, useWorkspace } from "../../../product/state/workspace";
import { reopenWelcome, useWelcomeProgress } from "../../../product/state/welcomeSteps";
import { ProjectBadge } from "../../../product/ui/badges";
import { useAccountAvailable } from "../../account";
import { usePickedRepo, useThreadRepos, TrustOffer } from "../../repos";
import { Button } from "../../../ui/controls";
import { AddProjectPalette } from "./AddProjectPalette";
import { loadFrecency, rankEntries, recordUse, saveFrecency } from "./paletteRanking";
import { eligiblePlanThread } from "../../../product/state/planStep";
import { PlanStepSearch } from "./PlanStepSearch";
import { usePlanSearch } from "./usePlanSearch";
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
    | "toggle-theme"
    | "restart-session"
    | "welcome-steps"
    | { file: string; line: number | null; threadId: string; repoId?: string }
    | { message: string; thread: string };
}

const title = (section: string) =>
  section.charAt(0).toUpperCase() + section.slice(1);

const searchTitle: Partial<Record<PaletteStart, string>> = {
  files: "Go to file",
  search: "Search in project",
};

/** The thread and repository one file read named, carried with its rows so a row opens where it was found. */
interface FileScope {
  threadId: string;
  repoId: string | undefined;
}

/**
 * One answer to the file palette: the rows the read found, and the scope that read named. The two travel together, so a row
 * always opens in the repository it was found in. The rows and the chip's repository otherwise change in different renders:
 * the chip reads state that moves at once, while `useAsync` drops its old data in an effect, so one committed render shows
 * rows found in the previous repository against the new one, and a selection landing there would open the wrong file (#1777).
 */
interface FileFound {
  hits: Awaited<ReturnType<typeof api.searchFiles>>;
  scope: FileScope;
  /** Set when the service refused the read because the repository is not trusted (`409 repo_untrusted`). */
  refused: ReturnType<typeof toFailure> | null;
}

const NOTHING_FOUND: FileFound = { hits: [], scope: { threadId: "", repoId: undefined }, refused: null };

/** Files or text in the open thread's checkout, read in the repository the explorer's chip names. */
function useCheckoutSearch(start: PaletteStart, query: string) {
  const route = parseRoute(window.location.hash);
  const threadId = route.name === "thread" ? route.id : null;
  const content = start === "search";
  const searching = threadId !== null && searchTitle[start] !== undefined;
  // A multi-repository thread searches the repository its chip names, the primary until the person picks
  // another: the read carries that `repo_id`, and absent (an ordinary thread, or the primary) is unchanged.
  const { repos, settled } = useThreadRepos(threadId ?? "", 0, searching);
  const repoId = usePickedRepo(threadId ?? "", repos).repoId;
  // The thread's repository list is read before the search: until it answers the chosen repository is unknown, so a search
  // now would be the primary's even while the explorer's chip names another, and its files would open in the wrong repository.
  // A settled, ordinary or failed read searches the primary as before.
  const ready = !searching || settled;
  const key = `palette:${start}:${threadId ?? ""}:${ready ? repoId ?? "primary" : "pending"}:${query}`;
  const found = useAsync<FileFound>(key, async (signal) => {
    // The scope is captured with the answer, not read again when a row is picked: it is the repository this read named.
    const scope = { threadId: threadId ?? "", repoId };
    if (!ready || !threadId || !query.trim() || !searchTitle[start]) return { hits: [], scope, refused: null };
    try {
      return { hits: await api.searchFiles(threadId, query.trim(), content, signal, repoId), scope, refused: null };
    } catch (error) {
      // The service refuses a read in a repository that is not trusted (`409 repo_untrusted`): the palette says so and offers
      // the trust prompt instead of drawing an empty list. The refusal belongs to the repository it was asked about, so it
      // carries that scope too. Every other outcome is the read's own error.
      const failure = toFailure(error);
      if (failure.status === 409 && failure.code === "repo_untrusted") return { hits: [], scope, refused: failure };
      throw error;
    }
  });
  return { found: found.data ?? NOTHING_FOUND, retry: found.reload };
}

const MESSAGE_SEARCH_MIN = 2;
const MESSAGE_SEARCH_DELAY_MS = 150;

/**
 * What "Go to file" and "Search in project" say when the service refuses the read because the repository is not trusted
 * (`409 repo_untrusted`): its own message as text, in the palette's own note line, and the shared trust offer a refused file read
 * shows (`TrustOffer`), so the repository can be trusted from here and the search read again. Trusting does not repeat the read;
 * the person's next keystroke, or the offer's own done, reads again.
 */
function FilesNote({ message, threadId, repoId, onRetry }: { message: string; threadId: string | null; repoId: string | undefined; onRetry(): void }) {
  return (
    <div className="palette-note" role="status">
      <TriangleAlert className="palette-note-icon" size={14} aria-hidden />
      {threadId && repoId
        ? <TrustOffer threadId={threadId} repoId={repoId} message={message} onDone={onRetry} />
        : <span>{message}</span>}
    </div>
  );
}

/** Whole messages across threads. The service decides when a query is long enough. */
function useMessageSearch(query: string, enabled: boolean) {
  const needle = query.trim();
  const hits = useAsync(`palette:messages:${enabled ? needle : ""}`, async (signal) => {
    if (!enabled || needle.length < MESSAGE_SEARCH_MIN) return [];
    await new Promise((done) => setTimeout(done, MESSAGE_SEARCH_DELAY_MS));
    if (signal.aborted) return [];
    return (await api.searchMessages(needle, signal)).hits;
  });
  return hits.data ?? [];
}

type PullList = Awaited<ReturnType<typeof pullsApi.list>>;
type PullEntry = PullList["pulls"][number];

/**
 * Open pull requests across projects, read from the list the Pull requests page uses, only once a query is typed.
 * A project whose forge could not be read is named by the service in the list's own `failed` rows rather than by
 * failing the whole answer, so those rows are what mark the group unreadable. Retry is the person's own re-read: the
 * service keeps a list for a while, so it asks for a fresh one instead of the answer it already served.
 */
function usePullSearch(query: string, enabled: boolean): { pulls: PullEntry[]; status: "idle" | "loading" | "error"; retry(): void } {
  const on = enabled && query.trim().length >= MESSAGE_SEARCH_MIN;
  const list = useAsync<PullList>(`palette:pulls:${on ? "on" : "off"}`, async (signal, how) => {
    if (!on) return { pulls: [], failed: [] };
    return pullsApi.list("open", "", signal, undefined, how.force);
  });
  const unreadable = list.status === "error" || (list.data?.failed ?? []).length > 0;
  return {
    pulls: list.data?.pulls ?? [],
    status: !on ? "idle" : list.status === "loading" ? "loading" : unreadable ? "error" : "idle",
    retry: list.reloadNow,
  };
}

/**
 * What the palette says in the Pull requests group while the list is read or cannot be (palette-prs-loading,
 * palette-prs-unreadable). A partial read can have rows under the group's heading already, so `heading` is false then:
 * the note sits under the one heading those rows drew.
 */
function PullsNote({ status, heading, onRetry }: { status: "loading" | "error"; heading: boolean; onRetry(): void }) {
  return (
    <div>
      {heading ? <div className="palette-group">Pull requests</div> : null}
      <div className="palette-note" role="status">
        {status === "error" ? <TriangleAlert className="palette-note-icon" size={14} aria-hidden /> : null}
        <span>{status === "loading" ? "Looking for pull requests…" : "Couldn’t read pull requests. Threads and commands still work."}</span>
        {status === "error" ? <Button small onClick={onRetry}>Retry</Button> : null}
      </div>
    </div>
  );
}

export function CommandPalette({ start, onClose }: { start: PaletteStart; onClose(): void }) {
  const threads = useWorkspace((state) => state.threads);
  const allProjects = useWorkspace((state) => state.projects.data);
  const [adding, setAdding] = useState(start === "add-draft-project" || start === "add-project" || start === "add-project-url" || start === "add-project-new");
  const [subdialog, setSubdialog] = useState(false);
  const ref = useRef<HTMLDialogElement>(null);
  const [picker, setPicker] = useState<"new-in" | "project-overview" | null>(null);
  const pickingProject = picker !== null;
  const projects = useVisibleProjects();
  const [query, setQuery] = useState("");
  const route = useRoute();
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
    return () => {
      if (dialog.open) dialog.close();
      if (opener?.isConnected) opener.focus();
    };
  }, []);

  const { found: fileFound, retry: retrySearch } = useCheckoutSearch(start, query);
  const messages = useMessageSearch(query, !searchTitle[start] && !pickingProject);
  const accountOn = useAccountAvailable();
  const crewPreview = useConnection((state) => state.crewPreview);
  const welcome = useWelcomeProgress();
  const { pulls, status: pullStatus, retry: retryPulls } = usePullSearch(query, !searchTitle[start] && !pickingProject);
  const plans = usePlanSearch(start === "root" && !adding && !pickingProject && query.trim().length >= 2);
  const [book, setBook] = useState(() => loadFrecency());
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
    const actions: Entry[] = [
      { key: "theme", group: "Actions", label: "Toggle theme", icon: <SunMoon size={16} aria-hidden />, route: "toggle-theme" },
      { key: "new", group: "Actions", label: "New thread", icon: <SquarePen size={16} aria-hidden />, route: { name: "new", projectId: null } },
      { key: "new-in", group: "Actions", label: "New thread in...", icon: <SquarePen size={16} aria-hidden />, route: "new-in" },
      ...(projects?.length ? [{ key: "project-overview", group: "Actions", label: "Project overview", icon: <LayoutDashboard size={16} aria-hidden />, route: "project-overview" as const }] : []),
      ...(canSearch ? [{ key: "search-steps", group: "Actions", label: "Search plan steps", icon: <ListChecks size={16} aria-hidden />, route: "search-steps" as const }] : []),
      { key: "welcome", group: "Actions", label: "Welcome", icon: <Sparkles size={16} aria-hidden />, route: { name: "welcome" } as Route },
      { key: "welcome-steps", group: "Actions", label: "Welcome steps", icon: <Sparkles size={16} aria-hidden />, route: "welcome-steps" },
      { key: "add", group: "Actions", label: "Add project", icon: <FolderPlus size={16} aria-hidden />, route: "add-project" },
      ...(parseRoute(window.location.hash).name === "thread"
        ? [
            { key: "restart", group: "Actions", label: "Restart agent session", icon: <RotateCcw size={16} aria-hidden />, route: "restart-session" as const },
          ]
        : []),
      ...(crewPreview
        ? [
            {
              key: "crew:team",
              group: "Crew",
              label: "Crew · Team",
              meta: "Your project bot team",
              search: "crew bots team chief of staff builder reviewer researcher",
              icon: <Users size={16} aria-hidden />,
              route: { name: "crew", tab: "team" } as Route,
            },
            {
              key: "crew:activity",
              group: "Crew",
              label: "Crew · Activity",
              meta: "Active runs and delegations",
              search: "crew activity runs delegations",
              icon: <Activity size={16} aria-hidden />,
              route: { name: "crew", tab: "activity" } as Route,
            },
            {
              key: "crew:reviewer-ledger",
              group: "Crew",
              label: "Crew · Reviewer ledger",
              meta: "Review gate passes and blockers",
              search: "crew reviewer ledger review gate blockers",
              icon: <ShieldCheck size={16} aria-hidden />,
              route: { name: "crew", tab: "activity", filter: "reviewer" } as Route,
            },
            {
              key: "crew:inbox",
              group: "Crew",
              label: "Crew · Inbox",
              meta: "Questions and held commands",
              search: "crew inbox needs you approvals",
              icon: <Inbox size={16} aria-hidden />,
              route: { name: "crew", tab: "inbox" } as Route,
            },
            {
              key: "crew:setup",
              group: "Crew",
              label: "Crew · Project setup",
              meta: "Configure roles with Chief of Staff",
              search: "crew project setup roles chief of staff",
              icon: <SlidersHorizontal size={16} aria-hidden />,
              route: { name: "crew", tab: "setup" } as Route,
            },
          ]
        : []),
      ...SETTINGS_SECTIONS.filter((section) => (section !== "account" || accountOn) && (section !== "crew" || crewPreview)).map((section) => ({
        key: `settings:${section}`,
        group: "Settings",
        label: section === "crew" ? "Settings · Crew" : title(section),
        ...(section === "crew" ? { meta: "Team defaults and per-project overrides" } : {}),
        // The group's own word finds these, so "sett" and "settings" list the Settings pages.
        search: section === "crew" ? "settings preferences crew bots team" : "settings preferences",
        icon: <Settings size={16} aria-hidden />,
        route: { name: "settings", section } as Route,
      })),
    ];
    const projectNames = new Map(allProjects?.map((project) => [project.id, project.name]));
    const recent = Object.values(threads)
      .filter((thread) => !thread.lifecycle?.archived_at)
      .sort((a, b) => b.updated_at.localeCompare(a.updated_at))
      .map((thread) => {
        const project = thread.scratch ? "No project" : projectNames.get(thread.project_id) ?? "Project unavailable";
        const context = [project, thread.worktree?.branch].filter(Boolean).join(" · ");
        return {
          key: thread.id,
          track: true,
          group: "Threads",
          label: thread.title,
          meta: compactAge(thread.updated_at),
          context,
          search: context,
          icon: <MessageSquare size={16} aria-hidden />,
          route: { name: "thread", id: thread.id } as Route,
        };
      });
    const needle = query.trim().toLowerCase();
    const inProjects: Entry[] = (projects ?? []).map((project) => ({
      key: `in:${project.id}`,
      group: picker === "project-overview" ? "Project overview" : "Projects",
      label: project.name,
      meta: picker === "project-overview" ? project.path : undefined,
      icon: <ProjectBadge name={project.name} project={project} />,
      route: picker === "project-overview" ? { overview: project.id } : { name: "new", projectId: project.id },
    }));
    const attached: Entry[] = plans.rows.map(({ plan, project, thread }) => ({
      key: `plan:${thread.id}:${plan.revision}`,
      group: "Attached plans",
      label: plan.title,
      context: `Open session · ${project} · ${thread.title}`,
      meta: plan.total_steps ? `${plan.completed_steps}/${plan.total_steps}` : undefined,
      icon: <ListChecks size={16} aria-hidden />,
      route: { name: "thread", id: thread.id },
    }));
    const all = pickingProject ? inProjects : [...actions, ...recent, ...attached];
    const words = needle.split(/\s+/).filter(Boolean);
    const found = (entry: Entry) => {
      const text = `${entry.label} ${entry.search ?? ""}`.toLowerCase();
      return words.every((word) => text.includes(word));
    };
    const inMessages: Entry[] = messages.map((hit) => ({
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
  }, [threads, query, picker, pickingProject, projects, allProjects, fileFound, start, messages, accountOn, crewPreview, pulls, book, plans.rows, canSearch]);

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
      setActive((active + step + entries.length) % Math.max(entries.length, 1));
    } else if (event.key === "Enter") {
      event.preventDefault();
      choose(entries[Math.min(active, entries.length - 1)]);
    }
  };

  let group = "";
  const noteAt = entries.some((entry) => entry.group === "Messages") ? entries.findIndex((entry) => entry.group === "Messages") : entries.length;
  return (
    <dialog
      ref={ref}
      className="palette"
      data-subdialog={subdialog || undefined}
      aria-label="Command palette"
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
          autoFocus
          role="combobox"
          aria-expanded
          aria-controls="palette-list"
          aria-label="Search"
          placeholder={searchTitle[start] ?? "Search or jump…"}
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
      <div id="palette-list" className="palette-list">
        {fileFound.refused ? <FilesNote message={fileFound.refused.message} threadId={fileFound.scope.threadId} repoId={fileFound.scope.repoId} onRetry={retrySearch} /> : null}
        {plans.loading && <p className="sidebar-empty" role="status">Looking for attached plans…</p>}
        {plans.failed && <div className="palette-note" role="status">Couldn’t read attached plans. <Button small tone="quiet" onClick={() => void plans.retry()}>Retry plans</Button></div>}
        {entries.length === 0 && !plans.loading && pullStatus === "idle" && !fileFound.refused ? <p className="sidebar-empty">No results</p> : null}
        {entries.map((entry, at) => {
          // The pull request line sits after the ranked groups, ahead of the messages.
          // The note keeps the heading only when the rows above it did not draw the group's own.
          const note = pullStatus !== "idle" && at === noteAt ? <PullsNote key="pulls-note" status={pullStatus} heading={group !== "Pull requests"} onRetry={retryPulls} /> : null;
          const heading = entry.group !== group ? entry.group : null;
          group = entry.group;
          return (
            <div key={entry.key}>
              {note}
              {heading ? <div className="palette-group">{heading}</div> : null}
              <button
                type="button"
                aria-label={entry.context ? [entry.label, entry.context, entry.meta].filter(Boolean).join(" ") : undefined}
                data-active={at === Math.min(active, entries.length - 1) || undefined}
                onMouseMove={() => setActive(at)}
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
            </div>
          );
        })}
        {pullStatus !== "idle" && noteAt >= entries.length ? <PullsNote status={pullStatus} heading={group !== "Pull requests"} onRetry={retryPulls} /> : null}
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
