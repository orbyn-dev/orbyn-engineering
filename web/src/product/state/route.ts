import { useSyncExternalStore } from "react";
import { deferNavigation, navigationSnapshot } from "./navigationGuard";
import type { ProjectSettingsSelection } from "../../generated/ProjectSettingsSelection";

export const SETTINGS_SECTIONS = ["general", "account", "appearance", "chat", "keybindings", "providers", "projects", "source-control", "crew", "secrets", "maintenance"] as const;
export type SettingsSection = (typeof SETTINGS_SECTIONS)[number];
export const SOURCE_CONTROL_TABS = ["git-prs", "worktrees", "forges"] as const;
export type SourceControlTab = (typeof SOURCE_CONTROL_TABS)[number];
const RETIRED_GIT_ROWS: Record<string, string> = {
  "remove-agent-credits-on-merge": "coauthor-attribution", naming: "branch-naming",
  "automatic-cleanup": "automatic-worktree-cleanup", "delete-settled": "delete-settled-worktrees",
  "guide-instructions": "review-guides", "guide-model": "review-guides",
};
const RETIRED_ABOUT_ROWS = new Map<string, string>([["triage", "triage"], ["app-update-mode", "app-update-mode"]]);
const DROPPED_THREAD_ROWS = new Set(["group-by-project", "add-a-preset", "text-generators", "continue-after-update"]);
const RETIRED_THREAD_ROWS = new Map<string, string>([["title-instructions", "name-new-threads"]]);

/** Active pages inside a Settings page, keyed by parent section. Retired `#/settings/appearance/theme-editor` redirects to Appearance. */
const SETTINGS_SUBPAGES = new Map<SettingsSection, readonly string[]>();
export type SettingsSubPage = "theme-editor";
/** What a row key in an address may be: lower-case words joined by hyphens, short. Anything else names no row. */
const ROW_KEY = /^[a-z0-9]+(?:-[a-z0-9]+)*$/;

/** The Crew home tabs shown in the simplified 3-tab Crew view. */
export const CREW_HOME_TABS = ["team", "activity", "inbox"] as const;

/** All Crew route tabs (including legacy tabs kept for address compatibility). */
export const CREW_TABS = ["team", "activity", "inbox", "setup", "approvals", "trust", "background", "review", "flow", "board", "map", "lanes"] as const;
export type CrewTab = (typeof CREW_TABS)[number];

/**
 * The sub-views of the Review tab (`#/crew/review/dashboard`), the row the designs draw inside that tab (Crew Designs "20. Review
 * queue" names them; each frame below draws its own). The Merge queue is drawn by the `mergequeue-*` frames, the Digest by
 * `digest-daily` and `digest-empty`, and the Dashboard by the `dash-*` frames. The Trust and Background sub-views the row also
 * names have no address yet, for different reasons: the `background-*` frames draw the Crew Background tab, which is built, and
 * Trust's frames (`trust-scores`, `trust-reviewers`, `trust-low-sample`, `trust-crew-vs-solo`) are drawn but wait on three missing
 * reads — rework, per-finding reviewer precision and solo runs.
 */
export const CREW_REVIEW_VIEWS = ["merge-queue", "digest", "dashboard"] as const;
export type CrewReviewView = (typeof CREW_REVIEW_VIEWS)[number];

export const CREW_SETTINGS_PAGES = ["areas", "thresholds", "capacity", "coverage", "escapes", "possible", "escape-dashboard", "escape-settings", "escape", "oracle", "oracle-report", "backtest", "estimate", "report", "lessons", "lesson", "lesson-add", "skill-proposal"] as const;
export type CrewSettingsPage = (typeof CREW_SETTINGS_PAGES)[number];

/** Dead Crew Settings pages retired under #3801 and #4588: their old addresses land on Settings › Crew with the unavailable note. */
export const RETIRED_CREW_SETTINGS_PAGES: readonly CrewSettingsPage[] = ["thresholds", "escape-settings", "oracle", "oracle-report", "backtest", "estimate", "report"];

/** Where the coverage map was opened from. It comes from the address the link carried, never from history: no origin, no way back drawn. */
export const CREW_ORIGINS = ["capacity", "escapes"] as const;
export type CrewOrigin = (typeof CREW_ORIGINS)[number];

