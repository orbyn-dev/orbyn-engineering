import type { SemCertifyResponse } from "../generated/SemCertifyResponse";
import type { SemDiffResponse } from "../generated/SemDiffResponse";
import type { SemImpactResponse } from "../generated/SemImpactResponse";
import type { SemStatus } from "../generated/SemStatus";
import { request } from "./client";

export type SemDiffParams = { threadId?: string; range?: string; staged?: boolean };
export type SemImpactParams = { threadId?: string; target?: string; diff?: string; file?: string; tests?: boolean };
export type SemCertifyParams = { threadId?: string; range?: string };

function buildQuery(entries: ReadonlyArray<readonly [string, string | undefined]>): string {
  const qs = new URLSearchParams();
  for (const [key, value] of entries) {
    if (value !== undefined && value !== "") qs.set(key, value);
  }
  const encoded = qs.toString();
  return encoded ? `?${encoded}` : "";
}

function trimValue(value: string | undefined): string | undefined {
  const trimmed = value?.trim();
  return trimmed ? trimmed : undefined;
}

/** Local `sem` CLI availability and provenance. */
export function semStatus(signal?: AbortSignal): Promise<SemStatus> {
  return request<SemStatus>("GET", "/api/sem/status", undefined, signal);
}

/** Structural entity diff for a project checkout or thread worktree. */
export function semDiff(
  projectId: string,
  params?: SemDiffParams,
  signal?: AbortSignal,
): Promise<SemDiffResponse> {
  const range = trimValue(params?.range);
  const query = buildQuery([
    ["thread_id", trimValue(params?.threadId)],
    ["range", range],
    ["staged", !range && params?.staged === true ? "true" : undefined],
  ]);
  return request<SemDiffResponse>(
    "GET",
    `/api/projects/${encodeURIComponent(projectId)}/sem/diff${query}`,
    undefined,
    signal,
  );
}

/** Caller impact and affected tests for an entity, file, or diff range. */
export function semImpact(
  projectId: string,
  params?: SemImpactParams,
  signal?: AbortSignal,
): Promise<SemImpactResponse> {
  const query = buildQuery([
    ["thread_id", trimValue(params?.threadId)],
    ["target", trimValue(params?.target)],
    ["diff", trimValue(params?.diff)],
    ["file", trimValue(params?.file)],
    ["tests", params?.tests === true ? "true" : undefined],
  ]);
  return request<SemImpactResponse>(
    "GET",
    `/api/projects/${encodeURIComponent(projectId)}/sem/impact${query}`,
    undefined,
    signal,
  );
}

/** Local review certificate (changed entities, untouched callers, affected tests). */
export function semCertify(
  projectId: string,
  params?: SemCertifyParams,
  signal?: AbortSignal,
): Promise<SemCertifyResponse> {
  const query = buildQuery([
    ["thread_id", trimValue(params?.threadId)],
    ["range", trimValue(params?.range)],
  ]);
  return request<SemCertifyResponse>(
    "GET",
    `/api/projects/${encodeURIComponent(projectId)}/sem/certify${query}`,
    undefined,
    signal,
  );
}
