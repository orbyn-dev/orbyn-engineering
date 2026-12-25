import { vi } from "vitest";

export interface PendingFetch {
  path: string;
  signal: AbortSignal | undefined;
  answer: (body: unknown) => void;
}

/** A fetch whose answers the test gives by hand, so what is in flight can be counted. */
export function holdFetch() {
  const pending: PendingFetch[] = [];
  const fetchMock = vi.fn((url: string, init?: RequestInit) => {
    const signal = init?.signal ?? undefined;
    return new Promise<Response>((resolve, reject) => {
      const path = url.replace(/^https?:\/\/[^/]+/, "");
      signal?.addEventListener("abort", () => reject(new DOMException("aborted", "AbortError")));
      pending.push({ path, signal, answer: (body) => resolve(new Response(JSON.stringify(body), { status: 200 })) });
    });
  });
  vi.stubGlobal("fetch", fetchMock);
  return { pending, fetchMock, inFlight: () => pending.filter((entry) => !entry.signal?.aborted) };
}
