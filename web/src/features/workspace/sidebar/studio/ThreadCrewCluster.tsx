import { memo, useMemo } from "react";
import { BotFace } from "../../../crew";
import type { DelegatedBotSummary } from "../threadBots";
import { summarizeThreadCrewCluster } from "./projectDockModel";
import "./projectDock.css";

interface ThreadCrewClusterProps {
  bots: readonly DelegatedBotSummary[];
}

export const ThreadCrewCluster = memo(function ThreadCrewCluster({
  bots,
}: ThreadCrewClusterProps) {
  const cluster = useMemo(() => summarizeThreadCrewCluster(bots), [bots]);
  if (!cluster) return null;

  return (
    <span className="studio-thread-crew" data-thread-crew-cluster="true">
      <span
        className="studio-avatar-stack"
        role="group"
        aria-label={cluster.groupLabel}
      >
        {cluster.avatars.map((bot) => (
          <span key={bot.id} className="studio-mini-face" aria-hidden="true">
            <BotFace
              role={bot.role}
              faceStyle={bot.faceStyle}
              shape={bot.shape}
              color={bot.color}
              state={bot.state}
              size={16}
              halo={false}
            />
          </span>
        ))}
      </span>
      <span className="studio-crew-chip" data-tone={cluster.tone}>
        {cluster.statusText}
      </span>
    </span>
  );
});
