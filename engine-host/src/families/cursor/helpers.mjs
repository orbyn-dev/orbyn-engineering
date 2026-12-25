// Cursor SDK 1.5.5 protocol helpers: runtime policy (mode, autoReview, Windows-safe sandbox),
// image attachment encoding, .cursor/mcp.json workspace expansion (gated to Full access),
// and Cursor skill discovery. Follows T3 Code packages/provider-cursor (MIT).

import { execFile } from "node:child_process";
import { lstat, readdir, readFile as fsReadFile, realpath, stat } from "node:fs/promises";
import { homedir } from "node:os";
import path from "node:path";
import { promisify } from "node:util";
import { createTtlCache } from "../shared.mjs";

const execFileAsync = promisify(execFile);
const GIT_ROOT_TTL_MS = 30_000;

const MAX_ATTACHMENTS = 100;
const MAX_IMAGE_BYTES = 10 * 1024 * 1024;
const IMAGE_MIME_BY_EXT = new Map([
  [".png", "image/png"],
  [".jpg", "image/jpeg"],
  [".jpeg", "image/jpeg"],
  [".gif", "image/gif"],
  [".webp", "image/webp"],
]);
const SUPPORTED_IMAGE_MIMES = new Set(["image/png", "image/jpeg", "image/gif", "image/webp"]);

const PLACEHOLDER_RE = /\$\{(?:env:([A-Za-z_][A-Za-z0-9_]*)|([^:}]+)(?::-([^}]*))?)\}/g;
const WORKSPACE_VAR_RE = /\$\{(?:workspaceFolder|workspaceFolderBasename|userHome|pathSeparator|\/)\}/;
const WORKSPACE_PATH_RE = /^\$\{(?:workspaceFolder|userHome)\}[\\/]/;
const SCRIPT_INTERPRETERS = new Set(["node", "bun", "tsx", "python", "python3"]);

const FRONTMATTER_RE = /^---\r?\n([\s\S]*?)\r?\n---(?:\r?\n|$)/;
const MAX_SKILL_DEPTH = 10;
const MAX_SKILL_BYTES = 1_000_000;
const MAX_SKILL_SCAN_ENTRIES = 10_000;
const MAX_SKILL_SCAN_STATS = 100_000;
const MAX_SKILL_SCAN_BYTES = 8_000_000;

function helperError(name, message, kind) {
  return Object.assign(new Error(message), { name, kind });
}

function isFullAccessMode(runtimeMode) {
  return runtimeMode === "full-access" || runtimeMode === "FullAccess";
}

/**
 * Computes Cursor `mode`, `autoReview`, Windows-safe `sandboxOptions.enabled`,
 * and whether untrusted project `.cursor/mcp.json` / project settings may load.
 */
export function resolveCursorAgentPolicy(options = {}, platform = process.platform) {
  const mode = options.mode === undefined ? undefined : options.mode;
  if (mode !== undefined && mode !== "agent" && mode !== "plan") {
    throw helperError("InvalidRequest", `Cursor mode must be "agent" or "plan", got "${mode}".`, "invalid_request");
  }
  const runtimeMode = options.runtimeMode;
  const fullAccess = isFullAccessMode(runtimeMode);
  const explicitAutoReview =
    typeof options.autoReview === "boolean"
      ? options.autoReview
      : typeof options.local?.autoReview === "boolean"
        ? options.local.autoReview
        : undefined;
  const autoReview =
    explicitAutoReview !== undefined
      ? explicitAutoReview
      : runtimeMode !== undefined
        ? !fullAccess
        : undefined;

  const explicitSandbox = options.local?.sandboxOptions?.enabled;
  let sandboxEnabled;
  if (typeof explicitSandbox === "boolean") {
    sandboxEnabled = explicitSandbox;
  } else if (fullAccess) {
    sandboxEnabled = false;
  } else if (platform === "win32" && autoReview !== false) {
    // Windows SDK has no filesystem sandbox; disable default unless autoReview is explicitly false.
    sandboxEnabled = false;
  } else {
    sandboxEnabled = true;
  }

  const includeProjectConfig = fullAccess && autoReview !== true && !sandboxEnabled;
  return {
    ...(mode !== undefined ? { mode } : {}),
    ...(autoReview !== undefined ? { autoReview } : {}),
    sandboxEnabled,
    includeProjectConfig,
  };
}

