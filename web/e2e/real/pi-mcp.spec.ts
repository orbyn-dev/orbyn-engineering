import { expect, test } from "@playwright/test";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { startProject, type Service } from "./service";

/**
 * Orbyn's tools reach a real Pi (I25). The service starts the real engine host with the Pi family, the host starts a real
 * `pi --mode rpc` with Orbyn's own extension, and a small local model (Ollama, no hosted provider, no sign-in) calls an Orbyn
 * MCP tool that the service answers. The tracked engine host source is required. Only a missing Pi program or unavailable
 * local model skips this run.
 *
 * Set ORBYN_E2E_PI to the `pi` program (default: the throwaway install in ~/.cache/orbyn-installs/pi2) and
 * ORBYN_E2E_PI_MODEL to an Ollama model id (default qwen3:0.6b).
 */

const REPO = resolve(import.meta.dirname, "../../..");
const PI = process.env.ORBYN_E2E_PI ?? join(homedir(), ".cache/orbyn-installs/pi2/node_modules/.bin/pi");
const MODEL = process.env.ORBYN_E2E_PI_MODEL ?? "qwen3:0.6b";
const HOST_MAIN = join(REPO, "engine-host/src/main.mjs");

const ollamaHas = async (): Promise<boolean> => {
  try {
    const answer = await fetch("http://127.0.0.1:11434/api/tags", { signal: AbortSignal.timeout(3000) });
    const tags = (await answer.json()) as { models?: { name: string }[] };
    return (tags.models ?? []).some((model) => model.name === MODEL);
  } catch {
    return false;
  }
};

let dir: string | undefined;
let service: Service | undefined;

test.afterAll(async () => {
  try {
    await service?.stop();
  } finally {
    if (dir) rmSync(dir, { recursive: true, force: true, maxRetries: 3 });
  }
});

test("a real Pi calls an Orbyn MCP tool through Orbyn's own extension", async () => {
  test.setTimeout(180_000);
  expect(existsSync(HOST_MAIN), "Missing tracked engine-host/src/main.mjs").toBe(true);
  if (!existsSync(PI) || !(await ollamaHas())) {
    test.info().annotations.push({ type: "needs-pi", description: `Skipped: needs a pi program (${PI}) and the Ollama model ${MODEL}` });
    test.skip(true, "no pi program or Ollama model");
  }
  dir = mkdtempSync(join(tmpdir(), "orbyn-pi-e2e-"));
  const agent = join(dir, "pi-agent");
  mkdirSync(agent, { recursive: true });
  writeFileSync(
    join(agent, "models.json"),
    JSON.stringify({
      providers: { ollama: { baseUrl: "http://127.0.0.1:11434/v1", api: "openai-completions", apiKey: "ollama", models: [{ id: MODEL, name: MODEL, contextWindow: 32768, maxTokens: 4096 }] } },
    }),
  );
  // The real host, from this checkout's source, started the way the service starts the built one.
  const host = join(dir, "orbyn-engine-host");
  writeFileSync(host, `#!/bin/sh\nexec "${process.execPath}" "${HOST_MAIN}" "$@"\n`);
  chmodSync(host, 0o755);
  const bin = join(dir, "bin");
  mkdirSync(bin);
  writeFileSync(join(bin, "pi"), `#!/bin/sh\nexec "${PI}" "$@"\n`);
  chmodSync(join(bin, "pi"), 0o755);

  const { service: started, projectId } = await startProject({
    discoverKnownEngines: true,
    engineHost: { program: host },
    path: [bin, dirname(process.execPath)],
    env: { ORBYN_ENGINE_HOST_PI: "1", PI_CODING_AGENT_DIR: agent },
  });
  service = started;
  const thread = await service.api<{ id: string }>("POST", "/api/threads", { project_id: projectId, engine: "pi", title: "Pi tools", model: `ollama/${MODEL}` });
  await service.api("PATCH", `/api/threads/${thread.id}`, { permission_mode: "no_approvals" });
  // Pi never asks: the one-time notice is accepted for this throwaway project, as the person would in the composer.
  await service.api("POST", `/api/projects/${projectId}/engines/pi/notice/acknowledge`, {});
  await service.api("POST", `/api/threads/${thread.id}/runs`, { prompt: "Call the orbyn_queue_list tool now and tell me what it returned." });
  const frames = await service.events(thread.id, (frame) => ["RUN_FINISHED", "RUN_ERROR"].includes(frame.event.type), 150_000);

  const events = frames.map((frame) => frame.event);
  const starts = events.filter((event) => event.type === "TOOL_CALL_START");
  const results = events.filter((event) => event.type === "TOOL_CALL_RESULT");
  expect(events.at(-1)?.type, JSON.stringify(events.at(-1))).toBe("RUN_FINISHED");
  expect(starts.map((event) => (event as { toolCallName: string }).toolCallName)).toContain("orbyn_queue_list");
  // The service answered the call: its own text came back, not an error from the extension.
  expect(results.length).toBeGreaterThan(0);
  expect(JSON.stringify(results)).not.toMatch(/Orbyn answered|refused|unknown_token/);
  // No frame the service stored carries the run's token.
  expect(JSON.stringify(frames)).not.toMatch(/\/mcp\/[A-Za-z0-9_-]{16,}/);
});
