import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ScreenBoundary } from "../../../app/shell/ScreenBoundary";
import { coolAllThreads, useThreadStream } from "../../../product/state/threadLogs";
import { clearBootPrefetch, useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { ThreadView } from "../ThreadView";
import { makeTestThread } from "../tests/threadFixtures";

function ImportedScreen({ id }: { id: string }) {
  useThreadStream(id, null);
  return (
    <ScreenBoundary screenKey={`#/threads/${id}`}>
      <ThreadView id={id} />
    </ScreenBoundary>
  );
}

async function loadMockWorkspace(scenario?: "transcript-imported") {
  const mock = installMockFetch();
  if (scenario) mock.reset(scenario);
  await Promise.all([useWorkspace.getState().refreshAll({ quick: true }), useWorkspace.getState().refreshEngines()]);
  return mock;
}

function gateEarlierFetch(overrideBody?: unknown) {
  const baseFetch = globalThis.fetch;
  let seenResolve!: () => void;
  let gateResolve!: () => void;
  let settledResolve!: () => void;
  const seen = new Promise<void>((resolve) => { seenResolve = resolve; });
  const gate = new Promise<void>((resolve) => { gateResolve = resolve; });
  const settled = new Promise<void>((resolve) => { settledResolve = resolve; });
  const earlierCalls: string[] = [];

  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string | URL | Request, init?: RequestInit) => {
      const url = String(input);
      if (url.includes("/earlier")) {
        earlierCalls.push(url);
        seenResolve();
        await gate;
        const response =
          overrideBody !== undefined
            ? new Response(JSON.stringify(overrideBody), { status: 200, headers: { "content-type": "application/json" } })
            : await baseFetch(input as string, init);
        const rawText = response.text.bind(response);
        const rawJson = response.json.bind(response);
        response.text = async () => {
          try {
            return await rawText();
          } finally {
            settledResolve();
          }
        };
        response.json = async () => {
          try {
            return await rawJson();
          } finally {
            settledResolve();
          }
        };
        return response;
      }
      return baseFetch(input as string, init);
    }),
  );

  return {
    earlierCalls,
    async settle() {
      await seen;
      await act(async () => {
        gateResolve();
        await settled;
      });
    },
  };
}

describe("UX-698 imported thread screen against the mock API", () => {
  afterEach(() => {
    coolAllThreads();
    clearBootPrefetch();
    vi.restoreAllMocks();
  });

  it("renders the transcript-imported thread without crashing, showing marker, log exchanges, and composer", async () => {
    await loadMockWorkspace("transcript-imported");
    const earlier = gateEarlierFetch();

    render(<ImportedScreen id="t-imported" />);
    await earlier.settle();

    expect(await screen.findByText("Imported 22 Nov · fresh session")).toBeVisible();
    expect(await screen.findByText(/Done: the cookie is cleared before the redirect/)).toBeVisible();
    expect(screen.getByText("The logout page redirects back to itself in a loop.")).toBeVisible();
    expect(screen.getByText("Do that, then check the sign-in page does the same.")).toBeVisible();
    expect(screen.getByRole("textbox", { name: "Message Redirect loop on logout" })).toBeVisible();
    expect(earlier.earlierCalls).toEqual(["/api/threads/t-imported/earlier"]);
    expect(screen.queryByText(/couldn’t be read/)).toBeNull();
    expect(screen.queryByRole("region", { name: "Earlier messages" })).toBeNull();
    expect(screen.queryByText("This screen did not open")).toBeNull();
  });

  it("survives a malformed 200 /earlier response with inline Try again without tripping ScreenBoundary", async () => {
    const mock = await loadMockWorkspace("transcript-imported");
    const thread = mock.threads.find((entry) => entry.id === "t-imported")!;
    const earlier = gateEarlierFetch(thread);

    render(<ImportedScreen id="t-imported" />);
    await earlier.settle();

    expect(await screen.findByText("The earlier messages couldn’t be read.")).toBeVisible();
    expect(screen.getByRole("button", { name: "Try again" })).toBeVisible();
    expect(screen.getByText("Imported 22 Nov · fresh session")).toBeVisible();
    expect(screen.getByText("The logout page redirects back to itself in a loop.")).toBeVisible();
    expect(screen.getByRole("textbox", { name: "Message Redirect loop on logout" })).toBeVisible();
    expect(screen.queryByRole("region", { name: "Earlier messages" })).toBeNull();
    expect(screen.queryByText("This screen did not open")).toBeNull();
  });

  it("never requests /earlier for an ordinary non-imported thread", async () => {
    await loadMockWorkspace();
    const earlier = gateEarlierFetch();

    render(<ImportedScreen id="t-done" />);

    expect(await screen.findByRole("textbox", { name: "Message Explain how the event log resumes" })).toBeVisible();
    expect(earlier.earlierCalls).toHaveLength(0);
    expect(screen.queryByRole("region", { name: "Earlier messages" })).toBeNull();
    expect(screen.queryByText("This screen did not open")).toBeNull();
  });

  it("paginates provider-imported earlier history cleanly through the mock route", async () => {
    const user = userEvent.setup();
    const mock = installMockFetch();
    mock.threads.push(
      makeTestThread({
        id: "t-provider-imported",
        project_id: "p-app",
        title: "Provider imported thread",
        engine: "claude",
        cwd: "/Users/dev/code/orbyn-engineering-app",
        imported_at: "2026-11-21T10:00:00Z",
        source: undefined,
      }),
    );
    await Promise.all([useWorkspace.getState().refreshAll({ quick: true }), useWorkspace.getState().refreshEngines()]);

    render(<ImportedScreen id="t-provider-imported" />);

    expect(await screen.findByText("Claude Code · 6 earlier messages")).toBeVisible();
    expect(screen.getByText("Imported 21 Nov · continues in Orbyn")).toBeVisible();
    expect(screen.getByText("The logout page redirects back to itself in a loop.")).toBeVisible();

    await user.click(screen.getByRole("button", { name: "Show earlier" }));
    expect(await screen.findByText("Earlier still: the first report of the loop.")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Show earlier" })).toBeNull();
    expect(screen.queryByText("This screen did not open")).toBeNull();
  });
});
