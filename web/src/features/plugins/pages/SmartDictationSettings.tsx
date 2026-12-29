import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { useAsync } from "../../../lib/useAsync";
import { isOrbynHarnessEngine } from "../../../product/engines/harnessModel";
import { routeHref } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { Button } from "../../../ui/controls";
import { NativeSelect } from "../../../ui/native";
import { readSmartPrefs, refineSpeech, resolveSmartChat, resolveSmartModel, saveSmartPrefs, watchSmartPrefs, type SmartPrefs } from "../../voice";
import { api } from "../api";
import "./smartDictationSettings.css";

const levels = [
  { value: "light", label: "Light", description: "Light adjusts grammar and punctuation." },
  { value: "balanced", label: "Balanced", description: "Balanced removes filler words and clarifies phrasing." },
  { value: "advanced", label: "Advanced", description: "Advanced organizes your goals and constraints." },
] as const;
const sample = "um check login in auth.ts maybe OAuth don’t push";

export function SmartDictationSettings() {
  const threadId = useUi(s => s.lastThreadId);
  const [selected, setSelected] = useState("");
  const sectionRef = useRef<HTMLElement>(null);
  const retryFocused = useRef(false);
  const scope = useAsync("smart-scope:" + threadId, async signal => {
    const [projects, thread] = await Promise.all([
      api.projects(signal),
      threadId ? api.thread(threadId, signal).catch(() => null) : null,
    ]);
    return { projects: projects.filter(p => !p.library && !p.scratch), thread };
  }, { fresh: true, keepOnManual: true });
  useLayoutEffect(() => {
    if (scope.error || !retryFocused.current) return;
    retryFocused.current = false;
    const active = document.activeElement;
    if (active !== null && active !== document.body && active !== document.documentElement) return;
    sectionRef.current?.querySelector<HTMLElement>("button:not(:disabled), input:not(:disabled), select:not(:disabled), a[href]")?.focus();
  }, [scope.error]);
  const projects = scope.data?.projects ?? [];
  const thread = scope.data?.thread;
  const project = projects.find(p => p.id === (selected || thread?.project_id)) ??
    (projects.length === 1 ? projects[0] : null);
  const chat = thread?.project_id === project?.id ? thread : null;
  return (
    <section ref={sectionRef} className="plugins-detail-card smart-dictation-settings" aria-label="Smart Dictation">
      <h2>Smart Dictation</h2>
      <p>Clean up speech before it goes into your draft. You decide when to send.</p>
      {scope.error ? (
        <div className="smart-setting">
          <p role="alert">Couldn’t load projects. Dictation is still available.</p>
          <Button small aria-busy={scope.refreshing || undefined} onClick={event => {
            if (scope.refreshing) return;
            retryFocused.current = event.currentTarget.contains(document.activeElement);
            void scope.reloadNow();
          }}>{scope.refreshing ? "Retrying…" : "Retry"}</Button>
        </div>
      ) : !scope.data ? (
        <p role="status">Loading projects…</p>
      ) : !projects.length ? (
        <p>Open a project to configure Smart Dictation.</p>
      ) : (
        <div className="smart-setting">
          <span>Project</span>
          <NativeSelect ariaLabel="Project" value={project?.id ?? ""} placeholder="Choose a project"
            options={projects.map(p => ({ value: p.id, label: p.name }))} onChange={setSelected} />
        </div>
      )}
      {project && <ProjectSettings key={project.id} projectId={project.id}
        threadId={chat?.id} chatModel={isOrbynHarnessEngine(chat?.engine) ? chat?.model ?? null : undefined} />}
    </section>
  );
}

