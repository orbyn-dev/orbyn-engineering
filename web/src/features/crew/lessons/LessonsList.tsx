import { useRef, useState, type RefObject } from "react";
import type { ApiFailure } from "../../../api/client";
import type { Project } from "../../../api/types";
import { toFailure } from "../../../lib/useAsync";
import { Button } from "../../../ui/controls";
import { ToggleSwitch } from "../../../ui/native";
import { navigate } from "../../../product/state/route";
import type { Lesson, LessonFilter } from "./types";
import { dayOf } from "../autopilot/approvals/ledger";
import { ProjectChip } from "../escape/live/parts";
import { Frame } from "../shared/Frame";
import { lessonsApi } from "./api";
import { sourceWord } from "./model";
import { useLessons, type LessonsReady } from "./useLessons";
import { ProposalsSection } from "./proposals/ProposalsSection";
import { RuleProposalsInbox } from "./rules/RuleProposalsInbox";
import { LessonUndoToast } from "./UndoToast";
import { LessonSkillPill, ReadError, useReadRetryFocus } from "./LessonParts";
import { Loading } from "../../../product/ui/states";
import "./lessons.css";

/** The two caps the contract fixes: 50 lessons per repository and 20 for all of them. */
const REPO_CAP = 50;
const GLOBAL_CAP = 20;
/** The brief cap the contract fixes, drawn while the list is still being read (the read carries the live values). */
const DEFAULT_BRIEF_CAP = { lessons: 5, chars: 1500 } as const;

const SCOPE_WORD: Record<Lesson["scope"], string> = { repo: "This repository", global: "All repositories" };

/**
 * Crew Designs, the lessons list (KC5): the repository's introduction, the "data, not rules" banner, the
 * per-repository switch, the filter chips and the two groups (this repository, then all repositories). A read
 * only: this screen sends no write but the switch, and only a person's own click sends that. Edit, disable and
 * delete sit on a lesson's own card (part B); every row here only opens it.
 */
export function LessonsList({
  project,
  name,
  projects,
  onPick,
}: {
  project: string;
  name: string;
  projects: readonly Project[];
  onPick(id: string): void;
}) {
  const [filter, setFilter] = useState<LessonFilter>("all");
  const read = useLessons(project, filter);
  const headingRef = useRef<HTMLElement>(null);
  const missingHeadingRef = useRef<HTMLHeadingElement>(null);
  const pageRef = useRef<HTMLDivElement>(null);
  const retryFocus = useReadRetryFocus({
    isError: read.status === "error",
    refreshing: read.refreshing,
    error: read.failure,
    onRetry: () => void read.reload(),
    onRecover: () => {
      if (read.status === "missing") {
        const missingHeading = missingHeadingRef.current;
        if (missingHeading && !missingHeading.closest("[hidden], [inert]")) {
          missingHeading.focus({ preventScroll: true });
        }
        return;
      }
      const control = Array.from(
        pageRef.current?.querySelectorAll<HTMLElement>(
          'button[role="switch"]:not(:disabled), button:not(:disabled), a[href]',
        ) ?? [],
      ).find((el) => !el.closest(".cx-t10hd, [hidden], [inert]"));
      const fallback = headingRef.current && !headingRef.current.closest("[hidden], [inert]") ? headingRef.current : null;
      (control ?? fallback)?.focus({ preventScroll: true });
    },
  });
  // A service without the lessons routes answers 404 not_found: keep the page header and explain
  // that the service doesn't support Lessons without showing empty-list creation actions.
  if (read.status === "missing") {
    return (
      <Frame live>
        <div className="cx-cwpg">
          <div className="cx-t14pg cx-lspage">
            <div className="cx-t10hd">
              <b>Lessons</b>
              <span className="cx-rtag cx-lo">This device only</span>
            </div>
            <div className="cx-cwstate" style={{ margin: "32px auto 0" }}>
              <h3 ref={missingHeadingRef} tabIndex={-1} style={{ margin: 0, fontSize: 15, fontWeight: 500, color: "var(--color-text)" }}>
                Lessons aren’t available on this service
              </h3>
              <p role="status">This service doesn’t include the Lessons feature yet.</p>
              <Button
                small
                onClick={() => navigate({ name: "settings", section: "crew", ...(project ? { repo: project } : {}) })}
              >
                Back to Crew
              </Button>
            </div>
          </div>
        </div>
      </Frame>
    );
  }
  const cap = read.status === "ready" ? read.list.brief_cap : DEFAULT_BRIEF_CAP;
  return (
    <>
      <Frame live>
        <div className="cx-cwpg">
          <div ref={pageRef} className="cx-t14pg cx-lspage">
            <div className="cx-t10hd">
              <b ref={headingRef} tabIndex={-1}>Lessons</b>
              <span className="cx-rtag cx-lo">This device only</span>
              <span className="cx-t10sp">
                <ProjectChip name={name} projects={projects} current={project} onPick={onPick} />
              </span>
            </div>
            <p className="cx-lsintro">
              Learned on this device from repeated failures, confirmed escapes or reverts, and your corrections. Read, edit, toggle, promote, or delete any lesson.
            </p>
            <p className="cx-lsbanner">
              <b>Lessons are data, not rules.</b>{" "}
              <span>
                Workers receive up to {cap.lessons} lessons as brief text after routing. Lessons matching a task’s checks are excluded; routers, scores, verifiers, keys, leases, budgets, and checks never read them.
              </span>
            </p>
            {read.status === "loading" ? <Loading label="Reading lessons" rows={3} /> : null}
            {read.status === "error" ? (
              <ReadError failure={read.failure} onRetry={retryFocus.handleRetry} bannerRef={retryFocus.bannerRef} retryRef={retryFocus.retryRef} retrying={read.refreshing} />
            ) : null}
            {read.status === "ready" ? (
              <Ready read={read} project={project} name={name} filter={filter} onFilter={setFilter} headingRef={headingRef} />
            ) : null}
          </div>
        </div>
      </Frame>
      <LessonUndoToast onUndone={() => void read.reload()} />
    </>
  );
}

