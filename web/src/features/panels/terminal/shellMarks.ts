/**
 * Shell-integration marks in terminal output: OSC 133 (FinalTerm) and OSC 633
 * (VS Code). A shell that emits them says where each command starts, where its
 * output starts and how it exited. Orbyn installs no integration into a shell;
 * a shell that emits none simply yields no commands here.
 */

/** A buffer row that follows scrolling, as an xterm marker does. */
export interface Row {
  readonly line: number;
  readonly isDisposed?: boolean;
  dispose?(): void;
}

export interface Position {
  row: Row;
  col: number;
}

export interface ShellCommand {
  /** Tells two runs of the same command apart; increases within one terminal. */
  seq: number;
  /** The command line, from an explicit 633;E mark or the text typed after the prompt. */
  command: string | null;
  outputStart: Row;
  /** Where the finish mark landed; null while the command still runs. */
  end: Position | null;
  /** Null while running, or when the shell reported no code. */
  exitCode: number | null;
}

/** A command that has finished and said what it was, as plain data: no rows, so it can leave the terminal. */
export interface FinishedCommand {
  seq: number;
  command: string;
  /** What the shell said, or null when it reported no code. */
  exitCode: number | null;
}

/** Reads the typed text from a column of one row up to, not including, another row. */
export type ReadText = (fromLine: number, fromCol: number, toLine: number) => string;

const KEPT = 500;

/** 633;E escapes `;` and other bytes as `\xHH`, and a backslash as `\\`. */
export function decodeCommandLine(raw: string): string {
  return raw.replace(/\\(\\|x([0-9a-fA-F]{2}))/g, (_, escaped: string, hex?: string) =>
    hex ? String.fromCharCode(parseInt(hex, 16)) : escaped,
  );
}

const exitOf = (value: string | undefined): number | null =>
  value !== undefined && /^-?\d+$/.test(value) ? Number(value) : null;

const EMPTY_ROWS: ReadonlySet<Row> = new Set();

function disposeRow(row: Row | null | undefined): void {
  if (row && !row.isDisposed) row.dispose?.();
}

export class ShellMarks {
  private commands: ShellCommand[] = [];
  private commandStart: Position | null = null;
  private commandLine: string | null = null;
  private next = 0;

  constructor(private readonly read: ReadText) {}

  /**
   * One OSC 133 or 633 sequence. `at` is called only for marks that need the
   * cursor, so a caller that creates markers makes none for the rest.
   */
  mark(ident: number, data: string, at: () => Position): void {
    if (ident !== 133 && ident !== 633) return;
    const [kind, ...rest] = data.split(";");
    switch (kind) {
      case "A": {
        this.closeRunning(at);
        const start = this.commandStart;
        this.commandStart = null;
        this.commandLine = null;
        if (start && !this.isRowReferenced(start.row)) disposeRow(start.row);
        return;
      }
      case "B": {
        const previous = this.commandStart;
        const next = at();
        this.commandStart = next;
        if (previous && previous.row !== next.row && !this.isRowReferenced(previous.row)) {
          disposeRow(previous.row);
        }
        return;
      }
      case "E":
        // Only 633 carries the command line; its optional nonce follows the line.
        if (ident === 633) this.commandLine = decodeCommandLine(rest[0] ?? "");
        return;
      case "C": {
        const here = at();
        this.closeRunning(() => here);
        const start = this.commandStart;
        const typed =
          this.commandLine ??
          (start && !start.row.isDisposed && start.row.line < here.row.line
            ? this.read(start.row.line, start.col, here.row.line)
            : null);
        const command = typed?.trim() ? typed.trim() : null;
        this.commands.push({ seq: this.next, command, outputStart: here.row, end: null, exitCode: null });
        this.next += 1;
        this.commandStart = null;
        this.commandLine = null;
        if (start && start.row !== here.row && !this.isRowReferenced(start.row)) {
          disposeRow(start.row);
        }
        if (this.commands.length > KEPT) {
          const evicted = this.commands.splice(0, this.commands.length - KEPT);
          this.disposeRows(
            evicted.flatMap((item) => [item.outputStart, item.end?.row]),
            this.referencedRows(),
          );
        }
        return;
      }
      case "D": {
        const running = this.commands.at(-1);
        if (running && running.end === null) {
          running.end = at();
          running.exitCode = exitOf(rest[0]);
        }
        return;
      }
      default:
        return;
    }
  }

  /** A command still open when the next prompt or command starts ended there, without a code. */
  private closeRunning(at: () => Position) {
    const running = this.commands.at(-1);
    if (running && running.end === null) running.end = at();
  }

  private referencedRows(): Set<Row> {
    const kept = new Set<Row>();
    if (this.commandStart) kept.add(this.commandStart.row);
    for (const command of this.commands) {
      kept.add(command.outputStart);
      if (command.end) kept.add(command.end.row);
    }
    return kept;
  }

  private isRowReferenced(row: Row): boolean {
    if (this.commandStart?.row === row) return true;
    return this.commands.some((command) => command.outputStart === row || command.end?.row === row);
  }

  private disposeRows(rows: Iterable<Row | null | undefined>, kept: ReadonlySet<Row>): void {
    const disposed = new Set<Row>();
    for (const row of rows) {
      if (!row || kept.has(row) || disposed.has(row)) continue;
      disposed.add(row);
      disposeRow(row);
    }
  }

  /** Disposes all tracked markers and clears stored commands and prompt state. */
  clear(): void {
    const rows: (Row | undefined)[] = [this.commandStart?.row];
    for (const command of this.commands) rows.push(command.outputStart, command.end?.row);
    this.commands = [];
    this.commandStart = null;
    this.commandLine = null;
    this.disposeRows(rows, EMPTY_ROWS);
  }

  /** Disposes all tracked markers; call during terminal teardown. */
  dispose(): void {
    this.clear();
  }

  /**
   * The commands that have finished and said what they were, oldest first, as plain data: what the
   * editor needs to remember how a line it ran ended. A command still running, or one whose line the
   * shell never showed, is left out.
   */
  finished(): readonly FinishedCommand[] {
    const out: FinishedCommand[] = [];
    for (const command of this.commands) {
      if (command.end !== null && command.command !== null) {
        out.push({ seq: command.seq, command: command.command, exitCode: command.exitCode });
      }
    }
    return out;
  }

  /**
   * The command whose output holds every selected row (zero-based buffer lines),
   * or null when the selection is not inside one command's output.
   */
  commandAt(startLine: number, endLine: number): ShellCommand | null {
    for (let at = this.commands.length - 1; at >= 0; at -= 1) {
      const command = this.commands[at];
      if (!command || command.outputStart.isDisposed) continue;
      if (startLine < command.outputStart.line) continue;
      const end = command.end;
      if (end && !end.row.isDisposed) {
        // The finish mark sits at the next prompt; its row counts only when output ended mid-line.
        const last = end.col > 0 ? end.row.line : end.row.line - 1;
        if (endLine > last) return null;
      }
      return command;
    }
    return null;
  }
}
