import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { AccountCompute } from "../../../generated/AccountCompute";
import type { AccountView } from "../../../generated/AccountView";
import { installMockFetch } from "../../../test-support";
import { accountApi } from "../api";
import { announceAccountChange } from "../changes";
import { SignedInPage } from "../SignedInPage";

const snapshot: AccountCompute = {
  active_nodes: 3, total_nodes: 17, ready_nodes: 4, queued_jobs: 7, running_shards: 18, paused: false,
  recent_jobs: [{ state: "running", kind: "single" }, { state: "waiting_for_node", kind: "fanout" }],
};

async function account() {
  installMockFetch().reset("account");
  await accountApi.signIn("dev@example.com", "correct horse battery");
  return accountApi.view();
}

function page(view: AccountView, stale = false) {
  return <SignedInPage view={view} stale={stale} devices={null} onChanged={vi.fn()} onError={vi.fn()}
    onOpenDevices={vi.fn()} onConnect={vi.fn()} onSignOut={vi.fn()} onSignOutEverywhere={vi.fn()} />;
}

beforeEach(() => {
  // Pin the wall clock so the rendered "last synced" time never depends on when the test runs.
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(new Date("2026-12-18T12:34:56Z"));
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it("reads only on demand, hides backend errors and clears results when the session changes", async () => {
  const view = await account();
  const read = vi.mocked(fetch).mockClear()
    .mockResolvedValueOnce(Response.json({ message: "private details" }, { status: 503 }))
    .mockResolvedValueOnce(Response.json(snapshot));
  const user = userEvent.setup();
  const { rerender } = render(page(view));
  const check = screen.getByRole("button", { name: "Check status" });
  expect(read).not.toHaveBeenCalled();
  await user.click(check);
  expect(read).toHaveBeenCalledWith("/api/account/compute", expect.objectContaining({ method: "GET" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t check Compute status. Try again.");
  expect(screen.queryByText(/private details/)).toBeNull();
  await user.click(check);
  expect(await screen.findByText("3")).toBeVisible();
  expect(screen.getByText("7")).toBeVisible();
  expect(screen.getByText("Running · Waiting for node")).toBeVisible();
  expect(screen.queryByText("17")).toBeNull();
  expect(screen.queryByText("18")).toBeNull();
  expect(screen.queryByText(/fanout/)).toBeNull();
  rerender(page({ ...view, session: { email: "other@example.com", device_name: "This computer" } }));
  expect(screen.queryByText("Active nodes")).toBeNull();
  expect(read).toHaveBeenCalledTimes(2);
});

it("cancels an outstanding check on sign-out and ignores its late response", async () => {
  const view = await account();
  let resolve!: (value: AccountCompute) => void;
  const pending = new Promise<AccountCompute>((done) => { resolve = done; });
  const read = vi.spyOn(accountApi, "compute").mockReturnValue(pending);
  render(page(view));
  const check = screen.getByRole("button", { name: "Check status" });
  await userEvent.click(check);
  await waitFor(() => expect(check).toBeDisabled());
  act(announceAccountChange);
  expect(read.mock.calls[0]?.[0].aborted).toBe(true);
  await act(async () => resolve(snapshot));
  expect(screen.queryByText("Active nodes")).toBeNull();
  await waitFor(() => expect(check).toBeEnabled());
});

it("withholds Compute from stale, unsigned, unverified and remote views", async () => {
  const view = await account();
  const { rerender } = render(page(view, true));
  expect(screen.queryByText("Compute")).toBeNull();
  rerender(page({ ...view, session: undefined }));
  expect(screen.queryByText("Compute")).toBeNull();
  rerender(page({ ...view, available: false }));
  expect(screen.queryByText("Compute")).toBeNull();
  rerender(page({ ...view, approval: { state: "waiting", expires_in_secs: 30 } }));
  expect(screen.queryByText("Compute")).toBeNull();
  rerender(page({ ...view, needs_second_factor: true }));
  expect(screen.queryByText("Compute")).toBeNull();
  vi.stubGlobal("location", new URL("https://remote.example.com"));
  rerender(page(view));
  expect(screen.queryByText("Compute")).toBeNull();
});
