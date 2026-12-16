import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ModelReadiness } from "./ModelReadiness";

function record(engine: string, state: "signed_out" | "no_models" | "ready") {
  const stages = [
    { step: "runtime_installed", status: "ready" },
    { step: "runtime_reachable", status: "ready" },
    state === "signed_out"
      ? { step: "authenticated", status: "failed", detail: "The engine is signed out." }
      : { step: "authenticated", status: "ready" },
    state === "no_models"
      ? { step: "model_available", status: "failed", detail: "The engine reported no models." }
      : { step: "model_available", status: state === "ready" ? "ready" : "not_checked" },
    { step: "session_startable", status: state === "ready" ? "ready" : "not_checked" },
  ];
  const first = state === "signed_out" ? "authenticated" : state === "no_models" ? "model_available" : undefined;
  return {
    engine,
    key: `${engine}@local:external:-::-:g0`,
    runtime: { source: "external" },
    host: "local",
    generation: 0,
    probed_at: "2026-12-16T00:00:00Z",
    stages,
    ...(first ? { first_failing_step: first } : {}),
    role_capabilities: { follow_up: true, steer: true, stop: true, resume: true, skills: true },
    actions: state === "signed_out" ? ["sign_in", "recheck"] : state === "no_models" ? ["refresh_models", "recheck"] : [],
    evidence: "live",
  };
}

describe("shared provider readiness where bots are set up and models picked", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("the model picker shows the first failing stage, the fix and a recheck that requests a fresh probe", async () => {
    const calls: string[] = [];
    let ready = false;
    vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL) => {
      calls.push(String(input));
      return new Response(JSON.stringify(ready ? record("codex", "ready") : record("codex", "signed_out")), {
        status: 200,
        headers: { "content-type": "application/json" },
      });
    }));
    const user = userEvent.setup();
    render(<ModelReadiness engine="codex" />);
    expect(await screen.findByText("Not ready · signed in")).toBeInTheDocument();
    expect(screen.getByRole("status")).toHaveClass("model-readiness");
    expect(screen.getByText(/The engine is signed out/)).toBeInTheDocument();
    expect(screen.getByText(/Sign in with the engine's own app/)).toBeInTheDocument();
    expect(calls[0]).toBe("/api/engines/codex/readiness");
    ready = true;
    await user.click(screen.getByRole("button", { name: "Recheck" }));
    await waitFor(() => expect(screen.queryByRole("status")).toBeNull());
    expect(calls[1]).toBe("/api/engines/codex/readiness?refresh=true");
  });
});
