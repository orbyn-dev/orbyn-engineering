import { getEffectiveHarnessModel, listHarnessProfiles, type HarnessDestination } from "../../api/endpoints/harness";
import { isOrbynHarnessEngine } from "./harnessModel";

export type { HarnessDestination };

export function sameDestination(a: HarnessDestination | undefined, b: HarnessDestination) {
  return a?.profile_id === b.profile_id && a.model_id === b.model_id &&
    a.revision === b.revision && a.probe_generation === b.probe_generation;
}

// Each picker opening shares a profile read and one inherited lookup per project.
// A later submission always starts with a fresh lookup.
export function harnessDestinations() {
  const profiles = listHarnessProfiles().then((r) => r.profiles).catch(() => null);
  const load = (project_id: string) => getEffectiveHarnessModel({ project_id }).then((r) => r.effective).catch(() => null);
  const inherited = new Map<string, ReturnType<typeof load>>();
  return async (project: string, model: string | null): Promise<HarnessDestination | null> => {
    if (model === null && !inherited.has(project)) inherited.set(project, load(project));
    const effective = model === null ? await inherited.get(project) : null;
    if (effective) model = `${effective.profile_id}:${effective.model_id}`;
    if (!model) return null;
    const matches = (await profiles)?.filter((profile) =>
      (profile.allowed_models.length ? profile.allowed_models : [profile.model_id])
        .some((id) => `${profile.profile_id}:${id}` === model));
    const profile = matches?.[0];
    if (!profile?.probe_generation || matches?.length !== 1 || profile.credential_revoked ||
        (profile.auth_mode !== "none_local_trusted" && !profile.has_credential) ||
        profile.verification === "restricted" || (effective && (effective.verification === "restricted" ||
          effective.profile_id !== profile.profile_id || effective.revision !== profile.revision ||
          effective.protocol !== profile.protocol || effective.normalized_route !== profile.normalized_route))) return null;
    return {
      profile_id: profile.profile_id, model_id: model.slice(profile.profile_id.length + 1),
      revision: profile.revision, probe_generation: profile.probe_generation,
    };
  };
}

type Recipient = { engine: string; projectId: string; model: string | null; harness?: HarnessDestination };

export async function currentCaptureDestination(recipients: readonly Recipient[]) {
  const first = recipients[0];
  if (!first || !isOrbynHarnessEngine(first.engine)) return true;
  const live = await harnessDestinations()(first.projectId, first.model);
  return !!live && recipients.every((to) => sameDestination(to.harness, live));
}
