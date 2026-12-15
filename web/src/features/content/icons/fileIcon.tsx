import {
  File,
  FileCode,
  FileCode2,
  FileImage,
  FileJson,
  FileText,
  FileType,
  type LucideIcon,
} from "lucide-react";

export type FileIconKind =
  | "markdown"
  | "rust"
  | "script"
  | "style"
  | "json"
  | "image"
  | "code"
  | "text"
  | "file";

const IMAGE_EXTS = new Set(["png", "jpg", "jpeg", "gif", "webp", "ico", "bmp", "svg", "avif", "tiff"]);
const MARKDOWN_EXTS = new Set(["md", "mdx", "markdown"]);
const SCRIPT_EXTS = new Set(["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"]);
const STYLE_EXTS = new Set(["css", "scss", "sass", "less"]);
const JSON_EXTS = new Set(["json", "jsonc", "json5", "toml", "yaml", "yml"]);
const CODE_EXTS = new Set([
  "py", "pyi", "go", "java", "kt", "kts", "swift",
  "c", "h", "cc", "cpp", "cxx", "hpp", "cs",
  "rb", "php", "sh", "bash", "zsh", "fish", "ps1", "bat", "cmd",
  "lua", "zig", "ex", "exs", "erl", "hs", "ml", "mli", "scala", "dart", "r", "jl", "clj",
  "tf", "hcl", "nix", "cmake", "mk", "gradle", "groovy",
  "html", "htm", "xml", "vue", "svelte", "astro", "wasm",
  "sql", "graphql", "gql", "proto", "prisma", "ipynb", "mmd", "mermaid",
]);
const CODE_NAMES = new Set([
  "Dockerfile", "Makefile", "Procfile", "Justfile", "Gemfile", "Rakefile", "Brewfile", "Vagrantfile",
  ".gitignore", ".gitattributes", ".editorconfig", ".npmrc", ".nvmrc", ".prettierrc", ".eslintrc",
]);
const TEXT_EXTS = new Set(["txt", "csv", "tsv", "log", "pdf", "rst", "adoc", "ini", "env", "conf", "cfg", "plist", "lock"]);
const TEXT_NAMES = new Set(["LICENSE", "CHANGELOG", ".env.example", ".env.local"]);

const ICONS: Record<FileIconKind, LucideIcon> = {
  markdown: FileText,
  rust: FileCode2,
  script: FileCode,
  style: FileType,
  json: FileJson,
  image: FileImage,
  code: FileCode,
  text: FileText,
  file: File,
};

function basenameOf(path: string): string {
  const clean = path.split(/[?#]/)[0] ?? path;
  return clean.split(/[\\/]/).filter(Boolean).at(-1) ?? clean;
}

function extensionOf(basename: string): string {
  const dot = basename.lastIndexOf(".");
  return dot > 0 ? basename.slice(dot + 1).toLowerCase() : "";
}

/** Semantic file kind from path and optional MIME type. */
export function fileIconKind(path: string, mime?: string): FileIconKind {
  const normalizedMime = mime?.split(";")[0]?.trim().toLowerCase() ?? "";
  const basename = basenameOf(path);
  const ext = extensionOf(basename);

  if (normalizedMime.startsWith("image/") || IMAGE_EXTS.has(ext)) return "image";
  if (normalizedMime === "text/markdown" || normalizedMime === "text/x-markdown" || MARKDOWN_EXTS.has(ext)) return "markdown";
  if (ext === "rs") return "rust";
  if (
    normalizedMime === "application/javascript" ||
    normalizedMime === "text/javascript" ||
    normalizedMime === "application/typescript" ||
    normalizedMime === "text/typescript" ||
    SCRIPT_EXTS.has(ext)
  ) {
    return "script";
  }
  if (normalizedMime === "text/css" || STYLE_EXTS.has(ext)) return "style";
  if (
    normalizedMime === "application/json" ||
    normalizedMime === "application/yaml" ||
    normalizedMime === "application/x-yaml" ||
    normalizedMime === "text/yaml" ||
    normalizedMime === "application/toml" ||
    normalizedMime === "text/toml" ||
    normalizedMime.endsWith("+json") ||
    JSON_EXTS.has(ext)
  ) {
    return "json";
  }
  if (
    CODE_NAMES.has(basename) ||
    CODE_EXTS.has(ext) ||
    normalizedMime === "text/html" ||
    normalizedMime === "application/xml" ||
    normalizedMime === "application/sql" ||
    normalizedMime === "application/x-sh" ||
    normalizedMime.endsWith("+xml")
  ) {
    return "code";
  }
  if (
    TEXT_NAMES.has(basename) ||
    TEXT_EXTS.has(ext) ||
    normalizedMime.startsWith("text/") ||
    normalizedMime === "application/pdf"
  ) {
    return "text";
  }
  return "file";
}

/** Lucide icon component matching the file's semantic kind. */
export function fileIconComponent(path: string, mime?: string): LucideIcon {
  return ICONS[fileIconKind(path, mime)];
}

/** Decorative file-type icon tagged with `data-file-kind` for CSS tinting. */
export function FileTypeIcon({
  path,
  mime,
  size = 13,
  className,
}: {
  path: string;
  mime?: string;
  size?: number;
  className?: string;
}) {
  const kind = fileIconKind(path, mime);
  const Icon = ICONS[kind];
  return <Icon size={size} className={className} data-file-kind={kind} aria-hidden />;
}
