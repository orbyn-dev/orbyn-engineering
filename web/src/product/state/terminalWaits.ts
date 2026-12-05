import { create } from "zustand";

/**
 * The terminals that wait for the person, as the Crew inbox and the sidebar's count need them (docs/cli-agent-attention.md). The
 * attention store of the terminal panel writes it and installs the two actions, so the Crew feature never imports the panel.
 */
export interface TerminalWait {
  /** The service's id of the waiting episode: a new wait of the same terminal has a new id. */
  id: string;
  threadId: string;
  terminalId: string;
  terminalTitle: string;
  /** The engine's name for a person: "Claude Code", "Codex". */
  engine: string;
  kind: "question" | "yes_no" | "secret";
  /** When the terminal last printed (epoch milliseconds). */
  since: number;
  /** The terminal's own last line, plain text. For a secret, only the prompt's label, never its text. */
  line: string;
}

/** What the app says for a secret prompt: it never takes the value, and never shows the prompt's own text. */
export const SECRET_WHY = "Orbyn does not take passwords, tokens or keys here. Type it in the terminal, where it stays hidden.";

interface Waits {
  waits: readonly TerminalWait[];
  /** Hides one wait on this device only; changes nothing on the service. */
  dismiss(id: string): void;
  /** Goes to the thread and brings the terminal forward. Writes nothing to the terminal. */
  open(target: { threadId: string; terminalId: string }): void;
}

export const useTerminalWaits = create<Waits>(() => ({ waits: [], dismiss: () => undefined, open: () => undefined }));

export function setTerminalWaits(waits: readonly TerminalWait[]): void {
  useTerminalWaits.setState({ waits });
}

export function setTerminalWaitActions(actions: Pick<Waits, "dismiss" | "open">): void {
  useTerminalWaits.setState(actions);
}