function sniffImageMime(buf) {
  if (!Buffer.isBuffer(buf) || buf.length < 12) return undefined;
  if (buf[0] === 0x89 && buf[1] === 0x50 && buf[2] === 0x4e && buf[3] === 0x47) return "image/png";
  if (buf[0] === 0xff && buf[1] === 0xd8 && buf[2] === 0xff) return "image/jpeg";
  if (buf[0] === 0x47 && buf[1] === 0x49 && buf[2] === 0x46 && buf[3] === 0x38) return "image/gif";
  if (buf.subarray(0, 4).toString("ascii") === "RIFF" && buf.subarray(8, 12).toString("ascii") === "WEBP") return "image/webp";
  return undefined;
}

function imageMimeFor(att) {
  const declared = typeof att.mimeType === "string" ? att.mimeType.trim().toLowerCase() : "";
  if (SUPPORTED_IMAGE_MIMES.has(declared)) return declared;
  if (typeof att.path === "string") {
    return IMAGE_MIME_BY_EXT.get(path.extname(att.path).toLowerCase());
  }
  return undefined;
}

/**
 * Converts a host `send` message into `@cursor/sdk 1.5.5` string or `SDKUserMessage` (`{ text, images }`).
 */
export async function buildCursorSendPayload(message, { readFile = fsReadFile } = {}) {
  if (typeof message === "string") {
    if (message.trim() === "") throw helperError("InvalidRequest", "send needs message text", "invalid_request");
    return message;
  }
  if (typeof message !== "object" || message === null) {
    throw helperError("InvalidRequest", "send needs message text", "invalid_request");
  }
  const baseText = typeof message.text === "string" ? message.text : "";
  const attachments = message.attachments;
  if (attachments === undefined || attachments === null) {
    if (baseText.trim() === "") throw helperError("InvalidRequest", "send needs message text", "invalid_request");
    return baseText;
  }
  if (!Array.isArray(attachments)) {
    throw helperError("InvalidAttachment", "attachments must be an array", "invalid_request");
  }
  if (attachments.length > MAX_ATTACHMENTS) {
    throw helperError("InvalidAttachment", `too many attachments (max ${MAX_ATTACHMENTS})`, "invalid_request");
  }

  const images = [];
  const fileNotes = [];
  for (const raw of attachments) {
    const att = typeof raw === "string" ? { path: raw } : raw;
    if (typeof att !== "object" || att === null) {
      throw helperError("InvalidAttachment", "each attachment must be an object or path string", "invalid_request");
    }
    if (typeof att.url === "string" && att.url.trim() !== "") {
      const trimmedUrl = att.url.trim();
      let parsedUrl;
      try {
        parsedUrl = new URL(trimmedUrl);
      } catch {
        throw helperError("InvalidAttachment", "image attachment url must be a valid http(s) URL", "invalid_request");
      }
      if (parsedUrl.protocol !== "http:" && parsedUrl.protocol !== "https:") {
        throw helperError(
          "InvalidAttachment",
          `unsupported image attachment URL scheme: ${parsedUrl.protocol}`,
          "invalid_request",
        );
      }
      images.push({
        url: trimmedUrl,
        ...(att.dimension ? { dimension: att.dimension } : {}),
      });
      continue;
    }
    if (typeof att.data === "string" && att.data !== "" && typeof att.mimeType === "string") {
      const mime = att.mimeType.trim().toLowerCase();
      if (!SUPPORTED_IMAGE_MIMES.has(mime)) {
        throw helperError("InvalidAttachment", `unsupported inline image mimeType: ${att.mimeType}`, "invalid_request");
      }
      if (Buffer.byteLength(att.data, "base64") > MAX_IMAGE_BYTES) {
        throw helperError("InvalidAttachment", "image attachment exceeds 10 MiB limit", "invalid_request");
      }
      images.push({ data: att.data, mimeType: mime, ...(att.dimension ? { dimension: att.dimension } : {}) });
      continue;
    }
    if (typeof att.path !== "string" || att.path.trim() === "") {
      throw helperError("InvalidAttachment", "attachment requires path, url, or data", "invalid_request");
    }
    const mime = imageMimeFor(att);
    const name = typeof att.name === "string" && att.name.trim() !== "" ? att.name.trim() : path.basename(att.path);
    if (mime) {
      let bytes;
      try {
        bytes = await readFile(att.path);
      } catch {
        throw helperError("InvalidAttachment", `could not read image attachment: ${name}`, "invalid_request");
      }
      const buf = Buffer.isBuffer(bytes) ? bytes : Buffer.from(bytes);
      if (buf.length > MAX_IMAGE_BYTES) {
        throw helperError("InvalidAttachment", `image attachment "${name}" exceeds 10 MiB limit`, "invalid_request");
      }
      images.push({
        data: buf.toString("base64"),
        mimeType: sniffImageMime(buf) ?? mime,
        ...(att.dimension ? { dimension: att.dimension } : {}),
      });
    } else {
      fileNotes.push(`[Attached file "${name}" is saved at: ${att.path}]`);
    }
  }

  const combinedText = fileNotes.length > 0 ? (baseText ? `${baseText}\n\n${fileNotes.join("\n")}` : fileNotes.join("\n")) : baseText;
  if (combinedText.trim() === "" && images.length === 0) {
    throw helperError("InvalidRequest", "send needs message text or attachments", "invalid_request");
  }
  return images.length === 0 ? combinedText : { text: combinedText, images };
}

