import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api } from "../../../../api/client";
import type { EngineModels, EngineStatus, Thread } from "../../../../api/types";
import { useModelStore } from "../../../../product/state/modelStore";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { setEngineHostApi } from "../../../enginehost";
import { Composer } from "../Composer";

const engineOf = (id: string, name: string) => ({ id, name, installed: true, capabilities: { managed: true, permission_modes: ["supervised"], approvals: true, skill_delivery: [] } }) as unknown as EngineStatus;
const threadOf = (engine: string): Thread => ({ id: "t1", project_id: "p", title: "Thread", engine, model: "m", cwd: "/r", worktree: null, skill_profile: null,
  scratch: false, active_run: null, last_run_state: null, created_at: "", updated_at: "", lifecycle: { permission_mode: "supervised" } }) as unknown as Thread;
const catalog = (engine: string): EngineModels => ({ favorites: [], engine, source: "engine", checked_at: "fixture", error: null, fallback: false,
  models: [{ id: "m", label: "Model", description: null, is_default: true, custom: false, options: [] }], options: [], agents: [], output_styles: [] });

beforeEach(() => {
  useUi.setState({ drafts: { t1: "Run the tests." } });
  useWorkspace.setState({ approvals: { data: [], error: null, loading: false } });
  useModelStore.setState({ byEngine: { claude: catalog("claude"), cursor: catalog("cursor") }, loading: {}, errors: {} });
  vi.spyOn(api, "queue").mockResolvedValue([]);
  vi.spyOn(api, "models").mockImplementation(async (id: string) => catalog(id));
});
afterEach(() => { setEngineHostApi(null); vi.unstubAllGlobals(); vi.restoreAllMocks(); });

const setup = (id: string, name: string) => {
  const engine = engineOf(id, name);
  useWorkspace.setState({ engines: { data: [engine], error: null, loading: false } });
  return render(<Composer thread={threadOf(id)} engine={engine} showContext />);
};

it("enginehost-thread-send-disabled: keeps Restart engine host on the thread composer banner and posts to /restart", async () => {
  const posts: string[] = [];
  vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => {
    if (url === "/api/engine-host/acp/restart" && (init?.method ?? "GET") === "POST") {
      posts.push(url);
      return new Response(JSON.stringify({ family: "acp", state: "starting", restart_count: 0 }), { status: 200, headers: { "content-type": "application/json" } });
    }
    if (url === "/api/engine-host" && (init?.method ?? "GET") === "GET") {
      return new Response(JSON.stringify([{
        family: "acp",
        state: "cant_start",
        restart_count: 5,
        stops_in_window: 5,
        last_crash: { at: "2026-11-21T09:41:00Z", error_kind: "closed_output", message: "the engine host closed its output", stderr_tail: "" },
      }]), { status: 200, headers: { "content-type": "application/json" } });
    }
    return new Response("{}", { status: 404, headers: { "content-type": "application/json" } });
  }));
  useModelStore.setState({ byEngine: { acp: catalog("acp") }, loading: {}, errors: {} });
  setup("acp", "ACP");
  const button = await screen.findByRole("button", { name: "Restart engine host" });
  expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
  expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
  await userEvent.click(button);
  await waitFor(() => expect(posts).toEqual(["/api/engine-host/acp/restart"]));
  vi.unstubAllGlobals();
});

it("enginehost-thread-send-disabled-narrow: declares wrapping .eh-line text and non-squishing buttons with tokens only", () => {
  const css = readFileSync(join(process.cwd(), "src/features/enginehost/enginehost.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
  expect(css).not.toMatch(/#[0-9a-f]{3,8}\b/i);
  expect(css).toMatch(/\.eh-line\s*\{[^}]*container-type:\s*inline-size;[^}]*display:\s*flex;[^}]*flex-wrap:\s*wrap;/s);
  expect(css).toMatch(/\.eh-line > svg\s*\{\s*flex:\s*none;/s);
  expect(css).toMatch(/\.eh-line > span\s*\{[^}]*flex:\s*1;[^}]*min-width:\s*0;[^}]*overflow-wrap:\s*anywhere;/s);
  expect(css).toMatch(/\.eh-line > button\s*\{[^}]*flex:\s*none;[^}]*white-space:\s*nowrap;/s);
  expect(css).toMatch(/\.eh-line-actions\s*\{[^}]*display:\s*flex;[^}]*flex:\s*none;[^}]*flex-wrap:\s*wrap;/s);
  expect(css).toMatch(/\.eh-line-actions > button\s*\{[^}]*flex:\s*none;[^}]*white-space:\s*nowrap;/s);
  expect(css).toMatch(/@container \(max-width: 359px\)\s*\{[\s\S]*\.eh-line > span\s*\{[^}]*flex:\s*1 1 calc\(100% - 26px\);[^}]*min-width:\s*0;/s);
});


it("offers no Claude SDK/CLI path line in the composer", () => {
  setup("claude", "Claude Code");
  expect(screen.queryByText(/Claude \(CLI\)|Claude \(SDK\)|Switch to Claude/)).toBeNull();
});
