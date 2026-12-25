import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { chipLabel, promptWithChips, type TerminalChip } from "../../../../product/composer/composerContext";
import { useComposerChips } from "../../../../product/state/composerChipStore";
import { useUi } from "../../../../product/state/ui";
import { ComposerChipShelf } from "../../../thread/composer/ComposerChips";
import { setBlocksApi, type BlockList, type BlockOutputPage, type CommandBlock, type CommandBlocksApi } from "./blocksContract";
import { CommandBlocks } from "./CommandBlocks";

const T0 = Date.UTC(2026, 10, 22, 14, 0, 0);
const at = (seconds: number) => new Date(T0 + seconds * 1000).toISOString();

const block = (over: Partial<CommandBlock> = {}): CommandBlock => ({
  id: "b1", command: "npm run deploy", started_at: at(0), ended_at: at(9.7), exit_code: 0, cwd: "/work", output_bytes: 40,
  truncated: false, dropped_lines: 0, fullscreen: false, ...over,
});
const list = (blocks: CommandBlock[], over: Partial<BlockList> = {}): BlockList => ({
  blocks, next_before: null, limits: { max_blocks: 500, max_block_bytes: 1_048_576, max_total_bytes: 8_388_608 }, ...over,
});
const page = (text: string, over: Partial<BlockOutputPage> = {}): BlockOutputPage => ({
  text, next: null, total_lines: text === "" ? 0 : text.split("\n").length, dropped_lines: 0, ...over,
});

function install(blocks: CommandBlock[], outputs: Record<string, BlockOutputPage | BlockOutputPage[]> = {}) {
  const api = {
    list: vi.fn((_t, _p, _s) => Promise.resolve(list(blocks))),
    output: vi.fn((_t, id: string, p: { after?: string }) => {
      const found = Object.hasOwn(outputs, id) ? outputs[id] : undefined;
      const pages = found === undefined ? [page("")] : Array.isArray(found) ? found : [found];
      const index = p.after === undefined ? 0 : Number(p.after);
      return Promise.resolve(pages[index] ?? page(""));
    }),
  } satisfies CommandBlocksApi;
  setBlocksApi(api);
  return api;
}

const props = { threadId: "th", terminalId: "main" };
const mount = (extra: Partial<Parameters<typeof CommandBlocks>[0]> = {}) => render(<CommandBlocks {...props} {...extra} />);
const group = (command: string) => screen.getByRole("group", { name: `Command ${command}` });

const pluralTitle = "They were hidden as dots in the block, so the agent reads the same dots.";
const singularTitle = "It was hidden as dots in the block, so the agent reads the same dots.";