/** Strips JSONC comments and trailing commas while preserving string literals. */
export function parseJsonc(text) {
  let out = "";
  let inString = false;
  let escaped = false;
  for (let i = 0; i < text.length; i++) {
    const ch = text[i];
    const next = text[i + 1];
    if (inString) {
      out += ch;
      if (escaped) escaped = false;
      else if (ch === "\\") escaped = true;
      else if (ch === '"') inString = false;
      continue;
    }
    if (ch === '"') {
      inString = true;
      out += ch;
    } else if (ch === "/" && next === "/") {
      i += 1;
      while (i + 1 < text.length && text[i + 1] !== "\n") i += 1;
    } else if (ch === "/" && next === "*") {
      i += 2;
      while (i + 1 < text.length && !(text[i] === "*" && text[i + 1] === "/")) i += 1;
      i += 1;
    } else {
      out += ch;
    }
  }
  let withoutTrailingCommas = "";
  inString = false;
  escaped = false;
  for (let i = 0; i < out.length; i++) {
    const ch = out[i];
    if (inString) {
      withoutTrailingCommas += ch;
      if (escaped) escaped = false;
      else if (ch === "\\") escaped = true;
      else if (ch === '"') inString = false;
      continue;
    }
    if (ch === '"') {
      inString = true;
      withoutTrailingCommas += ch;
    } else if (ch === ",") {
      let j = i + 1;
      while (j < out.length && /\s/.test(out[j])) j += 1;
      if (out[j] === "}" || out[j] === "]") continue;
      withoutTrailingCommas += ch;
    } else {
      withoutTrailingCommas += ch;
    }
  }
  try {
    return JSON.parse(withoutTrailingCommas);
  } catch {
    return null;
  }
}

function resolveUserHome(homeDir, env) {
  return homeDir?.trim() || env.HOME?.trim() || env.USERPROFILE?.trim() || homedir();
}

