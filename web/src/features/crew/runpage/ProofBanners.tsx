import type { ReactNode } from "react";
import { Button } from "../../../ui/controls";
import { useTaskWrite, WriteStatus } from "../writes/TaskWrite";
import type { RunPageProof } from "./runExport";
import { shortHead, type Stale } from "./stale";

/**
 * "Run the checks again" (frame `runpage-stale`) is the person's own proof on the pull request's current head
 * (`POST /api/crew/tasks/{id}/prove-head`): the service checks that head out in a folder of its own, runs the task's checks there
 * and stores the evidence under that head. The run read then carries it, and the banner clears when it passed. It is not the Flow
 * zoom's re-run, which runs in the task's own checkout and stores nothing. It confirms first, shows its running, passed and failed
 * states in one status line, and reads the run again when the service answers.
 */
export function useProof(
  row: { id: string; name: string; state: string },
  reload: () => void,
  proofHead: string | null | undefined,
  disabledReason?: string | null,
  label = "Run the checks again",
) {
  const write = useTaskWrite({
    id: row.id,
    proofHead,
    name: row.name,
    allowCancel: false,
    allowRerun: false,
    allowProve: row.state === "passed" && !!proofHead && !disabledReason,
    onDone: reload,
  });
  const baseCan = write.can("prove");
  const can = disabledReason ? { enabled: false, why: disabledReason } : baseCan;
  const button = (
    <Button
      small
      disabled={!can.enabled}
      title={can.why ?? undefined}
      onClick={() => write.ask("prove")}
    >
      {label}
    </Button>
  );
  const op = write.op?.kind === "prove" ? write.op : undefined;
  return {
    button,
    status: op ? <WriteStatus id={row.id} op={op} /> : null,
    dialog: write.dialog,
  };
}

/**
 * What the page says about the pull request's head. Stale: the run published another head, with the button. A proof on the head it
 * is at now replaces that: passed, one quiet line; not passed, an alert and the button again. Then the proof's own status line (running,
 * passed, failed or the service's refusal) and the confirm.
 */
export function ProofBanners({
  stale,
  proved,
  proof,
}: {
  stale: Stale | null;
  proved: RunPageProof | null;
  proof: { button: ReactNode; status: ReactNode; dialog: ReactNode };
}) {
  return (
    <>
      {stale ? (
        <div className="rp-banner rp-stale-banner" role="status">
          <p>
            This pull request has new commits since this run. The proof covers{" "}
            {stale.proof}; the pull request is now at {stale.now}. The checks
            below are from the earlier commit.
          </p>
          {proof.button}
        </div>
      ) : null}
      {proved && !proved.passed ? (
        <div className="rp-banner rp-stale-banner" role="alert">
          <p>
            The checks did not pass on {shortHead(proved.head)}, the pull
            request’s latest commit.
          </p>
          {proof.button}
        </div>
      ) : null}
      {proved?.passed ? (
        <p className="rp-status" role="status">
          The checks passed on {shortHead(proved.head)}, the pull request’s
          latest commit.
        </p>
      ) : null}
      {proof.status}
      {proof.dialog}
    </>
  );
}
