import type { JsonValue } from "../../api/types";
import type { TimelineEntry } from "./types";

export interface PiNotifyView {
  text: string;
  label: string;
  tone: TimelineEntry["tone"];
}

const LEVELS: Record<string, { label: string; tone: TimelineEntry["tone"] }> = {
  error: { label: "Extension error", tone: "error" },
  warning: { label: "Extension warning", tone: "attention" },
  warn: { label: "Extension warning", tone: "attention" },
};

/** Reads a `pi.notify` custom event payload, or null when it has no message to show. */
export function readPiNotify(value: JsonValue): PiNotifyView | null {
  if (typeof value !== "object" || value === null || Array.isArray(value)) return null;
  const message = typeof value.message === "string" ? value.message.trim() : "";
  if (message === "") return null;
  const title = typeof value.title === "string" ? value.title.trim() : "";
  const rawLevel =
    typeof value.level === "string"
      ? value.level
      : typeof value.notifyType === "string"
        ? value.notifyType
        : "";
  const meta = LEVELS[rawLevel.trim().toLowerCase()] ?? {
    label: "Extension notice",
    tone: "neutral" as const,
  };
  return {
    text: title ? `${title}: ${message}` : message,
    label: meta.label,
    tone: meta.tone,
  };
}