function ProjectSettings({ projectId, threadId, chatModel }: {
  projectId: string; threadId?: string; chatModel?: string | null;
}) {
  const [prefs, setPrefs] = useState(() => readSmartPrefs(projectId));
  const [terms, setTerms] = useState(() => prefs.glossary.join(", "));
  const [preview, setPreview] = useState("");
  const [failed, setFailed] = useState(false);
  const pending = useRef<AbortController | null>(null);
  const writing = useRef(false);
  const reload = useCallback(() => {
    pending.current?.abort();
    pending.current = null;
    setPreview("");
    const latest = readSmartPrefs(projectId);
    setTerms(latest.glossary.join(", "));
    setPrefs(latest);
  }, [projectId]);
  const stillCurrent = useCallback(() => {
    if (JSON.stringify(readSmartPrefs(projectId)) === JSON.stringify(prefs)) return true;
    reload();
    return false;
  }, [prefs, projectId, reload]);

  useEffect(() => {
    const watch = watchSmartPrefs(projectId, () => {
      if (!writing.current) reload();
    });
    // Cover a write between initial render and subscription.
    stillCurrent();
    return () => {
      watch.dispose();
      pending.current?.abort();
    };
  }, [projectId, reload, stillCurrent]);
  const profiles = useAsync("smart-models:" + projectId, signal => api.listHarnessProfiles(signal), { fresh: true, keepOnManual: true });
  const all = profiles.data?.profiles ?? [];
  const managed = !threadId || chatModel !== undefined;
  const explicit = managed ? resolveSmartChat(all, chatModel) : null;
  const effectiveEnabled = managed && !explicit && !!profiles.data && !prefs.model;
  const effective = useAsync("smart-effective:" + projectId,
    signal => api.getEffectiveHarnessModel({ project_id: projectId }, signal),
    { fresh: true, keepOnManual: true, enabled: effectiveEnabled });
  const modelRetryContainer = useRef<HTMLElement | null>(null);
  const hasModelError = Boolean(profiles.error || (effectiveEnabled && effective.error));
  useLayoutEffect(() => {
    if (hasModelError || !modelRetryContainer.current) return;
    const container = modelRetryContainer.current;
    modelRetryContainer.current = null;
    if (!container.isConnected) return;
    const active = document.activeElement;
    if (active !== null && active !== document.body && active !== document.documentElement) return;
    container.querySelector<HTMLElement>("button:not(:disabled), input:not(:disabled), select:not(:disabled), a[href]")?.focus();
  }, [hasModelError]);
  const chat = managed ? explicit ?? resolveSmartChat(all, chatModel, effective.data?.effective) : null;
  const model = resolveSmartModel(all, prefs, chat);
  const choices = all.flatMap(profile => profile.allowed_models.flatMap(id => {
    const selection = { profileId: profile.profile_id, modelId: id };
    const resolved = resolveSmartModel(all, { ...prefs, model: selection }, null);
    return resolved ? [{ value: JSON.stringify(selection), label: profile.name + " · " + id, selection }] : [];
  }));
  const glossaryId = useId();
  const allowed = model && (model.local || model.consentKey === prefs.consent);
  function update(change: Partial<SmartPrefs>) {
    if (!stillCurrent()) return;
    pending.current?.abort();
    pending.current = null;
    setPreview("");
    const next = { ...prefs, ...change };
    writing.current = true;
    const saved = saveSmartPrefs(projectId, next);
    writing.current = false;
    setFailed(!saved);
    if (!saved) return reload();
    setPrefs(next);
  }
  async function showPreview() {
    if (!allowed || pending.current || !stillCurrent()) return;
    const controller = new AbortController();
    pending.current = controller;
    setPreview("Correcting draft…");
    const result = await refineSpeech(sample, { ...prefs, glossary: [] }, model, controller.signal);
    if (controller.signal.aborted || !stillCurrent()) return;
    pending.current = null;
    setPreview(result.outcome === "refined" || result.outcome === "unchanged"
      ? result.text : "Correction unavailable. Orbyn keeps the original text.");
  }
  return <>
    <div className="smart-setting">
      <span>Dictation mode</span>
      <NativeSelect ariaLabel="Dictation mode" value={prefs.enabled ? "smart" : "plain"}
        options={[{ value: "plain", label: "Dictation" }, { value: "smart", label: "Smart Dictation" }]}
        onChange={mode => update({ enabled: mode === "smart", consent: null })} />
    </div>
    {failed && <p role="alert">Couldn’t save Smart Dictation settings. Check storage permissions before trying again.</p>}
    {prefs.enabled && <>
      <div className="smart-setting">
        <span>Correction level</span>
        <NativeSelect ariaLabel="Correction level" value={prefs.level} options={levels}
          onChange={value => update({ level: levels.find(l => l.value === value)?.value ?? "balanced" })} />
      </div>
      <p>{levels.find(l => l.value === prefs.level)?.description}</p>
      <div className="smart-setting">
        <span>Correction model</span>
        <NativeSelect ariaLabel="Correction model" value={prefs.model ? JSON.stringify(prefs.model) : "inherit"}
          placeholder="Model unavailable" options={[{ value: "inherit", label: "Use chat model" }, ...choices]}
          onChange={value => update({ model: choices.find(c => c.value === value)?.selection ?? null, consent: null })} />
      </div>
      <label className="smart-setting" htmlFor={glossaryId}>Project glossary
        <input id={glossaryId} value={terms} placeholder="Names separated by commas"
          onChange={event => {
            const value = event.target.value;
            setTerms(value);
            update({ glossary: value.split(",").map(term => term.trim()).filter(Boolean) });
          }} />
      </label>
      {model ? <>
        {!threadId && !prefs.model && <p>Preview uses the project model. Your chat may use a different model.</p>}
        <p>{model.name} · {model.modelId} · {model.local ? "Local" : "Remote"}</p>
        {!model.local && <>
          <label className="smart-consent">
            <input type="checkbox" checked={allowed === true}
              onChange={e => update({ consent: e.target.checked ? model.consentKey : null })} />
            Allow {model.name} to receive this project’s transcripts and glossary for correction.
          </label>
          {!allowed && <p>Until you allow this, Orbyn keeps the original text.</p>}
        </>}
      </> : profiles.error ? (
        <div className="smart-setting">
          <p role="alert">Couldn’t load correction models. Until then, Orbyn keeps the original text.</p>
          <Button small aria-busy={profiles.refreshing || undefined} onClick={event => {
            if (profiles.refreshing) return;
            modelRetryContainer.current = event.currentTarget.contains(document.activeElement)
              ? event.currentTarget.closest("section")
              : null;
            void profiles.reloadNow();
          }}>{profiles.refreshing ? "Retrying…" : "Retry"}</Button>
        </div>
      ) : profiles.status === "loading" || (effectiveEnabled && effective.status === "loading") ? (
        <p role="status">Loading models…</p>
      ) : effectiveEnabled && effective.error ? (
        <div className="smart-setting">
          <p role="alert">Couldn’t load the project’s default model. Choose a verified correction model or retry.</p>
          <Button small aria-busy={effective.refreshing || undefined} onClick={event => {
            if (effective.refreshing) return;
            modelRetryContainer.current = event.currentTarget.contains(document.activeElement)
              ? event.currentTarget.closest("section")
              : null;
            void effective.reloadNow();
          }}>{effective.refreshing ? "Retrying…" : "Retry"}</Button>
        </div>
      ) : (
        <p role="status">Choose a verified correction model. Until then, Orbyn keeps the original text.</p>
      )}
      <div className="smart-setting">
        {threadId && <a href={routeHref({ name: "thread", id: threadId })}>Back to chat</a>}
        <Button small disabled={!allowed || preview === "Correcting draft…"} onClick={() => void showPreview()}>Preview correction</Button>
      </div>
      {preview && <p role="status">{preview}</p>}
    </>}
  </>;
}
