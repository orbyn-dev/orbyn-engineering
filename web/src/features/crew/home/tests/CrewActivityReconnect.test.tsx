import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { useConnection } from "../../../../product/state/connection";
import { installMockFetch } from "../../../../test-support";
import { useWrites } from "../../writes/store";
import { CrewActivityTab } from "../CrewActivityTab";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  useConnection.setState({ offline: false, serviceDown: false });
  useWrites.setState({ ops: {} });
});

it("refreshes stale Activity after reconnect without repeating Stop", async () => {
  const user = userEvent.setup();
  installMockFetch().reset("crew");
  const original = globalThis.fetch;
  let writes = 0;
  vi.stubGlobal("fetch", async (input: RequestInfo | URL, init?: RequestInit) => {
    if (String(input).includes("tasks?crew=crew-docs-0002")) return new Response("{}", { status: 503 });
    if (String(input).endsWith("/task-redirect/cancel")) {
      writes++;
      useConnection.getState().setOffline(true);
      throw new TypeError("Lost reply");
    }
    if (String(input).includes("/crew/flow/tasks?") && writes) {
      if (useConnection.getState().offline) throw new TypeError("Offline");
      const page = await (await original(input, init)).json();
      for (const task of page.tasks) if (task.id === "task-redirect") task.state = "stopped";
      return Response.json(page);
    }
    return original(input, init);
  });
  render(<CrewActivityTab project={null} bgRead={null} />);
  const card = within((await screen.findByText("Use next in the auth redirect")).closest("article")!);
  await screen.findByText(/1 source unavailable/);
  await user.click(card.getByRole("button", { name: "Stop: Use next in the auth redirect" }));
  await screen.findByText(/2 sources unavailable/);
  expect(card.getByRole("button", { name: "Stop: Use next in the auth redirect" })).toBeDisabled();
  act(() => useConnection.getState().setOffline(false));
  await waitFor(() => expect(card.getByText("Stopped")).toBeVisible());
  expect(card.queryByRole("button", { name: /^Stop:/ })).toBeNull();
  expect(card.queryByText(/couldn’t confirm/)).toBeNull();
  expect(writes).toBe(1);
});

it("lets a person retry Stop only after reconnect confirms the task is still running", async () => {
  const user = userEvent.setup();
  installMockFetch().reset("crew");
  const original = globalThis.fetch;
  let releaseRead!: () => void;
  const pendingRead = new Promise<void>((resolve) => { releaseRead = resolve; });
  let refreshing = false;
  let writes = 0;
  vi.stubGlobal("fetch", async (input: RequestInfo | URL, init?: RequestInit) => {
    if (String(input).endsWith("/task-redirect/cancel")) {
      writes++;
      if (writes === 1) {
        useConnection.getState().setOffline(true);
        throw new TypeError("Request never reached the service");
      }
      return Response.json({ task: "task-redirect", state: "cancelled", already: false });
    }
    if (String(input).includes("/crew/flow/tasks?") && writes) {
      if (useConnection.getState().offline) throw new TypeError("Offline");
      if (writes === 1) {
        refreshing = true;
        await pendingRead;
      }
      const page = await (await original(input, init)).json();
      if (writes === 2) {
        for (const task of page.tasks) if (task.id === "task-redirect") task.state = "cancelled";
      }
      return Response.json(page);
    }
    return original(input, init);
  });
  render(<CrewActivityTab project={null} bgRead={null} />);
  const card = within((await screen.findByText("Use next in the auth redirect")).closest("article")!);
  const stop = () => card.getByRole("button", { name: "Stop: Use next in the auth redirect" });
  await user.click(stop());
  await screen.findByText(/2 sources unavailable/);
  expect(stop()).toBeDisabled();
  act(() => useConnection.getState().setOffline(false));
  await waitFor(() => expect(refreshing).toBe(true));
  expect(stop()).toBeDisabled();
  expect(writes).toBe(1);
  releaseRead();
  await waitFor(() => expect(stop()).toBeEnabled());
  expect(card.getByRole("alert")).toHaveTextContent(/couldn’t confirm/);
  expect(writes).toBe(1);
  await user.click(stop());
  expect(await card.findByText("Cancelled")).toBeVisible();
  expect(card.queryByRole("alert")).toBeNull();
  expect(card.queryByRole("button", { name: "Stop: Use next in the auth redirect" })).toBeNull();
  expect(writes).toBe(2);
});

