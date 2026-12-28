import { useMemo, useRef, useState } from "react";
import { ApiFailure } from "../../../api/client";
import type { FlowRunPage } from "../../../generated/FlowRunPage";
import type { FlowTaskArtifacts } from "../../../generated/FlowTaskArtifacts";
import type { FlowTaskDetail } from "../../../generated/FlowTaskDetail";
import { useConnection } from "../../../product/state/connection";
import { useUi } from "../../../product/state/ui";
import { ErrorState } from "../../../product/ui/states";
import { Button } from "../../../ui/controls";
import { useFlowTask, useRunPage, useTaskArtifacts } from "../flow/live/useFlow";
import { AddCheckDialog } from "./AddCheckDialog";
import { hasDesktopSave, revealSaved, savePage, type SaveFailure } from "./hostSave";
import { isClickableCrewPath, openCrewPathInCode } from "./link";
import { PlanSteps } from "./PlanSteps";
import { reportTitle } from "./proof/runReport";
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
import { RunProofDetail } from "./proof/RunProofDetail";
import { provedOf, shortHead, staleOf } from "./stale";
import { RunPageShape } from "./shape";
import "./runpage.css";

type Copy = { kind: "copied"; at: string } | { kind: "failed" } | null;

export interface SavedRunSnapshot {
  detail: FlowTaskDetail;
  run?: FlowRunPage;
  artifacts?: FlowTaskArtifacts;
}

const LIVE_ABSENT_REASON = "Live task not on this device";

/**
 * The Run page of one Crew task, built on this device from its Flow read and, when the service has it, the task's run read,
 * or opened read-only from a saved snapshot (`runpage-other-device`). Save as file hands the person a static page and Copy PR
 * comment puts Markdown on the clipboard; each is one click and nothing is uploaded. Verify checks this device's Ed25519
 * signature (`POST /api/crew/flow/runs/{id}/verify`) on demand and never blocks reading.
 */
