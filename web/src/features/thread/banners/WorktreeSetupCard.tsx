import { CircleCheck, CircleX, LoaderCircle, Square, SquareTerminal } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import "./ThreadBanners.css";
import { api, listTerminals } from "../api";
import { followSetup } from "../../../api/setupTopic";
import type { Thread } from "../../../api/types";
import type { ThreadSetup } from "../../../generated/ThreadSetup";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useUi } from "../../../product/state/ui";
import { Button } from "../../../ui/controls";

/** How often a setup that is still going is read again while the stream is not giving its changes. */
const POLL_MS = 1000;

const live = (setup: ThreadSetup | null | undefined) => setup?.phase === "preparing" || setup?.phase === "running";

function describe(setup: ThreadSetup): string {
  switch (setup.phase) {
    case "preparing":
      return `Setting up worktree (${setup.name})…`;
    case "running":
      return setup.blocking
        ? `Setting up worktree (${setup.name})… · First turn waits`
        : `Setting up worktree (${setup.name})…`;
    case "finished":
      return setup.exit_code === 0
        ? `Worktree setup (${setup.name}) finished`
        : `Worktree setup (${setup.name}) exited with code ${setup.exit_code ?? "?"}`;
    case "stopped":
      return `Worktree setup (${setup.name}) stopped`;
  }
}

/**
 * A new worktree's setup action: where it stands, its output and a way to stop it.
 * Core owns the process and the first-turn gate; this only reads and asks.
 */
export function WorktreeSetupCard({ thread }: { thread: Thread }) {
  const pushToast = useUi((state) => state.pushToast);
  const revealTerminal = useUi((state) => state.revealTerminal);
  const state = useAsync(`setup:${thread.id}`, (signal) => api.threadSetup(thread.id, signal));
  const [cancelling, setCancelling] = useState(false);
  const [faded, setFaded] = useState<string | null>(null);
  const pending = useRef(false);
  const setup = state.data;
  const going = live(setup);
  const succeeded = setup?.phase === "finished" && setup.exit_code === 0;
  const { reload, setData } = state;
  // The window's shared stream gives the setup now and each change; the read above stays the way to start and the fallback.
  const [streamed, setStreamed] = useState(false);
  const fallback = useRef<Promise<void> | null>(null);
  useEffect(() => {
    fallback.current = null;
    setStreamed(false);
    return followSetup(thread.id, (next) => {
      fallback.current = null;
      setData(next);
    }, setStreamed);
  }, [thread.id, setData]);
  useEffect(() => {
    if (!going || streamed) return;
    const timer = setInterval(() => {
      // reload aborts its predecessor. Skip ticks until this read settles or a stream frame supersedes it.
      if (fallback.current) return;
      const read = reload();
      fallback.current = read;
      void read.finally(() => {
        if (fallback.current === read) fallback.current = null;
      });
    }, POLL_MS);
    return () => clearInterval(timer);
  }, [going, streamed, reload, thread.id]);
  // A successful setup stays a moment, so its result is seen, then leaves.
  useEffect(() => {
    if (!succeeded) return;
    const timer = setTimeout(() => setFaded(thread.id), 4000);
    return () => clearTimeout(timer);
  }, [succeeded, thread.id]);
  if (!setup || !thread.worktree || (succeeded && faded === thread.id)) return null;
  const cancel = () => {
    if (pending.current) return;
    pending.current = true;
    setCancelling(true);
    api.cancelSetup(thread.id).then(
      (next) => state.setData(next),
      (error: unknown) => pushToast(`Couldn't cancel setup. ${toFailure(error).message}`),
    ).finally(() => {
      pending.current = false;
      setCancelling(false);
    });
  };
  const showOutput = () => {
    listTerminals(thread.id).then(
      (terminals) => {
        const terminal = terminals.find((entry) => entry.id === setup.terminal_id);
        if (terminal) revealTerminal(thread.id, terminal.group);
        else pushToast("The setup terminal is closed.");
      },
      (error: unknown) => pushToast(`Couldn't open setup output. ${toFailure(error).message}`),
    );
  };
  const failed = setup.phase === "stopped" || (setup.phase === "finished" && setup.exit_code !== 0);
  const Icon = going ? LoaderCircle : failed ? CircleX : CircleCheck;
  return (
    <div
      className={`setup-card setup-bar${failed ? " failed" : ""}`}
      role="status"
      aria-label="Worktree setup"
      title={thread.worktree.path}
    >
      <Icon size={14} aria-hidden className={going ? "spin" : undefined} />
      <span className="setup-bar-text">{describe(setup)}</span>
      <span className="setup-bar-actions">
        {setup.terminal_id ? (
          <Button small tone="quiet" icon={<SquareTerminal size={12} aria-hidden />} onClick={showOutput}>
            Output
          </Button>
        ) : null}
        {setup.cancellable ? (
          <Button small tone="quiet" disabled={cancelling} icon={<Square size={12} aria-hidden />} onClick={cancel}>
            Cancel
          </Button>
        ) : null}
      </span>
    </div>
  );
}
