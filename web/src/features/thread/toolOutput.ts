import { prettyJson } from "../../lib/format";

const DROPPED_OUTPUT_RE = /^\[output not kept(?::[^\]]*)?\]$/i;
const CWD_ONLY_KEYS = new Set(["cwd", "workdir", "working_directory", "workingDirectory"]);

export const DROPPED_OUTPUT_LABEL = "Output not kept (this run had many tools)";

const readText = (body: Record<string, unknown>, ...keys: string[]): string | null => {
  for (const key of keys) {
    const value = body[key];
    if (typeof value === "string" && value.trim()) return value;
  }
  return null;
};

const readCount = (body: Record<string, unknown>, key: string): number | null => {
  const value = body[key];
  return typeof value === "number" && Number.isFinite(value) ? value : null;
};

/** True when `EventShaper` dropped this tool's output body past `MAX_SNAPSHOTS`. */
export function isDroppedOutputNotice(value: string | null | undefined): boolean {
  return typeof value === "string" && DROPPED_OUTPUT_RE.test(value.trim());
}

export interface DroppedFileSummary {
  path: string;
  additions: number | null;
  deletions: number | null;
  type: string | null;
}

export interface DroppedMetadataSummary {
  files: DroppedFileSummary[];
  error: string | null;
  exitCode: number | null;
}

export function formatDroppedFile(file: DroppedFileSummary): string {
  const counts =
    file.additions !== null || file.deletions !== null
      ? ` (+${file.additions ?? 0} −${file.deletions ?? 0})`
      : "";
  return `${file.path}${counts}`;
}

/** Parses compact structured JSON preserved by `EventShaper` past `MAX_SNAPSHOTS`. */
export function parseDroppedMetadata(value: string | null | undefined): DroppedMetadataSummary | null {
  if (!value) return null;
  const trimmed = value.trim();
  if (!trimmed.startsWith("{")) return null;
  try {
    const raw: unknown = JSON.parse(trimmed);
    if (!raw || typeof raw !== "object" || Array.isArray(raw)) return null;
    const record = raw as Record<string, unknown>;
    if (!isDroppedOutputNotice(typeof record.output === "string" ? record.output : null)) return null;
    const rawFiles: unknown[] = [];
    const meta =
      record.metadata && typeof record.metadata === "object" && !Array.isArray(record.metadata)
        ? (record.metadata as Record<string, unknown>)
        : null;
    if (Array.isArray(meta?.files)) rawFiles.push(...meta.files);
    else if (meta?.filediff && typeof meta.filediff === "object") rawFiles.push(meta.filediff);
    else if (Array.isArray(record.files)) rawFiles.push(...record.files);
    const files: DroppedFileSummary[] = rawFiles.flatMap((entry): DroppedFileSummary[] => {
      if (!entry || typeof entry !== "object" || Array.isArray(entry)) return [];
      const obj = entry as Record<string, unknown>;
      const path = readText(obj, "relativePath", "filePath", "path");
      if (!path) return [];
      return [
        {
          path,
          additions: readCount(obj, "additions"),
          deletions: readCount(obj, "deletions"),
          type: readText(obj, "type", "status"),
        },
      ];
    });
    const error = typeof record.error === "string" && record.error.trim() ? record.error.trim() : null;
    const exitCode = readCount(record, "exitCode");
    if (files.length === 0 && error === null && exitCode === null) return null;
    return { files, error, exitCode };
  } catch {
    return null;
  }
}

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
