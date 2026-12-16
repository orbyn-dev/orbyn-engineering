import { useEffect, useRef, useState } from "react";
import { useConnectionKind } from "../../../product/state/connection";
import { navigate } from "../../../product/state/route";
import { NativeButton, StatusPill } from "../../../ui/native";
import { BotFace, useBotSessionFocus, type BotFaceStyle, type BotRole } from "../bot-faces";
import { when } from "../flow/live/model";
import { botRoleOf, scrubFrom, statusKeyOf } from "../needsyou/NeedsYou";
import type { NeedsState } from "../needsyou/useNeedsYou";
import { botStateForPlainStatus, friendlyBotName, friendlyTaskTitle } from "./crewFormat";
import { resolveConfiguredFaceStyle } from "./crewProfileModel";
import { useCrewProfiles } from "./crewProfileStore";
import type { LiveTeamSession, TeamSnapshot } from "./useCrewTeamPresence";

function openThread(id: string) {
  navigate({ name: "thread", id });
}

function openSession(session: { threadId: string; botId: string; role: BotRole; faceStyle?: BotFaceStyle; workerThreadId?: string | null }) {
  const focus = useBotSessionFocus.getState();
  if (session.role === "chief_of_staff") focus.clear();
  else focus.focus({
    id: session.botId,
    role: session.role,
    ...(session.faceStyle ? { faceStyle: session.faceStyle } : {}),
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
  const global = useCrewProfiles((state) => state.global);
  const projects = useCrewProfiles((state) => state.projects);
  if (!needs || needs.status === "loading") return null;
  if (needs.status === "error") {
    return (
      <div className="ch-summary-row" role="alert">
        Can’t read what needs you
        <NativeButton variant="secondary" size="sm" onClick={needs.retry}>
          Retry
        </NativeButton>
      </div>
    );
  }
  const requests = [...new Map(needs.items.map((item) => [item.id, item])).values()];

  return (
    <section className="ch-overview" aria-label="Needs you">
      <h2>Needs you</h2>
      {!requests.length && !needs.partial.length ? <span className="ch-summary-copy">No pending requests</span> : null}
      {requests.slice(0, 3).map((item) => (
        <div className="ch-summary-row ch-request cr-request-card" key={item.id}>
          <BotFace role={botRoleOf(item)} faceStyle={resolveConfiguredFaceStyle(global, item.project ? projects[item.project] : undefined, botRoleOf(item), item.workerRole)} phaseSeed={item.workerRole ?? botRoleOf(item)} state={botStateForPlainStatus(statusKeyOf(item.kind))} size={32} halo
            reaction={fresh.has(item.id) ? { id: item.id, kind: "look-up" } : undefined} />
          <div className="ch-summary-copy">
            <strong>{item.kind === "questions" && item.cost ? item.cost : item.title}</strong>
            <span>{scrubFrom(item.from, botRoleOf(item))}</span>
            {item.cost && item.kind !== "questions" ? <span>{item.cost}</span> : null}
          </div>
          <StatusPill
            tone="waiting"
            label={item.kind === "questions" ? "Question" : "Needs review"}
          />
          <div className="cr-request-actions">
            <NativeButton
              variant="primary"
              size="sm"
              className="cr-pill-btn"
              onClick={() => onReview(item.id)}
            >
              Review request
            </NativeButton>
            {item.thread ? (
              <NativeButton
                variant="secondary"
                size="sm"
                className="cr-pill-btn"
                onClick={() => openThread(item.thread!)}
              >
                Open thread
              </NativeButton>
            ) : null}
          </div>
        </div>
      ))}
      {needs.partial.length ? (
        <div className="ch-summary-row">
          Some requests are unavailable.
          <NativeButton variant="secondary" size="sm" onClick={needs.retry}>
            Retry
          </NativeButton>
        </div>
      ) : null}
      {requests.length > 3 ? (
        <NativeButton variant="ghost" size="sm" onClick={() => onReview()}>
          View all requests ({requests.length})
        </NativeButton>
      ) : null}
    </section>
  );
}

function SessionRows({ sessions, stale = false }: { sessions: LiveTeamSession[]; stale?: boolean }) {
  return sessions.map((session) => (
    <div className="ch-summary-row" key={JSON.stringify([session.threadId, session.botId])}>
      <BotFace role={session.role} faceStyle={session.faceStyle} phaseSeed={session.botId} size={32} state={stale ? "idle" : session.state} animated={stale ? false : undefined} />
      <div className="ch-summary-copy">
        <strong>{friendlyTaskTitle(session.threadTitle, "Untitled thread")}</strong>
        <span>{friendlyBotName(session.botName, session.role)} · {stale ? "" : friendlyTaskTitle(session.label, "Working") + " · "}
          Updated <time dateTime={session.updatedAt}>{when(session.updatedAt)}</time>
        </span>
      </div>
      <NativeButton variant="ghost" size="sm" onClick={() => openSession(session)}>
        Open session
      </NativeButton>
    </div>
  ));
}

export function TeamWork({ team }: { team: TeamSnapshot }) {
  return (
    <>
      {team.sessions.length > 0 ? (
        <section className="ch-overview" aria-label="Working now">
          <h2>Working now</h2>
          <SessionRows sessions={team.sessions} />
        </section>
      ) : null}
      {team.connection || team.unavailable ? (
        <section className="ch-overview" aria-label="Last activity">
          <h2>Last activity</h2>
          <div role="status" className="ch-summary-row">
            {team.connection === "offline" ? "Offline" : team.connection === "service-down" ? "Disconnected"
              : team.connection === "refreshing" ? "Refreshing sessions…" : "Some sessions are unavailable."}
            {!team.connection ? (
              <NativeButton variant="secondary" size="sm" onClick={team.retry}>
                Retry
              </NativeButton>
            ) : null}
          </div>
          <SessionRows sessions={team.lastActivity} stale />
        </section>
      ) : null}
    </>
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
          <NativeButton variant="ghost" size="sm" onClick={() => openSession(result)}>
            Open session
          </NativeButton>
        </div>
      ))}
    </section>
  );
}
