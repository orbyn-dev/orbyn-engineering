import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { installMockFetch } from "../../../test-support";
import { followShell, shellStreamLive } from "../../../api/shell";
import { resetStreamHub } from "../../../api/streamHub";
import { accountApi } from "../api";
import { announceAccountChange } from "../changes";
import { AccountSection } from "../AccountSection";
import { ApprovalCard } from "../ApprovalCard";
import { ApprovalRequests } from "../ApprovalRequests";

let mock: MockApi;
const stops: (() => void)[] = [];
const PASSWORD = "correct horse battery";
const encoder = new TextEncoder();

beforeEach(() => {
  mock = installMockFetch();
});
afterEach(() => {
  stops.splice(0).forEach((stop) => stop());
  vi.useRealTimers();
  vi.restoreAllMocks();
  resetStreamHub();
});

/** A live window stream: subscribes succeed and frames can be pushed to a named topic. */
function liveWindowStream() {
  resetStreamHub();
  const previous = globalThis.fetch;
  const subscriptions: string[] = [];
  let send: (frame: unknown) => void = () => undefined;
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
    if (input === "/api/stream") {
      const body = new ReadableStream<Uint8Array>({
        start(controller) {
          send = (frame) => controller.enqueue(encoder.encode(`data: ${JSON.stringify(frame)}\n\n`));
          init?.signal?.addEventListener("abort", () => controller.error(new DOMException("Aborted", "AbortError")));
          send({ stream_id: "st1", version: 1 });
        },
      });
      return new Response(body, { status: 200 });
    }
    if (init?.method === "POST" && input.endsWith("/subscribe")) {
      subscriptions.push((JSON.parse(String(init.body)) as { topic: string }).topic);
      return new Response(null, { status: 204 });
    }
    if (init?.method === "POST" && input.endsWith("/unsubscribe")) return new Response(null, { status: 204 });
    return previous(input, init);
  }));
  return {
    subscriptions,
    push: (topic: string, event: unknown) => send({ topic, seq: null, event }),
    close: (topic: string) => send({ topic, control: "closed", reason: "unavailable" }),
  };
}

describe("the window stream", () => {
  it("follows account-approval while it is live instead of polling every 2 s", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const stream = liveWindowStream();
    const poll = vi.spyOn(accountApi, "pollApproval").mockResolvedValue({ state: "waiting", expires_in_secs: 600 });
    render(<ApprovalCard approval={{ state: "waiting", expires_in_secs: 600 }} onChanged={() => undefined} onBack={() => undefined} />);
    await waitFor(() => expect(stream.subscriptions).toContain("account-approval"));
    await act(async () => { await vi.advanceTimersByTimeAsync(2500); });
    expect(poll).not.toHaveBeenCalled();
    act(() => stream.push("account-approval", { state: "enter_digits", expires_in_secs: 590 }));
    expect(await screen.findByText("Type the digits from your other device")).toBeVisible();
  });

  it("follows account-approvals while live, then polls again once the topic closes", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    mock.reset("account");
    await fetch("/api/account/sign-in", { method: "POST", body: JSON.stringify({ email: "dev@example.com", password: PASSWORD }) });
    const stream = liveWindowStream();
    const approvals = vi.spyOn(accountApi, "approvals");
    render(<ApprovalRequests />);
    expect(await screen.findByRole("listitem", { name: "iPad asks to sign in" })).toBeVisible();
    await waitFor(() => expect(stream.subscriptions).toContain("account-approvals"));
    approvals.mockClear();
    await act(async () => { await vi.advanceTimersByTimeAsync(6000); });
    expect(approvals).not.toHaveBeenCalled();
    act(() => stream.push("account-approvals", [
      { id: "req-phone", device_name: "Pixel", app: "engineering", near: null, asked_at: new Date().toISOString(), allowed: false, expires_in_secs: 0 },
    ]));
    expect(await screen.findByRole("listitem", { name: "Pixel asks to sign in" })).toBeVisible();
    expect(screen.queryByRole("listitem", { name: "iPad asks to sign in" })).toBeNull();
    mock.setAccount({ dropIncoming: "req-ipad" });
    act(() => stream.close("account-approvals"));
    await act(async () => { await vi.advanceTimersByTimeAsync(0); });
    await act(async () => { await vi.advanceTimersByTimeAsync(5100); });
    await waitFor(() => expect(screen.queryByRole("listitem", { name: "Pixel asks to sign in" })).toBeNull());
  });

  it("stops the first-sync poll while the shell stream is live, and an account event shows the summary", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    stops.push(followShell(() => undefined));
    await waitFor(() => expect(shellStreamLive()).toBe(true));
    mock.reset("account");
    await fetch("/api/account/sign-in", { method: "POST", body: JSON.stringify({ email: "connect@example.com", password: PASSWORD }) });
    const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
    render(<AccountSection />);
    const choice = await screen.findByRole("dialog", { name: "Sync your settings?" });
    await user.click(within(choice).getByRole("button", { name: "Connect" }));
    expect(await screen.findByRole("dialog", { name: "Connecting your settings" })).toBeVisible();
    await act(async () => { await vi.advanceTimersByTimeAsync(5000); });
    expect(screen.getByRole("dialog", { name: "Connecting your settings" })).toBeVisible();
    expect(screen.queryByRole("dialog", { name: "Settings connected" })).toBeNull();
    act(() => announceAccountChange());
    expect(await screen.findByRole("dialog", { name: "Settings connected" })).toBeVisible();
  });
});
