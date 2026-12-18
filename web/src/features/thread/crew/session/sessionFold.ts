import type { SessionJob } from "../../../../generated/SessionJob";
import type { SessionTask } from "../../../../generated/SessionTask";
import type { ThreadSessionView } from "../../../../generated/ThreadSessionView";
import type { JobRow, TaskRow, WorkerRow } from "./sessionRows";
import type { SectionKey } from "./sessionTypes";

export interface FoldSectionInput<T> {
  key: SectionKey;
  rows: readonly T[];
  /** A row that is still active: kept up to the active limit when its section folds. */
  active: (row: T) => boolean;
  /** How the hidden rows are described after "Show N more". */
  hiddenLabel: (hidden: readonly T[]) => string;
}

export interface FoldedRows<T> {
  key: SectionKey;
  rows: T[];
  hiddenCount: number;
  hiddenLabel: string;
  folded: boolean;
}

function countLabels(labels: readonly string[]): string {
  const counts = new Map<string, number>();
  for (const label of labels) counts.set(label, (counts.get(label) ?? 0) + 1);
  return [...counts.entries()].map(([label, count]) => `${count} ${label}`).join(", ");
}

/**
 * Folds session sections above the visible-row budget:
 * - at or below `budget` rows nothing folds;
 * - a section folds only when it can hide at least two rows after keeping up to `keepActive` active rows;
 * - the lowest hidden weight folds first, the lower section on ties;
 * - folding stops once within budget or out of candidates; remaining rows are never hard-truncated;
 * - a section the person expanded stays open and is not a candidate.
 */
export function foldSessionSections<T>(
  sections: readonly FoldSectionInput<T>[],
  options: { expanded?: ReadonlySet<SectionKey>; budget?: number; keepActive?: number } = {},
): FoldedRows<T>[] {
  const budget = options.budget ?? 10;
  const keepActive = options.keepActive ?? 4;
  const expanded = options.expanded ?? new Set<SectionKey>();
  const total = sections.reduce((sum, section) => sum + section.rows.length, 0);
  const keepCounts = sections.map((section) => Math.min(keepActive, section.rows.filter(section.active).length));
  const candidates = new Set<number>();
  if (total > budget) {
    sections.forEach((section, index) => {
      if (expanded.has(section.key)) return;
      const hidden = section.rows.length - (keepCounts[index] ?? 0);
      if (hidden >= 2) candidates.add(index);
    });
  }
  let visible = total;
  const folded = new Set<number>();
  while (visible > budget && candidates.size > 0) {
    let pick = -1;
    let pickHidden = Number.POSITIVE_INFINITY;
    for (const index of candidates) {
      const hidden = (sections[index]?.rows.length ?? 0) - (keepCounts[index] ?? 0);
      // Lowest hidden weight first; on a tie the lower section (higher index) folds first.
      if (hidden < pickHidden || (hidden === pickHidden && index > pick)) {
        pick = index;
        pickHidden = hidden;
      }
    }
    if (pick < 0) break;
    candidates.delete(pick);
    folded.add(pick);
    visible -= pickHidden;
  }
  return sections.map((section, index) => {
    const keep = keepCounts[index] ?? 0;
    if (!folded.has(index)) {
      return { key: section.key, rows: [...section.rows], hiddenCount: 0, hiddenLabel: "", folded: false };
    }
    const hidden = section.rows.slice(keep);
    return {
      key: section.key,
      rows: section.rows.slice(0, keep),
      hiddenCount: hidden.length,
      hiddenLabel: hidden.length > 0 ? section.hiddenLabel(hidden) : "",
      folded: true,
    };
  });
}

export const WORKERS_ACTIVE = (row: WorkerRow): boolean => row.group !== "settled";
export const TASKS_ACTIVE = (row: TaskRow): boolean => !row.completed;
export const JOBS_ACTIVE = (row: JobRow): boolean => row.job.state === "running";

export function workersHiddenLabel(hidden: readonly WorkerRow[]): string {
  return countLabels(hidden.map((row) => row.group));
}
export function tasksHiddenLabel(hidden: readonly TaskRow[]): string {
  return countLabels(hidden.map((row) => {
    if (row.completed) return "complete";
    if (row.task.state === "in_progress") return "in progress";
    return row.task.state || "pending";
  }));
}
export function jobsHiddenLabel(hidden: readonly JobRow[]): string {
  return countLabels(hidden.map((row) => {
    switch (row.job.state) {
      case "finished":
        return "complete";
      case "running":
        return "running";
      case "failed":
        return "failed";
      case "stopped":
        return "stopped";
      default:
        return row.job.state || "unknown";
    }
  }));
}

