import type { ArtifactInspection } from "../../../src/features/tools/inspect/inspectApi.ts";
import type { AutopilotDigestSchedule } from "../../../src/generated/AutopilotDigestSchedule.ts";
import type { EngineHostStatus } from "../../../src/generated/EngineHostStatus.ts";
import { err, type MockResponse } from "../types.ts";

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** Deterministic local-metadata mock for `POST /api/tools/inspect-artifact`. */
export function handleInspectArtifact(body: unknown): MockResponse {
  const rawPath = isRecord(body) && typeof body.path === "string" ? body.path.trim() : "";
  if (!rawPath) {
    return err(400, "invalid_input", "Enter a local file path to inspect.");
  }
  const parts = rawPath.split(/[/\\]+/).filter(Boolean);
  const basename = parts.at(-1) ?? rawPath;
  const lower = basename.toLowerCase();

  let format = "Mach-O";
  let architectures = ["arm64", "x86_64"];
  let signing: ArtifactInspection["signing"] = {
    status: "present_unverified",
    label: "Code signature present (not verified)",
    signer: "Developer ID Application: Orbyn Labs",
    source: "LC_CODE_SIGNATURE load command",
  };
  if (lower.endsWith(".exe") || lower.endsWith(".dll")) {
    format = "PE";
    architectures = ["x86_64"];
    signing = {
      status: "present_unverified",
      label: "Authenticode table present (not verified)",
      signer: "Orbyn Labs",
      source: "PE certificate table",
    };
  } else if (lower.endsWith(".zip") || lower.endsWith(".jar") || lower.endsWith(".whl")) {
    format = "ZIP";
    architectures = [];
    signing = {
      status: "not_found",
      label: "No embedded signature",
      signer: null,
      source: "ZIP central directory",
    };
  } else if (lower.endsWith(".so") || lower.endsWith(".elf")) {
    format = "ELF";
    architectures = ["x86_64"];
    signing = {
      status: "not_found",
      label: "No embedded signature",
      signer: null,
      source: "ELF section headers",
    };
  }

  const inspection: ArtifactInspection = {
    basename,
    size_bytes: 1_482_752,
    format,
    format_source: "Header magic bytes",
    architectures,
    signing,
    limits: {
      max_bytes: 128 * 1024 * 1024,
      read_cap_bytes: 2 * 1024 * 1024,
    },
    warnings: [],
  };
  return { status: 200, body: inspection };
}

/** Deterministic fallback for `GET/POST /api/crew/autopilot/digest/schedule` when Crew preview scenarios are off. */
export function createDigestScheduleMock() {
  let schedule: AutopilotDigestSchedule = { time: "17:00", utc_offset_minutes: null };

  return {
    reset() {
      schedule = { time: "17:00", utc_offset_minutes: null };
    },
    handle(method: string, path: string, body: unknown): MockResponse | null {
      if (method === "GET" && path === "/api/crew/autopilot/digest/schedule") {
        return { status: 200, body: { ...schedule } };
      }
      if (method === "POST" && path === "/api/crew/autopilot/digest/schedule/set") {
        const input = isRecord(body) ? body : {};
        const time = typeof input.time === "string" ? input.time.trim() : "";
        const offset = typeof input.utc_offset_minutes === "number" ? input.utc_offset_minutes : null;
        if (!/^\d{2}:\d{2}$/.test(time) || offset === null) {
          return err(400, "invalid_input", "A digest time is HH:MM and an offset in minutes east of UTC.");
        }
        schedule = { time, utc_offset_minutes: offset };
        return { status: 200, body: { ...schedule } };
      }
      return null;
    },
  };
}

function initialEngineHosts(): EngineHostStatus[] {
  return [
    {
      family: "claude",
      state: "not_started",
      host_version: "0.1.0",
      restart_count: 0,
      sdk: { name: "@anthropic-ai/claude-agent-sdk", version: "0.1.0" },
      pooled: true,
    },
    {
      family: "codex",
      state: "not_started",
      host_version: "0.1.0",
      restart_count: 0,
      sdk: { name: "@openai/codex-sdk", version: "0.1.0" },
      pooled: true,
    },
  ];
}

/** Deterministic mock for `GET /api/engine-host` and `POST /api/engine-host/:family/(stop|restart)`. */
export function createEngineHostMock() {
  let hosts: EngineHostStatus[] = initialEngineHosts();

  return {
    reset() {
      hosts = initialEngineHosts();
    },
    list(): EngineHostStatus[] {
      return structuredClone(hosts);
    },
    control(family: string, action: "stop" | "restart"): MockResponse {
      const idx = hosts.findIndex((entry) => entry.family === family);
      if (idx === -1) return err(404, "not_found", `Unknown engine host family "${family}".`);
      const prev = hosts[idx]!;
      const next: EngineHostStatus =
        action === "stop"
          ? { ...prev, state: "not_started" }
          : { ...prev, state: "running", restart_count: prev.restart_count + 1, since: "2026-12-24T09:00:00Z" };
      hosts = hosts.map((entry, at) => (at === idx ? next : entry));
      return { status: 200, body: structuredClone(next) };
    },
  };
}
