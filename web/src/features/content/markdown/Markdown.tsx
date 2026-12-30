import { Check, ChevronRight, Copy } from "lucide-react";
import "../../../styles/rich-content.css";
import { createContext, memo, useContext, useEffect, useId, useMemo, useRef, useState, type ReactNode } from "react";
import { useRoute } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { IconButton } from "../../../ui/controls";
import { Collapsible } from "../../../ui/Collapsible";
import { CodeBlock } from "../code/CodeBlock";
import { MarkdownMedia, MarkdownThreadContext } from "./MarkdownMedia";
import { ExternalLink, FileLink, MarkdownProjectContext, MarkdownSourceContext, ThreadLink } from "./MarkdownLink";
import { inlineText, parseBlocks, parseInline, type Block, type InlineNode } from "../../../lib/markdown";
import { fileLinkTarget, inlineCodeFileTarget, safeHref, threadLinkId } from "../../../lib/links";
import { Mermaid } from "./Mermaid";
import { createBlockParser } from "./stream/streamBlocks";
import { Tex } from "./Tex";

/**
 * A small Markdown subset plus a strict, sanitized GFM HTML allowlist rendered
 * exclusively to React elements (zero raw HTML injection). Disallowed tags stay
 * literal text, and HTML links are restricted to http(s) while Markdown links
 * also support mailto, thread, and repository file targets. Partial input is
 * fine, which is what streaming produces.
 */

/** Off, the source stays as the person would have typed it. */
function InlineMath({ source }: { source: string }) {
  const enabled = useUi((state) => state.mathRendering);
  return enabled ? <Tex source={source} block={false} /> : <>${source}$</>;
}

function MathBlock({ source }: { source: string }) {
  const enabled = useUi((state) => state.mathRendering);
  return enabled ? <Tex source={source} block /> : <p dir="auto">{`$$${source}$$`}</p>;
}

function MarkdownLinkNode({
  rawHref,
  fallback,
  insideInteractive = false,
  children,
}: {
  rawHref: string;
  fallback: string;
  insideInteractive?: boolean;
  children: ReactNode;
}) {
  const cwd = useContext(MarkdownThreadContext)?.cwd ?? null;
  const thread = threadLinkId(rawHref);
  if (thread) return <ThreadLink id={thread}>{children}</ThreadLink>;
  const href = safeHref(rawHref);
  if (href) return <ExternalLink href={href}>{children}</ExternalLink>;
  const file = fileLinkTarget(rawHref, cwd);
  if (file) {
    return insideInteractive ? <>{children}</> : <FileLink path={file.path} line={file.line} raw={rawHref}>{children}</FileLink>;
  }
  return <>{fallback}</>;
}

