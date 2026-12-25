import { Download, Package } from "lucide-react";
import { useEffect, useState } from "react";
import { ApiFailure, pullsIn } from "../../api";
import { repoPart, usePullRepo } from "../pullRepo";

/** Matches GitHub `/repos/{owner}/{repo}/actions/artifacts` item shape. */
export interface GitHubArtifact {
  id: number;
  name: string;
  size_in_bytes: number;
  archive_download_url?: string | null;
  url?: string | null;
  expired: boolean;
  created_at?: string | null;
  expires_at?: string | null;
  workflow_run?: {
    id?: number;
    head_sha?: string | null;
  } | null;
}

export interface GitHubArtifactsResponse {
  total_count?: number;
  artifacts?: GitHubArtifact[];
}

export interface PullArtifactsProps {
  projectId: string;
  number: number;
  pullUrl?: string | null;
  forge?: string | null;
  headSha?: string | null;
  /** Optional preloaded artifacts (skips network fetch when provided). */
  artifacts?: readonly GitHubArtifact[];
  /** Optional override for fetching artifacts (primarily for tests or custom transports). */
  fetcher?: (projectId: string, number: number, signal: AbortSignal, repoId?: string) => Promise<GitHubArtifact[]>;
}

const GITHUB_USERCONTENT_SUFFIX = ".githubusercontent.com";

function isAllowedGitHubArtifactHost(hostname: string): boolean {
  const host = hostname.toLowerCase();
  if (host === "github.com" || host === "api.github.com") return true;
  return host.endsWith(GITHUB_USERCONTENT_SUFFIX) && host.length > GITHUB_USERCONTENT_SUFFIX.length;
}

/** Parses `https://github.com/{owner}/{repo}/pull/{number}` strictly. */
export function parseGitHubRepoFromUrl(pullUrl: string | null | undefined): { owner: string; repo: string } | null {
  if (!pullUrl || !URL.canParse(pullUrl)) return null;
  const parsed = new URL(pullUrl);
  if (parsed.protocol !== "https:" || parsed.hostname.toLowerCase() !== "github.com") return null;
  const parts = parsed.pathname.split("/").filter(Boolean);
  if (parts.length < 4 || parts[2] !== "pull") return null;
  const [owner, repo] = parts;
  if (!owner || !repo) return null;
  return { owner, repo };
}

/** Validates an artifact URL strictly as `https:`-only on GitHub-owned hosts with no credentials or control characters. */
export function safeHttpsArtifactUrl(raw: string | null | undefined): string | null {
  if (!raw || /[\s\\\p{Cc}]/u.test(raw) || !URL.canParse(raw)) return null;
  const parsed = new URL(raw);
  if (parsed.protocol !== "https:" || !parsed.hostname || parsed.username || parsed.password) return null;
  if (!isAllowedGitHubArtifactHost(parsed.hostname)) return null;
  return parsed.toString();
}

/** Resolves a safe `https:` download/view link for a GitHub Actions artifact. */
export function resolveArtifactLink(
  artifact: GitHubArtifact,
  repo: { owner: string; repo: string } | null,
): string | null {
  if (artifact.expired) return null;
  const runId = artifact.workflow_run?.id;
  if (repo && typeof runId === "number" && Number.isInteger(runId) && runId > 0 && Number.isInteger(artifact.id) && artifact.id > 0) {
    return safeHttpsArtifactUrl(
      `https://github.com/${encodeURIComponent(repo.owner)}/${encodeURIComponent(repo.repo)}/actions/runs/${runId}/artifacts/${artifact.id}`,
    );
  }
  return safeHttpsArtifactUrl(artifact.archive_download_url) ?? safeHttpsArtifactUrl(artifact.url);
}

/** Formats byte counts into compact human-readable sizes. */
export function formatArtifactSize(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB"];
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  const formatted = unit === 0 ? `${Math.round(value)}` : value >= 10 ? value.toFixed(0) : value.toFixed(1);
  return `${formatted} ${units[unit]}`;
}

/** Computes a concise expiry badge label and expired flag. */
export function artifactExpiryStatus(
  artifact: Pick<GitHubArtifact, "expired" | "expires_at">,
  nowMs = Date.now(),
): { label: string; expired: boolean } {
  if (artifact.expired) return { label: "Expired", expired: true };
  if (!artifact.expires_at) return { label: "Active", expired: false };
  const expiresMs = Date.parse(artifact.expires_at);
  if (Number.isNaN(expiresMs)) return { label: "Active", expired: false };
  const remainingMs = expiresMs - nowMs;
  if (remainingMs <= 0) return { label: "Expired", expired: true };
  const hours = Math.floor(remainingMs / (60 * 60 * 1000));
  if (hours >= 24) {
    const days = Math.ceil(hours / 24);
    return { label: `Expires in ${days}d`, expired: false };
  }
  if (hours >= 1) return { label: `Expires in ${hours}h`, expired: false };
  return { label: "Expires soon", expired: false };
}

