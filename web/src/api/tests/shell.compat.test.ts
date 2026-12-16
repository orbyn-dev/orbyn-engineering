import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { followShell } from "../shell";
import { openHubStreams, resetStreamHub } from "../streamHub";

/** A shared-stream service that refuses the new topic but can serve the old one. */
function service(refusal: number) {
  const topics: string[] = [];
  let push: (event: unknown) => void = () => undefined;
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
    if (init?.method === "POST") {
      const topic = String((JSON.parse(String(init.body)) as { topic: string }).topic);
      if (input.endsWith("/subscribe")) {
        topics.push(topic);
        if (topic === "shell-auxiliary") return new Response("unknown topic", { status: refusal });
      }
      return new Response(null, { status: 204 });
    }
    if (input === "/api/stream") {
      const body = new ReadableStream<Uint8Array>({
        start(controller) {
          push = (frame) => controller.enqueue(new TextEncoder().encode(`data: ${JSON.stringify(frame)}\n\n`));
          init?.signal?.addEventListener("abort", () => controller.error(new DOMException("Aborted", "AbortError")));
          push({ stream_id: "st1" });
        },
      });
      return new Response(body, { status: 200 });
    }
    throw new Error(`unexpected ${input}`);
  }));
  return { topics, push: (event: unknown) => push(event) };
}

describe("auxiliary shell compatibility", () => {
  beforeEach(() => resetStreamHub());
  afterEach(() => { resetStreamHub(); vi.unstubAllGlobals(); });

  it.each([400, 404])("falls back after an older service rejects the topic (%i)", async (status) => {
    const standIn = service(status);
    const received = vi.fn();
    const stop = followShell(received, true);
    await vi.waitFor(() => expect(standIn.topics).toEqual(["shell-auxiliary", "shell"]));
    standIn.push({ topic: "shell", event: { type: "failed", message: "failure" } });
    await vi.waitFor(() => expect(received).toHaveBeenCalledWith({ type: "failed", message: "failure" }));
    stop();
  });

  it.each([401, 403])("does not fall back after an authorization failure (%i)", async (status) => {
    const standIn = service(status);
    const received = vi.fn();
    const stop = followShell(received, true);
    await vi.waitFor(() => expect(standIn.topics).toEqual(["shell-auxiliary"]));
    // The rejected topic is removed and its stream closes after the callback completes.
    await vi.waitFor(() => expect(openHubStreams()).toBe(0));
    expect(standIn.topics).toEqual(["shell-auxiliary"]);
    expect(received).not.toHaveBeenCalled();
    stop();
  });
});
