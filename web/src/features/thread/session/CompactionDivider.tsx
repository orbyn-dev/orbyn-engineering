import { AlertCircle, Loader2, Minimize2 } from "lucide-react";
import type { JsonValue } from "../../../api/types";
import { compactedNoticeText } from "../../../product/timeline/compaction";

export type CompactionDividerState = "running" | "done" | "error";

export function compactionActivityProps(content: JsonValue): { text: string; state: CompactionDividerState } {
  const body = content && typeof content === "object" && !Array.isArray(content) ? content : null;
  const status = typeof body?.status === "string" ? body.status : null;
  if (status === "failed" || status === "error") {
    const errorMessage = typeof body?.error === "string"
      ? body.error
      : typeof body?.message === "string"
        ? body.message
        : null;
    return {
      text: errorMessage ? `Compaction failed · ${errorMessage}` : "Compaction failed",
      state: "error",
    };
  }
  if (status === "stopped" || status === "cancelled" || status === "canceled") {
    return { text: "Compaction stopped", state: "done" };
  }
  if (status === "running") {
    return { text: "Compacting conversation…", state: "running" };
  }
  return { text: compactedNoticeText(content), state: "done" };
}

export function CompactionDivider({
  text,
  minimapKey,
  state,
  tone = "neutral",
}: {
  text: string;
  minimapKey: string;
  state?: CompactionDividerState;
  tone?: "neutral" | "error";
}) {
  const resolvedState: CompactionDividerState = state ?? (tone === "error" ? "error" : "done");
  return (
    <div
      className="compaction-mark"
      role="separator"
      aria-label={text}
      data-minimap={minimapKey}
      data-state={resolvedState === "error" ? "error" : undefined}
    >
      <span className="compaction-line" aria-hidden />
      <span className="compaction-label">
        {resolvedState === "error" ? (
          <AlertCircle size={13} aria-hidden />
        ) : resolvedState === "running" ? (
          <Loader2 size={13} className="spin" aria-hidden />
        ) : (
          <Minimize2 size={13} aria-hidden />
        )}
        <span>{text}</span>
      </span>
      <span className="compaction-line" aria-hidden />
    </div>
  );
}
