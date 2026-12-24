import { StreamLanguage, type StringStream } from "@codemirror/language";
import type { Extension } from "@codemirror/state";
import { languageForPath } from "../../../product/composer/composerContext";

function readQuoted(stream: StringStream, quote: string): boolean {
  let escaped = false;
  while (!stream.eol()) {
    const ch = stream.next();
    if (ch === quote && !escaped) return true;
    escaped = !escaped && ch === "\\";
  }
  return false;
}

const YAML_BOOL = /^(?:true|false|yes|no|on|off)(?=$|[\s,\]}])/i;
const YAML_NULL = /^(?:null|~)(?=$|[\s,\]}])/i;
const YAML_NUM = /^(?:0x[0-9a-f_]+|0o[0-7_]+|[-+]?(?:\d[\d_]*\.?\d*|\.\d[\d_]*)(?:e[-+]?\d+)?|\.inf|\.nan)(?=$|[\s,\]}])/i;

export const yamlLanguage = StreamLanguage.define<{ inBlockScalar: boolean; blockIndent: number }>({
  name: "yaml",
  startState: () => ({ inBlockScalar: false, blockIndent: 0 }),
  token(stream, state) {
    if (stream.sol()) {
      const indent = stream.indentation();
      if (state.inBlockScalar && !stream.eol() && indent <= state.blockIndent) {
        state.inBlockScalar = false;
      }
      if (stream.match(/^(?:---|\.\.\.)(?=$|\s)/)) return "meta";
    }
    if (state.inBlockScalar) {
      stream.skipToEnd();
      return "string";
    }
    if (stream.eatSpace()) return null;
    if (stream.peek() === "#") {
      stream.skipToEnd();
      return "comment";
    }
    if (stream.match(/^&[A-Za-z0-9_-]+/) || stream.match(/^\*[A-Za-z0-9_-]+/) || stream.match(/^![^\s,[\]{}]+/)) {
      return "meta";
    }
    const ch = stream.peek();
    if (ch === '"' || ch === "'") {
      stream.next();
      readQuoted(stream, ch);
      return "string";
    }
    if (stream.match(/^[|>][+-]?\d*(?=\s*(?:#|$))/)) {
      state.inBlockScalar = true;
      state.blockIndent = stream.indentation();
      return "operator";
    }
    if (stream.match(/^[^:\s#[\]{},?&*!|>'"%@`][^:#]*?(?=:\s|:$)/)) return "propertyName";
    if (stream.match(YAML_BOOL)) return "bool";
    if (stream.match(YAML_NULL)) return "null";
    if (stream.match(YAML_NUM)) return "number";
    if (stream.match(/^[-?:,[\]{}]/)) return "punctuation";
    if (!stream.match(/^[^\s#:,[\]{}'"]+/)) stream.next();
    return "string";
  },
});

interface TomlState {
  multiQuote: '"""' | "'''" | null;
  afterEquals: boolean;
}

const TOML_DATE = /^\d{4}-\d{2}-\d{2}(?:[T ]\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}:\d{2})?)?/;
const TOML_NUM = /^(?:0x[0-9a-f_]+|0o[0-7_]+|0b[01_]+|[-+]?(?:\d[\d_]*(?:\.\d[\d_]*)?(?:e[-+]?\d[\d_]*)?|inf|nan))(?=$|[\s,\]}#])/i;

export const tomlLanguage = StreamLanguage.define<TomlState>({
  name: "toml",
  startState: () => ({ multiQuote: null, afterEquals: false }),
  token(stream, state) {
    if (state.multiQuote) {
      while (!stream.eol()) {
        if (stream.match(state.multiQuote)) {
          state.multiQuote = null;
          return "string";
        }
        if (state.multiQuote === '"""' && stream.peek() === "\\") stream.next();
        stream.next();
      }
      return "string";
    }
    if (stream.sol()) state.afterEquals = false;
    if (stream.eatSpace()) return null;
    if (stream.peek() === "#") {
      stream.skipToEnd();
      return "comment";
    }
    if (stream.sol() && stream.match(/^\[\[[^\]]+\]\]/)) return "typeName";
    if (stream.sol() && stream.match(/^\[[^\]]+\]/)) return "typeName";
    if (stream.match('"""')) {
      state.multiQuote = '"""';
      return "string";
    }
    if (stream.match("'''")) {
      state.multiQuote = "'''";
      return "string";
    }
    const ch = stream.peek();
    if (ch === '"' || ch === "'") {
      stream.next();
      readQuoted(stream, ch);
      return state.afterEquals ? "string" : "propertyName";
    }
    if (stream.eat("=")) {
      state.afterEquals = true;
      return "operator";
    }
    if (!state.afterEquals && stream.match(/^[A-Za-z0-9_-]+(?=\s*[.=])/)) return "propertyName";
    if (stream.match(/^(?:true|false)(?=$|[\s,\]}#])/)) return "bool";
    if (stream.match(TOML_DATE)) return "number";
    if (stream.match(TOML_NUM)) return "number";
    if (stream.match(/^[.,[\]{}]/)) return "punctuation";
    if (!stream.match(/^[^\s#,=[\]{}'"]+/)) stream.next();
    return "variableName";
  },
});

const GO_KEYWORDS = new Set([
  "break", "case", "chan", "const", "continue", "default", "defer", "else", "fallthrough",
  "for", "func", "go", "goto", "if", "import", "interface", "map", "package", "range",
  "return", "select", "struct", "switch", "type", "var",
]);
const GO_TYPES = new Set([
  "any", "bool", "byte", "comparable", "complex64", "complex128", "error", "float32", "float64",
  "int", "int8", "int16", "int32", "int64", "rune", "string", "uint", "uint8", "uint16",
  "uint32", "uint64", "uintptr",
]);
const GO_BUILTINS = new Set([
  "append", "cap", "clear", "close", "complex", "copy", "delete", "imag", "len", "make",
  "max", "min", "new", "panic", "print", "println", "real", "recover",
]);
const GO_ATOMS = new Set(["true", "false", "iota", "nil"]);

export const goLanguage = StreamLanguage.define<{ inBlockComment: boolean; inRawString: boolean }>({
  name: "go",
  startState: () => ({ inBlockComment: false, inRawString: false }),
  token(stream, state) {
    if (state.inBlockComment) {
      if (stream.match(/^.*?\*\//)) state.inBlockComment = false;
      else stream.skipToEnd();
      return "comment";
    }
    if (state.inRawString) {
      if (stream.match(/^[^`]*`/)) state.inRawString = false;
      else stream.skipToEnd();
      return "string";
    }
    if (stream.eatSpace()) return null;
    if (stream.match("//")) {
      stream.skipToEnd();
      return "comment";
    }
    if (stream.match("/*")) {
      state.inBlockComment = true;
      return "comment";
    }
    const ch = stream.peek();
    if (ch === "`") {
      stream.next();
      state.inRawString = true;
      return "string";
    }
    if (ch === '"' || ch === "'") {
      stream.next();
      readQuoted(stream, ch);
      return "string";
    }
    if (stream.match(/^(?:0x[0-9a-f_]+|0o[0-7_]+|0b[01_]+|\d[\d_]*(?:\.\d[\d_]*)?(?:e[-+]?\d[\d_]*)?i?)/i)) {
      return "number";
    }
    if (stream.match(/^[A-Za-z_][A-Za-z0-9_]*/)) {
      const word = stream.current();
      if (GO_KEYWORDS.has(word)) return "keyword";
      if (GO_ATOMS.has(word)) return word === "nil" ? "null" : "bool";
      if (GO_TYPES.has(word)) return "typeName";
      if (GO_BUILTINS.has(word) || stream.peek() === "(") return "variableName.function";
      return "variableName";
    }
    if (stream.match(/^(?::=|<-|&&|\|\||==|!=|<=|>=|<<|>>|\+=|-=|\*=|\/=|%=|[+\-*/%&|^!<>=:])/)) return "operator";
    if (stream.match(/^[.,;()[\]{}]/)) return "punctuation";
    stream.next();
    return null;
  },
});

const SHELL_KEYWORDS = new Set([
  "if", "then", "else", "elif", "fi", "for", "in", "do", "done", "while", "until", "case",
  "esac", "function", "select", "time", "coproc", "local", "export", "readonly", "declare",
  "typeset", "unset", "return", "exit", "break", "continue", "shift", "source", "eval", "exec",
]);
const SHELL_BUILTINS = new Set([
  "echo", "printf", "cd", "pwd", "test", "read", "set", "trap", "alias", "unalias",
  "mkdir", "rm", "cp", "mv", "cat", "grep", "sed", "awk", "find", "chmod", "chown",
]);

export const shellLanguage = StreamLanguage.define<Record<string, never>>({
  name: "shell",
  startState: () => ({}),
  token(stream) {
    if (stream.eatSpace()) return null;
    if (stream.sol() && stream.match(/^#!.*/)) return "meta";
    if (stream.peek() === "#") {
      stream.skipToEnd();
      return "comment";
    }
    const ch = stream.peek();
    if (ch === '"' || ch === "'") {
      stream.next();
      readQuoted(stream, ch);
      return "string";
    }
    if (stream.match(/^\$\{[^}]*\}/) || stream.match(/^\$(?:[A-Za-z_][A-Za-z0-9_]*|[0-9@#?$!*-])/)) {
      return "variableName.special";
    }
    if (stream.match(/^--?[A-Za-z0-9_-]+/)) return "propertyName";
    if (stream.match(/^(?:0x[0-9a-f]+|\d+(?:\.\d+)?)(?=$|[\s;|&)])/i)) return "number";
    if (stream.match(/^[A-Za-z_][A-Za-z0-9_]*(?==)/)) return "propertyName";
    if (stream.match(/^[A-Za-z_][A-Za-z0-9_-]*/)) {
      const word = stream.current();
      if (SHELL_KEYWORDS.has(word)) return "keyword";
      if (word === "true" || word === "false") return "bool";
      if (SHELL_BUILTINS.has(word)) return "variableName.function";
      return "variableName";
    }
    if (stream.match(/^(?:&&|\|\||>>|<<|2>&1|>=|<=|==|!=|[|&;<>!=])/)) return "operator";
    if (stream.match(/^[()[\]{}]/)) return "punctuation";
    stream.next();
    return null;
  },
});

const SQL_KEYWORDS = new Set([
  "select", "from", "where", "insert", "into", "values", "update", "set", "delete", "create",
  "alter", "drop", "table", "index", "view", "trigger", "database", "schema", "if", "not",
  "exists", "primary", "key", "foreign", "references", "unique", "check", "default", "constraint",
  "join", "inner", "left", "right", "full", "outer", "cross", "on", "using", "group", "by",
  "having", "order", "asc", "desc", "limit", "offset", "union", "all", "distinct", "as", "and",
  "or", "in", "is", "like", "ilike", "between", "case", "when", "then", "else", "end", "with",
  "recursive", "returning", "begin", "commit", "rollback", "transaction", "pragma", "explain",
]);
const SQL_TYPES = new Set([
  "int", "integer", "bigint", "smallint", "tinyint", "real", "float", "double", "numeric",
  "decimal", "text", "varchar", "char", "blob", "boolean", "bool", "date", "time", "timestamp",
  "timestamptz", "json", "jsonb", "uuid", "bytea", "serial", "bigserial",
]);
const SQL_FUNCS = new Set([
  "count", "sum", "avg", "min", "max", "coalesce", "nullif", "cast", "lower", "upper",
  "length", "substr", "substring", "trim", "now", "strftime", "abs", "round", "row_number",
]);

export const sqlLanguage = StreamLanguage.define<{ inBlockComment: boolean }>({
  name: "sql",
  startState: () => ({ inBlockComment: false }),
  token(stream, state) {
    if (state.inBlockComment) {
      if (stream.match(/^.*?\*\//)) state.inBlockComment = false;
      else stream.skipToEnd();
      return "comment";
    }
    if (stream.eatSpace()) return null;
    if (stream.match("--")) {
      stream.skipToEnd();
      return "comment";
    }
    if (stream.match("/*")) {
      state.inBlockComment = true;
      return "comment";
    }
    const ch = stream.peek();
    if (ch === "'" || ch === '"') {
      stream.next();
      while (!stream.eol()) {
        if (stream.next() === ch) {
          if (stream.peek() === ch) stream.next();
          else break;
        }
      }
      return ch === "'" ? "string" : "propertyName";
    }
    if (stream.match(/^(?:0x[0-9a-f]+|\d+(?:\.\d+)?(?:e[-+]?\d+)?)/i)) return "number";
    if (stream.match(/^[?$:@][A-Za-z0-9_]+/)) return "variableName.special";
    if (stream.match(/^[A-Za-z_][A-Za-z0-9_]*/)) {
      const lower = stream.current().toLowerCase();
      if (lower === "null") return "null";
      if (lower === "true" || lower === "false") return "bool";
      if (SQL_KEYWORDS.has(lower)) return "keyword";
      if (SQL_TYPES.has(lower)) return "typeName";
      if (SQL_FUNCS.has(lower) || stream.peek() === "(") return "variableName.function";
      return "variableName";
    }
    if (stream.match(/^(?:<>|!=|<=|>=|\|\||::|[=<>+\-*/%])/)) return "operator";
    if (stream.match(/^[.,;()[\]]/)) return "punctuation";
    stream.next();
    return null;
  },
});

const C_KEYWORDS = new Set([
  "alignas", "alignof", "asm", "auto", "break", "case", "catch", "class", "co_await",
  "co_return", "co_yield", "concept", "const", "consteval", "constexpr", "constinit",
  "continue", "decltype", "default", "delete", "do", "else", "enum", "explicit", "export",
  "extern", "final", "for", "friend", "goto", "if", "inline", "mutable", "namespace", "new",
  "noexcept", "operator", "override", "private", "protected", "public", "register", "requires",
  "restrict", "return", "sizeof", "static", "static_assert", "static_cast", "dynamic_cast",
  "reinterpret_cast", "const_cast", "struct", "switch", "template", "this", "thread_local",
  "throw", "try", "typedef", "typeid", "typename", "union", "using", "virtual", "volatile", "while",
]);
const C_TYPES = new Set([
  "bool", "char", "char8_t", "char16_t", "char32_t", "double", "float", "int", "long", "short",
  "signed", "unsigned", "void", "wchar_t", "size_t", "ssize_t", "ptrdiff_t", "intptr_t", "uintptr_t",
  "int8_t", "int16_t", "int32_t", "int64_t", "uint8_t", "uint16_t", "uint32_t", "uint64_t",
  "string", "vector", "map", "unordered_map", "optional", "unique_ptr", "shared_ptr", "std",
]);
const C_ATOMS = new Set(["true", "false", "nullptr", "NULL"]);

export const cLikeLanguage = StreamLanguage.define<{ inBlockComment: boolean }>({
  name: "cpp",
  startState: () => ({ inBlockComment: false }),
  token(stream, state) {
    if (state.inBlockComment) {
      if (stream.match(/^.*?\*\//)) state.inBlockComment = false;
      else stream.skipToEnd();
      return "comment";
    }
    if (stream.eatSpace()) return null;
    if (stream.sol() && stream.match(/^#\s*[A-Za-z_]+/)) return "meta";
    if (stream.match("//")) {
      stream.skipToEnd();
      return "comment";
    }
    if (stream.match("/*")) {
      state.inBlockComment = true;
      return "comment";
    }
    const ch = stream.peek();
    if (ch === '"' || ch === "'") {
      stream.next();
      readQuoted(stream, ch);
      return "string";
    }
    if (stream.match(/^(?:0x[0-9a-f']+|0b[01']+|\d[\d']*(?:\.\d[\d']*)?(?:e[-+]?\d[\d']*)?[uUlLfF]*)/i)) {
      return "number";
    }
    if (stream.match(/^[A-Za-z_][A-Za-z0-9_]*/)) {
      const word = stream.current();
      if (C_KEYWORDS.has(word)) return "keyword";
      if (C_ATOMS.has(word)) return word === "nullptr" || word === "NULL" ? "null" : "bool";
      if (C_TYPES.has(word)) return "typeName";
      if (stream.peek() === "(") return "variableName.function";
      return "variableName";
    }
    if (stream.match(/^(?:->|::|&&|\|\||==|!=|<=|>=|<<|>>|\+\+|--|\+=|-=|\*=|\/=|[+\-*/%&|^~!<>=?:])/)) {
      return "operator";
    }
    if (stream.match(/^[.,;()[\]{}]/)) return "punctuation";
    stream.next();
    return null;
  },
});

const DISPLAY_LABELS: Record<string, string> = {
  ts: "TypeScript",
  tsx: "TSX",
  mts: "TypeScript",
  cts: "TypeScript",
  js: "JavaScript",
  jsx: "JSX",
  mjs: "JavaScript",
  cjs: "JavaScript",
  rs: "Rust",
  py: "Python",
  css: "CSS",
  html: "HTML",
  htm: "HTML",
  md: "Markdown",
  markdown: "Markdown",
  json: "JSON",
  yaml: "YAML",
  yml: "YAML",
  toml: "TOML",
  go: "Go",
  sh: "Shell",
  bash: "Bash",
  zsh: "Zsh",
  sql: "SQL",
  c: "C",
  h: "C/C++",
  cpp: "C++",
  hpp: "C++",
  cc: "C++",
  cxx: "C++",
  xml: "XML",
  svg: "SVG",
  plist: "XML",
};

export function extensionOfPath(path: string): string {
  const name = path.split(/[\\/]/).at(-1) ?? path;
  const dot = name.lastIndexOf(".");
  return dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
}

export function languageLabelForPath(path: string): string {
  const ext = extensionOfPath(path);
  if (ext && DISPLAY_LABELS[ext]) return DISPLAY_LABELS[ext];
  const fallback = languageForPath(path);
  return fallback ?? "Text";
}

export async function loadSyntaxExtension(path: string): Promise<Extension> {
  const ext = extensionOfPath(path);
  switch (ext) {
    case "ts":
    case "tsx":
    case "mts":
    case "cts":
    case "js":
    case "jsx":
    case "mjs":
    case "cjs":
      return (await import("@codemirror/lang-javascript")).javascript({
        typescript: ext.startsWith("t") || ext === "mts" || ext === "cts",
        jsx: ext.endsWith("x"),
      });
    case "rs":
      return (await import("@codemirror/lang-rust")).rust();
    case "css":
      return (await import("@codemirror/lang-css")).css();
    case "html":
    case "htm":
    case "xml":
    case "svg":
    case "plist":
      return (await import("@codemirror/lang-html")).html();
    case "md":
    case "markdown":
      return (await import("@codemirror/lang-markdown")).markdown();
    case "json":
      return (await import("@codemirror/lang-json")).json();
    case "py":
      return (await import("@codemirror/lang-python")).python();
    case "yaml":
    case "yml":
      return yamlLanguage;
    case "toml":
      return tomlLanguage;
    case "go":
      return goLanguage;
    case "sh":
    case "bash":
    case "zsh":
      return shellLanguage;
    case "sql":
      return sqlLanguage;
    case "c":
    case "h":
    case "cpp":
    case "hpp":
    case "cc":
    case "cxx":
      return cLikeLanguage;
    default:
      return [];
  }
}
