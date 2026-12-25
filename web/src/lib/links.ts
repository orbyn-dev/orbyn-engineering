export interface FileLinkTarget {
  path: string;
  line: number | null;
}

// eslint-disable-next-line no-control-regex
const CONTROL_CHARS = /[\u0000-\u001f\u007f-\u009f]/;
// eslint-disable-next-line no-control-regex
const WHITESPACE_OR_CONTROL = /[\u0000-\u001f\s\u007f-\u009f]/;
const SCHEME = /^[a-z][a-z0-9+.-]*:/i;
const WIN_DRIVE = /^[A-Za-z]:[\\/]/;
const EXPR_PUNCT = /[()[\]{}<>*?"'`;=&|$!%]/;
const FILE_URL_EXPR_PUNCT = /[()[\]{}<>*?"'`;=&|$!]/;

const INLINE_EXTENSIONLESS_FILES = new Set([
  "Dockerfile",
  "Makefile",
  "Procfile",
  "Justfile",
  "Gemfile",
  "Rakefile",
  "Brewfile",
  "Vagrantfile",
  "LICENSE",
  "CHANGELOG",
  ".gitignore",
  ".gitattributes",
  ".editorconfig",
  ".npmrc",
  ".nvmrc",
  ".prettierrc",
  ".eslintrc",
  ".env.example",
  ".env.local",
]);

const INLINE_FILE_EXTENSIONS = new Set([
  "md", "mdx", "markdown", "txt", "rst", "adoc", "pdf",
  "rs", "ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs",
  "html", "htm", "css", "scss", "sass", "less", "svg", "vue", "svelte", "astro", "wasm",
  "json", "jsonc", "json5", "toml", "yaml", "yml", "xml", "ini", "env",
  "csv", "tsv", "sql", "graphql", "gql", "proto", "prisma", "lock", "ipynb", "plist", "conf", "cfg",
  "py", "pyi", "go", "java", "kt", "kts", "swift",
  "c", "h", "cc", "cpp", "cxx", "hpp", "cs",
  "rb", "php", "sh", "bash", "zsh", "fish", "ps1", "bat", "cmd",
  "lua", "zig", "ex", "exs", "erl", "hs", "ml", "mli", "scala", "dart", "r", "jl", "clj",
  "tf", "hcl", "nix", "cmake", "mk", "gradle", "groovy",
  "png", "jpg", "jpeg", "gif", "webp", "ico", "bmp",
  "mp4", "webm", "mov", "mp3", "wav", "ogg",
  "zip", "tar", "gz",
]);

const SINGLE_LETTER_EXTS = new Set(["c", "h", "r"]);

function parseLineSuffix(input: string, stripExtraHash: boolean): { base: string; line: number | null } | null {
  const hashMatch = /#L(\d+)(?:C\d+)?(?:-L?(\d+)(?:C\d+)?)?$/.exec(input);
  const beforeHash = hashMatch ? input.slice(0, hashMatch.index) : input;
  if (!stripExtraHash && beforeHash.includes("#")) return null;
  const withoutHash = stripExtraHash ? beforeHash.replace(/#.*$/, "") : beforeHash;
  const colonMatch = /:(\d+)(?:(?::\d+)|(?:-(\d+)))?$/.exec(withoutHash);
  const base = colonMatch ? withoutHash.slice(0, colonMatch.index) : withoutHash;
  const rawLine = hashMatch?.[1] ?? colonMatch?.[1];
  const rawEnd = hashMatch?.[2] ?? colonMatch?.[2];
  let line: number | null = null;
  if (rawLine !== undefined) {
    const n = Number(rawLine);
    if (!Number.isSafeInteger(n) || n < 1) return null;
    if (rawEnd !== undefined) {
      const end = Number(rawEnd);
      if (!Number.isSafeInteger(end) || end < n) return null;
    }
    line = n;
  }
  return { base, line };
}

function normalizeAbsPath(rawPath: string): string | null {
  const slashed = rawPath.replace(/\\/g, "/").replace(/^\/([A-Za-z]:\/)/, "$1");
  if (slashed.startsWith("//")) return null;
  const winDrive = /^([A-Za-z]:)\//.exec(slashed);
  const isPosixAbs = !winDrive && slashed.startsWith("/");
  if (!winDrive && !isPosixAbs) return null;
  const prefix = winDrive ? `${winDrive[1]}/` : "/";
  const out: string[] = [];
  for (const seg of slashed.slice(prefix.length).split("/")) {
    if (seg === "" || seg === ".") continue;
    if (seg === "..") return null;
    out.push(seg);
  }
  return `${prefix}${out.join("/")}`;
}

function relativizeInsideCwd(rawAbsPath: string, cwd: string | null | undefined): string | null {
  const trimmedCwd = cwd?.trim();
  if (!trimmedCwd) return null;
  const normCwd = normalizeAbsPath(trimmedCwd);
  const normTarget = normalizeAbsPath(rawAbsPath);
  if (!normCwd || !normTarget) return null;
  const cwdIsWin = /^[A-Za-z]:\//.test(normCwd);
  const targetIsWin = /^[A-Za-z]:\//.test(normTarget);
  if (cwdIsWin !== targetIsWin) return null;
  const rootPrefix = normCwd.endsWith("/") ? normCwd : `${normCwd}/`;
  const matches = cwdIsWin
    ? normTarget.toLowerCase().startsWith(rootPrefix.toLowerCase())
    : normTarget.startsWith(rootPrefix);
  if (!matches || normTarget.length <= rootPrefix.length) return null;
  const relPath = normTarget.slice(rootPrefix.length);
  if (!relPath || relPath.endsWith("/")) return null;
  return relPath;
}

/** `orbyn://thread/<id>` opens a thread here. */
export const threadLinkId = (href: string): string | null =>
  /^orbyn:\/\/thread\/([\w-]+)$/.exec(href.trim())?.[1] ?? null;

/** A path relative to the checkout, a workspace-confined `file://` URL, or a bare absolute path, with an optional line. */
export function fileLinkTarget(raw: string, cwd?: string | null): FileLinkTarget | null {
  const trimmed = raw.trim();
  if (!trimmed || trimmed.startsWith("#") || CONTROL_CHARS.test(trimmed)) return null;

  if (/^file:\/\//i.test(trimmed)) {
    if (WHITESPACE_OR_CONTROL.test(trimmed)) return null;
    let rest = trimmed.replace(/^file:\/\//i, "");
    if (/^localhost\//i.test(rest)) rest = rest.slice("localhost".length);
    else if (!rest.startsWith("/")) return null;
    const parsed = parseLineSuffix(rest, true);
    if (!parsed) return null;
    let decoded: string;
    try {
      decoded = decodeURIComponent(parsed.base);
    } catch {
      return null;
    }
    if (CONTROL_CHARS.test(decoded)) return null;
    const slashed = decoded.replace(/\\/g, "/");
    if (slashed.endsWith("/")) return null;
    const relPath = relativizeInsideCwd(slashed, cwd);
    return relPath ? { path: relPath, line: parsed.line } : null;
  }

  const parsed = parseLineSuffix(trimmed, true);
  if (!parsed) return null;
  if (SCHEME.test(parsed.base) && !WIN_DRIVE.test(parsed.base)) return null;

  let path: string;
  try {
    path = decodeURI(parsed.base);
  } catch {
    path = parsed.base;
  }
  if (CONTROL_CHARS.test(path)) return null;
  if (path.split(/[\\/]/).some((seg) => seg === "..")) return null;

  const isAbsolute = path.startsWith("/") || WIN_DRIVE.test(path) || path.startsWith("\\\\");
  if (!isAbsolute) {
    path = path.replace(/^(?:\.\/)+/, "");
  } else if (cwd?.trim()) {
    const rel = relativizeInsideCwd(path, cwd);
    if (rel) path = rel;
  }

  if (!path || path === "." || path.endsWith("/") || !/[/.]/.test(path)) return null;
  return { path, line: parsed.line };
}

/** Strict file path or workspace-confined `file://` URL inside inline code spans. */
export function inlineCodeFileTarget(raw: string, cwd?: string | null): FileLinkTarget | null {
  const trimmed = raw.trim();
  if (!trimmed || WHITESPACE_OR_CONTROL.test(trimmed)) return null;
  if (trimmed.startsWith("-") || trimmed.startsWith("@")) return null;

  if (/^file:\/\//i.test(trimmed)) {
    if (FILE_URL_EXPR_PUNCT.test(trimmed)) return null;
    return fileLinkTarget(trimmed, cwd);
  }

  if (EXPR_PUNCT.test(trimmed)) return null;

  const parsed = parseLineSuffix(trimmed, false);
  if (!parsed) return null;
  if (SCHEME.test(parsed.base) && !WIN_DRIVE.test(parsed.base)) return null;

  let path = parsed.base.replace(/\\/g, "/");
  if (!path || path.endsWith("/")) return null;
  if (path.split("/").some((seg) => seg === "..")) return null;

  const isAbsolute = path.startsWith("/") || /^[A-Za-z]:\//.test(path);
  if (isAbsolute) {
    const rel = relativizeInsideCwd(path, cwd);
    if (!rel) return null;
    path = rel;
  } else {
    path = path.replace(/^(?:\.\/)+/, "");
    if (!path || path === ".") return null;
  }

  const basename = path.split("/").at(-1) ?? "";
  if (!basename) return null;
  if (!INLINE_EXTENSIONLESS_FILES.has(basename)) {
    if (basename.startsWith(".")) return null;
    const lastDot = basename.lastIndexOf(".");
    if (lastDot <= 0) return null;
    const stem = basename.slice(0, lastDot);
    const ext = basename.slice(lastDot + 1).toLowerCase();
    if (!/[A-Za-z0-9_]/.test(stem) || !INLINE_FILE_EXTENSIONS.has(ext)) return null;
    if (SINGLE_LETTER_EXTS.has(ext) && !path.includes("/") && parsed.line === null) return null;
  }

  return { path, line: parsed.line };
}

export function safeHref(raw: string): string | null {
  const href = raw.trim();
  // Control characters and whitespace can hide a scheme from a naive check.
  // eslint-disable-next-line no-control-regex
  if (/[\u0000-\u001f\s]/.test(href)) return null;
  try {
    const url = new URL(href);
    return url.protocol === "http:" || url.protocol === "https:" || url.protocol === "mailto:"
      ? url.href
      : null;
  } catch {
    return null;
  }
}
