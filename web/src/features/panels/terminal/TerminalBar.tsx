import { ChevronUp, SquareTerminal } from "lucide-react";
import { useEffect, useState } from "react";
import { listTerminals, readChatHint } from "../api";
import type { TerminalInfo } from "../../../api/types";
import { useConnectionKind } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { useUi } from "../../../product/state/ui";
import { IconButton } from "../../../ui/controls";
import { subscribeVisibility } from "./perf/visibility";

const MAIN = "main";

/** Terminals still going: the shells aren't counted, only what a script or the agent started. */
export const runningCount = (terminals: readonly TerminalInfo[] | null | undefined) =>
  (terminals ?? []).filter((terminal) => terminal.id !== MAIN && terminal.alive && terminal.script !== null).length;

/** How often the closed drawer asks what still runs: 10 s, doubling to a minute after empty answers, and then a slow minute that never stops while it is mounted. */
const BAR_POLL_MS = 10_000;
const BAR_POLL_MAX_MS = 60_000;

/** The slim bar left under the thread when the drawer is closed and something is still running. */
export function TerminalBar({ threadId, onOpen }: { threadId: string; onOpen(): void }) {
  const project = useWorkspace((state) => state.threads[threadId]?.project_id);
  const key = JSON.stringify(["terminal-bar", project, threadId]);
  const [held, setHeld] = useState({ key, count: 0 });
  const count = held.key === key ? held.count : 0;
  // Offline or with the service away there is nothing to ask.
  const away = useConnectionKind();
  // A terminal revealed for this thread (a script started, the agent ran something) starts the quick asking again.
  const revealed = useUi((state) => (state.terminalReveal?.threadId === threadId ? state.terminalReveal.nonce : 0));
  useEffect(() => {
    if (away) return;
    let live = true;
    let first = true;
    let empty = 0;
    let reading = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const read = async () => {
      try {
        const warm = first && !revealed;
        first = false;
        const running = await readChatHint(key, async () => runningCount(await listTerminals(threadId)),
          (count) => count === 0, () => 0, undefined, !warm);
        if (!live) return;
        setHeld({ key, count: running });
        empty = running === 0 ? empty + 1 : 0;
      } catch {
        empty += 1;
      }
    };
    const next = () => {
      clearTimeout(timer);
      timer = undefined;
      if (!live || document.hidden) return;
      timer = setTimeout(() => {
        timer = undefined;
        poll();
      }, Math.min(BAR_POLL_MS * 2 ** Math.min(empty, 3), BAR_POLL_MAX_MS));
    };
    const poll = () => {
      if (!live || document.hidden || reading) return;
      reading = true;
      void read().finally(() => {
        reading = false;
        next();
      });
    };
    const stopVisibility = subscribeVisibility(() => {
      if (document.hidden) {
        clearTimeout(timer);
        timer = undefined;
      } else if (timer === undefined) {
        poll();
      }
    });
    poll();
    return () => {
      live = false;
      clearTimeout(timer);
      stopVisibility();
    };
  }, [threadId, key, away, revealed]);
  if (count === 0) return null;
  return (
    <div className="term-bar" role="group" aria-label="Terminal">
      <SquareTerminal size={14} aria-hidden />
      Terminal
      <span className="term-bar-dot" aria-hidden>
        ·
      </span>
      <i className="spin" aria-hidden />
      {count === 1 ? "1 process running" : `${count} processes running`}
      <IconButton className="term-bar-open" label="Open terminal" onClick={onOpen}>
        <ChevronUp size={14} aria-hidden />
      </IconButton>
    </div>
  );
}
