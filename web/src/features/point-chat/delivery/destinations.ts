import { getEffectiveHarnessModel, listHarnessProfiles } from "../../../api/endpoints/harness";
import { isOrbynHarnessEngine } from "../../../product/engines/harnessModel";
import { api } from "../../../api/client";
import type { EngineStatus, Project, Thread } from "../../../api/types";
import { useConnection } from "../../../product/state/connection";
import { parseRoute } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { getProjectCrewProfile } from "../../crew";
import { getDirectAttachmentCapabilities } from "../../thread";

export interface Destination {
  id: string;
  kind: "solo" | "new" | "channel" | "bot";
  projectId: string;
  threadId?: string;
  botId?: string;
  label: string;
  notice: string;
  reason?: string;
  preferred: boolean;
  engine: string;
  model: string | null;
  harness?: { id: string; binding: string };
}

export function inaccessible(thread: Thread) {
  return thread.project_removed || thread.lifecycle?.archived_at ||
    (thread.lifecycle?.relation && thread.lifecycle.relation !== "fork");
}

async function imageCheck(engine: EngineStatus | undefined) {
  if (!engine?.installed || engine.auth === "logged_out" || engine.updating) {
    return () => "Connect this engine before sending.";
  }
  const harness = isOrbynHarnessEngine(engine.id);
  const [catalog, profiles] = await Promise.all([
    api.models(engine.id).catch(() => null),
    harness ? listHarnessProfiles().catch(() => null) : null,
  ]);
  const load = (project_id: string) => getEffectiveHarnessModel({ project_id }).then((r) => r.effective).catch(() => null);
  const inherited = new Map<string, ReturnType<typeof load>>();
  return async (row: Destination, reviewing = false) => {
    let model = row.model;
    if (harness) {
      const unavailable = "Couldn’t verify this model. Choose another conversation.";
      const project = row.projectId;
      if (model === null && !inherited.has(project)) inherited.set(project, load(project));
      const effective = model === null ? await inherited.get(project) : null;
      if (effective) model = `${effective.profile_id}:${effective.model_id}`;
      if (!model || !profiles) return unavailable;
      const matches = profiles.profiles.filter((profile) =>
        (profile.allowed_models.length ? profile.allowed_models : [profile.model_id])
          .some((id) => `${profile.profile_id}:${id}` === model));
      const profile = matches[0];
      if (!profile || matches.length !== 1 || profile.credential_revoked ||
          (profile.auth_mode !== "none_local_trusted" && !profile.has_credential) ||
          profile.verification === "restricted" || (effective && (effective.verification === "restricted" ||
            effective.profile_id !== profile.profile_id || effective.revision !== profile.revision ||
            effective.protocol !== profile.protocol || effective.normalized_route !== profile.normalized_route))) return unavailable;
      // The panel gets labels only. Keep the reviewed identity private to the delivery session.
      const binding = JSON.stringify([model, profile.revision, profile.probe_generation, profile.protocol, profile.normalized_route]);
      if (reviewing) {
        row.harness = { id: model, binding };
        row.id = JSON.stringify([row.id, binding]);
      } else if (row.harness?.binding !== binding) return unavailable;
    }
    const chosen = model ? catalog?.models.find((item) => item.id === model)
      : catalog?.models.find((item) => item.is_default) ?? catalog?.models[0];
    if (!chosen) return "Couldn’t verify this model. Choose another conversation.";
    const inputs = chosen.input_modalities;
    if (!inputs?.length) return "This model hasn’t reported image support.";
    if (!inputs.some((input) => input.toLowerCase() === "image")) return "This model can’t take images.";
    return undefined;
  };
}

export async function checkDestination(row: Destination, engines?: EngineStatus[]) {
  const engine = (engines ?? await api.engines()).find((e) => e.id === row.engine);
  return (await imageCheck(engine))(row);
}

// A different window can change the mode. Only a saved value identifies a
// Crew conversation. An absent response is different from an explicit null.
async function savedModes(project: Project, threads: Thread[]) {
  const modes = new Map<string, "solo" | "team" | null>();
  if (!project.trusted) return modes;
  for (let offset = 0; offset < threads.length; offset += 64) {
    const ids = threads.slice(offset, offset + 64).map((thread) => thread.id);
    const batch = await api.projectThreadModes(project.id, ids).catch(() => null);
    if (!batch) continue;
    for (const id of ids) {
      const mode = batch[id];
      if (mode === "team" || mode === "solo" || mode === null) modes.set(id, mode);
    }
  }
  return modes;
}