export function RunPage({
  detail,
  projectId: explicitProjectId = null,
  pull = null,
  currentHead = null,
  onBack,
  slow,
  savedRun,
  savedArtifacts,
  fromSavedFile = false,
  liveTaskAbsent: liveTaskAbsentProp = false,
}: {
  detail: FlowTaskDetail;
  projectId?: string | null;
  pull?: number | null;
  /** The pull request's head now, from the pull request page's own read; null when that page does not know it. */ currentHead?:
    string | null;
  onBack?(): void;
  slow?: boolean;
  savedRun?: FlowRunPage;
  savedArtifacts?: FlowTaskArtifacts;
  fromSavedFile?: boolean;
  liveTaskAbsent?: boolean;
}) {
  const pushToast = useUi((state) => state.pushToast);
  const remote = useConnection((state) => state.remote);
  const taskId = detail.row.id.trim();
  const probeLive = fromSavedFile && taskId !== "" && !liveTaskAbsentProp;
  const taskProbe = useFlowTask(taskId, probeLive);
  const liveTaskAbsent =
    liveTaskAbsentProp
    || taskId === ""
    || (probeLive && taskProbe.error instanceof ApiFailure && taskProbe.error.status === 404);
  const fetchRun = !liveTaskAbsent && (!fromSavedFile || savedRun === undefined);
  const fetchArtifacts = !liveTaskAbsent && (!fromSavedFile || savedArtifacts === undefined);
  const runRead = useRunPage(taskId, fetchRun);
  const artifactsRead = useTaskArtifacts(taskId, fetchArtifacts);
  const noRunRead =
    runRead.error instanceof ApiFailure && runRead.error.status === 404;
  const runFailure = !liveTaskAbsent && !fromSavedFile && runRead.error && !noRunRead ? runRead.error : null;
  const findingsList = useRef<HTMLUListElement>(null);
  // An unsuccessful foreground read can retain the last successful response.
  const run = fromSavedFile && savedRun ? savedRun : runRead.error ? undefined : runRead.data ?? savedRun;
  const artifacts = artifactsRead.data ?? savedArtifacts;
  const model = useMemo(
    () => runPageModel(detail, new Date().toISOString(), run, artifacts, currentHead),
    [detail, run, artifacts, currentHead],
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
  const proof = useProof(
    detail.row,
    () => void runRead.reload(),
    stale || (proved && !proved.passed) ? currentHead : null,
    liveTaskAbsent ? LIVE_ABSENT_REASON : null,
  );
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
  const [addCheckOpen, setAddCheckOpen] = useState(false);
  const save = async (chosen: Include) => {
    setPanel(false);
    setLastChosen(chosen);
    const made = runPageModel(detail, new Date().toISOString(), run, artifacts, currentHead);
    const outcome = await savePage(
      fileNameOf(reportTitle(made, chosen)),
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
    pushToast("Download started");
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
      runPageModel(detail, new Date().toISOString(), run, artifacts, currentHead),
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
  const openRunFile = (path: string, line: number | null = null) =>
    openCrewPathInCode(path, { projectId: explicitProjectId, line });
  /** The checks the page lists: the proof's when one covers the pull request's head now, else the run's own. */
  const checkList = proved ? proved.checks : model.checkList;
  // The page is built from two reads, so its shape covers both (frame `runpage-loading`): the task read above, and this
  // task's run read. Drawn here too, or a quick task read beside a slow run read would draw the page over records it has
  // not read yet ("No check result yet.", the Planned marks). A 404 still ends the wait and draws the page.
  if (fetchRun && runRead.status === "loading" && savedRun === undefined) {
    return <RunPageShape slow={slow} />;
  }
  const headChipText = proved && !proved.passed
    ? `Run ${model.stateWord.toLowerCase()} · latest checks failed`
    : stale
      ? `Run ${model.stateWord.toLowerCase()} · stale`
      : proved?.passed
        ? `Run ${model.stateWord.toLowerCase()} · latest checks passed`
        : model.stateWord;
  const headChipFail = model.tone === "fail" || Boolean(proved && !proved.passed);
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
        <span className={`rp-chip ${headChipFail ? "rp-fail" : ""}`}>
          {headChipText}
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
      {liveTaskAbsent ? (
        <p className="rp-banner rp-other-device" role="status">
          Opened from a saved file · live task not on this device
        </p>
      ) : null}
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
          <dd>
            {model.files.length === 0 ? "None" : model.files.map((file, index) => (
              <span key={`${file}:${index}`}>
                {index > 0 ? ", " : null}
                {!liveTaskAbsent && isClickableCrewPath(file)
                  ? <button type="button" className="rp-file-link" title={`Open ${file} in Code`} onClick={() => openRunFile(file)}>{file}</button>
                  : file}
              </span>
            ))}
          </dd>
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
        {model.plan ? <PlanSteps steps={model.plan} /> : null}
      </div>

      <div className="rp-sec" id="rp-checks">
        <h3>Checks</h3>
        {!liveTaskAbsent && model.finished ? (
          <div className="rp-actions">
            <Button
              small
              disabled={remote}
              title={remote ? "Not available from another computer" : undefined}
              onClick={() => setAddCheckOpen(true)}
            >
              Add check
            </Button>
          </div>
        ) : null}
        {addCheckOpen ? (
          <AddCheckDialog
            taskId={taskId}
            onSaved={() => {
              setAddCheckOpen(false);
              pushToast("Check saved without re-running the task.");
              void runRead.reload();
            }}
            onClose={() => setAddCheckOpen(false)}
          />
        ) : null}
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
            <ul className="rp-checks">
              {checkList.map((one, at) => (
                <li key={at} className="rp-check">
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
        ) : null}
        {model.addedChecks.length > 0 ? (
          <ul aria-label="Added checks">
            {model.addedChecks.map((one) => (
              <li key={one.id}>
                <span className="rp-chip rp-planned">Saved · not run</span>{" "}
                <span className="rp-muted">{one.kind}</span> <code>{one.label}</code>
                <div className="rp-muted">
                  Proves: <span>{one.proves}</span>
                </div>
                {one.doesNotProve ? (
                  <div className="rp-muted">
                    Does not prove: <span>{one.doesNotProve}</span>
                  </div>
                ) : null}
              </li>
            ))}
          </ul>
        ) : null}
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
          ) : null}
        </div>
      ) : null}

      <div className="rp-sec">
        <h3>Findings</h3>
        {model.findings.length === 0 ? (
          <p className="rp-muted">No findings.</p>
        ) : (
          <ul ref={findingsList}>
            {model.findings.map((one, at) => (
              <li key={at} tabIndex={-1}>
                <b>{one.claim}</b>{" "}
                {!liveTaskAbsent && one.path
                  ? <button type="button" className="rp-file-link" title={`Open ${one.where} in Code`} onClick={() => openRunFile(one.path, one.line > 0 ? one.line : null)}><code>{one.where}</code></button>
                  : <code>{one.where}</code>}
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

      <RunProofDetail
        readOnly={fromSavedFile || !explicitProjectId || explicitProjectId !== run?.follow_up?.project_id || pull !== run?.pull?.number}
        showFinding={(index) => {
          const row = findingsList.current?.children.item(index);
          if (row instanceof HTMLElement) row.focus();
        }}
        listedCount={model.findings.length}
        detail={detail}
        run={run ?? null}
        taskId={taskId}
        currentHead={currentHead}
        liveTaskAbsent={liveTaskAbsent}
      />
    </section>
  );
}
