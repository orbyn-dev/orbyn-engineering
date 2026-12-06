import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { engines as fixtureEngines } from "../../../../mock/fixtures";
import { useWorkspace } from "../../../product/state/workspace";
import { useConnection } from "../../../product/state/connection";
import { installMockFetch } from "../../../test-support";
import { useWrites } from "../writes/store";
import { BoardView } from "./BoardView";

/** Reassign engine on a card (could not start, or active non-final task): the menu's way to reassign, by keyboard or pointer. */
let mock: MockApi;
const engineRow = (id: string, installed = true) => ({ ...fixtureEngines[0]!, id, name: id, installed });
const listEngines = (...rows: ReturnType<typeof engineRow>[]) => useWorkspace.setState({ engines: { data: rows, error: null, loading: false } });

beforeEach(() => {
  listEngines(engineRow("claude"), engineRow("codex"), engineRow("opencode"), engineRow("gemini", false));
  mock = installMockFetch();
  useConnection.setState({ remote: false });
  useWrites.setState({ ops: {} });
  window.location.hash = "";
});

afterEach(() => {
  vi.useRealTimers();
});

const posts = () => vi.mocked(fetch).mock.calls.filter(([, init]) => init?.method === "POST");

async function openMenu(user: ReturnType<typeof userEvent.setup>, name: RegExp, region: RegExp = /^Needs you/) {
  render(<BoardView />);
  const col = await screen.findByRole("region", { name: region });
  await user.click(await within(col).findByRole("button", { name }));
}

/** The one menu item opens the picker; a row is chosen by its radio and Reassign hands it to the confirm. */
async function pickEngine(user: ReturnType<typeof userEvent.setup>, id: string) {
  await user.click(await screen.findByRole("menuitem", { name: "Reassign engine" }));
  const picker = await screen.findByRole("dialog", { name: "Reassign engine" });
  await user.click(within(picker).getByRole("radio", { name: new RegExp(`^${id}`) }));
  await user.click(within(picker).getByRole("button", { name: "Reassign" }));
}

