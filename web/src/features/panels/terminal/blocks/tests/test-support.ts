import { vi } from "vitest";
import { setBlocksApi, type BlockList, type BlockOutputPage, type CommandBlock, type CommandBlocksApi } from "../blocksContract";

export const BLOCKS_T0 = Date.UTC(2026, 10, 22, 14, 0, 0);
export const at = (seconds: number) => new Date(BLOCKS_T0 + seconds * 1000).toISOString();

export const makeBlock = (over: Partial<CommandBlock> = {}): CommandBlock => ({
  id: "b1",
  command: "git status",
  started_at: at(0),
  ended_at: at(0.1),
  exit_code: 0,
  cwd: "/work",
  output_bytes: 40,
  truncated: false,
  dropped_lines: 0,
  fullscreen: false,
  ...over,
});

export const makeBlockList = (blocks: CommandBlock[], over: Partial<BlockList> = {}): BlockList => ({
  blocks,
  next_before: null,
  limits: { max_blocks: 500, max_block_bytes: 1_048_576, max_total_bytes: 8_388_608 },
  ...over,
});

export const makeBlockPage = (text: string, over: Partial<BlockOutputPage> = {}): BlockOutputPage => ({
  text,
  next: null,
  total_lines: text === "" ? 0 : text.split("\n").length,
  dropped_lines: 0,
  ...over,
});

export function installBlocksApi(
  blocks: CommandBlock[],
  outputs: Record<string, BlockOutputPage | BlockOutputPage[]> = {},
  over: Partial<BlockList> = {},
) {
  const api = {
    list: vi.fn((_t, _p, _s) => Promise.resolve(makeBlockList(blocks, over))),
    output: vi.fn((_t, id: string, p: { after?: string }) => {
      const found = Object.hasOwn(outputs, id) ? outputs[id] : undefined;
      const pages = found === undefined ? [makeBlockPage("")] : Array.isArray(found) ? found : [found];
      const index = p.after === undefined ? 0 : Number(p.after);
      return Promise.resolve(pages[index] ?? makeBlockPage(""));
    }),
  } satisfies CommandBlocksApi;
  setBlocksApi(api);
  return api;
}

export const BLOCKS_PROPS = { threadId: "th", terminalId: "main" };
