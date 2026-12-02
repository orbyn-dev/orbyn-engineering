import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { engines as fixtureEngines } from "../../../../mock/fixtures";
import { useWorkspace } from "../../../product/state/workspace";
import { useConnection } from "../../../product/state/connection";
import { installMockFetch } from "../../../test-support";
import { useWrites } from "../writes/store";
import { BoardView } from "./BoardView";

/** Reassign engine on a card that could not start: the menu's way to the drop on an engine chip, by keyboard or pointer. */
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

const posts = () => vi.mocked(fetch).mock.calls.filter(([, init]) => init?.method === "POST");

async function openMenu(user: ReturnType<typeof userEvent.setup>, name: RegExp) {
  render(<BoardView />);
  const needs = await screen.findByRole("region", { name: /^Needs you/ });
  await user.click(await within(needs).findByRole("button", { name }));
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

  it("shows the service's refusal and keeps the task", async () => {
    mock.reset("crew-could-not-start-no-engine");
    const user = userEvent.setup();
    await openMenu(user, /^Actions for Rename returnTo/);
    await pickEngine(user, "opencode");
    await user.click(await screen.findByRole("button", { name: "Reassign" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("That engine is not allowed to run crew workers.");
  });

  it("is off, with its reason, on a task that did start", async () => {
    mock.reset("crew-could-not-start");
    const user = userEvent.setup();
    await openMenu(user, /^Actions for Which target/);
    const item = await screen.findByRole("menuitem", { name: /Reassign engine/ });
    expect(item).toBeDisabled();
    expect(item).toHaveTextContent("Only a task that could not start");
  });
});
