export type DiffLine = { kind: "hunk" | "add" | "del" | "ctx" | "meta"; text: string };

/**
 * The lines of a patch as drawn. The raw git header (`diff --git`, `index`, `---`/`+++`, mode and
 * rename lines) is never shown: everything before the first hunk is dropped, and inside a hunk a
 * line is what its first character says, so a removed line that starts with `--` stays a removal.
 */
export function parsePatch(patch: string): DiffLine[] {
  const lines = patch.split("\n");
  if (lines.at(-1) === "") lines.pop();
  const first = lines.findIndex((text) => text.startsWith("@@"));
  if (first < 0) return [];
  return lines.slice(first).map((text) => {
    if (text.startsWith("@@")) return { kind: "hunk", text };
    if (text.startsWith("+")) return { kind: "add", text };
    if (text.startsWith("-")) return { kind: "del", text };
    if (text.startsWith("\\")) return { kind: "meta", text };
    return { kind: "ctx", text };
  });
}

export type Row = { line: DiffLine; oldNo: number | null; newNo: number | null; at: number };

/**
 * Each line with its own numbers: removed lines take an old-side number, added lines a new-side one and
 * unchanged lines both. A hunk header restarts both counts; metadata and headers have none.
 */
export function numberRows(lines: readonly DiffLine[]): Row[] {
  let oldNext = 0;
  let newNext = 0;
  return lines.map((line, at) => {
    if (line.kind === "hunk") {
      const match = /^@@ -(\d+)(?:,\d+)? \+(\d+)/.exec(line.text);
      oldNext = match?.[1] ? Number(match[1]) : 0;
      newNext = match?.[2] ? Number(match[2]) : 0;
      return { line, oldNo: null, newNo: null, at };
    }
    if (line.kind === "del") return { line, oldNo: oldNext > 0 ? oldNext++ : null, newNo: null, at };
    if (line.kind === "add") return { line, oldNo: null, newNo: newNext > 0 ? newNext++ : null, at };
    if (line.kind === "ctx") {
      return { line, oldNo: oldNext > 0 ? oldNext++ : null, newNo: newNext > 0 ? newNext++ : null, at };
    }
    return { line, oldNo: null, newNo: null, at };
  });
}

/** The number a row shows in a unified gutter: the old one for a removal, the new one for the rest. */
export const gutterNumber = (row: Row) => (row.line.kind === "del" ? row.oldNo : row.newNo);
