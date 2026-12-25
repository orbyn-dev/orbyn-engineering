import { highlightLocal, languageId, type Token } from "./codeHighlightCore";
import type { HighlightRequest, HighlightResponse } from "./codeHighlightWorker";

export { languageId, type Token };

const WORKER_CHARS = 4096;
const WORKER_LINES = 100;
const WORKER_TIMEOUT_MS = 15_000;
const MAX_CACHE = 80;
const MAX_CHARS = 400_000;

const cache = new Map<string, { lines: Token[][] | null; size: number }>();
const inFlight = new Map<string, Promise<Token[][] | null>>();
let cachedChars = 0;
let worker: Worker | null = null;
let workerUnavailable = false;
let nextId = 0;
const pending = new Map<number, (result: { lines: Token[][] | null; failed?: boolean }) => void>();

function isLargeBlock(code: string): boolean {
  if (code.length >= WORKER_CHARS) return true;
  for (let lines = 0, from = 0; ;) {
    const at = code.indexOf("\n", from);
    if (at < 0) return false;
    if (++lines >= WORKER_LINES - 1) return true;
    from = at + 1;
  }
}

function writeCache(key: string, size: number, lines: Token[][] | null): void {
  if (size > MAX_CHARS / 2) return;
  const old = cache.get(key);
  if (old) { cachedChars -= old.size; cache.delete(key); }
  cache.set(key, { lines, size });
  cachedChars += size;
  for (const [k, entry] of cache) {
    if (cache.size <= MAX_CACHE && cachedChars <= MAX_CHARS) break;
    cache.delete(k);
    cachedChars -= entry.size;
  }
}

function dropWorker(): void {
  const current = worker;
  worker = null;
  workerUnavailable = true;
  try { current?.terminate(); } catch { /* ignore */ }
  const waiters = [...pending.values()];
  pending.clear();
  for (const settle of waiters) settle({ lines: null, failed: true });
}

function getWorker(): Worker | null {
  if (workerUnavailable || typeof Worker === "undefined") return null;
  if (worker) return worker;
  try {
    const created = new Worker(new URL("./codeHighlightWorker.ts", import.meta.url), { type: "module" });
    created.onmessage = (event: MessageEvent<HighlightResponse>) => {
      const settle = pending.get(event.data.id);
      if (settle) { pending.delete(event.data.id); settle(event.data); }
    };
    created.onerror = dropWorker;
    created.onmessageerror = dropWorker;
    return (worker = created);
  } catch { workerUnavailable = true; return null; }
}

function highlightInWorker(code: string, lang: string): Promise<Token[][] | null> {
  const instance = getWorker();
  if (!instance) return highlightLocal(code, lang);
  const id = ++nextId;
  return new Promise((resolve) => {
    const fallback = () => void highlightLocal(code, lang).then(resolve, () => resolve(null));
    const timer = setTimeout(() => {
      if (!pending.delete(id)) return;
      dropWorker();
      fallback();
    }, WORKER_TIMEOUT_MS);
    pending.set(id, ({ lines, failed }) => {
      clearTimeout(timer);
      if (failed || (lines === null && workerUnavailable)) fallback();
      else resolve(lines);
    });
    try { instance.postMessage({ id, code, lang } satisfies HighlightRequest); }
    catch { clearTimeout(timer); pending.delete(id); dropWorker(); fallback(); }
  });
}

export function resetCodeHighlightForTest(): void {
  cache.clear();
  cachedChars = 0;
  inFlight.clear();
  const waiters = [...pending.values()];
  pending.clear();
  for (const settle of waiters) settle({ lines: null, failed: true });
  const current = worker;
  worker = null;
  workerUnavailable = false;
  try { current?.terminate(); } catch { /* ignore */ }
}

/** Lines of coloured tokens, or null for a language without a grammar here. */
export async function highlight(code: string, lang: string): Promise<Token[][] | null> {
  const id = languageId(lang);
  if (!id) return null;
  const key = `${id}\0${code}`;
  const hit = cache.get(key);
  if (hit) { cache.delete(key); cache.set(key, hit); return hit.lines; }
  const active = inFlight.get(key);
  if (active) return active;
  const job = (isLargeBlock(code) ? highlightInWorker(code, id) : highlightLocal(code, id))
    .then((lines) => { if (lines !== null) writeCache(key, code.length, lines); return lines; })
    .finally(() => { if (inFlight.get(key) === job) inFlight.delete(key); });
  inFlight.set(key, job);
  return job;
}
