import { beforeEach, describe, expect, it } from "vitest";
import { createMockApi, type MockApi } from "../api.ts";
import { MONITORING_BLOCK_DIGEST } from "./monitoring.ts";

let api: MockApi;
beforeEach(() => {
  api = createMockApi({ stepMs: 0 });
});

describe("Round-16 monitoring sample in the mock log", () => {
  it("appends a schema-1 crew.monitoring delivery/clear record and its context.injection monitoring source on t-done", () => {
    for (const scenario of ["crew", "crew-goals"] as const) {
      api.reset(scenario);
      const events = api.events("t-done", 0);
      const injection = [...events].reverse().find((wire) => wire.event.type === "CUSTOM" && wire.event.name === "context.injection");
      const record = [...events].reverse().find((wire) => wire.event.type === "CUSTOM" && wire.event.name === "crew.monitoring");
      expect(record, scenario).toBeDefined();
      const body = (record!.event as { value: Record<string, unknown> }).value;
      expect(body).toMatchObject({ schema: 1, block_digest: MONITORING_BLOCK_DIGEST, count: 1, cleared_count: 1, active_count: 0, no_side_effects: true });
      const delivered = body.delivered as Array<Record<string, unknown>>;
      const cleared = body.cleared as Array<Record<string, unknown>>;
      expect(delivered).toHaveLength(1);
      expect(delivered[0]).toMatchObject({ code: "stuck_quiet", tone: "warning", task_id: "resume-report", bot_id: "build" });
      expect(String(delivered[0]!.title)).toContain("Quiet worker · Builder");
      expect(cleared[0]).toMatchObject({ code: "verification_unknown" });
      expect(String(cleared[0]!.title)).toContain("Completed · Verification unknown");
      expect(String(body.note)).toContain("Nothing was cancelled, stopped, restarted or retried");

      const injected = (injection!.event as unknown as { value: { sources: Array<Record<string, unknown>>; monitoring: Record<string, unknown> } }).value;
      const source = injected.sources.find((row) => row.kind === "monitoring")!;
      expect(source).toMatchObject({ name: "chief_monitoring_notices", origin: "orbyn", version: MONITORING_BLOCK_DIGEST, count: 1, evidence: "included_by_orbyn", included: true });
      expect(injected.monitoring).toMatchObject({ schema: 1, count: 1, no_side_effects: true });
      expect(events.indexOf(record!)).toBeGreaterThan(events.indexOf(injection!));
    }
  });

  it("keeps the sample off other threads and scenarios", () => {
    api.reset("crew-goals");
    expect(api.events("t-approval", 0).some((wire) => wire.event.type === "CUSTOM" && wire.event.name === "crew.monitoring")).toBe(false);
    api.reset("default");
    expect(api.events("t-done", 0).some((wire) => wire.event.type === "CUSTOM" && wire.event.name === "crew.monitoring")).toBe(false);
    api.reset("crew-invoice");
    expect(api.events("t-done", 0).some((wire) => wire.event.type === "CUSTOM" && wire.event.name === "crew.monitoring")).toBe(false);
  });
});
