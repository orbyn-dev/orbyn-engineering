import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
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

const json = (body: unknown) => new Response(JSON.stringify(body), { status: 200, headers: { "content-type": "application/json" } });

describe("CrewSetupReadiness", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("names a provider that is installed but cannot run a bot, once per provider, with its fix", async () => {
    const calls: string[] = [];
    vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL) => {
      calls.push(String(input));
      return json(record);
    }));
    render(<CrewSetupReadiness providers={["Claude SDK", "Claude SDK"]} />);
    expect(await screen.findByText("Claude SDK · not ready (models available)")).toBeInTheDocument();
    expect(screen.getByRole("status")).toHaveClass("crew-setup-readiness");
    expect(screen.getByText(/The engine reported no models/)).toBeInTheDocument();
    expect(screen.getByText(/Recheck asks the engine for its model list again/)).toBeInTheDocument();
    expect(calls).toEqual(["/api/engines/claude/readiness"]);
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
    expect(await screen.findByText("Claude SDK · not ready (models available)")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Recheck" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Recheck" })).toHaveAttribute("aria-busy", "true"));
    expect(document.querySelector(".crew-setup-readiness .readiness-spin")).not.toBeNull();
    expect(screen.getByText("Claude SDK · not ready (models available)")).toBeInTheDocument();
    await act(async () => { rejectSecond?.(new Error("offline")); });
    const failedLine = await screen.findByText(/Couldn’t recheck\. Showing the last record from \d{2}:\d{2}\./);
    expect(failedLine).toHaveClass("readiness-error");
    await waitFor(() => expect(screen.getByRole("button", { name: "Recheck" })).not.toBeDisabled());
  });
});
