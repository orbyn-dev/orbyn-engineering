import { Fragment, useEffect, useId, useRef, useState } from "react";
import { Loader2 } from "lucide-react";
import { NETWORK_ERROR } from "../../../../api/client";
import { useLayoutWidth } from "../../../../lib/useLayout";
import { toFailure } from "../../../../lib/useAsync";
import { navigate, routeHref } from "../../../../product/state/route";
import { useVisibleProjects, useWorkspace } from "../../../../product/state/workspace";
import { Empty, ErrorState, Loading } from "../../../../product/ui/states";
import { useUi } from "../../../../product/state/ui";
import { useCrewFlag } from "../../../../product/state/connection";
import { Frame } from "../../shared/Frame";
import { Ic } from "../../shared/parts";
import { EvidenceId } from "../LessonParts";
import { useLessons } from "../useLessons";
import { markSkillAdded } from "./marks";
import {
  ALL_PROJECTS,
  APPROVING_BANNER,
  DEFAULT_SELECTION_NOTE,
  REFUSED_FOOT,
  UNKNOWN_FOOT,
  REVIEW_BANNER,
  REVIEW_FOOT,
  REVIEW_NOTE,
  REVIEW_NOTE_BUSY,
  SKILLS_LOCAL,
  STALE_APPROVE_OFF_WAITING,
  activeLessons,
  lessonsWord,
  linesWord,
  proposalName,
  skillText,
  staleWords,
} from "./model";
import { skillProposalsApi } from "./api";
import { isNarrow } from "./ProposalsSection";
import type { SkillProposal } from "./types";
import { useProposals } from "./useProposals";
import "./proposals.css";

const back = (repo: string) =>
  routeHref({ name: "settings", section: "crew", crewPage: "lessons", repo });

/**
 * One proposal's review page (KC9): the whole SKILL.md in an editable box, the facts around it, and Approve under it. It is
 * opened from a proposal's Review, on the Lessons page or on the Skills page's Proposed card. Nothing is drawn, and no route
 * is read, while Crew Preview is off or the address names no proposal; a proposal that is no longer open draws nothing, as
 * the read has no such row to describe.
 */
export function SkillProposalPage({ id, repo }: { id?: string; repo?: string }) {
  const on = useCrewFlag();
  const projects = useVisibleProjects();
  const failure = useWorkspace((state) => state.projects.error);
  const refresh = useWorkspace((state) => state.refreshProjects);
  useEffect(() => {
    if (on) void refresh();
  }, [on, refresh]);
  if (!on) return null;
  if (projects === null)
    return (
      <Frame sheet live>
        {failure ? <ErrorState title="Can’t read the projects" failure={failure} onRetry={() => void refresh()} /> : <Loading label="Reading projects" rows={2} />}
      </Frame>
    );
  // A named repository must be one the person sees; only an address that names none falls back to the first project.
  const named = repo !== undefined && repo !== "";
  const project = named ? projects.find((entry) => entry.id === repo) : projects[0];
  if (!project) return named ? null : <Frame sheet live><Empty title="No project to show" /></Frame>;
  if (!id) return <Frame sheet live><Empty title="No proposal to show" /></Frame>;
  return <ProposalReview key={`${project.id}:${id}`} id={id} repo={project.id} />;
}

