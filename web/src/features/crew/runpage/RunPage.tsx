import { useMemo, useState } from "react";
import { ApiFailure } from "../../../api/client";
import type { FlowTaskDetail } from "../../../generated/FlowTaskDetail";
import { useWaited } from "../../../lib/motion";
import { useUi } from "../../../product/state/ui";
import { Empty, ErrorState } from "../../../product/ui/states";
import { Button } from "../../../ui/controls";
import { useFlowTask, useRunPage, useTaskArtifacts } from "../flow/live/useFlow";
import { hasDesktopSave, revealSaved, savePage, type SaveFailure } from "./hostSave";
import { PlanSteps } from "./PlanSteps";
import { PublishDialog } from "./PublishDialog";
import {
  fileNameOf,
  runPageHtml,
  runPageMarkdown,
  runPageModel,
  type Include,
} from "./runExport";
import { SaveError, SavedNotice } from "./SaveNotice";
import { ProofBanners, useProof } from "./ProofBanners";
import { provedOf, shortHead, staleOf } from "./stale";
import { RunPageShape } from "./shape";
import "./runpage.css";

type Copy = { kind: "copied"; at: string } | { kind: "failed" } | null;

const Planned = ({ why }: { why: string }) => (
  <span className="rp-chip rp-planned" title={why}>
    Planned
  </span>
);

/**
 * The Run page of one Crew task, built on this device from its Flow read and, when the service has it, the task's run read.
 * Save as file hands the person a static page and Copy PR comment puts Markdown on the clipboard; each is one click and
 * nothing is sent anywhere. A 404 run read means this service has none, so the page keeps the Flow-based Planned marks; any
 * other failure is reported beside the page without dropping it. What neither read carries (the plan, the signed proof,
 * another device) stays Planned, never filled in. The pull request's URL and head come from the run read; when the pull
 * request is at another head than the run published, the page says so (frame `runpage-stale`) and shows nothing when
 * either head is unknown.
 */
