import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { refreshEngineReadiness, resetEngineReadiness404Cache, useEngineReadiness } from "./readiness";

function Probe({ engine }: { engine: string }) {
  const { readiness, error, refresh } = useEngineReadiness(engine);
  return (
    <>
      <output data-testid="record">{readiness?.probed_at ?? "none"}</output>
      <output data-testid="error">{error ?? "none"}</output>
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

const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });

const records = () => screen.getAllByTestId("record").map((node) => node.textContent);
const errors = () => screen.getAllByTestId("error").map((node) => node.textContent);
const refreshButtons = () => screen.getAllByRole("button", { name: "refresh" });

describe("useEngineReadiness", () => {
  afterEach(() => {
    resetEngineReadiness404Cache();
    vi.unstubAllGlobals();
  });

  it("shares one read and one refresh asked together, and propagates a single consumer's refresh to every mounted consumer", async () => {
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
      pending.shift()?.(json(record("first")));
    });
    await waitFor(() => expect(records()).toEqual(["first", "first"]));

    // Consumers asking together share one refresh probe.
    fireEvent.click(refreshButtons()[0]!);
    fireEvent.click(refreshButtons()[1]!);
    await act(async () => undefined);
    expect(calls.slice(1)).toEqual(["/api/engines/codex/readiness?refresh=true"]);
    await act(async () => {
      pending.shift()?.(json(record("shared")));
    });
    await waitFor(() => expect(records()).toEqual(["shared", "shared"]));

    // Only the first consumer asks for a refresh; the second mounted consumer still sees the fresh shared answer.
    fireEvent.click(refreshButtons()[0]!);
    await act(async () => undefined);
    expect(calls.slice(-1)).toEqual(["/api/engines/codex/readiness?refresh=true"]);
    await act(async () => {
      pending.shift()?.(json(record("propagated")));
    });
    await waitFor(() => expect(records()).toEqual(["propagated", "propagated"]));
    expect(errors()).toEqual(["none", "none"]);
  });

  it("a manual refresh always starts a fresh probe: it supersedes a read already in flight and drops the late answer", async () => {
    const pending: Array<(value: Response) => void> = [];
    const calls: string[] = [];
    vi.stubGlobal("fetch", vi.fn((input: RequestInfo | URL) => {
      calls.push(String(input));
      return new Promise<Response>((resolve) => pending.push(resolve));
    }));
    render(<Probe engine="codex" />);
    render(<Probe engine="codex" />);
    await act(async () => undefined);
    await act(async () => { pending.shift()?.(json(record("first"))); });
    await waitFor(() => expect(records()).toEqual(["first", "first"]));

    // A mount read is in flight; a manual refresh starts a newer probe instead of joining it.
    render(<Probe engine="codex" />);
    await act(async () => undefined);
    expect(calls.at(-1)).toBe("/api/engines/codex/readiness");
    fireEvent.click(refreshButtons()[0]!);
    await act(async () => undefined);
    expect(calls.slice(-2)).toEqual(["/api/engines/codex/readiness", "/api/engines/codex/readiness?refresh=true"]);
    const mountRead = pending.shift();
    const fresh = pending.shift();
    await act(async () => { fresh?.(json(record("fresh"))); });
    await waitFor(() => expect(records()).toEqual(["fresh", "fresh", "fresh"]));
    // The superseded read answers late: it is dropped and every consumer stays on the fresh answer.
    await act(async () => { mountRead?.(json(record("stale"))); });
    expect(records()).toEqual(["fresh", "fresh", "fresh"]);

    // A manual refresh while an older refresh is still in flight supersedes it too.
    await act(async () => undefined);
    fireEvent.click(refreshButtons()[0]!);
    await act(async () => undefined);
    const olderProbe = pending.shift();
    await act(async () => undefined);
    fireEvent.click(refreshButtons()[0]!);
    await act(async () => undefined);
    expect(calls.slice(-2)).toEqual(["/api/engines/codex/readiness?refresh=true", "/api/engines/codex/readiness?refresh=true"]);
    const newerProbe = pending.shift();
    await act(async () => { olderProbe?.(json(record("older"))); });
    await act(async () => { newerProbe?.(json(record("newer"))); });
    await waitFor(() => expect(records()).toEqual(["newer", "newer", "newer"]));

    // The setup card's manual Recheck uses the same fresh-probe rule even when a refresh started earlier.
    await act(async () => undefined);
    fireEvent.click(refreshButtons()[1]!);
    await act(async () => undefined);
    const preCardProbe = pending.shift();
    let probe!: ReturnType<typeof refreshEngineReadiness>;
    await act(async () => { probe = refreshEngineReadiness("codex"); });
    expect(calls.at(-1)).toBe("/api/engines/codex/readiness?refresh=true");
    const cardProbe = pending.shift();
    await act(async () => { cardProbe?.(json(record("card-fresh"))); });
    await expect(probe).resolves.toMatchObject({ probed_at: "card-fresh" });
    await act(async () => { preCardProbe?.(json(record("pre-card-stale"))); });
    await waitFor(() => expect(records()).toEqual(["card-fresh", "card-fresh", "card-fresh"]));
  });

  it("a failed refresh sets one shared error, keeps the last record, and a successful retry clears it for every consumer", async () => {
    const pending: Array<{ resolve: (value: Response) => void; reject: (cause: unknown) => void }> = [];
    const calls: string[] = [];
    vi.stubGlobal("fetch", vi.fn((input: RequestInfo | URL) => {
      calls.push(String(input));
      return new Promise<Response>((resolve, reject) => pending.push({ resolve, reject }));
    }));
    render(<Probe engine="codex" />);
    render(<Probe engine="codex" />);
    await act(async () => undefined);
    await act(async () => { pending.shift()?.resolve(json(record("first"))); });
    await waitFor(() => expect(records()).toEqual(["first", "first"]));

    fireEvent.click(refreshButtons()[0]!);
    await act(async () => undefined);
    await act(async () => { pending.shift()?.reject(new Error("The engine did not answer.")); });
    await waitFor(() => expect(errors().every((entry) => entry !== "none")).toBe(true));
    expect(errors()[0]).toBe(errors()[1]);
    // The last known record stays visible with the error.
    expect(records()).toEqual(["first", "first"]);

    fireEvent.click(refreshButtons()[1]!);
    await act(async () => undefined);
    await act(async () => { pending.shift()?.resolve(json(record("recovered"))); });
    await waitFor(() => expect(records()).toEqual(["recovered", "recovered"]));
    expect(errors()).toEqual(["none", "none"]);
    expect(calls).toEqual([
      "/api/engines/codex/readiness",
      "/api/engines/codex/readiness?refresh=true",
      "/api/engines/codex/readiness?refresh=true",
    ]);
  });

  it("memoizes a 404 readiness endpoint per engine so remounting does not repeat 404 requests", async () => {
    resetEngineReadiness404Cache();
    const calls: string[] = [];
    vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL) => {
      calls.push(String(input));
      return json({ error: { code: "not_found", message: "Not found" } }, 404);
    }));
    const first = render(<Probe engine="gemini" />);
    await waitFor(() => expect(calls).toEqual(["/api/engines/gemini/readiness"]));
    first.unmount();

    const second = render(<Probe engine="gemini" />);
    await act(async () => undefined);
    expect(calls).toEqual(["/api/engines/gemini/readiness"]);
    second.unmount();
  });
});
