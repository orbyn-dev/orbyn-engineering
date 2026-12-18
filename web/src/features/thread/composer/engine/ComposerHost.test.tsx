import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api } from "../../../../api/client";
import type { EngineModels, EngineStatus, Run, Thread } from "../../../../api/types";
import { useModelStore } from "../../../../product/state/modelStore";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { setViewportWidth } from "../../../../test-support";
import { createEngineHostMock } from "../../../../../mock/engineHost";
import { setEngineHostApi, type HostRow } from "../../../enginehost";
import { Composer } from "../Composer";

class NarrowResizeObserver {
  constructor(private readonly cb: ResizeObserverCallback) {}
  observe(target: Element) {
    this.cb([{ target, contentRect: { width: 420 } } as ResizeObserverEntry], this as unknown as ResizeObserver);
  }
  unobserve() {}
  disconnect() {}
}

const engineOf = (id: string, name: string) => ({ id, name, installed: true, capabilities: { managed: true, permission_modes: ["supervised"], approvals: true, skill_delivery: [] } }) as unknown as EngineStatus;
const threadOf = (engine: string): Thread => ({ id: "t1", project_id: "p", title: "Thread", engine, model: "m", cwd: "/r", worktree: null, skill_profile: null,
  scratch: false, active_run: null, last_run_state: null, created_at: "", updated_at: "", lifecycle: { permission_mode: "supervised" } }) as unknown as Thread;
const catalog = (engine: string): EngineModels => ({ favorites: [], engine, source: "engine", checked_at: "fixture", error: null, fallback: false,
  models: [{ id: "m", label: "Model", description: null, is_default: true, custom: false, options: [] }], options: [], agents: [], output_styles: [] });
const stuck = (id: string, patch: Partial<HostRow> = {}): HostRow => ({ id, name: id, state: "cant_start", stops_in_window: 5, can_retry: true,
  last_error: { kind: "host", message: "the engine host closed its output", causes: [] }, ...patch });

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

it("adds nothing while the service reports no engine host", () => {
  setup("claude", "Claude Code");
  expect(screen.queryByText(/can’t start|can’t send/)).toBeNull();
  expect(screen.getByRole("button", { name: "Send" })).toBeEnabled();
});

it("for Claude under the SDK path, the line gives the service's sentence with Use Claude (CLI) and Try again, and Send still works", async () => {
  const start = vi.spyOn(api, "startRun").mockResolvedValue({ id: "r1" } as Run);
  const reason = "The engine host is unavailable after repeated failures: the engine host closed its output";
  setEngineHostApi(createEngineHostMock({ hosts: [stuck("claude", { has_driver: true, detail: reason })] }));
  setup("claude", "Claude Code");
  expect(await screen.findByText(reason)).toBeVisible();
  expect(screen.getByRole("alert")).not.toHaveClass("info");
  expect(screen.getByRole("button", { name: "Use Claude (CLI)" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Try again" })).toBeVisible();
  expect(screen.queryByText(/no other way to run here/)).toBeNull();
  expect(screen.queryByRole("button", { name: "Restart engine host" })).toBeNull();
  expect(screen.getByRole("button", { name: "Send" })).toBeEnabled();
  await userEvent.click(screen.getByRole("button", { name: "Send" }));
  await waitFor(() => expect(start).toHaveBeenCalledTimes(1));
});

it("with a wrapped driver, Send is still off, the message stays and the line offers Restart engine host", async () => {
  const start = vi.spyOn(api, "startRun").mockResolvedValue({ id: "r1" } as Run);
  const mock = createEngineHostMock({ delayMs: 20, hosts: [stuck("cursor", { has_driver: true })] });
  setEngineHostApi(mock);
  setup("cursor", "Cursor");
  expect(await screen.findByText("Cursor can’t send: its engine host is unavailable and Cursor has no other way to run here. Last error: the engine host closed its output.")).toBeVisible();
  expect(screen.getByRole("alert")).toHaveAttribute("data-send", "off");
  expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
  expect(screen.getByRole("textbox")).toHaveValue("Run the tests.");
  await userEvent.dblClick(screen.getByRole("button", { name: "Restart engine host" }));
  await waitFor(() => expect(mock.writes).toEqual(["retry:cursor"]));
  expect(start).not.toHaveBeenCalled();
});

it("for Claude under the SDK path, a restarting host says so with Use Claude (CLI) and no Try again", async () => {
  setEngineHostApi(createEngineHostMock({ hosts: [{ id: "claude", name: "Claude Code", state: "restarting", can_retry: false,
    detail: "The engine host stopped and is restarting." }] }));
  setup("claude", "Claude Code");
  expect(await screen.findByText("The engine host stopped and is restarting.")).toBeVisible();
  expect(screen.getByRole("alert")).toHaveClass("eh-line", "info");
  expect(screen.getByRole("button", { name: "Use Claude (CLI)" })).toBeVisible();
  expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
  expect(screen.getByRole("button", { name: "Send" })).toBeEnabled();
});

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

it("enginehost-thread-send-disabled-narrow: wraps long reason text at 800 px with Restart engine host enabled and Send disabled", async () => {
  setViewportWidth(800);
  vi.stubGlobal("ResizeObserver", NarrowResizeObserver);
  const posts: string[] = [];
  const longCrash = "the engine host closed its output unexpectedly while reading the startup handshake from the worker process";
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
        last_crash: { at: "2026-11-21T09:41:00Z", error_kind: "closed_output", message: longCrash, stderr_tail: "" },
      }]), { status: 200, headers: { "content-type": "application/json" } });
    }
    return new Response("{}", { status: 404, headers: { "content-type": "application/json" } });
  }));
  useModelStore.setState({ byEngine: { acp: catalog("acp") }, loading: {}, errors: {} });
  const { container } = setup("acp", "ACP");

  expect(container.querySelector(".composer-controls[data-folded]")).not.toBeNull();
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveClass("eh-line");
  expect(alert).toHaveAttribute("data-send", "off");
  expect(alert).toHaveTextContent(longCrash);
  expect(alert.scrollWidth).toBeLessThanOrEqual(alert.clientWidth);

  const restart = within(alert).getByRole("button", { name: "Restart engine host" });
  expect(restart).toBeEnabled();
  expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
  expect(screen.getByRole("textbox")).toHaveValue("Run the tests.");

  await userEvent.click(restart);
  await waitFor(() => expect(posts).toEqual(["/api/engine-host/acp/restart"]));
});

it("enginehost-thread-send-disabled-narrow: keeps Claude multiple host actions inside .eh-line-actions in a narrow composer", async () => {
  setViewportWidth(800);
  vi.stubGlobal("ResizeObserver", NarrowResizeObserver);
  const reason = "The engine host is unavailable after repeated failures: the engine host closed its output";
  setEngineHostApi(createEngineHostMock({ hosts: [stuck("claude", { has_driver: true, detail: reason })] }));
  setup("claude", "Claude Code");

  const alert = await screen.findByRole("alert");
  expect(alert).toHaveClass("eh-line");
  expect(alert).toHaveAttribute("data-send", "on");
  const actions = alert.querySelector(".eh-line-actions") as HTMLElement | null;
  expect(actions).not.toBeNull();
  expect(within(actions!).getByRole("button", { name: "Use Claude (CLI)" })).toBeEnabled();
  expect(within(actions!).getByRole("button", { name: "Try again" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "Send" })).toBeEnabled();
});
