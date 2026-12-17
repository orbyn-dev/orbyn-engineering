/** mock-fixture: deterministic usage, model, tool, and limit fixtures. Never shipped. */
import type {
  DeviceUsageSummary,
  EngineTools,
  EngineUsage,
  LimitsOverview,
  ModelUsage,
  ToolEntry,
  ToolState,
  UsageReport,
  UsageRequestPage,
  UsageRequestRow,
  UsageSessionPage,
  UsageSessionRow,
} from "../../src/api/types.ts";
import { iso } from "./core.ts";

import { accountUsage, combineAccounts } from "./usageAccounts.ts";
export const usageEngines = (): EngineUsage[] => {
  const days = [
    { date: iso(-86_400).slice(0, 10), tokens: 1_250_000, estimated_cost: 1.25 },
    { date: iso(0).slice(0, 10), tokens: 3_000_000, estimated_cost: 3 },
  ];
  return [
    {
      engine: "claude",
      status: "scanned",
      files_scanned: 3,
      files_skipped: 0,
      history_path: "~/.claude/projects",
      models: [
        {
          model: "claude-sonnet",
          input_tokens: 120_000,
          output_tokens: 90_000,
          cache_read_tokens: 4_000_000,
          cache_write_tokens: 40_000,
          estimated_cost: 4.25,
          cost_split: { input: 0.36, output: 1.35, cache_read: 1.2, cache_write: 1.34 },
          tiers: [{ tier: "standard", tokens: 4_250_000, estimated_cost: 4.25 }],
          unpriced_tokens: 0,
          days,
        },
      ],
      days,
      accounts: [accountUsage("claude-work", "claude-sonnet", 120_000, 90_000, 4_000_000, 40_000, 4.25)],
    },
  ];
};

const shiftIso = (baseIso: string, deltaMs: number): string => {
  const parsed = Date.parse(baseIso);
  return Number.isNaN(parsed) ? baseIso : new Date(parsed + deltaMs).toISOString();
};

const makeMockEngine = (
  engine: string,
  historyPath: string,
  modelName: string,
  input: number,
  output: number,
  cached: number,
  cost: number | null,
  baseIso: string,
  accountName = engine,
): EngineUsage => {
  const total = input + output + cached;
  const yesterdayTokens = Math.floor(total * 0.35);
  const todayTokens = total - yesterdayTokens;
  const yesterdayCost = cost === null ? null : Number((cost * 0.35).toFixed(4));
  const todayCost = cost === null ? null : Number((cost - (yesterdayCost ?? 0)).toFixed(4));
  const days = [
    { date: shiftIso(baseIso, -86_400_000).slice(0, 10), tokens: yesterdayTokens, estimated_cost: yesterdayCost },
    { date: baseIso.slice(0, 10), tokens: todayTokens, estimated_cost: todayCost },
  ];
  const model: ModelUsage = {
    model: modelName,
    input_tokens: input,
    output_tokens: output,
    cache_read_tokens: cached,
    cache_write_tokens: 0,
    estimated_cost: cost,
    cost_split: cost === null ? null : { input: cost * 0.4, output: cost * 0.4, cache_read: cost * 0.2, cache_write: 0 },
    tiers: [{ tier: "standard", tokens: total, estimated_cost: cost }],
    unpriced_tokens: cost === null ? total : 0,
    days,
  };
  return {
    engine,
    status: "scanned",
    files_scanned: 4,
    files_skipped: 0,
    history_path: historyPath,
    models: [model],
    days,
    accounts: [accountUsage(accountName, modelName, input, output, cached, 0, cost)],
  };
};