export type Route =
  | { name: "home" }
  /** An address that names no screen: the page says so instead of drawing another page's fallback. */
  | { name: "not-found"; path: string }
  | { name: "thread"; id: string }
  | { name: "new"; projectId: string | null }
  /** A project with no threads: the empty screen, or the composer once it has some. */
  | { name: "project"; projectId: string }
  | { name: "trust"; projectId: string; threadId: string | null }
  | {
      name: "settings";
      section: SettingsSection | null;
      /** Inner tab on Git & Pull Requests (`#/settings/source-control?tab=worktrees`). */
      tab?: SourceControlTab;
      /** A page inside the section (the Theme editor in Appearance). */
      sub?: SettingsSubPage;
      /** A row on the page the address names (`#/settings/chat/search-engine`): the page's own row key, never a row id. Settings looks it up in its row list and ignores one it does not have. */
      row?: string;
      /** The page name an address carried that Settings does not have: General opens with a note. Never written back to an address. */
      unknown?: string;
      unknownCrewPage?: boolean;
      selection?: ProjectSettingsSelection;
      machine?: string;
      task?: string;
      /** With `task`: open the editor instead of the task page. */
      edit?: boolean;
      /**
       * Settings › Crew › Autopilot by area (and its thresholds), for the repository `repo` (the first one when absent), or a
       * page that picks its own project: Review capacity and its coverage map, the escape log and one escape (`id`), the reviewer
       * backtest, its estimate and one run's report (`id`), and the lessons list, one lesson (`id`) and the add page.
       */
      crewPage?: CrewSettingsPage;
      repo?: string;
      /** With the coverage page: the page whose link opened it, so it can offer the way back. */
      from?: CrewOrigin;
      /** With the coverage page: one area selected for per-file drill-down (`?area=`). */
      area?: string;
      /** The escape, backtest run or lesson an `escape`, `report` or `lesson` page names. */
      id?: string;
    }
  | { name: "archive" }
  | { name: "usage" }
  /** The Welcome page: open or clone a project, connect a tracker, pick the engine, go back to a project. */
  | { name: "welcome" }
  | { name: "skills"; skill?: string; projectId?: string }
  | { name: "tasks"; task?: string; edit?: boolean }
  | { name: "memory"; projectId?: string }
  | { name: "gate" }
  | { name: "inspect" }
  | { name: "plugins"; plugin?: string }
  | { name: "security-review"; reportId?: string; findingId?: string }
  /** Crew Preview: drawn only while the service says Crew is on. `view` is a sub-view of the tab it sits in, `repo` the project a sub-view or setup opens for, and `filter` narrows Activity (e.g. `reviewer`). */
  | { name: "crew"; tab: CrewTab; goal?: string; task?: string; view?: CrewReviewView; repo?: string; days?: 30 | 60 | 90; filter?: "reviewer" }
  /** The list, or one pull request of one project, or a branch that has no pull request yet (the `pr-detail-none` page of issue 506, read through `GET /api/projects/{id}/branches/detail`). `number` and `branch` are mutually exclusive. `run` names the tab the way in asked for (`?run=1`): the list's Crew run marker opens the pull request on its Run page. */
  /** A pull request is a project's and a number's; `repo` names which of the project's repositories it is in, absent for the project's own. */
  | { name: "pulls"; project?: string; number?: number; branch?: string; run?: boolean; repo?: string }
  /** The issues of the connected trackers, or one issue by its tracker, scope and key (a key is unique only within a scope). Drawn only while the service reports issues. */
  | { name: "issues"; tracker?: string; scope?: string; key?: string };

const enc = encodeURIComponent;

