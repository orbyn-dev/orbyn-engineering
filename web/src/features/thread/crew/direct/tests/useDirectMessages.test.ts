import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { directMessageFor, json } from "../../support/directComposerHarness";
import { useDirectMessages } from "../useDirectMessages";

function delivery(status: "queued" | "accepted" | "delivered", bot = "U2") {
  const message = directMessageFor({ project_id: "p1", client_message_id: "c1", action: "queue", text: "Check" }, status, bot);
  return json({ thread_id: "lead", bot_id: bot, messages: [message] });
}

beforeEach(() => { vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] }); });
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

async function startSlowPoll() {
  let release!: (response: Response) => void;
  const slow = new Promise<Response>((resolve) => { release = resolve; });
  const read = vi.fn<typeof fetch>()
    .mockResolvedValueOnce(delivery("queued"))
    .mockReturnValueOnce(slow)
    .mockImplementation(async (url) => delivery("delivered", String(url).includes("/bots/U3/") ? "U3" : "U2"));
  vi.stubGlobal("fetch", read);
  const view = renderHook((bot: string) => useDirectMessages("lead", bot), { initialProps: "U2" });
  await act(async () => { await vi.advanceTimersByTimeAsync(0); });
  expect(view.result.current.messages[0]?.status).toBe("queued");
  await act(async () => { await vi.advanceTimersByTimeAsync(5000); });
  expect(read).toHaveBeenCalledTimes(2);
  return { ...view, read, release, signal: read.mock.calls[1]?.[1]?.signal };
}

it("lets a slow delivery read finish before polling again and stops after delivery", async () => {
  const { result, read, release, signal } = await startSlowPoll();
  await act(async () => { await vi.advanceTimersByTimeAsync(10_000); });
  expect(signal?.aborted).toBe(false);
  expect(read).toHaveBeenCalledTimes(2);
  await act(async () => { release(delivery("accepted")); });
  expect(result.current.messages[0]?.status).toBe("accepted");
  await act(async () => { await vi.advanceTimersByTimeAsync(5000); });
  expect(result.current.messages[0]?.status).toBe("delivered");
  await act(async () => { await vi.advanceTimersByTimeAsync(5000); });
  expect(read).toHaveBeenCalledTimes(3);
});

it("still supersedes a slow poll on an explicit refresh and ignores its late result", async () => {
  const { result, release, signal } = await startSlowPoll();
  await act(async () => { result.current.refresh(); });
  expect(signal?.aborted).toBe(true);
  await act(async () => { release(delivery("accepted")); });
  expect(result.current.messages[0]?.status).toBe("delivered");
});

it("cancels the pending poll on unmount", async () => {
  const { unmount, read, release, signal } = await startSlowPoll();
  unmount();
  expect(signal?.aborted).toBe(true);
  release(delivery("accepted"));
  await vi.advanceTimersByTimeAsync(5000);
  expect(read).toHaveBeenCalledTimes(2);
});

it("switches bots immediately even while the previous poll is pending", async () => {
  const { result, rerender, release, signal } = await startSlowPoll();
  rerender("U3");
  expect(signal?.aborted).toBe(true);
  await act(async () => { release(delivery("accepted")); });
  expect(result.current.messages[0]?.bot_id).toBe("U3");
});

it("retries after a failed poll without dropping the last known status", async () => {
  const { result, release } = await startSlowPoll();
  await act(async () => { release(json({ code: "busy", message: "Busy" }, 503)); });
  expect(result.current.messages[0]?.status).toBe("queued");
  expect(result.current.error).toBeTruthy();
  await act(async () => { await vi.advanceTimersByTimeAsync(5000); });
  expect(result.current.messages[0]?.status).toBe("delivered");
  expect(result.current.error).toBeNull();
});
