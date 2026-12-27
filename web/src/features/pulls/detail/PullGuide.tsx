import { MessageSquare, Sparkles } from "lucide-react";
import { useState } from "react";
import type { PullGuide as Guide } from "../../../api/types";
import { relativeTime } from "../../../lib/format";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { chooseDraftEngine } from "../../../product/engines/draftEngine";
import { navigate, routeHref } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Button, LinkButton } from "../../../ui/controls";
import { Empty, ErrorState, Loading } from "../../../product/ui/states";
import { Markdown } from "../../content";
import { pullsIn, readPreferences } from "../api";
import { reviewChatChoice } from "./sections/reviewChatChoice";
import { repoPart, usePullRepo } from "./pullRepo";

/** The guide names a commit, and the pull request has moved past it. */
export const guideIsStale = (guide: Guide, headSha: string | null | undefined) =>
  Boolean(guide.head_sha && headSha && !headSha.toLowerCase().startsWith(guide.head_sha));

/** The review guide: the stops an agent wrote, in reading order. */
export function PullGuide({ projectId, number, headSha }: { projectId: string; number: number; headSha?: string | null }) {
  const repoId = usePullRepo(), api = pullsIn(repoId);
  const state = useAsync(`pull-guide:${projectId}${repoPart(repoId)}:${number}`, (signal) => api.guide(projectId, number, signal));
  const engines = useWorkspace((store) => store.engines.data);
  const refreshAll = useWorkspace((store) => store.refreshAll);
  const pushToast = useUi((store) => store.pushToast);
  const setDraft = useUi((store) => store.setDraft);
  const [busy, setBusy] = useState(false);

  if (state.status === "loading") return <Loading label="Loading the review guide" rows={3} />;
  if (state.status === "error") {
    return <ErrorState title="Couldn't load the review guide" failure={state.error} onRetry={state.reload} />;
  }
  const { enabled, guide } = state.data;

  const write = async () => {
    const installed = engines?.filter((entry) => entry.installed) ?? [];
    if (!installed.length) {
      pushToast("Install an engine first.");
      return;
    }
    setBusy(true);
    try {
      const preferences = await readPreferences(projectId);
      const disabled = preferences.find(({ key }) => key === "disabled_engines")?.value;
      if (!Array.isArray(disabled) || !disabled.every((id) => typeof id === "string")) {
        pushToast("Couldn't check which engines are enabled for this project.");
        return;
      }
      const enabledEngines = installed.filter(({ id }) => !disabled.includes(id));
      const engine = chooseDraftEngine(enabledEngines.filter(({ auth }) => auth !== "logged_out"), null, false);
      if (!engine) {
        pushToast(enabledEngines.length
          ? "Sign in with the engine's own app or Settings > Providers."
          : "Enable an engine for this project first.");
        return;
      }
      const thread = await api.writeGuide(projectId, number, engine.id);
      await refreshAll();
      navigate({ name: "thread", id: thread.id });
    } catch (failure) {
      pushToast(`Couldn't start the guide. ${toFailure(failure).message}`);
    } finally {
      setBusy(false);
    }
  };
  const ask = async (stop: number) => {
    try {
      const choice = await reviewChatChoice(projectId, engines, pushToast);
      if (!choice) return;
      const asked = await api.askAboutStop(projectId, number, choice.engine, stop);
      setDraft(asked.thread.id, asked.draft);
      await refreshAll();
      navigate({ name: "thread", id: asked.thread.id });
    } catch (failure) {
      pushToast(`Couldn't open a thread. ${toFailure(failure).message}`);
    }
  };
  const writeButton = enabled ? (
    <Button small busy={busy} icon={<Sparkles size={14} aria-hidden />} onClick={() => void write()}>
      {guide ? "Rewrite guide" : "Write a guide"}
    </Button>
  ) : null;

  if (!guide) {
    return (
      <Empty title="No review guide yet">
        <p>
          {enabled
            ? "Generate a step-by-step walkthrough of this pull request."
            : "Review guides are off for this project."}
        </p>
        {enabled ? (
          writeButton
        ) : (
          <LinkButton
            small
            href={routeHref({ name: "settings", section: "source-control", row: "review-guides" })}
            onClick={(event) => {
              if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
              event.preventDefault();
              navigate({ name: "settings", section: "source-control", row: "review-guides" });
            }}
          >
            Open Settings
          </LinkButton>
        )}
      </Empty>
    );
  }
  return (
    <section className="pull-guide" aria-label="Review guide">
      <header className="pull-guide-head">
        <small className="muted">
          {guide.stops.length} {guide.stops.length === 1 ? "stop" : "stops"} · written {relativeTime(guide.written_at)}
          {guide.head_sha ? ` for ${guide.head_sha.slice(0, 7)}` : ""}
        </small>
        {writeButton}
      </header>
      {guideIsStale(guide, headSha) ? (
        <p className="pull-guide-stale" role="status">
          The pull request has commits this guide does not cover.
        </p>
      ) : null}
      <ol className="pull-guide-stops">
        {guide.stops.map((stop, index) => (
          <li key={index} className="pull-guide-stop">
            <h3>{stop.title}</h3>
            {stop.summary ? <Markdown text={stop.summary} projectId={projectId} remoteImages="link" /> : null}
            {stop.files.length > 0 ? (
              <ul className="pull-guide-files" aria-label="Files">
                {stop.files.map((file) => (
                  <li key={file.path}>
                    <code>{file.path}</code>
                    {file.note ? <span className="muted"> {file.note}</span> : null}
                  </li>
                ))}
              </ul>
            ) : null}
            {stop.questions.length > 0 ? (
              <ul className="pull-guide-questions" aria-label="Questions">
                {stop.questions.map((question) => (
                  <li key={question}>{question}</li>
                ))}
              </ul>
            ) : null}
            <div className="pull-guide-stop-actions">
              <Button
                small
                icon={<MessageSquare size={14} aria-hidden />}
                aria-label={`Ask about ${stop.title}`}
                onClick={() => void ask(index)}
              >
                Ask about this stop
              </Button>
            </div>
          </li>
        ))}
      </ol>
    </section>
  );
}
