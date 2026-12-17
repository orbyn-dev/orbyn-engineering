/** Project role defaults (GET/PUT/DELETE /api/projects/{id}/behavior/role-defaults): the project_role layer under a turn override or pinned assignment. */
import { useMemo, useState } from "react";
import type { EngineModels } from "../../../../../api/types";
import type { ProjectRoleDefaults } from "../../../../../generated/ProjectRoleDefaults";
import { useAsync } from "../../../../../lib/useAsync";
import { effortOption } from "../../../../../product/state/modelStore";
import { ApiFailure, api } from "../../../api";
import { NativeButton } from "../../../../../ui/native";
import { Callout, TonePill } from "../providerReadinessUi";
import { useDraftValue } from "../state/providerDrafts";

const ROLE = /^[a-z0-9][a-z0-9_-]{0,31}$/;

export interface RoleDefaultsProps {
  family: string;
  /** The provider the draft belongs to; the unsent role form is kept per provider and project. */
  engineId: string;
  providerLabel: string;
  models: EngineModels | null;
  projects: readonly { id: string; name: string }[];
  projectId: string;
  onProjectChange(id: string): void;
  roleFocus: string;
  onRoleFocus(role: string): void;
  /** The applied project role whose saved selection the behavior view reports as unavailable; its row reads Replacement required. */
  replacementRole?: string | null;
  onChanged(): void;
}

const selectionText = (selection: { model?: string; effort?: { id?: string }; options?: Record<string, string> }): string => {
  const parts = [selection.model || "harness default"];
  if (selection.effort?.id) parts.push(selection.effort.id);
  for (const [key, value] of Object.entries(selection.options ?? {})) parts.push(`${key}=${value}`);
  return parts.join(" · ");
};

interface RoleFormDraft { role: string; model: string; effort: string }

