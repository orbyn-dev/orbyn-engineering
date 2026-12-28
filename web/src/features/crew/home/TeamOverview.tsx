import { useEffect, useMemo, useRef, useState } from "react";
import { checkConnectionNow, useConnectionKind } from "../../../product/state/connection";
import { navigate } from "../../../product/state/route";
import { NativeButton } from "../../../ui/native";
import { BotFace, useBotSessionFocus, type BotFaceStyle, type BotReaction, type BotRole } from "../bot-faces";
import { ledgerTime, when } from "../flow/live/model";
import { botRoleOf, statusKeyOf } from "../needsyou/NeedsYou";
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

  const lead = requests.find((item) => fresh.has(item.id)) ?? requests[0];
  const leadRole = lead ? botRoleOf(lead) : null;
  const leadStatusKey = lead ? statusKeyOf(lead.kind) : null;
  const leadAvatar = lead && leadRole
    ? resolveConfiguredBotAvatar(global, lead.project ? projects[lead.project] : undefined, leadRole, lead.workerRole)
    : null;
  const leadFresh = lead ? fresh.has(lead.id) : false;
  const previewTitles = requests
    .slice(0, 2)
    .map((item) => (item.kind === "questions" && item.cost ? item.cost : item.title));
  const moreCount = requests.length - previewTitles.length;

  return (
    <section className="ch-overview" aria-label="Needs you">
      <h2>Needs you</h2>
      {lead && leadRole && leadStatusKey && leadAvatar ? (
        <div className="ch-summary-row ch-request cr-request-card">
          <BotFace
            role={leadRole}
            faceStyle={leadAvatar.faceStyle}
            shape={leadAvatar.silhouetteShape}
            color={leadAvatar.color}
            sunglasses={leadAvatar.sunglasses}
            phaseSeed={lead.workerRole ?? leadRole}
            state={botStateForPlainStatus(leadStatusKey)}
            size={28}
            halo
            reaction={leadFresh
              ? leadStatusKey === "waiting"
                ? { id: JSON.stringify(["waiting", lead.id]), kind: "waiting", attempt: lead.thread, phase: lead.kind }
                : { id: JSON.stringify(["failure", lead.id]), kind: "failure", attempt: lead.thread, phase: lead.kind }
              : undefined}
          />
          <div className="ch-summary-copy">
            <strong>
              {requests.length === 1 ? "1 request waiting in Inbox" : `${requests.length} requests waiting in Inbox`}
            </strong>
            <span>
              {previewTitles.join(" · ")}
              {moreCount > 0 ? ` · +${moreCount} more` : ""}
            </span>
          </div>
          <NativeButton
            variant="primary"
            size="sm"
            className="cr-pill-btn"
            onClick={() => onReview(requests.length === 1 ? requests[0]!.id : undefined)}
          >
            Open Inbox
          </NativeButton>
        </div>
      ) : null}
      {needs.partial.length ? (
        <div className="ch-summary-row">
          Some requests are unavailable.
          <NativeButton variant="secondary" size="sm" onClick={needs.retry}>
            Retry
          </NativeButton>
        </div>
      ) : null}
    </section>
  );
}

interface GroupedThreadSessions {
  threadId: string;
  primary: LiveTeamSession;
  sessions: LiveTeamSession[];
}

function groupSessionsByThread(sessions: readonly LiveTeamSession[]): GroupedThreadSessions[] {
  const byThread = new Map<string, GroupedThreadSessions>();
  for (const session of sessions) {
    const existing = byThread.get(session.threadId);
    if (!existing) {
      byThread.set(session.threadId, { threadId: session.threadId, primary: session, sessions: [session] });
      continue;
    }
    if (!existing.sessions.some((entry) => entry.botId === session.botId)) {
      existing.sessions.push(session);
    }
    if (Date.parse(session.updatedAt) > Date.parse(existing.primary.updatedAt)) {
      existing.primary = session;
    }
  }
  return [...byThread.values()];
}

