import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { PullRequest, Thread } from "../../../../api/types";
import { useConnection } from "../../../../product/state/connection";
import { useThreadPulls } from "../../../pulls";
import {
  createPullsServer,
  jsonResponse,
  makePull,
  type FakePullsServer,
} from "../../../pulls/detail/support/fakePullsServer";
import { PullsRow } from "../PullChip";

const thread = { id: "t1", project_id: "p1" } as Thread;

const pull = (number: number, over: Partial<PullRequest> = {}): PullRequest =>
  makePull({
    number,
    title: `Pull ${number}`,
    url: `https://github.com/acme/orbyn/pull/${number}`,
    head: `feat/${number}`,
    author: "ada",
    ...over,
  });

let server: FakePullsServer;

beforeEach(() => {
  useThreadPulls.setState({ byThread: {} });
  useConnection.setState({ offline: false, serviceDown: false });
  server = createPullsServer();
});

afterEach(() => {
  useThreadPulls.setState({ byThread: {} });
});

describe("PullsRow states and error wrapping", () => {
  it("renders online failure with status before Try again in reading order and non-splitting CSS wrap rules", async () => {
    server.networkError("GET", "/api/threads/t1/pulls");
    const { container } = render(<PullsRow thread={thread} />);
    const status = await screen.findByText("The host didn’t answer");
    const retry = screen.getByRole("button", { name: "Try again" });
    const drow = container.querySelector(".drow")!;
    expect(drow.querySelector(".dmain-wrap .dhead .dl")).toHaveTextContent("Pull requests");
    const tail = drow.querySelector(".dmain-wrap .dtail")!;
    expect(tail.contains(status)).toBe(true);
    expect(tail.contains(retry)).toBe(true);
    expect(status.compareDocumentPosition(retry) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();

    const detailsCss = readFileSync(join(process.cwd(), "src/styles/detailsCard.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
    expect(detailsCss).toMatch(/\.drow \.dmain-wrap\s*\{[^}]*flex-wrap:\s*wrap/);
    expect(detailsCss).toMatch(/\.drow \.dtail\s*\{[^}]*flex:\s*1 0 auto;[^}]*max-width:\s*100%/);
    const workflowCss = readFileSync(join(process.cwd(), "src/features/panels/strip/panelWorkflow.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
    expect(workflowCss).toMatch(/\.context \.details-panel \.drow \.dv \.row1 > \*\s*\{[^}]*white-space:\s*normal;[^}]*overflow-wrap:\s*break-word/);
    expect(workflowCss).toMatch(/\.context \.details-panel \.drow \.dv \.mono,\s*\.context \.details-panel \.drow \.dv small:not\(\.wrap\)\s*\{[^}]*overflow-wrap:\s*anywhere/);
  });

  it("renders offline state without Try again", async () => {
    server.networkError("GET", "/api/threads/t1/pulls");
    act(() => useConnection.setState({ offline: true }));
    render(<PullsRow thread={thread} />);
    expect(await screen.findByText("Offline")).toBeInTheDocument();
    expect(screen.getByText("Pull requests")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Try again" })).not.toBeInTheDocument();
  });

  it("renders empty state with No pull request yet and Link by number", async () => {
    server.on("GET", "/api/threads/t1/pulls", () => jsonResponse([]));
    render(<PullsRow thread={thread} />);
    expect(await screen.findByText("No pull request yet")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Link by number" })).toBeInTheDocument();
  });

  it("renders single and multiple populated pull request states", async () => {
    server.on("GET", "/api/threads/t1/pulls", () => jsonResponse([pull(142)]));
    const view = render(<PullsRow thread={thread} />);
    const single = await screen.findByRole("button", { name: "Pull requests" });
    expect(single).toHaveTextContent("#142");
    expect(single).toHaveTextContent("Open");

    view.unmount();
    useThreadPulls.setState({ byThread: {} });
    server.on("GET", "/api/threads/t1/pulls", () => jsonResponse([pull(1), pull(2), pull(3)]));
    render(<PullsRow thread={thread} />);
    expect(await screen.findByRole("button", { name: "Pull requests" })).toHaveTextContent("3 pull requests");
  });

  it("preserves focus on repeated failure, restores focus on subsequent keyboard recovery, and preserves deliberate focus move", async () => {
    let calls = 0;
    let releasePending: ((response: Response) => void) | null = null;
    server.on("GET", "/api/threads/t1/pulls", () => {
      calls += 1;
      if (calls <= 2) return Promise.reject(new TypeError("Failed to fetch"));
      if (calls === 3) {
        return new Promise<Response>((resolve) => {
          releasePending = resolve;
        });
      }
      return jsonResponse([pull(142)]);
    });

    const user = userEvent.setup();
    const view = render(
      <>
        <PullsRow thread={thread} />
        <button type="button">Outside target</button>
      </>,
    );

    const retry = await screen.findByRole("button", { name: "Try again" });
    retry.focus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(calls).toBe(2));
    expect(screen.getByRole("button", { name: "Try again" })).toHaveFocus();

    await user.keyboard("{Enter}");
    await waitFor(() => expect(releasePending).not.toBeNull());
    const outside = screen.getByRole("button", { name: "Outside target" });
    outside.focus();
    await act(async () => {
      releasePending!(jsonResponse([pull(142)]));
    });
    await screen.findByRole("button", { name: "Pull requests" });
    expect(outside).toHaveFocus();

    view.unmount();
    useThreadPulls.setState({ byThread: {} });
    calls = 0;
    server.on("GET", "/api/threads/t1/pulls", () => {
      calls += 1;
      if (calls <= 2) return Promise.reject(new TypeError("Failed to fetch"));
      return jsonResponse([pull(142)]);
    });
    render(<PullsRow thread={thread} />);
    const firstRetry = await screen.findByRole("button", { name: "Try again" });
    firstRetry.focus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(calls).toBe(2));
    expect(screen.getByRole("button", { name: "Try again" })).toHaveFocus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(screen.getByRole("button", { name: "Pull requests" })).toHaveFocus());
  });

  it("restores focus to the empty-row action on keyboard retry recovery when zero pull requests exist", async () => {
    let calls = 0;
    server.on("GET", "/api/threads/t1/pulls", () => {
      calls += 1;
      if (calls === 1) return Promise.reject(new TypeError("Failed to fetch"));
      return jsonResponse([]);
    });

    const user = userEvent.setup();
    render(<PullsRow thread={thread} />);
    const retry = await screen.findByRole("button", { name: "Try again" });
    retry.focus();
    await user.keyboard("{Enter}");
    await waitFor(() => expect(screen.getByRole("button", { name: "Link by number" })).toHaveFocus());
  });
});
