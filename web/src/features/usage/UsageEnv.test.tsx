import { useState } from "react";
import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import { api, ApiFailure } from "../../api/client";
import type { EngineStatus, UsageReport } from "../../api/types";
import { useWorkspace } from "../../product/state/workspace";
import { UsageDevices } from "./UsageDevices";
import { UsagePage } from "./UsagePage";
import { UsageView } from "./UsageView";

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

const NOW = Date.parse("2026-11-08T14:02:00Z");

function report(over: Partial<UsageReport> = {}, tokens = 101): UsageReport {
  const model = (name: string) => ({
    model: name, input_tokens: tokens, output_tokens: 0, cache_read_tokens: 0, cache_write_tokens: 0,
    estimated_cost: null, cost_split: null, tiers: [{ tier: "standard", tokens, estimated_cost: null }], unpriced_tokens: tokens, days: [],
  });
  return {
    host_id: "local", scanned_at: new Date(NOW - 60_000).toISOString(),
    engines: [
      { engine: "claude", status: "scanned", files_scanned: 400, files_skipped: 2, history_path: null, models: [model("opus")], days: [] },
      { engine: "codex", status: "scanned", files_scanned: 12, files_skipped: 1, history_path: null, models: [model("gpt")], days: [] },
      { engine: "cursor", status: "no_history", files_scanned: 0, files_skipped: 0, history_path: null, models: [], days: [] },
    ],
    ...over,
  };
}

beforeEach(() => {
  vi.restoreAllMocks();
  vi.spyOn(Date, "now").mockReturnValue(NOW);
  vi.spyOn(api, "usage").mockResolvedValue(report());
  vi.spyOn(api, "usageAgents").mockResolvedValue({ agents: [], coverage: [] });
});

it("usage-env-filter: the environment filter comes first, offers This computer and names No other computers synced with Relay ready when alone", async () => {
  render(<UsagePage />);
  await screen.findByRole("button", { name: "Scan again" });
  const picker = screen.getByRole("button", { name: "Environment: This computer" });
  expect(picker).toHaveTextContent("This computer");
  const first = picker.parentElement!.firstElementChild;
  expect(first).toBe(picker);
  await userEvent.click(picker);
  const menu = screen.getByRole("menu", { name: "Environment" });
  expect(within(menu).getByRole("menuitem", { name: /This computer/ })).toBeVisible();
  const other = within(menu).getByRole("menuitem", { name: /No other computers synced/ });
  expect(other).toBeDisabled();
  expect(other).toHaveTextContent("Relay ready");
});

it("usage-env-filter: multi-PC relay shows All computers, switches Environment to a peer PC, and updates ScanLine", async () => {
  const peerId = "peer-linux-box";
  const devices = [
    {
      device_id: "self-mac",
      device_name: "MacBook Pro",
      os: "macos",
      is_self: true,
      scanned_at: new Date(NOW - 60_000).toISOString(),
      total_tokens: 202,
      total_cost: null,
      engines: ["claude", "codex"],
    },
    {
      device_id: peerId,
      device_name: "Studio Workstation",
      os: "linux",
      is_self: false,
      scanned_at: new Date(NOW - 10 * 60_000).toISOString(),
      total_tokens: 500,
      total_cost: 1.5,
      engines: ["claude"],
    },
  ];
  vi.mocked(api.usage).mockImplementation(async (_days, _signal, device) => {
    if (device === peerId) {
      return report({
        host_id: peerId,
        selected_device: peerId,
        devices,
        engines: [
          {
            engine: "claude",
            status: "scanned",
            files_scanned: 5,
            files_skipped: 0,
            history_path: null,
            models: [
              {
                model: "peer-opus",
                input_tokens: 500,
                output_tokens: 0,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                estimated_cost: 1.5,
                cost_split: null,
                tiers: [{ tier: "standard", tokens: 500, estimated_cost: 1.5 }],
                unpriced_tokens: 0,
                days: [],
              },
            ],
            days: [],
          },
        ],
      });
    }
    return report({ devices, selected_device: "all" });
  });

  try {
    render(<UsagePage />);
    const line = await screen.findByRole("group", { name: "Scan status" });
    expect(line).toHaveTextContent(/All 2 computers · Scanned this computer at .* · 412 files read/);
    const picker = screen.getByRole("button", { name: "Environment: All computers" });
    expect(picker).toHaveTextContent("All computers");

    await userEvent.click(picker);
    const menu = screen.getByRole("menu", { name: "Environment" });
    expect(within(menu).getByRole("menuitem", { name: /All computers.*2 PCs/ })).toBeVisible();
    expect(within(menu).getByRole("menuitem", { name: /This computer.*macOS/ })).toBeVisible();
    await userEvent.click(within(menu).getByRole("menuitem", { name: /Studio Workstation.*Linux/ }));

    expect(api.usage).toHaveBeenCalledWith(30, expect.any(AbortSignal), peerId);
    expect(await screen.findByRole("row", { name: /peer-opus/ })).toBeVisible();
    expect(screen.getByRole("button", { name: "Environment: Studio Workstation" })).toHaveTextContent("Studio Workstation");
    expect(screen.getByRole("group", { name: "Scan status" })).toHaveTextContent(
      "Synced from Studio Workstation (10m ago) · 5 files read",
    );
  } finally {
    localStorage.removeItem("orbyn.usage.v1");
  }
});