function buildSessionAriaLabels(
  entries: ReadonlyArray<{ title: string; details: ReadonlyArray<string | undefined>; timeLabel?: string }>,
): string[] {
  const base = entries.map(({ title, details }) => {
    const context = details.map((part) => part?.trim()).filter(Boolean).join(", ");
    return context ? `Open session: ${title} (${context})` : `Open session: ${title}`;
  });
  const baseCounts = new Map<string, number>();
  for (const label of base) baseCounts.set(label, (baseCounts.get(label) ?? 0) + 1);
  const withTime = entries.map(({ timeLabel }, index) => {
    const label = base[index]!;
    if ((baseCounts.get(label) ?? 0) <= 1 || !timeLabel?.trim()) return label;
    return `${label}, ${timeLabel.trim()}`;
  });
  const timeCounts = new Map<string, number>();
  for (const label of withTime) timeCounts.set(label, (timeCounts.get(label) ?? 0) + 1);
  const seen = new Map<string, number>();
  return withTime.map((label) => {
    const total = timeCounts.get(label) ?? 0;
    if (total <= 1) return label;
    const next = (seen.get(label) ?? 0) + 1;
    seen.set(label, next);
    return `${label}, ${next} of ${total}`;
  });
}

function SessionRows({ sessions, stale = false, projectName, reactionFor }: {
  sessions: LiveTeamSession[];
  stale?: boolean;
  projectName?: string;
  reactionFor?: (session: LiveTeamSession) => BotReaction | undefined;
}) {
  const global = useCrewProfiles((state) => state.global);
  const groups = useMemo(() => groupSessionsByThread(sessions), [sessions]);
  const rows = groups.map(({ threadId, primary, sessions: activeBots }) => {
    const botLabels = activeBots.map((session) => friendlyBotName(session.botName, session.role));
    const threadTitle = friendlyTaskTitle(primary.threadTitle, "Untitled thread");
    const timeLabel = stale ? ledgerTime(primary.updatedAt) : when(primary.updatedAt);
    return { threadId, primary, activeBots, botLabels, threadTitle, timeLabel };
  });
  const ariaLabels = buildSessionAriaLabels(rows.map(({ threadTitle, botLabels, timeLabel }) => ({
    title: threadTitle,
    details: [projectName, botLabels.join(", ")],
    timeLabel,
  })));
  return rows.map(({ threadId, primary, activeBots, botLabels, threadTitle, timeLabel }, index) => {
    return (
      <div className="ch-summary-row" key={threadId}>
        <div className="ch-bot-avatars">
          {activeBots.slice(0, 3).map((session) => {
            const reaction = reactionFor?.(session);
            const avatar = resolveConfiguredBotAvatar(global, undefined, session.role, session.botId, {
              face_style: session.faceStyle,
              botName: session.botName,
            });
            return (
              <BotFace
                key={session.botId}
                role={session.role}
                faceStyle={avatar.faceStyle}
                shape={avatar.silhouetteShape}
                color={avatar.color}
                sunglasses={avatar.sunglasses}
                phaseSeed={session.botId}
                size={activeBots.length > 1 ? 28 : 32}
                state={stale ? "idle" : session.state}
                animated={stale && !reaction ? false : undefined}
                reaction={reaction}
              />
            );
          })}
        </div>
        <div className="ch-summary-copy">
          <strong>{threadTitle}</strong>
          <span>
            {botLabels.join(", ")} · {stale ? "Updated " : `${friendlyTaskTitle(primary.label, "Working")} · Updated `}
            <time dateTime={primary.updatedAt}>{timeLabel}</time>
            {stale ? " · last known" : ""}
          </span>
        </div>
        <NativeButton variant="ghost" size="sm" aria-label={ariaLabels[index]} onClick={() => openSession(primary)}>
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

export function TeamWork({ team, projectName }: { team: TeamSnapshot; projectName?: string }) {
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
          <SessionRows sessions={team.sessions} projectName={projectName} />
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
          <SessionRows sessions={team.lastActivity} stale projectName={projectName} reactionFor={lossReaction} />
        </section>
      ) : null}
    </>
  );
}

export function TeamResults({ team, projectName }: { team: TeamSnapshot; projectName?: string }) {
  if (!team.results.length) return null;
  const ariaLabels = buildSessionAriaLabels(team.results.map((result) => ({
    title: result.title,
    details: [projectName, result.name, result.label],
    timeLabel: when(result.updatedAt),
  })));
  return (
    <section className="ch-overview" aria-label="Recent results">
      <h2>Recent results</h2>
      {team.results.map((result, index) => (
        <div className="ch-summary-row" key={JSON.stringify([result.threadId, result.botId])}>
          <div className="ch-summary-copy">
            <strong>{result.title}</strong>
            <span>{result.name} · {result.label} · Thread updated <time dateTime={result.updatedAt}>{when(result.updatedAt)}</time></span>
            {result.reason ? <span className="ch-result-error">{result.reason}</span> : null}
          </div>
          <NativeButton variant="ghost" size="sm" aria-label={ariaLabels[index]} onClick={() => openSession(result)}>
            Open session
          </NativeButton>
        </div>
      ))}
    </section>
  );
}
