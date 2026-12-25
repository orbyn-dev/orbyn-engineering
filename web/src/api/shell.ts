import { serviceUrl } from "./origin";
import { bridge } from "./bridge";
import { api, authHeaders } from "./client";
import { SseParser } from "./sse";
import { followTopic } from "./streamHub";
import type { ShellAction, ShellEvent } from "./types";

const RETRY_MS = 3000;
/** A stream down this long may have missed a change; a shorter gap is a retry. */
const REAL_GAP_MS = 2000;
/** A stream that stayed up this long was healthy, whatever it delivered. */
const STABLE_MS = 5000;

let attached = false;

/** True in the desktop app, once the service has said so. */
export const inDesktopApp = () => attached;

const liveStreams = new Set<symbol>();
const liveListeners = new Set<(live: boolean) => void>();
let shellLive = false;

function markShellLive(token: symbol, live: boolean): void {
  if (live) liveStreams.add(token);
  else liveStreams.delete(token);
  const now = liveStreams.size > 0;
  if (now === shellLive) return;
  shellLive = now;
  liveListeners.forEach((listener) => listener(now));
}

/** True while a shell event stream is open and live: changes arrive without polling. */
export const shellStreamLive = () => shellLive;

/** Calls back when the shell event stream goes live or down. Returns a stop function. */
export function onShellStreamLive(listener: (live: boolean) => void): () => void {
  liveListeners.add(listener);
  return () => {
    liveListeners.delete(listener);
  };
}

/** `fresh`: a shell-changed event asked, so join no read sent before it, which may hold the older facts. */
export async function readShellStatus(signal?: AbortSignal, fresh = false) {
  const status = await api.shell(signal, fresh);
  attached = status.attached;
  return status;
}

/**
 * True when this page can ask the desktop shell to confirm a person is there: the service says the window belongs
 * to the desktop app, and the window has the shell's bridge. A plain browser tab has neither.
 */
export const canAskPresence = () => attached && typeof bridge()?.invoke === "function";

/** Why the shell gave no nonce: the stable code it failed with (`cancelled`, `busy`, `timeout`, `presence_refused:<code>`, ...). */
export class PresenceFailure extends Error {
  constructor(readonly code: string) {
    super(code);
    this.name = "PresenceFailure";
  }
}

/**
 * Asks the person, in the desktop shell's own native dialog, to approve one held Crew command, and returns the one-time
 * nonce the approve route needs in `x-orbyn-confirm`. This is the only shell command the page calls, and the name is not a
 * parameter: nothing here can reach another command.
 *
 * The caller must call this only from the person's own click (see `approvals/presence.ts`): the dialog's default
 * button approves, so a call the person did not make could be answered by a stray key. Nothing here retries, and the
 * nonce is returned once and not kept, logged or put anywhere.
 */
export async function askPresence(holdId: string): Promise<string> {
  const invoke = bridge()?.invoke;
  if (!attached || typeof invoke !== "function") throw new PresenceFailure("unavailable");
  let nonce: unknown;
  try {
    nonce = await invoke.call(bridge(), "crew_presence", { holdId });
  } catch (caught) {
    throw new PresenceFailure(typeof caught === "string" && caught ? caught : "unavailable");
  }
  if (typeof nonce !== "string" || nonce === "" || nonce.length > 256) throw new PresenceFailure("invalid_answer");
  return nonce;
}

const changeListeners = new Set<() => void>();

/** Calls back when the shell's facts change. Returns a stop function. */
export function onShellChange(listener: () => void): () => void {
  changeListeners.add(listener);
  return () => {
    changeListeners.delete(listener);
  };
}

export const shellChanged = () => changeListeners.forEach((listener) => listener());

const dataListeners = new Set<(what: string) => void>();

/**
 * Calls back when the service answered from its last known value and a fresher one has landed,
 * with what changed: `pulls`, `pull:<project>:<number>`, `pull-people:<project>`, `forges`,
 * `models:<engine>` (or `models` for every engine), `workspace`, `updates`, `limits:<engine>`,
 * `tools:<thread>`, `engine-tools:<engine>` and `health`. A listener ignores names it does not
 * show, and reads again when it opens: a slow window can miss an event. Returns a stop function.
 */
export function onDataChanged(listener: (what: string) => void): () => void {
  dataListeners.add(listener);
  return () => {
    dataListeners.delete(listener);
  };
}

export const dataChanged = (what: string) => dataListeners.forEach((listener) => listener(what));

const threadListeners = new Set<(threadId: string, seq: number) => void>();

/**
 * Calls back when the service appended an event to a thread's log that a window may want to follow (a terminal waiting for the
 * person): the thread and the event's `seq`, with no payload. The event itself is only in the thread's log. Returns a stop function.
 */
export function onThreadNotice(listener: (threadId: string, seq: number) => void): () => void {
  threadListeners.add(listener);
  return () => {
    threadListeners.delete(listener);
  };
}

