import { api } from "../../../api/client";
import type { EngineStatus, Project, Thread } from "../../../api/types";
import { useConnection } from "../../../product/state/connection";
import { parseRoute } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { getProjectCrewProfile, useCrewProfiles } from "../../crew";
import { getDirectAttachmentCapabilities, getRememberedThreadMode } from "../../thread";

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
}

export function inaccessible(thread: Thread) {
  return thread.project_removed || thread.lifecycle?.archived_at ||
    (thread.lifecycle?.relation && thread.lifecycle.relation !== "fork");
}

export async function imageCheck(engine: EngineStatus | undefined) {
  if (!engine?.installed || engine.auth === "logged_out" || engine.updating) {
    return () => "Connect this engine before sending.";
  }
  const catalog = await api.models(engine.id).catch(() => null);
  return (model: string | null) => {
    const chosen = model ? catalog?.models.find((item) => item.id === model)
      : catalog?.models.find((item) => item.is_default) ?? catalog?.models[0];
    if (!chosen) return "Couldn’t verify this model. Choose another conversation.";
    const inputs = chosen.input_modalities;
    if (!inputs?.length) return "This model hasn’t reported image support.";
    if (!inputs.some((input) => input.toLowerCase() === "image")) return "This model can’t take images.";
    return undefined;
  };
}

async function projectDestinations(project: Project, threads: Thread[], engines: EngineStatus[], selected?: string) {
  const profile = project.trusted && threads.length && useConnection.getState().crewPreview
    ? await getProjectCrewProfile(project.id).catch(() => null) : null;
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
    const team = (getRememberedThreadMode(thread.id) ?? (profile?.state === "ready"
      ? profile.default_thread_mode ?? useCrewProfiles.getState().global.defaultThreadMode : "solo")) === "team";
    const kind = team ? "channel" : "solo";
    const label = `${project.name} › ${thread.title || "Untitled"}`;
    const base = { ...common, threadId: thread.id, engine: thread.engine, model: thread.model };
    rows.push({
      ...base, kind, id: JSON.stringify([kind, project.id, thread.id]), preferred: !team && selected === thread.id,
      label: `${label} · ${team ? "Crew" : "Solo"}`,
      notice: thread.active_run ? "Queues behind the current run." : team ? "Shared with Crew." : "Only this conversation.",
      reason: untrusted ?? (team && profile?.state !== "ready" ? "Check Crew setup before sending." : undefined)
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
    row.reason = (await check)(row.model);
  }));
  return rows;
}