const mergeMockEngines = (lists: readonly EngineUsage[][]): EngineUsage[] => {
  const byEngine = new Map<string, EngineUsage>();
  for (const list of lists) {
    for (const entry of list) {
      const existing = byEngine.get(entry.engine);
      if (!existing) {
        byEngine.set(entry.engine, {
          ...entry,
          models: [...entry.models],
          days: entry.days.map((day) => ({ ...day })),
          accounts: combineAccounts([entry.accounts]),
        });
        continue;
      }
      const dayMap = new Map(existing.days.map((day) => [day.date, { ...day }]));
      for (const day of entry.days) {
        const prev = dayMap.get(day.date);
        if (!prev) {
          dayMap.set(day.date, { ...day });
        } else {
          prev.tokens += day.tokens;
          if (day.estimated_cost !== null) prev.estimated_cost = (prev.estimated_cost ?? 0) + day.estimated_cost;
        }
      }
      byEngine.set(entry.engine, {
        ...existing,
        files_scanned: existing.files_scanned + entry.files_scanned,
        files_skipped: existing.files_skipped + entry.files_skipped,
        models: [...existing.models, ...entry.models],
        days: [...dayMap.values()].sort((a, b) => a.date.localeCompare(b.date)),
        accounts: combineAccounts([existing.accounts, entry.accounts]),
      });
    }
  }
  return [...byEngine.values()];
};

export const usageReportForDevice = (device: string | null, nowIso: string): UsageReport | null => {
  const macScanned = nowIso;
  const linuxScanned = shiftIso(nowIso, -2 * 3_600_000);
  const winScanned = shiftIso(nowIso, -26 * 3_600_000);

  const perDevice: { summary: DeviceUsageSummary; engines: EngineUsage[] }[] = [
    {
      summary: {
        device_id: "mac-self",
        device_name: "MacBook Pro",
        os: "macos",
        is_self: true,
        scanned_at: macScanned,
        total_tokens: 6_700_000,
        total_cost: 6.35,
        engines: ["claude", "codex", "cursor"],
      },
      engines: [
        ...usageEngines(),
        makeMockEngine("codex", "~/.codex/sessions", "gpt-5.2-codex", 350_000, 150_000, 1_300_000, 2.1, macScanned, "codex"),
        makeMockEngine("cursor", "~/.cursor/chats", "cursor-fast", 400_000, 250_000, 0, null, macScanned, "cursor"),
      ],
    },
    {
      summary: {
        device_id: "linux-ws",
        device_name: "Linux Workstation",
        os: "linux",
        is_self: false,
        scanned_at: linuxScanned,
        total_tokens: 3_950_000,
        total_cost: 3.7,
        engines: ["codex", "opencode", "pi"],
      },
      engines: [
        makeMockEngine("codex", "~/.codex/sessions", "gpt-5.2-codex", 450_000, 250_000, 1_700_000, 2.8, linuxScanned, "linux-ws"),
        makeMockEngine("opencode", "~/.opencode/history", "qwen-coder", 600_000, 300_000, 200_000, 0.9, linuxScanned, "opencode"),
        makeMockEngine("pi", "~/.pi/sessions", "pi-default", 300_000, 150_000, 0, null, linuxScanned, "pi"),
      ],
    },
    {
      summary: {
        device_id: "win-pc",
        device_name: "Windows Desktop",
        os: "windows",
        is_self: false,
        scanned_at: winScanned,
        total_tokens: 2_400_000,
        total_cost: 6.6,
        engines: ["claude", "grok"],
      },
      engines: [
        makeMockEngine("claude", "~/.claude/projects", "claude-opus", 300_000, 200_000, 1_000_000, 5.25, winScanned, "claude-personal"),
        makeMockEngine("grok", "~/.grok/history", "grok-3", 500_000, 400_000, 0, 1.35, winScanned, "grok"),
      ],
    },
  ];

  const devices = perDevice.map((entry) => entry.summary);
  if (device === null || device === "" || device === "all") {
    return {
      host_id: "mock",
      scanned_at: nowIso,
      engines: mergeMockEngines(perDevice.map((entry) => entry.engines)),
      devices,
      selected_device: "all",
    };
  }
  const matched = perDevice.find(
    (entry) => entry.summary.device_id === device || (device === "local" && entry.summary.is_self),
  );
  if (!matched) return null;
  return {
    host_id: matched.summary.device_id,
    scanned_at: matched.summary.scanned_at,
    engines: matched.engines,
    devices,
    selected_device: device,
  };
};