/** The review form, once the proposal read answered: the text, the two confirm states and the write's four answers. */
function ProposalReview({ id, repo }: { id: string; repo: string }) {
  const proposals = useProposals(repo);
  // The review's stale note and its Based on row say how many source lessons are still active, so the page reads them.
  const lessons = useLessons(repo, "all");
  const layout = useLayoutWidth();
  const narrow = isNarrow(layout);
  const [text, setText] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  // False once the person left this review: a write already sent finishes, but it no longer moves the page.
  const here = useRef(true);
  const attemptedApprove = useRef(false);
  const alertRef = useRef<HTMLDivElement>(null);
  const refusalId = useId();
  useEffect(() => {
    here.current = true;
    return () => {
      here.current = false;
    };
  }, []);
  const [failure, setFailure] = useState<{ secret: boolean; message: string; code: string } | null>(null);
  useEffect(() => {
    if (!failure) return;
    const node = alertRef.current;
    if (!node) return;
    node.scrollIntoView?.({ block: "nearest" });
    node.focus?.({ preventScroll: true });
  }, [failure]);
  const proposal = proposals.status === "ready" ? proposals.list.proposals.find((one) => one.id === id && one.state === "open") : undefined;
  // The person's own words start from the text the read carried, once it has answered.
  useEffect(() => {
    if (proposal && text === null) setText(proposal.text);
  }, [proposal, text]);
  // A read that no longer holds this proposal open (the person's write got through before the connection failed, or it was
  // dismissed elsewhere) leaves nothing to review: the person goes back to the Lessons page, told what became of it.
  // Only a page that attempted Approve marks the skill as newly added; visiting an already-approved URL directly does not.
  const settled = proposals.status === "ready" ? proposals.list.proposals.find((one) => one.id === id) : undefined;
  const gone = proposals.status === "ready" && !proposal;
  useEffect(() => {
    if (!gone || !here.current) return;
    if (attemptedApprove.current && settled?.state === "approved") {
      markSkillAdded(settled.skill?.name ?? proposalName(settled), settled.lessons.length);
    } else {
      useUi.getState().pushToast("This proposal is not open any more.");
    }
    navigate({ name: "settings", section: "crew", crewPage: "lessons", repo });
  }, [gone, settled, repo]);
  if (proposals.status === "missing") return null;
  const head = (
    <>
      <BackToLessons repo={repo} />
      <h3 style={{ margin: "0", fontSize: "16px", fontWeight: 500, color: "var(--color-text)" }}>
        Crew › Proposed skill
        <span className="cx-cwpv">Preview</span>
      </h3>
    </>
  );
  if (proposals.status === "loading")
    return (
      <Frame sheet live>
        <div className="cx-cwsheet">
          {head}
          <Loading label="Reading the proposal" rows={3} />
        </div>
      </Frame>
    );
  if (proposals.status === "error")
    return (
      <Frame sheet live>
        <div className="cx-cwsheet">
          {head}
          <ErrorState title="Can’t read the proposal" failure={proposals.failure} onRetry={() => void proposals.reload()} />
        </div>
      </Frame>
    );
  if (!proposal) return null;
  const parsed = skillText(proposal.text);
  const title = parsed.name ?? proposalName(proposal);
  const active = lessons.status === "ready" ? activeLessons(proposal, lessons.list.lessons) : null;
  const padding = text ?? proposal.text;
  const lines = padding.length === 0 ? 0 : padding.split("\n").length;
  const send = async () => {
    if (busy) return;
    attemptedApprove.current = true;
    setBusy(true);
    setFailure(null);
    try {
      const answer = await skillProposalsApi.approve(proposal.id, { text: padding, rev: proposal.rev });
      markSkillAdded(answer.skill?.name ?? title, answer.lessons.length);
      if (here.current) navigate({ name: "settings", section: "crew", crewPage: "lessons", repo });
    } catch (error) {
      const one = toFailure(error);
      // A proposal that moved on is read again by the list it came from: the person goes back to it, told why.
      if (one.code === "stale" || one.code === "not_open") {
        useUi.getState().pushToast(one.message);
        if (here.current) navigate({ name: "settings", section: "crew", crewPage: "lessons", repo });
        return;
      }
      // The write may have reached the service before the connection failed: read the proposal again to see where it is.
      if (one.code === NETWORK_ERROR) void proposals.reload();
      else attemptedApprove.current = false;
      if (!here.current) return;
      setBusy(false);
      setFailure({ secret: one.code === "secret_refused", message: one.message, code: one.code });
    }
  };
  return (
    <Frame sheet live>
      <div className="cx-cwsheet">
        {head}
        {failure?.secret ? (
          <div id={refusalId} ref={alertRef} tabIndex={-1} className="cx-cwbn cx-red" role="alert" style={{ margin: "0", alignItems: "flex-start" }}>
            <Ic n="alert" sm style={{ marginTop: "1px", color: "var(--color-danger)" }} />
            <span>
              <Lead colon>{failure.message}</Lead>
            </span>
          </div>
        ) : failure ? (
          <div ref={alertRef} tabIndex={-1} className="cx-cwbn cx-red" role="alert" style={{ margin: "0", alignItems: "flex-start" }}>
            <Ic n="alert" sm style={{ marginTop: "1px", color: "var(--color-danger)" }} />
            <span className="cx-why">
              <b>Can’t add the skill</b>
              <span>{refusal(failure)}</span>
            </span>
            <span className="cx-acts">
              <button type="button" className="cx-ghost" onClick={() => void send()}>
                Try again
              </button>
            </span>
          </div>
        ) : busy ? (
          <div className="cx-cwbn" role="status" style={{ margin: "0" }}>
            <Ic n="info" sm />
            <span>{APPROVING_BANNER}</span>
          </div>
        ) : !proposal.can_approve ? (
          <div className="cx-fbx cx-amber" role="status" style={{ flexDirection: "row", gap: "8px", alignItems: "flex-start" }}>
            <Ic n="alert" sm />
            <span style={{ color: "var(--color-text)", fontSize: "13px" }}>
              <Lead colon>{active === null ? STALE_APPROVE_OFF_WAITING : staleWords(active)}</Lead>
            </span>
          </div>
        ) : (
          <div className="cx-cwbn" role="status" style={{ margin: "0" }}>
            <Ic n="info" sm />
            <span>
              <b>{REVIEW_BANNER}</b>
            </span>
          </div>
        )}
        <div className="cx-fbx">
          <h6>The proposal</h6>
          <div className="cx-ppfkv" style={{ gridTemplateColumns: narrow ? "minmax(0, 1fr)" : "120px minmax(0, 1fr)" }}>
            {parsed.name ? (
              <>
                <span>Name</span>
                <b style={{ fontFamily: "var(--font-mono)", fontSize: "12px" }}>{parsed.name}</b>
              </>
            ) : null}
            {parsed.description ? (
              <>
                <span>What it does</span>
                <b>{parsed.description}</b>
              </>
            ) : null}
            <span>Based on</span>
            <b>
              <BasedOn proposal={proposal} active={active} />
            </b>
            <span>Applies to</span>
            <b>
              {ALL_PROJECTS} <span style={{ color: "var(--color-muted)" }}>· {DEFAULT_SELECTION_NOTE}</span>
            </b>
            <span>Will be saved in</span>
            <b>
              {SKILLS_LOCAL} <span style={{ color: "var(--color-muted)" }}>(device-local)</span>
            </b>
          </div>
        </div>
        <div className="cx-t12fl">
          <span className="cx-t12lb">Skill text (SKILL.md){busy ? "" : ". You can edit it."}</span>
          <textarea
            className={["cx-pptext", "cx-input", busy ? "cx-readonly" : "", failure?.secret ? "cx-invalid" : ""].filter(Boolean).join(" ")}
            aria-label="Skill text"
            aria-multiline="true"
            aria-readonly={busy || undefined}
            aria-invalid={failure?.secret ? "true" : undefined}
            aria-describedby={failure?.secret ? refusalId : undefined}
            readOnly={busy}
            value={padding}
            onChange={(event) => {
              setText(event.target.value);
              if (failure?.secret) setFailure(null);
            }}
          />
          <span className="cx-t12lb" style={{ textAlign: "right" }}>
            {linesWord(lines)} · {padding.length} characters
          </span>
        </div>
        <p style={{ margin: "0", color: "var(--color-muted)", fontSize: "13px", lineHeight: 1.5 }}>
          {busy ? REVIEW_NOTE_BUSY : REVIEW_NOTE}
        </p>
        <div className="cx-ppfoot">
          {busy ? (
            <span role="status" style={{ display: "inline-flex", alignItems: "center", gap: "8px", color: "var(--color-textSoft)", fontSize: "12px" }}>
              <Loader2 size={14} className="spin" aria-hidden />
              Adding {title} to skills-local.
            </span>
          ) : failure ? (
            <span className="cx-hint">
              {failure.secret ? REVIEW_FOOT : failure.code === NETWORK_ERROR ? UNKNOWN_FOOT : REFUSED_FOOT}
            </span>
          ) : proposal.can_approve ? (
            <span className="cx-hint">{REVIEW_FOOT}</span>
          ) : null}
          <span className="cx-acts" style={{ flexWrap: narrow ? "wrap" : "nowrap" }}>
            <button
              type="button"
              className="cx-ghost"
              disabled={busy}
              onClick={() => navigate({ name: "settings", section: "crew", crewPage: "lessons", repo })}
            >
              Cancel
            </button>
            <button
              type="button"
              className="cx-btn"
              disabled={busy || !proposal.can_approve}
              aria-busy={busy || undefined}
              onClick={() => void send()}
            >
              {busy ? "Adding…" : "Approve"}
            </button>
          </span>
        </div>
        <p style={{ margin: "2px 0 0", display: "flex", gap: "6px", alignItems: "flex-start", color: "var(--color-muted)", fontSize: "12px", lineHeight: 1.45 }}>
          <Ic n="info" sm />
          <span>Workers run as you, with your machine’s permissions.</span>
        </p>
      </div>
    </Frame>
  );
}

