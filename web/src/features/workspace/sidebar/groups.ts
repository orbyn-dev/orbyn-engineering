import type { Project, RunState, Thread, UpdateThread } from "../../../api/types";

/** The server's current state for a thread. The UI derives nothing further. */
export const threadRunState = (thread: Thread): RunState | null =>
  thread.active_run?.state ?? thread.last_run_state;

const DAY_MS = 86_400_000;

export type SidebarSection = "pinned" | "active" | "working" | "snoozed" | "settled";
export type DropSection = "pinned" | "active" | "settled";
export type ThreadSort = "updated_at" | "created_at";
export type ProjectSort = "updated_at" | "created_at";

export type ThreadSections = Record<SidebarSection, Thread[]>;

export interface DropTarget {
  section: DropSection;
  index: number;
}

const position = (thread: Thread) => thread.lifecycle?.position ?? 0;

/** The server's saved order: explicit positions hold, ties break by the active chat sort. */
const savedOrder = (sort: ThreadSort) => (a: Thread, b: Thread) =>
  position(a) - position(b) || b[sort].localeCompare(a[sort]) || b.created_at.localeCompare(a.created_at);

const newest = (a: Thread, b: Thread) => b.updated_at.localeCompare(a.updated_at);

const isSnoozed = (thread: Thread, now: number) => {
  const until = thread.lifecycle?.snoozed_until;
  return Boolean(until) && new Date(until ?? 0).getTime() > now;
};

export interface WorkingShelf {
  enabled: boolean;
  waiting: ReadonlySet<string>;
}

const FOLD_WORKING: WorkingShelf = { enabled: true, waiting: new Set() };

/** Where a thread sits, from its lifecycle and whether it needs your attention. */
export function sectionOf(
  thread: Thread,
  now: number,
  shelf: WorkingShelf = FOLD_WORKING,
): SidebarSection | null {
  const lifecycle = thread.lifecycle;
  if (!lifecycle) {
    if (thread.active_run) return "working";
    const unresolved = thread.last_run_state === "failed" || thread.last_run_state === "interrupted";
    const age = now - new Date(thread.updated_at).getTime();
    return unresolved || age < DAY_MS ? "active" : "settled";
  }
  if (lifecycle.archived_at || (lifecycle.relation === "side" || lifecycle.relation === "side_chat")) return null;
  if (lifecycle.settled_at) return "settled";
  if (isSnoozed(thread, now)) return "snoozed";
  if (lifecycle.pinned_at) return "pinned";
  const needsYou = thread.active_run?.state === "awaiting_approval";
  const failed = !thread.active_run && thread.last_run_state === "failed";
  const waiting = !failed && (lifecycle.watching === true || shelf.waiting.has(thread.id));
  const working = (thread.active_run && !needsYou) || (!thread.active_run && waiting);
  return shelf.enabled && working ? "working" : "active";
}

/** Parents of a delegated thread that is still running. */
export function waitingOnDelegates(threads: readonly Thread[]): ReadonlySet<string> {
  const waiting = new Set<string>();
  for (const thread of threads) {
    const parent = thread.lifecycle?.parent_thread_id;
    if (parent && thread.lifecycle?.relation === "subagent" && thread.active_run) waiting.add(parent);
  }
  return waiting;
}

/**
 * How urgently a thread wants the person: 0 needs them now, 1 failed, 2 anything else. A terminal waiting for the person
 * (`terminalWaiting`, from the attention store) needs them as much as an approval does.
 */
export function attentionRank(thread: Thread, terminalWaiting = false): number {
  if (terminalWaiting || thread.active_run?.state === "awaiting_approval") return 0;
  if (thread.lifecycle?.limit) return 2;
  if (!thread.active_run && thread.last_run_state === "failed") return 1;
  return 2;
}

export type LedgerKey = "needs" | "failed" | "running" | "done";
const LEDGER_ORDER: LedgerKey[] = ["needs", "failed", "running", "done"];

