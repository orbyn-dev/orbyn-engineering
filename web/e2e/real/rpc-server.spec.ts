import { expect, test } from "@playwright/test";
import { readFileSync } from "node:fs";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { startProject, type Service } from "./service";
import { serviceStatus, serviceToken } from "./service/helpers";

/**
 * R8 Server core and R10 Diagnostics/usage, through the real service routes: info, settings, an
 * engine refresh, the keybinding write, the storage-cleanup report/run/preview, the diagnostics
 * pages (processes, host, process history, telemetry, trace), the triage playbook, the updates
 * read, usage and its refresh, forge discovery and the text-generator read. R17's getSettings and
 * listTextGeneratorModels are the same two routes.
 */
test.describe.configure({ mode: "serial" });

let service: Service;
let projectId = "";

interface CleanupReport { dry_run: boolean; ran_at: string; entries: unknown[] }
interface Diagnostics { processes: unknown[]; database?: unknown }

const rawStatus = (method: string, path: string) => serviceStatus(service, method, path);

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ fakeEngines: true, forge: true }));
});
test.afterAll(() => service.stop());

test("the server core routes answer: info, settings, engine refresh, keybindings and storage cleanup", async () => {
  const info = await service.api<{ version: string; remote?: unknown }>("GET", "/api/info");
  expect(typeof info.version).toBe("string");
  expect(info.version).not.toBe("");
  expect(typeof (await service.api<unknown>("GET", "/api/settings"))).toBe("object");
  const engines = await service.api<unknown[]>("POST", "/api/engines/refresh");
  expect(Array.isArray(engines)).toBe(true);

  interface BindingRule { key: string; command: string }
  const bindings = await service.api<{ path: string; rules: BindingRule[] }>("GET", "/api/keybindings");
  expect(Array.isArray(bindings.rules)).toBe(true);
  expect(bindings.rules.length).toBeGreaterThan(0);
  const rule = bindings.rules[0]!;
  const saved = await service.api<{ rules: BindingRule[] }>("POST", "/api/keybindings", { key: rule.key, command: rule.command, remove: true });
  // A removal rule is written and the view no longer lists that key for that command.
  expect(saved.rules.some((entry) => entry.key === rule.key && entry.command === rule.command)).toBe(false);
  expect(readFileSync(bindings.path, "utf8")).toContain(rule.command);
  const reread = await service.api<{ rules: BindingRule[] }>("GET", "/api/keybindings");
  expect(reread.rules.some((entry) => entry.key === rule.key && entry.command === rule.command)).toBe(false);

  // No run yet: the kept report is absent (null), and the preview is the dry run.
  const report = await service.api<CleanupReport | null>("GET", "/api/storage/cleanup");
  expect(report === null || Array.isArray(report.entries)).toBe(true);
  const preview = await service.api<{ groups: unknown[]; count: number; entries: unknown[] }>("GET", "/api/storage/cleanup/preview");
  expect(Array.isArray(preview.groups)).toBe(true);
  expect(typeof preview.count).toBe("number");
  expect(Array.isArray(preview.entries)).toBe(true);
  // dry_run=true is the safe run-now form: the report names what a real run would remove.
  const ran = await service.api<CleanupReport>("POST", "/api/storage/cleanup?dry_run=true");
  expect(ran.dry_run).toBe(true);
  expect(Array.isArray(ran.entries)).toBe(true);
});

test("the diagnostics, triage and update reads answer", async () => {
  const diagnostics = await service.api<Diagnostics>("GET", "/api/diagnostics");
  expect(Array.isArray(diagnostics.processes)).toBe(true);
  expect(typeof (await service.api<unknown>("GET", "/api/diagnostics/host"))).toBe("object");
  expect(typeof (await service.api<unknown>("GET", "/api/diagnostics/processes/history"))).toBe("object");
  expect(typeof (await service.api<unknown>("GET", "/api/diagnostics/telemetry"))).toBe("object");
  expect(typeof (await service.api<unknown>("GET", "/api/diagnostics/trace?since_minutes=60"))).toBe("object");
  expect(typeof (await service.api<unknown>("GET", "/api/triage/playbook"))).toBe("object");
  expect(await service.api<unknown>("GET", "/api/updates")).not.toBeUndefined();
  // A process that is not this service tree's child is a not_found, not a kill.
  expect(await rawStatus("POST", "/api/diagnostics/processes/999999/stop")).toBe(404);
});

