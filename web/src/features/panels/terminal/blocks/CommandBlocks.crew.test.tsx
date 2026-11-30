import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { installMockFetch } from "../../../../test-support";
import { useConnection } from "../../../../product/state/connection";
import { useUi } from "../../../../product/state/ui";
import type { CrewBrief } from "../../../crew";
import { setBlocksApi, type BlockList, type BlockOutputPage, type CommandBlock, type CommandBlocksApi } from "./blocksContract";
import { CommandBlocks } from "./CommandBlocks";

const T0 = Date.UTC(2026, 10, 22, 14, 0, 0);
const at = (seconds: number) => new Date(T0 + seconds * 1000).toISOString();

const block = (over: Partial<CommandBlock> = {}): CommandBlock => ({
  id: "b1", command: "npm test", started_at: at(0), ended_at: at(4.2), exit_code: 1, cwd: "/work", output_bytes: 8,
  truncated: false, dropped_lines: 0, fullscreen: false, ...over,
});
const list = (blocks: CommandBlock[]): BlockList => ({
  blocks, next_before: null, limits: { max_blocks: 500, max_block_bytes: 1_048_576, max_total_bytes: 8_388_608 },
});
const page = (text: string): BlockOutputPage => ({ text, next: null, total_lines: text === "" ? 0 : text.split("\n").length, dropped_lines: 0 });

function install(blocks: CommandBlock[], outputs: Record<string, BlockOutputPage> = {}) {
  const api = {
    list: vi.fn((_t, _p, _s) => Promise.resolve(list(blocks))),
    output: vi.fn((_t, id: string, p: { after?: string }) => {
      const found = Object.hasOwn(outputs, id) ? outputs[id] : undefined;
      const pages = found === undefined ? [page("")] : [found];
      const index = p.after === undefined ? 0 : Number(p.after);
      return Promise.resolve(pages[index] ?? page(""));
    }),
  } satisfies CommandBlocksApi;
  setBlocksApi(api);
  return api;
}

const props = { threadId: "th", terminalId: "main" };
const project = { id: "p-app", name: "Orbyn" };
const crew = (hasCrew: boolean): CrewBrief => ({ project, hasCrew });
const mount = (crewBrief: CrewBrief, extra: Partial<Parameters<typeof CommandBlocks>[0]> = {}) =>
  render(<CommandBlocks {...props} crew={crewBrief} {...extra} />);
const group = (command: string) => screen.getByRole("group", { name: `Command ${command}` });

beforeEach(() => {
  installMockFetch();
  useUi.setState({ toasts: [] });
  useConnection.setState({ crewPreview: true, offline: false, serviceDown: false });
});
afterEach(() => {
  setBlocksApi(null);
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  useConnection.setState({ crewPreview: false });
});

describe("the crew action on a failed block", () => {
  it("reads Ask Crew to fix when the project already has a crew", async () => {
    install([block()], { b1: page("one\ntwo") });
    mount(crew(true));
    await screen.findByRole("group", { name: "Command npm test" });
    expect(within(group("npm test")).getByRole("button", { name: "Ask Crew to fix" })).toBeVisible();
    expect(within(group("npm test")).getByRole("button", { name: "Send to agent" })).toBeVisible();
  });

  it("reads Start a crew with this brief when the project has no crew yet", async () => {
    install([block()]);
    mount(crew(false));
    await screen.findByRole("group", { name: "Command npm test" });
    expect(within(group("npm test")).getByRole("button", { name: "Start a crew with this brief" })).toBeVisible();
  });

  it("is absent for a command that exited 0, while one runs, and for a full-screen program", async () => {
    install([
      block({ id: "ok", command: "git status", exit_code: 0 }),
      block({ id: "run", command: "sleep 9", ended_at: null, exit_code: null }),
      block({ id: "full", command: "vim notes.md", fullscreen: true }),
    ]);
    mount(crew(true));
    await screen.findByRole("group", { name: "Command git status" });
    expect(screen.queryByRole("button", { name: "Ask Crew to fix" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Start a crew with this brief" })).toBeNull();
  });

  it("is absent while Crew Preview is off, even for a failed block with a crew", async () => {
    useConnection.setState({ crewPreview: false });
    install([block()]);
    mount(crew(true));
    await screen.findByRole("group", { name: "Command npm test" });
    expect(screen.queryByRole("button", { name: "Ask Crew to fix" })).toBeNull();
  });

  it("is absent without a project (the drawer has no project to send)", async () => {
    install([block()]);
    render(<CommandBlocks {...props} crew={null} />);
    await screen.findByRole("group", { name: "Command npm test" });
    expect(screen.queryByRole("button", { name: "Ask Crew to fix" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Start a crew with this brief" })).toBeNull();
  });

  it("opens the Start a crew dialog with the block's command and exit code", async () => {
    const user = userEvent.setup();
    install([block()], { b1: page("one\ntwo\nthree") });
    mount(crew(true));
    await screen.findByText(/one\s+two\s+three/);
    await user.click(await screen.findByRole("button", { name: "Ask Crew to fix" }));
    expect(await screen.findByRole("dialog", { name: "Start a crew" })).toBeVisible();
    expect(screen.getByLabelText("Goal")).toHaveValue("Fix npm test, which exited 1");
    expect(screen.getByText("Terminal output · npm test · exit 1 · 3 lines")).toBeVisible();
  });
});
