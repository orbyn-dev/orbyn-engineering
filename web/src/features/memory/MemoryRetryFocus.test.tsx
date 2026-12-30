import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../api/client";
import type { MemoryEntry } from "../../generated/MemoryEntry";
import type { MemoryList } from "../../generated/MemoryList";
import { useConnection } from "../../product/state/connection";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { auditA11y } from "../crew/shared/a11yAudit.test-support";
import { MemoryPage, MemoryView, type MemoryViewProps } from "./index";

const PROJECTS = [
  { id: "p1", name: "orbyn-engineering", path: "/code/orbyn", trusted: true, is_git: true, created_at: "2026-01-01T00:00:00Z", managed: false, scratch: false },
];

const makeEntry = (patch: Partial<MemoryEntry> = {}): MemoryEntry => ({
  id: "mem-1", title: "Use vitest-remote on Mac", lesson: "Verify Memory focus recovery.", why: "Prevent focus loss.",
  scope: "project", project_id: "p1", saved_by: "user", status: "approved",
  created_at: "2026-12-05T10:00:00Z", updated_at: "2026-12-05T10:00:00Z", checked_at: "2026-12-06T09:00:00Z", ...patch,
});
const jsonResponse = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
const emptyList = (): MemoryList => ({ entries: [], pending_count: 0, total_count: 0, mcp_running: true });
const populatedList = (entries: MemoryEntry[]): MemoryList => ({
  entries, pending_count: entries.filter((e) => e.status === "pending").length, total_count: entries.length, mcp_running: true,
});
function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((res) => { resolve = res; });
  return { promise, resolve };
}
function mockMemoryErrorThen(...responses: Array<Promise<Response>>) {
  const fetchMock = vi.fn().mockResolvedValueOnce(jsonResponse({ code: "http_error", message: "Database locked" }, 503));
  for (const r of responses) fetchMock.mockImplementationOnce(() => r);
  vi.stubGlobal("fetch", fetchMock);
  return fetchMock;
}
async function renderOnError() {
  const user = userEvent.setup();
  const rendered = render(<MemoryPage />);
  expect(await screen.findByText("Couldn't load memory")).toBeVisible();
  return { user, retry: screen.getByRole("button", { name: "Retry" }), ...rendered };
}
async function enterRetryUntilLoading(user: ReturnType<typeof userEvent.setup>, retry: HTMLElement) {
  retry.focus();
  await user.keyboard("{Enter}");
  await waitFor(() => expect(screen.queryByRole("button", { name: "Retry" })).toBeNull());
}
const resolveWith = (pending: ReturnType<typeof deferred<Response>>, body: unknown, status = 200) =>
  act(async () => { pending.resolve(jsonResponse(body, status)); await pending.promise; });

function expectHeadingFocused(scrollIntoView: ReturnType<typeof vi.spyOn>, name: "Saved memories" | "Needs you" = "Saved memories") {
  const heading = screen.getByRole("heading", { level: 2, name });
  expect(heading).toHaveFocus();
  expect(heading).toHaveAttribute("tabindex", "-1");
  expect(heading).not.toHaveAttribute("data-page-title");
  expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest", inline: "nearest" });
  expect(scrollIntoView.mock.instances.at(-1)).toBe(heading);
}

const baseViewProps = (overrides: Partial<MemoryViewProps> = {}): MemoryViewProps => ({
  data: null, loading: false, error: new ApiFailure("http_error", "Database locked", 503), offline: false,
  scope: "all", search: "", projects: [{ id: "p1", name: "orbyn-engineering" }], selectedProjectId: "p1",
  selectedEntry: null, forgettingEntry: null, addingOpen: false,
  onScopeChange: vi.fn(), onProjectChange: vi.fn(), onSearchChange: vi.fn(), onSelectEntry: vi.fn(),
  onOpenAdd: vi.fn(), onRequestForget: vi.fn(), onRetry: vi.fn(),
  onCreate: vi.fn().mockResolvedValue(undefined), onUpdate: vi.fn().mockResolvedValue(undefined),
  onApprove: vi.fn().mockResolvedValue(undefined), onDiscard: vi.fn().mockResolvedValue(undefined),
  onConfirmForget: vi.fn().mockResolvedValue(undefined), ...overrides,
});

function withScrollSpy(fn: (scrollIntoView: ReturnType<typeof vi.spyOn>) => Promise<void>) {
  return async () => {
    const scrollIntoView = vi.spyOn(Element.prototype, "scrollIntoView").mockImplementation(() => undefined);
    try { await fn(scrollIntoView); } finally { scrollIntoView.mockRestore(); }
  };
}

beforeEach(() => {
  window.history.replaceState(null, "", "#/memory");
  useWorkspace.setState({ projects: { data: PROJECTS, error: null, loading: false } });
  useConnection.setState({ offline: false, serviceDown: false });
  useUi.setState({ toasts: [], panelOpen: false, panelTab: null });
});
afterEach(() => { vi.restoreAllMocks(); });