async function projectDestinations(project: Project, threads: Thread[], engines: EngineStatus[], selected?: string) {
  const preview = useConnection.getState().crewPreview;
  const [modes, profile] = await Promise.all([
    savedModes(project, threads),
    project.trusted && threads.length && preview ? getProjectCrewProfile(project.id).catch(() => null) : null,
  ]);
  const last = useUi.getState().lastModel;
  const current = threads.find((t) => t.id === selected);
  const choice = last ?? current ?? threads[0] ?? engines.find((e) => e.installed && e.auth !== "logged_out");
  const engine = choice && ("engine" in choice ? choice.engine : choice.id);
  const model = choice && "model" in choice ? choice.model : null;
  const rows: Destination[] = [];
  const common = { projectId: project.id, preferred: false };
  const untrusted = project.trusted ? undefined : "Trust this project before sending.";
  rows.push({
    ...common, kind: "new", id: JSON.stringify(["new", project.id, engine, model]), engine: engine ?? "", model,
    label: `${project.name} › New Solo chat`, notice: model ?? engine ?? "Choose an engine", reason: untrusted,
  });
  // Limits depend on the configured bot's provider/model. Check again on the exact thread at Send.
  const parent = threads.find((t) => !t.lifecycle?.relation);
  const bots = profile?.state === "ready" && parent ? await Promise.all(profile.roster.filter((b) => b.enabled && b.id.toLowerCase() !== "chief").map(async (bot) => {
    const caps = await getDirectAttachmentCapabilities(parent.id, bot.id).catch(() => null);
    return { bot, reason: caps?.supported && caps.kinds.includes("image") ? undefined
      : caps?.reason ?? "Couldn’t confirm image support for this bot." };
  })) : [];
  for (const thread of threads) {
    const mode = modes.get(thread.id);
    const team = mode === "team";
    const unresolved = mode === undefined ? "Couldn’t verify the conversation mode. Reopen the picker."
      : mode === null && preview ? "Send a message in the conversation to set its mode first." : undefined;
    const kind = team ? "channel" : "solo";
    const label = `${project.name} › ${thread.title || "Untitled"}`;
    const base = { ...common, threadId: thread.id, engine: thread.engine, model: thread.model };
    rows.push({
      ...base, kind, id: JSON.stringify([unresolved ? "unavailable" : kind, project.id, thread.id]),
      preferred: !unresolved && !team && selected === thread.id,
      label: unresolved ? label : `${label} · ${team ? "Crew" : "Solo"}`,
      notice: unresolved ?? (thread.active_run ? "Queues behind the current run." : team ? "Shared with Crew." : "Only this conversation."),
      reason: untrusted ?? unresolved ?? (team && profile?.state !== "ready" ? "Check Crew setup before sending." : undefined)
        ?? (thread.active_run?.state === "awaiting_approval" ? "Review the pending request first." : undefined),
    });
    if (thread.lifecycle?.relation) continue;
    for (const { bot, reason } of bots) {
      rows.push({
        ...base, kind: "bot", botId: bot.id, id: JSON.stringify(["bot", project.id, thread.id, bot.id]),
        engine: bot.provider, model: bot.model, label: `${label} · Crew › ${bot.name}`, notice: "Direct message.", reason,
      });
    }
  }
  return rows;
}

export async function listDestinations(): Promise<Destination[]> {
  const route = parseRoute(window.location.hash);
  const selected = route.name === "thread" ? route.id : undefined;
  const state = useWorkspace.getState();
  const [projects, engines] = await Promise.all([state.projects.data ?? api.projects(), state.engines.data ?? api.engines()]);
  const loaded = Object.values(state.threads);
  const threads = (loaded.length ? loaded : await api.allThreads()).filter((thread) => !inaccessible(thread));
  const rows = (await Promise.all(projects.filter((p) => !p.library && !p.scratch).map((project) =>
    projectDestinations(project, threads.filter((t) => t.project_id === project.id), engines, selected)))).flat();
  const labels = new Set<string>();
  const duplicates = new Set<string>();
  for (const { label } of rows) {
    if (labels.has(label)) duplicates.add(label);
    labels.add(label);
  }
  const checks = new Map<string, ReturnType<typeof imageCheck>>();
  await Promise.all(rows.map(async (row) => {
    if (duplicates.has(row.label)) row.label += " · " + [row.threadId ?? row.projectId, row.botId]
      .filter(Boolean).map((id) => id?.slice(-8)).join(" / ");
    if (row.reason || row.kind === "bot") return;
    const check = checks.get(row.engine) ?? imageCheck(engines.find((e) => e.id === row.engine));
    checks.set(row.engine, check);
    row.reason = await (await check)(row, true);
  }));
  return rows;
}