/** The Ledger section a thread sits in. */
export function ledgerKey(thread: Thread, terminalWaiting = false): LedgerKey {
  const rank = attentionRank(thread, terminalWaiting);
  return rank === 0 ? "needs" : rank === 1 ? "failed" : thread.active_run ? "running" : "done";
}

const NO_WAITING: ReadonlySet<string> = new Set();

const LEDGER_SECTIONS: { key: LedgerKey; label: string; tone: "warn" | "danger" | "ink" }[] = [
  { key: "needs", label: "Needs you", tone: "warn" },
  { key: "failed", label: "Failed", tone: "danger" },
  { key: "running", label: "Running", tone: "ink" },
  { key: "done", label: "Done today", tone: "ink" },
];

/** Ledger's sections, in the order they are drawn. */
export function ledgerGroupsOf(active: readonly Thread[], waiting: ReadonlySet<string> = NO_WAITING) {
  return LEDGER_SECTIONS.map((section) => ({
    ...section,
    rows: active.filter((thread) => ledgerKey(thread, waiting.has(thread.id)) === section.key),
  }));
}

export function arrangeThreads(
  threads: readonly Thread[],
  now: number,
  workingSection = true,
  /** The Ledger layout lists what needs the person first; the saved order breaks ties. */
  needsYouFirst = false,
  /** Threads whose terminal is waiting for the person: they sit in "Needs you" too. */
  waiting: ReadonlySet<string> = NO_WAITING,
  /** How ties at the same saved position sort in flat conversation-list mode. */
  threadSort: ThreadSort = "created_at",
): ThreadSections {
  const sections: ThreadSections = { pinned: [], active: [], working: [], snoozed: [], settled: [] };
  const shelf = { enabled: workingSection, waiting: waitingOnDelegates(threads) };
  for (const thread of threads) {
    const section = sectionOf(thread, now, shelf);
    if (section) sections[section].push(thread);
  }
  const order = savedOrder(threadSort);
  sections.pinned.sort(order);
  // Ledger draws its sections in this order, so a drop position in `active` is a position on screen.
  sections.active.sort(
    needsYouFirst
      ? (a, b) =>
          LEDGER_ORDER.indexOf(ledgerKey(a, waiting.has(a.id))) - LEDGER_ORDER.indexOf(ledgerKey(b, waiting.has(b.id))) ||
          order(a, b)
      : order,
  );
  sections.working.sort(newest);
  sections.snoozed.sort((a, b) =>
    (a.lifecycle?.snoozed_until ?? "").localeCompare(b.lifecycle?.snoozed_until ?? ""),
  );
  sections.settled.sort(
    (a, b) => (b.lifecycle?.settled_at ?? b.updated_at).localeCompare(a.lifecycle?.settled_at ?? a.updated_at),
  );
  return sections;
}

export function filterActiveSections(
  sections: ThreadSections,
  waiting: ReadonlySet<string>,
  hasActiveBot: (threadId: string) => boolean,
): ThreadSections {
  const keep = (thread: Thread) =>
    thread.active_run !== null ||
    thread.last_run_state === "failed" ||
    attentionRank(thread, waiting.has(thread.id)) === 0 ||
    hasActiveBot(thread.id);
  return {
    pinned: sections.pinned.filter(keep),
    active: sections.active.filter(keep),
    working: [],
    snoozed: [],
    settled: [],
  };
}

/** Projects with nothing in them under the current filter, for the empty rows. */
export function emptyProjectsOf<T extends { id: string }>(
  list: readonly T[],
  filter: readonly string[],
  threads: readonly Thread[],
): T[] {
  const populated = new Set(threads.map((thread) => thread.project_id));
  return list.filter((project) => (filter.length === 0 || filter.includes(project.id)) && !populated.has(project.id));
}

export function threadsFlat(sections: ThreadSections): Thread[] {
  return [
    ...sections.pinned,
    ...sections.active,
    ...sections.working,
    ...sections.snoozed,
    ...sections.settled,
  ];
}

export type DropVerb = "pin" | "unpin" | "settle" | "unsettle" | "wake";