/** Where each Settings › Crew page lives under `#/settings/crew/`. */
const CREW_PAGE_PATH: Record<CrewSettingsPage, string> = {
  areas: "areas", thresholds: "areas/thresholds", capacity: "capacity", coverage: "capacity/coverage",
  escapes: "escapes", possible: "escapes/possible", "escape-dashboard": "escapes/dashboard",
  "escape-settings": "escapes/settings", escape: "escapes/detail", oracle: "oracle", "oracle-report": "oracle/report",
  backtest: "backtest", estimate: "backtest/estimate", report: "backtest/report",
  lessons: "lessons", lesson: "lessons/lesson", "lesson-add": "lessons/add", "skill-proposal": "lessons/proposal",
};
const CREW_PAGES_WITH_REPO: readonly CrewSettingsPage[] = ["areas", "thresholds", "capacity", "coverage", "escapes", "possible", "escape-dashboard", "oracle", "oracle-report", "lessons", "lesson", "lesson-add", "skill-proposal"];
const CREW_PAGES_WITH_ORIGIN: readonly CrewSettingsPage[] = ["coverage"];
const CREW_PAGES_WITH_AREA: readonly CrewSettingsPage[] = ["coverage"];
const CREW_PAGES_WITH_ID: readonly CrewSettingsPage[] = ["escape", "oracle-report", "report", "lesson", "skill-proposal"];

// Same grammar as Core Flow valid_id. A locator identifies a read, never an action.
export const isCrewTaskId = (id: string): boolean => /^[A-Za-z0-9_:-][A-Za-z0-9_.:-]{0,95}$/.test(id);

export function canonicalCrewRoute(
  route: Extract<Route, { name: "crew" }>,
): Extract<Route, { name: "crew" }> {
  const validTask = route.task && isCrewTaskId(route.task) ? route.task : undefined;
  switch (route.tab) {
    case "team":
    case "trust":
      return { name: "crew", tab: "team", ...(route.repo ? { repo: route.repo } : {}) };
    case "inbox":
    case "approvals":
      return { name: "crew", tab: "inbox", ...(route.repo ? { repo: route.repo } : {}) };
    case "setup":
      return { name: "crew", tab: "setup", ...(route.repo ? { repo: route.repo } : {}) };
    case "review":
      return {
        name: "crew",
        tab: "activity",
        filter: "reviewer",
        ...(route.view ? { view: route.view } : {}),
        ...(route.repo ? { repo: route.repo } : {}),
      };
    case "flow":
    case "board":
    case "map":
    case "lanes":
    case "background":
      return {
        name: "crew",
        tab: "activity",
        ...(validTask !== undefined ? { task: validTask } : {}),
      };
    case "activity":
      return {
        name: "crew",
        tab: "activity",
        ...(route.filter === "reviewer" ? { filter: "reviewer" } : {}),
        ...(route.view ? { view: route.view } : {}),
        ...(route.goal ? { goal: route.goal } : {}),
        ...(validTask !== undefined ? { task: validTask } : {}),
        ...(route.repo ? { repo: route.repo } : {}),
      };
  }
}

