import type { EngineLimits, EngineStatus, LimitsOverview } from "../../../api/types";

export type LimitWindow = EngineLimits["windows"][number];

export type UsagePace = "ahead" | "on" | "under";

export const METERED_FAMILIES = ["claude", "codex", "antigravity", "cursor", "opencode", "muse"] as const;
export type MeteredFamily = (typeof METERED_FAMILIES)[number];

const DAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const two = (n: number) => String(n).padStart(2, "0");

/** Canonical short labels for Grok Build (Cursor) quota windows. */
export const CURSOR_WINDOW_LABELS: Record<string, string> = {
  totalPercentUsed: "Total",
  autoPercentUsed: "Auto",
  apiPercentUsed: "API",
};

/** Maps a limit window to its human-readable display name. */
export function windowName(
  label: string,
  minutes: number | bigint | null | undefined,
  id?: string,
  engineId?: string,
  engineFamily?: string,
): string {
  if (id && id in CURSOR_WINDOW_LABELS) return CURSOR_WINDOW_LABELS[id]!;
  if (id?.startsWith("model:") && label.trim() !== "") return label.trim();
  const family = engineFamily ?? engineId;
  if (engineId && family !== "codex" && family !== "cursor" && label.trim() !== "") return label.trim();
  const m = minutes === null || minutes === undefined ? null : Number(minutes);
  if (m === 10080) return "Weekly limit";
  if (m && m >= 1440 && m % 1440 === 0) return `${m / 1440}-day window`;
  if (m && m >= 60 && m % 60 === 0) return `${m / 60}-hour window`;
  return label;
}

/** "Resets in 38 min", "Resets in 1 h 02 min", and past a day "Resets Mon 9 Nov"; a distinct clock time sits on the right for sub-day windows. */
export function resetText(iso: string | null, now = Date.now()): { sub: string; at: string | null } | null {
  if (!iso) return null;
  const at = new Date(iso);
  if (Number.isNaN(at.getTime())) return null;
  const date = `${DAYS[at.getDay()]} ${at.getDate()} ${MONTHS[at.getMonth()]}`;
  const minutes = Math.max(0, Math.round((at.getTime() - now) / 60_000));
  if (minutes >= 24 * 60) return { sub: `Resets ${date}`, at: null };
  const left = minutes < 60 ? `${minutes} min` : `${Math.floor(minutes / 60)} h ${two(minutes % 60)} min`;
  return { sub: `Resets in ${left}`, at: `Resets ${two(at.getHours())}:${two(at.getMinutes())}` };
}

/** Share [0, 1] of the window that has elapsed at `now`, or null when duration or reset time is missing. */
export function elapsedShare(
  window: { window_minutes: number | bigint | null; resets_at: string | null },
  now = Date.now(),
): number | null {
  const resetsAt = window.resets_at ? Date.parse(window.resets_at) : Number.NaN;
  const length =
    window.window_minutes === null || window.window_minutes === undefined ? 0 : Number(window.window_minutes) * 60_000;
  if (!Number.isFinite(resetsAt) || !(length > 0)) return null;
  return Math.max(0, Math.min(1, (length - (resetsAt - now)) / length));
}

/** Whole-percent share of the window remaining, or null when duration or reset time is missing. */
export function paceRemainingPercent(
  window: { window_minutes: number | bigint | null; resets_at: string | null },
  now = Date.now(),
): number | null {
  const elapsed = elapsedShare(window, now);
  return elapsed === null ? null : Math.round((1 - elapsed) * 100);
}

/** Compares actual usage percentage against elapsed window share with a +-5 point neutral band. */
export function paceOfShares(usedPercent: number, elapsed: number): UsagePace {
  const gap = usedPercent - elapsed * 100;
  return gap > 5 ? "ahead" : gap < -5 ? "under" : "on";
}

/** Returns the pace classification for a window, or null when elapsed share cannot be computed. */
export function paceOf(
  window: { used_percent: number; window_minutes: number | bigint | null; resets_at: string | null },
  now = Date.now(),
): UsagePace | null {
  const elapsed = elapsedShare(window, now);
  return elapsed === null ? null : paceOfShares(window.used_percent, elapsed);
}

/** Tooltip explanation copy for a given pace state. */
export function paceCopy(pace: UsagePace): string {
  switch (pace) {
    case "ahead":
      return "Ahead of pace: spending faster than the window elapses";
    case "on":
      return "On pace with the window";
    case "under":
      return "Under pace: headroom left for the rest of the window";
  }
}

/** Short calm inline label for a pace state. */
export function paceShortLabel(pace: UsagePace): string {
  switch (pace) {
    case "ahead":
      return "Ahead of pace";
    case "on":
      return "On pace";
    case "under":
      return "Under pace";
  }
}

