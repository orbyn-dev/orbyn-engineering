import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../api/client";
import type { EngineStatus, LimitsOverview, UsageReport } from "../../api/types";
import { useWorkspace } from "../../product/state/workspace";
import { setViewportWidth } from "../../test-support";
import { UsagePage } from "./UsagePage";

/**
 * The Usage narrow frames at 640 px: usage-env-narrow, usage-claude-windows-narrow
 * and usage-providers-narrow. jsdom has no CSS layout engine, so each test renders
 * the real UsagePage at 640 px and verifies the responsive rules in usage.css.
 */
function stylesheet(path: string): string {
  return readFileSync(join(process.cwd(), path), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
}

function expectNoInlineWidthPast(root: ParentNode, width: number) {
  for (const element of root.querySelectorAll<HTMLElement>("[style]")) {
    for (const property of ["width", "minWidth"] as const) {
      const value = element.style[property];
      const pixels = /^(\d+(?:\.\d+)?)px$/.exec(value);
      if (pixels) expect(Number(pixels[1]), `${property}: ${value} in a ${width} px window`).toBeLessThanOrEqual(width);
    }
  }
}

function narrowBlock(css: string, header: string, selector: string): string {
  let from = 0;
  while (from < css.length) {
    const at = css.indexOf(header, from);
    if (at < 0) break;
    const open = css.indexOf("{", at);
    if (open < 0) break;
    let depth = 0;
    let end = open;
    for (; end < css.length; end++) {
      if (css[end] === "{") depth++;
      else if (css[end] === "}") {
        depth--;
        if (depth === 0) break;
      }
    }
    const body = css.slice(open + 1, end);
    if (body.includes(selector)) return body;
    from = end + 1;
  }
  throw new Error(`No ${header} block names ${selector}`);
}

const engine = (id: string, name: string): EngineStatus => ({
  id,
  name,
  tier: "native",
  capabilities: {
    streaming: true,
    goal_control: false,
    decline_feedback: false,
    permission_modes: ["supervised"],
    approvals: true,
    resume: true,
    mcp: true,
    sandbox: true,
    managed: true,
    skill_delivery: [],
    background_tasks: false,
    stop_task: false,
    steer: false,
    fork: false,
    revert: false,
  },
  installed: true,
  path: `/usr/local/bin/${id}`,
  version: "1.0.0",
  auth: "logged_in",
  installer: "npm",
  latest: null,
  support: "tested",
  update_command: null,
  manual_hint: null,
  sign_in_command: null,
  updating: false,
  problem: null,
});

function usageReport(): UsageReport {
  const today = new Date().toISOString().slice(0, 10);
  const model = (name: string, input: number, cached: number) => ({
    model: name,
    input_tokens: input,
    output_tokens: 0,
    cache_read_tokens: cached,
    cache_write_tokens: 0,
    estimated_cost: null,
    cost_split: null,
    tiers: [{ tier: "standard", tokens: input + cached, estimated_cost: null }],
    unpriced_tokens: input + cached,
    days: [{ date: today, tokens: input + cached, estimated_cost: null }],
  });
  return {
    host_id: "local",
    scanned_at: new Date().toISOString(),
    engines: [
      {
        engine: "claude",
        status: "scanned",
        files_scanned: 388,
        files_skipped: 3,
        history_path: "~/.claude/projects",
        models: [model("Opus 5.5", 3_248_000, 7_952_000), model("Sonnet 5.5", 1_711_000, 4_189_000)],
        days: [{ date: today, tokens: 17_100_000, estimated_cost: null }],
      },
      {
        engine: "codex",
        status: "scanned",
        files_scanned: 24,
        files_skipped: 0,
        history_path: "~/.codex/sessions",
        models: [model("GPT-5.2 Codex", 377_000, 923_000)],
        days: [{ date: today, tokens: 1_300_000, estimated_cost: null }],
      },
    ],
  };
}

beforeEach(() => {
  vi.restoreAllMocks();
  vi.spyOn(api, "usage").mockResolvedValue(usageReport());
});

describe("usage-env-narrow", () => {
  it("usage-env-narrow: keeps the environment filter, periods, scan line, totals, chart and model table reachable at 640 px", async () => {
    setViewportWidth(640);
    useWorkspace.setState({
      engines: { data: [engine("claude", "Claude Code"), engine("codex", "Codex")], error: null, loading: false },
    });
    const { container } = render(<UsagePage />);

    const opus = await screen.findByRole("row", { name: /Opus 5\.5/ });
    expect(screen.getByRole("heading", { level: 1, name: "Usage" })).toBeVisible();
    expect(screen.getByRole("tab", { name: "Usage" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("tab", { name: "Limits" })).toHaveAttribute("aria-selected", "false");

    const env = screen.getByRole("button", { name: "Environment" });
    expect(env).toHaveTextContent("This computer");
    const periods = screen.getByRole("radiogroup", { name: "Usage period" });
    for (const label of ["Past 24h", "7 days", "30 days", "90 days"]) {
      expect(within(periods).getByRole("radio", { name: label })).toBeVisible();
    }
    expect(screen.getByRole("button", { name: /All providers/ })).toBeVisible();
    const metric = screen.getByRole("radiogroup", { name: "Usage metric" });
    expect(within(metric).getByRole("radio", { name: "Cost" })).toBeVisible();
    expect(within(metric).getByRole("radio", { name: "Tokens" })).toBeChecked();

    const scan = screen.getByRole("group", { name: "Scan status" });
    expect(scan).toHaveTextContent(/Scanned this computer at .* · 412 files read · 3 unreadable/);
    expect(within(scan).getByRole("button", { name: "Details" })).toBeVisible();
    expect(within(scan).getByRole("button", { name: "Scan again" })).toBeEnabled();

    const totals = screen.getByRole("region", { name: "Totals" });
    expect(totals).toHaveTextContent("Processed tokens");
    expect(totals).toHaveTextContent("18.4M");
    expect(totals).toHaveTextContent("Cache hits");
    expect(totals).toHaveTextContent("71.0%");

    expect(screen.getByRole("img", { name: "Daily processed tokens by engine" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Providers" })).toBeVisible();
    expect(screen.getByText("Claude Code")).toBeVisible();
    expect(screen.getByText("Codex")).toBeVisible();

    expect(opus).toHaveTextContent("11.2M");
    expect(opus).toHaveTextContent("60.9%");
    const sonnet = screen.getByRole("row", { name: /Sonnet 5\.5/ });
    expect(sonnet).toHaveTextContent("5.9M");
    expect(sonnet).toHaveTextContent("32.1%");
    const gpt = screen.getByRole("row", { name: /GPT-5\.2 Codex/ });
    expect(gpt).toHaveTextContent("1.3M");
    expect(gpt).toHaveTextContent("7.1%");

    await userEvent.click(env);
    const menu = screen.getByRole("menu", { name: "Environment" });
    expect(within(menu).getByRole("menuitem", { name: /This computer/ })).toBeVisible();
    const noPeers = within(menu).getByRole("menuitem", { name: /No other computers synced/ });
    expect(noPeers).toBeDisabled();
    expect(noPeers).toHaveTextContent("Relay ready");
    expectNoInlineWidthPast(container, 640);
  });

  it("usage-env-narrow: renders multi-PC Connected computers and all 12 canonical providers at 640 px without inline overflow", async () => {
    setViewportWidth(640);
    const now = Date.now();
    const base = usageReport();
    vi.mocked(api.usage).mockResolvedValue({
      ...base,
      selected_device: "all",
      devices: [
        {
          device_id: "self-mac",
          device_name: "MacBook Pro",
          os: "macos",
          is_self: true,
          scanned_at: new Date(now - 60_000).toISOString(),
          total_tokens: 18_400_000,
          total_cost: null,
          engines: ["claude", "codex"],
        },
        {
          device_id: "peer-win",
          device_name: "Desktop PC",
          os: "windows",
          is_self: false,
          scanned_at: new Date(now - 5 * 60_000).toISOString(),
          total_tokens: 4_200_000,
          total_cost: null,
          engines: ["opencode"],
        },
      ],
    });
    useWorkspace.setState({
      engines: { data: [engine("claude", "Claude Code"), engine("codex", "Codex")], error: null, loading: false },
    });
    const { container } = render(<UsagePage />);
    await screen.findByRole("table", { name: "Connected computers" });
    expect(screen.getByRole("button", { name: "Environment" })).toHaveTextContent("All computers");
    expect(screen.getByRole("button", { name: "MacBook Pro" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Desktop PC" })).toBeVisible();
    expect(screen.getByText("Other supported providers with no usage in this period")).toBeVisible();
    for (const label of ["Muse", "Pi", "OpenCode", "Cursor", "Kiro", "FX", "ACP", "Antigravity", "Grok", "Gemini"]) {
      expect(screen.getByRole("button", { name: new RegExp(`^${label}`) })).toBeVisible();
    }
    expectNoInlineWidthPast(container, 640);
  });

  it("usage-env-narrow: wraps filters and scan status and stacks chart above providers in usage.css", () => {
    const css = stylesheet("src/features/usage/usage.css");
    expect(css).toMatch(/\.usage-filters\s*\{[^}]*flex-wrap: wrap;/s);
    expect(css).toMatch(/\.usage-scan-line\s*\{[^}]*flex-wrap: wrap;/s);
    expect(css).toMatch(/\.usage-cols\s*\{[^}]*flex-direction: column;/s);
    expect(css).toMatch(/\.usage-table\s*\{[^}]*overflow-x: auto;/s);
    const below899 = narrowBlock(css, "@media (max-width: 899px)", ".usage-cols");
    expect(below899).toMatch(/\.usage-cols\s*\{[^}]*grid-template-columns: minmax\(0, 1fr\);/s);
  });
});

describe("usage-claude-windows-narrow", () => {
  it("usage-claude-windows-narrow: shows Claude Code Not reported and Codex Weekly limit at 640 px", async () => {
    setViewportWidth(640);
    const now = new Date(2026, 10, 5, 12, 0, 0).getTime();
    const resetsAt = new Date(2026, 10, 9, 12, 0, 0).toISOString();
    vi.spyOn(Date, "now").mockReturnValue(now);

    const overview: LimitsOverview = {
      pooled: [],
      engines: [
        { engine: "claude", checked_at: "", limits: {}, plan: null, windows: [] },
        {
          engine: "codex",
          checked_at: "",
          limits: {},
          plan: null,
          windows: [{ id: "secondary", label: "7 days", used_percent: 62, window_minutes: 10080, resets_at: resetsAt }],
        },
      ],
      unavailable: [],
    };
    vi.spyOn(api, "limits").mockResolvedValue(overview);
    useWorkspace.setState({
      engines: { data: [engine("claude", "Claude Code"), engine("codex", "Codex")], error: null, loading: false },
    });

    const { container } = render(<UsagePage />);
    await screen.findByRole("row", { name: /Opus 5\.5/ });
    await userEvent.click(screen.getByRole("tab", { name: "Limits" }));

    const claude = await screen.findByRole("region", { name: "Claude Code" });
    expect(within(claude).getByRole("heading", { name: "Claude Code" })).toBeVisible();
    expect(within(claude).getByText("Subscription window")).toBeVisible();
    expect(within(claude).getByText("Claude Code doesn’t report one. Usage is on the Usage tab.")).toBeVisible();
    expect(within(claude).getByText("Not reported")).toBeVisible();

    const codex = screen.getByRole("region", { name: "Codex" });
    expect(within(codex).getByRole("heading", { name: "Codex" })).toBeVisible();
    const weekly = within(codex).getByRole("group", { name: "Weekly limit" });
    const meter = within(weekly).getByRole("meter", { name: "Weekly limit" });
    expect(meter).toHaveAttribute("aria-valuenow", "62");
    expect(meter).toHaveAttribute("aria-valuetext", "62% used");
    expect(within(weekly).getByText("62% used")).toBeVisible();
    expect(within(weekly).getAllByText("Resets Mon 9 Nov")).toHaveLength(2);
    expectNoInlineWidthPast(container, 640);
  });

  it("usage-claude-windows-narrow: narrows the limit grid and bar minimum below 700 px in usage.css", () => {
    const css = stylesheet("src/features/usage/usage.css");
    const narrow = narrowBlock(css, "@media (max-width: 700px)", ".limit-win");
    expect(narrow).toMatch(/\.limit-win\s*\{[^}]*grid-template-columns: minmax\(0, 1fr\) minmax\(80px, 1fr\) auto;/s);
    expect(narrow).toMatch(/\.limit-win-plain\s*\{[^}]*grid-template-columns: minmax\(0, 1fr\) auto;/s);
    expect(narrow).toMatch(/\.limit-bar\s*\{[^}]*min-width: 60px;/s);
  });
});

describe("usage-providers-narrow", () => {
  it("usage-providers-narrow: lists other providers with tiles, No supported route yet and Not reported at 640 px", async () => {
    setViewportWidth(640);
    const overview: LimitsOverview = { pooled: [], engines: [], unavailable: [] };
    vi.spyOn(api, "limits").mockResolvedValue(overview);
    useWorkspace.setState({
      engines: { data: [engine("opencode", "OpenCode Go"), engine("antigravity", "Antigravity")], error: null, loading: false },
    });

    const { container } = render(<UsagePage />);
    await screen.findByRole("row", { name: /Opus 5\.5/ });
    await userEvent.click(screen.getByRole("tab", { name: "Limits" }));

    const group = await screen.findByRole("region", { name: "Reported by each engine" });
    expect(within(group).getByRole("heading", { name: "Reported by each engine" })).toBeVisible();
    for (const [name, tile] of [
      ["OpenCode Go", "O"],
      ["Antigravity", "A"],
    ] as const) {
      const row = within(group).getByText(name).closest(".limit-prow") as HTMLElement;
      expect(within(row).getByText(tile)).toBeInTheDocument();
      expect(within(row).getByText("No supported route yet")).toBeVisible();
      expect(within(row).getByText("Not reported")).toBeVisible();
    }
    expect(screen.queryByRole("meter")).toBeNull();
    expect(screen.queryByText(/% used/)).toBeNull();
    expectNoInlineWidthPast(container, 640);
  });

  it("usage-providers-narrow: hides the Reported by each engine intro below 700 px and keeps the provider row grid in usage.css", () => {
    const css = stylesheet("src/features/usage/usage.css");
    expect(css).toMatch(/\.limit-prow\s*\{[^}]*grid-template-columns: 28px minmax\(0, 1fr\) auto;/s);
    const narrow = narrowBlock(css, "@media (max-width: 700px)", ".limit-intro");
    expect(narrow).toMatch(/\.limit-intro\s*\{\s*display: none;\s*\}/);
  });
});
