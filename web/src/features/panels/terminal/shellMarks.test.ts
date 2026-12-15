// @vitest-environment node
import { describe, expect, it, vi } from "vitest";
import { decodeCommandLine, ShellMarks, type Position, type Row } from "./shellMarks";

/** A screen of plain rows; a mark lands at the cursor the test sets. */
function screen(rows: string[]) {
  let cursor: Position = { row: { line: 0 }, col: 0 };
  const marks = new ShellMarks((fromLine, fromCol, toLine) =>
    rows.slice(fromLine, toLine).map((row, at) => (at === 0 ? row.slice(fromCol) : row)).join("\n"),
  );
  return {
    marks,
    at(line: number, col = 0) {
      cursor = { row: { line }, col };
    },
    mark(ident: number, data: string) {
      marks.mark(ident, data, () => cursor);
    },
  };
}

describe("shell marks", () => {
  it("reads the typed command and exit code around a command's output (OSC 133)", () => {
    const term = screen(["$ ls nope", "ls: nope: No such file", "$ "]);
    term.at(0, 2);
    term.mark(133, "A");
    term.mark(133, "B");
    term.at(1);
    term.mark(133, "C");
    term.at(2);
    term.mark(133, "D;1");
    expect(term.marks.commandAt(1, 1)).toMatchObject({ command: "ls nope", exitCode: 1 });
    // The prompt after the output, and the command line itself, are not output.
    expect(term.marks.commandAt(1, 2)).toBeNull();
    expect(term.marks.commandAt(0, 0)).toBeNull();
  });

  it("prefers the 633;E command line and decodes its escapes", () => {
    expect(decodeCommandLine("echo a\\x3bb \\\\n")).toBe("echo a;b \\n");
    const term = screen(["> git status", "clean", "> "]);
    term.at(0, 2);
    term.mark(633, "B");
    term.mark(633, "E;git status\\x3b true;nonce");
    term.at(1);
    term.mark(633, "C");
    term.at(2);
    term.mark(633, "D;0");
    expect(term.marks.commandAt(1, 1)).toMatchObject({ command: "git status; true", exitCode: 0 });
  });

  it("keeps a running command open and closes an unmarked one at the next prompt", () => {
    const term = screen(["$ sleep 9", "tick", "tick", "$ "]);
    term.at(0, 2);
    term.mark(133, "B");
    term.at(1);
    term.mark(133, "C");
    expect(term.marks.commandAt(1, 2)).toMatchObject({ command: "sleep 9", exitCode: null, end: null });
    term.at(3);
    term.mark(133, "A");
    expect(term.marks.commandAt(1, 2)).toMatchObject({ exitCode: null, end: { col: 0 } });
    expect(term.marks.commandAt(1, 3)).toBeNull();
  });

  it("counts the finish row when output ended mid-line, and ignores other OSC numbers", () => {
    const term = screen(["$ printf hi", "hi$ "]);
    term.at(0, 2);
    term.mark(133, "B");
    term.at(1);
    term.mark(133, "C");
    term.at(1, 2);
    term.mark(133, "D;0");
    term.mark(7, "D;9");
    expect(term.marks.commandAt(1, 1)).toMatchObject({ command: "printf hi", exitCode: 0 });
  });

  it("yields nothing when the shell emits no marks", () => {
    expect(screen(["$ ls", "a", "$ "]).marks.commandAt(1, 1)).toBeNull();
  });
});

describe("the commands a shell finished", () => {
  it("lists each one with the code it reported, oldest first, and leaves a running command out", () => {
    const term = screen(["$ one", "a", "$ two", "b", "$ "]);
    term.at(0, 2);
    term.mark(133, "B");
    term.at(1);
    term.mark(133, "C");
    // Output started: the command is known but has not ended.
    expect(term.marks.finished()).toEqual([]);
    term.at(2);
    term.mark(133, "D;0");
    expect(term.marks.finished()).toEqual([{ seq: 0, command: "one", exitCode: 0 }]);
    term.at(2, 2);
    term.mark(133, "B");
    term.at(3);
    term.mark(133, "C");
    term.at(4);
    term.mark(133, "D;1");
    expect(term.marks.finished()).toEqual([
      { seq: 0, command: "one", exitCode: 0 },
      { seq: 1, command: "two", exitCode: 1 },
    ]);
  });

  it("leaves out a command whose line the shell never showed, and one that ended without a code keeps null", () => {
    const term = screen(["$ ", "$ ls", "out", "$ "]);
    // The command started and its output began on the same row: the shell showed no command line.
    term.at(0, 2);
    term.mark(133, "B");
    term.at(0, 5);
    term.mark(133, "C");
    term.at(1);
    term.mark(133, "D;0");
    // A second command that ends at the next prompt without a finish mark.
    term.at(1, 2);
    term.mark(133, "B");
    term.at(2);
    term.mark(133, "C");
    term.at(3);
    term.mark(133, "A");
    expect(term.marks.finished()).toEqual([{ seq: 1, command: "ls", exitCode: null }]);
  });

  it("gives each run its own sequence number, so two runs of one command stay apart", () => {
    const term = screen(["$ npm test", "a", "$ npm test", "b", "$ "]);
    for (const [line, code] of [[1, 1], [3, 0]] as const) {
      term.at(line - 1, 2);
      term.mark(133, "B");
      term.at(line);
      term.mark(133, "C");
      term.at(line + 1);
      term.mark(133, `D;${code}`);
    }
    expect(term.marks.finished()).toEqual([
      { seq: 0, command: "npm test", exitCode: 1 },
      { seq: 1, command: "npm test", exitCode: 0 },
    ]);
  });
});