it("usage-env-filter: the provider filter lists all 12 canonical providers plus custom ACP engines with No activity on inactive ones", async () => {
  const data = report();
  data.engines.push({ engine: "custom-acp", status: "no_history", files_scanned: 0, files_skipped: 0, history_path: null, models: [], days: [] });
  vi.mocked(api.usage).mockResolvedValue(data);
  render(<UsagePage />);
  await screen.findByRole("button", { name: "Scan again" });
  await userEvent.click(screen.getByRole("button", { name: /All providers/ }));
  const menu = screen.getByRole("menu", { name: "Providers" });
  expect(within(menu).getAllByRole("menuitem").map((item) => item.textContent)).toEqual([
    "All providers",
    "Claude",
    "Codex",
    "MuseNo activity",
    "PiNo activity",
    "OpenCodeNo activity",
    "Grok Build (Cursor)No activity",
    "KiroNo activity",
    "FXNo activity",
    "ACPNo activity",
    "AntigravityNo activity",
    "GrokNo activity",
    "GeminiNo activity",
    "custom-acpNo activity",
  ]);
});

it("usage-env-filter: one line under the filters says when this computer was scanned, files read and unreadable", async () => {
  render(<UsagePage />);
  const line = await screen.findByRole("group", { name: "Scan status" });
  expect(line).toHaveTextContent(/Scanned this computer at .* · 412 files read · 3 unreadable/);
  expect(within(line).getByRole("button", { name: "Details" })).toBeVisible();
  expect(within(line).getByRole("button", { name: "Scan again" })).toBeEnabled();
  expect(screen.getByRole("group", { name: "Scan status" }).closest("[data-stale]")).toBeNull();
});

it("usage-env-filter: Scan again reads the history again and a failed scan is shown while the figures stay", async () => {
  vi.spyOn(api, "refreshUsage").mockRejectedValue(new ApiFailure("unavailable", "Local scan failed.", 503));
  render(<UsagePage />);
  await userEvent.click(await screen.findByRole("button", { name: "Scan again" }));
  expect(api.refreshUsage).toHaveBeenCalledTimes(1);
  expect(await screen.findByRole("alert")).toHaveTextContent("Local scan failed.");
  expect(screen.getByRole("group", { name: "Scan status" })).toBeVisible();
});

it("usage-env-stale: a scan from days ago keeps the figures, dims them and says how old they are", async () => {
  vi.mocked(api.usage).mockResolvedValue(report({ scanned_at: new Date(NOW - 3 * 86_400_000).toISOString() }));
  render(<UsagePage />);
  const line = await screen.findByRole("group", { name: "Scan status" });
  expect(line).toHaveTextContent("Showing the last scan: 3 days ago · 412 files read");
  expect(within(line).getByRole("button", { name: "Scan again" })).toBeEnabled();
  expect(line.closest("[data-stale]")).not.toBeNull();
  expect(screen.getAllByRole("table").length).toBeGreaterThan(0);
  expect(line.querySelector("[class*=amber], [class*=warn]")).toBeNull();
});

it("usage-env-stale: Scan again recomputes the figures and the dimming goes", async () => {
  vi.mocked(api.usage).mockResolvedValue(report({ scanned_at: new Date(NOW - 3 * 86_400_000).toISOString() }));
  vi.spyOn(api, "refreshUsage").mockResolvedValue(report({}, 202));
  render(<UsagePage />);
  await userEvent.click(await screen.findByRole("button", { name: "Scan again" }));
  await act(async () => undefined);
  expect(await screen.findByRole("group", { name: "Scan status" })).toHaveTextContent(/Scanned this computer at/);
  expect(screen.getByRole("group", { name: "Scan status" }).closest("[data-stale]")).toBeNull();
});

