import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiFailure, pullsApi } from "../../api";
import {
  artifactExpiryStatus,
  fetchGitHubPullArtifacts,
  formatArtifactSize,
  parseGitHubRepoFromUrl,
  PullArtifacts,
  safeHttpsArtifactUrl,
  type GitHubArtifact,
} from "./PullArtifacts";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("PullArtifacts helpers", () => {
  it("parses only https github.com pull URLs", () => {
    expect(parseGitHubRepoFromUrl("https://github.com/acme/orbyn/pull/4585")).toEqual({ owner: "acme", repo: "orbyn" });
    expect(parseGitHubRepoFromUrl("http://github.com/acme/orbyn/pull/4585")).toBeNull();
    expect(parseGitHubRepoFromUrl("https://gitlab.com/acme/orbyn/-/merge_requests/1")).toBeNull();
  });

  it("allows only safe https GitHub-owned artifact URLs", () => {
    expect(safeHttpsArtifactUrl("https://api.github.com/repos/acme/orbyn/actions/artifacts/1/zip")).toBe(
      "https://api.github.com/repos/acme/orbyn/actions/artifacts/1/zip",
    );
    expect(safeHttpsArtifactUrl("https://objects.githubusercontent.com/artifact.zip")).toBe(
      "https://objects.githubusercontent.com/artifact.zip",
    );
    expect(safeHttpsArtifactUrl("http://api.github.com/repos/acme/orbyn/actions/artifacts/1/zip")).toBeNull();
    expect(safeHttpsArtifactUrl("javascript:alert(1)")).toBeNull();
    expect(safeHttpsArtifactUrl("data:text/html,<script>alert(1)</script>")).toBeNull();
    expect(safeHttpsArtifactUrl("https://127.0.0.1/artifact.zip")).toBeNull();
    expect(safeHttpsArtifactUrl("https://169.254.169.254/latest/meta-data/")).toBeNull();
    expect(safeHttpsArtifactUrl("https://evil.example/artifact.zip")).toBeNull();
    expect(safeHttpsArtifactUrl("https://notgithub.com/artifact.zip")).toBeNull();
    expect(safeHttpsArtifactUrl("https://user:pass@api.github.com/file")).toBeNull();
  });

  it("formats artifact sizes cleanly", () => {
    expect(formatArtifactSize(0)).toBe("0 B");
    expect(formatArtifactSize(512)).toBe("512 B");
    expect(formatArtifactSize(1536)).toBe("1.5 KB");
    expect(formatArtifactSize(2.5 * 1024 * 1024)).toBe("2.5 MB");
    expect(formatArtifactSize(-5)).toBe("0 B");
  });

  it("computes expiry labels accurately", () => {
    const now = Date.parse("2026-06-01T12:00:00Z");
    expect(artifactExpiryStatus({ expired: true, expires_at: "2026-06-05T12:00:00Z" }, now)).toEqual({
      label: "Expired",
      expired: true,
    });
    expect(artifactExpiryStatus({ expired: false, expires_at: "2026-06-01T11:00:00Z" }, now)).toEqual({
      label: "Expired",
      expired: true,
    });
    expect(artifactExpiryStatus({ expired: false, expires_at: "2026-06-04T12:00:00Z" }, now)).toEqual({
      label: "Expires in 3d",
      expired: false,
    });
    expect(artifactExpiryStatus({ expired: false, expires_at: "2026-06-01T15:00:00Z" }, now)).toEqual({
      label: "Expires in 3h",
      expired: false,
    });
  });

  it("degrades to an empty array when the artifacts endpoint returns 404, 405, or 501", async () => {
    const spy = vi.spyOn(pullsApi, "artifacts");
    spy.mockRejectedValueOnce(new ApiFailure("not_found", "Not found", 404));
    expect(await fetchGitHubPullArtifacts("proj-1", 45, new AbortController().signal)).toEqual([]);

    spy.mockRejectedValueOnce(new ApiFailure("method_not_allowed", "Method not allowed", 405));
    expect(await fetchGitHubPullArtifacts("proj-1", 45, new AbortController().signal)).toEqual([]);

    spy.mockRejectedValueOnce(new ApiFailure("unsupported", "Not implemented", 501));
    expect(await fetchGitHubPullArtifacts("proj-1", 45, new AbortController().signal)).toEqual([]);
  });

  it("rethrows server, network, and abort errors instead of swallowing them", async () => {
    const spy = vi.spyOn(pullsApi, "artifacts");
    const serverFailure = new ApiFailure("internal", "Internal error", 500);
    spy.mockRejectedValueOnce(serverFailure);
    await expect(fetchGitHubPullArtifacts("proj-1", 45, new AbortController().signal)).rejects.toBe(serverFailure);

    const networkError = new TypeError("Failed to fetch");
    spy.mockRejectedValueOnce(networkError);
    await expect(fetchGitHubPullArtifacts("proj-1", 45, new AbortController().signal)).rejects.toBe(networkError);

    const abortError = new DOMException("Aborted", "AbortError");
    spy.mockRejectedValueOnce(abortError);
    await expect(fetchGitHubPullArtifacts("proj-1", 45, new AbortController().signal)).rejects.toBe(abortError);
  });
});

