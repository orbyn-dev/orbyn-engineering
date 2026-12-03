import { create } from "zustand";
import { authHeaders } from "../api";
import { serviceUrl } from "../api";
import { SseParser } from "../api";
import { followTopic } from "../../../api/streamHub";
import type { EngineUpdateProgress } from "../../../generated/EngineUpdateProgress";

const RETRY_MS = 3000;
/** How many of an installer's lines a running update keeps for the log. */
const LOG_LINES = 12;

interface EngineUpdates {
  /** Each engine updating now, with what its installer last said. */
  running: Record<string, string>;
  /** What each engine's installer last said, kept after it finished. */
  said: Record<string, string>;
  /** The command and the last lines each engine's installer printed, kept after it finished. */
  logs: Record<string, { command: string; lines: string[] }>;
  /** Each engine whose update ended, with the version it reports and why it failed. */
  ended: Record<string, { version: string | null; error: string | null }>;
  apply(event: EngineUpdateProgress): void;
  clear(): void;
}

export const useEngineUpdates = create<EngineUpdates>((set) => ({
  running: {},
  said: {},
  logs: {},
  ended: {},
  apply: (event) =>
    set(({ running, said, logs, ended }) => {
      const next = { ...running };
      if (event.kind === "finished") {
        delete next[event.engine];
        return { running: next, said, logs, ended: { ...ended, [event.engine]: { version: event.version, error: event.error } } };
      }
      const line = event.kind === "started" ? event.command : event.line;
      next[event.engine] = line;
      // A new update of the same engine starts clean.
      const rest = { ...ended };
      if (event.kind === "started") delete rest[event.engine];
      const log = event.kind === "started" ? { command: event.command, lines: [] } : (logs[event.engine] ?? { command: "", lines: [] });
      const lines = event.kind === "output" ? [...log.lines, event.line].slice(-LOG_LINES) : log.lines;
      return { running: next, said: { ...said, [event.engine]: line }, logs: { ...logs, [event.engine]: { command: log.command, lines } }, ended: rest };
    }),
  clear: () => set({ running: {} }),
}));

/**
 * Follows engine updates while the providers page is open, so a running installer's
 * latest line shows. Returns a stop function. It is the window's shared stream's `engine-updates` topic, or the route's own
 * stream for a service that has no shared one. Whatever was shown cannot be trusted after a gap, so it is cleared.
 */
export function followEngineUpdates(): () => void {
  const { apply, clear } = useEngineUpdates.getState();
  return followTopic(
    "engine-updates",
    {
      frames: (events) => events.forEach((event) => apply(event as EngineUpdateProgress)),
      status: (status) => {
        if (status === "down") clear();
      },
      closed: clear,
      resync: clear,
    },
    followEngineUpdatesOnItsOwn,
  );
}

/** The route's own stream, for a service that has no shared stream. */
function followEngineUpdatesOnItsOwn(): () => void {
  const controller = new AbortController();
  let timer: ReturnType<typeof setTimeout> | undefined;
  const { apply, clear } = useEngineUpdates.getState();

  const connect = async () => {
    try {
      const response = await fetch(serviceUrl("/api/engines/update-events"), {
        signal: controller.signal,
        credentials: "same-origin",
        headers: { ...authHeaders(), Accept: "text/event-stream" },
      });
      if (!response.ok || !response.body) throw new Error("no stream");
      const parser = new SseParser();
      const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
      for (;;) {
        const { value, done } = await reader.read();
        if (done) break;
        for (const data of parser.push(value)) {
          try {
            apply(JSON.parse(data) as EngineUpdateProgress);
          } catch {
            // A frame this version can't read carries nothing for it.
          }
        }
      }
    } catch {
      // Retried below, unless this stream was stopped.
    }
    // A `finished` may have been missed, so nothing shown can be trusted any more.
    clear();
    if (!controller.signal.aborted) timer = setTimeout(() => void connect(), RETRY_MS);
  };

  void connect();
  return () => {
    controller.abort();
    if (timer !== undefined) clearTimeout(timer);
  };
}

/** The running installer's latest line for one engine, or for whichever is running. */
export function UpdateProgressLine({ engine }: { engine?: string }) {
  const line = useEngineUpdates((state) =>
    engine === undefined ? Object.values(state.running)[0] : state.running[engine],
  );
  if (!line) return null;
  return (
    <p className="muted update-progress" role="status" aria-live="polite">
      {line}
    </p>
  );
}
