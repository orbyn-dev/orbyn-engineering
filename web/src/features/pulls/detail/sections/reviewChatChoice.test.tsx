import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { EngineStatus } from "../../../../api/types";
import { useConnection } from "../../../../product/state/connection";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { pullsIn } from "../../api";
import { fixCheckInThread } from "../fixCheckThread";
import { PullGuide } from "../PullGuide";
import { createPullsServer, type FakePullsServer, jsonResponse } from "../support/fakePullsServer";
import { createPullActions } from "./usePullActions";

let server: FakePullsServer;
const engines = ["codex", "claude"].map((id) => ({ id, installed: true, auth: "logged_in" } as EngineStatus));
const args = { projectId: "p", number: 7, engines, refreshAll: vi.fn(async () => {}), pushToast: vi.fn() };
const profile = "/api/crew/projects/p/profile";
const bot = { id: "chief", enabled: true, model: "sonnet", provider: "claude", effort: "high" };
const ready = { project_id: "p", state: "ready", default_thread_mode: "solo", roster: [bot] };

beforeEach(() => {
  vi.clearAllMocks();
  useConnection.setState({ crewPreview: true });
  server = createPullsServer().setPreference("disabled_engines", []);
  server.on("GET", profile, () => jsonResponse(ready));
});
afterEach(() => { useConnection.setState({ crewPreview: false }); });

it("opens one unsent fix draft with the configured solo Chief, not the first installed provider", async () => {
  await fixCheckInThread(args);
  expect(server.lastCall("POST", "/api/threads")?.body).toMatchObject({ engine: "claude", model: "sonnet", effort: "high" });
  expect(server.calls("POST", /./)).toHaveLength(1);
  expect(useUi.getState().drafts["t-created"]).toContain("#7");
});

it("chooses the current Chief when starting work from a review", async () => {
  const noop = () => {};
  await createPullActions({ ...args, api: pullsIn(undefined), page: true, reloadDetail: noop, reloadChecks: noop, reloadExtras: noop }).work();
  expect(server.lastCall("POST", /\/work$/)?.body).toEqual({ engine: "claude" });
});

it("keeps guide generation independent but sends a question about a stop to Chief", async () => {
  const guide = "/api/projects/p/pulls/7/guide";
  server.on("GET", guide, () => jsonResponse({ enabled: true, guide: { written_at: new Date().toISOString(), stops: [{ title: "Tests", summary: "", files: [], questions: [] }] } }));
  server.on("POST", guide, () => jsonResponse({ id: "guide" }));
  server.on("POST", guide + "/ask", () => jsonResponse({ thread: { id: "asked" }, draft: "Tests" }));
  useWorkspace.setState({ engines: { loading: false, error: null, data: engines }, refreshAll: args.refreshAll });
  render(<PullGuide projectId="p" number={7} />);
  await userEvent.click(await screen.findByRole("button", { name: "Rewrite guide" }));
  expect(server.lastCall("POST", guide)?.body).toEqual({ engine: "codex" });
  await userEvent.click(screen.getByRole("button", { name: "Ask about this stop: Tests" }));
  await waitFor(() => expect(server.lastCall("POST", guide + "/ask")?.body).toMatchObject({ engine: "claude" }));
});

it("never falls back for a disabled, stale, missing or cross-project Chief", async () => {
  server.setPreference("disabled_engines", ["claude"]);
  await fixCheckInThread(args);
  server.setPreference("disabled_engines", []);
  for (const change of [{ state: "stale" }, { roster: [] }, { project_id: "other" }]) {
    server.once("GET", profile, () => jsonResponse({ ...ready, ...change }));
    await fixCheckInThread(args);
  }
  expect(server.calls("POST", /./)).toHaveLength(0);
  expect(args.pushToast).toHaveBeenCalledTimes(4);
  expect(args.pushToast).toHaveBeenCalledWith(expect.stringContaining("Chief of Staff is unavailable"));
});

it("retains the standalone provider only for a confirmed unconfigured project", async () => {
  server.once("GET", profile, () => jsonResponse({ project_id: "p", state: "unconfigured" }));
  await fixCheckInThread(args);
  expect(server.lastCall("POST", "/api/threads")?.body).toMatchObject({ engine: "codex", model: null });
});