export function RunPage({
  detail,
  pull = null,
  currentHead = null,
  onBack,
  slow,
}: {
  detail: FlowTaskDetail;
  pull?: number | null;
  /** The pull request's head now, from the pull request page's own read; null when that page does not know it. */ currentHead?:
    string | null;
  onBack?(): void;
  slow?: boolean;
}) {
  const pushToast = useUi((state) => state.pushToast);
  const runRead = useRunPage(detail.row.id);
  const artifactsRead = useTaskArtifacts(detail.row.id);
  const noRunRead =
    runRead.error instanceof ApiFailure && runRead.error.status === 404;
  const runFailure = runRead.error && !noRunRead ? runRead.error : null;
  const run = runRead.data ?? undefined;
  const artifacts = artifactsRead.data ?? undefined;
  const model = useMemo(
    () => runPageModel(detail, new Date().toISOString(), run, artifacts),
    [detail, run, artifacts],
  );
  // The checks a person ran on the head the pull request is at now, when there are any: the page compares the stored proof's head
  // with the pull request's own, which the run read cannot know. A proof for that head replaces the stale banner.
  const proved = useMemo(
    () => provedOf(model.pull, currentHead),
    [model.pull, currentHead],
  );
  const stale = useMemo(
    () => (proved ? null : staleOf(model.pull, currentHead)),
    [model.pull, currentHead, proved],
  );
  const proof = useProof(detail.row, () => void runRead.reload());
  const [copy, setCopy] = useState<Copy>(null);
  /** A file was saved on this device, so the PR comment says so and carries no path (frame `runpage-publish-menu`). */
  const [saved, setSaved] = useState(false);
  const [panel, setPanel] = useState(false);
  /** Where the last save went, kept in this component only: never in the comment, a store or the URL (frame `runpage-published`). */
  const [where, setWhere] = useState<{ path: string; at: Date } | null>(null);
  const [failure, setFailure] = useState<{ why: SaveFailure | null } | null>(
    null,
  );
  const [revealNote, setRevealNote] = useState<{
    save: Date;
    text: string;
  } | null>(null);
  const [lastChosen, setLastChosen] = useState<Include | null>(null);
  const save = async (chosen: Include) => {
    setPanel(false);
    setLastChosen(chosen);
    const made = runPageModel(detail, new Date().toISOString(), run, artifacts);
    const outcome = await savePage(
      fileNameOf(made.title),
      runPageHtml(made, chosen),
    );
    if (outcome.kind === "cancelled") return;
    if (outcome.kind === "failed") {
      // The desktop shell's failure is drawn in the page with its reason (frame `runpage-publish-error`); a browser download has none.
      if (hasDesktopSave()) return setFailure({ why: outcome.failure });
      return pushToast("Couldn’t save the file.");
    }
    setSaved(true);
    setFailure(null);
    setRevealNote(null);
    if (outcome.path) {
      setWhere({ path: outcome.path, at: new Date() });
      return;
    }
    pushToast(
      hasDesktopSave() ? "Run page saved on this device" : "Download started",
    );
  };
  const reveal = async () => {
    if (!where) return;
    const { path, at } = where;
    const outcome = await revealSaved(path);
    // The note belongs to the save it checked (not just its path, which a re-save can repeat) and shows only while that save is current.
    setRevealNote(
      outcome === "shown"
        ? null
        : {
            save: at,
            text:
              outcome === "missing"
                ? "The file is gone from that place. Save it again to get it back."
                : "Couldn’t show the file in its folder.",
          },
    );
  };
  const copyText = async (text: string): Promise<boolean> => {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      pushToast("Couldn’t copy. The clipboard is unavailable.");
      return false;
    }
  };
  const copyComment = async (chosen: Include) => {
    setPanel(false);
    const text = runPageMarkdown(
      runPageModel(detail, new Date().toISOString(), run, artifacts),
      pull,
      saved,
      chosen,
    );
    try {
      await navigator.clipboard.writeText(text);
      setCopy({
        kind: "copied",
        at: new Date().toISOString().slice(0, 16).replace("T", " ") + " UTC",
      });
    } catch {
      setCopy({ kind: "failed" });
      pushToast("Couldn’t copy. The clipboard is unavailable.");
    }
  };
  /** The checks the page lists: the proof's when one covers the pull request's head now, else the run's own. */
  const checkList = proved ? proved.checks : model.checkList;
  // The page is built from two reads, so its shape covers both (frame `runpage-loading`): the task read above, and this
  // task's run read. Drawn here too, or a quick task read beside a slow run read would draw the page over records it has
  // not read yet ("No check result yet.", the Planned marks). A 404 still ends the wait and draws the page.
  if (runRead.status === "loading") return <RunPageShape slow={slow} />;
  return (
    <section className="rp" aria-label="Run page">
      <div className="rp-head">
        {onBack ? (
          <Button small onClick={onBack}>
            Task
          </Button>
        ) : null}
        <h2 tabIndex={-1} data-page-title>
          {model.title}
        </h2>
        <span className={`rp-chip ${model.tone === "fail" ? "rp-fail" : ""}`}>
          {model.stateWord}
        </span>
        <span className="rp-muted">
          Crew {model.crew} · round {model.round} · {model.madeAt}
        </span>
      </div>
      <div className="rp-actions">
        {where ? (
          <span className="rp-chip">Saved</span>
        ) : (
          <span className="rp-muted">On this device. Nothing is uploaded.</span>
        )}
        <span className="rp-spacer" />
        {where ? (
          <Button small onClick={() => void reveal()}>
            Show in folder
          </Button>
        ) : null}
        <Button small onClick={() => setPanel(true)}>
          Save as file
        </Button>
        <Button small onClick={() => setPanel(true)}>
          Copy PR comment
        </Button>
      </div>
      <p className="rp-muted">
        <span className="rp-chip">Preview</span> Workers run as you, with your
        machine’s permissions.
      </p>
      {panel ? (
        <PublishDialog
          model={model}
          pull={pull}
          saved={saved}
          onSave={(chosen) => void save(chosen)}
          onCopy={(chosen) => void copyComment(chosen)}
          onClose={() => setPanel(false)}
        />
      ) : null}
      {failure ? (
        <SaveError
          failure={failure.why}
          onChooseAnother={() => {
            if (lastChosen) void save(lastChosen);
            else setPanel(true);
          }}
          onChooseSections={() => {
            setFailure(null);
            setPanel(true);
          }}
          onCopyError={(text) => void copyText(text)}
        />
      ) : null}
      {where && !failure ? (
        <SavedNotice
          key={where.path}
          path={where.path}
          at={where.at}
          note={revealNote?.save === where.at ? revealNote.text : null}
          onCopyPath={copyText}
        />
      ) : null}
      {runFailure ? (
        <div className="rp-sec">
          <ErrorState
            compact
            title="Can’t read this run’s details"
            failure={runFailure}
            onRetry={() => void runRead.reload()}
          />
        </div>
      ) : null}
      {copy ? (
        <p className="rp-status" role="status">
          {copy.kind === "copied"
            ? `Copied to the clipboard on ${copy.at}. Paste it into a comment on ${pull != null ? `pull request #${pull}` : "the pull request"} yourself.`
            : "Couldn’t copy. The clipboard is unavailable."}
        </p>
      ) : null}
      <ProofBanners stale={stale} proved={proved} proof={proof} />
      {model.tone === "fail" ? (
        <p className="rp-banner" role="alert">
          {model.stateWord}: this run did not pass. Check the checks and the
          findings before relying on it.
        </p>
      ) : null}

      <div className="rp-sec">
        <h3>Brief</h3>
        <p>{model.purpose}</p>
        <dl>
          <dt>Files</dt>
          <dd>{model.files.length === 0 ? "None" : model.files.join(", ")}</dd>
          <dt>Budget</dt>
          <dd>{model.budget}</dd>
          <dt>Route</dt>
          <dd>{model.route ?? "Not routed yet"}</dd>
        </dl>
        {model.hasRun ? (
          model.prompt ? (
            <>
              <h4>Prompt</h4>
              <p>{model.prompt.text}</p>
              <p className="rp-muted">{model.prompt.note}</p>
            </>
          ) : (
            <p className="rp-muted">No prompt was saved for this task.</p>
          )
        ) : null}
        {model.plan ? (
          <PlanSteps steps={model.plan} />
        ) : (
          <p className="rp-muted">
            Prompt and plan <Planned why="The Flow read carries the brief's purpose only" />
          </p>
        )}
      </div>

      <div className="rp-sec">
        <h3>Checks</h3>
        <p
          className={
            (proved ? !proved.passed : model.checksFailed)
              ? "rp-fail"
              : undefined
          }
        >
          {proved
            ? `${proved.passed ? "Passed" : "Did not pass"} on ${shortHead(proved.head)}`
            : stale && model.checks
              ? `${model.checksFailed ? "Did not pass" : "Passed"} on ${stale.proof}`
              : (model.checks ?? "No check result yet.")}
        </p>
        {checkList ? (
          checkList.length === 0 ? (
            <p className="rp-muted">No checks were recorded for this run.</p>
          ) : (
            <ul>
              {checkList.map((one, at) => (
                <li key={at}>
                  <b>{one.outcome}</b> <code>{one.command}</code>
                  {stale ? (
                    <>
                      {" "}
                      <span className="rp-chip rp-planned">Stale</span>
                    </>
                  ) : null}
                  <div className="rp-muted">
                    {one.exitCode != null ? (
                      <span>exit {one.exitCode}</span>
                    ) : (
                      <span>no exit code</span>
                    )}
                    {one.duration ? (
                      <>
                        {" "}
                        · <span>{one.duration}</span>
                      </>
                    ) : null}
                    {one.commit ? (
                      <>
                        {" "}
                        · <span>commit {one.commit}</span>
                      </>
                    ) : null}
                  </div>
                  <div className="rp-muted">
                    Proves: <span>{one.proves}</span>
                  </div>
                  {one.evidence.length > 0 ? (
                    <ul
                      className="rp-evidence"
                      aria-label="What the page check saw"
                    >
                      {one.evidence.map((line, index) => (
                        <li key={index} className="rp-muted">
                          {line}
                        </li>
                      ))}
                    </ul>
                  ) : null}
                </li>
              ))}
            </ul>
          )
        ) : (
          <p className="rp-muted">
            Each check's command, exit code, duration and what it proves{" "}
            <Planned why="The Flow read carries counts, never a check" />
          </p>
        )}
        {model.runTruncated ? (
          <p className="rp-muted">A list of this run was cut at its cap.</p>
        ) : null}
      </div>

      {model.notVerified ? (
        <div className="rp-sec">
          <h3>Not verified</h3>
          {model.notVerified.length === 0 ? (
            <p className="rp-muted">Nothing was recorded as not verified.</p>
          ) : (
            <ul>
              {model.notVerified.map((line, at) => (
                <li key={at}>{line}</li>
              ))}
            </ul>
          )}
        </div>
      ) : null}

      {model.hasRun ? (
        <div className="rp-sec">
          <h3>Commit and pull request</h3>
          <dl>
            <dt>Commit</dt>
            <dd>{model.commit ?? "No commit recorded."}</dd>
            <dt>Pull request</dt>
            <dd>
              {model.pull ? (
                <>
                  {model.pull.number != null ? (
                    <span>#{model.pull.number}</span>
                  ) : (
                    <span>Not numbered yet</span>
                  )}
                  {model.pull.branch ? (
                    <>
                      {" "}
                      · <code>{model.pull.branch}</code>
                    </>
                  ) : null}
                  {model.pull.commit ? (
                    <>
                      {" "}
                      · <code>{model.pull.commit}</code>
                    </>
                  ) : null}
                </>
              ) : (
                "This task made no pull request."
              )}
            </dd>
          </dl>
          {model.pull?.url || model.pull?.head ? (
            <dl>
              {model.pull.url ? (
                <>
                  <dt>Address</dt>
                  <dd>
                    <code>{model.pull.url}</code>
                  </dd>
                </>
              ) : null}
              {model.pull.head ? (
                <>
                  <dt>Published head</dt>
                  <dd>
                    <code>{model.pull.head}</code>
                  </dd>
                </>
              ) : null}
            </dl>
          ) : (
            <p className="rp-muted">
              Pull request URL and head (the stale proof){" "}
              <Planned why="The read has no pull request URL or head" />
            </p>
          )}
        </div>
      ) : null}

      <div className="rp-sec">
        <h3>Findings</h3>
        {model.findings.length === 0 ? (
          <p className="rp-muted">No findings.</p>
        ) : (
          <ul>
            {model.findings.map((one, at) => (
              <li key={at}>
                <b>{one.claim}</b> <code>{one.where}</code>
                <div className="rp-muted">
                  {one.who} · {one.severity} · {one.check} · {one.status}
                  {one.blocks ? " · blocks" : ""}
                </div>
              </li>
            ))}
          </ul>
        )}
        {model.findingsOmitted > 0 ? (
          <p className="rp-muted">
            {model.findingsOmitted} more findings are not listed.
          </p>
        ) : null}
        <p className="rp-muted">
          Only confirmed findings block. Model reviews are advisory.
        </p>
      </div>

      {model.gates.length > 0 ? (
        <div className="rp-sec">
          <h3>Gates</h3>
          <ul>
            {model.gates.map((gate, at) => (
              <li key={at}>{gate}</li>
            ))}
          </ul>
        </div>
      ) : null}
      {model.merge ? (
        <div className="rp-sec">
          <h3>Merge</h3>
          <p>{model.merge}</p>
        </div>
      ) : null}

      <div className="rp-sec">
        <h3>
          Signed proof <Planned why="Signing the result is not in the beta" />
        </h3>
        <p className="rp-muted">
          Signing the result and verifying it are not in the beta. This page is
          a snapshot of this device’s records.
        </p>
        <div>
          <Button small disabled title="Planned: verifying is not in the beta">
            Verify <span className="rp-planned">(Planned)</span>
          </Button>
        </div>
        <p className="rp-muted">
          Opening this page from another device{" "}
          <Planned why="The page is built from this device's records" />
        </p>
      </div>
    </section>
  );
}

/** The Run page of a task by id: reads the task, then draws it. While it reads, the page's own shape is drawn past a
 * 400 ms wait (frame `runpage-loading`), never before, so a quick read shows the page and no skeleton. The wait is owned
 * here, so the page taking over from the tab's shape does not start a second one. */
export function RunTab({
  task,
  pull,
  currentHead = null,
  onBack,
}: {
  task: string;
  pull: number | null;
  currentHead?: string | null;
  onBack?(): void;
}) {
  const read = useFlowTask(task);
  const slow = useWaited(true);
  if (read.status === "loading") return <RunPageShape slow={slow} />;
  if (!read.data) {
    return read.error instanceof ApiFailure && read.error.status === 404 ? (
      <Empty title="This run isn’t in Flow" />
    ) : (
      <ErrorState
        title="Can’t read this run"
        failure={read.error}
        onRetry={() => void read.reload()}
      />
    );
  }
  return (
    <RunPage
      detail={read.data}
      pull={pull}
      currentHead={currentHead}
      onBack={onBack}
      slow={slow}
    />
  );
}