beforeEach(() => {
  useUi.setState({ toasts: [] });
  useComposerChips.setState({ chips: {}, reviewDrafts: {} });
});
afterEach(() => {
  setBlocksApi(null);
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

describe("the block's hidden mark", () => {
  it("draws the count under the output of a finished expanded block, singular or plural, as a plain label", async () => {
    install([block({ command: "one", hidden_count: 1 }), block({ id: "b2", command: "two", hidden_count: 2 })], { b1: page("first"), b2: page("second") });
    mount();
    const one = await screen.findByRole("group", { name: "Command one" });
    const singular = await within(one).findByText("1 value hidden");
    const two = await screen.findByRole("group", { name: "Command two" });
    const plural = await within(two).findByText("2 values hidden");

    for (const label of [singular, plural]) {
      const row = label.parentElement;
      expect(row).toHaveClass("cb-hidden");
      expect(row?.querySelector("svg")).toHaveAttribute("aria-hidden", "true");
      expect(label.closest("button")).toBeNull();
      expect(row?.querySelector("button, [role=\"button\"], [role=\"menuitem\"], [tabindex]")).toBeNull();
    }
    // The mark sits under the output, not in the header.
    expect(one.querySelector(".cb-out")?.nextElementSibling).toHaveClass("cb-hidden");
    expect(one.querySelector(".cb-meta")?.textContent).toBe("exit 0 · 9.7 s");
  });

  it("draws nothing for an absent or 0 count", async () => {
    install([block({ command: "none" }), block({ id: "b2", command: "zero", hidden_count: 0 })]);
    const { container } = mount();
    await screen.findByRole("group", { name: "Command none" });
    expect(container.querySelector(".cb-hidden")).toBeNull();
    expect(container.querySelector(".cb-hidden-meta")).toBeNull();
    expect(screen.queryByText(/values? hidden/)).toBeNull();
    expect(screen.queryByText(/\d hidden/)).toBeNull();
  });

  it.each([
    [1, "1 value hidden", "1 hidden"],
    [2, "2 values hidden", "2 hidden"],
  ] as const)("puts %i hidden in the header after the time when collapsed, with the full aria-label", async (count, full, short) => {
    install([block({ hidden_count: count })], { b1: page("ok") });
    const user = userEvent.setup();
    mount();
    const card = await screen.findByRole("group", { name: "Command npm run deploy" });
    await user.click(within(card).getByRole("button", { name: "Collapse" }));

    expect(card.querySelector(".cb-hidden")).toBeNull();
    const mark = within(card).getByLabelText(full);
    expect(mark.tagName).toBe("SPAN");
    expect(mark).toHaveTextContent(short);
    expect(card.querySelector(".cb-meta")?.textContent).toBe(`exit 0 · 9.7 s · ${short}`);
    expect(mark).not.toHaveAttribute("aria-live");
    expect(mark.closest("button")).toBeNull();
    expect(mark).not.toHaveAttribute("role");
  });

  it("shows the header form on a running block and updates the count in place without a live region", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    vi.setSystemTime(T0 + 42_000);
    const running = block({ id: "r", command: "npm run dev", ended_at: null, exit_code: null, hidden_count: 1 });
    const api = install([running], { r: page("first", { total_lines: null }) });
    mount();
    await act(async () => { await vi.advanceTimersByTimeAsync(10); });
    const card = group("npm run dev");

    const first = within(card).getByLabelText("1 value hidden");
    expect(first).toHaveTextContent("1 hidden");
    expect(card.querySelector(".cb-meta")?.textContent).toBe("0:42 · 1 hidden");
    expect(card.querySelector(".cb-hidden")).toBeNull();
    expect(card.querySelector("[aria-live]")).toBeNull();

    api.list.mockResolvedValue(list([{ ...running, hidden_count: 2 }]));
    await act(async () => { await vi.advanceTimersByTimeAsync(2_100); });

    const grown = within(card).getByLabelText("2 values hidden");
    expect(grown).toHaveTextContent("2 hidden");
    expect(card.querySelector(".cb-meta")?.textContent).toBe("0:44 · 2 hidden");
    expect(card.querySelector(".cb-hidden")).toBeNull();
    expect(card.querySelector("[aria-live]")).toBeNull();
  });
});

describe("the terminal chip's hidden mark", () => {
  const chip = (over: Partial<TerminalChip> = {}): TerminalChip => ({
    id: "chip",
    kind: "terminal",
    title: "npm run deploy",
    output: "one\ntwo",
    lineStart: 1,
    lineEnd: 2,
    command: "npm run deploy",
    exitCode: 0,
    ...over,
  });
  const shelf = (chips: readonly TerminalChip[]) =>
    render(<ComposerChipShelf threadId="th" chips={chips} onRemove={vi.fn()} onCopy={vi.fn()} />);

  it("draws the compact mark with its full aria-label and exact hover sentence, and keeps the label and prompt unchanged", () => {
    const without = chip();
    const plural = chip({ hidden: 2 });
    shelf([plural]);
    const mark = screen.getByText("2 hidden");
    expect(mark.tagName).toBe("SPAN");
    expect(mark).toHaveAttribute("aria-label", "2 values hidden");
    expect(mark).toHaveAttribute("title", pluralTitle);
    expect(mark.closest("button")).toBeNull();
    expect(mark).not.toHaveAttribute("tabindex");
    expect(chipLabel(plural)).toBe(chipLabel(without));
    expect(promptWithChips("", [plural])).toBe(promptWithChips("", [without]));
    expect(promptWithChips("", [plural])).not.toContain("hidden");
  });

  it.each([
    [1, "1 hidden", "1 value hidden", singularTitle],
    [2, "2 hidden", "2 values hidden", pluralTitle],
  ] as const)("draws %i hidden on a chip, with the singular or plural sentence", (hidden, short, full, title) => {
    const { unmount } = shelf([chip({ hidden })]);
    const mark = screen.getByText(short);
    expect(mark).toHaveAttribute("aria-label", full);
    expect(mark).toHaveAttribute("title", title);
    unmount();
  });

  it("draws nothing on a chip with an absent or 0 count", () => {
    const { container } = shelf([chip(), { ...chip({ id: "two" }), hidden: 0 }]);
    expect(container.querySelector(".context-chip-hidden")).toBeNull();
    expect(screen.queryByText(/\d hidden/)).toBeNull();
  });

  it("is carried from the block's hidden_count, absent when 0, and never added to the message text", async () => {
    const user = userEvent.setup();
    install([block({ hidden_count: 2 })], { b1: page("one\ntwo") });
    mount();
    await user.click(await screen.findByRole("button", { name: "Send to agent" }));
    await waitFor(() => expect(useComposerChips.getState().chips.th).toHaveLength(1));
    const saved = useComposerChips.getState().chips.th?.[0] as TerminalChip;
    expect(saved.hidden).toBe(2);
    expect(chipLabel(saved)).toBe("npm run deploy lines 1–2 · exit 0");
    const prompt = promptWithChips("", [saved]);
    expect(prompt).toBe(promptWithChips("", [{ ...saved, hidden: undefined }]));
    expect(prompt).not.toContain("hidden");
  });

  it("carries no hidden count when the block has none", async () => {
    const user = userEvent.setup();
    install([block({ hidden_count: 0 })], { b1: page("one") });
    mount();
    await user.click(await screen.findByRole("button", { name: "Send to agent" }));
    await waitFor(() => expect(useComposerChips.getState().chips.th).toHaveLength(1));
    expect((useComposerChips.getState().chips.th?.[0] as TerminalChip).hidden).toBeUndefined();
  });

  it("shows an alert and preserves existing blocks when loading earlier commands fails", async () => {
    const api = install([block()], {});
    api.list.mockImplementation((_t, p: { before?: string }) =>
      p?.before ? Promise.reject(new Error("boom")) : Promise.resolve(list([block()], { next_before: "c1" })),
    );
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("button", { name: "Show earlier commands" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t load earlier commands.");
    expect(screen.getByRole("group", { name: "Command npm run deploy" })).toBeInTheDocument();
  });
});