const effort = {
  id: "effort",
  label: "Reasoning",
  values: [
    { id: "low", label: "Low", default: false },
    { id: "medium", label: "Medium", default: true },
    { id: "high", label: "High", default: false },
  ],
};

// Mirrors the backend ACP catalog for DeepSeek: the session `reasoning_effort` config is an
// engine-wide canonical `effort` offer, not a model-level control.
const deepseekEffort = {
  id: "effort",
  label: "Reasoning effort",
  values: [
    { id: "off", label: "Off", default: false }, { id: "low", label: "Low", default: false },
    { id: "medium", label: "Medium", default: true }, { id: "high", label: "High", default: false },
    { id: "max", label: "Max", default: false },
  ],
};

export const engineModels = (engine: string) => ({
  favorites: [],
  engine,
  // DeepSeek's mock mirrors the engine's own authoritative list/offer shape; the other fixtures
  // remain documented examples.
  source: engine === "deepseek" ? "engine" : "documented",
  error: null,
  fallback: false,
  checked_at: iso(0),
  ...(engine === "deepseek" ? { options: [deepseekEffort] } : {}),
  models:
    engine === "deepseek"
      ? [
          { id: "deepseek-reasoner", label: "DeepSeek Reasoner", description: null,
            is_default: true, custom: false, options: [] },
          { id: "deepseek-chat", label: "DeepSeek Chat", description: null,
            is_default: false, custom: false, options: [] },
        ]
      : [
          { id: "sonnet", label: "Claude Sonnet", description: null, is_default: true, custom: false, options: [effort] },
          { id: "opus", label: "Claude Opus", description: null, is_default: false, custom: false, options: [effort] },
          { id: "haiku", label: "Claude Haiku", description: null, is_default: false, custom: false, options: [] },
        ],
});

/** Skills shown only by the development mock API. */
export const skills = [
  { name: "orbyn-workflow", category: "Workflow and planning", description: "Coordinate the stages of engineering work.", enabled: true },
  { name: "architect", category: "Engineering practice", description: "Shape interfaces and responsibilities.", enabled: true },
  { name: "tdd", category: "Engineering practice", description: "Plan and verify focused behavior tests.", enabled: true },
  { name: "orbyn-security-audit", category: "Artifact investigation and REA maintenance", description: "Review a specified design or source boundary.", enabled: true },
  { name: "stack-diagram", category: "Product design", description: "Illustrate components and their relationships.", enabled: true },
  { name: "reflect", category: "Workflow and planning", description: "Manage approved local engineering notes.", enabled: true },
  { name: "orbyn-ui-design", category: "Product design", description: "Shape product flows and interfaces.", enabled: true },
  { name: "social-preview", category: "Social content and visuals", description: "Prepare previews for an announcement.", enabled: true },
  { name: "orbyn-upstream-review", category: "Engineering practice", description: "Inspect changes in upstream references.", enabled: true },
];

/** What an engine reports as available, as the service sends it: Claude after a run, Codex when asked. */
export function engineTools(engine: string): EngineTools {
  const entry = (name: string, state: ToolState, extra: Partial<ToolEntry> = {}): ToolEntry => ({ name, state, ...extra });
  if (engine.startsWith("codex")) {
    return {
      engine, source: "check", checked_at: "2026-11-08T14:02:00Z", reported: true, incomplete: false,
      not_reported: ["builtin"],
      groups: [
        { id: "orbyn", count: 5, items: [] },
        { id: "mcp", count: 1, items: [entry("filesystem", "ready", { tools: 14, description: "Read files in the project" })] },
        { id: "connectors", count: 3, items: [
          entry("GitHub", "ready", { description: "Repositories, issues and pull requests", source: "Codex app" }),
          entry("Gmail", "needs_sign_in", { description: "Search and read mail", source: "Codex app", sign_in_url: "https://chatgpt.com/apps/gmail" }),
          entry("Google Calendar", "starting", { description: "Read your calendar", source: "Codex app" }),
        ] },
        { id: "plugins", count: 1, items: [entry("orbyn-skills", "ready", { description: "3 commands" })] },
        { id: "skills", count: 39, items: [] },
      ],
    };
  }
  return {
    engine, source: "check+run", checked_at: "2026-11-08T14:02:00Z", reported: true, incomplete: false, not_reported: [],
    groups: [
      { id: "builtin", count: 3, items: ["Bash", "Read", "Edit"].map((name) => entry(name, "ready")) },
      { id: "orbyn", count: 5, items: [] },
      { id: "mcp", count: 2, items: [
        entry("github", "ready", { tools: 26, description: "Repos, issues and pull requests" }),
        entry("postgres-dev", "failed", { description: "Read-only queries on the dev database", reason: "Couldn’t start. Command not found.", detail: "Command not found: pg-mcp" }),
      ] },
      { id: "connectors", count: 2, items: [
        entry("Vercel", "ready", { description: "Deployments and logs", source: "claude.ai connector" }),
        entry("Google Drive", "needs_sign_in", { description: "Search and read your Drive files", source: "claude.ai connector", sign_in_url: "https://claude.ai/settings/connectors" }),
      ] },
      { id: "plugins", count: 1, items: [entry("orbyn-skills", "ready", { description: "3 commands · 2 agents" })] },
      { id: "skills", count: 39, items: [] },
    ],
  };
}

