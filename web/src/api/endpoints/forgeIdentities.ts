import { request } from "./transport.ts";
import type { ForgeIdentityRule } from "../../generated/ForgeIdentityRule";
import type { ResolvedForgeIdentity } from "../../generated/ResolvedForgeIdentity";
import type { SetProjectForgeIdentity } from "../../generated/SetProjectForgeIdentity";
import type { UpsertForgeIdentityRule } from "../../generated/UpsertForgeIdentityRule";

const q = encodeURIComponent;

function projectForgeIdentityPath(projectId: string, repoId?: string): string {
  const query = repoId && repoId !== projectId ? `?repo_id=${q(repoId)}` : "";
  return `/api/projects/${q(projectId)}/forge-identity${query}`;
}

export const forgeIdentityEndpoints = {
  forgeIdentityRules: (signal?: AbortSignal) =>
    request<ForgeIdentityRule[]>("GET", "/api/settings/forge-identities", undefined, signal),
  upsertForgeIdentityRule: (body: UpsertForgeIdentityRule) =>
    request<ForgeIdentityRule>("PUT", "/api/settings/forge-identities", body),
  deleteForgeIdentityRule: (id: string) =>
    request<void>("DELETE", `/api/settings/forge-identities/${q(id)}`),
  projectForgeIdentity: (projectId: string, repoId?: string, signal?: AbortSignal) =>
    request<ResolvedForgeIdentity>("GET", projectForgeIdentityPath(projectId, repoId), undefined, signal),
  setProjectForgeIdentity: (projectId: string, body: SetProjectForgeIdentity, repoId?: string) =>
    request<ResolvedForgeIdentity>("PUT", projectForgeIdentityPath(projectId, repoId), body),
};
