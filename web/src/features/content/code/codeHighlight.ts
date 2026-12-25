import { highlight as localHighlight, languageId, type Token } from "./highlightEngine";

export { languageId, type Token };

let worker: Worker | undefined;
let nextId = 0;
const pending = new Map<number, (lines: Token[][] | null) => void>();

function stop() {
  worker?.terminate();
  worker = undefined;
  for (const finish of pending.values()) finish(null);
  pending.clear();
}

/** A missing worker or refused grammar leaves the original plain text visible. */
export async function highlight(code: string, lang: string): Promise<Token[][] | null> {
  if (code.length < 16_384) return localHighlight(code, lang);
  if (!languageId(lang) || typeof Worker === "undefined") return null;
  try {
    if (!worker) {
      worker = new Worker(new URL("./highlight.worker.ts", import.meta.url), { type: "module" });
      worker.onerror = worker.onmessageerror = stop;
      worker.onmessage = ({ data }: MessageEvent<{ id: number; lines: Token[][] | null }>) => {
        pending.get(data.id)?.(data.lines);
        pending.delete(data.id);
      };
    }
    const id = nextId++;
    const result = new Promise<Token[][] | null>((resolve) => {
      const timeout = setTimeout(stop, 30_000);
      pending.set(id, (lines) => { clearTimeout(timeout); resolve(lines); });
    });
    worker.postMessage({ id, code, lang });
    return result;
  } catch {
    stop();
    return null;
  }
}