describe("PullArtifacts component", () => {
  it("renders active and expired GitHub artifacts with https-only links", async () => {
    const future = new Date(Date.now() + 3 * 24 * 60 * 60 * 1000).toISOString();
    const artifacts: GitHubArtifact[] = [
      {
        id: 11,
        name: "playwright-report",
        size_in_bytes: 2 * 1024 * 1024,
        archive_download_url: "https://api.github.com/repos/acme/orbyn/actions/artifacts/11/zip",
        expired: false,
        expires_at: future,
        workflow_run: { id: 9001, head_sha: "abc123" },
      },
      {
        id: 12,
        name: "old-bundle",
        size_in_bytes: 4096,
        archive_download_url: "https://api.github.com/repos/acme/orbyn/actions/artifacts/12/zip",
        expired: true,
        expires_at: "2025-01-01T00:00:00Z",
        workflow_run: { id: 9001, head_sha: "abc123" },
      },
      {
        id: 13,
        name: "unsafe-link-artifact",
        size_in_bytes: 1024,
        archive_download_url: "javascript:alert(1)",
        expired: false,
        expires_at: future,
        workflow_run: { head_sha: "abc123" },
      },
      {
        id: 14,
        name: "other-commit-artifact",
        size_in_bytes: 1024,
        archive_download_url: "https://api.github.com/repos/acme/orbyn/actions/artifacts/14/zip",
        expired: false,
        expires_at: future,
        workflow_run: { id: 9002, head_sha: "def456" },
      },
    ];

    render(
      <PullArtifacts
        projectId="proj-1"
        number={4585}
        pullUrl="https://github.com/acme/orbyn/pull/4585"
        forge="github"
        headSha="abc123"
        fetcher={async () => artifacts}
      />,
    );

    const section = await screen.findByRole("region", { name: "CI artifacts" });
    expect(section).toHaveTextContent("playwright-report");
    expect(section).toHaveTextContent("2.0 MB");
    expect(section).toHaveTextContent("old-bundle");
    expect(section).toHaveTextContent("Expired");
    expect(section).not.toHaveTextContent("other-commit-artifact");

    const download = screen.getByRole("link", { name: "Download playwright-report" });
    expect(download).toHaveAttribute("href", "https://github.com/acme/orbyn/actions/runs/9001/artifacts/11");
    expect(download).toHaveAttribute("rel", "noopener noreferrer");
    expect(screen.queryByRole("link", { name: "Download old-bundle" })).toBeNull();
    expect(screen.queryByRole("link", { name: "Download unsafe-link-artifact" })).toBeNull();
  });

  it("clears stale artifacts immediately when switching to another pull request", async () => {
    const future = new Date(Date.now() + 2 * 24 * 60 * 60 * 1000).toISOString();
    const pending = new Promise<GitHubArtifact[]>(() => undefined);
    const fetcher = vi.fn((_projectId: string, num: number) =>
      num === 10
        ? Promise.resolve([
            {
              id: 1,
              name: "pr-10-artifact",
              size_in_bytes: 512,
              archive_download_url: "https://api.github.com/repos/acme/orbyn/actions/artifacts/1/zip",
              expired: false,
              expires_at: future,
            },
          ])
        : pending,
    );

    const { rerender, container } = render(
      <PullArtifacts
        projectId="proj-1"
        number={10}
        pullUrl="https://github.com/acme/orbyn/pull/10"
        forge="github"
        fetcher={fetcher}
      />,
    );

    expect(await screen.findByText("pr-10-artifact")).toBeInTheDocument();

    rerender(
      <PullArtifacts
        projectId="proj-1"
        number={11}
        pullUrl="https://github.com/acme/orbyn/pull/11"
        forge="github"
        fetcher={fetcher}
      />,
    );

    expect(screen.queryByText("pr-10-artifact")).toBeNull();
    expect(container.firstChild).toBeNull();
  });

  it("renders nothing when no artifacts exist", async () => {
    const { container } = render(
      <PullArtifacts
        projectId="proj-1"
        number={4585}
        pullUrl="https://github.com/acme/orbyn/pull/4585"
        forge="github"
        fetcher={async () => []}
      />,
    );
    await waitFor(() => {
      expect(container.firstChild).toBeNull();
    });
  });

  it("logs a warning and renders nothing when the artifact fetch fails unexpectedly", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => undefined);
    const failure = new ApiFailure("internal", "Server unavailable", 500);
    const { container } = render(
      <PullArtifacts
        projectId="proj-1"
        number={4585}
        pullUrl="https://github.com/acme/orbyn/pull/4585"
        forge="github"
        fetcher={async () => {
          throw failure;
        }}
      />,
    );
    await waitFor(() => {
      expect(warn).toHaveBeenCalledWith("PullArtifacts: failed to load CI artifacts", failure);
    });
    expect(container.firstChild).toBeNull();
  });

  it("does not log a warning when the artifact fetch rejects after unmount abort", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => undefined);
    let rejectFetch!: (reason: unknown) => void;
    const { unmount } = render(
      <PullArtifacts
        projectId="proj-1"
        number={4585}
        pullUrl="https://github.com/acme/orbyn/pull/4585"
        forge="github"
        fetcher={() =>
          new Promise<GitHubArtifact[]>((_, reject) => {
            rejectFetch = reject;
          })
        }
      />,
    );
    unmount();
    rejectFetch(new DOMException("Aborted", "AbortError"));
    await Promise.resolve();
    await Promise.resolve();
    expect(warn).not.toHaveBeenCalled();
  });
});