/** What GET /api/limits answers on the Limits scenarios: only Codex gives a window (the driver's own Claude windows are never drawn). */
export function limits(scenario: string, checkedAt: string): LimitsOverview {
  const window = (id: string, label: string, minutes: number, used: number, resetsInSeconds: number) => ({
    id, label, used_percent: used, window_minutes: minutes, resets_at: iso(resetsInSeconds),
  });
  const claude = {
    engine: "claude", checked_at: checkedAt, limits: {}, plan: "Personal",
    windows: [window("five_hour", "5 hours", 300, 41, 4800)],
  };
  const codex = (...windows: ReturnType<typeof window>[]) => ({ engine: "codex", checked_at: checkedAt, limits: {}, plan: null, windows });
  const antigravity = () => ({
    engine: "antigravity", checked_at: checkedAt, limits: {}, plan: "Google AI Pro",
    windows: [
      window("gemini_5h", "Gemini session", 300, 28, 5400),
      window("gemini_weekly", "Gemini weekly", 10080, 19, 4 * 86_400),
      window("claude_gpt_5h", "Claude and GPT session", 300, 54, 3600),
      window("claude_gpt_weekly", "Claude and GPT weekly", 10080, 42, 4 * 86_400),
    ],
  });
  const weekly = window("secondary", "7 days", 10080, 62, 3 * 86_400);
  switch (scenario) {
    case "limits-antigravity":
      return { pooled: [], engines: [claude, codex(weekly), antigravity()], unavailable: [] };
    case "limits-near":
      return { pooled: [], engines: [claude, codex(window("primary", "5 hours", 300, 93, 38 * 60), weekly)], unavailable: [] };
    case "limits-reached":
      return { pooled: [], engines: [claude, codex(window("primary", "5 hours", 300, 100, 62 * 60), { ...weekly, used_percent: 71 })], unavailable: [] };
    case "limits-signedout":
      return { pooled: [], engines: [claude], unavailable: [{ engine: "codex", reason: "Not signed in." }] };
    case "limits-error":
      return { pooled: [], engines: [], unavailable: [{ engine: "codex", reason: "The engine did not answer." }] };
    case "limits-claude":
      return { pooled: [], engines: [claude], unavailable: [] };
    case "limits-providers":
      return { pooled: [], engines: [], unavailable: [] };
    default:
      return { pooled: [], engines: [claude, codex(weekly)], unavailable: [] };
  }
}

const requestCoverage = [
  "Mock fixture: request rows are derived from the Usage report fixture; per-request values are illustrative.",
];

/**
 * `GET /api/usage/requests`: request-level rows derived from the merged Usage report so the Usage
 * readings read a `UsageRequestPage`, never the report served by `GET /api/usage`. Two Codex
 * accounts share `gpt-5.2-codex` (the Mac and the Linux workstation), which exercises the
 * duplicate-model rendering as well as account attribution.
 */
