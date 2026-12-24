import { useMemo, useState } from "react";
import { relativeTime } from "../../../lib/format";
import { pullChanged } from "../model/pullTopics";
import { useAsync } from "../../../lib/useAsync";
import { ErrorState, Loading } from "../../../product/ui/states";
import { NativeSelect } from "../../../ui/native";
import { pullsIn } from "../api";
import { repoPart, usePullRepo } from "./pullRepo";

/**
 * The pull request's activity: comments, reviews, commits and the rest. It is paginated on the forge, so it is read
 * only when something shows it (the Conversation tab); until then the tab's count is the comments' count.
 */
export function useTimelineEvents(projectId: string, number: number, enabled: boolean) {
  const repoId = usePullRepo(), api = pullsIn(repoId);
  return useAsync(
    `pull-timeline:${projectId}${repoPart(repoId)}:${number}:${enabled}`,
    (signal) => (enabled ? api.timeline(projectId, number, signal) : Promise.resolve(null)),
    { keep: true, refreshOn: pullChanged(projectId, number) },
  );
}

export type TimelineRead = ReturnType<typeof useAsync<import("../../../api/types").PullTimelineEvent[]>>;

export function Timeline({ projectId, number }: { projectId: string; number: number }) {
  return <TimelineList events={useTimelineEvents(projectId, number, true) as TimelineRead} />;
}

export function TimelineList({ events, hasConversation = false }: { events: TimelineRead; hasConversation?: boolean }) {
  const [kind, setKind] = useState("all");
  const kinds = useMemo(() => [...new Set((events.data ?? []).map((event) => event.kind))].sort(), [events.data]);
  if (events.status === "loading" || (events.status === "ready" && !events.data)) return <Loading label="Loading timeline" rows={4} />;
  if (events.status === "error") {
    return <ErrorState compact title="Couldn't load the timeline" failure={events.error} onRetry={events.reload} />;
  }
  if (!events.data || events.data.length === 0) return hasConversation ? null : <p className="muted">No activity yet.</p>;
  return (
    <>
      <NativeSelect
        ariaLabel="Filter activity"
        value={kind}
        options={[{ value: "all", label: "All activity" }, ...kinds.map((entry) => ({ value: entry, label: entry }))]}
        onChange={setKind}
      />
      <ol className="pull-timeline">
        {events.data
          .filter((event) => kind === "all" || event.kind === kind)
          .map((event, at) => (
            <li key={event.id || `${event.kind}:${at}`}>
              <span className="pull-actor">{event.actor ?? "Someone"}</span> {event.text ?? event.kind}
              {event.created_at ? <time>{relativeTime(event.created_at)}</time> : null}
            </li>
          ))}
      </ol>
    </>
  );
}