function cursorProjectSlug(projectRoot) {
  return projectRoot.replace(/[^a-zA-Z0-9]/g, "-").replace(/-+/g, "-").replace(/^-+|-+$/g, "");
}

function expandValue(value, resolve) {
  if (typeof value === "string") return resolve(value);
  if (Array.isArray(value)) return value.map((item) => expandValue(item, resolve));
  if (typeof value === "object" && value !== null) {
    return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, expandValue(v, resolve)]));
  }
  return value;
}

function needsWorkspaceExpansion(server) {
  if (typeof server !== "object" || server === null) return false;
  if ("envFile" in server || "enabledTools" in server) return false;
  const { command, cwd, args } = server;
  if ([command, cwd].some((t) => typeof t === "string" && WORKSPACE_VAR_RE.test(t))) return true;
  if (
    typeof command === "string" &&
    SCRIPT_INTERPRETERS.has(command.replace(/^.*[\\/]/, "").replace(/\.exe$/i, "")) &&
    Array.isArray(args) &&
    typeof args[0] === "string" &&
    WORKSPACE_PATH_RE.test(args[0])
  ) {
    return true;
  }
  return false;
}

/** Bounded short-TTL `git rev-parse --show-toplevel` resolver; never caches errors. */
export function createGitRootResolver({ ttlMs = GIT_ROOT_TTL_MS, maxEntries = 64, now = Date.now, execFileImpl = execFileAsync } = {}) {
  const cache = createTtlCache({ ttlMs, maxEntries, now });
  const resolveGitRoot = async (cwd) => {
    const res = await cache.get(
      cwd,
      async () => {
        try {
          const { stdout } = await execFileImpl("git", ["rev-parse", "--show-toplevel"], { cwd, timeout: 2000 });
          const trimmed = stdout.trim();
          return { root: trimmed || cwd, ok: trimmed !== "" };
        } catch {
          return { root: cwd, ok: false };
        }
      },
      { shouldCache: (entry) => entry.ok },
    );
    return res.root;
  };
  resolveGitRoot.clear = () => cache.clear();
  return resolveGitRoot;
}

const defaultGitRoot = createGitRootResolver();

/**
 * Expands `${workspaceFolder}` / `${userHome}` in `.cursor/mcp.json`.
 * Project `.cursor/mcp.json` is ONLY read when `includeProject === true` (Full access).
 */
export async function loadWorkspaceMcpServers({ cwd, env = process.env, includeProject = false, homeDir, resolveGitRoot = defaultGitRoot } = {}) {
  if (!cwd) return {};
  const projectRoot = await resolveGitRoot(cwd);
  const userHome = resolveUserHome(homeDir, env);
  const cursorDataDir = env.CURSOR_DATA_DIR?.trim() || path.join(userHome, ".cursor");

  const variables = new Map([
    ["workspaceFolder", projectRoot],
    ["workspaceFolderBasename", path.basename(projectRoot)],
    ["userHome", userHome],
    ["pathSeparator", path.sep],
    ["/", path.sep],
  ]);
  const resolve = (text) =>
    text.replace(PLACEHOLDER_RE, (match, envName, name, fallback) =>
      (envName === undefined ? (variables.get(name) ?? env[name] ?? fallback) : (env[envName] ?? "")) ?? match,
    );

  let disabled;
  const loadDisabled = async () => {
    if (disabled) return disabled;
    const file = path.join(cursorDataDir, "projects", cursorProjectSlug(projectRoot), "mcp-disabled.json");
    try {
      const parsed = JSON.parse(await fsReadFile(file, "utf8"));
      disabled = new Set(Array.isArray(parsed) ? parsed.filter((x) => typeof x === "string") : []);
    } catch {
      disabled = new Set();
    }
    return disabled;
  };

  const files = [
    ...(includeProject ? [path.join(projectRoot, ".cursor", "mcp.json")] : []),
    path.join(userHome, ".cursor", "mcp.json"),
  ];
  const seen = new Set();
  const servers = {};
  for (const file of files) {
    let rawText;
    try {
      rawText = await fsReadFile(file, "utf8");
    } catch {
      continue;
    }
    const rawJson = parseJsonc(rawText);
    if (typeof rawJson !== "object" || rawJson === null || typeof rawJson.mcpServers !== "object" || rawJson.mcpServers === null) {
      continue;
    }
    const expanded = expandValue(rawJson, resolve);
    for (const [name, server] of Object.entries(expanded.mcpServers ?? {})) {
      if (seen.has(name)) continue;
      seen.add(name);
      if (typeof server !== "object" || server === null) continue;
      if (typeof server.command === "string" && !name.startsWith("plugin-") && needsWorkspaceExpansion(rawJson.mcpServers[name])) {
        const disabledSet = await loadDisabled();
        if (disabledSet.has(name)) continue;
        servers[name] = {
          ...(server.type ? { type: server.type } : { type: "stdio" }),
          command: server.command,
          ...(Array.isArray(server.args) ? { args: server.args.filter((a) => typeof a === "string") } : {}),
          ...(typeof server.env === "object" && server.env !== null ? { env: server.env } : {}),
          cwd: typeof server.cwd === "string" ? server.cwd : projectRoot,
        };
      }
    }
  }
  return servers;
}