export function routeHref(route: Route): string {
  switch (route.name) {
    case "home":
      return "#/";
    case "not-found":
      // The address as it arrived: a not-found page never rewrites what the person asked for.
      return route.path ? `#/${route.path}` : "#/";
    case "thread":
      return `#/threads/${enc(route.id)}`;
    case "new":
      return route.projectId ? `#/new/${enc(route.projectId)}` : "#/new";
    case "project":
      return `#/projects/${enc(route.projectId)}`;
    case "trust":
      return `#/trust/${enc(route.projectId)}${route.threadId ? `/${enc(route.threadId)}` : ""}`;
    case "archive":
      return "#/archive";
    case "usage":
      return "#/usage";
    case "welcome":
      return "#/welcome";
    case "skills":
      return (route.skill === undefined ? "#/skills" : `#/skills/${enc(route.skill)}`) +
        (route.projectId ? `?project=${enc(route.projectId)}` : "");
    case "tasks": {
      const params = new URLSearchParams();
      if (route.task !== undefined) {
        params.set("task", route.task);
        if (route.edit) params.set("edit", "1");
      }
      return params.size ? `#/tasks?${params}` : "#/tasks";
    }
    case "memory":
      return route.projectId ? `#/memory?project=${enc(route.projectId)}` : "#/memory";
    case "gate":
      return "#/gate";
    case "inspect":
      return "#/inspect";
    case "plugins":
      return route.plugin ? `#/plugins/${enc(route.plugin)}` : "#/plugins";
    case "security-review":
      if (route.reportId !== undefined && route.findingId !== undefined) {
        return `#/security-review/${enc(route.reportId)}/findings/${enc(route.findingId)}`;
      }
      if (route.reportId !== undefined) {
        return `#/security-review/${enc(route.reportId)}`;
      }
      return "#/security-review";
    case "crew": {
      if (route.task !== undefined && !isCrewTaskId(route.task)) return "#/";
      const canonical = canonicalCrewRoute(route);
      switch (canonical.tab) {
        case "team":
        case "inbox":
          return `#/crew/${canonical.tab}${canonical.repo ? `?project=${enc(canonical.repo)}` : ""}`;
        case "setup":
          return canonical.repo ? `#/crew/setup?project=${enc(canonical.repo)}` : "#/crew/setup";
        case "activity": {
          const params = new URLSearchParams();
          if (canonical.filter === "reviewer") params.set("filter", "reviewer");
          if (canonical.view !== undefined) params.set("view", canonical.view);
          if (canonical.task !== undefined) params.set("task", canonical.task);
          if (canonical.repo) params.set("project", canonical.repo);
          if (canonical.goal) params.set("goal", canonical.goal);
          return params.size ? `#/crew/activity?${params}` : "#/crew/activity";
        }
        default:
          return "#/crew/team";
      }
    }
    case "pulls":
      if (route.project !== undefined && route.number !== undefined) {
        const query = [...(route.run ? ["run=1"] : []), ...(route.repo ? [`repo=${enc(route.repo)}`] : [])].join("&");
        return `#/pulls/${enc(route.project)}/${route.number}${query ? `?${query}` : ""}`;
      }
      // A branch with no pull request: `branch/<name>` cannot be read as a number, so it never collides with the pull-request form.
      if (route.project !== undefined && route.branch !== undefined) return `#/pulls/${enc(route.project)}/branch/${enc(route.branch)}`;
      return "#/pulls";
    case "issues":
      return route.tracker !== undefined && route.scope !== undefined && route.key !== undefined ? `#/issues/${enc(route.tracker)}/${enc(route.scope)}/${enc(route.key)}` : "#/issues";
    case "settings": {
      const base = route.section ? `#/settings/${route.section}` : "#/settings";
      const path = route.section === "crew" && route.crewPage ? `${base}/${CREW_PAGE_PATH[route.crewPage]}`
        : route.section && route.sub && SETTINGS_SUBPAGES.get(route.section)?.includes(route.sub) ? `${base}/${route.sub}`
        : route.section && route.section !== "crew" && route.row && ROW_KEY.test(route.row) ? `${base}/${route.row}` : base;
      const params = new URLSearchParams();
      if (route.section === "source-control" && route.tab && route.tab !== "git-prs") params.set("tab", route.tab);
      if (route.machine !== undefined) params.set("machine", route.machine);
      if (route.selection?.kind === "project_group" || route.selection?.kind === "checkout") params.set("project", route.selection.group_key);
      if (route.selection?.kind === "checkout") params.set("checkout", route.selection.project_id);
      if (route.repo !== undefined && route.section === "crew" && (!route.crewPage || CREW_PAGES_WITH_REPO.includes(route.crewPage))) params.set("repo", route.repo);
      if (route.from !== undefined && route.crewPage && CREW_PAGES_WITH_ORIGIN.includes(route.crewPage)) params.set("from", route.from);
      if (route.area !== undefined && route.area !== "" && route.crewPage && CREW_PAGES_WITH_AREA.includes(route.crewPage)) params.set("area", route.area);
      if (route.id !== undefined && route.crewPage && CREW_PAGES_WITH_ID.includes(route.crewPage)) params.set("id", route.id);
      if (route.task !== undefined) params.set("task", route.task);
      if (route.task !== undefined && route.edit) params.set("edit", "1");
      return params.size ? `${path}?${params}` : path;
    }
  }
}