test("usage, forge discovery and the text-generator read answer", async () => {
  expect(typeof (await service.api<unknown>("GET", "/api/usage"))).toBe("object");
  expect(typeof (await service.api<unknown>("POST", "/api/usage/refresh"))).toBe("object");
  expect(typeof (await service.api<unknown>("GET", "/api/limits"))).toBe("object");
  const forges = await service.api<{ id: string; signed_in: boolean }[]>("GET", "/api/forges");
  expect(forges.some((forge) => forge.id === "github" && forge.signed_in)).toBe(true);
  expect(typeof (await service.api<unknown>("GET", "/api/text-generators"))).toBe("object");
  expect(typeof (await service.api<unknown>("GET", `/api/text-generators?project=${encodeURIComponent(projectId)}`))).toBe("object");
});

interface ServiceProcess { pid: number; parent: number | null; name: string; memory_bytes: number; running_seconds: number; started: number }
interface DiagnosticsFull extends Diagnostics { pid: number; version: string; processes: ServiceProcess[]; history: unknown[]; events: unknown[] }

test("the host, history, telemetry, trace and triage answers carry their literal fields", async () => {
  const info = await service.api<{ version: string }>("GET", "/api/info");
  const diagnostics = await service.api<DiagnosticsFull>("GET", "/api/diagnostics");
  expect(diagnostics.version).toBe(info.version);
  // The service tree starts at the service itself.
  const self = diagnostics.processes.find((process) => process.pid === diagnostics.pid);
  expect(self).toBeDefined();
  expect(self!.memory_bytes).toBeGreaterThan(0);
  expect(Array.isArray(diagnostics.history)).toBe(true);
  expect(Array.isArray(diagnostics.events)).toBe(true);

  const host = await service.api<Record<string, number | null>>("GET", "/api/diagnostics/host");
  expect(host.total_memory_bytes).toBeGreaterThan(0);
  expect(host.used_memory_bytes).toBeLessThanOrEqual(host.total_memory_bytes!);
  expect(host.cpu_count).toBeGreaterThan(0);
  expect(host.uptime_seconds).toBeGreaterThan(0);
  expect(typeof host.total_swap_bytes).toBe("number");
  expect(typeof host.available_memory_bytes).toBe("number");
  // Load averages exist off Windows.
  if (process.platform !== "win32") expect(typeof host.load_one).toBe("number");

  const history = await service.api<{ processes: { pid: number; name: string; samples: { at: string; memory_bytes: number }[] }[] }>("GET", "/api/diagnostics/processes/history");
  expect(Array.isArray(history.processes)).toBe(true);
  for (const series of history.processes) {
    expect(typeof series.pid).toBe("number");
    expect(typeof series.name).toBe("string");
    expect(Array.isArray(series.samples)).toBe(true);
  }

  // No collector was saved, so no exporter runs and nothing was sent.
  const telemetry = await service.api<{ active: boolean; attempts: unknown[] }>("GET", "/api/diagnostics/telemetry");
  expect(telemetry.active).toBe(false);
  expect(telemetry.attempts).toEqual([]);
  // retryResourceTelemetry with no collector saved sends nothing, says the exporter is not running, and
  // answers the same history as the read above (crates/orbynd/tests/telemetry_retry.rs, the no-collector case).
  const retried = await service.api<{ active: boolean; attempts: unknown[] }>("POST", "/api/diagnostics/telemetry/retry");
  expect(retried.active).toBe(false);
  expect(retried.attempts).toEqual([]);
  expect(retried).toEqual(telemetry);

  // Earlier requests in this file are the service's own timings.
  const trace = await service.api<{ span_count: number; skipped_lines: number; spans: { name: string; count: number; p50_ms: number; p90_ms: number; max_ms: number; failed: number; interrupted: number }[] }>(
    "GET", "/api/diagnostics/trace?since_minutes=60",
  );
  expect(trace.span_count).toBeGreaterThan(0);
  expect(trace.spans.length).toBeGreaterThan(0);
  expect(trace.spans.reduce((sum, span) => sum + span.count, 0)).toBe(trace.span_count);
  for (const span of trace.spans) {
    expect(span.name).not.toBe("");
    expect(span.p50_ms).toBeLessThanOrEqual(span.p90_ms);
    expect(span.p90_ms).toBeLessThanOrEqual(span.max_ms);
  }
  expect(await rawStatus("GET", "/api/diagnostics/trace?since_minutes=0")).toBe(400);
  const recent = await service.api<{ requests: { name: string; duration_ms: number; ended_at: string; outcome: string }[] }>("GET", "/api/diagnostics/trace?limit=5");
  expect(recent.requests.length).toBeGreaterThan(0);
  expect(recent.requests.length).toBeLessThanOrEqual(5);
  for (const request of recent.requests) expect(["succeeded", "failed", "interrupted"]).toContain(request.outcome);

  // prepareTriage is the service playbook for this build: no session is created.
  const playbook = await service.api<{ prompt: string; source_url: string; source_exact: boolean }>("GET", "/api/triage/playbook");
  expect(playbook.prompt).toContain(`Service version: ${info.version}`);
  expect(playbook.source_url.startsWith("https://")).toBe(true);
  expect(typeof playbook.source_exact).toBe("boolean");
});