it("usage-env-filter: the page has no top-bar refresh; Scan again beside the scan line is the one control", async () => {
  render(<UsagePage />);
  await screen.findByRole("button", { name: "Scan again" });
  expect(screen.queryByRole("button", { name: "Refresh usage" })).toBeNull();
  expect(screen.getAllByRole("button", { name: "Scan again" })).toHaveLength(1);
});

it("usage-env-filter: Details expands one line per engine by display name, problems first then clean", async () => {
  const data = report();
  data.engines[0] = { ...data.engines[0]!, files_scanned: 412, files_skipped: 0 };
  data.engines[1] = { ...data.engines[1]!, files_scanned: 5, files_skipped: 3 };
  data.engines.push({ engine: "gemini", status: "scanned", files_scanned: 1, files_skipped: 1, history_path: null, models: [], days: [] });
  vi.mocked(api.usage).mockResolvedValue(data);
  render(<UsagePage />);
  const toggle = await screen.findByRole("button", { name: "Details" });
  expect(toggle).toHaveAttribute("aria-expanded", "false");
  await userEvent.click(toggle);
  expect(toggle).toHaveAttribute("aria-expanded", "true");
  const lines = within(screen.getByRole("list", { name: "Scan details" })).getAllByRole("listitem").map((item) => item.textContent);
  expect(lines).toEqual([
    "Codex: 3 files could not be read.",
    "Gemini: 1 file could not be read.",
    "Grok Build (Cursor): no history on this computer.",
    "Claude: 412 files read.",
  ]);
});

it("usage-env-stale: under 24 hours nothing dims and the line shows the scan time", async () => {
  vi.mocked(api.usage).mockResolvedValue(report({ scanned_at: new Date(NOW - 23 * 3_600_000).toISOString() }));
  render(<UsagePage />);
  const line = await screen.findByRole("group", { name: "Scan status" });
  expect(line).toHaveTextContent(/Scanned this computer at/);
  expect(line.closest("[data-stale]")).toBeNull();
});

it("usage-env-stale: the age is in hours up to 47 hours and in days after", async () => {
  vi.mocked(api.usage).mockResolvedValue(report({ scanned_at: new Date(NOW - 47 * 3_600_000).toISOString() }));
  const { unmount } = render(<UsagePage />);
  expect(await screen.findByRole("group", { name: "Scan status" })).toHaveTextContent("Showing the last scan: 47 hours ago");
  unmount();
  vi.mocked(api.usage).mockResolvedValue(report({ scanned_at: new Date(NOW - 48 * 3_600_000).toISOString() }));
  render(<UsagePage />);
  expect(await screen.findByRole("group", { name: "Scan status" })).toHaveTextContent("Showing the last scan: 2 days ago");
});

it("usage-env-details: Details lists each engine's folder, read count, unreadable count and no-history status while excluding no-history engines from totals", async () => {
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
    days: [],
  });
  useWorkspace.setState({
    engines: {
      data: [engine("claude", "Claude Code"), engine("codex", "Codex"), engine("opencode", "OpenCode")],
      error: null,
      loading: false,
    },
  });
  vi.mocked(api.usage).mockResolvedValue({
    host_id: "local",
    scanned_at: new Date(NOW - 60_000).toISOString(),
    engines: [
      {
        engine: "claude",
        status: "scanned",
        files_scanned: 388,
        files_skipped: 3,
        history_path: "~/.claude/projects",
        models: [model("Opus 5.5", 3_248_000, 7_952_000), model("Sonnet 5.5", 1_711_000, 4_189_000)],
        days: [],
      },
      {
        engine: "codex",
        status: "scanned",
        files_scanned: 24,
        files_skipped: 0,
        history_path: "~/.codex/sessions",
        models: [model("GPT-5.2 Codex", 377_000, 923_000)],
        days: [],
      },
      {
        engine: "opencode",
        status: "no_history",
        files_scanned: 0,
        files_skipped: 0,
        history_path: null,
        models: [],
        days: [],
      },
    ],
  });

  render(<UsagePage />);
  const line = await screen.findByRole("group", { name: "Scan status" });
  expect(line).toHaveTextContent(/Scanned this computer at .* · 412 files read · 3 unreadable/);
  expect(screen.getByRole("region", { name: "Totals" })).toHaveTextContent("18,400,000");
  const summary = screen.getByRole("heading", { name: "Providers" }).closest(".usage-summary") as HTMLElement;
  expect(summary.querySelectorAll(".usage-engine")).toHaveLength(2);

  await userEvent.click(screen.getByRole("button", { name: /All providers/ }));
  const menu = screen.getByRole("menu", { name: "Providers" });
  expect(within(menu).getAllByRole("menuitem").map((item) => item.textContent)).toEqual([
    "All providers",
    "Claude Code",
    "Codex",
    "MuseNo activity",
    "PiNo activity",
    "OpenCodeNo activity",
    "Grok Build (Cursor)No activity",
    "KiroNo activity",
    "FXNo activity",
    "ACPNo activity",
    "AntigravityNo activity",
    "GrokNo activity",
    "GeminiNo activity",
  ]);
  await userEvent.keyboard("{Escape}");

  const toggle = screen.getByRole("button", { name: "Details" });
  expect(toggle).toHaveAttribute("aria-expanded", "false");
  await userEvent.click(toggle);
  expect(toggle).toHaveAttribute("aria-expanded", "true");

  const lines = within(screen.getByRole("list", { name: "Scan details" })).getAllByRole("listitem").map((item) => item.textContent);
  expect(lines).toEqual([
    "Claude Code: 3 files could not be read. Read from ~/.claude/projects.",
    "OpenCode: no history on this computer.",
    "Codex: 24 files read. Read from ~/.codex/sessions.",
  ]);
  expect(screen.queryByRole("button", { name: /Copy details/i })).toBeNull();

  await userEvent.click(toggle);
  expect(toggle).toHaveAttribute("aria-expanded", "false");
  expect(screen.queryByRole("list", { name: "Scan details" })).toBeNull();
});

