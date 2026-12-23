/** Maintenance data shaped like the service's diagnostics and storage-cleanup responses. */
import type { CleanupReport, Diagnostics } from "../src/api/types.ts";
import type { CleanupPreview } from "../src/api/types.ts";

export function diagnostics(now: number): Diagnostics {
  const ago = (minutes: number) => new Date(now - minutes * 60_000).toISOString();
  return {
    version: "0.42.1",
    pid: 4120,
    active_runs: 2,
    terminals: 1,
    database: { bytes: 41_000_000, reclaimable_bytes: 3_000_000, repair_suggested: false },
    processes: [
      { pid: 4120, parent: null, name: "orbynd", memory_bytes: 182_000_000, running_seconds: 5400, started: 1_700_000_000, paused_seconds: null },
      { pid: 4188, parent: 4120, name: "claude", memory_bytes: 96_000_000, running_seconds: 1200, started: 1_700_000_100, paused_seconds: null },
    ],
    history: [{ at: ago(2), memory_bytes: 176_000_000, processes: 2 }, { at: ago(1), memory_bytes: 182_000_000, processes: 2 }],
    events: [
      { at: ago(30), level: "WARN", target: "orbyn_core::engines", message: "Provider health check for Codex timed out after 10 s." },
      { at: ago(18 * 60), level: "ERROR", target: "orbyn_core::source_control", message: "Git fetch for orbyn-planner failed: network unreachable." },
    ],
  };
}

/** What a dry run would do: one entry per file or folder, kept or not. */
export function cleanupPreview(now: number): CleanupReport {
  const entries = [
    ...Array.from({ length: 3 }, (_, at) => ({ kind: "artifact", path: `/data/browser/shot-${at + 1}.png`, removed: false, reason: "Older than 14 days" })),
    { kind: "log", path: "/data/logs/orbynd.2026-10-20.log", removed: false, reason: "Older than 7 days" },
    { kind: "worktree", path: "/code/orbyn-engineering-wt/old-icon-picker", removed: false, reason: "Settled over 7 days ago" },
  ];
  return { dry_run: true, ran_at: new Date(now).toISOString(), entries };
}

/** What Delete now would remove: counts and sizes by kind, as the service's preview reports them. */
export function cleanupSummary(): CleanupPreview {
  const worktree = (name: string, reason: string, megabytes: number, project: { id: string; name: string }) =>
    ({ kind: "worktree", path: `/code/${project.name}-wt/${name}`, removed: false, reason, eligible: true, bytes: megabytes * 1_000_000, project });
  const entries = [
    worktree("old-icon-picker", "Merged into main", 190, { id: "project-orbyn-engineering", name: "orbyn-engineering" }),
    worktree("planner-spike", "Settled over 30 days ago", 120, { id: "project-orbyn-planner", name: "orbyn-planner" }),
  ];
  const group = (kind: string, count: number, megabytes: number, held = 0) => ({ kind, count, bytes: megabytes * 1_000_000, held, held_in_use: 0 });
  return { groups: [group("artifact", 3, 48), group("log", 1, 2), group("worktree", 2, 310, 1)], count: 6, bytes: 360_000_000, partial: false, entries };
}

/** A preview limited to some entry kinds, as the service answers `?kinds=`; null keeps every kind. */
export function onlyKinds(preview: CleanupPreview, kinds: string[] | null): CleanupPreview {
  if (kinds === null) return preview;
  const groups = preview.groups.filter((group) => kinds.includes(group.kind));
  return {
    ...preview, groups, entries: preview.entries.filter((entry) => kinds.includes(entry.kind)),
    count: groups.reduce((sum, group) => sum + group.count, 0),
    bytes: groups.reduce((sum, group) => sum + group.bytes, 0),
  };
}

/** Dry-run or prune report for `/api/diagnostics/storage-hygiene`. */
export function storageHygieneReport(retentionDays: number, dryRun: boolean) {
  const scale = retentionDays <= 7 ? 3 : retentionDays <= 30 ? 2 : 1;
  const candidate_events = 40 * scale;
  const candidate_items = 15 * scale;
  const reclaimable_bytes = 2_400_000 * scale;
  return {
    retention_days: retentionDays,
    candidate_events,
    candidate_items,
    reclaimable_bytes,
    total_tool_payload_bytes: 9_600_000,
    protected_active_threads: 2,
    deleted_events: dryRun ? 0 : candidate_events,
    deleted_items: dryRun ? 0 : candidate_items,
    dry_run: dryRun,
  };
}

export function storageHygieneReply(rawDays: unknown, dryRun: boolean): { status: number; body: unknown } {
  const days = Number(rawDays);
  if (!Number.isInteger(days) || days < 1 || days > 36_500) {
    return { status: 400, body: { code: "invalid_input", message: "retention_days must be a whole number from 1 to 36500." } };
  }
  return { status: 200, body: storageHygieneReport(days, dryRun) };
}