/** The Settings › Crew page an address names, with the project or id it carries; an unknown page is the Crew page itself. */
function crewPageOf(second: string | undefined, third: string | undefined, params: URLSearchParams): { unknownCrewPage?: boolean; crewPage?: CrewSettingsPage; repo?: string; from?: CrewOrigin; area?: string; id?: string } {
  const both = [second, third].filter(Boolean).join("/");
  // A longer address wins; an unknown sub-page is its parent (`areas/xyz` is Autopilot by area).
  const page = CREW_SETTINGS_PAGES.find((entry) => CREW_PAGE_PATH[entry] === both) ?? CREW_SETTINGS_PAGES.find((entry) => CREW_PAGE_PATH[entry] === second);
  if (!both && params.has("repo")) return { repo: params.get("repo") ?? "" };
  if (!page) return both ? { unknownCrewPage: true } : {};
  if (RETIRED_CREW_SETTINGS_PAGES.includes(page)) return { unknownCrewPage: true };
  const origin = CREW_ORIGINS.find((entry) => entry === params.get("from"));
  const rawArea = params.get("area");
  const area = rawArea !== null && rawArea !== "" ? rawArea : undefined;
  return {
    crewPage: page,
    ...(CREW_PAGE_PATH[page] !== both ? { unknownCrewPage: true } : {}),
    ...(CREW_PAGES_WITH_ORIGIN.includes(page) && origin ? { from: origin } : {}),
    ...(CREW_PAGES_WITH_AREA.includes(page) && area !== undefined ? { area } : {}),
    ...(CREW_PAGES_WITH_REPO.includes(page) && params.has("repo") ? { repo: params.get("repo") ?? "" } : {}),
    ...(CREW_PAGES_WITH_ID.includes(page) && params.has("id") ? { id: params.get("id") ?? "" } : {}),
  };
}

/** A segment as typed: a malformed escape names nothing rather than throwing. */
function segmentOf(part: string): string {
  try {
    return decodeURIComponent(part);
  } catch {
    return part;
  }
}