describe("MemoryPage Retry focus recovery (UX-703)", () => {
  it("moves focus to Saved memories on keyboard Retry -> empty list, survives Chromium pre-removal blur, and keeps Tab order", withScrollSpy(async (scrollIntoView) => {
    const pending = deferred<Response>();
    mockMemoryErrorThen(pending.promise);
    const { user, retry, container } = await renderOnError();
    const search = screen.getByRole("searchbox", { name: "Search memory" });
    search.focus();
    await user.tab();
    expect(retry).toHaveFocus();

    const errorWrapper = retry.closest("[role='alert']")!.parentElement!;
    const parent = errorWrapper.parentNode!;
    const origRemoveChild = parent.removeChild.bind(parent);
    let sawPreRemovalBlur = false;
    const removeSpy = vi.spyOn(parent, "removeChild").mockImplementation(<T extends Node>(child: T): T => {
      if ((child as Node) === errorWrapper) {
        sawPreRemovalBlur = true;
        retry.blur();
        expect(retry.isConnected).toBe(true);
        expect(document.activeElement).toBe(document.body);
      }
      return origRemoveChild(child);
    });
    try {
      await user.keyboard("{Enter}");
      await waitFor(() => expect(screen.queryByRole("button", { name: "Retry" })).toBeNull());
    } finally { removeSpy.mockRestore(); }
    expect(sawPreRemovalBlur).toBe(true);

    scrollIntoView.mockClear();
    await resolveWith(pending, emptyList());
    expect(await screen.findByText("No memories yet")).toBeVisible();
    expectHeadingFocused(scrollIntoView, "Saved memories");
    expect(auditA11y(container)).toEqual([]);
    await user.tab();
    expect(screen.getByRole("button", { name: "Add memory" })).toHaveFocus();
    await user.tab({ shift: true });
    expect(search).toHaveFocus();
  }));

  it("moves focus to Saved memories on pointer Retry -> empty list and survives WebKit click blur", withScrollSpy(async (scrollIntoView) => {
    const [first, second] = [deferred<Response>(), deferred<Response>()];
    mockMemoryErrorThen(first.promise);
    const { user, retry, unmount } = await renderOnError();
    scrollIntoView.mockClear();
    await user.click(retry);
    await resolveWith(first, emptyList());
    expect(await screen.findByText("No memories yet")).toBeVisible();
    expectHeadingFocused(scrollIntoView, "Saved memories");
    unmount();

    mockMemoryErrorThen(second.promise);
    const secondView = await renderOnError();
    secondView.retry.focus();
    act(() => {
      secondView.retry.dispatchEvent(Object.assign(new MouseEvent("pointerdown", { bubbles: true, cancelable: true, button: 0 }), { pointerType: "mouse" }));
      secondView.retry.blur();
      expect(document.activeElement).toBe(document.body);
      secondView.retry.click();
    });
    scrollIntoView.mockClear();
    await resolveWith(second, emptyList());
    expect(await screen.findByText("No memories yet")).toBeVisible();
    expectHeadingFocused(scrollIntoView, "Saved memories");
  }));

  it("moves focus to Saved memories or Needs you heading on Retry -> populated list with sensible Tab order", withScrollSpy(async (scrollIntoView) => {
    const savedPending = deferred<Response>();
    mockMemoryErrorThen(savedPending.promise);
    const firstView = await renderOnError();
    await enterRetryUntilLoading(firstView.user, firstView.retry);
    scrollIntoView.mockClear();
    await resolveWith(savedPending, populatedList([makeEntry({ id: "m1", title: "Saved entry" })]));
    expect(await screen.findByText("Saved entry")).toBeVisible();
    expectHeadingFocused(scrollIntoView, "Saved memories");
    await firstView.user.tab();
    expect(screen.getByRole("button", { name: /Saved entry/ })).toHaveFocus();
    firstView.unmount();

    const pendingEntry = deferred<Response>();
    mockMemoryErrorThen(pendingEntry.promise);
    const secondView = await renderOnError();
    secondView.retry.focus();
    await secondView.user.keyboard(" ");
    scrollIntoView.mockClear();
    await resolveWith(pendingEntry, populatedList([
      makeEntry({ id: "p1", title: "Pending suggestion", status: "pending" }),
      makeEntry({ id: "m2", title: "Saved entry 2", status: "approved" }),
    ]));
    expect(await screen.findByText("Pending suggestion")).toBeVisible();
    expectHeadingFocused(scrollIntoView, "Needs you");
    await secondView.user.tab();
    expect(screen.getByRole("button", { name: /^Pending suggestion/ })).toHaveFocus();
  }));

  it("keeps Retry focused across repeated failures and moves focus on eventual empty recovery", withScrollSpy(async (scrollIntoView) => {
    const [secondAttempt, thirdAttempt] = [deferred<Response>(), deferred<Response>()];
    mockMemoryErrorThen(secondAttempt.promise, thirdAttempt.promise);
    const { user, retry } = await renderOnError();
    await enterRetryUntilLoading(user, retry);

    scrollIntoView.mockClear();
    await resolveWith(secondAttempt, { code: "http_error", message: "Still locked" }, 503);
    const retryAgain = await screen.findByRole("button", { name: "Retry" });
    expect(retryAgain).toHaveFocus();
    expect(scrollIntoView).toHaveBeenLastCalledWith({ block: "nearest", inline: "nearest" });
    expect(scrollIntoView.mock.instances.at(-1)).toBe(retryAgain);

    await user.keyboard(" ");
    await waitFor(() => expect(screen.queryByRole("button", { name: "Retry" })).toBeNull());
    scrollIntoView.mockClear();
    await resolveWith(thirdAttempt, emptyList());
    expect(await screen.findByText("No memories yet")).toBeVisible();
    expectHeadingFocused(scrollIntoView, "Saved memories");
  }));

  it("never steals focus when the user deliberately moves focus or clicks background during an in-flight retry", withScrollSpy(async (scrollIntoView) => {
    const first = deferred<Response>();
    mockMemoryErrorThen(first.promise);
    const firstView = await renderOnError();
    await enterRetryUntilLoading(firstView.user, firstView.retry);
    const search = screen.getByRole("searchbox", { name: "Search memory" });
    await firstView.user.click(search);
    expect(search).toHaveFocus();
    scrollIntoView.mockClear();
    await resolveWith(first, emptyList());
    expect(await screen.findByText("No memories yet")).toBeVisible();
    expect(search).toHaveFocus();
    expect(scrollIntoView).not.toHaveBeenCalled();
    firstView.unmount();

    const second = deferred<Response>();
    mockMemoryErrorThen(second.promise);
    const secondView = await renderOnError();
    await enterRetryUntilLoading(secondView.user, secondView.retry);
    await secondView.user.click(secondView.container.querySelector(".mem-head") as HTMLElement);
    expect(document.activeElement).toBe(document.body);
    scrollIntoView.mockClear();
    await resolveWith(second, emptyList());
    expect(await screen.findByText("No memories yet")).toBeVisible();
    expect(document.activeElement).toBe(document.body);
    expect(scrollIntoView).not.toHaveBeenCalled();
  }));

  it("preserves focus across OS window blur + blur flush, hasFocus=false resolution, and non-blurring outside pointerdown", withScrollSpy(async (scrollIntoView) => {
    const hasFocusSpy = vi.spyOn(document, "hasFocus").mockReturnValue(true);
    try {
      const props = baseViewProps();
      const { rerender, unmount } = render(<MemoryView {...props} />);
      const viewRetry = screen.getByRole("button", { name: "Retry" });
      viewRetry.focus();
      hasFocusSpy.mockReturnValue(false);
      window.dispatchEvent(new FocusEvent("blur"));
      act(() => { viewRetry.blur(); });
      await act(async () => {});
      expect(document.activeElement).toBe(document.body);
      scrollIntoView.mockClear();
      rerender(<MemoryView {...props} error={null} data={emptyList()} />);
      expectHeadingFocused(scrollIntoView, "Saved memories");
      unmount();

      hasFocusSpy.mockReturnValue(true);
      const pending = deferred<Response>();
      mockMemoryErrorThen(pending.promise);
      const { user, retry, container } = await renderOnError();
      retry.focus();
      const bg = container.querySelector(".mem-head") as HTMLElement;
      const fireDown = (button: number, pointerType: string) =>
        bg.dispatchEvent(Object.assign(new MouseEvent("pointerdown", { bubbles: true, cancelable: true, button }), { pointerType }));
      act(() => { fireDown(2, "mouse"); fireDown(0, "touch"); fireDown(0, "mouse"); });
      expect(retry).toHaveFocus();
      await enterRetryUntilLoading(user, retry);
      hasFocusSpy.mockReturnValue(false);
      scrollIntoView.mockClear();
      await resolveWith(pending, emptyList());
      expect(await screen.findByText("No memories yet")).toBeVisible();
      expectHeadingFocused(scrollIntoView, "Saved memories");
    } finally { hasFocusSpy.mockRestore(); }
  }));

  it("does not steal focus after a deliberate programmatic Retry.blur() while mounted", withScrollSpy(async (scrollIntoView) => {
    const props = baseViewProps();
    const { rerender } = render(<MemoryView {...props} />);
    const retry = screen.getByRole("button", { name: "Retry" });
    retry.focus();
    act(() => { retry.blur(); });
    await act(async () => {});
    expect(document.activeElement).toBe(document.body);
    scrollIntoView.mockClear();
    rerender(<MemoryView {...props} error={null} data={emptyList()} />);
    expect(screen.getByText("No memories yet")).toBeVisible();
    expect(document.activeElement).toBe(document.body);
    expect(scrollIntoView).not.toHaveBeenCalled();
  }));
});
