import { createRef } from "react";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ModelReadiness, ModelReadinessSection } from "./ModelReadiness";

function record(engine: string, state: "signed_out" | "ready") {
  const stages = [
    { step: "runtime_installed", status: "ready" },
    { step: "runtime_reachable", status: "ready" },
    state === "signed_out"
      ? { step: "authenticated", status: "failed", detail: "The engine is signed out." }
      : { step: "authenticated", status: "ready" },
    { step: "model_available", status: state === "ready" ? "ready" : "not_checked" },
    { step: "session_startable", status: state === "ready" ? "ready" : "not_checked" },
  ];
  return {
    engine,
    key: `${engine}@local:external:-::-:g0`,
    runtime: { source: "external" },
    host: "local",
    generation: 0,
    probed_at: "2026-12-16T00:00:00Z",
    stages,
    ...(state === "signed_out" ? { first_failing_step: "authenticated" } : {}),
    role_capabilities: { follow_up: true, steer: true, stop: true, resume: true, skills: true },
    actions: state === "signed_out" ? ["sign_in", "recheck"] : [],
    evidence: "live",
  };
}

const json = (body: unknown) => new Response(JSON.stringify(body), { status: 200, headers: { "content-type": "application/json" } });

describe("ModelReadiness", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("shows the first failing stage, the fix and a recheck that requests a fresh probe", async () => {
    const calls: string[] = [];
    let ready = false;
    vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL) => {
      calls.push(String(input));
      return json(ready ? record("codex", "ready") : record("codex", "signed_out"));
    }));
    const user = userEvent.setup();
    render(<ModelReadiness engine="codex" name="Codex" />);
    expect(await screen.findByText("Codex")).toBeInTheDocument();
    expect(screen.getByRole("status", { name: "Codex" })).toHaveClass("model-readiness");
    expect(screen.queryByText(/signed in/i)).toBeNull();
    expect(screen.getByText(/The engine is signed out/)).toBeInTheDocument();
    expect(screen.getByText(/Sign in with the engine's own app/)).toBeInTheDocument();
    expect(calls[0]).toBe("/api/engines/codex/readiness");
    ready = true;
    await user.click(screen.getByRole("button", { name: "Recheck Codex" }));
    await waitFor(() => expect(screen.queryByRole("status")).toBeNull());
    expect(calls[1]).toBe("/api/engines/codex/readiness?refresh=true");
  });

  it("keeps the last record with a visible busy cue and failed-Recheck line", async () => {
    let rejectSecond: ((reason?: unknown) => void) | null = null;
    let calls = 0;
    vi.stubGlobal("fetch", vi.fn(async () => {
      calls += 1;
      if (calls === 1) return json(record("codex", "signed_out"));
      return new Promise<Response>((_, reject) => { rejectSecond = reject; });
    }));
    const user = userEvent.setup();
    render(<ModelReadiness engine="codex" name="Codex" />);
    expect(await screen.findByText("Codex")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Recheck Codex" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Recheck Codex" })).toHaveAttribute("aria-busy", "true"));
    expect(screen.getByRole("button", { name: "Recheck Codex" })).toBeDisabled();
    expect(document.querySelector(".model-readiness .readiness-spin")).not.toBeNull();
    expect(screen.getByText("Rechecking…")).toBeInTheDocument();
    expect(screen.getByText("Codex")).toBeInTheDocument();
    await act(async () => { rejectSecond?.(new Error("offline")); });
    const failedLine = await screen.findByText(/Couldn’t recheck\. Showing the last record from \d{2}:\d{2}\./);
    expect(failedLine).toHaveClass("readiness-error");
    expect(screen.getByText("Codex")).toBeInTheDocument();
    const retry = screen.getByRole("button", { name: "Recheck Codex" });
    await waitFor(() => expect(retry).not.toBeDisabled());
    expect(retry).not.toHaveAttribute("aria-busy");
  });

  it("collapses multiple failing providers into one compact Review bar without duplicating GETs on expand, and auto-expands when no models exist", async () => {
    const calls: string[] = [];
    vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL) => {
      calls.push(String(input));
      const id = String(input).includes("gemini") ? "gemini" : "codex";
      return json(record(id, "signed_out"));
    }));
    const user = userEvent.setup();
    const list = [
      { key: "codex", id: "codex", name: "Codex" },
      { key: "gemini", id: "gemini", name: "Gemini CLI" },
    ];
    const { rerender } = render(
      <ModelReadinessSection engines={list} hasUsableModels sectionRef={createRef<HTMLElement>()} />,
    );
    const toggle = await screen.findByRole("button", { name: /2 provider issues/i });
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(toggle).toHaveTextContent("Review");
    expect(screen.queryByRole("button", { name: "Recheck Codex" })).toBeNull();
    expect(calls).toEqual(["/api/engines/codex/readiness", "/api/engines/gemini/readiness"]);

    await user.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    expect(toggle).toHaveTextContent("Hide");
    expect(await screen.findByRole("button", { name: "Recheck Codex" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Recheck Gemini CLI" })).toBeVisible();
    // Expanding reuses cached readiness without firing duplicate initial GETs.
    expect(calls).toEqual(["/api/engines/codex/readiness", "/api/engines/gemini/readiness"]);

    // Manual Recheck still requests a fresh probe.
    await user.click(screen.getByRole("button", { name: "Recheck Codex" }));
    await waitFor(() => expect(calls).toContain("/api/engines/codex/readiness?refresh=true"));

    await user.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByRole("button", { name: "Recheck Codex" })).toBeNull();

    // Without usable models, warning cards expand immediately without needing a click.
    rerender(<ModelReadinessSection engines={list} hasUsableModels={false} sectionRef={createRef<HTMLElement>()} />);
    expect(await screen.findByRole("button", { name: "Recheck Codex" })).toBeVisible();
  });
});