export const usageRequestPage = (days: number | null, nowIso: string): UsageRequestPage => {
  const report = usageReportForDevice("all", nowIso);
  const since = days === null || !Number.isFinite(days) ? null : shiftIso(nowIso, -Math.max(0, days - 1) * 86_400_000).slice(0, 10);
  const rows: UsageRequestRow[] = [];
  const seen = new Map<string, number>();
  let id = 0;
  for (const engine of report?.engines ?? []) {
    if (engine.status === "no_history") continue;
    const day = engine.days.at(-1)?.date ?? nowIso.slice(0, 10);
    if (since !== null && day < since) continue;
    for (const model of engine.models) {
      const key = `${engine.engine}:${model.model}`;
      const index = seen.get(key) ?? 0;
      seen.set(key, index + 1);
      const account = engine.engine === "codex" && index > 0
        ? "linux-ws"
        : engine.engine === "claude"
          ? model.model === "claude-opus" ? "claude-personal" : "claude-work"
          : engine.engine;
      const prompt = model.input_tokens + model.cache_read_tokens + model.cache_write_tokens;
      id += 1;
      rows.push({
        id,
        request_key: `${engine.engine}:${account}:${model.model}:${index}`,
        workspace: null,
        account,
        harness: engine.engine,
        backend: null,
        endpoint: null,
        runtime_version: null,
        session: `mock-session-${id}`,
        run: null,
        bot: null,
        attempt: 0,
        request_id: `mock-${engine.engine}-${id}`,
        sequence: 0,
        at: `${day}T12:00:00Z`,
        day,
        evidence: "provider_response",
        activity: "user",
        model: model.model,
        tier: "standard",
        input_tokens: model.input_tokens,
        output_tokens: model.output_tokens,
        cache_read_tokens: model.cache_read_tokens,
        cache_write_tokens: model.cache_write_tokens,
        prompt_tokens: prompt,
        reasoning_tokens: null,
        reasoning_in_output: false,
        total_tokens: prompt + model.output_tokens,
        semantics: "increment",
        operation: "billable",
        reported_cost: null,
        reported_currency: null,
        estimated_cost: model.estimated_cost,
        cost_currency: model.estimated_cost === null ? null : "USD",
        pricing_source: model.estimated_cost === null ? "unpriced" : "rate_card",
        rate_version: model.estimated_cost === null ? null : "undated",
        parent_key: null,
        overlap: "none",
        billable: true,
      });
    }
  }
  return { requests: rows, total: rows.length, next_before: null, coverage: requestCoverage };
};

const sessionCoverage = [
  "Mock fixture: session rows are illustrative and derived from the Usage report fixture; session cumulative usage is separate from context occupancy.",
];

/**
 * `GET /api/usage/sessions`: per-thread readings for the Session breakdown, plus the current
 * thread when the composer asks with `thread=`. A thread with runs but no reported usage reads
 * Unknown; a thread that has not started reads a measured zero.
 */