function isWindowActive(window: LimitWindow, now: number): boolean {
  if (!window.resets_at) return true;
  const resetsAt = Date.parse(window.resets_at);
  return !Number.isFinite(resetsAt) || resetsAt > now;
}

/** Returns the active exhausted limit window for an engine/model, applying driver-specific quota rules. */
export function exhaustedUsageWindow(
  engine: EngineStatus | undefined,
  limits: EngineLimits | undefined,
  now: number,
  model?: string,
): LimitWindow | undefined {
  const allWindows = limits?.windows ?? [];
  const providerPrefix = model !== undefined ? (model.split("/")[0] ?? "") : "";
  const exhausted = allWindows.filter(
    (w) =>
      (w.used_percent ?? 0) >= 100 &&
      (model === undefined || !w.model_ids || w.model_ids.includes(model)) &&
      (model === undefined || !w.provider_ids || w.provider_ids.includes(providerPrefix)) &&
      isWindowActive(w, now),
  );
  if (exhausted.length === 0) return undefined;
  const family = engine?.instance_of ?? engine?.id ?? limits?.engine ?? "";
  // Codex plan windows take precedence even when the provider chooses the model.
  if (family === "codex" && allWindows.some((w) => w.id === "primary" || w.id === "secondary")) {
    return exhausted.find((w) => w.id !== "individual" && !w.id.endsWith(":individual"));
  }
  if (model === undefined) return exhausted[0];

  switch (family) {
    case "cursor": {
      const apiWin = exhausted.find((w) => w.id === "apiPercentUsed");
      if (/^(auto|default|grok|composer)/.test(model)) {
        const autoWin = exhausted.find((w) => w.id === "autoPercentUsed");
        return autoWin && apiWin ? autoWin : undefined;
      }
      return apiWin;
    }
    case "antigravity": {
      const hasPrefixed = allWindows.some((w) => w.id.startsWith("gemini-") || w.id.startsWith("3p-"));
      if (!hasPrefixed) return exhausted[0];
      const leaf = (model.includes("/") ? model.split("/").slice(1).join("/") : model).toLowerCase();
      if (leaf.startsWith("gemini")) {
        return exhausted.find((w) => w.id.startsWith("gemini-"));
      }
      if (leaf.startsWith("claude") || leaf.startsWith("gpt")) {
        return exhausted.find((w) => w.id.startsWith("3p-"));
      }
      return exhausted.find((w) => !w.id.startsWith("gemini-") && !w.id.startsWith("3p-")) ?? exhausted[0];
    }
    case "opencode": {
      if (model.startsWith("opencode-go/")) return exhausted[0];
      return exhausted.find((w) => !w.id.startsWith("go_"));
    }
    default:
      return exhausted[0];
  }
}

export interface DraftSelectionChoice {
  engine: string;
  model: string | null;
  effort: string | null;
  options?: Record<string, string>;
}

export interface DraftModelFallback {
  defaultSelection: DraftSelectionChoice;
  fromEngineName: string;
  resetsAt: string | null;
}

export interface ResolveNewThreadModelSelectionInput {
  explicit: boolean;
  defaultSelection: DraftSelectionChoice | null;
  fallbackSelection: DraftSelectionChoice | null;
  engines: readonly EngineStatus[];
  limitsOverview: LimitsOverview | null | undefined;
  now?: number;
  disabledEngines?: readonly string[];
}

export interface ResolveNewThreadModelSelectionResult {
  selection: DraftSelectionChoice | null;
  fallback: DraftModelFallback | null;
}

/** Switches a new thread away from an exhausted default engine/model when a healthy fallback is eligible. */
export function resolveNewThreadModelSelection({
  explicit,
  defaultSelection,
  fallbackSelection,
  engines,
  limitsOverview,
  now = Date.now(),
  disabledEngines = [],
}: ResolveNewThreadModelSelectionInput): ResolveNewThreadModelSelectionResult {
  if (explicit || !defaultSelection || !fallbackSelection) {
    return { selection: defaultSelection, fallback: null };
  }
  const defaultEngine = engines.find((entry) => entry.id === defaultSelection.engine);
  const defaultLimits = limitsOverview?.engines.find((entry) => entry.engine === defaultSelection.engine);
  const exhaustedWindow = exhaustedUsageWindow(
    defaultEngine,
    defaultLimits,
    now,
    defaultSelection.model ?? undefined,
  );
  if (!exhaustedWindow) {
    return { selection: defaultSelection, fallback: null };
  }
  const fallbackEngine = engines.find((entry) => entry.id === fallbackSelection.engine);
  if (
    !fallbackEngine ||
    !fallbackEngine.installed ||
    disabledEngines.includes(fallbackEngine.id) ||
    fallbackEngine.auth === "logged_out"
  ) {
    return { selection: defaultSelection, fallback: null };
  }
  const fallbackLimits = limitsOverview?.engines.find((entry) => entry.engine === fallbackSelection.engine);
  if (
    exhaustedUsageWindow(
      fallbackEngine,
      fallbackLimits,
      now,
      fallbackSelection.model ?? undefined,
    )
  ) {
    return { selection: defaultSelection, fallback: null };
  }
  return {
    selection: fallbackSelection,
    fallback: {
      defaultSelection,
      fromEngineName: defaultEngine?.name ?? defaultSelection.engine,
      resetsAt: exhaustedWindow.resets_at ?? null,
    },
  };
}