/** What dropping does, for the row's badge. Reordering in place has no verb. */
export function dropVerb(from: SidebarSection, to: SidebarSection | null): DropVerb | null {
  if (to === null || to === from || to === "working" || to === "snoozed") return null;
  if (to === "pinned") return "pin";
  if (to === "settled") return "settle";
  if (from === "pinned") return "unpin";
  if (from === "settled") return "unsettle";
  return "wake";
}

/** The lifecycle change that moves a thread between sections. */
export function dropPatch(from: SidebarSection, to: DropSection): UpdateThread | null {
  if (from === to) return null;
  if (to === "settled") return { settled: true };
  const leaving: UpdateThread =
    from === "settled" ? { settled: false } : from === "snoozed" ? { wake: true } : {};
  if (to === "pinned") return { ...leaving, pinned: true };
  return from === "pinned" ? { pinned: false } : leaving;
}

/** The sections as they will read once `id` lands on `target`. */
export function projectDrop(sections: ThreadSections, id: string, target: DropTarget): ThreadSections {
  const moved = threadsFlat(sections).find((thread) => thread.id === id);
  if (!moved) return sections;
  const next: ThreadSections = {
    pinned: sections.pinned.filter((thread) => thread.id !== id),
    active: sections.active.filter((thread) => thread.id !== id),
    working: sections.working.filter((thread) => thread.id !== id),
    snoozed: sections.snoozed.filter((thread) => thread.id !== id),
    settled: sections.settled.filter((thread) => thread.id !== id),
  };
  next[target.section].splice(target.index, 0, moved);
  return next;
}

/** Threads a press-drag covers: same section, between the two rows. */
export function sweepIds(
  ordered: readonly Thread[],
  originId: string,
  targetId: string,
  canApply: (thread: Thread) => boolean,
): string[] {
  const origin = ordered.findIndex((thread) => thread.id === originId);
  const target = ordered.findIndex((thread) => thread.id === targetId);
  if (origin < 0 || target < 0) return [];
  return ordered
    .slice(Math.min(origin, target), Math.max(origin, target) + 1)
    .filter(canApply)
    .map((thread) => thread.id);
}

/** One folder from the service's grouping catalog. */
export interface ProjectScopeGrouping {
  key: string;
  label: string;
  projectIds: readonly string[];
}

export interface ProjectFolder {
  key: string;
  label: string;
  /** The checkout whose badge and menu the folder uses. */
  project: Project;
  projects: Project[];
  threads: Thread[];
}

const newestThread = (threads: readonly Thread[]) =>
  threads.reduce((at, thread) => (thread.updated_at > at ? thread.updated_at : at), "");

const newestProject = (projects: readonly Project[]) =>
  projects.reduce((at, project) => (project.created_at > at ? project.created_at : at), "");

/**
 * Project folders for the active list. A null or partial catalog keeps each
 * unmatched checkout as its own folder, so grouping never hides a thread.
 */
export function foldersOf(
  projects: readonly Project[],
  threads: readonly Thread[],
  grouping: readonly ProjectScopeGrouping[] | null,
  projectSort: ProjectSort,
  threadSort: ThreadSort,
): ProjectFolder[] {
  const visible = new Map(projects.map((project) => [project.id, project]));
  const collected = new Map<string, { label: string; projects: Project[] }>();
  const placed = new Set<string>();
  for (const group of grouping ?? []) {
    const members = group.projectIds
      .map((id) => visible.get(id))
      .filter((project): project is Project => project !== undefined);
    if (members.length === 0) continue;
    // A one-checkout group keeps the project ID key it has without a catalog,
    // so its saved open state survives Separate, overrides and catalog failure.
    const key = group.projectIds.length === 1 ? group.projectIds[0]! : group.key;
    collected.set(key, { label: group.label, projects: members });
    for (const member of members) placed.add(member.id);
  }
  for (const project of projects) {
    if (!placed.has(project.id)) {
      collected.set(project.id, { label: project.name, projects: [project] });
    }
  }
  const folders = [...collected.entries()].map(([key, group]): ProjectFolder => ({
    key,
    label: group.label,
    project: group.projects[0]!,
    projects: group.projects,
    threads: threads
      .filter((thread) => group.projects.some((project) => project.id === thread.project_id))
      .sort((a, b) => b[threadSort].localeCompare(a[threadSort])),
  }));
  const activity = (folder: ProjectFolder) =>
    projectSort === "created_at"
      ? newestProject(folder.projects)
      : newestThread(folder.threads) > newestProject(folder.projects)
        ? newestThread(folder.threads)
        : newestProject(folder.projects);
  return folders.sort(
    (a, b) => activity(b).localeCompare(activity(a)) || a.label.localeCompare(b.label),
  );
}