describe("Reassign engine", () => {
  it("is one menu item that opens the writer picker, and sends nothing before the confirm (frame acp-status-crew-writer-picker)", async () => {
    mock.reset("crew-could-not-start");
    const user = userEvent.setup();
    await openMenu(user, /^Actions for Rename returnTo/);
    expect(await screen.findByRole("menuitem", { name: "Reassign engine" })).toBeVisible();
    expect(screen.queryByRole("menuitem", { name: /^Start on/ })).toBeNull();
    await pickEngine(user, "opencode");
    expect(await screen.findByRole("dialog")).toHaveTextContent("Start this task on another engine?");
    expect(posts()).toHaveLength(0);
  });

  it("lists every installed engine the service lists, routed or not, and none that is not installed", async () => {
    mock.reset("crew-could-not-start");
    const user = userEvent.setup();
    await openMenu(user, /^Actions for Rename returnTo/);
    await user.click(await screen.findByRole("menuitem", { name: "Reassign engine" }));
    const picker = await screen.findByRole("dialog", { name: "Reassign engine" });
    expect(within(picker).getAllByRole("radio").map((radio) => (radio as HTMLInputElement).value)).toEqual(["claude", "codex", "opencode"]);
    expect(within(picker).getByRole("radio", { name: /^codex/ })).toBeChecked();
  });

  it("stays unreachable only when the service lists no other installed engine", async () => {
    listEngines(engineRow("codex"), engineRow("claude", false));
    mock.reset("crew-could-not-start");
    const user = userEvent.setup();
    await openMenu(user, /^Actions for Rename returnTo/);
    expect(await screen.findByText("No other engine is listed")).toBeVisible();
    expect(screen.getByRole("menuitem", { name: /Reassign engine/ })).toBeDisabled();
  });

  it("sends one POST naming the engine, after the confirm, and says its lead is asked", async () => {
    mock.reset("crew-could-not-start");
    const user = userEvent.setup();
    await openMenu(user, /^Actions for Rename returnTo/);
    await pickEngine(user, "opencode");
    await user.click(await screen.findByRole("button", { name: "Reassign" }));
    await waitFor(() => expect(posts()).toHaveLength(1));
    const [url, init] = posts()[0]!;
    expect(String(url)).toBe("/api/crew/tasks/b-refused1/reassign");
    expect(JSON.parse(String(init?.body))).toEqual({ engine: "opencode" });
    expect(await screen.findByText(/Cancelled\. Its lead is asked to start it again\./)).toBeVisible();
  });

  it("shows an optimistic busy row while reassigning and reverts via WriteStatus alert on refusal", async () => {
    mock.reset("crew-could-not-start-no-engine");
    const real = vi.mocked(fetch).getMockImplementation()!;
    let release!: () => void;
    const gate = new Promise<void>((resolve) => { release = resolve; });
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      if (init?.method === "POST") await gate;
      return real(input, init);
    });
    const user = userEvent.setup();
    await openMenu(user, /^Actions for Rename returnTo/);
    await pickEngine(user, "opencode");
    await user.click(await screen.findByRole("button", { name: "Reassign" }));

    const card = document.querySelector<HTMLElement>('[data-task="b-refused1"]')!;
    expect(await within(card).findByText("Reassigning to opencode…")).toBeVisible();
    expect(card).toHaveAttribute("data-optimistic", "true");
    expect(card).not.toHaveAttribute("data-moved");

    release();
    expect(await within(card).findByRole("alert")).toHaveTextContent("That engine is not allowed to run crew workers.");
    expect(within(card).queryByText("Reassigning to opencode…")).toBeNull();
    expect(card).not.toHaveAttribute("data-optimistic");
    expect(card).not.toHaveAttribute("data-moved");
    expect(card).not.toHaveClass("bd-card-moved");
  });

  it("is enabled on an active started task with stop-and-reassign confirm copy, and highlights moved for 2s", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    mock.reset("crew");
    const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
    await openMenu(user, /^Actions for Use next/, /^Running/);
    const item = await screen.findByRole("menuitem", { name: "Reassign engine" });
    expect(item).toBeEnabled();
    await pickEngine(user, "opencode");

    const dialog = await screen.findByRole("dialog");
    expect(dialog).toHaveTextContent("Stop and reassign this task?");
    expect(dialog).toHaveTextContent("Stops the active run without losing task history, and asks its lead to start it again on the chosen engine.");
    expect(posts()).toHaveLength(0);

    await user.click(within(dialog).getByRole("button", { name: "Reassign" }));
    await waitFor(() => expect(posts()).toHaveLength(1));
    expect(String(posts()[0]![0])).toBe("/api/crew/tasks/b-running/reassign");
    expect(JSON.parse(String(posts()[0]![1]?.body))).toEqual({ engine: "opencode" });

    const card = document.querySelector<HTMLElement>('[data-task="b-running"]')!;
    await waitFor(() => expect(card).toHaveAttribute("data-moved", "true"));
    expect(card).toHaveClass("bd-card-moved");

    act(() => {
      vi.advanceTimersByTime(1500);
    });
    expect(card).toHaveAttribute("data-moved", "true");

    act(() => {
      vi.advanceTimersByTime(600);
    });
    expect(card).not.toHaveAttribute("data-moved");
    expect(card).not.toHaveClass("bd-card-moved");
  });

  it("clears the 2s moved timer cleanly on unmount", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    mock.reset("crew");
    const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
    const { unmount } = render(<BoardView />);
    const running = await screen.findByRole("region", { name: /^Running/ });
    await user.click(await within(running).findByRole("button", { name: /^Actions for Use next/ }));
    await pickEngine(user, "opencode");
    await user.click(await screen.findByRole("button", { name: "Reassign" }));
    await waitFor(() => expect(document.querySelector('[data-task="b-running"]')).toHaveAttribute("data-moved", "true"));
    unmount();
    act(() => {
      vi.advanceTimersByTime(2500);
    });
  });

  it("is off with its reason on a finished task and on a remote computer", async () => {
    mock.reset("crew");
    const user = userEvent.setup();
    render(<BoardView />);
    const passed = await screen.findByRole("region", { name: /^Passed/ });
    await user.click(within(passed).getByRole("button", { name: /Passed/ }));
    await user.click(await within(passed).findByRole("button", { name: /^Actions for Fix the typo/ }));
    const finished = await screen.findByRole("menuitem", { name: /Reassign engine/ });
    expect(finished).toBeDisabled();
    expect(finished).toHaveTextContent("Task has already finished");

    await user.keyboard("{Escape}");
    useConnection.setState({ remote: true });
    const running = screen.getByRole("region", { name: /^Running/ });
    await user.click(within(running).getByRole("button", { name: /^Actions for Use next/ }));
    const remote = await screen.findByRole("menuitem", { name: /Reassign engine/ });
    expect(remote).toBeDisabled();
    expect(remote).toHaveTextContent("Not available from another computer");
  });
});