function InlineCodeNode({ text, insideInteractive }: { text: string; insideInteractive: boolean }) {
  const cwd = useContext(MarkdownThreadContext)?.cwd ?? null;
  if (insideInteractive) return <code>{text}</code>;
  const file = inlineCodeFileTarget(text, cwd);
  if (file) {
    return (
      <FileLink path={file.path} line={file.line} raw={text} inlineCode>
        <code>{text}</code>
      </FileLink>
    );
  }
  return <code>{text}</code>;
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

type InlineMode = "normal" | "nested" | "preview";
type TextRenderer = (text: string, keyPrefix: string) => ReactNode;

function renderNodes(
  nodes: InlineNode[],
  keyPrefix = "",
  mode: InlineMode = "normal",
  renderText?: TextRenderer,
): ReactNode[] {
  return nodes.map((node, index) => {
    const key = `${keyPrefix}${index}`;
    if (mode === "preview") {
      if (node.type === "image") return node.alt || "Image";
      if (node.type === "link") return renderNodes(node.children, key, "preview");
      if (node.type === "math") return `$${node.source}$`;
    }
    switch (node.type) {
      case "text":
        return mode === "normal" && renderText ? renderText(node.text, key) : node.text;
      case "break":
        return <br key={key} />;
      case "code":
        return <InlineCodeNode key={key} text={node.text} insideInteractive={mode !== "normal"} />;
      case "strong":
        return <strong key={key}>{renderNodes(node.children, `${key}-`, mode, renderText)}</strong>;
      case "em":
        return <em key={key}>{renderNodes(node.children, `${key}-`, mode, renderText)}</em>;
      case "del":
        return <del key={key}>{renderNodes(node.children, `${key}-`, mode, renderText)}</del>;
      case "sup":
        return <sup key={key}>{renderNodes(node.children, `${key}-`, mode, renderText)}</sup>;
      case "sub":
        return <sub key={key}>{renderNodes(node.children, `${key}-`, mode, renderText)}</sub>;
      case "kbd":
        return <kbd key={key}>{renderNodes(node.children, `${key}-`, mode, renderText)}</kbd>;
      case "math":
        return <InlineMath key={key} source={node.source} />;
      case "image":
        return <InlineMedia key={key} source={node.src} alt={node.alt} fallback={node.fallback} />;
      case "link": {
        const children = renderNodes(node.children, `${key}-`, "nested");
        return node.htmlOnly
          ? <ExternalLink key={key} href={node.href}>{children}</ExternalLink>
          : (
            <MarkdownLinkNode
              key={key}
              rawHref={node.href}
              fallback={node.fallback}
              insideInteractive={mode !== "normal"}
            >
              {children}
            </MarkdownLinkNode>
          );
      }
    }
  });
}

function renderInline(
  text: string,
  keyPrefix = "",
  fromHtml = false,
  mode: InlineMode = "normal",
  renderText?: TextRenderer,
): ReactNode[] {
  return renderNodes(parseInline(text, fromHtml), keyPrefix, mode, renderText);
}

function withBreaks(text: string, fromHtml = false, preview = false, renderText?: TextRenderer): ReactNode[] {
  const parts = text.split("\n");
  return parts.flatMap((part, at) => {
    const nodes = renderInline(part, `l${at}-`, fromHtml, preview ? "preview" : "normal", renderText);
    return at < parts.length - 1 ? [...nodes, <br key={`br${at}`} />] : nodes;
  });
}

function Details({
  block,
  path,
  instanceId,
  renderText,
}: {
  block: Extract<Block, { type: "details" }>;
  path: string;
  instanceId: string;
  renderText?: TextRenderer;
}) {
  return (
    <Collapsible
      className="md-details"
      persistId={`details:${path}:${block.summary}`}
      defaultOpen={Boolean(block.open)}
      summaryClassName="trace-summary"
      summary={
        <>
          <ChevronRight size={14} className="chev" aria-hidden />
          <span className="trace-label">{renderInline(block.summary, "", Boolean(block.fromHtml), "nested")}</span>
        </>
      }
    >
      {block.blocks.map((child, childIndex) =>
        renderBlock(child, childIndex, `${path}-${childIndex}`, false, renderText, instanceId),
      )}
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

function Table({ block, renderText }: { block: Extract<Block, { type: "table" }>; renderText?: TextRenderer }) {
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
                  <th key={at} style={{ textAlign: align(at) }}>{renderInline(block.head[at] ?? "", "", fromHtml, "normal", renderText)}</th>
                ))}
              </tr>
            </thead>
          ) : null}
          <tbody>
            {block.rows.map((row, at) => (
              <tr key={at}>
                {Array.from({ length: columnCount }, (_, cell) => (
                  <td key={cell} style={{ textAlign: align(cell) }}>{renderInline(row[cell] ?? "", "", fromHtml, "normal", renderText)}</td>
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

function renderBlock(
  block: Block,
  key: number,
  path: string,
  preview: boolean,
  renderText: TextRenderer | undefined,
  instanceId: string,
): ReactNode {
  if (preview) {
    if (block.type === "code") return <pre key={key}><code>{block.text}</code></pre>;
    if (block.type === "math") return <p key={key}>{block.source}</p>;
    if (block.type === "details") return <p key={key}>{inlineText(block.summary, Boolean(block.fromHtml))}</p>;
    if (block.type === "table") return <pre key={key}>{tableText(block)}</pre>;
  }
  switch (block.type) {
    case "heading": {
      const Tag = `h${block.level + 1}` as "h2" | "h3" | "h4" | "h5";
      return <Tag key={key} dir="auto">{renderInline(block.text, "", Boolean(block.fromHtml), preview ? "preview" : "normal", renderText)}</Tag>;
    }
    case "paragraph":
      return <p key={key} dir="auto">{withBreaks(block.text, Boolean(block.fromHtml), preview, renderText)}</p>;
    case "code":
      return block.lang === "mermaid" ? (
        <Mermaid key={key} code={block.text} />
      ) : (
        <CodeBlock key={key} code={block.text} lang={block.lang} />
      );
    case "quote":
      return (
        <blockquote key={key} dir="auto">
          {block.blocks.map((child, childIndex) => renderBlock(child, childIndex, `${path}-${childIndex}`, preview, renderText, instanceId))}
        </blockquote>
      );
    case "math":
      return <MathBlock key={key} source={block.source} />;
    case "details":
      return <Details key={key} block={block} path={path} instanceId={instanceId} renderText={renderText} />;
    case "list": {
      const children = block.items.map((item, at) => {
        const done = block.tasks[at];
        const rendered = item.map((child, childIndex) => renderBlock(child, childIndex, `${path}-${at}-${childIndex}`, preview, renderText, instanceId));
        if (preview && done != null) return <li key={at} dir="auto" className="md-task">{done ? "☑" : "☐"} {rendered}</li>;
        if (done === null || done === undefined) return <li key={at} dir="auto">{rendered}</li>;
        const taskId = `${instanceId}-${path}-task-${at}`;
        return (
          <li key={at} dir="auto" className="md-task" id={taskId}>
            <input type="checkbox" checked={done} disabled aria-labelledby={taskId} onChange={() => undefined} />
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
      return <Table key={key} block={block} renderText={renderText} />;
    case "rule":
      return <hr key={key} />;
  }
}

function blocksEqual(a: Block, b: Block): boolean {
  if (a === b) return true;
  if (a.type !== b.type) return false;
  switch (a.type) {
    case "heading":
      return b.type === "heading" && a.level === b.level && a.text === b.text && a.fromHtml === b.fromHtml;
    case "paragraph":
      return b.type === "paragraph" && a.text === b.text && a.fromHtml === b.fromHtml;
    case "code":
      return b.type === "code" && a.lang === b.lang && a.text === b.text;
    case "math":
      return b.type === "math" && a.source === b.source;
    case "rule":
      return true;
    case "quote":
      return b.type === "quote" && blockListEqual(a.blocks, b.blocks);
    case "details":
      return (
        b.type === "details" &&
        a.summary === b.summary &&
        a.open === b.open &&
        a.fromHtml === b.fromHtml &&
        blockListEqual(a.blocks, b.blocks)
      );
    case "list":
      return (
        b.type === "list" &&
        a.ordered === b.ordered &&
        a.start === b.start &&
        a.tasks.length === b.tasks.length &&
        a.tasks.every((task, i) => task === b.tasks[i]) &&
        a.items.length === b.items.length &&
        a.items.every((item, i) => blockListEqual(item, b.items[i]!))
      );
    case "table":
      return (
        b.type === "table" &&
        a.fromHtml === b.fromHtml &&
        a.aligns.length === b.aligns.length &&
        a.aligns.every((al, i) => al === b.aligns[i]) &&
        a.head.length === b.head.length &&
        a.head.every((cell, i) => cell === b.head[i]) &&
        a.rows.length === b.rows.length &&
        a.rows.every((row, i) => {
          const other = b.rows[i]!;
          return row.length === other.length && row.every((cell, j) => cell === other[j]);
        })
      );
  }
}

function blockListEqual(a: Block[], b: Block[]): boolean {
  return a.length === b.length && a.every((block, i) => blocksEqual(block, b[i]!));
}

const MarkdownBlock = memo(
  function MarkdownBlock({
    block,
    path,
    instanceId,
    renderText,
  }: {
    block: Block;
    path: string;
    instanceId: string;
    renderText?: TextRenderer;
  }) {
    return <>{renderBlock(block, 0, path, false, renderText, instanceId)}</>;
  },
  (prev, next) =>
    prev.path === next.path &&
    prev.instanceId === next.instanceId &&
    prev.renderText === next.renderText &&
    blocksEqual(prev.block, next.block),
);

/** Cached, unverified text may describe links or media, but must never activate them. */
export function MarkdownPreview({ text }: { text: string }) {
  const blocks = useMemo(() => parseBlocks(text.split(/\r\n|\n|\r/)), [text]);
  return <div className="md">{blocks.map((block, at) => renderBlock(block, at, String(at), true, undefined, ""))}</div>;
}

const STREAM_THROTTLE_MS = 60;
const STREAM_THROTTLE_CHARS = 512;

function useThrottledStreamingText(text: string, streaming: boolean): string {
  const [throttled, setThrottled] = useState(text);
  const latestRef = useRef(text);
  latestRef.current = text;
  const active = streaming && text.length >= STREAM_THROTTLE_CHARS;
  const wasThrottledRef = useRef(active);
  const lastEmitRef = useRef(active ? Date.now() : 0);
  const timerRef = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const clear = () => { if (timerRef.current !== undefined) { clearTimeout(timerRef.current); timerRef.current = undefined; } };
  const enteringThrottled = active && !wasThrottledRef.current;

  useEffect(() => {
    if (!active) {
      clear();
      lastEmitRef.current = 0;
      if (wasThrottledRef.current) { wasThrottledRef.current = false; setThrottled(text); }
      return;
    }
    if (!wasThrottledRef.current) {
      wasThrottledRef.current = true;
      clear();
      lastEmitRef.current = Date.now();
      if (throttled !== text) setThrottled(text);
      return;
    }
    if (text === throttled) return;
    const elapsed = Date.now() - lastEmitRef.current;
    if (elapsed >= STREAM_THROTTLE_MS) {
      clear();
      lastEmitRef.current = Date.now();
      setThrottled(text);
    } else if (timerRef.current === undefined) {
      timerRef.current = setTimeout(() => {
        timerRef.current = undefined;
        lastEmitRef.current = Date.now();
        setThrottled(latestRef.current);
      }, STREAM_THROTTLE_MS - elapsed);
    }
  }, [text, active, throttled]);

  useEffect(() => clear, []);
  return active && !enteringThrottled ? throttled : text;
}

export function Markdown({ text, projectId = null, remoteImages = "render", repoId, renderText, streaming = false }: { text: string; projectId?: string | null; remoteImages?: "render" | "link"; /** The repository whose file is drawn: its relative media and links are that repository's, never the thread's folder's. */ repoId?: string; /** Optional safe transform for plain prose text nodes (skipped in code, links, and previews). */ renderText?: TextRenderer; /** True while tokens are actively appending; throttles mid-stream updates and flushes immediately once false. */ streaming?: boolean }) {
  const instanceId = useId();
  const renderedText = useThrottledStreamingText(text, streaming);
  const [parse] = useState(createBlockParser);
  const blocks = useMemo(() => parse(renderedText, streaming ? 0 : 2048), [parse, renderedText, streaming]);
  const route = useRoute();
  const source = useContext(MarkdownSourceContext);
  const threadId = source ? source.threadId : route.name === "thread" ? route.id : null;
  const cwd = useWorkspace((state) => (threadId === null ? null : (state.threads[threadId]?.cwd ?? null)));
  const thread = useMemo(
    () => (threadId === null ? null : { id: threadId, cwd, ...(repoId === undefined ? {} : { repoId }) }),
    [threadId, cwd, repoId],
  );
  return (
    <MarkdownProjectContext.Provider value={projectId}>
      <MarkdownThreadContext.Provider value={thread}>
        <RemoteImages.Provider value={remoteImages}>
          <div className="md">{blocks.map((block, at) => <MarkdownBlock key={at} block={block} path={String(at)} instanceId={instanceId} renderText={renderText} />)}</div>
        </RemoteImages.Provider>
      </MarkdownThreadContext.Provider>
    </MarkdownProjectContext.Provider>
  );
}
