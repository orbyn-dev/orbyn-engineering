import { Check, ChevronRight, Copy } from "lucide-react";
import { createContext, useContext, useMemo, useState, type ReactNode } from "react";
import { useRoute } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { IconButton } from "../../../ui/controls";
import { Collapsible } from "../../../ui/Collapsible";
import { CodeBlock } from "../code/CodeBlock";
import { MarkdownMedia, MarkdownThreadContext } from "./MarkdownMedia";
import { ExternalLink, FileLink, MarkdownProjectContext, ThreadLink } from "./MarkdownLink";
import { inlineText, parseBlocks, parseInline, type Block, type InlineNode } from "../../../lib/markdown";
import { fileLinkTarget, safeHref, threadLinkId } from "../../../lib/links";
import { Mermaid } from "./Mermaid";
import { Tex } from "./Tex";

/**
 * A small Markdown subset plus a strict, sanitized GFM HTML allowlist rendered
 * exclusively to React elements (zero raw HTML injection). Disallowed tags stay
 * literal text, and HTML links are restricted to http(s) while Markdown links
 * also support mailto, thread, and repository file targets. Partial input is
 * fine, which is what streaming produces.
 */

export { safeHref };

/** Off, the source stays as the person would have typed it. */
function InlineMath({ source }: { source: string }) {
  const enabled = useUi((state) => state.mathRendering);
  return enabled ? <Tex source={source} block={false} /> : <>${source}$</>;
}

function MathBlock({ source }: { source: string }) {
  const enabled = useUi((state) => state.mathRendering);
  return enabled ? <Tex source={source} block /> : <p dir="auto">{`$$${source}$$`}</p>;
}

function linkFor(key: string, rawHref: string, label: ReactNode, fallback: string): ReactNode {
  const thread = threadLinkId(rawHref);
  if (thread) return <ThreadLink key={key} id={thread}>{label}</ThreadLink>;
  const href = safeHref(rawHref);
  if (href) return <ExternalLink key={key} href={href}>{label}</ExternalLink>;
  const file = fileLinkTarget(rawHref);
  if (file) return <FileLink key={key} path={file.path} line={file.line}>{label}</FileLink>;
  return fallback;
}

const RemoteImages = createContext<"render" | "link">("render");

function InlineMedia({ source, alt, fallback }: { source: string; alt: string; fallback: string }) {
  const policy = useContext(RemoteImages);
  const href = safeHref(source);
  if (policy === "link" && href && /^https?:/i.test(href)) {
    return <ExternalLink href={href}>{alt || "Image"}</ExternalLink>;
  }
  return <MarkdownMedia source={source} alt={alt} fallback={fallback} />;
}

function renderNodes(nodes: InlineNode[], keyPrefix = ""): ReactNode[] {
  return nodes.map((node, index) => {
    const key = `${keyPrefix}${index}`;
    switch (node.type) {
      case "text":
        return node.text;
      case "break":
        return <br key={key} />;
      case "code":
        return <code key={key}>{node.text}</code>;
      case "strong":
        return <strong key={key}>{renderNodes(node.children, `${key}-`)}</strong>;
      case "em":
        return <em key={key}>{renderNodes(node.children, `${key}-`)}</em>;
      case "del":
        return <del key={key}>{renderNodes(node.children, `${key}-`)}</del>;
      case "sup":
        return <sup key={key}>{renderNodes(node.children, `${key}-`)}</sup>;
      case "sub":
        return <sub key={key}>{renderNodes(node.children, `${key}-`)}</sub>;
      case "kbd":
        return <kbd key={key}>{renderNodes(node.children, `${key}-`)}</kbd>;
      case "math":
        return <InlineMath key={key} source={node.source} />;
      case "image":
        return <InlineMedia key={key} source={node.src} alt={node.alt} fallback={node.fallback} />;
      case "link": {
        const children = renderNodes(node.children, `${key}-`);
        return node.htmlOnly
          ? <ExternalLink key={key} href={node.href}>{children}</ExternalLink>
          : linkFor(key, node.href, children, node.fallback);
      }
    }
  });
}

function renderInline(text: string, keyPrefix = "", fromHtml = false): ReactNode[] {
  return renderNodes(parseInline(text, fromHtml), keyPrefix);
}

function withBreaks(text: string, fromHtml = false): ReactNode[] {
  const parts = text.split("\n");
  return parts.flatMap((part, at) => {
    const nodes = renderInline(part, `l${at}-`, fromHtml);
    return at < parts.length - 1 ? [...nodes, <br key={`br${at}`} />] : nodes;
  });
}

function Details({ block, path }: { block: Extract<Block, { type: "details" }>; path: string }) {
  return (
    <Collapsible
      className="md-details"
      persistId={`details:${path}:${block.summary}`}
      defaultOpen={Boolean(block.open)}
      summaryClassName="trace-summary"
      summary={
        <>
          <ChevronRight size={14} className="chev" aria-hidden />
          <span className="trace-label">{renderInline(block.summary, "", Boolean(block.fromHtml))}</span>
        </>
      }
    >
      {block.blocks.map((child, childIndex) => renderBlock(child, childIndex, `${path}-${childIndex}`))}
    </Collapsible>
  );
}

