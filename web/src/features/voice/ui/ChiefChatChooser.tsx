import { useLayoutEffect, useRef, useState } from "react";
import { api } from "../../../api/client";
import { useAsync } from "../../../lib/useAsync";
import { isOrbynHarnessEngine } from "../../../product/engines/harnessModel";
import { navigate } from "../../../product/state/route";
import { switchLiveCallToDictation } from "../state/dictationStore";
import { useLiveVoiceCallStore } from "../state/liveVoiceCallStore";

async function listChiefChats(projectId: string, signal: AbortSignal) {
  const { getProjectCrewProfile } = await import("../../crew");
  const [projects, profile] = await Promise.all([api.projects(signal), getProjectCrewProfile(projectId, signal)]);
  if (!projects.some(p => p.id === projectId && p.trusted) || profile.state !== "ready") return [];
  const candidates = (await api.threads(projectId, signal)).filter(t =>
    t.project_id === projectId && !t.project_removed && !t.scratch && !t.lifecycle?.archived_at &&
    (!t.lifecycle?.relation || t.lifecycle.relation === "fork") && isOrbynHarnessEngine(t.engine));
  const choices = [];
  for (let index = 0; index < candidates.length; index += 64) {
    if (signal.aborted) return [];
    const batch = candidates.slice(index, index + 64);
    const modes = await api.projectThreadModes(projectId, batch.map(t => t.id));
    choices.push(...batch.filter(t => modes[t.id] === "team"));
  }
  return choices;
}

export function ChiefChatChooser({ projectId, threadId }: { projectId: string; threadId: string }) {
  const [choosing, setChoosing] = useState(false);
  const region = useRef<HTMLElement>(null);
  const opener = useRef<HTMLButtonElement>(null);
  const cancelBtn = useRef<HTMLButtonElement>(null);
  const wasChoosing = useRef(false);
  useLayoutEffect(() => {
    // Both actions unmount the focused button. Start before the async choices
    // so Tab reaches the first chat without a late response stealing focus.
    if (choosing) region.current?.focus();
    else if (wasChoosing.current) opener.current?.focus();
    wasChoosing.current = choosing;
  }, [choosing]);
  const chats = useAsync("voice-chief-chats:" + projectId, signal => listChiefChats(projectId, signal),
    { fresh: true, enabled: choosing });
  const stop = useLiveVoiceCallStore(s => s.stopCall);
  return (
    <section ref={region} tabIndex={-1} className="lvo-overlay" role="region" aria-label="Choose a Chief of Staff chat">
      <strong>Choose a Chief of Staff chat</strong>
      {choosing ? <>
        {chats.error ? <p role="alert">Couldn’t load Chief chats.</p> :
          !chats.data ? <p role="status">Loading chats…</p> :
          !chats.data.length ? <p role="status">No supported Chief chats in this project.</p> :
          <div className="lvo-captions lvo-chief-choices">{chats.data.map(chat =>
            <button key={chat.id} className="lvo-btn" type="button" onClick={() => {
              void useLiveVoiceCallStore.getState().pauseChief();
              navigate({ name: "thread", id: chat.id });
            }}>{chat.title} (Team)</button>)}</div>}
        <div className="lvo-controls">
          {chats.error && (
            <button type="button" className="lvo-btn lvo-btn-primary" onClick={event => {
              if (event.currentTarget.contains(document.activeElement)) cancelBtn.current?.focus();
              void chats.reloadNow();
            }}>Retry</button>
          )}
          <button ref={cancelBtn} type="button" className="lvo-btn" onClick={() => setChoosing(false)}>Cancel</button>
        </div>
      </> : <>
        <p>This chat has no Chief of Staff. You can still dictate a draft here.</p>
        <div className="lvo-controls">
          <button className="lvo-btn" type="button" onClick={() => void switchLiveCallToDictation(threadId)}>Use dictation</button>
          <button ref={opener} type="button" className="lvo-btn lvo-btn-primary" onClick={() => setChoosing(true)}>Choose chat</button>
          <button type="button" className="lvo-btn" onClick={() => void stop()}>End call</button>
        </div>
      </>}
    </section>
  );
}
