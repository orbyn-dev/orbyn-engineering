import { ledgerTime, ledgerWords } from "./model";
import { useTaskLedger } from "./useFlow";
import "./flow-live.css";

/**
 * The task zoom's "Restart history" (frame `kc8-resumed-timeline`, `kc8-resumed-stopped-again-timeline`): the service's own
 * fixed lines for this task from `GET /api/crew/tasks/{id}/ledger`, oldest first, each as a time and a sentence. No actor
 * and no worker line is drawn, because the route carries none. Nothing is drawn while reading, when the read fails, when
 * the service has no such route or when the task has no entry this build can word.
 */
export function RestartHistory({ id }: { id: string }) {
  const read = useTaskLedger(id);
  const lines = (read.data ?? []).flatMap((line) => {
    const words = ledgerWords(line);
    return words === null ? [] : [{ key: line.id, at: line.at, time: ledgerTime(line.at), words }];
  });
  if (lines.length === 0) return null;
  return (
    <section className="fv-box" aria-label="Restart history">
      <h3>Restart history</h3>
      <ol className="fv-history-list">
        {lines.map((line) => (
          <li key={line.key}>
            {line.time ? <time className="fv-muted" dateTime={line.at}>{line.time}</time> : null}
            <span>{line.words}</span>
          </li>
        ))}
      </ol>
    </section>
  );
}