/** "8 · 2 complete · 1 in progress · 5 blocked"; zero segments are omitted. */
export function taskCountSummary(tasks: readonly SessionTask[]): string {
  const completed = tasks.filter((task) => task.state === "completed").length;
  const inProgress = tasks.filter((task) => task.state === "in_progress").length;
  const blocked = tasks.filter((task) => task.state === "blocked").length;
  const pending = tasks.filter((task) => task.state === "pending").length;
  const parts = [`${tasks.length}`];
  if (completed > 0) parts.push(`${completed} complete`);
  if (inProgress > 0) parts.push(`${inProgress} in progress`);
  if (blocked > 0) parts.push(`${blocked} blocked`);
  if (pending > 0) parts.push(`${pending} pending`);
  return parts.join(" · ");
}

/** "12 · 3 running · 9 settled"; zero segments are omitted. */
export function jobCountSummary(jobs: readonly SessionJob[]): string {
  const running = jobs.filter((job) => job.state === "running").length;
  const settled = jobs.length - running;
  const parts = [`${jobs.length}`];
  if (running > 0) parts.push(`${running} running`);
  if (settled > 0) parts.push(`${settled} settled`);
  return parts.join(" · ");
}

export function sessionCounts(view: Pick<ThreadSessionView, "workers" | "shared_tasks" | "background_jobs">): { workers: number; tasks: number; jobs: number } {
  return { workers: view.workers.length, tasks: view.shared_tasks.length, jobs: view.background_jobs.length };
}

export interface PanelFold {
  workers: FoldedRows<WorkerRow>;
  tasks: FoldedRows<TaskRow>;
  jobs: FoldedRows<JobRow>;
}

type SessionRow = WorkerRow | TaskRow | JobRow;
const isWorkerRow = (row: SessionRow): row is WorkerRow => "worker" in row;
const isTaskRow = (row: SessionRow): row is TaskRow => "task" in row;
const isJobRow = (row: SessionRow): row is JobRow => "job" in row;

/** Applies the shared folding rule across the three activity sections together. */
export function foldPanelSections(
  workers: readonly WorkerRow[],
  tasks: readonly TaskRow[],
  jobs: readonly JobRow[],
  expanded: ReadonlySet<SectionKey> = new Set(),
  options: { budget?: number; keepActive?: number } = {},
): PanelFold {
  const sections: FoldSectionInput<SessionRow>[] = [
    {
      key: "workers",
      rows: workers,
      active: (row) => isWorkerRow(row) && WORKERS_ACTIVE(row),
      hiddenLabel: (hidden) => workersHiddenLabel(hidden.filter(isWorkerRow)),
    },
    {
      key: "tasks",
      rows: tasks,
      active: (row) => isTaskRow(row) && TASKS_ACTIVE(row),
      hiddenLabel: (hidden) => tasksHiddenLabel(hidden.filter(isTaskRow)),
    },
    {
      key: "jobs",
      rows: jobs,
      active: (row) => isJobRow(row) && JOBS_ACTIVE(row),
      hiddenLabel: (hidden) => jobsHiddenLabel(hidden.filter(isJobRow)),
    },
  ];
  const folded = foldSessionSections(sections, { expanded, ...options });
  const workersOut = folded.find((section) => section.key === "workers") ?? { key: "workers" as const, rows: [], hiddenCount: 0, hiddenLabel: "", folded: false };
  const tasksOut = folded.find((section) => section.key === "tasks") ?? { key: "tasks" as const, rows: [], hiddenCount: 0, hiddenLabel: "", folded: false };
  const jobsOut = folded.find((section) => section.key === "jobs") ?? { key: "jobs" as const, rows: [], hiddenCount: 0, hiddenLabel: "", folded: false };
  return {
    workers: workersOut as FoldedRows<WorkerRow>,
    tasks: tasksOut as FoldedRows<TaskRow>,
    jobs: jobsOut as FoldedRows<JobRow>,
  };
}

/** True when this section would fold under the shared budget rule if the person has not expanded it. */
export function sectionWouldFold<T>(rows: readonly T[], active: (row: T) => boolean, keepActive = 4): boolean {
  const keep = Math.min(keepActive, rows.filter(active).length);
  return rows.length - keep >= 2;
}