/** Parses a GitHub `/repos/{owner}/{repo}/actions/artifacts` payload safely. */
export function parseGitHubArtifactsPayload(payload: unknown): GitHubArtifact[] {
  if (Array.isArray(payload)) return payload.filter(isGitHubArtifact);
  if (payload && typeof payload === "object" && "artifacts" in payload) {
    const list = (payload as GitHubArtifactsResponse).artifacts;
    return Array.isArray(list) ? list.filter(isGitHubArtifact) : [];
  }
  return [];
}

function isGitHubArtifact(value: unknown): value is GitHubArtifact {
  if (!value || typeof value !== "object") return false;
  const item = value as Record<string, unknown>;
  return (
    typeof item.id === "number" &&
    Number.isInteger(item.id) &&
    item.id > 0 &&
    typeof item.name === "string" &&
    typeof item.size_in_bytes === "number" &&
    Number.isFinite(item.size_in_bytes) &&
    item.size_in_bytes >= 0 &&
    typeof item.expired === "boolean"
  );
}

/** Fetches pull request CI artifacts via the shared API client; degrades to [] on 404 or unsupported host. */
export async function fetchGitHubPullArtifacts(
  projectId: string,
  number: number,
  signal: AbortSignal,
  repoId?: string,
): Promise<GitHubArtifact[]> {
  try {
    const payload = await pullsIn(repoId).artifacts(projectId, number, signal);
    return parseGitHubArtifactsPayload(payload);
  } catch (failure) {
    if (failure instanceof ApiFailure && (failure.status === 404 || failure.status === 405 || failure.status === 501)) {
      return [];
    }
    throw failure;
  }
}

/** Read-only GitHub CI artifacts viewer. Degrades to null when no artifacts exist or endpoint returns 404. */
export function PullArtifacts({
  projectId,
  number,
  pullUrl,
  forge,
  headSha,
  artifacts: preloaded,
  fetcher = fetchGitHubPullArtifacts,
}: PullArtifactsProps) {
  const repoId = usePullRepo();
  const repo = parseGitHubRepoFromUrl(pullUrl);
  const isGitHub = forge === "github" || (forge == null && repo !== null);
  const key = `${projectId}${repoPart(repoId)}:${number}`;
  const [loaded, setLoaded] = useState<{ key: string; items: GitHubArtifact[] }>({ key, items: [] });

  useEffect(() => {
    if (preloaded !== undefined || !isGitHub) {
      setLoaded({ key, items: [] });
      return;
    }
    setLoaded({ key, items: [] });
    const controller = new AbortController();
    void fetcher(projectId, number, controller.signal, repoId).then(
      (items) => {
        if (!controller.signal.aborted) setLoaded({ key, items });
      },
      (failure: unknown) => {
        if (controller.signal.aborted) return;
        console.warn("PullArtifacts: failed to load CI artifacts", failure);
        setLoaded({ key, items: [] });
      },
    );
    return () => controller.abort();
  }, [key, projectId, number, repoId, isGitHub, preloaded, fetcher]);

  if (!isGitHub && preloaded === undefined) return null;
  const source = preloaded ?? (loaded.key === key ? loaded.items : []);
  const visible = headSha
    ? source.filter((item) => !item.workflow_run?.head_sha || item.workflow_run.head_sha === headSha)
    : source;

  if (visible.length === 0) return null;

  return (
    <section className="pull-section pull-card pull-artifacts" aria-label="CI artifacts">
      <h3>
        <Package size={14} aria-hidden /> CI artifacts
      </h3>
      <ul className="pull-artifacts-list">
        {visible.map((artifact) => {
          const expiry = artifactExpiryStatus(artifact);
          const href = expiry.expired ? null : resolveArtifactLink(artifact, repo);
          return (
            <li key={artifact.id} className="pull-artifact-row" data-expired={expiry.expired || undefined}>
              <span className="pull-artifact-name">{artifact.name}</span>
              <span className="pull-artifact-size muted">{formatArtifactSize(artifact.size_in_bytes)}</span>
              <span className="pull-artifact-expiry" data-expired={expiry.expired || undefined}>
                {expiry.label}
              </span>
              {href ? (
                <a
                  className="pull-artifact-link"
                  href={href}
                  target="_blank"
                  rel="noopener noreferrer"
                  aria-label={`Download ${artifact.name}`}
                >
                  <Download size={12} aria-hidden />
                  <span>Download</span>
                </a>
              ) : null}
            </li>
          );
        })}
      </ul>
    </section>
  );
}
