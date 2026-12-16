// Symlink-safe path containment, tool call changed-path extraction, permission/execute
// disposition, and session/turn execution grants for ACP client capabilities.

import fs from "node:fs";
import path from "node:path";

const MAX_ACP_CHANGED_PATHS = 256;

export const ACP_RAW_INPUT_PATH_KEYS = Object.freeze(["path", "filePath", "file_path"]);

export function unknownRecord(value) {
  return typeof value === "object" && value !== null && !Array.isArray(value) ? value : undefined;
}

export function resolveAcpPermissionPath(targetPath, cwd) {
  if (typeof targetPath !== "string" || targetPath.trim().length === 0) return undefined;
  if (path.isAbsolute(targetPath)) return targetPath;
  if (typeof cwd !== "string" || cwd.trim().length === 0) return undefined;
  return `${cwd}${cwd.endsWith(path.sep) ? "" : path.sep}${targetPath}`;
}

export function acpPathIsWithinRoot(targetPath, root) {
  const relative = path.relative(root, targetPath);
  return (
    relative === "" ||
    (relative !== ".." && !relative.startsWith(`..${path.sep}`) && !path.isAbsolute(relative))
  );
}

/**
 * Canonicalize existing ancestors for symlink-aware containment checks of existing or new paths.
 * Fails closed (`undefined`) on any non-ENOENT error or broken symlink (`lstatSync` succeeds when
 * `realpathSync.native` threw ENOENT).
 */
export function acpCanonicalPathForContainment(targetPath) {
  if (typeof targetPath !== "string" || targetPath.length === 0) return undefined;
  let candidate = targetPath;
  const missingSuffix = [];

  while (true) {
    try {
      return path.resolve(fs.realpathSync.native(candidate), ...missingSuffix);
    } catch (cause) {
      if (cause?.code !== "ENOENT") return undefined;
    }

    try {
      fs.lstatSync(candidate);
      return undefined;
    } catch (cause) {
      if (cause?.code !== "ENOENT") return undefined;
    }

    const parent = path.dirname(candidate);
    if (parent === candidate) return undefined;
    missingSuffix.unshift(path.basename(candidate));
    candidate = parent;
  }
}

/**
 * Validate a path string before resolving it relative to cwd. Rejects non-strings, blank strings,
 * NUL bytes, leading `~`, URL schemes / drive prefixes, and backslashes on POSIX hosts.
 */
export function acpCheckablePath(value) {
  if (typeof value !== "string" || value.trim().length === 0 || value.includes("\0")) {
    return undefined;
  }
  if (path.isAbsolute(value)) return value;
  if (value.startsWith("~") || /^[A-Za-z][A-Za-z0-9+.-]*:/.test(value)) return undefined;
  if (path.sep === "/" && value.includes("\\")) return undefined;
  return value;
}

export function mergeAcpChangedPaths(left, right) {
  if (left === "unknown" || right === "unknown") return "unknown";
  if (left === undefined || left.length === 0) return right ?? [];
  if (right === undefined || right.length === 0) return left;
  const merged = [...new Set([...left, ...right])];
  return merged.length > MAX_ACP_CHANGED_PATHS ? "unknown" : merged;
}

export function acpChangedPathsOfToolCall(toolCall) {
  const call = unknownRecord(toolCall);
  if (call === undefined) return "unknown";
  const paths = new Set();
  let complete = true;
  const requirePath = (value) => {
    const checkable = acpCheckablePath(value);
    if (checkable === undefined) complete = false;
    else paths.add(checkable);
  };

  const { locations, content, rawInput } = call;
  if (Array.isArray(locations)) {
    for (const location of locations) requirePath(unknownRecord(location)?.path);
  } else if (locations !== undefined && locations !== null) {
    complete = false;
  }

  if (Array.isArray(content)) {
    for (const value of content) {
      const entry = unknownRecord(value);
      if (entry?.type === "content" || entry?.type === "terminal") continue;
      if (entry?.type !== "diff") {
        complete = false;
        continue;
      }
      if (entry.changes === undefined || entry.changes === null) {
        requirePath(entry.path);
        continue;
      }
      if (!Array.isArray(entry.changes)) {
        complete = false;
        continue;
      }
      if (entry.path !== undefined && entry.path !== null) requirePath(entry.path);
      for (const rawChange of entry.changes) {
        const change = unknownRecord(rawChange);
        switch (change?.operation) {
          case "move":
            requirePath(change.oldPath);
            requirePath(change.path);
            break;
          case "add":
          case "delete":
          case "modify":
          case "copy":
            requirePath(change.path);
            break;
          default:
            complete = false;
        }
      }
    }
  } else if (content !== undefined && content !== null) {
    complete = false;
  }

  const input = unknownRecord(rawInput);
  if (input !== undefined) {
    for (const key of ACP_RAW_INPUT_PATH_KEYS) {
      const value = input[key];
      if (value !== undefined && value !== null) requirePath(value);
    }
  }

  return complete && paths.size <= MAX_ACP_CHANGED_PATHS ? [...paths] : "unknown";
}

