import { Copy, Download } from "lucide-react";
import { useEffect, useState } from "react";
import { attachmentBlob } from "../../../../api/client";
import { saveBlob } from "../../../../lib/download";
import { formatBytes } from "../../../../lib/format";
import { useAsync } from "../../../../lib/useAsync";
import { useUi } from "../../../../product/state/ui";
import { Empty, ErrorState, Loading } from "../../../../product/ui/states";
import { Segmented } from "../../../../ui/Segmented";
import { Button, IconButton } from "../../../../ui/controls";
import { EditorSurface } from "../../editor/EditorSurface";
import { FilePreview, previewKind, type PreviewKind } from "../../../../product/filePreview";
import { Markdown, Mermaid } from "../../../content";
import { IsolatedHtml } from "../OutsideFileViewer";

const MAX_PREVIEW_BYTES = 2 * 1024 * 1024;

const RASTER_IMAGE_EXTS = new Set(["png", "jpg", "jpeg", "gif", "webp", "ico", "bmp", "avif"]);

const TEXT_NAMES = new Set([
  "Dockerfile", "Makefile", "Procfile", "Justfile", "Gemfile", "Rakefile", "Brewfile", "Vagrantfile",
  "LICENSE", "CHANGELOG", ".gitignore", ".gitattributes", ".editorconfig", ".npmrc", ".nvmrc",
  ".prettierrc", ".eslintrc", ".env.example", ".env.local",
]);

const TEXT_EXTS = new Set([
  "md", "mdx", "markdown", "txt", "rst", "adoc", "log",
  "rs", "ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs",
  "html", "htm", "css", "scss", "sass", "less", "svg", "vue", "svelte", "astro",
  "json", "jsonc", "json5", "toml", "yaml", "yml", "xml", "ini", "env",
  "csv", "tsv", "sql", "graphql", "gql", "proto", "prisma", "lock", "ipynb", "plist", "conf", "cfg",
  "py", "pyi", "go", "java", "kt", "kts", "swift",
  "c", "h", "cc", "cpp", "cxx", "hpp", "cs",
  "rb", "php", "sh", "bash", "zsh", "fish", "ps1", "bat", "cmd",
  "lua", "zig", "ex", "exs", "erl", "hs", "ml", "mli", "scala", "dart", "r", "jl", "clj",
  "tf", "hcl", "nix", "cmake", "mk", "gradle", "groovy", "mmd", "mermaid",
]);

type LoadedAttachment =
  | { blob: Blob; kind: "image" }
  | { blob: Blob; kind: "text"; text: string }
  | { blob: Blob; kind: "too_large" }
  | { blob: Blob; kind: "binary" };

function normalizeMime(value: string): string {
  return value.split(";")[0]?.trim().toLowerCase() ?? "";
}

function isTextualMime(mime: string): boolean {
  if (!mime) return false;
  if (mime === "image/svg+xml") return false;
  return (
    mime.startsWith("text/") ||
    /^application\/(json|ld\+json|xml|yaml|x-yaml|toml|sql|javascript|ecmascript|typescript|x-sh|x-shellscript|markdown|graphql)$/.test(mime) ||
    mime.endsWith("+json") ||
    mime.endsWith("+xml")
  );
}

function splitName(name: string): { basename: string; ext: string } {
  const basename = name.split(/[\\/]/).filter(Boolean).at(-1) ?? name;
  const dot = basename.lastIndexOf(".");
  return { basename, ext: dot > 0 ? basename.slice(dot + 1).toLowerCase() : "" };
}

async function classifyBlob(blob: Blob, name: string, declaredMime: string): Promise<LoadedAttachment> {
  const primary = normalizeMime(declaredMime);
  const fromBlob = normalizeMime(blob.type);
  const mime = primary && primary !== "application/octet-stream" ? primary : fromBlob || primary;
  const { basename, ext } = splitName(name);

  if (mime.startsWith("image/") || (!isTextualMime(mime) && RASTER_IMAGE_EXTS.has(ext))) {
    return { blob, kind: "image" };
  }

  const textual = isTextualMime(mime) || TEXT_NAMES.has(basename) || TEXT_EXTS.has(ext);
  if (!textual) return { blob, kind: "binary" };
  if (blob.size > MAX_PREVIEW_BYTES) return { blob, kind: "too_large" };

  const text = await blob.text();
  if (text.includes("\u0000")) return { blob, kind: "binary" };
  return { blob, kind: "text", text };
}