export const usageSessionPage = (threadId: string | null, nowIso: string): UsageSessionPage => {
  const report = usageReportForDevice("all", nowIso);
  const modelsOf = (engine: string) => report?.engines.find((entry) => entry.engine === engine)?.models ?? [];
  const sum = (engine: string, pick: (model: ModelUsage) => number) => modelsOf(engine).reduce((total, model) => total + pick(model), 0);
  const tokensOf = (engine: string) => sum(engine, (model) => model.input_tokens + model.output_tokens + model.cache_read_tokens + model.cache_write_tokens);
  const shareOf = (engine: string) => {
    const input = sum(engine, (model) => model.input_tokens);
    const read = sum(engine, (model) => model.cache_read_tokens);
    const write = sum(engine, (model) => model.cache_write_tokens);
    const denominator = input + read + write;
    return denominator > 0 ? read / denominator : null;
  };
  const rows: UsageSessionRow[] = [
    {
      thread_id: "mock-session-chief",
      project_id: "p-app",
      title: "Chief thread",
      bot: "Chief of Staff",
      engine: "claude",
      account: "claude",
      session: "mock-session-chief",
      // Synthetic-exact reproduction of the recorded chat-context-usage/session source counts.
      turns: 6,
      steps: 141,
      cumulative_tokens: 8_049_685,
      uncached_input_tokens: 500_000,
      cache_read_tokens: 6_000_000,
      cache_write_tokens: 0,
      output_tokens: 1_500_000,
      cache_hit: 0.8587,
      unknown_requests: 0,
      speed_tokens_per_second: 65,
      context_used_tokens: 43_520,
      context_window_tokens: 128_000,
      context_percent: 34,
      last_at: shiftIso(nowIso, -60_000),
      measured_zero: false,
      unknown: false,
    },
    {
      thread_id: "mock-session-builder",
      project_id: "p-app",
      title: "Worker attempt 1",
      bot: "U2 · Builder",
      engine: "codex",
      account: "codex, linux-ws",
      session: "mock-session-builder",
      // Synthetic-exact reproduction of the recorded two-pane worker count (1 turn / 97 steps).
      turns: 1,
      steps: 97,
      cumulative_tokens: tokensOf("codex"),
      uncached_input_tokens: sum("codex", (model) => model.input_tokens),
      cache_read_tokens: sum("codex", (model) => model.cache_read_tokens),
      cache_write_tokens: sum("codex", (model) => model.cache_write_tokens),
      output_tokens: sum("codex", (model) => model.output_tokens),
      cache_hit: shareOf("codex"),
      unknown_requests: 0,
      speed_tokens_per_second: 74,
      context_used_tokens: 65_536,
      context_window_tokens: 128_000,
      context_percent: 51.2,
      last_at: shiftIso(nowIso, -3_600_000),
      measured_zero: false,
      unknown: false,
    },
    {
      thread_id: "mock-session-reviewer",
      project_id: "p-app",
      title: "Worker attempt 2",
      bot: "U3 · Reviewer",
      engine: "opencode",
      account: "opencode",
      session: null,
      turns: 0,
      steps: 0,
      cumulative_tokens: 0,
      uncached_input_tokens: null,
      cache_read_tokens: null,
      cache_write_tokens: null,
      output_tokens: null,
      cache_hit: null,
      unknown_requests: 0,
      speed_tokens_per_second: null,
      context_used_tokens: null,
      context_window_tokens: null,
      context_percent: null,
      last_at: shiftIso(nowIso, -7_200_000),
      measured_zero: true,
      unknown: false,
    },
    {
      thread_id: "mock-session-researcher",
      project_id: "p-app",
      title: "Worker attempt 3",
      bot: "U4 · Researcher",
      engine: "pi",
      account: "pi",
      session: null,
      turns: null,
      steps: null,
      cumulative_tokens: null,
      uncached_input_tokens: null,
      cache_read_tokens: null,
      cache_write_tokens: null,
      output_tokens: null,
      cache_hit: null,
      unknown_requests: 0,
      speed_tokens_per_second: null,
      context_used_tokens: null,
      context_window_tokens: null,
      context_percent: null,
      last_at: shiftIso(nowIso, -10_800_000),
      measured_zero: false,
      unknown: true,
    },
  ];
  if (threadId) {
    const known = rows.find((row) => row.thread_id === threadId);
    if (known) return { sessions: [known], coverage: sessionCoverage };
    return {
      sessions: [
        {
          thread_id: threadId,
          project_id: "p-app",
          title: threadId,
          bot: null,
          engine: "claude",
          account: "",
          session: null,
          turns: null,
          steps: null,
          cumulative_tokens: null,
          uncached_input_tokens: null,
          cache_read_tokens: null,
          cache_write_tokens: null,
          output_tokens: null,
          cache_hit: null,
          unknown_requests: 0,
          speed_tokens_per_second: null,
          context_used_tokens: null,
          context_window_tokens: null,
          context_percent: null,
          last_at: nowIso,
          measured_zero: false,
          unknown: true,
        },
      ],
      coverage: ["No request-level usage is recorded for this thread in the mock fixture."],
    };
  }
  return { sessions: rows, coverage: sessionCoverage };
};
