import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../../api/client";
import { pullsApi } from "../../../../api/pulls";
import { dataChanged } from "../../../../api/shell";
import type { PullDetailsResponse, PullList, PullListEntry } from "../../../../api/types";
import { startDataRefresh } from "../../../../lib/dataRefresh";
import { forgetKept } from "../../../../lib/keptData";
import { useConnection } from "../../../../product/state/connection";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { setViewportWidth } from "../../../../test-support";
import { PullsPage } from "../PullsPage";

const BASE_CSS = readFileSync(join(process.cwd(), "src/styles/base.css"), "utf8");
function deferred<T>() {
  let resolve!: (value: T) => void, reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => { resolve = res; reject = rej; });
  return { promise, resolve, reject };
}

const makeEntry = (number: number): PullListEntry => ({
  project_id: "p",
  pull: {
    number, title: `Pull ${number}`, url: `https://github.com/o/r/pull/${number}`, state: "open",
    draft: false, labels: [], head: `feat/${number}`, base: "main", author: "riley", updated_at: null,
    review_state: null, checks_state: "pass", checks: { total: 2, passing: 2, failing: 0, running: 0, failing_names: [] },
  },
});

const detailsPayload: PullDetailsResponse = {
  details: [
    { project_id: "p", number: 1, requested_reviewers: [{ name: "sam", kind: "user" }], comment_count: 4, viewer_review_state: "commented" } as PullDetailsResponse["details"][number],
    { project_id: "p", number: 2, requested_reviewers: [], comment_count: 1, viewer_review_state: "none" } as PullDetailsResponse["details"][number],
  ],
  paused: [],
};
const signedInForge = { id: "github", name: "GitHub", program: "gh", installed: true, version: null, signed_in: true, enabled: true, accounts: ["me"], viewer: "me", problem: null };

async function renderFailedDetailsTable(width = 1400) {
  setViewportWidth(width);
  const detailsSpy = vi.spyOn(pullsApi, "details");
  detailsSpy.mockClear();
  detailsSpy.mockRejectedValueOnce(new ApiFailure("bad_gateway", "details down", 502));
  const pend = () => { const d = deferred<PullDetailsResponse>(); detailsSpy.mockImplementationOnce(() => d.promise); return d; };
  const user = userEvent.setup();
  render(<PullsPage initialView="table" />);
  await screen.findByText("Pull 1");
  return { user, detailsSpy, pend, retry: await screen.findByRole("button", { name: "Retry loading details" }) };
}

async function resolveDetails(pending: ReturnType<typeof deferred<PullDetailsResponse>>) {
  await act(async () => { pending.resolve(detailsPayload); await pending.promise; });
  await waitFor(() => expect(screen.queryByRole("button", { name: "Retry loading details" })).toBeNull());
}

async function rejectDetails(pending: ReturnType<typeof deferred<PullDetailsResponse>>) {
  await act(async () => { pending.reject(new ApiFailure("bad_gateway", "still down", 502)); await pending.promise.catch(() => undefined); });
}

async function withPreRemovalBlur(retry: HTMLElement, trigger: () => Promise<void>) {
  const wrapper = retry.parentElement!, parent = wrapper.parentNode!, origRemoveChild = parent.removeChild.bind(parent);
  let sawPreRemovalBlur = false;
  const spy = vi.spyOn(parent, "removeChild").mockImplementation(<T extends Node>(child: T): T => {
    const childNode: Node = child;
    if (childNode === wrapper) { sawPreRemovalBlur = true; retry.blur(); expect(retry.isConnected).toBe(true); expect(document.activeElement).toBe(document.body); }
    return origRemoveChild(child);
  });
  try { await trigger(); } finally { spy.mockRestore(); }
  expect(sawPreRemovalBlur).toBe(true);
}

const dispatchPointerDown = (el: HTMLElement, button: number, pointerType: "mouse" | "touch") =>
  el.dispatchEvent(Object.assign(new MouseEvent("pointerdown", { bubbles: true, cancelable: true, button }), { pointerType }));

beforeEach(() => {
  forgetKept();
  window.location.hash = "#/pulls";
  useConnection.setState({ offline: false, serviceDown: false, crewPreview: false });
  useUi.setState({ toasts: [] });
  useWorkspace.setState({ projects: { status: "ready", data: [{ id: "p", name: "Alpha", path: "/a" }], error: null } } as never);
  vi.spyOn(pullsApi, "list").mockImplementation(async (): Promise<PullList> => ({ pulls: [makeEntry(1), makeEntry(2)], failed: [] }));
  vi.spyOn(pullsApi, "forges").mockResolvedValue([signedInForge]);
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  setViewportWidth(1200);
  useConnection.setState({ offline: false, serviceDown: false, crewPreview: false });
  window.location.hash = "";
});

