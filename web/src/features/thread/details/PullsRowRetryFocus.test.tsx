import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { Thread } from "../../../api/types";
import { useConnection } from "../../../product/state/connection";
import { setViewportWidth } from "../../../test-support";
import { useThreadPulls } from "../../pulls";
import {
  createPullsServer,
  jsonResponse,
  makePull,
  type FakePullsServer,
} from "../../pulls/detail/support/fakePullsServer";
import { PullsRow } from "../header/PullChip";

const thread = { id: "t1", project_id: "p1" } as Thread;

const recoveredPull = makePull({
  number: 42,
  title: "Synthetic invoice export review",
  url: "https://github.com/acme/orbyn/pull/42",
  head: "feat/invoice-export",
  author: "ada",
});

let server: FakePullsServer;

beforeEach(() => {
  useThreadPulls.setState({ byThread: {} });
  useConnection.setState({ offline: false, serviceDown: false });
  server = createPullsServer();
});

afterEach(() => {
  useThreadPulls.setState({ byThread: {} });
  setViewportWidth(1200);
});

describe("PullsRow retry focus recovery (UX-541)", () => {
  it.each([390, 1400])(
    "restores focus to the Pull requests disclosure button after successful keyboard retry at %d px",
    async (width) => {
      setViewportWidth(width);
      let shouldFail = true;
      server.on("GET", "/api/threads/t1/pulls", () => {
        if (shouldFail) return Promise.reject(new TypeError("Failed to fetch"));
        return jsonResponse([recoveredPull]);
      });

      const user = userEvent.setup();
      render(<PullsRow thread={thread} />);

      const retry = await screen.findByRole("button", { name: "Try again" });
      retry.focus();
      expect(document.activeElement).toBe(retry);

      shouldFail = false;
      await user.keyboard("{Enter}");
      const disclosure = await screen.findByRole("button", { name: "Pull requests" });
      await waitFor(() => expect(document.activeElement).toBe(disclosure));
    },
  );

  it("preserves deliberate focus moved elsewhere while pull request retry is loading", async () => {
    let shouldFail = true;
    let releaseRetry: ((response: Response) => void) | null = null;
    server.on("GET", "/api/threads/t1/pulls", () => {
      if (shouldFail) return Promise.reject(new TypeError("Failed to fetch"));
      return new Promise<Response>((resolve) => {
        releaseRetry = resolve;
      });
    });

    const user = userEvent.setup();
    render(
      <>
        <PullsRow thread={thread} />
        <button type="button">Other details action</button>
      </>,
    );

    const retry = await screen.findByRole("button", { name: "Try again" });
    retry.focus();
    shouldFail = false;
    await user.keyboard("{Enter}");
    await waitFor(() => expect(releaseRetry).not.toBeNull());

    const other = screen.getByRole("button", { name: "Other details action" });
    other.focus();
    expect(document.activeElement).toBe(other);

    await act(async () => {
      releaseRetry!(jsonResponse([recoveredPull]));
    });
    await screen.findByRole("button", { name: "Pull requests" });
    expect(document.activeElement).toBe(other);
  });

  it("moves focus to the empty-row action when a successful retry finds zero pull requests", async () => {
    let shouldFail = true;
    server.on("GET", "/api/threads/t1/pulls", () => {
      if (shouldFail) return Promise.reject(new TypeError("Failed to fetch"));
      return jsonResponse([]);
    });

    const user = userEvent.setup();
    render(<PullsRow thread={thread} />);

    const retry = await screen.findByRole("button", { name: "Try again" });
    retry.focus();
    shouldFail = false;
    await user.keyboard("{Enter}");

    const linkAction = await screen.findByRole("button", { name: "Link by number" });
    await waitFor(() => expect(document.activeElement).toBe(linkAction));
  });
});