/** The switch's own row: the click sends the one PUT, the switch is busy while it does, and a failure keeps the old value. */
function SwitchRow({ read, project, name }: { read: LessonsReady; project: string; name: string }) {
  const [saving, setSaving] = useState(false);
  const [failure, setFailure] = useState<ApiFailure | null>(null);
  const list = read.list;
  const save = async (use_lessons: boolean) => {
    setSaving(true);
    setFailure(null);
    try {
      const answer = await lessonsApi.setUse({ repo: project, use_lessons });
      read.setList({ ...list, use_lessons: answer.use_lessons });
    } catch (error) {
      // Nothing is flipped until the service answers, so a refusal leaves the value the read carried.
      setFailure(toFailure(error));
    } finally {
      setSaving(false);
    }
  };
  return (
    <div className="cx-setrow">
      <div>
        <b>Use lessons in {name}</b>
        <small>
          Include up to {list.brief_cap.lessons} active lessons ({list.brief_cap.chars.toLocaleString("en-US")} chars max) in worker briefs.
        </small>
        {failure ? (
          <small role="alert" style={{ color: "var(--color-danger)" }}>
            Can’t save the setting: {failure.message}
          </small>
        ) : null}
      </div>
      <div className="cx-lstoggle" aria-busy={saving || undefined}>
        <ToggleSwitch
          className="setting-toggle-bare"
          label={`Use lessons in ${name}`}
          checked={list.use_lessons}
          disabled={saving}
          onChange={(checked) => void save(checked)}
        />
        <span className="cx-lstoggle-state">{saving ? "Saving…" : list.use_lessons ? "On" : "Off"}</span>
      </div>
    </div>
  );
}

/** One lesson: its text, where it came from, when it was learned, what it reached, and the state it is in. */
function LessonRow({ lesson, project, hidden }: { lesson: Lesson; project: string; hidden: boolean }) {
  const briefs = `${lesson.uses} ${lesson.uses === 1 ? "brief" : "briefs"}`;
  // A lesson that became a skill stops going into briefs while the skill exists, so its line says so instead of "last".
  const used = lesson.skill
    ? lesson.last_used_at
      ? `Used in ${briefs} · not used now, it is a skill`
      : "Not used now, it is a skill"
    : lesson.last_used_at
      ? `Used in ${briefs} · last ${dayOf(lesson.last_used_at)}`
      : "Not used yet";
  return (
    <div className="cx-lsrow">
      <div className="cx-lsmain">
        {lesson.skill ? <LessonSkillPill skill={lesson.skill} /> : null}
        <b>{lesson.text}</b>
        <div className="cx-lsmeta">
          <span>{sourceWord(lesson.source)}</span>
          <span>·</span>
          <span>Learned {dayOf(lesson.created_at)}</span>
          <span>·</span>
          <span>{used}</span>
        </div>
        <div className="cx-lstags">
          <span className="cx-apchip">{SCOPE_WORD[lesson.scope]}</span>
          {lesson.state === "disabled" ? <span className="cx-apchip cx-dim">Off</span> : null}
          {hidden ? <small className="cx-lsnote">Hidden: over the limit, never used.</small> : null}
        </div>
      </div>
      <Button
        small
        aria-label={`Open lesson: ${lesson.text}`}
        onClick={() => navigate({ name: "settings", section: "crew", crewPage: "lesson", id: lesson.id, repo: project })}
      >
        Open
      </Button>
    </div>
  );
}

