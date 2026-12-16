import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { CrewNavRow } from "../flow/live/CrewNavRow";
import { NeedsYouInbox } from "./NeedsYouInbox";
import { NeedsYouShared } from "./NeedsYouShared";
import { silenceWords } from "./assemble";

type AttentionStore = typeof import("../../panels/terminal/attention/store");
let attention: AttentionStore;
let mock: MockApi;
beforeAll(async () => {
  installMockFetch();
  await import("../../../app/App");
  attention = await import("../../panels/terminal/attention/store");
}, 60_000);
beforeEach(() => {
  mock = installMockFetch();
  mock.reset("crew-empty");
  useConnection.setState({ remote: false, crewPreview: true });
  window.location.hash = "";
  window.localStorage.clear();
  attention.useAttention.getState().reset();
});

const posts = () => vi.mocked(fetch).mock.calls.filter(([, init]) => init?.method === "POST");

const waiting = (over: Record<string, unknown> = {}) => ({
  v: 1, op: "waiting", id: "w1", terminal_id: "tm1", terminal_title: "dev", engine: "claude", kind: "question",
  since: new Date(Date.now() - 38_000).toISOString(), excerpt: ["Which test command should I run to check the fix?"], ...over,
});
let seq = 0;
const tell = (value: unknown, thread = "t1") =>
  act(() => {
    seq += 1;
    attention.useAttention.getState().receive({ seq, ts: new Date().toISOString(), thread_id: thread, event: { type: "CUSTOM", name: "orbyn.terminal_attention", value } });
  });

async function inbox() {
  useWorkspace.setState({ threads: { t1: { id: "t1", title: "Fix login redirect" } as never, t2: { id: "t2", title: "Calendar feed token" } as never } });
  const user = userEvent.setup();
  render(<NeedsYouShared><CrewNavRow route={{ name: "home" }} /><NeedsYouInbox /></NeedsYouShared>);
  return user;
}
const rows = () => within(screen.getByRole("list", { name: "Needs you" })).getAllByRole("listitem").filter((one) => one.getAttribute("data-kind") === "terminal_attention");

// attention-inbox and attention-inbox-secret (orbyn-designs, pass 445): a waiting terminal is one row of the Needs you inbox.
describe("a terminal that waits for the person (terminal_attention)", () => {
  it("is one row: what the engine wants, Thread · terminal, the terminal's own line with its silence, Open terminal and Dismiss", async () => {
    await inbox();
    tell(waiting());
    tell(waiting({ id: "w2", terminal_id: "tm2", terminal_title: "codex", engine: "codex", kind: "yes_no", excerpt: ["Overwrite auth/redirect.ts? [y/N]"] }), "t2");
    await waitFor(() => expect(rows()).toHaveLength(2));
    const [claude, codex] = rows() as [HTMLElement, HTMLElement];
    expect(claude).toHaveTextContent("Claude Code is waiting for an answer");
    expect(claude).toHaveTextContent("Fix login redirect · terminal “dev”");
    expect(claude).toHaveTextContent("Which test command should I run to check the fix? · It stopped printing 38 s ago");
    expect(within(claude).getAllByRole("button").map((one) => one.textContent)).toEqual(["Open terminal", "Dismiss"]);
    expect(codex).toHaveTextContent("Codex is waiting for yes or no");
    expect(codex).toHaveTextContent("Calendar feed token · terminal “codex”");
    // No Answer, Yes or No on the row, no chip of its own, no risk.
    expect(screen.queryByRole("button", { name: /^(Answer|Yes|No)\b/ })).toBeNull();
    const bar = screen.getByRole("group", { name: "Filter the inbox" });
    expect(within(bar).getAllByRole("button").map((one) => one.textContent)).toEqual(["Needs you 2"]);
    expect(within(claude).queryByText(/Risk/)).toBeNull();
    // The sidebar's Crew number agrees, once per terminal.
    expect(await screen.findByLabelText("2 things wait for you")).toBeVisible();
  });

  it("counts once per terminal: a new wait of the same terminal replaces the old row", async () => {
    await inbox();
    tell(waiting());
    tell(waiting({ id: "w9", excerpt: ["Run it again?"] }));
    await waitFor(() => expect(rows()).toHaveLength(1));
    expect(rows()[0]).toHaveTextContent("Run it again?");
    expect(await screen.findByLabelText("1 thing waits for you")).toBeVisible();
  });

  it("shows a secret as its label alone, with the sentence that says where to type it, and never the prompt's text", async () => {
    await inbox();
    tell(waiting({ kind: "secret", excerpt: ["Password:", "hunter2-NOT-A-REAL-SECRET"] }));
    await waitFor(() => expect(rows()).toHaveLength(1));
    const row = rows()[0]!;
    expect(row).toHaveTextContent("Claude Code asked for a password");
    expect(row).toHaveTextContent("Password: · Orbyn does not take passwords, tokens or keys here. Type it in the terminal, where it stays hidden.");
    expect(row).not.toHaveTextContent("hunter2");
    expect(row).not.toHaveTextContent("It stopped printing");
    expect(within(row).getAllByRole("button").map((one) => one.textContent)).toEqual(["Open terminal", "Dismiss"]);
  });

  it("draws the terminal's line as plain text, never as markup or a link", async () => {
    await inbox();
    tell(waiting({ excerpt: ["<a href=\"https://example.test\">click</a> <img src=x>"] }));
    await waitFor(() => expect(rows()).toHaveLength(1));
    expect(rows()[0]!.querySelector("a, img")).toBeNull();
    expect(rows()[0]).toHaveTextContent("<a href=\"https://example.test\">click</a> <img src=x>");
  });

  it("Open terminal goes to the thread and writes nothing", async () => {
    const user = await inbox();
    tell(waiting());
    await waitFor(() => expect(rows()).toHaveLength(1));
    await user.click(within(rows()[0]!).getByRole("button", { name: /^Open terminal/ }));
    await waitFor(() => expect(window.location.hash).toContain("t1"));
    expect(posts()).toHaveLength(0);
  });

  it("Dismiss hides it on this device only, sends nothing, and it stays hidden until the terminal waits with a new id", async () => {
    const user = await inbox();
    tell(waiting());
    await waitFor(() => expect(rows()).toHaveLength(1));
    await user.click(within(rows()[0]!).getByRole("button", { name: /^Dismiss/ }));
    await waitFor(() => expect(screen.queryByLabelText(/wait.* for you/)).toBeNull());
    expect(posts()).toHaveLength(0);
    // The same wait read again (a reload reads the open items) stays hidden.
    attention.useAttention.setState({ entries: new Map(), cleared: new Map() });
    tell(waiting());
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(screen.queryAllByRole("listitem").filter((one) => one.getAttribute("data-kind") === "terminal_attention")).toHaveLength(0);
    // A new wait of the terminal is a new id, and shows again.
    tell(waiting({ id: "w2" }));
    await waitFor(() => expect(rows()).toHaveLength(1));
  });

  it("leaves the list when the service clears the item", async () => {
    await inbox();
    tell(waiting());
    await waitFor(() => expect(rows()).toHaveLength(1));
    tell({ v: 1, op: "clear", id: "w1", reason: "input" });
    await waitFor(() => expect(screen.queryByLabelText(/wait.* for you/)).toBeNull());
  });
});

describe("silenceWords", () => {
  it("says seconds, minutes and hours the way the frames do", () => {
    expect(silenceWords(38_000)).toBe("38 s");
    expect(silenceWords(60_000)).toBe("1 min");
    expect(silenceWords(90 * 60_000)).toBe("2 h");
    expect(silenceWords(-5)).toBe("0 s");
  });
});