/** Displays a sent message attachment inside the right-side file viewer panel. */
export function AttachmentViewer({
  attachmentId,
  name,
  mime,
}: {
  attachmentId: string;
  name: string;
  mime: string;
}) {
  const readKey = JSON.stringify([attachmentId, name, mime]);
  const read = useAsync(`attachment:${readKey}`, async (signal) => {
    const blob = await attachmentBlob(attachmentId, signal);
    return { readKey, result: await classifyBlob(blob, name, mime) };
  });
  const data = read.status === "ready" && read.data?.readKey === readKey ? read.data.result : null;
  const imageBlob = data?.kind === "image" ? data.blob : null;
  const [imageUrl, setImageUrl] = useState<string | null>(null);
  useEffect(() => {
    if (!imageBlob) {
      setImageUrl(null);
      return;
    }
    const url = URL.createObjectURL(imageBlob);
    setImageUrl(url);
    return () => URL.revokeObjectURL(url);
  }, [imageBlob]);

  const normMime = normalizeMime(mime);
  const preview: PreviewKind | null =
    previewKind(name) ??
    (normMime === "text/markdown" || normMime === "text/x-markdown"
      ? "markdown"
      : normMime === "text/html"
        ? "html"
        : null);
  const [mode, setMode] = useState<"preview" | "source">("preview");
  useEffect(() => {
    setMode("preview");
  }, [readKey]);
  const pushToast = useUi((state) => state.pushToast);

  const copyContents = async (text: string) => {
    const clipboard = navigator.clipboard;
    if (!clipboard) {
      pushToast("Couldn't copy. The clipboard is unavailable.");
      return;
    }
    try {
      await clipboard.writeText(text);
      pushToast("Contents copied");
    } catch (failure) {
      const reason = failure instanceof Error && failure.message ? failure.message : "The clipboard is unavailable.";
      pushToast(`Couldn't copy. ${reason}`);
    }
  };

  return (
    <div
      className="files-viewer"
      data-read-only="true"
      data-editor={(data?.kind === "text" && (preview === null || mode === "source")) || undefined}
    >
      <div className="panel-bar">
        <code title={name}>{name}</code>
        {data ? <span className="zip-size">{formatBytes(data.blob.size)}</span> : null}
        {data?.kind === "text" && preview !== null ? (
          <Segmented<"preview" | "source">
            label="View"
            value={mode}
            onChange={setMode}
            options={[
              { value: "preview", label: "Preview" },
              { value: "source", label: "Source" },
            ]}
          />
        ) : null}
        {data?.kind === "text" ? (
          <IconButton label="Copy contents" onClick={() => void copyContents(data.text)}>
            <Copy size={14} aria-hidden />
          </IconButton>
        ) : null}
        {data ? (
          <IconButton label="Download" onClick={() => saveBlob(name, data.blob)}>
            <Download size={14} aria-hidden />
          </IconButton>
        ) : null}
      </div>
      {read.status === "error" ? (
        <ErrorState compact title="Couldn't read this attachment" failure={read.error} onRetry={read.reload} />
      ) : !data ? (
        <Loading label="Loading attachment" rows={6} />
      ) : data.kind === "image" ? (
        imageUrl ? (
          <div className="file-media">
            <img src={imageUrl} alt={name} style={{ aspectRatio: "auto" }} />
          </div>
        ) : null
      ) : data.kind === "too_large" || data.kind === "binary" ? (
        <Empty
          title={
            data.kind === "too_large"
              ? `This attachment is too large to show here (${formatBytes(data.blob.size)}).`
              : `This attachment isn't text (${formatBytes(data.blob.size)}).`
          }
        >
          <Button small onClick={() => saveBlob(name, data.blob)}>
            Download
          </Button>
        </Empty>
      ) : preview !== null && mode === "preview" ? (
        preview === "html" ? (
          <IsolatedHtml text={data.text} />
        ) : (
          <FilePreview
            kind={preview}
            text={data.text}
            renderMarkdown={(md) => <Markdown text={md} />}
            renderMermaid={(code) => <Mermaid code={code} />}
          />
        )
      ) : (
        <EditorSurface path={name} text={data.text} standing="read-only" />
      )}
    </div>
  );
}