function trackedRow(line: number, options: { isDisposed?: boolean; flipDisposed?: boolean } = {}) {
  const row: Row & { isDisposed: boolean; dispose: ReturnType<typeof vi.fn> } = {
    line,
    isDisposed: options.isDisposed ?? false,
    dispose: vi.fn(() => {
      if (options.flipDisposed ?? true) row.isDisposed = true;
    }),
  };
  return row;
}

describe("marker disposal", () => {
  it("disposes replaced commandStart rows on A, B, and C without touching shared or already-disposed rows", () => {
    const rows = Array.from({ length: 12 }, (_, index) => `$ cmd ${index}`);
    const marks = new ShellMarks((fromLine, fromCol, toLine) =>
      rows.slice(fromLine, toLine).map((row, at) => (at === 0 ? row.slice(fromCol) : row)).join("\n"),
    );

    const b1 = trackedRow(0);
    const b2 = trackedRow(0);
    const c2 = trackedRow(1);
    marks.mark(133, "B", () => ({ row: b1, col: 2 }));
    marks.mark(133, "B", () => ({ row: b2, col: 2 }));
    expect(b1.dispose).toHaveBeenCalledTimes(1);
    expect(b2.dispose).not.toHaveBeenCalled();

    marks.mark(133, "C", () => ({ row: c2, col: 0 }));
    expect(b2.dispose).toHaveBeenCalledTimes(1);
    expect(c2.dispose).not.toHaveBeenCalled();
    expect(marks.commandAt(1, 1)).toMatchObject({ command: "cmd 0" });

    // B followed by A disposes the abandoned commandStart.
    const b3 = trackedRow(2);
    const a3 = trackedRow(2);
    marks.mark(133, "B", () => ({ row: b3, col: 2 }));
    marks.mark(133, "A", () => ({ row: a3, col: 0 }));
    expect(b3.dispose).toHaveBeenCalledTimes(1);
    // a3 closed the previous running command (command 0), so it stays alive.
    expect(a3.dispose).not.toHaveBeenCalled();

    // Shared start.row === here.row on C is preserved, and already-disposed rows are skipped.
    const shared = trackedRow(3);
    marks.mark(133, "B", () => ({ row: shared, col: 2 }));
    marks.mark(133, "C", () => ({ row: shared, col: 4 }));
    expect(shared.dispose).not.toHaveBeenCalled();

    const already = trackedRow(4, { isDisposed: true });
    marks.mark(133, "B", () => ({ row: already, col: 2 }));
    marks.mark(133, "A", () => ({ row: trackedRow(5), col: 0 }));
    expect(already.dispose).not.toHaveBeenCalled();
  });

  it("disposes evicted commands past 500 while preserving a shared here.row boundary", () => {
    const marks = new ShellMarks((fromLine) => `cmd-${fromLine}`);
    const outputRows: ReturnType<typeof trackedRow>[] = [];

    // Close each command via the next command's C mark (no D), so evicted.end.row === survivor.outputStart.
    for (let index = 0; index < 501; index += 1) {
      const start = trackedRow(index * 2);
      const out = trackedRow(index * 2 + 1, { flipDisposed: false });
      outputRows.push(out);
      marks.mark(133, "B", () => ({ row: start, col: 0 }));
      marks.mark(133, "C", () => ({ row: out, col: 0 }));
    }

    expect(outputRows[0]!.dispose).toHaveBeenCalledTimes(1);
    expect(outputRows[1]!.dispose).not.toHaveBeenCalled();
    expect(marks.commandAt(outputRows[1]!.line, outputRows[1]!.line)).toMatchObject({ seq: 1 });

    const out501 = trackedRow(501 * 2 + 1, { flipDisposed: false });
    marks.mark(133, "B", () => ({ row: trackedRow(501 * 2), col: 0 }));
    marks.mark(133, "C", () => ({ row: out501, col: 0 }));
    expect(outputRows[0]!.dispose).toHaveBeenCalledTimes(1);
    expect(outputRows[1]!.dispose).toHaveBeenCalledTimes(1);
    expect(outputRows[2]!.dispose).not.toHaveBeenCalled();
  });

  it("clear() and dispose() deduplicate and dispose all remaining rows without double disposal", () => {
    const marks = new ShellMarks(() => "echo hi");
    const out0 = trackedRow(1, { flipDisposed: false });
    const end0 = trackedRow(2, { flipDisposed: false });
    const out1 = trackedRow(3, { flipDisposed: false });
    const pendingStart = trackedRow(4, { flipDisposed: false });

    marks.mark(133, "C", () => ({ row: out0, col: 0 }));
    marks.mark(133, "D;0", () => ({ row: end0, col: 0 }));
    // Same row for outputStart and end to check deduplication, plus an unclosed command and commandStart.
    marks.mark(133, "C", () => ({ row: out1, col: 0 }));
    marks.mark(133, "D;0", () => ({ row: out1, col: 2 }));
    marks.mark(133, "B", () => ({ row: pendingStart, col: 0 }));

    marks.clear();
    expect(out0.dispose).toHaveBeenCalledTimes(1);
    expect(end0.dispose).toHaveBeenCalledTimes(1);
    expect(out1.dispose).toHaveBeenCalledTimes(1);
    expect(pendingStart.dispose).toHaveBeenCalledTimes(1);
    expect(marks.finished()).toEqual([]);
    expect(marks.commandAt(1, 1)).toBeNull();

    // Subsequent clear/dispose must not dispose any row again.
    marks.clear();
    marks.dispose();
    expect(out0.dispose).toHaveBeenCalledTimes(1);
    expect(end0.dispose).toHaveBeenCalledTimes(1);
    expect(out1.dispose).toHaveBeenCalledTimes(1);
    expect(pendingStart.dispose).toHaveBeenCalledTimes(1);
  });
});