export function parseRoute(hash: string): Route {
  const separator = hash.indexOf("?");
  const path = separator < 0 ? hash : hash.slice(0, separator);
  const search = separator < 0 ? "" : hash.slice(separator + 1);
  const params = new URLSearchParams(search);
  /** The address as typed, without `#/`: a path that names no screen still has one to keep and show. */
  const address = path.replace(/^#\/?/, "");
  if (hash.startsWith("#/crew/flow/task")) {
    const segment = /^#\/crew\/flow\/task\/([^/?#]+)$/.exec(hash)?.[1];
    const task = segment === undefined ? null : segmentOf(segment);
    return task !== null && isCrewTaskId(task) ? { name: "crew", tab: "activity", task } : { name: "not-found", path: address };
  }
  // Legacy Settings › Crew › Dashboard addresses redirect to Crew Activity filtered to Reviewer.
  const legacy = address.split("/").filter(Boolean).map(segmentOf);
  if (legacy.length === 3 && legacy[0] === "settings" && legacy[1] === "crew" && legacy[2] === "dashboard") {
    const repo = (params.get("repo") ?? "").trim();
    return {
      name: "crew",
      tab: "activity",
      filter: "reviewer",
      ...(repo ? { repo } : {}),
    };
  }
  const parts = address
    .split("/")
    .filter(Boolean)
    .map(segmentOf);
  const [head, first, second, third] = parts;
  switch (head) {
    case "threads":
      return first ? { name: "thread", id: first } : { name: "home" };
    case "new":
      return { name: "new", projectId: first ?? null };
    case "projects":
      return first ? { name: "project", projectId: first } : { name: "home" };
    case "trust":
      return first ? { name: "trust", projectId: first, threadId: second ?? null } : { name: "home" };
    case "archive":
      return { name: "archive" };
    case "usage":
      return { name: "usage" };
    case "welcome":
      return { name: "welcome" };
    case "skills":
      return { name: "skills", ...(first ? { skill: first } : {}), ...(params.get("project") ? { projectId: params.get("project")! } : {}) };
    case "tasks":
      return { name: "tasks", ...(params.has("task") ? { task: params.get("task") ?? "", ...(params.get("edit") === "1" ? { edit: true } : {}) } : {}) };
    case "memory":
      return { name: "memory", ...(params.get("project") ? { projectId: params.get("project")! } : {}) };
    case "gate":
    case "review-gate":
      return { name: "gate" };
    case "inspect":
      return { name: "inspect" };
    case "plugins": {
      const plugin = first?.trim();
      return plugin ? { name: "plugins", plugin } : { name: "plugins" };
    }
    case "security-review":
      if (first && second === "findings" && third) {
        return { name: "security-review", reportId: first, findingId: third };
      }
      if (first) {
        return { name: "security-review", reportId: first };
      }
      return { name: "security-review" };
    case "crew": {
      if (first === "review-gate" || first === "review_gate") {
        return { name: "crew", tab: "activity", filter: "reviewer" };
      }
      const tab = CREW_TABS.find((entry) => entry === first) ?? "team";
      if (tab === "setup") {
        const rawProject = params.get("project") ?? params.get("repo");
        return rawProject ? { name: "crew", tab, repo: rawProject } : { name: "crew", tab };
      }
      if (tab === "activity") {
        const filterParam = params.get("filter") ?? params.get("role");
        const viewParam = params.get("view");
        const view = CREW_REVIEW_VIEWS.find((entry) => entry === viewParam);
        const goal = params.get("goal")?.trim();
        const rawTask = params.get("task");
        const task = rawTask !== null && isCrewTaskId(rawTask) ? rawTask : undefined;
        const repo = params.get("project")?.trim() || params.get("repo")?.trim() || "";
        return {
          name: "crew",
          tab: "activity",
          ...(filterParam === "reviewer" ? { filter: "reviewer" } : {}),
          ...(view ? { view } : {}),
          ...(goal ? { goal } : {}),
          ...(task !== undefined ? { task } : {}),
          ...(repo ? { repo } : {}),
        };
      }
      const repo = params.get("project")?.trim() || params.get("repo")?.trim() || "";
      const view = tab === "review" ? CREW_REVIEW_VIEWS.find((entry) => entry === second) : undefined;
      return canonicalCrewRoute({
        name: "crew",
        tab,
        ...(view ? { view } : {}),
        ...((tab === "review" || tab === "team" || tab === "inbox") && repo ? { repo } : {}),
      });
    }
    case "pulls": {
      const number = Number(second);
      if (first && Number.isInteger(number) && number > 0) return { name: "pulls", project: first, number, ...(params.get("run") === "1" ? { run: true } : {}), ...(params.get("repo") ? { repo: params.get("repo")! } : {}) };
      // `pulls/<project>/branch/<name>`: the branch that has no pull request yet.
      if (first && second === "branch" && third) return { name: "pulls", project: first, branch: third };
      return { name: "pulls" };
    }
    case "issues":
      return first && second && third ? { name: "issues", tracker: first, scope: second, key: third } : { name: "issues" };
    case "settings": {
      if (first === "archive") return { name: "archive" };
      if (first === "connections") return { name: "settings", section: "maintenance" };
      if (first === "about") {
        const mapped = second && ROW_KEY.test(second) ? RETIRED_ABOUT_ROWS.get(second) : undefined;
        return { name: "settings", section: "maintenance", ...(mapped ? { row: mapped } : {}) };
      }
      if (first === "appearance" && (second === "default-theme" || second === "environment-icon")) return { name: "settings", section: "maintenance", row: second };
      if (first === "tools") return { name: "plugins", plugin: second === "streaming-voice" ? "streaming_voice" : second === "computer-use" ? "computer_use" : "mcp" };
      if (first === "browser") return { name: "plugins", plugin: "browser" };
      if (first === "tasks") return { name: "tasks", ...(params.has("task") ? { task: params.get("task") ?? "", ...(params.get("edit") === "1" ? { edit: true } : {}) } : {}) };
      if (first === "labs") {
        if (second === "multiline-rows") return { name: "settings", section: "appearance", row: "wrap-titles" };
        if (second === "context-window-indicator") return { name: "settings", section: "chat", row: "context-window-indicator" };
        return { name: "plugins", plugin: "labs" };
      }
      // Presence matters: stale and empty IDs remain explicit instead of widening scope.
      const selection: ProjectSettingsSelection | undefined = params.has("checkout")
        ? { kind: "checkout", group_key: params.get("project") ?? "", project_id: params.get("checkout") ?? "" }
        : params.has("project") ? { kind: "project_group", group_key: params.get("project") ?? "" } : undefined;
      const machineProp = params.has("machine") ? { machine: params.get("machine") ?? "" } : {};
      if (first === "diffs" || first === "worktrees") {
        const mapped = second && ROW_KEY.test(second) ? (RETIRED_GIT_ROWS[second] ?? second) : undefined;
        const dropped = first === "diffs" && (second === "diff-view" || second === "ignore-whitespace-changes");
        return { name: "settings", section: "source-control", ...(first === "worktrees" ? { tab: "worktrees" as const } : {}), ...(mapped && !dropped ? { row: mapped } : {}), ...(selection ? { selection } : {}), ...machineProp };
      }
      if (first === "general" && second === "poll-pull-requests") return { name: "settings", section: "source-control", row: "poll-pull-requests", ...(selection ? { selection } : {}), ...machineProp };
      if (first === "threads") {
        const mapped = second && ROW_KEY.test(second) && !DROPPED_THREAD_ROWS.has(second) ? (RETIRED_THREAD_ROWS.get(second) ?? second) : undefined;
        return { name: "settings", section: "chat", ...(mapped ? { row: mapped } : {}), ...(selection ? { selection } : {}), ...machineProp };
      }
      if (first === "chat" && second === "while-a-turn-runs-enter") return { name: "settings", section: "chat", row: "enter-while-running", ...(selection ? { selection } : {}), ...machineProp };
      if (first === "chat" && second === "warm-next-turn") return { name: "settings", section: "providers", ...(selection ? { selection } : {}), ...machineProp };
      const retiredThemeEditor = first === "appearance" && second === "theme-editor";
      const section = SETTINGS_SECTIONS.find((entry) => entry === first) ?? null;
      const tab = section === "source-control" ? SOURCE_CONTROL_TABS.find((entry) => entry === params.get("tab")) : undefined;
      const sub = !retiredThemeEditor && section && second ? SETTINGS_SUBPAGES.get(section)?.find((entry) => entry === second) : undefined;
      const row = retiredThemeEditor ? undefined : section && section !== "crew" && !sub && second && ROW_KEY.test(second) ? second : undefined;
      return {
        name: "settings",
        section,
        ...(tab && tab !== "git-prs" ? { tab } : {}),
        ...(sub ? { sub: sub as SettingsSubPage } : {}),
        ...(row ? { row } : {}),
        ...(first && !section ? { unknown: first } : {}),
        ...(selection ? { selection } : {}),
        ...machineProp,
        ...(first === "crew" ? crewPageOf(second, third, params) : {}),
        ...(first === "crew" && legacy.length > 4 ? { unknownCrewPage: true } : {}),
        ...(params.has("task") ? { task: params.get("task") ?? "", ...(params.get("edit") === "1" ? { edit: true } : {}) } : {}),
      };
    }
    default:
      // A path that matches no screen is its own route: it keeps the address and says not found.
      return address ? { name: "not-found", path: address } : { name: "home" };
  }
}

export function navigate(route: Route): void {
  const current = parseRoute(window.location.hash);
  const next = route.name === "settings" && !("selection" in route) && current.name === "settings"
    ? { ...route, selection: current.selection, machine: current.machine } : route;
  goToHash(routeHref(next).slice(1));
}

/**
 * Settings normally holds one entry. A Crew detail keeps one extra return step so Back restores
 * the actual picker scope, which can be All projects even when the detail shows one repository.
 */
const SETTINGS_ENTRY = "orbynSettings";
const CREW_PARENT = "orbynCrewParent";
const CREW_ENTRY = "orbynCrewEntry";

const holdsSettingsEntry = (state: unknown): boolean =>
  typeof state === "object" && state !== null && (state as Record<string, unknown>)[SETTINGS_ENTRY] === true;

// The parent address may have changed between Back and Forward. Match the history
// entry itself before replacing it with the requested Settings section or workspace.
function leaveCrewDetail(parent: string, destination: string): void {
  const restore = () => {
    const state = window.history.state;
    if (state?.[CREW_PARENT] === parent) return;
    window.removeEventListener("popstate", restore);
    if (state?.[CREW_ENTRY] === parent) window.history.replaceState(state, "", destination);
  };
  window.addEventListener("popstate", restore);
  window.history.back();
}

/**
 * Moves to a hash route. While a modal sheet holds its history entry (`history.state.sheet`), the
 * navigation replaces that entry instead of pushing one, and the sheet closes with it: the stack
 * [list, list + sheet] becomes [list, destination]. Typed addresses and links out can't be seen.
 */
export function goToHash(hash: string): void {
  if (deferNavigation(() => goToHash(hash))) return;
  const state = window.history.state as Record<string, unknown> | null;
  const sheet = state?.sheet === true;
  const next = parseRoute(`#${hash}`);
  if (next.name === "settings") {
    const held = holdsSettingsEntry(state);
    const current = parseRoute(window.location.hash);
    const crewRoot = current.name === "settings" && current.section === "crew" && !current.crewPage;
    const crewDetail = next.section === "crew" && next.crewPage;
    const parent = state?.[CREW_PARENT];
    if (typeof parent === "string" && !crewDetail) {
      leaveCrewDetail(parent, `#${hash}`);
      return;
    }
    if (!sheet && crewRoot && crewDetail) {
      const entry = crypto.randomUUID();
      window.history.replaceState({ ...state, [CREW_ENTRY]: entry }, "");
      window.history.pushState({ [SETTINGS_ENTRY]: held, [CREW_PARENT]: entry }, "", `#${hash}`);
    } else if (current.name === "settings" && !sheet) {
      // A direct visit has no workspace entry underneath it, even after changing sections.
      window.history.replaceState(state, "", `#${hash}`);
    } else {
      // Opening Settings consumes an active sheet's entry, or pushes its own.
      if (sheet) window.history.replaceState({ [SETTINGS_ENTRY]: true }, "", `#${hash}`);
      else window.history.pushState({ [SETTINGS_ENTRY]: true }, "", `#${hash}`);
    }
    // pushState and replaceState say nothing, so tell the router.
    window.dispatchEvent(new HashChangeEvent("hashchange"));
    return;
  }
  if (sheet) {
    window.history.replaceState(null, "", `#${hash}`);
    window.dispatchEvent(new HashChangeEvent("hashchange"));
    return;
  }
  window.location.hash = hash;
}

/** Skip the whole Settings visit, or replace a directly opened visit with the workspace. */
export function closeSettings(underneath: Route): void {
  if (deferNavigation(() => closeSettings(underneath))) return;
  const state = window.history.state;
  const parent = state?.[CREW_PARENT];
  if (holdsSettingsEntry(state)) window.history.go(parent ? -2 : -1);
  else if (typeof parent === "string") leaveCrewDetail(parent, routeHref(underneath));
  else redirect(underneath);
}

/** Swaps the current history entry for a route, so Back skips the screen that only passed the person on. */
export function redirect(route: Route): void {
  // Forward can still reopen a Crew detail whose parent is this same entry.
  const entry = window.history.state?.[CREW_ENTRY];
  window.history.replaceState(typeof entry === "string" ? { [CREW_ENTRY]: entry } : null, "", routeHref(route));
  window.dispatchEvent(new HashChangeEvent("hashchange"));
}

const routeListeners = new Set<() => void>();
let routeListening = false;
const notifyRoute = () => {
  for (const listener of routeListeners) listener();
};

const subscribe = (notify: () => void) => {
  if (!routeListening) {
    window.addEventListener("hashchange", notifyRoute);
    routeListening = true;
  }
  routeListeners.add(notify);
  return () => {
    routeListeners.delete(notify);
    if (routeListeners.size === 0) {
      window.removeEventListener("hashchange", notifyRoute);
      routeListening = false;
      lastHash = null;
      lastRoute = null;
    }
  };
};

let lastHash: string | null = null;
let lastRoute: Route | null = null;

export function useRoute(): Route {
  const hash = useSyncExternalStore(subscribe, () => navigationSnapshot(window.location.hash));
  if (hash === lastHash && lastRoute !== null) return lastRoute;
  lastHash = hash;
  lastRoute = parseRoute(hash);
  return lastRoute;
}