function parseBool(v) {
  if (typeof v === "boolean") return v;
  const s = String(v ?? "").trim().toLowerCase();
  if (["true", "yes", "on", "1"].includes(s)) return true;
  if (["false", "no", "off", "0"].includes(s)) return false;
  return undefined;
}

function stripQuotes(s) {
  const t = s.trim();
  if ((t.startsWith('"') && t.endsWith('"')) || (t.startsWith("'") && t.endsWith("'"))) return t.slice(1, -1);
  return t;
}

/** Minimal YAML frontmatter parser for SKILL.md (name, description, disable-model-invocation, user-invocable, metadata.surfaces). */
export function parseSkillFrontmatter(contents) {
  const match = FRONTMATTER_RE.exec(contents);
  if (!match) return { cliVisible: true };
  const lines = match[1].split(/\r?\n/);
  const fields = {};
  let inMetadata = false;
  let surfaces;
  for (const line of lines) {
    if (!line.trim() || line.trim().startsWith("#")) continue;
    if (/^\s+/.test(line)) {
      if (inMetadata) {
        const m = /^\s+surfaces\s*:\s*(.*)$/.exec(line);
        if (m) {
          const val = m[1].trim();
          surfaces = val.startsWith("[")
            ? val.slice(1, val.endsWith("]") ? -1 : undefined).split(",").map(stripQuotes).filter(Boolean)
            : val.split(",").map(stripQuotes).filter(Boolean);
        }
      }
      continue;
    }
    inMetadata = false;
    const idx = line.indexOf(":");
    if (idx === -1) continue;
    const key = line.slice(0, idx).trim();
    const val = line.slice(idx + 1).trim();
    if (key === "metadata" && val === "") {
      inMetadata = true;
      continue;
    }
    fields[key] = stripQuotes(val);
  }
  const cliVisible = !surfaces || surfaces.length === 0 || surfaces.some((s) => s.toLowerCase() === "cli");
  return {
    cliVisible,
    ...(fields.description ? { description: fields.description } : {}),
    ...(fields.name ? { displayName: fields.name } : {}),
    ...(parseBool(fields["disable-model-invocation"]) === true ? { userInvocationOnly: true } : {}),
    ...(parseBool(fields["user-invocable"]) === false ? { userInvocable: false } : {}),
  };
}