describe("UX-699 PullsPage Retry loading details focus recovery", () => {
  it.each([["desktop", 1400], ["phone", 390]] as const)(
    "moves focus to Refresh on keyboard retry in %s (%d px) across Chromium pre-removal blur with Tab order and visible focus",
    async (layout, width) => {
      const scrollIntoView = vi.spyOn(Element.prototype, "scrollIntoView").mockImplementation(() => undefined);
      const { user, detailsSpy, pend, retry } = await renderFailedDetailsTable(width);
      const pending = pend();

      retry.focus();
      await withPreRemovalBlur(retry, () => user.keyboard("{Enter}"));
      expect(detailsSpy).toHaveBeenCalledTimes(2);
      expect(detailsSpy.mock.calls[1]?.[0].fresh).toBe(true);

      scrollIntoView.mockClear();
      await resolveDetails(pending);
      expect(screen.getByText("You commented")).toBeInTheDocument();

      const refresh = screen.getByRole("button", { name: "Refresh" });
      expect(refresh).toHaveFocus();
      expect(refresh).toHaveAttribute("data-focus-kept", "true");
      expect(refresh.tabIndex).toBeGreaterThanOrEqual(0);
      expect(BASE_CSS).toMatch(/button:focus-visible[\s\S]*outline:\s*2px solid var\(--color-focus\)/);
      expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest", inline: "nearest" });
      expect(scrollIntoView.mock.instances.at(-1)).toBe(refresh);

      await user.tab();
      expect(screen.getByRole("button", { name: layout === "desktop" ? /^Open · / : "All projects" })).toHaveFocus();
      await user.tab({ shift: true });
      expect(refresh).toHaveFocus();
      await user.tab({ shift: true });
      expect(screen.getByRole(layout === "desktop" ? "button" : "textbox", { name: layout === "desktop" ? "Review gate" : "Search pull requests" })).toHaveFocus();
    },
  );

  it.each([["desktop", 1400], ["phone", 390]] as const)(
    "restores focus to Refresh on pointer click retry in %s (%d px), including WebKit button-click blur",
    async (_layout, width) => {
      const { user, detailsSpy, pend, retry } = await renderFailedDetailsTable(width);
      const [firstRetry, secondRetry] = [pend(), pend()];

      await user.click(retry);
      expect(detailsSpy.mock.calls[1]?.[0].fresh).toBe(true);
      await rejectDetails(firstRetry);

      const remounted = await screen.findByRole("button", { name: "Retry loading details" });
      expect(remounted).toHaveFocus();
      await act(async () => {
        dispatchPointerDown(remounted, 0, "mouse");
        remounted.blur();
        expect(document.activeElement).toBe(document.body);
        remounted.click();
      });

      await resolveDetails(secondRetry);
      expect(screen.getByRole("button", { name: "Refresh" })).toHaveFocus();
    },
  );

  it("keeps focus on a remounted Retry button across repeated failures and moves to Refresh on success", async () => {
    const { user, detailsSpy, pend, retry } = await renderFailedDetailsTable(1400);
    const [secondAttempt, thirdAttempt] = [pend(), pend()];

    retry.focus();
    await user.keyboard("{Enter}");
    expect(screen.queryByRole("button", { name: "Retry loading details" })).toBeNull();
    await rejectDetails(secondAttempt);

    const remounted = await screen.findByRole("button", { name: "Retry loading details" });
    expect(remounted).not.toBe(retry);
    expect(remounted).toHaveFocus();

    await user.keyboard(" ");
    await resolveDetails(thirdAttempt);
    expect(screen.getByRole("button", { name: "Refresh" })).toHaveFocus();
    expect(detailsSpy.mock.calls.slice(1).every(([arg]) => arg.fresh === true)).toBe(true);
  });

  it("respects deliberate focus moves to another control or background during an in-flight retry", async () => {
    const { user, pend, retry } = await renderFailedDetailsTable(1400);
    const [inFlightA, inFlightB, inFlightC] = [pend(), pend(), pend()];

    retry.focus();
    await user.keyboard("{Enter}");
    const search = screen.getByRole("textbox", { name: "Search pull requests" });
    search.focus();
    await rejectDetails(inFlightA);
    const retryAfterA = await screen.findByRole("button", { name: "Retry loading details" });
    expect(search).toHaveFocus();

    retryAfterA.focus();
    await user.keyboard("{Enter}");
    search.focus();
    search.blur();
    await rejectDetails(inFlightB);
    const retryAfterB = await screen.findByRole("button", { name: "Retry loading details" });
    expect(document.activeElement).toBe(document.body);

    retryAfterB.focus();
    await user.keyboard("{Enter}");
    await user.click(document.querySelector<HTMLElement>(".pulls-tb")!);
    await resolveDetails(inFlightC);
    expect(document.activeElement).toBe(document.body);

    cleanup(); forgetKept();
    const freshRender = await renderFailedDetailsTable(1400);
    const inFlightD = freshRender.pend();
    const searchD = screen.getByRole("textbox", { name: "Search pull requests" });
    searchD.focus();
    fireEvent.click(freshRender.retry);
    await resolveDetails(inFlightD);
    expect(searchD).toHaveFocus();
  });

  it("distinguishes OS window blur from deliberate programmatic blur on Retry", async () => {
    const hasFocusSpy = vi.spyOn(document, "hasFocus").mockReturnValue(true);
    try {
      const { user, pend, retry } = await renderFailedDetailsTable(1400);
      const pendingOk = pend();
      retry.focus();
      hasFocusSpy.mockReturnValue(false);
      window.dispatchEvent(new FocusEvent("blur"));
      retry.dispatchEvent(new FocusEvent("blur", { relatedTarget: null }));
      await act(async () => {});

      hasFocusSpy.mockReturnValue(true);
      window.dispatchEvent(new FocusEvent("focus"));
      retry.dispatchEvent(new FocusEvent("focusin", { bubbles: true }));
      retry.focus();
      await user.keyboard("{Enter}");
      hasFocusSpy.mockReturnValue(false);
      window.dispatchEvent(new FocusEvent("blur"));
      await resolveDetails(pendingOk);
      expect(screen.getByRole("button", { name: "Refresh" })).toHaveFocus();

      cleanup(); forgetKept(); hasFocusSpy.mockReturnValue(true);
      const stopRefresh = startDataRefresh();
      try {
        const second = await renderFailedDetailsTable(1400);
        const autoRecover = second.pend();
        second.retry.focus();
        await act(async () => { second.retry.blur(); });
        expect(document.activeElement).toBe(document.body);
        act(() => { dataChanged("pulls"); });
        await waitFor(() => expect(second.detailsSpy).toHaveBeenCalledTimes(2), { timeout: 2000 });
        await resolveDetails(autoRecover);
        expect(document.activeElement).toBe(document.body);
      } finally { stopRefresh(); }
    } finally { hasFocusSpy.mockRestore(); }
  });

  it("preserves focus recovery after non-blurring right-click and touch outside pointerdown", async () => {
    const { user, pend, retry } = await renderFailedDetailsTable(1400);
    const pending = pend();
    retry.focus();
    const heading = screen.getByRole("heading", { name: "Pull requests" });
    act(() => { dispatchPointerDown(heading, 2, "mouse"); dispatchPointerDown(heading, 0, "touch"); dispatchPointerDown(heading, 0, "mouse"); });
    expect(retry).toHaveFocus();

    await user.keyboard("{Enter}");
    act(() => { dispatchPointerDown(heading, 2, "mouse"); dispatchPointerDown(heading, 0, "touch"); });
    await resolveDetails(pending);
    expect(screen.getByRole("button", { name: "Refresh" })).toHaveFocus();
  });

  it("survives Chromium pre-removal blur on background refresh and clears ownership on synchronous pre-commit blur", async () => {
    const stopRefresh = startDataRefresh();
    try {
      const { detailsSpy, pend, retry } = await renderFailedDetailsTable(1400);
      const autoRecover = pend();
      retry.focus();
      await withPreRemovalBlur(retry, async () => {
        act(() => { dataChanged("pulls"); });
        await waitFor(() => expect(detailsSpy).toHaveBeenCalledTimes(2), { timeout: 2000 });
      });
      await resolveDetails(autoRecover);
      expect(screen.getByRole("button", { name: "Refresh" })).toHaveFocus();
    } finally { stopRefresh(); }

    cleanup(); forgetKept();
    const { retry: retryBeforeResize } = await renderFailedDetailsTable(1400);
    retryBeforeResize.focus();
    act(() => { retryBeforeResize.blur(); setViewportWidth(390); });
    expect(document.activeElement).toBe(document.body);
  });
});