export function RoleDefaults({ family, engineId, providerLabel, models, projects, projectId, onProjectChange, roleFocus, onRoleFocus, replacementRole = null, onChanged }: RoleDefaultsProps) {
  const roles = useAsync<ProjectRoleDefaults>(`provider-role-defaults:${projectId || "none"}`, (signal) => api.projectRoleDefaults(projectId, signal), { enabled: projectId !== "", fresh: true });
  const list = useMemo(() => models?.models ?? [], [models]);
  const defaultModel = list.find((entry) => entry.is_default)?.id ?? list[0]?.id ?? "";
  // The unsent add-or-replace form (slug, model, effort) is kept per provider, project and family; saving or switching
  // project clears the visible form while an unsent draft for the other project stays stored.
  const [formDraft, setFormDraft] = useDraftValue<RoleFormDraft | null>(`role-defaults-form:${engineId}:${family}:${projectId}`, null);
  const role = formDraft?.role ?? "";
  const model = formDraft && list.some((entry) => entry.id === formDraft.model) ? formDraft.model : defaultModel;
  const effortValues = useMemo(() => effortOption(list.find((entry) => entry.id === model) ?? null)?.values ?? [], [list, model]);
  const requestedEffort = formDraft?.effort ?? "default";
  const effort = requestedEffort === "default" || effortValues.some((value) => value.id === requestedEffort) ? requestedEffort : "default";
  const setForm = (patch: Partial<RoleFormDraft>) => setFormDraft({ role, model, effort, ...patch });
  const [busy, setBusy] = useState<"save" | "remove" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const map = roles.data?.roles ?? {};
  const entries = Object.entries(map);

  const failureText = (failure: unknown): string => {
    if (failure instanceof ApiFailure) return failure.message;
    return "The project role default could not be saved.";
  };

  const save = async () => {
    const slug = role.trim();
    if (!ROLE.test(slug)) { setError("A role is lowercase letters, digits, - or _, at most 32 characters."); return; }
    if (!model) { setError("Choose a model for the role default."); return; }
    setBusy("save");
    setError(null);
    setNotice(null);
    try {
      const result = await api.setProjectRoleDefault(projectId, slug, {
        selection: { version: 2, provider: family, model, ...(effort !== "default" ? { effort: { id: effort } } : {}), options: {} },
      });
      roles.setData(result);
      setFormDraft(null);
      onRoleFocus(slug);
      onChanged();
      setNotice(`Role default saved for ${slug}.`);
    } catch (failure) {
      setError(failureText(failure));
    } finally {
      setBusy(null);
    }
  };

  const remove = async (slug: string) => {
    setBusy("remove");
    setError(null);
    setNotice(null);
    try {
      const result = await api.clearProjectRoleDefault(projectId, slug);
      roles.setData(result);
      if (roleFocus === slug) onRoleFocus("");
      onChanged();
      setNotice(`Role default removed for ${slug}.`);
    } catch (failure) {
      setError(failureText(failure));
    } finally {
      setBusy(null);
    }
  };

  return (
    <section aria-label="Project role defaults">
      <h3 className="pw-h">Project role defaults</h3>
      <p className="pw-muted">
        A project role default applies when no turn override or pinned assignment exists: turn override → pinned assignment → project role →
        account default → harness default. A higher layer supplies its own model, effort and options. Values are validated against{" "}
        {providerLabel}&rsquo;s model list.
      </p>
      {projects.length === 0 ? <p className="pw-muted">No project is loaded yet.</p> : (
        <>
          <div className="pw-inline-form">
            <label className="pw-field" htmlFor="pw-role-project">
              Role default project
              <select id="pw-role-project" value={projectId} onChange={(event) => { onProjectChange(event.target.value); onRoleFocus(""); setError(null); setNotice(null); }}>
                {projects.map((project) => <option key={project.id} value={project.id}>{project.name}</option>)}
              </select>
            </label>
            <label className="pw-field" htmlFor="pw-role-focus" aria-label="Layer preview role">
              Layer preview role
              <select id="pw-role-focus" value={roleFocus} onChange={(event) => onRoleFocus(event.target.value)}>
                <option value="">No role (project role not applied)</option>
                {entries.map(([slug]) => <option key={slug} value={slug}>{slug}</option>)}
              </select>
            </label>
          </div>
          {roles.error ? <p className="pw-error" role="alert">{roles.error.message}</p> : null}
          {entries.length > 0 ? (
            <div className="pw-table-wrap">
              <table className="pw-table" aria-label="Project role defaults">
                <thead>
                  <tr><th scope="col">Role</th><th scope="col">Provider</th><th scope="col">Saved selection</th><th scope="col">Actions</th></tr>
                </thead>
                <tbody>
                  {entries.map(([slug, selection]) => (
                    <tr key={slug}>
                      <th scope="row">
                        <b>{slug}</b>
                        {roleFocus === slug ? <TonePill tone="good" label="Layer preview" /> : null}
                        {replacementRole === slug ? <TonePill tone="wait" label="Replacement required" /> : null}
                      </th>
                      <td>{selection.provider}</td>
                      <td>{selectionText(selection)}</td>
                      <td><NativeButton size="sm" variant="ghost" busy={busy === "remove"} disabled={busy !== null} aria-label={`Remove role default ${slug}`} onClick={() => void remove(slug)}>Remove…</NativeButton></td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          ) : <p className="pw-muted">No role default is saved for this project yet.</p>}
          <div className="pw-box">
            <b>Add or replace a role default</b>
            <p>Saving replaces the selection for that role: {family} · {providerLabel}.</p>
            <div className="pw-inline-form">
              <label className="pw-field" htmlFor="pw-role-slug">
                Role slug
                <input id="pw-role-slug" list="pw-role-suggestions" value={role} placeholder="reviewer" spellCheck={false} onChange={(event) => setForm({ role: event.target.value })} />
                <datalist id="pw-role-suggestions">
                  {["reviewer", "chief", "builder", "researcher"].map((slug) => <option key={slug} value={slug} />)}
                </datalist>
              </label>
              <label className="pw-field" htmlFor="pw-role-model">
                Role default model
                <select id="pw-role-model" value={model} onChange={(event) => setForm({ model: event.target.value, effort: "default" })}>
                  {list.map((entry) => <option key={entry.id} value={entry.id}>{entry.label}</option>)}
                </select>
              </label>
              <label className="pw-field" htmlFor="pw-role-effort">
                Role default effort
                <select id="pw-role-effort" value={effort} onChange={(event) => setForm({ effort: event.target.value })}>
                  <option value="default">Default</option>
                  {effortValues.map((value) => <option key={value.id} value={value.id}>{value.label}</option>)}
                </select>
              </label>
              <NativeButton size="sm" variant="primary" busy={busy === "save"} disabled={busy !== null || role.trim() === "" || !model} onClick={() => void save()}>Save role default</NativeButton>
            </div>
          </div>
          {error ? <Callout title="Role default wasn't saved" tone="alert" role="alert"><p>{error}</p></Callout> : null}
          {notice ? <Callout title={notice} tone="ok"><p>The behavior read below is re-read with the selected layer; nothing else changed.</p></Callout> : null}
        </>
      )}
    </section>
  );
}