export interface FolderSummary {
  count: number;
  emptyLabel: string;
  working: number;
  pinned: number;
  snoozed: number;
  settled: number;
  total: number;
  needs: number;
  inboxProject?: string;
}

/**
 * Computes a project folder's displayed count, attention count, and empty-body label across
 * all sidebar sections so projects whose threads were lifted into `Working`/`Pinned`/`Snoozed`/`Settled`
 * never falsely display `0` / `"No threads"`.
 */
export function summarizeFolder(
  folder: ProjectFolder,
  sections: ThreadSections,
  waiting: ReadonlySet<string>,
): FolderSummary {
  const projectIds = new Set(folder.projects.map((project) => project.id));
  const workingRows = sections.working.filter((thread) => projectIds.has(thread.project_id));
  const pinnedRows = sections.pinned.filter((thread) => projectIds.has(thread.project_id));
  const snoozed = sections.snoozed.filter((thread) => projectIds.has(thread.project_id)).length;
  const settled = sections.settled.filter((thread) => projectIds.has(thread.project_id)).length;
  const active = folder.threads.length;
  const working = workingRows.length;
  const pinned = pinnedRows.length;
  const open = active + working + pinned;
  const total = open + snoozed + settled;
  const decisions = [...folder.threads, ...workingRows, ...pinnedRows].filter(
    (thread) => attentionRank(thread, waiting.has(thread.id)) === 0,
  );
  const owners = new Set(decisions.map((row) => row.project_id));
  const parts: string[] = [];
  if (working > 0) parts.push(`${working} in Working`);
  if (pinned > 0) parts.push(`${pinned} pinned`);
  if (snoozed > 0) parts.push(`${snoozed} snoozed`);
  if (settled > 0) parts.push(`${settled} settled`);
  return {
    count: open > 0 ? open : total,
    emptyLabel: parts.length > 0 ? parts.join(" · ") : "No threads",
    working,
    pinned,
    snoozed,
    settled,
    total,
    needs: decisions.length,
    inboxProject: owners.size === 1 ? decisions[0]?.project_id : undefined,
  };
}

/**
 * The threads in the order the sidebar draws them: what keyboard jumps, Shift-click ranges
 * and sweeps must follow. `folders` is null outside the folder view; a collapsed folder or
 * closed group draws nothing.
 */
export function drawnOrder(input: {
  sections: ThreadSections;
  ledger: boolean;
  waiting?: ReadonlySet<string>;
  folders: readonly ProjectFolder[] | null;
  strays: readonly Thread[];
  folderOpen(folder: ProjectFolder): boolean;
  groupOpen(id: "working" | "snoozed" | "settled"): boolean;
  settled: readonly Thread[];
}): Thread[] {
  const { sections } = input;
  const active = input.ledger
    ? ledgerGroupsOf(sections.active, input.waiting).flatMap((group) => group.rows)
    : input.folders
      ? [
          ...input.folders.flatMap((folder) => (input.folderOpen(folder) ? folder.threads : [])),
          ...input.strays,
        ]
      : sections.active;
  const shelf = input.groupOpen("working") ? sections.working : [];
  // The folder view draws the Working shelf above everything; the other views draw it below.
  return [
    ...(input.folders ? shelf : []),
    ...sections.pinned,
    ...active,
    ...(input.folders ? [] : shelf),
    ...(input.groupOpen("snoozed") ? sections.snoozed : []),
    ...(input.groupOpen("settled") ? input.settled : []),
  ];
}