test("checkOtlpEndpoint reports what a collector answered and refuses a bad address", async () => {
  const seen: { method?: string; type?: string; body: string }[] = [];
  const collector = createServer((request, response) => {
    let body = "";
    request.on("data", (chunk) => (body += chunk));
    request.on("end", () => {
      seen.push({ method: request.method, type: request.headers["content-type"], body });
      response.statusCode = request.url === "/refuse" ? 503 : 200;
      response.end("{}");
    });
  });
  await new Promise<void>((done) => collector.listen(0, "127.0.0.1", done));
  const base = `http://127.0.0.1:${(collector.address() as AddressInfo).port}`;
  try {
    const ok = await service.api<{ ok: boolean; status: number | null; message: string | null }>("POST", "/api/diagnostics/otlp", { url: `${base}/v1/traces` });
    expect(ok).toEqual({ ok: true, status: 200, message: null });
    expect(seen[0]).toEqual({ method: "POST", type: "application/json", body: "{}" });
    const refused = await service.api<{ ok: boolean; status: number | null }>("POST", "/api/diagnostics/otlp", { url: `${base}/refuse` });
    expect(refused.ok).toBe(false);
    expect(refused.status).toBe(503);
    const bad = await service.api<{ ok: boolean; status: number | null; message: string | null }>("POST", "/api/diagnostics/otlp", { url: "not a url" });
    expect(bad.ok).toBe(false);
    expect(bad.status).toBeNull();
    expect(bad.message).toContain("absolute http or https URL");
  } finally {
    await new Promise((done) => collector.close(done));
  }
});

test("signalProcess stops a process the service started, and it is gone from the service tree", async () => {
  test.skip(process.platform === "win32", "Stopping a terminal's shell by pid is checked on unix; Windows is not driven here.");
  const thread = await service.api<{ id: string }>("POST", "/api/threads", { project_id: projectId, engine: "claude", title: "Signal child" });
  const before = new Set((await service.api<DiagnosticsFull>("GET", "/api/diagnostics")).processes.map((process) => process.pid));
  // A terminal's shell is a process this service started: the service owns it, the test only names it.
  const terminal = await service.api<{ id: string; alive: boolean }>("POST", `/api/threads/${thread.id}/terminals`, {});
  expect(terminal.alive).toBe(true);
  let child: ServiceProcess | undefined;
  await expect.poll(async () => {
    const now = await service.api<DiagnosticsFull>("GET", "/api/diagnostics");
    child = now.processes.find((process) => !before.has(process.pid) && process.parent === now.pid);
    return child?.pid ?? 0;
  }, { timeout: 15_000 }).toBeGreaterThan(0);
  const pid = child!.pid;

  expect(await rawStatus("POST", `/api/diagnostics/processes/${pid}/stop`)).toBe(204);
  await expect.poll(async () => (await service.api<DiagnosticsFull>("GET", "/api/diagnostics")).processes.some((process) => process.pid === pid), { timeout: 15_000 }).toBe(false);
  // The pid really ended, not only left the list.
  await expect.poll(() => { try { process.kill(pid, 0); return true; } catch { return false; } }, { timeout: 15_000 }).toBe(false);
  // A second stop of the same pid is a not_found, not a kill of whatever reused it.
  expect(await rawStatus("POST", `/api/diagnostics/processes/${pid}/stop`)).toBe(404);
  // The service refuses to stop itself.
  const own = (await service.api<DiagnosticsFull>("GET", "/api/diagnostics")).pid;
  expect(await rawStatus("POST", `/api/diagnostics/processes/${own}/stop`)).toBe(400);
});