export interface PooledAccountSlice {
  engineId: string;
  engineName: string;
  usedPercent: number;
  remainingPercent: number;
  resetsAt: string | null;
  suppressedByWeekly: boolean;
}

export interface PooledAccountReset {
  engineId: string;
  engineName: string;
  resetsAt: string;
  restoresPercent: number;
}

export interface PooledFamilyWindow {
  key: string;
  label: string;
  usedPercent: number;
  remainingPercent: number;
  elapsed: number | null;
  pace: UsagePace | null;
  paceRemainingPercent: number | null;
  accounts: PooledAccountSlice[];
  resets: PooledAccountReset[];
}

export interface FamilyPool {
  family: string;
  familyName: string;
  accountCount: number;
  windows: PooledFamilyWindow[];
}

export interface CollectLimitPoolsInput {
  engineLimits: readonly EngineLimits[];
  engines?: readonly EngineStatus[] | null;
  nameOf?: (id: string) => string;
  now?: number;
}

export interface CollectLimitPoolsResult {
  pools: FamilyPool[];
  sharedWithByEngine: Record<string, string[]>;
}

const CANONICAL_SESSION_IDS = new Set(["primary", "five_hour", "session", "go_rolling"]);
const CANONICAL_WEEKLY_IDS = new Set(["secondary", "seven_day", "weekly", "go_weekly"]);

function poolKey(win: LimitWindow): string {
  if (CANONICAL_SESSION_IDS.has(win.id)) return "session";
  if (CANONICAL_WEEKLY_IDS.has(win.id)) return "weekly";
  return `${win.kind ?? "other"}:${win.id}`;
}

function isExcludedPoolWindow(window: LimitWindow, family: string): boolean {
  const isSplitBucket =
    (!window.id.startsWith("model:") && window.id.includes(":")) ||
    window.id.endsWith(":primary") ||
    window.id.endsWith(":secondary") ||
    window.id.endsWith(":individual");
  const isIndividual =
    window.id === "individual" &&
    (family === "codex" || window.window_minutes === null || window.window_minutes === undefined);
  return isSplitBucket || isIndividual;
}

function isWeeklyWindow(window: LimitWindow): boolean {
  return (
    window.kind === "weekly" ||
    window.id === "secondary" ||
    window.id === "seven_day" ||
    Number(window.window_minutes) === 10080
  );
}

function isSessionWindow(window: LimitWindow): boolean {
  return (
    window.kind === "session" ||
    window.id === "primary" ||
    window.id === "five_hour" ||
    Number(window.window_minutes) === 300
  );
}

function fresherLimits(current: EngineLimits, candidate: EngineLimits): EngineLimits {
  const currentAt = Date.parse(current.checked_at);
  const candidateAt = Date.parse(candidate.checked_at);
  if (Number.isFinite(candidateAt) && (!Number.isFinite(currentAt) || candidateAt > currentAt)) {
    return candidate;
  }
  return current;
}