const tableText = (block: Extract<Block, { type: "table" }>) => {
  const columnCount = Math.max(block.head.length, ...block.rows.map((row) => row.length));
  const allRows = block.head.length > 0 ? [block.head, ...block.rows] : block.rows;
  const fromHtml = Boolean(block.fromHtml);
  return allRows
    .map((row) => Array.from({ length: columnCount }, (_, at) => inlineText(row[at] ?? "", fromHtml)).join("\t"))
    .join("\n");
};

function Table({ block }: { block: Extract<Block, { type: "table" }> }) {
  const [copied, setCopied] = useState(false);
  const copy = () =>
    void navigator.clipboard?.writeText(tableText(block)).then(() => {
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    }, () => undefined);
  const align = (column: number) => block.aligns[column] ?? undefined;
  const columnCount = Math.max(block.head.length, ...block.rows.map((row) => row.length));
  const fromHtml = Boolean(block.fromHtml);
  return (
    <div className="md-table-wrap">
      <div className="md-table" tabIndex={0}>
        <table>
          {block.head.length > 0 ? (
            <thead>
              <tr>
                {Array.from({ length: columnCount }, (_, at) => (
                  <th key={at} style={{ textAlign: align(at) }}>{renderInline(block.head[at] ?? "", "", fromHtml)}</th>
                ))}
              </tr>
            </thead>
          ) : null}
          <tbody>
            {block.rows.map((row, at) => (
              <tr key={at}>
                {Array.from({ length: columnCount }, (_, cell) => (
                  <td key={cell} style={{ textAlign: align(cell) }}>{renderInline(row[cell] ?? "", "", fromHtml)}</td>
                ))}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <span className="md-table-actions">
        <IconButton label={copied ? "Copied" : "Copy table"} onClick={copy}>
          {copied ? <Check size={14} aria-hidden /> : <Copy size={14} aria-hidden />}
        </IconButton>
      </span>
    </div>
  );
}

function renderBlock(block: Block, key: number, path: string): ReactNode {
  switch (block.type) {
    case "heading": {
      const Tag = `h${block.level + 1}` as "h2" | "h3" | "h4" | "h5";
      return <Tag key={key} dir="auto">{renderInline(block.text, "", Boolean(block.fromHtml))}</Tag>;
    }
    case "paragraph":
      return <p key={key} dir="auto">{withBreaks(block.text, Boolean(block.fromHtml))}</p>;
    case "code":
      return block.lang === "mermaid" ? (
        <Mermaid key={key} code={block.text} />
      ) : (
        <CodeBlock key={key} code={block.text} lang={block.lang} />
      );
    case "quote":
      return (
        <blockquote key={key} dir="auto">
          {block.blocks.map((child, childIndex) => renderBlock(child, childIndex, `${path}-${childIndex}`))}
        </blockquote>
      );
    case "math":
      return <MathBlock key={key} source={block.source} />;
    case "details":
      return <Details key={key} block={block} path={path} />;
    case "list": {
      const children = block.items.map((item, at) => {
        const done = block.tasks[at];
        const rendered = item.map((child, childIndex) => renderBlock(child, childIndex, `${path}-${at}-${childIndex}`));
        return done === null || done === undefined ? (
          <li key={at} dir="auto">{rendered}</li>
        ) : (
          <li key={at} dir="auto" className="md-task" id={`${path}-task-${at}`}>
            <input type="checkbox" checked={done} disabled aria-labelledby={`${path}-task-${at}`} onChange={() => undefined} />
            {rendered}
          </li>
        );
      });
      return block.ordered ? (
        <ol key={key} start={block.start === 1 ? undefined : block.start}>
          {children}
        </ol>
      ) : (
        <ul key={key}>{children}</ul>
      );
    }
    case "table":
      return <Table key={key} block={block} />;
    case "rule":
      return <hr key={key} />;
  }
}

export function Markdown({ text, projectId = null, remoteImages = "render", repoId }: { text: string; projectId?: string | null; remoteImages?: "render" | "link"; /** The repository whose file is drawn: its relative media and links are that repository's, never the thread's folder's. */ repoId?: string }) {
  const blocks = useMemo(() => parseBlocks(text.split(/\r\n|\n|\r/)), [text]);
  const route = useRoute();
  const threadId = route.name === "thread" ? route.id : null;
  const cwd = useWorkspace((state) => (threadId === null ? null : (state.threads[threadId]?.cwd ?? null)));
  const thread = useMemo(
    () => (threadId === null ? null : { id: threadId, cwd, ...(repoId === undefined ? {} : { repoId }) }),
    [threadId, cwd, repoId],
  );
  return (
    <MarkdownProjectContext.Provider value={projectId}>
      <MarkdownThreadContext.Provider value={thread}>
        <RemoteImages.Provider value={remoteImages}>
          <div className="md">{blocks.map((block, at) => renderBlock(block, at, String(at)))}</div>
        </RemoteImages.Provider>
      </MarkdownThreadContext.Provider>
    </MarkdownProjectContext.Provider>
  );
}