function acpPolicyRequiresApproval(runtimePolicy) {
  return runtimePolicy?.approvalPolicy === undefined
    ? runtimePolicy?.runtimeMode === "approval-required"
    : runtimePolicy.approvalPolicy !== "never";
}

function isAcpReadKind(toolKind) {
  return toolKind === "read" || toolKind === "search" || toolKind === "think";
}

function isAcpMutationKind(toolKind) {
  return toolKind === "edit" || toolKind === "delete" || toolKind === "move";
}

function acpReadDisposition(runtimePolicy) {
  switch (unknownRecord(runtimePolicy?.sandboxPolicy)?.type) {
    case undefined:
    case "readOnly":
    case "workspaceWrite":
    case "dangerFullAccess":
    case "externalSandbox":
      return "allow";
    default:
      return "deny";
  }
}

export function acpMutationStaysInWorkspace(runtimePolicy, sandboxPolicy, changedPaths) {
  if (changedPaths === "unknown" || !Array.isArray(changedPaths) || changedPaths.length === 0) {
    return false;
  }
  const cwd =
    typeof runtimePolicy?.cwd === "string" && runtimePolicy.cwd.trim().length > 0
      ? (resolveAcpPermissionPath(runtimePolicy.cwd, process.cwd()) ?? null)
      : null;
  const roots = [];
  if (cwd !== null) {
    const canonicalCwd = acpCanonicalPathForContainment(cwd);
    if (canonicalCwd !== undefined) roots.push(canonicalCwd);
  }
  const writableRoots = [
    ...(Array.isArray(sandboxPolicy?.writableRoots) ? sandboxPolicy.writableRoots : []),
    ...(Array.isArray(runtimePolicy?.workspace?.extraRoots) ? runtimePolicy.workspace.extraRoots : []),
  ];
  for (const writableRoot of writableRoots) {
    if (typeof writableRoot !== "string") continue;
    const resolved = resolveAcpPermissionPath(writableRoot, cwd);
    if (resolved === undefined) continue;
    const canonicalRoot = acpCanonicalPathForContainment(resolved);
    if (canonicalRoot !== undefined) roots.push(canonicalRoot);
  }
  if (roots.length === 0) return false;

  for (const changedPath of changedPaths) {
    const checkable = acpCheckablePath(changedPath);
    if (checkable === undefined) return false;
    const resolved = resolveAcpPermissionPath(checkable, cwd);
    const canonicalPath = resolved === undefined ? undefined : acpCanonicalPathForContainment(resolved);
    if (canonicalPath === undefined || !roots.some((root) => acpPathIsWithinRoot(canonicalPath, root))) {
      return false;
    }
  }
  return true;
}

function acpOperationDisposition(runtimePolicy, operation) {
  const toolKind = operation.kind ?? "other";
  if (isAcpReadKind(toolKind)) return acpReadDisposition(runtimePolicy);
  if (acpPolicyRequiresApproval(runtimePolicy)) return "ask";

  const sandboxPolicy = unknownRecord(runtimePolicy?.sandboxPolicy);
  switch (sandboxPolicy?.type) {
    case "readOnly":
      return "deny";
    case "workspaceWrite":
      if (isAcpMutationKind(toolKind)) {
        return acpMutationStaysInWorkspace(runtimePolicy, sandboxPolicy, operation.changedPaths)
          ? "allow"
          : "deny";
      }
      return "deny";
    case "dangerFullAccess":
    case "externalSandbox":
      return "allow";
    case undefined:
      if (runtimePolicy?.runtimeMode === "approval-required") return "deny";
      if (runtimePolicy?.runtimeMode === "auto-accept-edits" && runtimePolicy?.approvalPolicy === undefined) {
        return isAcpMutationKind(toolKind) &&
          acpMutationStaysInWorkspace(runtimePolicy, {}, operation.changedPaths)
          ? "allow"
          : "ask";
      }
      return "allow";
    default:
      return "deny";
  }
}

export function acpPermissionDisposition(runtimePolicy, request) {
  const toolCall = unknownRecord(request?.toolCall) ?? {};
  return acpOperationDisposition(runtimePolicy, {
    kind: request?.subject?.type === "command" ? "execute" : toolCall.kind,
    changedPaths: acpChangedPathsOfToolCall(toolCall),
  });
}

export function acpClientExecuteDisposition(runtimePolicy) {
  return acpOperationDisposition(runtimePolicy, { kind: "execute", changedPaths: [] });
}

export function makeAcpClientPolicyGrants() {
  let sessionExecute = false;
  let turnExecute = null;
  return {
    recordApproval(input) {
      if (input?.toolKind !== "execute") return;
      if (input.scope === "session") {
        sessionExecute = true;
      } else if (typeof input.turnKey === "string") {
        turnExecute = input.turnKey;
      }
    },
    allowsExecute(turnKey) {
      return sessionExecute || (turnKey !== null && turnKey !== undefined && turnExecute === turnKey);
    },
  };
}
