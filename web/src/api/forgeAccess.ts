import { request } from "./client";
import type { RepositoryForgeAccess } from "../generated/RepositoryForgeAccess";
import type { SetRepositoryForge } from "../generated/SetRepositoryForge";

const q = encodeURIComponent;
function forgeAccessPath(projectId: string, repoId: string) {
  return `/api/projects/${q(projectId)}/forge-access${repoId === projectId ? "" : `?repo_id=${q(repoId)}`}`;
}

export function checkRepositoryAccess(projectId: string, repoId: string, signal?: AbortSignal) {
  return request<RepositoryForgeAccess>("GET", forgeAccessPath(projectId, repoId), undefined, signal);
}

export function setRepositoryForge(projectId: string, repoId: string, body: SetRepositoryForge) {
  return request<RepositoryForgeAccess>("PUT", forgeAccessPath(projectId, repoId), body);
}