test("reclaimDatabaseSpace: repair rewrites the database, frees what deleted threads left and keeps the data readable", async () => {
  interface Storage { database: { bytes: number; reclaimable_bytes: number; repair_suggested: boolean } }
  const keep = await service.api<{ id: string }>("POST", "/api/threads", { project_id: projectId, engine: "claude", title: "Repair keeps me" });
  // Rows with long text, then deleted: the pages they held go to the database's free list.
  const filler = "x".repeat(400);
  const ids: string[] = [];
  for (let index = 0; index < 150; index += 1) {
    ids.push((await service.api<{ id: string }>("POST", "/api/threads", { project_id: projectId, engine: "claude", title: `Repair filler ${index} ${filler}` })).id);
  }
  for (const id of ids) expect(await rawStatus("DELETE", `/api/threads/${id}`)).toBeLessThan(300);

  const before = (await service.api<Storage>("GET", "/api/diagnostics")).database;
  expect(before.bytes).toBeGreaterThan(0);
  // Without free pages to give back, a route that answered 204 and did nothing would pass every check below.
  expect(before.reclaimable_bytes).toBeGreaterThan(0);
  expect(before.repair_suggested).toBe(false);
  // 204, no body: this is the same route `orbyn doctor --fix` calls.
  expect(await rawStatus("POST", "/api/diagnostics/repair")).toBe(204);
  const after = (await service.api<Storage>("GET", "/api/diagnostics")).database;
  expect(after.reclaimable_bytes).toBe(0);
  expect(after.bytes).toBeLessThanOrEqual(before.bytes);
  // The rewrite lost nothing the person had.
  const thread = await service.api<{ id: string; title: string }>("GET", `/api/threads/${keep.id}`);
  expect(thread.title).toBe("Repair keeps me");
});

test("reclaimDatabaseSpace (POST /api/diagnostics/repair) is refused while a run is active and runs after it ends", async () => {
  const thread = await service.api<{ id: string }>("POST", "/api/threads", { project_id: projectId, engine: "claude", title: "Repair held" });
  const run = await service.api<{ id: string }>("POST", `/api/threads/${thread.id}/runs`, { prompt: "[hang]" });
  await expect.poll(async () => (await service.api<{ active_run: { state: string } | null }>("GET", `/api/threads/${thread.id}`)).active_run?.state, { timeout: 30_000 }).toBe("running");
  expect((await service.api<{ active_runs: number }>("GET", "/api/diagnostics")).active_runs).toBeGreaterThan(0);
  const refused = await fetch(`${service.url}/api/diagnostics/repair`, { method: "POST", headers: { Authorization: `Bearer ${serviceToken(service)}`, "Content-Type": "application/json" }, body: "{}" });
  expect(refused.status).toBe(409);
  expect(await refused.json()).toMatchObject({ code: "runs_active" });

  await service.api("POST", `/api/runs/${run.id}/cancel`, {});
  await expect.poll(async () => (await service.api<{ active_runs: number }>("GET", "/api/diagnostics")).active_runs, { timeout: 30_000 }).toBe(0);
  expect(await rawStatus("POST", "/api/diagnostics/repair")).toBe(204);
});
