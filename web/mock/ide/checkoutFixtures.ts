/**
 * Shared fixture seeds and path utilities for the mock Explorer and Code checkout file store.
 * Keeps `p-app` thread-referenced files aligned with mock Chat messages (`t-done`, `t-approval`).
 */
import type { ExplorerChange } from "../../src/generated/ExplorerChange.ts";

export const MAX_READ_BYTES = 4 * 1024 * 1024;
export const MAX_FULL_READ_BYTES = 32 * 1024 * 1024;
export const MAX_HITS = 200;
export const MAX_PATH_BYTES = 4096;

export const CAPPED_DIR = "src/renders";
export const CAPPED_SHOWN = 1000;
export const CAPPED_TOTAL = 3482;

const encoder = new TextEncoder();

export const byteLength = (text: string) => encoder.encode(text).byteLength;

/** Shared thread-referenced files seeded in `p-app` so Chat links open real code in Code mode. */
const SHARED_APP_CONTENTS: Record<string, (branch: string) => string> = {
  "crates/orbyn-core/src/runs/owner/fencing/compare_and_set_previous_state_transition.rs": (branch) =>
    [
      `// crates/orbyn-core/src/runs/owner/fencing/compare_and_set_previous_state_transition.rs`,
      `// ${branch}`,
      `use crate::runs::owner::{OwnerEpoch, RunState};`,
      ``,
      `/// Compares the persisted run state against \`expected\` and advances it`,
      `/// only while the caller still holds the active fencing \`epoch\`.`,
      `pub fn compare_and_set_previous_state_transition(`,
      `    current: RunState,`,
      `    expected: RunState,`,
      `    next: RunState,`,
      `    epoch: OwnerEpoch,`,
      `    active_epoch: OwnerEpoch,`,
      `) -> Result<RunState, &'static str> {`,
      `    if epoch != active_epoch {`,
      `        return Err("stale_owner");`,
      `    }`,
      `    if current != expected {`,
      `        return Err("invalid_transition");`,
      `    }`,
      `    Ok(next)`,
      `}`,
      ``,
    ].join("\n"),
  "crates/orbyn-core/src/approvals.rs": (branch) =>
    [
      `// crates/orbyn-core/src/approvals.rs`,
      `// ${branch}`,
      `pub fn expire_open(run_id: &str) -> usize {`,
      `    let _ = run_id;`,
      `    0`,
      `}`,
      ``,
    ].join("\n"),
  "crates/orbyn-core/src/run_owner.rs": (branch) =>
    [
      `// crates/orbyn-core/src/run_owner.rs`,
      `// ${branch}`,
      `pub struct RunOwner {`,
      `    pub run_id: String,`,
      `    pub epoch: u64,`,
      `}`,
      ``,
    ].join("\n"),
  "invoices.csv": () =>
    [
      `invoice,date,total`,
      `INV-1001,2026-07-12,149.00`,
      `INV-1002,2026-07-14,89.50`,
      ``,
    ].join("\n"),
};

/** Files of the app project: a path and the change Git reports for it. A path ending in `/` is an empty folder. */
export const APP_SEED: readonly [string, ExplorerChange | null][] = [
  ["README.md", "modified"],
  ["Cargo.toml", null],
  ["invoices.csv", null],
  ["crates/orbyn-core/src/approvals.rs", null],
  ["crates/orbyn-core/src/run_owner.rs", null],
  ["crates/orbyn-core/src/runs/owner/fencing/compare_and_set_previous_state_transition.rs", null],
  ["docs/guide.md", null],
  ["empty/", null],
  ["src/main.rs", "modified"],
  ["src/lib.rs", null],
  ["src/auth/redirect.ts", "modified"],
  ["src/auth/redirect.test.ts", "modified"],
  ["src/auth/session.ts", null],
  ["src/auth/token.ts", "conflicted"],
  ["src/auth/login.ts", "renamed"],
  ["src/auth/legacy.ts", "deleted"],
  ["scratch.md", "untracked"],
  ...Array.from(
    { length: 260 },
    (_, at): [string, ExplorerChange | null] => [`src/generated/file-${String(at).padStart(3, "0")}.ts`, null],
  ),
  // A folder the service cuts at 1,000 of 3,482 entries.
  ...Array.from(
    { length: CAPPED_SHOWN },
    (_, at): [string, ExplorerChange | null] => [`${CAPPED_DIR}/frame-${String(at + 1).padStart(4, "0")}.png`, null],
  ),
];

export const SITE_SEED: readonly [string, ExplorerChange | null][] = [
  ["index.html", null],
  ["styles/site.css", "added"],
];

export function isBinaryPath(path: string): boolean {
  return /\.(?:png|jpe?g|gif|webp|ico|pdf|wasm|zip)$/i.test(path);
}

export function defaultFileContent(path: string, branchLabel: string): string {
  const custom = SHARED_APP_CONTENTS[path];
  if (custom) return custom(branchLabel);
  if (isBinaryPath(path)) return "";
  return `// ${path}\n// ${branchLabel}\nexport const answer = 42\n`;
}

export function parentDir(path: string): string {
  const slash = path.lastIndexOf("/");
  return slash < 0 ? "" : path.slice(0, slash);
}

export function ancestorsOf(path: string): string[] {
  const parts = path.split("/");
  const out: string[] = [];
  for (let i = 1; i < parts.length; i += 1) {
    out.push(parts.slice(0, i).join("/"));
  }
  return out;
}

function hasControlChar(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code <= 0x1f || (code >= 0x7f && code <= 0x9f)) return true;
  }
  return false;
}

export function validateRelPath(raw: unknown): string | null {
  if (typeof raw !== "string" || !raw) return null;
  if (byteLength(raw) > MAX_PATH_BYTES) return null;
  if (hasControlChar(raw) || raw.includes("\\")) return null;
  if (raw.startsWith("/") || raw.endsWith("/") || /^[A-Za-z]:/.test(raw)) return null;
  const parts = raw.split("/");
  if (parts.some((part) => !part || part === "." || part === ".." || part.toLowerCase() === ".git")) return null;
  return raw;
}

export function validateTreePath(raw: unknown): string | null {
  if (raw === "") return "";
  return validateRelPath(raw);
}

export function isInsideIgnoringCase(dest: string, src: string): boolean {
  const d = dest.toLowerCase().split("/");
  const s = src.toLowerCase().split("/");
  return d.length > s.length && s.every((part, idx) => d[idx] === part);
}
