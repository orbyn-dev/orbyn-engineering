import { createElement } from "react";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeAll, beforeEach, expect, vi } from "vitest";
import { useConnection } from "../../../../product/state/connection";
import { installMockFetch } from "../../../../test-support";
import { useWrites } from "../../writes/store";
import { NeedsYouInbox, resetInboxContinuity } from "../NeedsYouInbox";

type MockApi = ReturnType<typeof installMockFetch>;

export interface NeedsYouTestContext {
  mock: MockApi;
}

export function setupNeedsYouTest(options: { crewPreview?: boolean; resetContinuity?: boolean } = {}): NeedsYouTestContext {
  const ctx = {} as NeedsYouTestContext;
  beforeAll(async () => {
    installMockFetch();
    await import("../../../../app/App");
    // App's first import is the cold module graph of the whole app; under a full-suite run it passes the 10 s default hook timeout.
  }, 60_000);
  beforeEach(() => {
    if (options.resetContinuity) resetInboxContinuity();
    ctx.mock = installMockFetch();
    useConnection.setState(options.crewPreview !== undefined ? { remote: false, crewPreview: options.crewPreview } : { remote: false });
    useWrites.setState({ ops: {} });
    window.location.hash = "";
    window.localStorage.clear();
  });
  return ctx;
}

export const posts = () => vi.mocked(fetch).mock.calls.filter(([, init]) => init?.method === "POST");

export async function openInboxRow(mock: MockApi, scenario: "crew" | `crew-${string}`, kind: string) {
  mock.reset(scenario);
  const user = userEvent.setup();
  const view = render(createElement(NeedsYouInbox));
  const list = await screen.findByRole("list", { name: "Needs you" });
  const row = await waitFor(() => {
    const found = within(list).queryAllByRole("listitem").find((one) => one.getAttribute("data-kind") === kind);
    expect(found).toBeDefined();
    return found!;
  });
  return { user, list, row, view };
}

export async function openInboxRows(mock: MockApi, scenario: "crew" | `crew-${string}`, kind: string, count: number) {
  mock.reset(scenario);
  const user = userEvent.setup();
  const view = render(createElement(NeedsYouInbox));
  const list = await screen.findByRole("list", { name: "Needs you" });
  const rows = await waitFor(() => {
    const found = within(list).queryAllByRole("listitem").filter((one) => one.getAttribute("data-kind") === kind);
    expect(found).toHaveLength(count);
    return found;
  });
  return { user, list, rows, view };
}
