import { prettyJson } from "../../../lib/format";

export {
  DROPPED_OUTPUT_LABEL,
  formatDroppedFile,
  isDroppedOutputNotice,
  parseDroppedMetadata,
  type DroppedFileSummary,
  type DroppedMetadataSummary,
} from "../../../product/timeline/toolOutput";

const CWD_ONLY_KEYS = new Set(["cwd", "workdir", "working_directory", "workingDirectory"]);

/** Pretty-printed arguments, or empty string when absent, empty `{}`, or cwd-only metadata. */
export function meaningfulArgs(args: string): string {
  const trimmed = args.trim();
  if (!trimmed) return "";
  try {
    const value: unknown = JSON.parse(trimmed);
    if (value && typeof value === "object" && !Array.isArray(value)) {
      const entries = Object.entries(value as Record<string, unknown>).filter(([, v]) => {
        if (v === null || v === undefined) return false;
        if (typeof v === "string") return v.trim() !== "";
        return true;
      });
      if (entries.length === 0) return "";
      if (entries.every(([key]) => CWD_ONLY_KEYS.has(key))) return "";
    }
    return JSON.stringify(value, null, 2);
  } catch {
    return prettyJson(trimmed);
  }
}
