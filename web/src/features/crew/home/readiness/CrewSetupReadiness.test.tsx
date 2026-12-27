import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { readinessStepLabel } from "../../../../product/engines/readiness";
import { CrewSetupReadiness } from "./CrewSetupReadiness";

const record = {
  engine: "claude",
  key: "claude@local:external:-::-:g0",
  runtime: { source: "external" },
  host: "local",
  generation: 0,
  probed_at: "2026-12-16T00:00:00Z",
  stages: [
    { step: "runtime_installed", status: "ready" },
    { step: "runtime_reachable", status: "ready" },
    { step: "authenticated", status: "ready" },
    { step: "model_available", status: "failed", detail: "The engine reported no models." },
    { step: "session_startable", status: "not_checked" },
  ],
  first_failing_step: "model_available",
  role_capabilities: { follow_up: true, steer: true, stop: true, resume: true, skills: true },
  actions: ["refresh_models", "recheck"],
  evidence: "live",
};

const json = (body: unknown) => new Response(JSON.stringify(body), { status: 200, headers: { "content-type": "application/json" } });

describe("CrewSetupReadiness", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("names a provider that is installed but cannot run a bot, once per provider, with its fix", async () => {
    const calls: string[] = [];
    vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL) => {
      calls.push(String(input));
      return json(record);
    }));
    render(<CrewSetupReadiness providers={["Claude SDK", "Claude Code"]} />);
    expect(await screen.findByText("Claude Code · not ready (no models available)")).toBeInTheDocument();
    expect(screen.getByRole("status")).toHaveClass("eh-gap", "crew-setup-readiness");
    expect(screen.getByText(/The engine reported no models/)).toBeInTheDocument();
    expect(screen.getByText(/Recheck asks the engine for its model list again/)).toBeInTheDocument();
    expect(calls).toEqual(["/api/engines/claude/readiness"]);
  });

  it("uses accurate failure labels instead of passing labels and imports enginehost gap styles", async () => {
    expect(readinessStepLabel("runtime_installed")).toBe("not installed");
    expect(readinessStepLabel("runtime_reachable")).toBe("unavailable");
    expect(readinessStepLabel("authenticated")).toBe("not signed in");
    expect(readinessStepLabel("model_available")).toBe("no models available");
    expect(readinessStepLabel("session_startable")).toBe("session unavailable");

    const signedOutRecord = {
      ...record,
      engine: "codex",
      key: "codex@local:external:-::-:g0",
      stages: [
        { step: "runtime_installed", status: "ready" },
        { step: "runtime_reachable", status: "ready" },
        { step: "authenticated", status: "failed", detail: "The engine is signed out." },
        { step: "model_available", status: "not_checked" },
        { step: "session_startable", status: "not_checked" },
      ],
      first_failing_step: "authenticated",
      actions: ["sign_in", "recheck"],
    };
    vi.stubGlobal("fetch", vi.fn(async () => json(signedOutRecord)));
    render(<CrewSetupReadiness providers={["Codex"]} />);
    expect(await screen.findByText("Codex · not ready (not signed in)")).toBeInTheDocument();
    expect(screen.queryByText(/not ready \(signed in\)/)).toBeNull();
    expect(screen.getByText(/The engine is signed out/)).toBeInTheDocument();

    const source = readFileSync(join(process.cwd(), "src/features/crew/home/readiness/CrewSetupReadiness.tsx"), "utf8");
    const css = readFileSync(join(process.cwd(), "src/features/crew/home/readiness/readiness.css"), "utf8");
    expect(source).toContain('import "../../../enginehost"');
    expect(css).toMatch(/\.crew-setup-readiness-list\s*\{[^}]*padding:\s*0 14px;/s);
    expect(css).toMatch(/\.crew-setup-readiness\s*\{[^}]*padding:\s*10px 12px;/s);
  });

  it("keeps the last record with a busy cue and failed-Recheck line", async () => {
    let rejectSecond: ((reason?: unknown) => void) | null = null;
    let calls = 0;
    vi.stubGlobal("fetch", vi.fn(async () => {
      calls += 1;
      if (calls <= 1) return json(record);
      return new Promise<Response>((_, reject) => { rejectSecond = reject; });
    }));
    const user = userEvent.setup();
    render(<CrewSetupReadiness providers={["Claude SDK"]} />);
    expect(await screen.findByText("Claude Code · not ready (no models available)")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Recheck" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Recheck" })).toHaveAttribute("aria-busy", "true"));
    expect(document.querySelector(".crew-setup-readiness .readiness-spin")).not.toBeNull();
    expect(screen.getByText("Claude Code · not ready (no models available)")).toBeInTheDocument();
    await act(async () => { rejectSecond?.(new Error("offline")); });
    const failedLine = await screen.findByText(/Couldn’t recheck\. Showing the last record from \d{2}:\d{2}\./);
    expect(failedLine).toHaveClass("readiness-error");
    await waitFor(() => expect(screen.getByRole("button", { name: "Recheck" })).not.toBeDisabled());
  });

  it("UX-350: labels combined retry Recheck all and offers per-provider Recheck and Sign in controls", async () => {
    const signedOutCodex = {
      ...record,
      engine: "codex",
      key: "codex@local:external:-::-:g0",
      stages: [
        { step: "runtime_installed", status: "ready" },
        { step: "runtime_reachable", status: "ready" },
        { step: "authenticated", status: "failed", detail: "Sign in to Codex." },
        { step: "model_available", status: "not_checked" },
        { step: "session_startable", status: "not_checked" },
      ],
      first_failing_step: "authenticated",
      actions: ["sign_in", "recheck"],
    };
    const readyClaude = { ...record, first_failing_step: null, stages: record.stages.map((s) => ({ ...s, status: "ready" })) };
    const calls: string[] = [];
    let claudeOutcome: "unready" | "ready" = "unready";
    let codexFail = false;
    vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      calls.push(url);
      if (url.includes("/codex/")) {
        if (codexFail) throw new Error("offline");
        return json(signedOutCodex);
      }
      return json(claudeOutcome === "ready" ? readyClaude : record);
    }));
    const user = userEvent.setup();
    render(<CrewSetupReadiness providers={["Claude Code", "Codex"]} />);
    expect(await screen.findByText("2 providers not ready")).toBeInTheDocument();
    expect(screen.getAllByRole("status")).toHaveLength(1);
    expect(screen.getByRole("button", { name: "Recheck all" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Recheck Claude Code" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Recheck Codex" })).toBeInTheDocument();
    const signIn = screen.getByRole("link", { name: "Sign in to Codex" });
    expect(signIn).toHaveAttribute("href", "#/settings/providers?provider=codex");
    expect(screen.queryByRole("link", { name: "Sign in to Claude Code" })).toBeNull();

    // Per-provider retry refreshes only that provider and reports independent error without touching the other.
    calls.length = 0;
    codexFail = true;
    await user.click(screen.getByRole("button", { name: "Recheck Codex" }));
    expect(await screen.findByText(/Couldn’t recheck\. Showing the last record/)).toBeInTheDocument();
    expect(calls).toEqual(["/api/engines/codex/readiness?refresh=true"]);

    // Recheck all refreshes every unready provider.
    calls.length = 0;
    codexFail = false;
    await user.click(screen.getByRole("button", { name: "Recheck all" }));
    await waitFor(() => {
      expect(calls).toContain("/api/engines/claude/readiness?refresh=true");
      expect(calls).toContain("/api/engines/codex/readiness?refresh=true");
    });

    // Partial success: rechecking Claude Code clears only Claude Code and keeps focus on the remaining readiness banner.
    claudeOutcome = "ready";
    const claudeBtn = screen.getByRole("button", { name: "Recheck Claude Code" });
    await user.click(claudeBtn);
    expect(await screen.findByText("Codex · not ready (not signed in)")).toBeInTheDocument();
    expect(screen.getByRole("status")).toHaveFocus();
  });
});
