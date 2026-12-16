import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useEngineReadiness } from "./readiness";

function Probe({ engine }: { engine: string }) {
  const { readiness, refresh } = useEngineReadiness(engine);
  return (
    <>
      <output data-testid="record">{readiness?.probed_at ?? "none"}</output>
      <button type="button" onClick={refresh}>refresh</button>
    </>
  );
}

function record(at: string) {
  return {
    engine: "codex",
    key: `codex@local:external:-::-:g0`,
    runtime: { source: "external" },
    host: "local",
    generation: 0,
    probed_at: at,
    stages: ["runtime_installed", "runtime_reachable", "authenticated", "model_available", "session_startable"].map((step) => ({ step, status: "ready" })),
    role_capabilities: { follow_up: true, steer: true, stop: true, resume: true, skills: true },
    actions: [],
    evidence: "live",
  };
}

describe("useEngineReadiness", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("shares one in-flight read, joins a shared refresh, and follows a newer read after an older answer is superseded", async () => {
    const pending: Array<(value: Response) => void> = [];
    const calls: string[] = [];
    vi.stubGlobal("fetch", vi.fn((input: RequestInfo | URL) => {
      calls.push(String(input));
      return new Promise<Response>((resolve) => pending.push(resolve));
    }));
    render(<Probe engine="codex" />);
    await act(async () => undefined);
    expect(calls).toEqual(["/api/engines/codex/readiness"]);
    // A second consumer of the same engine joins the read already in flight.
    render(<Probe engine="codex" />);
    await act(async () => undefined);
    expect(calls).toEqual(["/api/engines/codex/readiness"]);
    await act(async () => {
      pending.shift()?.(new Response(JSON.stringify(record("first")), { status: 200, headers: { "content-type": "application/json" } }));
    });
    expect((await screen.findAllByTestId("record")).every((node) => node.textContent === "first")).toBe(true);
    // Both consumers asking for a refresh together share one refresh probe and both settle on its answer.
    fireEvent.click(screen.getAllByRole("button", { name: "refresh" })[0]!);
    fireEvent.click(screen.getAllByRole("button", { name: "refresh" })[1]!);
    await act(async () => undefined);
    expect(calls.slice(1)).toEqual(["/api/engines/codex/readiness?refresh=true"]);
    const shared = pending.shift();
    await act(async () => {
      shared?.(new Response(JSON.stringify(record("latest")), { status: 200, headers: { "content-type": "application/json" } }));
    });
    await waitFor(() => expect(screen.getAllByTestId("record").every((node) => node.textContent === "latest")).toBe(true));

    // A mount read already in flight when a refresh starts is superseded: its late answer cannot replace the fresh one,
    // and the consumer that started it follows the refresh instead of staying on the older record.
    render(<Probe engine="codex" />);
    await act(async () => undefined);
    expect(calls.at(-1)).toBe("/api/engines/codex/readiness");
    fireEvent.click(screen.getAllByRole("button", { name: "refresh" })[0]!);
    await act(async () => undefined);
    expect(calls.slice(-2)).toEqual(["/api/engines/codex/readiness", "/api/engines/codex/readiness?refresh=true"]);
    const stale = pending.shift();
    const fresh = pending.shift();
    await act(async () => {
      fresh?.(new Response(JSON.stringify(record("fresh")), { status: 200, headers: { "content-type": "application/json" } }));
    });
    await waitFor(() => expect(screen.getAllByTestId("record")[0]?.textContent).toBe("fresh"));
    // The third consumer's mount read answers late; it is dropped and the consumer follows the fresh refresh instead.
    await act(async () => {
      stale?.(new Response(JSON.stringify(record("stale")), { status: 200, headers: { "content-type": "application/json" } }));
    });
    await waitFor(() => expect(screen.getAllByTestId("record")[2]?.textContent).toBe("fresh"));
    expect(screen.getAllByTestId("record")[0]?.textContent).toBe("fresh");
    expect(screen.getAllByTestId("record")[1]?.textContent).toBe("latest");
  });
});
