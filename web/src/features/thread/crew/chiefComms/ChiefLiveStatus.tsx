import { ChevronRight } from "lucide-react";
import { elapsed } from "../../../../lib/format";
import { useNow } from "../../../../lib/useNow";
import type { ToolItem } from "../../../../product/timeline/types";
import { openChiefActivity } from "./openChiefActivity";
import "./chiefComms.css";

/** True when a running tool call is the Chief user-comms MCP tool (`crew_tell_user`). */
export function isChiefTellUserTool(name: string): boolean {
  const trimmed = name.trim();
  return (
    trimmed === "crew_tell_user"
    || trimmed.endsWith("__crew_tell_user")
    || trimmed.endsWith(".crew_tell_user")
    || trimmed.endsWith(":crew_tell_user")
  );
}

/** Calm clickable status line for an active `tool_only` Chief turn; never exposes raw tool verbs. */
export function ChiefLiveStatus({
  threadId,
  runId,
  since,
  tools,
}: {
  threadId: string;
  runId: string;
  since: string;
  tools: readonly ToolItem[];
}) {
  const now = useNow(true);
  const drafting = tools.some((tool) => !tool.done && isChiefTellUserTool(tool.name));
  const elapsedText = elapsed(since, now);

  return (
    <button
      type="button"
      className="chief-live-status"
      data-chief-live-status={drafting ? "drafting" : "coordinating"}
      onClick={() => openChiefActivity(threadId, runId)}
    >
      <span className="chief-live-lead">
        <span className="chief-live-dot" aria-hidden />
        <span className="chief-live-label" role="status">
          {drafting ? (
            "Drafting update…"
          ) : (
            <>
              <span>Chief is coordinating…</span>
              {elapsedText ? (
                <span className="chief-live-elapsed" aria-live="off">
                  {elapsedText}
                </span>
              ) : null}
            </>
          )}
        </span>
      </span>
      <span className="chief-live-cue">
        Activity
        <ChevronRight size={13} aria-hidden />
      </span>
    </button>
  );
}
