import { useEffect, useRef, useState } from "react";
import { useConnectionKind } from "../../../product/state/connection";
import { navigate } from "../../../product/state/route";
import { Button } from "../../../ui/controls";
import { BotFace, useBotSessionFocus, type BotRole } from "../bot-faces";
import { when } from "../flow/live/model";
import { botRoleOf, scrubFrom, statusKeyOf } from "../needsyou/NeedsYou";
import type { NeedsState } from "../needsyou/useNeedsYou";
import { botStateForPlainStatus, friendlyBotName, friendlyTaskTitle } from "./crewFormat";
import type { TeamSnapshot } from "./useCrewTeamPresence";

function openThread(id: string) {
  navigate({ name: "thread", id });
}

function openSession(session: { threadId: string; botId: string; role: BotRole; workerThreadId?: string | null }) {
  const focus = useBotSessionFocus.getState();
  if (session.role === "chief_of_staff") focus.clear();
  else focus.focus({
    id: session.botId,
    role: session.role,
    threadId: session.threadId,
    parentThreadId: session.threadId,
    workerThreadId: session.workerThreadId,
  });
  openThread(session.threadId);
}

/** A server timestamp after the first connected read distinguishes a new request from hydration. */
function useFreshRequests(needs: NeedsState | undefined) {
  const connection = useConnectionKind();
  const baseline = useRef<number | null>(null);
  const seen = useRef(new Set<string>());
  const [fresh, setFresh] = useState<Set<string>>(() => new Set());
  const items = needs?.status === "ready" && !needs.partial.length ? needs.items : null;
  useEffect(() => {
    const reset = () => {
      baseline.current = null;
      setFresh(new Set());
    };
    document.addEventListener("visibilitychange", reset);
    return () => document.removeEventListener("visibilitychange", reset);
  }, []);
  useEffect(() => {
    if (connection || !items || document.visibilityState === "hidden") {
      baseline.current = null;
      setFresh(new Set());
      return;
    }
    const now = Date.now();
    const previous = baseline.current;
    const arrivals = new Set<string>();
    for (const item of items) {
      if (previous !== null && item.since !== null && item.since > previous && item.since <= now
        && !seen.current.has(item.id)) arrivals.add(item.id);
    }
    seen.current = new Set(items.map((item) => item.id));
    baseline.current = now;
    setFresh(arrivals);
  }, [items, connection]);
  return fresh;
}

export function TeamRequests({ needs, onReview }: {
  needs: NeedsState | undefined;
  onReview(id?: string): void;
}) {
  const fresh = useFreshRequests(needs);
  if (!needs || needs.status === "loading") return null;
  if (needs.status === "error") {
    return <div className="ch-summary-row" role="alert">Can’t read what needs you<Button small onClick={needs.retry}>Retry</Button></div>;
  }
  const requests = [...new Map(needs.items.map((item) => [item.id, item])).values()];

  return (
    <section className="ch-overview" aria-label="Needs you">
      <h2>Needs you</h2>
      {!requests.length && !needs.partial.length ? <span className="ch-summary-copy">No pending requests</span> : null}
      {requests.slice(0, 3).map((item) => (
        <div className="ch-summary-row ch-request" key={item.id}>
          <BotFace role={botRoleOf(item)} state={botStateForPlainStatus(statusKeyOf(item.kind))} size={32} halo
            reaction={fresh.has(item.id) ? { id: item.id, kind: "look-up" } : undefined} />
          <div className="ch-summary-copy">
            <strong>{item.kind === "questions" && item.cost ? item.cost : item.title}</strong>
            <span>{scrubFrom(item.from, botRoleOf(item))}</span>
            {item.cost && item.kind !== "questions" ? <span>{item.cost}</span> : null}
          </div>
          <Button small tone="primary" onClick={() => onReview(item.id)}>Review request</Button>
          {item.thread ? <Button small tone="quiet" onClick={() => openThread(item.thread!)}>Open thread</Button> : null}
        </div>
      ))}
      {needs.partial.length ? <div className="ch-summary-row">Some requests are unavailable.<Button small onClick={needs.retry}>Retry</Button></div> : null}
      {requests.length > 3 ? <Button small tone="quiet" onClick={() => onReview()}>View all requests ({requests.length})</Button> : null}
    </section>
  );
}

export function TeamWork({ team }: { team: TeamSnapshot }) {
  const sessions = Object.values(team.presence).flatMap((entry) => entry.sessions)
    .filter((session) => session.state === "working" || session.state === "thinking" || session.state === "compacting")
    .sort((a, b) => Date.parse(b.updatedAt) - Date.parse(a.updatedAt));
  if (!sessions.length && !team.connection) return null;
  return (
    <section className="ch-overview" aria-label={team.connection ? "Last activity" : "Working now"}>
      <h2>{team.connection ? "Last activity" : "Working now"}</h2>
      {team.connection ? <span role="status">{team.connection === "offline" ? "Offline" : "Disconnected"}</span> : null}
      {sessions.map((session) => (
        <div className="ch-summary-row" key={JSON.stringify([session.threadId, session.botId])}>
          <BotFace role={session.role} size={32} state={team.connection ? "idle" : session.state} animated={team.connection ? false : undefined} />
          <div className="ch-summary-copy">
            <strong>{friendlyTaskTitle(session.threadTitle, "Untitled thread")}</strong>
            <span>{friendlyBotName(session.botName, session.role)} · {team.connection ? "" : friendlyTaskTitle(session.label, "Working") + " · "}
              Updated <time dateTime={session.updatedAt}>{when(session.updatedAt)}</time>
            </span>
          </div>
          <Button small tone="quiet" onClick={() => openSession(session)}>Open session</Button>
        </div>
      ))}
    </section>
  );
}

export function TeamResults({ team }: { team: TeamSnapshot }) {
  if (!team.results.length) return null;
  return (
    <section className="ch-overview" aria-label="Recent results">
      <h2>Recent results</h2>
      {team.results.map((result) => (
        <div className="ch-summary-row" key={JSON.stringify([result.threadId, result.botId])}>
          <div className="ch-summary-copy">
            <strong>{result.title}</strong>
            <span>{result.name} · {result.label} · Thread updated <time dateTime={result.updatedAt}>{when(result.updatedAt)}</time></span>
            {result.reason ? <span className="ch-result-error">{result.reason}</span> : null}
          </div>
          <Button small tone="quiet" onClick={() => openSession(result)}>Open session</Button>
        </div>
      ))}
    </section>
  );
}
