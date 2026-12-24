import { useEffect, useMemo, useRef, useState } from "react";
import { checkConnectionNow, useConnectionKind } from "../../../product/state/connection";
import { navigate } from "../../../product/state/route";
import { NativeButton, StatusPill } from "../../../ui/native";
import { BotFace, useBotSessionFocus, type BotFaceStyle, type BotReaction, type BotRole } from "../bot-faces";
import { ledgerTime, when } from "../flow/live/model";
import { botRoleOf, scrubFrom, statusKeyOf } from "../needsyou/NeedsYou";
import type { NeedsState } from "../needsyou/useNeedsYou";
import { botStateForPlainStatus, friendlyBotName, friendlyTaskTitle } from "./crewFormat";
import { resolveConfiguredBotAvatar } from "./crewProfileModel";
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
  if (!requests.length && !needs.partial.length) return null;

  return (
    <section className="ch-overview" aria-label="Needs you">
      <h2>Needs you</h2>
      {requests.slice(0, 3).map((item) => {
        const statusKey = statusKeyOf(item.kind);
        const isFresh = fresh.has(item.id);
        const role = botRoleOf(item);
        const avatar = resolveConfiguredBotAvatar(global, item.project ? projects[item.project] : undefined, role, item.workerRole);
        return (
        <div className="ch-summary-row ch-request cr-request-card" key={item.id}>
          <BotFace role={role} faceStyle={avatar.faceStyle} shape={avatar.silhouetteShape} color={avatar.color} sunglasses={avatar.sunglasses} phaseSeed={item.workerRole ?? role} state={botStateForPlainStatus(statusKey)} size={32} halo
            reaction={isFresh
              ? statusKey === "waiting"
                ? { id: JSON.stringify(["waiting", item.id]), kind: "waiting", attempt: item.thread, phase: item.kind }
                : { id: JSON.stringify(["failure", item.id]), kind: "failure", attempt: item.thread, phase: item.kind }
              : undefined} />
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
        );
      })}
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

function SessionRows({ sessions, stale = false, reactionFor }: {
  sessions: LiveTeamSession[];
  stale?: boolean;
  reactionFor?: (session: LiveTeamSession) => BotReaction | undefined;
}) {
  const global = useCrewProfiles((state) => state.global);
  return sessions.map((session) => {
    const reaction = reactionFor?.(session);
    const avatar = resolveConfiguredBotAvatar(global, undefined, session.role, session.botId, { face_style: session.faceStyle, botName: session.botName });
    return (
    <div className="ch-summary-row" key={JSON.stringify([session.threadId, session.botId])}>
      <BotFace role={session.role} faceStyle={avatar.faceStyle} shape={avatar.silhouetteShape} color={avatar.color} sunglasses={avatar.sunglasses} phaseSeed={session.botId} size={32} state={stale ? "idle" : session.state}
        animated={stale && !reaction ? false : undefined} reaction={reaction} />
      <div className="ch-summary-copy">
        <strong>{friendlyTaskTitle(session.threadTitle, "Untitled thread")}</strong>
        <span>{friendlyBotName(session.botName, session.role)} · {stale ? "Updated " : friendlyTaskTitle(session.label, "Working") + " · Updated "}
          <time dateTime={session.updatedAt}>{stale ? ledgerTime(session.updatedAt) : when(session.updatedAt)}</time>
          {stale ? " · last known" : ""}
        </span>
      </div>
      <NativeButton variant="ghost" size="sm" onClick={() => openSession(session)}>
        Open session
      </NativeButton>
    </div>
    );
  });
}

/** The clock time of the newest last-known row, for the connection notice copy. */
function lastKnownClock(sessions: readonly LiveTeamSession[]): string | null {
  let latest: { at: number; value: string } | null = null;
  for (const session of sessions) {
    const at = Date.parse(session.updatedAt);
    if (!Number.isFinite(at)) continue;
    if (!latest || at > latest.at) latest = { at, value: ledgerTime(session.updatedAt) };
  }
  return latest?.value ?? null;
}

export function TeamWork({ team }: { team: TeamSnapshot }) {
  // One quiet settle per lost connection, never one per render or poll.
  const lossToken = useMemo(
    () => team.connection === "offline" || team.connection === "service-down"
      ? `${team.connection}:${Date.now()}` : undefined,
    [team.connection],
  );
  const lossReaction = (session: LiveTeamSession): BotReaction | undefined => lossToken
    ? {
        kind: "failure",
        id: JSON.stringify(["connection", lossToken, session.threadId, session.botId]),
        phase: "connection",
      }
    : undefined;
  const showingLast = lastKnownClock(team.lastActivity);
  const showingLastSentence = showingLast ? `Showing last activity from ${showingLast}.` : null;
  const connection = team.connection;
  const headline = connection === "offline"
    ? "Offline · Reconnect to refresh sessions"
    : connection === "service-down"
      ? "Disconnected"
      : connection === "refreshing"
        ? "Refreshing sessions…"
        : "Some sessions are unavailable.";
  // Reviewed Pass 619 copy: the connection row names what is shown and the specific next step.
  // Offline has no button because the online event refreshes sessions automatically.
  const secondary = connection === "offline"
    ? [showingLastSentence, "Sessions refresh automatically when the device reconnects."].filter(Boolean).join(" ")
    : connection === "service-down"
      ? showingLast
        ? `Can’t reach Orbyn. Last updated ${showingLast}.`
        : "Can’t reach Orbyn."
      : connection === "refreshing"
        ? showingLastSentence
        : null;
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
            <div className="ch-summary-copy">
              <strong>{headline}</strong>
              {secondary ? <span>{secondary}</span> : null}
            </div>
            {connection === "service-down" ? (
              <NativeButton variant="secondary" size="sm" onClick={() => checkConnectionNow()}>
                Check again
              </NativeButton>
            ) : null}
            {!connection ? (
              <NativeButton variant="secondary" size="sm" onClick={team.retry}>
                Retry
              </NativeButton>
            ) : null}
          </div>
          <SessionRows sessions={team.lastActivity} stale reactionFor={lossReaction} />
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