/** One scope's group, with its count out of the contract's cap and its own sentence about where it goes. */
function Group({
  title,
  sub,
  cap,
  lessons,
  project,
  hidden,
}: {
  title: string;
  sub: string;
  cap: number;
  lessons: readonly Lesson[];
  project: string;
  hidden: boolean;
}) {
  return (
    <div className="cx-lsgroup">
      <h5 className="cx-t10h5">
        {title}
        <span className="cx-lscount">
          {lessons.length} of {cap}
        </span>
      </h5>
      <p className="cx-lssub">{sub}</p>
      {lessons.length > 0 ? (
        <div className="cx-lsrows">
          {lessons.map((lesson) => (
            <LessonRow key={lesson.id} lesson={lesson} project={project} hidden={hidden} />
          ))}
        </div>
      ) : null}
    </div>
  );
}

/** The list and the controls that change it, once the read answered. The switch never hides a row: off keeps every one readable. */
function Ready({
  read,
  project,
  name,
  filter,
  onFilter,
  headingRef,
}: {
  read: LessonsReady;
  project: string;
  name: string;
  filter: LessonFilter;
  onFilter(filter: LessonFilter): void;
  headingRef: RefObject<HTMLElement | null>;
}) {
  const list = read.list;
  const repoLessons = list.lessons.filter((lesson) => lesson.scope === "repo");
  const globalLessons = list.lessons.filter((lesson) => lesson.scope === "global");
  const addRef = useRef<HTMLButtonElement>(null);
  const emptyRecovery = () => {
    const addBtn = addRef.current;
    if (addBtn && !addBtn.disabled && !addBtn.closest("[hidden], [inert]")) {
      addBtn.focus({ preventScroll: true });
    } else if (headingRef.current && !headingRef.current.closest("[hidden], [inert]")) {
      headingRef.current.focus({ preventScroll: true });
    }
  };
  const add = () => navigate({ name: "settings", section: "crew", crewPage: "lesson-add", repo: project });
  return (
    <>
      <SwitchRow read={read} project={project} name={name} />
      <div className="cx-lsfilters">
        <button
          type="button"
          aria-pressed={filter === "all"}
          className={filter === "all" ? "cx-lschip cx-on" : "cx-lschip"}
          onClick={() => onFilter("all")}
        >
          All lessons
        </button>
        <button
          type="button"
          aria-pressed={filter === "hidden"}
          className={filter === "hidden" ? "cx-lschip cx-on" : "cx-lschip"}
          onClick={() => onFilter("hidden")}
        >
          Hidden (over 50) · {list.counts.hidden}
        </button>
        <span className="cx-lsadd">
          <Button ref={addRef} tone="primary" onClick={add}>
            Add a lesson
          </Button>
        </span>
      </div>
      <ProposalsSection
        project={project}
        name={name}
        lessons={filter === "all" ? list.lessons : undefined}
        onLessonsChanged={() => void read.reload()}
        onEmptyRecovery={emptyRecovery}
      />
      <RuleProposalsInbox key={project} project={project} name={name} hideWhenEmpty onEmptyRecovery={emptyRecovery} />
      {list.lessons.length === 0 ? (
        filter === "hidden" ? (
          <div className="cx-cwstate" style={{ margin: "32px auto 0" }}>
            <b>No hidden lessons</b>
          </div>
        ) : (
          <div className="cx-cwstate" style={{ margin: "32px auto 0" }}>
            <b>Nothing learned yet</b>
          </div>
        )
      ) : (
        <>
          <Group
            title={`This repository · ${name}`}
            sub={`Go into briefs for work in ${name} only. A lesson here may name a path of the repository.`}
            cap={REPO_CAP}
            lessons={repoLessons}
            project={project}
            hidden={filter === "hidden"}
          />
          <Group
            title="All repositories"
            sub="Go into briefs for work in every repository on this device. A lesson here names path classes, never a path."
            cap={GLOBAL_CAP}
            lessons={globalLessons}
            project={project}
            hidden={filter === "hidden"}
          />
        </>
      )}
    </>
  );
}