export const threadNotice = (threadId: string, seq: number) => threadListeners.forEach((listener) => listener(threadId, seq));

/** Not a service topic: the event stream came back after a gap, so anything may have changed unheard. */
export const ALL_DATA = "*";

/** Zoom keys the native menu doesn't catch: the keypad, and Cmd with the shifted `+`. */
export function zoomKeyAction(event: KeyboardEvent): ShellAction | null {
  if (!(event.metaKey || event.ctrlKey) || event.altKey) return null;
  if (event.code === "NumpadAdd" || event.key === "+") return "zoom_in";
  if (event.code === "NumpadSubtract") return "zoom_out";
  if (event.code === "Numpad0") return "zoom_reset";
  return null;
}

/**
 * Follows what the desktop shell sends the window. On a plain server nothing ever
 * arrives, and the open stream costs one idle connection. Returns a stop function.
 */
export function followShell(onEvent: (event: ShellEvent) => void, auxiliary = false): () => void {
  let downSince: number | null = null;
  let stopped = false;
  let fallback: (() => void) | undefined;
  const token = Symbol("shell-stream");
  const live = (value: boolean) => markShellLive(token, value);
  const stop = followTopic(
    auxiliary ? "shell-auxiliary" : "shell",
    {
      frames: (events) => events.forEach((event) => onEvent(event as ShellEvent)),
      status: (status) => {
        live(status === "live");
        if (status === "down") {
          downSince ??= Date.now();
        } else if (status === "live") {
          // Same rule as the old stream: a stream back after a real gap says anything may have changed unheard.
          if (downSince !== null && Date.now() - downSince >= REAL_GAP_MS) dataChanged(ALL_DATA);
          downSince = null;
        }
      },
      closed: (reason) => {
        live(false);
        // Older services know the shared stream but not the auxiliary topic.
        if (auxiliary && !stopped && (reason === "refused" || reason === "not_found")) {
          fallback = followShell(onEvent);
        }
      },
    },
    () => followShellOnItsOwn(onEvent, auxiliary, live),
  );
  return () => {
    stopped = true;
    live(false);
    stop();
    fallback?.();
  };
}

/** The shell stream of a service that has no shared stream: one connection of its own. */
function followShellOnItsOwn(onEvent: (event: ShellEvent) => void, auxiliary: boolean, live: (live: boolean) => void): () => void {
  const controller = new AbortController();
  let timer: ReturnType<typeof setTimeout> | undefined;
  // A menu command sent while the stream is down is lost, and Settings (Cmd+, ) is such a command, so a stream that
  // was up for a while is retried within 250 ms. One that connects and closes at once (a server that accepts and
  // drops) counts as a failure, so it backs off from 250 ms up to RETRY_MS instead of being retried hot forever.
  let failures = 0;
  // Events are dropped while the stream is down. A stream that comes back after a real gap says everything may
  // have changed; a quick retry (a server that accepts and drops, a restart) would only make every screen read in a storm.
  let downSince: number | null = null;
  const connect = async () => {
    let delivered = false;
    // When the stream came up, set outside the try so a stream that then errors is still measured.
    let upSince: number | null = null;
    try {
      const response = await fetch(serviceUrl(auxiliary ? "/api/shell/aux-events" : "/api/shell/events"), {
        signal: controller.signal,
        credentials: "same-origin",
        headers: { ...authHeaders(), Accept: "text/event-stream" },
      });
      if (auxiliary && response.status === 404) {
        // The service predates the auxiliary route. Keep the old stream behavior.
        auxiliary = false;
        throw new Error("no auxiliary stream");
      }
      if (!response.ok || !response.body) throw new Error("no stream");
      upSince = Date.now();
      live(true);
      if (downSince !== null && Date.now() - downSince >= REAL_GAP_MS) dataChanged(ALL_DATA);
      downSince = null;
      const parser = new SseParser();
      const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
      for (;;) {
        const { value, done } = await reader.read();
        if (done) break;
        for (const data of parser.push(value)) {
          delivered = true;
          try {
            onEvent(JSON.parse(data) as ShellEvent);
          } catch {
            // A frame this version can't read carries nothing for it.
          }
        }
      }
    } catch {
      // Retried below, unless this stream was stopped.
    }
    if (controller.signal.aborted) return;
    live(false);
    downSince ??= Date.now();
    const upFor = upSince === null ? 0 : Date.now() - upSince;
    // Healthy: it delivered something or stayed up for a few seconds. Then the next try is the first, not a retry.
    failures = delivered || upFor >= STABLE_MS ? 1 : failures + 1;
    timer = setTimeout(() => void connect(), Math.min(RETRY_MS, 250 * 2 ** (failures - 1)));
  };

  void connect();
  return () => {
    controller.abort();
    if (timer !== undefined) clearTimeout(timer);
    live(false);
  };
}
