import type { TerminalInfo } from "../../../api/types";
import { ConfirmDialog } from "../../../ui/Dialog";
import { formatTerminalCwd } from "./terminalCwd";

const listNames = (names: string[]) => (names.length > 1 ? `${names.slice(0, -1).join(", ")} and ${names.at(-1)}` : (names[0] ?? ""));
const count = (n: number) => (n === 2 ? "both of them" : `all ${n} of them`);
const paneLabel = (pane: TerminalInfo) => {
  const cwd = formatTerminalCwd(pane.cwd);
  return cwd ? `${pane.title} (${cwd})` : pane.title;
};

/** The confirmation for ending a running terminal (one pane) or a split tab (every pane, "End all"). Cancel has focus. */
export function EndDialog({ panes, onConfirm, onClose }: { panes: TerminalInfo[]; onConfirm(): Promise<void>; onClose(): void }) {
  const running = panes.filter((pane) => pane.alive).map(paneLabel);
  const panesWithCwd = panes.filter((pane) => formatTerminalCwd(pane.cwd) !== null);
  const tab = panes.length > 1;
  return (
    <ConfirmDialog title={tab ? "End this tab?" : "End this terminal?"} confirmLabel={tab ? "End all" : "End"} tone="danger" cancelFocus onConfirm={onConfirm} onClose={onClose}>
      {tab ? (
        <p>
          This tab has {panes.length} terminals and {listNames(running)} {running.length > 1 ? "are" : "is"} still running. Ending the tab ends {count(panes.length)} and stops {running.length > 1 ? "them" : listNames(running)}.
        </p>
      ) : (
        <p>{running[0]} is still running. Ending the terminal stops it.</p>
      )}
      {panesWithCwd.length > 0 ? (
        tab ? (
          <ul className="term-end-cwds">
            {panesWithCwd.map((pane) => (
              <li key={pane.id}>
                <span>{pane.title}</span>
                <code title={pane.cwd}>{pane.cwd}</code>
              </li>
            ))}
          </ul>
        ) : (
          <p className="term-end-cwd">
            <code title={panesWithCwd[0]!.cwd}>{panesWithCwd[0]!.cwd}</code>
          </p>
        )
      ) : null}
    </ConfirmDialog>
  );
}