it("UsageView computes period dates using its now prop rather than drifting to wall-clock Date", () => {
  const fixedNow = Date.UTC(2025, 0, 15, 12, 0, 0);
  const fixedReport: UsageReport = {
    host_id: "local",
    scanned_at: "2025-01-15T12:00:00Z",
    engines: [
      {
        engine: "claude",
        status: "scanned",
        files_scanned: 1,
        files_skipped: 0,
        history_path: null,
        models: [
          {
            model: "local-model",
            input_tokens: 150,
            output_tokens: 0,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            estimated_cost: 0.01,
            cost_split: null,
            tiers: [{ tier: "standard", tokens: 150, estimated_cost: 0.01 }],
            unpriced_tokens: 0,
            days: [{ date: "2025-01-15", tokens: 150, estimated_cost: 0.01 }],
          },
        ],
        days: [{ date: "2025-01-15", tokens: 150, estimated_cost: 0.01 }],
      },
    ],
  };
  const { container } = render(
    <UsageView
      report={fixedReport}
      metric="tokens"
      days={7}
      only={null}
      now={fixedNow}
      nameOf={(id) => id}
      onSaved={() => undefined}
    />,
  );
  // Chart renders a bar rect and x-axis ticks anchored to fixedNow (2025-01-09..2025-01-15);
  // if UsageView ignored `now`, 2025-01-15 would fall outside wall-clock dates with 0 bar rects.
  const expectedTick = (iso: string) =>
    new Date(`${iso}T00:00:00Z`).toLocaleDateString(undefined, { month: "short", day: "numeric", timeZone: "UTC" }).toUpperCase();
  const ticks = Array.from(container.querySelectorAll("text.usage-tick")).map((el) => el.textContent);
  expect(ticks).toContain(expectedTick("2025-01-09"));
  expect(ticks).toContain(expectedTick("2025-01-12"));
  expect(ticks).toContain(expectedTick("2025-01-15"));
  expect(container.querySelectorAll("rect.usage-bar")).toHaveLength(1);
});

it("moves focus to the Connected computers heading when Show all computers unmounts", async () => {
  const user = userEvent.setup();
  const devices = [
    { device_id: "self", device_name: "Mac Mini", os: "macos", is_self: true, scanned_at: "2025-01-15T12:00:00Z", engines: ["claude"], total_tokens: 100, total_cost: 1 },
    { device_id: "peer", device_name: "Windows Rig", os: "windows", is_self: false, scanned_at: "2025-01-15T12:00:00Z", engines: ["codex"], total_tokens: 200, total_cost: 2 },
  ];
  function Harness() {
    const [selected, setSelected] = useState("peer");
    return <UsageDevices devices={devices} selectedDevice={selected} metric="tokens" now={Date.parse("2025-01-15T12:05:00Z")} nameOf={(id) => id} onSelectDevice={setSelected} />;
  }
  render(<Harness />);
  const reset = screen.getByRole("button", { name: "Show all computers" });
  reset.focus();
  await user.click(reset);
  expect(screen.queryByRole("button", { name: "Show all computers" })).toBeNull();
  expect(screen.getByRole("heading", { name: "Connected computers" })).toHaveFocus();
});