const STAMP_MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const pad2 = (n: number) => String(n).padStart(2, "0");

function compact24Stamp(iso: string, includeSeconds: boolean, now = new Date()): string | null {
  const at = new Date(iso);
  if (Number.isNaN(at.getTime())) return null;
  const hhmm = `${pad2(at.getHours())}:${pad2(at.getMinutes())}`;
  const clock = includeSeconds ? `${hhmm}:${pad2(at.getSeconds())}` : hhmm;
  const midnight = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const days = Math.round((midnight(now) - midnight(at)) / 86_400_000);
  if (days === 0) return clock;
  if (days === 1) return `Yesterday ${clock}`;
  return `${at.getDate()} ${STAMP_MONTHS[at.getMonth()]} ${clock}`;
}

/** Disambiguate threads that share an identical visible title within the same folder or section. */
export function collectDuplicateDisambiguators(lists: readonly (readonly Thread[])[]): ReadonlyMap<string, string> {
  const out = new Map<string, string>();
  for (const list of lists) {
    const byTitle = new Map<string, Thread[]>();
    for (const thread of list) {
      const group = byTitle.get(thread.title);
      if (group) group.push(thread);
      else byTitle.set(thread.title, [thread]);
    }
    for (const group of byTitle.values()) {
      if (group.length < 2) continue;
      const minStamps = new Map<string, string>();
      const minCounts = new Map<string, number>();
      for (const thread of group) {
        const stamp = compact24Stamp(thread.updated_at, false);
        if (!stamp) continue;
        minStamps.set(thread.id, stamp);
        minCounts.set(stamp, (minCounts.get(stamp) ?? 0) + 1);
      }
      const resolved = new Map<string, string>();
      const resolvedCounts = new Map<string, number>();
      for (const thread of group) {
        const base = minStamps.get(thread.id);
        if (!base) continue;
        const stamp = (minCounts.get(base) ?? 0) > 1 ? compact24Stamp(thread.updated_at, true) ?? base : base;
        resolved.set(thread.id, stamp);
        resolvedCounts.set(stamp, (resolvedCounts.get(stamp) ?? 0) + 1);
      }
      const createdById = new Map<string, string>();
      const createdCounts = new Map<string, number>();
      for (const thread of group) {
        const stamp = resolved.get(thread.id);
        if (!stamp || (resolvedCounts.get(stamp) ?? 0) < 2) continue;
        const created = compact24Stamp(thread.created_at, true);
        if (!created || created === stamp) continue;
        createdById.set(thread.id, created);
        const key = `${stamp}\0${created}`;
        createdCounts.set(key, (createdCounts.get(key) ?? 0) + 1);
      }
      const usedFinal = new Set<string>();
      const dupIndex = new Map<string, number>();
      for (const thread of group) {
        const stamp = resolved.get(thread.id);
        if (!stamp) continue;
        if ((resolvedCounts.get(stamp) ?? 0) === 1) {
          usedFinal.add(stamp);
          out.set(thread.id, stamp);
          continue;
        }
        const created = createdById.get(thread.id);
        const createdUnique = created !== undefined && (createdCounts.get(`${stamp}\0${created}`) ?? 0) === 1;
        const createdLabel = createdUnique ? `${stamp} · ${created}` : null;
        const branch = thread.worktree?.branch?.trim();
        const branchLabel = branch ? `${stamp} · ${branch}` : null;
        const candidate =
          createdLabel && !usedFinal.has(createdLabel)
            ? createdLabel
            : branchLabel && !usedFinal.has(branchLabel)
              ? branchLabel
              : null;
        if (candidate) {
          usedFinal.add(candidate);
          out.set(thread.id, candidate);
          continue;
        }
        const n = (dupIndex.get(stamp) ?? 0) + 1;
        dupIndex.set(stamp, n);
        const finalLabel = n === 1 && !usedFinal.has(stamp) ? stamp : `${stamp} #${n}`;
        usedFinal.add(finalLabel);
        out.set(thread.id, finalLabel);
      }
    }
  }
  return out;
}
