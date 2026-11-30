import { render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { installMockFetch } from "../../../test-support";
import { wire } from "../../../wire.test-support";
import type { Project, TerminalInfo, Thread } from "../../../api/types";
import { MOCK_CREW } from "../../../../mock/flow";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { setBlocksApi, type CommandBlock } from "./blocks/blocksContract";
import { TerminalDrawerBody } from "./TerminalDrawerBody";

vi.mock("./TerminalPanel", () => ({ TerminalPanel: () => <div>Output</div> }));

let mock: MockApi;
const project = { id: "p-app", name: "Orbyn", path: "/work/orbyn", trusted: true, is_git: true, managed: false, scratch: false, created_at: "2026-11-22T00:00:00Z" } as Project;
const main: TerminalInfo = {
  id: "main", thread_id: "th", title: "Terminal", group: "main", direction: null, alive: false, exit_code: 1,
  clients: 1, script: null, created_at: new Date().toISOString(),
};
const failed: CommandBlock = {
  id: "b1", command: "npm test", started_at: new Date(Date.now() - 5000).toISOString(), ended_at: new Date().toISOString(),
  exit_code: 1, cwd: null, output_bytes: 8, truncated: false, dropped_lines: 0, fullscreen: false,
};
const thread = (id: string, projectId: string): Thread =>
  ({ id, project_id: projectId, title: id, engine: "claude", model: null, cwd: "/work", worktree: null, skill_profile: null,
     active_run: null, last_run_state: null, created_at: "2026-11-22T00:00:00Z", updated_at: "2026-11-22T00:00:00Z" }) as unknown as Thread;

const crewReads = () => wire().filter((call) => call.method === "GET" && call.path.startsWith("/api/crew/flow/crews"));

function serve(scenario: "crew" | "crew-empty", withLead: boolean) {
  mock.reset(scenario);
  mock.terminals.seed("th", [main]);
  mock.terminals.setBlocks("th", "main", [failed], { b1: "one\ntwo\n" });
  setBlocksApi(null);
  useConnection.setState({ crewPreview: true, offline: false, serviceDown: false });
  useWorkspace.setState({
    projects: { data: [project], error: null, loading: false },
    threads: {
      th: thread("th", "p-app"),
      ...(withLead ? { [MOCK_CREW]: thread(MOCK_CREW, "p-app") } : {}),
    },
    threadIds: { "p-app": { data: withLead ? ["th", MOCK_CREW] : ["th"], error: null, loading: false } },
  } as never);
}

beforeEach(() => {
  mock = installMockFetch();
});
afterEach(() => {
  setBlocksApi(null);
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  useConnection.setState({ crewPreview: false });
  useWorkspace.setState({ projects: { data: null, error: null, loading: false }, threads: {}, threadIds: {} });
});

it("reads the crews once for the terminal's block list and says Ask Crew to fix when the project's lead is listed", async () => {
  serve("crew", true);
  render(<TerminalDrawerBody threadId="th" onClose={() => undefined} />);
  expect(await screen.findByRole("button", { name: "Ask Crew to fix" })).toBeVisible();
  await waitFor(() => expect(crewReads()).toHaveLength(1));
  expect(crewReads()).toHaveLength(1);
  expect(screen.getByRole("button", { name: "Ask Crew to fix" })).toBeVisible();
});

it("says Start a crew with this brief when the crews read has no lead for the project", async () => {
  serve("crew-empty", false);
  render(<TerminalDrawerBody threadId="th" onClose={() => undefined} />);
  expect(await screen.findByRole("button", { name: "Start a crew with this brief" })).toBeVisible();
  await waitFor(() => expect(crewReads()).toHaveLength(1));
  expect(crewReads()).toHaveLength(1);
});