it("keeps a late worker-stop warning when Activity reconnects before Stop answers", async () => {
  const user = userEvent.setup();
  installMockFetch().reset("crew");
  const original = globalThis.fetch;
  const warning = "The task is cancelled, but its worker could not be stopped. Try again.";
  let answer!: (response: Response) => void;
  const pending = new Promise<Response>((resolve) => { answer = resolve; });
  let writes = 0;
  vi.stubGlobal("fetch", async (input: RequestInfo | URL, init?: RequestInit) => {
    if (String(input).endsWith("/task-redirect/cancel")) {
      writes++;
      return pending;
    }
    if (String(input).includes("/crew/flow/tasks?") && writes) {
      const page = await (await original(input, init)).json();
      // The task can be cancelled before the service's final worker-stop check answers.
      for (const task of page.tasks) if (task.id === "task-redirect") task.state = "cancelled";
      return Response.json(page);
    }
    return original(input, init);
  });

  render(<CrewActivityTab project={null} bgRead={null} />);
  const card = within((await screen.findByText("Use next in the auth redirect")).closest("article")!);
  await user.click(card.getByRole("button", { name: "Stop: Use next in the auth redirect" }));
  expect(card.getByRole("button", { name: "Stop: Use next in the auth redirect" })).toBeDisabled();
  act(() => useConnection.getState().setOffline(true));
  act(() => useConnection.getState().setOffline(false));
  await waitFor(() => expect(card.getByText("Cancelled")).toBeVisible());

  answer(Response.json({ code: "engine_unavailable", message: warning }, { status: 502 }));
  expect(await card.findByRole("alert")).toHaveTextContent(warning);
  expect(card.queryByRole("button", { name: /^Stop:/ })).toBeNull();
  expect(writes).toBe(1);
});

it("disables Stop during serviceDown and refreshes Activity when the service returns without repeating Stop", async () => {
  const user = userEvent.setup();
  installMockFetch().reset("crew");
  const original = globalThis.fetch;
  let writes = 0;
  vi.stubGlobal("fetch", async (input: RequestInfo | URL, init?: RequestInit) => {
    if (String(input).endsWith("/task-redirect/cancel")) {
      writes++;
      useConnection.getState().setServiceDown(true);
      throw new TypeError("Service restarting");
    }
    if (String(input).includes("/crew/flow/tasks?") && writes) {
      if (useConnection.getState().serviceDown) throw new TypeError("Service down");
      const page = await (await original(input, init)).json();
      for (const task of page.tasks) if (task.id === "task-redirect") task.state = "stopped";
      return Response.json(page);
    }
    return original(input, init);
  });
  render(<CrewActivityTab project={null} bgRead={null} />);
  const card = within((await screen.findByText("Use next in the auth redirect")).closest("article")!);
  await user.click(card.getByRole("button", { name: "Stop: Use next in the auth redirect" }));
  await waitFor(() => expect(card.getByRole("button", { name: "Stop: Use next in the auth redirect" })).toBeDisabled());
  expect(useConnection.getState().offline).toBe(false);
  expect(useConnection.getState().serviceDown).toBe(true);
  act(() => useConnection.getState().setServiceDown(false));
  await waitFor(() => expect(card.getByText("Stopped")).toBeVisible());
  expect(card.queryByRole("button", { name: /^Stop:/ })).toBeNull();
  expect(card.queryByText(/couldn’t confirm/)).toBeNull();
  expect(writes).toBe(1);
});