/** Deduplicates credential-sharing instances and computes per-family multi-account usage pools. */
export function collectLimitPools({
  engineLimits,
  engines,
  nameOf = (id) => id,
  now = Date.now(),
}: CollectLimitPoolsInput): CollectLimitPoolsResult {
  const familyOf = (id: string) => engines?.find((e) => e.id === id)?.instance_of ?? id;
  const byFamily = new Map<string, EngineLimits[]>();
  for (const entry of engineLimits) {
    const family = familyOf(entry.engine);
    const list = byFamily.get(family);
    if (list) list.push(entry);
    else byFamily.set(family, [entry]);
  }

  const sharedWithByEngine: Record<string, string[]> = {};
  const pools: FamilyPool[] = [];

  for (const [family, entries] of byFamily) {
    const fpGroups = new Map<string, EngineLimits[]>();
    for (const entry of entries) {
      const fp = entry.credential_fingerprint?.trim();
      if (!fp) continue;
      const list = fpGroups.get(fp);
      if (list) list.push(entry);
      else fpGroups.set(fp, [entry]);
    }
    for (const group of fpGroups.values()) {
      if (group.length < 2) continue;
      for (const item of group) {
        sharedWithByEngine[item.engine] = group
          .filter((other) => other.engine !== item.engine)
          .map((other) => nameOf(other.engine));
      }
    }

    const deduped: EngineLimits[] = [];
    const seenAccount = new Map<string, number>();
    for (const entry of entries) {
      const fp = entry.credential_fingerprint?.trim();
      const acctKey = fp ? `fp:${fp}` : `engine:${entry.engine}`;
      const existingIdx = seenAccount.get(acctKey);
      if (existingIdx === undefined) {
        seenAccount.set(acctKey, deduped.length);
        deduped.push(entry);
      } else {
        deduped[existingIdx] = fresherLimits(deduped[existingIdx]!, entry);
      }
    }

    if (deduped.length < 2) continue;

    type WindowSample = {
      account: EngineLimits;
      window: LimitWindow;
      effectiveUsed: number;
      effectiveResetsAt: string | null;
      suppressed: boolean;
    };
    const byWindowKey = new Map<string, WindowSample[]>();

    for (const account of deduped) {
      const activeWeekly =
        family === "claude" || family === "codex"
          ? account.windows.find(
              (w) =>
                !isExcludedPoolWindow(w, family) &&
                isWeeklyWindow(w) &&
                (w.used_percent ?? 0) >= 100 &&
                isWindowActive(w, now),
            )
          : undefined;
      const weeklyExhausted = activeWeekly !== undefined;

      const accountSamples = new Map<string, WindowSample>();
      for (const win of account.windows) {
        if (isExcludedPoolWindow(win, family)) continue;
        const key = poolKey(win);
        const suppressed = weeklyExhausted && isSessionWindow(win);
        const effectiveUsed = suppressed ? 100 : Math.min(100, Math.max(0, win.used_percent));
        const effectiveResetsAt = suppressed ? (activeWeekly?.resets_at ?? win.resets_at) : win.resets_at;
        const prev = accountSamples.get(key);
        if (prev && prev.effectiveUsed >= effectiveUsed) continue;
        accountSamples.set(key, {
          account,
          window: win,
          effectiveUsed,
          effectiveResetsAt,
          suppressed,
        });
      }
      for (const [key, sample] of accountSamples) {
        const bucket = byWindowKey.get(key);
        if (bucket) bucket.push(sample);
        else byWindowKey.set(key, [sample]);
      }
    }

    const windows: PooledFamilyWindow[] = [];
    for (const [key, samples] of byWindowKey) {
      if (samples.length < 2) continue;
      const n = samples.length;
      const usedPercent = Math.min(100, Math.max(0, Math.round(samples.reduce((sum, s) => sum + s.effectiveUsed, 0) / n)));
      const remainingPercent = 100 - usedPercent;
      const elapsedValues = samples
        .map((s) => elapsedShare({ window_minutes: s.window.window_minutes, resets_at: s.effectiveResetsAt }, now))
        .filter((value): value is number => value !== null);
      const elapsed =
        elapsedValues.length > 0 ? elapsedValues.reduce((sum, value) => sum + value, 0) / elapsedValues.length : null;
      const pace = elapsed === null ? null : paceOfShares(usedPercent, elapsed);
      const paceRemaining = elapsed === null ? null : Math.round((1 - elapsed) * 100);
      const resets: PooledAccountReset[] = samples
        .flatMap((s) => {
          if (!(s.effectiveUsed > 0) || !s.effectiveResetsAt) return [];
          const parsed = Date.parse(s.effectiveResetsAt);
          if (!Number.isFinite(parsed) || parsed <= now) return [];
          const restoresPercent = Math.round(s.effectiveUsed / n);
          if (!(restoresPercent > 0)) return [];
          return [
            {
              engineId: s.account.engine,
              engineName: nameOf(s.account.engine),
              resetsAt: s.effectiveResetsAt,
              restoresPercent,
            },
          ];
        })
        .sort((a, b) => Date.parse(a.resetsAt) - Date.parse(b.resetsAt));

      const first = samples[0]!.window;
      const label = windowName(
        first.label,
        first.window_minutes,
        first.id,
        family === "claude" ? undefined : samples[0]!.account.engine,
        family,
      );

      windows.push({
        key,
        label,
        usedPercent,
        remainingPercent,
        elapsed,
        pace,
        paceRemainingPercent: paceRemaining,
        accounts: samples.map((s) => {
          const used = Math.round(s.effectiveUsed);
          return {
            engineId: s.account.engine,
            engineName: nameOf(s.account.engine),
            usedPercent: used,
            remainingPercent: Math.max(0, 100 - used),
            resetsAt: s.effectiveResetsAt,
            suppressedByWeekly: s.suppressed,
          };
        }),
        resets,
      });
    }

    if (windows.length > 0) {
      pools.push({
        family,
        familyName: nameOf(family),
        accountCount: deduped.length,
        windows,
      });
    }
  }

  return { pools, sharedWithByEngine };
}
