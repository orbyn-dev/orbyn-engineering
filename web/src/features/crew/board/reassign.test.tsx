import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { useConnection } from "../../../product/state/connection";
import { installMockFetch } from "../../../test-support";
import { useWrites } from "../writes/store";
import { BoardView } from "./BoardView";

/** Reassign engine on a card that could not start: the menu's way to the drop on an engine chip, by keyboard or pointer. */
let mock: MockApi;
beforeEach(() => {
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

describe("Reassign engine", () => {
  it("offers the other engines on a task that could not start, and sends nothing before the confirm", async () => {
    mock.reset("crew-could-not-start");
    const user = userEvent.setup();
    await openMenu(user, /^Actions for Rename returnTo/);
    expect(await screen.findByRole("menuitem", { name: "Start on opencode" })).toBeVisible();
    expect(screen.queryByRole("menuitem", { name: "Start on codex" })).toBeNull();
    await user.click(screen.getByRole("menuitem", { name: "Start on opencode" }));
    expect(await screen.findByRole("dialog")).toHaveTextContent("Start this task on another engine?");
    expect(posts()).toHaveLength(0);
  });

  it("sends one POST naming the engine, by keyboard, and says its lead is asked", async () => {
    mock.reset("crew-could-not-start");
    const user = userEvent.setup();
    await openMenu(user, /^Actions for Rename returnTo/);
    await user.click(await screen.findByRole("menuitem", { name: "Start on opencode" }));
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
    await user.click(await screen.findByRole("menuitem", { name: "Start on opencode" }));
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
