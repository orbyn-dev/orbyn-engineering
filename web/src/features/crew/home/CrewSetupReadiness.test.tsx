import { render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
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

describe("CrewSetupReadiness", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("names a provider that is installed but cannot run a bot, once per provider, with its fix", async () => {
    const calls: string[] = [];
    vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL) => {
      calls.push(String(input));
      return new Response(JSON.stringify(record), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    }));
    render(<CrewSetupReadiness providers={["Claude SDK", "Claude SDK"]} />);
    expect(await screen.findByText("Claude SDK · not ready (models available)")).toBeInTheDocument();
    expect(screen.getByRole("status")).toHaveClass("crew-setup-readiness");
    expect(screen.getByText(/The engine reported no models/)).toBeInTheDocument();
    expect(screen.getByText(/Recheck asks the engine for its model list again/)).toBeInTheDocument();
    expect(calls).toEqual(["/api/engines/claude/readiness"]);
  });
});
