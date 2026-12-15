import { isDroppedOutputNotice, parseDroppedMetadata } from "../../../product/timeline/toolOutput";
import type { ToolItem } from "../../../product/timeline/types";

export type Evidence =
  | { kind: "log"; text: string; truncated: boolean }
  | { kind: "summary"; text: string; exitCode: number | null }
  | { kind: "missing" | "redacted" | "empty" };

const CUT = "[cut off here; the full output is in the raw item]";
const MAX_EXCERPT = 4096;
const hidden = /\[(?:hidden|redacted)(?::[^\]]*)?\]/i;
const omitted = /\[output not kept(?::[^\]]*)?\]/i;

/** A dropped final snapshot can still have a real, separately streamed excerpt. */
export function evidenceFor(tool: Pick<ToolItem, "result" | "output">): Evidence {
  let fallback: Evidence = { kind: "empty" };
  for (const value of [tool.result, tool.output]) {
    if (!value?.trim()) continue;
    if (hidden.test(value)) return { kind: "redacted" };
    const metadata = parseDroppedMetadata(value);
    if (metadata) {
      const lines = [...metadata.files.map((file) => file.path), metadata.error,
        metadata.exitCode === null ? null : `Exit code ${metadata.exitCode}`];
      const text = lines.filter((line) => line && !omitted.test(line)).join("\n");
      fallback = text ? { kind: "summary", text, exitCode: metadata.exitCode } : { kind: "missing" };
      continue;
    }
    if (isDroppedOutputNotice(value) || omitted.test(value)) {
      if (fallback.kind === "empty") fallback = { kind: "missing" };
      continue;
    }
    const body = value.split(CUT, 1)[0]?.trimEnd() ?? "";
    if (body) return { kind: "log", text: body.slice(0, MAX_EXCERPT), truncated: body.length > MAX_EXCERPT || value.includes(CUT) };
  }
  return fallback;
}

/** The endpoint addresses a call by thread and engine id. Engine ids can recur across runs. */
export function storedEvidence(record: unknown, tool: ToolItem): string {
  if (!record || typeof record !== "object" || !("item_id" in record) || record.item_id !== tool.callId ||
      !("run_id" in record) || !tool.runId || record.run_id !== tool.runId) {
    return "This stored item could not be matched to the original run.";
  }
  if (!("raw" in record) || record.raw == null) return "No stored output is available.";
  const text = JSON.stringify(record.raw, null, 2);
  if (hidden.test(text)) return "This stored item is redacted.";
  if (omitted.test(text)) return "Full output unavailable";
  return text;
}
