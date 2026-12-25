import { createContext, useContext, useEffect, useRef, useState, type MouseEvent, type ReactNode } from "react";
import { api } from "../api";
import { navigate, parseRoute } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Menu } from "../../../ui/Menu";
import { Presence } from "../../../ui/Presence";
import { PullLinkPreview } from "./PullLinkPreview";
import { MarkdownThreadContext } from "./MarkdownMedia";
import { FileTypeIcon } from "../icons/fileIcon";
import { pullNumberOf } from "./pullLink";

const HOVER_DELAY_MS = 350;

/** A transcript supplies its own source navigation, including side chats and worker sessions. */
export const MarkdownSourceContext = createContext<{
  threadId: string | null;
  open(threadId: string | null, path: string, line: number | null, raw: string, repoId?: string): void;
} | null>(null);

/** The project whose pull request links this prose can preview. */
export const MarkdownProjectContext = createContext<string | null>(null);

/** The current thread's project, when a PR link is hovered outside a pull page. */
export function previewProjectId(hash = window.location.hash): string | null {
  const route = parseRoute(hash);
  return route.name === "thread" ? (useWorkspace.getState().threads[route.id]?.project_id ?? null) : null;
}

export function ThreadLink({ id, children }: { id: string; children: ReactNode }) {
  return (
    <a
      href={`#/threads/${encodeURIComponent(id)}`}
      className="md-thread-link"
      onClick={(event) => {
        event.preventDefault();
        navigate({ name: "thread", id });
      }}
    >
      {children}
    </a>
  );
}

/** A link names a file of the repository whose Markdown draws it only when it is relative: an absolute path is not one
 * repository's, and the app has no absolute root to strip it down to. */
const inRepository = (path: string) =>
  !(path.startsWith("/") || /^[A-Za-z]:[\\/]/.test(path) || path.startsWith("\\\\"));

export function FileLink({
  path,
  line,
  raw = path,
  inlineCode = false,
  children,
}: {
  path: string;
  line: number | null;
  raw?: string;
  inlineCode?: boolean;
  children: ReactNode;
}) {
  const source = useContext(MarkdownSourceContext);
  const revealFile = useUi((state) => state.revealFile);
  // Drawn inside another repository's file, the link names that repository's path: the same path in the thread's own
  // checkout is a different file, so the tab it opens carries the repo_id the viewer was given.
  const repoId = useContext(MarkdownThreadContext)?.repoId;
  return (
    <button
      type="button"
      className={inlineCode ? "md-file-link md-file-link-code" : "md-file-link"}
      title={line ? `${path}:${line}` : path}
      onClick={() => {
        if (source) return source.open(source.threadId, path, line, raw, inRepository(path) ? repoId : undefined);
        const route = parseRoute(window.location.hash);
        const thread = route.name === "thread" ? useWorkspace.getState().threads[route.id] : null;
        if (thread) revealFile(path, line, { threadId: thread.id, cwd: thread.cwd }, inRepository(path) ? repoId : undefined);
      }}
    >
      <FileTypeIcon path={path} size={inlineCode ? 12 : 13} className="md-file-icon" />
      {children}
    </button>
  );
}

/** The hash in a commit's address on a host. */
export const commitShaOf = (href: string): string | null =>
  /^https:\/\/[^/]+\/[^/]+\/[^/]+\/(?:-\/)?commit\/([0-9a-f]{7,40})(?:[/?#].*)?$/i.exec(href)?.[1] ?? null;

/** Shows a commit this checkout has in the Diff surface, and sends any other to the host. */
async function openCommit(threadId: string, sha: string, href: string) {
  const commits = await api.commits(threadId).catch(() => []);
  const target = sha.toLowerCase();
  const local = commits.find((commit) => commit.sha.toLowerCase().startsWith(target));
  if (local) useUi.getState().revealCommit(local.sha);
  else window.open(href, "_blank", "noopener,noreferrer");
}

export function ExternalLink({ href, children }: { href: string; children: ReactNode }) {
  const [menu, setMenu] = useState<{ x: number; y: number } | null>(null);
  const [preview, setPreview] = useState<{ anchor: DOMRect; projectId: string } | null>(null);
  const inApp = useUi((state) => state.pullLinksInApp);
  const contextProject = useContext(MarkdownProjectContext);
  const number = pullNumberOf(href);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  const stopPreview = () => {
    clearTimeout(timer.current);
    setPreview(null);
  };
  const onContext = (event: MouseEvent) => {
    event.preventDefault();
    stopPreview();
    setMenu({ x: event.clientX, y: event.clientY });
  };
  const onClick = (event: MouseEvent) => {
    stopPreview();
    const project = contextProject ?? previewProjectId();
    if (number !== null && inApp && project) {
      event.preventDefault();
      navigate({ name: "pulls", project, number });
      return;
    }
    const commit = commitShaOf(href);
    const thread = /^#\/threads\/([^/?]+)/.exec(window.location.hash)?.[1];
    if (commit && thread) {
      event.preventDefault();
      void openCommit(decodeURIComponent(thread), commit, href);
      return;
    }
    const { linkTarget, showInBrowser } = useUi.getState();
    if (linkTarget !== "in-app" || !/^https?:/i.test(href) || !window.location.hash.startsWith("#/threads/")) return;
    event.preventDefault();
    showInBrowser(href);
  };
  return (
    <>
      <a
        href={href}
        target="_blank"
        rel="noreferrer noopener"
        onClick={onClick}
        onContextMenu={onContext}
        onPointerEnter={(event) => {
          if (number === null || event.pointerType !== "mouse") return;
          const projectId = contextProject ?? previewProjectId();
          if (!projectId) return;
          const anchor = event.currentTarget.getBoundingClientRect();
          timer.current = setTimeout(() => setPreview({ anchor, projectId }), HOVER_DELAY_MS);
        }}
        onPointerLeave={stopPreview}
      >
        {children}
      </a>
      {preview && number !== null ? (
        <PullLinkPreview href={href} number={number} projectId={preview.projectId} anchor={preview.anchor} />
      ) : null}
      <Presence>{menu ? (
        <Menu
          x={menu.x}
          y={menu.y}
          label="Link"
          onClose={() => setMenu(null)}
          items={[
            {
              label: number === null ? "Open link" : "Open on the host",
              onSelect: () => void window.open(href, "_blank", "noopener,noreferrer"),
            },
            { label: "Copy link", onSelect: () => void navigator.clipboard?.writeText(href) },
          ]}
        />
      ) : null}</Presence>
    </>
  );
}