/** Discovers Cursor skills from project `.cursor/skills`, user `~/.cursor/skills`, and system `~/.cursor/skills-cursor`. */
export async function discoverCursorSkills({ cwd, env = process.env, homeDir } = {}) {
  const userHome = resolveUserHome(homeDir, env);
  const rootsBelow = (base, scope) => [
    { directory: path.join(base, ".cursor", "skills"), scope },
    { directory: path.join(base, ".agents", "skills"), scope },
    { directory: path.join(base, ".codex", "skills"), scope },
    { directory: path.join(base, ".claude", "skills"), scope },
  ];
  const roots = [
    ...(cwd ? rootsBelow(cwd, "project") : []),
    ...rootsBelow(userHome, "user"),
    { directory: path.join(userHome, ".cursor", "skills-cursor"), scope: "system" },
  ];

  const budget = {
    remainingEntries: MAX_SKILL_SCAN_ENTRIES,
    remainingStats: MAX_SKILL_SCAN_STATS,
    remainingBytes: MAX_SKILL_SCAN_BYTES,
    exhausted: false,
  };
  const scannedRoots = new Set();
  const skillsByName = new Map();

  for (const root of roots) {
    if (budget.exhausted) break;
    let realRoot;
    try {
      realRoot = await realpath(root.directory);
    } catch {
      continue;
    }
    if (scannedRoots.has(realRoot)) continue;
    scannedRoots.add(realRoot);
    const visited = new Set();

    const visit = async (dir, depth) => {
      if (budget.exhausted) return;
      let resolved;
      try {
        resolved = await realpath(dir);
      } catch {
        return;
      }
      if (visited.has(resolved)) return;
      visited.add(resolved);
      const insideRoot = resolved === realRoot || resolved.startsWith(`${realRoot}${path.sep}`);

      if (budget.remainingStats <= 0) {
        budget.exhausted = true;
        return;
      }
      budget.remainingStats -= 1;
      const skillPath = path.join(dir, "SKILL.md");
      let skillStat;
      try {
        skillStat = await stat(skillPath);
      } catch {
        skillStat = undefined;
      }
      if (skillStat?.isFile()) {
        let fm = { cliVisible: true };
        if (skillStat.size <= MAX_SKILL_BYTES && skillStat.size <= budget.remainingBytes) {
          try {
            const contents = await fsReadFile(skillPath, "utf8");
            budget.remainingBytes -= skillStat.size;
            fm = parseSkillFrontmatter(contents);
          } catch {
            // keep default
          }
        }
        const name = path.basename(dir).trim();
        if (fm?.cliVisible && name && !skillsByName.has(name)) {
          skillsByName.set(name, {
            name,
            path: skillPath,
            scope: root.scope,
            enabled: true,
            ...(fm.displayName && fm.displayName !== name ? { displayName: fm.displayName } : {}),
            ...(fm.description ? { description: fm.description } : {}),
            ...(fm.userInvocationOnly ? { userInvocationOnly: true } : {}),
            ...(fm.userInvocable === false ? { userInvocable: false } : {}),
          });
        }
      }

      if (!insideRoot || depth >= MAX_SKILL_DEPTH) return;
      let entries;
      try {
        entries = await readdir(dir, { withFileTypes: true });
      } catch {
        return;
      }
      entries.sort((a, b) => a.name.localeCompare(b.name));
      for (const entry of entries) {
        if (entry.name === "node_modules") continue;
        if (budget.remainingStats <= 0) {
          budget.exhausted = true;
          return;
        }
        budget.remainingStats -= 1;
        if (entry.isFile()) continue;
        const child = path.join(dir, entry.name);
        let isDir = entry.isDirectory();
        if (!isDir && entry.isSymbolicLink()) {
          try {
            isDir = (await stat(child)).isDirectory();
          } catch {
            isDir = false;
          }
        } else if (!isDir) {
          try {
            isDir = (await lstat(child)).isDirectory();
          } catch {
            isDir = false;
          }
        }
        if (!isDir) continue;
        if (budget.remainingEntries <= 0) {
          budget.exhausted = true;
          return;
        }
        budget.remainingEntries -= 1;
        await visit(child, depth + 1);
      }
    };

    await visit(realRoot, 0);
  }

  return [...skillsByName.values()].sort((a, b) => a.name.localeCompare(b.name));
}