/**
 * The review's Based on row: each source lesson's first evidence id, joined by " · ", with " and N more" when it holds
 * further ids; then the count of lessons the proposal was made from. A lesson with no evidence contributes nothing, so
 * its count still stands alone. The ids link as a lesson card's do: a task to its thread, an escape to Escapes.
 */
function BasedOn({ proposal, active }: { proposal: SkillProposal; active: number | null }) {
  const sources = proposal.lessons.filter((one) => one.evidence.length > 0);
  const count =
    !proposal.can_approve && active !== null
      ? `(${lessonsWord(active)} now, ${proposal.lessons.length} when it was proposed)`
      : lessonsWord(proposal.lessons.length);
  return (
    <>
      {sources.length > 0 ? (
        <>
          <span style={{ color: "var(--color-muted)" }}>
            {sources.map((one, index) => (
              <Fragment key={one.id}>
                {index > 0 ? " · " : null}
                <EvidenceId one={one.evidence[0]!} />
                {one.evidence.length > 1 ? ` and ${one.evidence.length - 1} more` : null}
              </Fragment>
            ))}
          </span>
          {" · "}
        </>
      ) : null}
      <span>{count}</span>
    </>
  );
}

/** The way back above the title. */
function BackToLessons({ repo }: { repo: string }) {
  return (
    <div style={{ display: "flex" }}>
      <a
        className="cx-t10r"
        href={back(repo)}
        style={{ marginLeft: "0", whiteSpace: "nowrap", display: "inline-flex", alignItems: "center", gap: "2px", color: "inherit" }}
      >
        <Ic n="left" sm />
        <span style={{ textDecoration: "underline", textUnderlineOffset: "2px" }}>Back to Lessons</span>
      </a>
    </div>
  );
}

/** The design bolds a sentence up to its colon ("Not saved:", "This proposal is stale:"); a sentence without one is drawn whole. */
function Lead({ colon, children }: { colon?: boolean; children: string }) {
  const at = colon ? children.indexOf(": ") : -1;
  if (at < 0) return <>{children}</>;
  return (
    <>
      <b>{children.slice(0, at + 1)}</b> {children.slice(at + 2)}
    </>
  );
}

/** What a failed approval says: the service's own words and, for a service refusal, that nothing was added. When the
 *  service did not answer, the write may have gone through, so the outcome is said to be unknown. */
function refusal(failure: { code: string; message: string }): string {
  return failure.code === NETWORK_ERROR
    ? "Check that the Orbyn service is running. Whether the skill was added is not known: the proposal is read again, and if it is still open your text is still here."
    : `${failure.message} Nothing was added. Your text is still here and the proposal is still open.`;
}
