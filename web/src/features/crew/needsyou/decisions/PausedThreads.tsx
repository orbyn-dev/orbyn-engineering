import { useMemo, useRef, useState } from "react";
import { chiefChat } from "./threadDecisions";
import { api } from "../../../../api/client";
import type { Thread } from "../../../../generated/Thread";
import { useNow } from "../../../../lib/useNow";
import { useConnectionKind } from "../../../../product/state/connection";
import { routeHref } from "../../../../product/state/route";
import { useWorkspace } from "../../../../product/state/workspace";
import { Button } from "../../../../ui/controls";

function Pause({ thread }: { thread: Thread }) {
  const limit = thread.lifecycle?.limit;
  const reset = limit?.resets_at ? Date.parse(limit.resets_at) : Number.NaN;
  const now = useNow(Number.isFinite(reset) && Date.now() <= reset + 1000);
  const waiting = reset > now;
  const disconnected = useConnectionKind() !== null;
  const pending = useRef(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const resume = async () => {
    if (pending.current || disconnected || waiting || !limit || limit.resume_at) return;
    pending.current = true;
    setBusy(true);
    setError("");
    try {
      const latest = await api.thread(thread.id);
      const current = latest.lifecycle?.limit;
      if (!latest.active_run && current && current.stopped_at === limit.stopped_at &&
          !current.resume_at && current.resets_at === limit.resets_at && !latest.lifecycle?.archived_at) {
        await api.startRun(thread.id, "Continue where you left off.");
      }
      await useWorkspace.getState().refreshThread(thread.id);
    } catch {
      setError("Couldn’t confirm the run. Check the chat before trying again.");
    } finally {
      pending.current = false;
      setBusy(false);
    }
  };
  return <li className="ny-card">
    <a href={routeHref({ name: "thread", id: thread.id })}>{thread.title}</a>
    {limit?.resume_at ? <span>Automatic resume scheduled for {new Date(limit.resume_at).toLocaleString()}</span>
      : waiting ? <span>Rate limited until {new Date(reset).toLocaleString()}</span>
      : <div className="ny-ca"><span>{Number.isFinite(reset) ? "Ready to retry" : "Rate limited · reset unknown"}</span>
        <Button small busy={busy} disabled={disconnected} aria-label={`Resume ${thread.title}`} onClick={() => void resume()}>Resume</Button></div>}
    {error ? <span role="alert">{error}</span> : null}
  </li>;
}

export function PausedThreads({ project }: { project: string | null }) {
  const threads = useWorkspace((s) => s.threads);
  const paused = useMemo(() => Object.values(threads).filter((thread) => thread.lifecycle?.limit &&
    chiefChat(thread) === thread.id && !thread.active_run && !thread.lifecycle.archived_at && !thread.lifecycle.settled_at &&
    (!project || thread.project_id === project)), [project, threads]);
  if (!paused.length) return null;
  return <section aria-label="Paused" className="ny-paused"><h3 className="ny-note">Paused</h3>
    <ul className="ny-cards">{paused.map((thread) => <Pause key={thread.id} thread={thread} />)}</ul>
  </section>;
}
