import { serviceUrl } from "../origin.ts";
import { readToken } from "../token.ts";

// Only short-lived header hints survive route changes. No response bodies, executable text,
// authorizations or positive activity counts belong here. A tool's own reads bypass these hints.
const empty = new Map<string, number>();
const latest = new Map<string, symbol>();
const TTL = 8_000;
let generation = 0;
let owner: string | null = null;
let origin = "";

export function clearChatHints() {
  generation++;
  empty.clear();
  latest.clear();
  owner = null;
  origin = "";
}

function session() {
  const token = readToken();
  const url = serviceUrl("/");
  if (owner !== token || origin !== url) {
    clearChatHints();
    owner = token;
    origin = url;
  }
  return generation;
}

/** Remember only that a particular read was empty. An invalidated or aborted response cannot refill the cache. */
export async function readChatHint<T>(
  key: string, read: () => Promise<T>, isEmpty: (value: T) => boolean, blank: () => T,
  signal?: AbortSignal, fresh = false,
): Promise<T> {
  if (typeof window === "undefined") return read();
  const start = session();
  if (signal?.aborted) throw new DOMException("The request was aborted.", "AbortError");
  const now = Date.now();
  const stamp = empty.get(key);
  if (!fresh && stamp !== undefined && now >= stamp && now - stamp < TTL) return blank();
  empty.delete(key);
  const mine = Symbol();
  latest.set(key, mine);
  try {
    const value = await read();
    if (start === session() && latest.get(key) === mine && !signal?.aborted && isEmpty(value)) {
      if (empty.size >= 96) empty.delete(empty.keys().next().value!);
      empty.set(key, now);
    }
    return value;
  } finally {
    if (latest.get(key) === mine) latest.delete(key);
  }
}
