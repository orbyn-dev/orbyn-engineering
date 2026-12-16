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

  it("shares one in-flight read and discards an older answer that lands after a newer one", async () => {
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
    // Two refreshes: the second answer lands first, the first refresh answers late and is dropped.
    fireEvent.click(screen.getAllByRole("button", { name: "refresh" })[0]!);
    await act(async () => undefined);
    fireEvent.click(screen.getAllByRole("button", { name: "refresh" })[0]!);
    await act(async () => undefined);
    expect(calls.slice(1)).toEqual([
      "/api/engines/codex/readiness?refresh=true",
      "/api/engines/codex/readiness?refresh=true",
    ]);
    const late = pending.shift();
    const latest = pending.shift();
    await act(async () => {
      latest?.(new Response(JSON.stringify(record("latest")), { status: 200, headers: { "content-type": "application/json" } }));
    });
    const refreshed = screen.getAllByTestId("record")[0];
    await waitFor(() => expect(refreshed?.textContent).toBe("latest"));
    // The older refresh answers late: it is discarded and cannot replace the newer record.
    await act(async () => {
      late?.(new Response(JSON.stringify(record("stale")), { status: 200, headers: { "content-type": "application/json" } }));
    });
    expect(refreshed?.textContent).toBe("latest");
  });
});
