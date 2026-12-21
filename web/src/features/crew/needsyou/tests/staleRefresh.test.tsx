import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import { ALL_DATA, dataChanged } from "../../../../api/shell";
import { startDataRefresh } from "../../../../lib/dataRefresh";
import { useConnection } from "../../../../product/state/connection";
import { installMockFetch } from "../../../../test-support";
import { NeedsYouInbox } from "../NeedsYouInbox";
import { resetPollCoordinator } from "../poll/coordinator";

let mock: MockApi;
beforeAll(async () => {
  installMockFetch();
  await import("../../../../app/App");
}, 60_000);

beforeEach(() => {
  resetPollCoordinator();
  mock = installMockFetch();
  useConnection.setState({ remote: false });
  window.location.hash = "";
  window.localStorage.clear();
});

const DISMISS = "/api/crew/needs-you/dismiss";
const NEEDS_YOU = "/api/crew/needs-you";
const HELD = "/api/crew/approvals/held";
const TITLE = "Stopped: its worker stopped twice";

const callsTo = (path: string, method = "GET") =>
  vi.mocked(fetch).mock.calls.filter(([url, init]) => String(url) === path && (init?.method ?? "GET") === method);

function stubNeedsYouWithVersion(version: string) {
  const baseFetch = globalThis.fetch;
  globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const response = await baseFetch(input, init);
    if (String(input) === NEEDS_YOU && (init?.method ?? "GET") === "GET" && response.ok) {
      const payload = (await response.json()) as { count: number; items: Record<string, unknown>[] };
      const items = payload.items.map((item) => ({ ...item, version }));
      return new Response(JSON.stringify({ ...payload, items }), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      });
    }
    return response;
  }) as typeof globalThis.fetch;
}

describe("Needs You stale rejection and live refresh (#4439)", () => {
  it("sends expected_since and expected_version on dismiss and refreshes on 409 stale", async () => {
    mock.reset("crew-worker-stopped-twice");
    const expectedVersion = "v1:worker_stopped_twice:task-twice:2026-11-12T10:00:00Z";
    stubNeedsYouWithVersion(expectedVersion);

    const user = userEvent.setup();
    render(<NeedsYouInbox />);
    const list = await screen.findByRole("list", { name: "Needs you" });
    const row = await waitFor(() => {
      const found = within(list).queryAllByRole("listitem").find((one) => one.getAttribute("data-kind") === "stopped");
      expect(found).toBeDefined();
      return found!;
    });

    const needsBefore = callsTo(NEEDS_YOU).length;
    const heldBefore = callsTo(HELD).length;

    mock.fail(DISMISS, 1, 409, "stale", "This request changed since you last loaded it.", "POST");
    await user.click(within(row).getByRole("button", { name: `Dismiss: ${TITLE}` }));

    // Verify optimistic-concurrency fields were sent on POST /api/crew/needs-you/dismiss.
    const posts = callsTo(DISMISS, "POST");
    expect(posts).toHaveLength(1);
    const body = JSON.parse(String(posts[0]![1]?.body)) as Record<string, unknown>;
    expect(body.kind).toBe("worker_stopped_twice");
    expect(typeof body.expected_since).toBe("string");
    expect(body.expected_version).toBe(expectedVersion);

    // 409 surfaces a clear non-mutating stale notice, does NOT hide locally, and refreshes both resources.
    expect(await screen.findByRole("alert")).toHaveTextContent("This request changed since you last loaded it.");
    expect(window.localStorage.getItem("orbyn.needsyou.dismissedStops")).toBeNull();
    await waitFor(() => {
      expect(callsTo(NEEDS_YOU).length).toBeGreaterThan(needsBefore);
      expect(callsTo(HELD).length).toBeGreaterThan(heldBefore);
    });
  });

  it("rehydrates Needs You and held commands on SSE data_changed('crew:needs-you') and reconnect ALL_DATA", async () => {
    mock.reset("crew-worker-stopped-twice");
    const stop = startDataRefresh();
    try {
      render(<NeedsYouInbox />);
      await screen.findByRole("list", { name: "Needs you" });

      // 1. SSE data_changed("crew:needs-you") invalidates and rehydrates both resources.
      const needsAfterLoad = callsTo(NEEDS_YOU).length;
      const heldAfterLoad = callsTo(HELD).length;
      dataChanged("crew:needs-you");
      await waitFor(() => {
        expect(callsTo(NEEDS_YOU).length).toBeGreaterThan(needsAfterLoad);
        expect(callsTo(HELD).length).toBeGreaterThan(heldAfterLoad);
      }, { timeout: 2000 });

      // 2. Reconnect ALL_DATA ("*") invalidates and rehydrates both resources.
      const needsAfterSse = callsTo(NEEDS_YOU).length;
      const heldAfterSse = callsTo(HELD).length;
      dataChanged(ALL_DATA);
      await waitFor(() => {
        expect(callsTo(NEEDS_YOU).length).toBeGreaterThan(needsAfterSse);
        expect(callsTo(HELD).length).toBeGreaterThan(heldAfterSse);
      }, { timeout: 2000 });
    } finally {
      stop();
    }
  });
});
