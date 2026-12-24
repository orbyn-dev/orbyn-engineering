/**
 * Stateful mock for `/api/ide/*` (`crates/orbynd/src/routes/ide/mod.rs` +
 * `crates/orbyn-host/src/ide.rs`).
 *
 * Defaults to `available: false` to match the real Tauri/browser runtime where the
 * built-in integrated Code workspace handles mode switches locally without a native
 * GPUI IDE host. Call `setAvailable(true)` (or construct `createIdeMock({ available: true })`)
 * to exercise native GPUI host mode switches, file opens, and selection handoffs.
 */
import type { IdeDockState } from "../../src/generated/IdeDockState.ts";
import type { IdeMode } from "../../src/generated/IdeMode.ts";
import type { IdeSelectionHandoff } from "../../src/generated/IdeSelectionHandoff.ts";
import type { IdeStatus } from "../../src/generated/IdeStatus.ts";
import type { MockContext } from "../api/state.ts";
import { err, type MockResponse } from "../api/types.ts";

export const IDE_UNAVAILABLE_REASON =
  "IDE mode needs the Orbyn desktop IDE shell. Your ADE workspace stays ready here.";

const DEFAULT_IDE_HOST = "rscode-gpui";
const MAX_PATH_CHARS = 4_096;
const MAX_ID_CHARS = 256;
const MAX_LANGUAGE_CHARS = 64;
const MAX_EXCERPT_CHARS = 16_384;
const MAX_NOTE_CHARS = 4_096;

export interface IdeMockOptions {
  available?: boolean;
  host?: string | null;
}

function hasControlChar(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const code = value.charCodeAt(i);
    if (code <= 0x1f || (code >= 0x7f && code <= 0x9f)) return true;
  }
  return false;
}

function charCount(value: string): number {
  return Array.from(value).length;
}

function validatePath(raw: unknown): { ok: true; value: string } | { ok: false; message: string } {
  if (typeof raw !== "string" || !raw.trim()) {
    return { ok: false, message: "File path must not be empty." };
  }
  if (charCount(raw) > MAX_PATH_CHARS) {
    return { ok: false, message: `File path exceeds the ${MAX_PATH_CHARS}-character limit.` };
  }
  if (hasControlChar(raw)) {
    return { ok: false, message: "File path must not contain control characters." };
  }
  if (raw.includes("\\")) {
    return { ok: false, message: "File path must use forward slashes." };
  }
  if (raw.startsWith("/") || /^[A-Za-z]:/.test(raw)) {
    return { ok: false, message: "File path must be workspace-relative." };
  }
  if (raw.split("/").some((segment) => segment === "..")) {
    return { ok: false, message: "File path must not contain parent directory traversal." };
  }
  return { ok: true, value: raw };
}

function validateOptionalField(
  raw: unknown,
  label: string,
  maxChars: number,
): { ok: true; value: string | null } | { ok: false; message: string } {
  if (raw === undefined || raw === null) return { ok: true, value: null };
  if (typeof raw !== "string") return { ok: false, message: `${label} must be a string.` };
  if (charCount(raw) > maxChars) {
    return { ok: false, message: `${label} exceeds the ${maxChars}-character limit.` };
  }
  if (hasControlChar(raw)) {
    return { ok: false, message: `${label} must not contain control characters.` };
  }
  return { ok: true, value: raw };
}

function validateOptionalText(
  raw: unknown,
  label: string,
  maxChars: number,
): { ok: true; value: string | null } | { ok: false; message: string } {
  if (raw === undefined || raw === null) return { ok: true, value: null };
  if (typeof raw !== "string") return { ok: false, message: `${label} must be a string.` };
  if (charCount(raw) > maxChars) {
    return { ok: false, message: `${label} exceeds the ${maxChars}-character limit.` };
  }
  return { ok: true, value: raw };
}

function validatePositiveInt(
  raw: unknown,
  message: string,
  required: boolean,
): { ok: true; value: number | null } | { ok: false; message: string } {
  if (raw === undefined || raw === null) {
    return required ? { ok: false, message } : { ok: true, value: null };
  }
  if (typeof raw !== "number" || !Number.isSafeInteger(raw) || raw < 1) {
    return { ok: false, message };
  }
  return { ok: true, value: raw };
}

function initialStatus(options: IdeMockOptions = {}): IdeStatus {
  const available = Boolean(options.available);
  if (!available) {
    return {
      available: false,
      mode: "ade",
      dock: "docked",
      host: null,
      project_id: null,
      worktree_path: null,
      active_file: null,
      reason: IDE_UNAVAILABLE_REASON,
    };
  }
  const trimmedHost = options.host?.trim();
  return {
    available: true,
    mode: "ade",
    dock: "docked",
    host: trimmedHost || DEFAULT_IDE_HOST,
    project_id: null,
    worktree_path: null,
    active_file: null,
    reason: null,
  };
}

export function createIdeMock(initial: IdeMockOptions = {}) {
  let state: IdeStatus = initialStatus(initial);
  let handoffLog: IdeSelectionHandoff[] = [];

  const snapshot = (): IdeStatus => structuredClone(state);

  function reset(next: IdeMockOptions = initial): void {
    state = initialStatus(next);
    handoffLog = [];
  }

  function setAvailable(available: boolean, host: string | null = null): void {
    const prevProject = state.project_id;
    const prevWorktree = state.worktree_path;
    state = initialStatus({ available, host });
    state.project_id = prevProject;
    state.worktree_path = prevWorktree;
  }

  function handle(method: string, path: string, data: Record<string, unknown>): MockResponse | null {
    if (method === "GET" && path === "/api/ide/status") {
      return { status: 200, body: snapshot() };
    }

    if (method === "POST" && path === "/api/ide/mode") {
      const mode = data.mode;
      if (mode !== "ade" && mode !== "ide") {
        return err(400, "invalid_input", "Mode must be 'ade' or 'ide'.");
      }
      const dock = data.dock;
      if (dock !== undefined && dock !== null && dock !== "hidden" && dock !== "docked") {
        return err(400, "invalid_input", "Dock must be 'hidden' or 'docked'.");
      }
      if (mode === "ide" && !state.available) {
        return err(400, "invalid_input", IDE_UNAVAILABLE_REASON);
      }
      state.mode = mode as IdeMode;
      if (mode === "ide") {
        state.dock = "hidden";
      } else if (dock !== undefined && dock !== null) {
        state.dock = dock as IdeDockState;
      }
      return { status: 200, body: snapshot() };
    }

    if (method === "POST" && path === "/api/ide/open") {
      const checkedPath = validatePath(data.path);
      if (!checkedPath.ok) return err(400, "invalid_input", checkedPath.message);
      const checkedProject = validateOptionalField(data.project_id, "Project ID", MAX_ID_CHARS);
      if (!checkedProject.ok) return err(400, "invalid_input", checkedProject.message);
      const checkedLine = validatePositiveInt(data.line, "Line must be at least 1.", false);
      if (!checkedLine.ok) return err(400, "invalid_input", checkedLine.message);
      const checkedColumn = validatePositiveInt(data.column, "Column must be at least 1.", false);
      if (!checkedColumn.ok) return err(400, "invalid_input", checkedColumn.message);
      const switchRaw = data.switch_to_ide;
      if (switchRaw !== undefined && switchRaw !== null && typeof switchRaw !== "boolean") {
        return err(400, "invalid_input", "switch_to_ide must be a boolean.");
      }
      if (!state.available) {
        return err(400, "invalid_input", IDE_UNAVAILABLE_REASON);
      }
      if (checkedProject.value !== null) {
        state.project_id = checkedProject.value;
      }
      state.active_file = {
        path: checkedPath.value,
        line: checkedLine.value,
        column: checkedColumn.value,
      };
      if (switchRaw !== false) {
        state.mode = "ide";
        state.dock = "hidden";
      }
      return { status: 200, body: snapshot() };
    }

    if (method === "POST" && path === "/api/ide/handoff") {
      const checkedPath = validatePath(data.path);
      if (!checkedPath.ok) return err(400, "invalid_input", checkedPath.message);
      const checkedProject = validateOptionalField(data.project_id, "Project ID", MAX_ID_CHARS);
      if (!checkedProject.ok) return err(400, "invalid_input", checkedProject.message);
      const checkedThread = validateOptionalField(data.thread_id, "Thread ID", MAX_ID_CHARS);
      if (!checkedThread.ok) return err(400, "invalid_input", checkedThread.message);
      const checkedLanguage = validateOptionalField(data.language, "Language", MAX_LANGUAGE_CHARS);
      if (!checkedLanguage.ok) return err(400, "invalid_input", checkedLanguage.message);
      const checkedLine = validatePositiveInt(data.line, "Selection line must be at least 1.", true);
      if (!checkedLine.ok || checkedLine.value === null) {
        return err(400, "invalid_input", checkedLine.ok ? "Selection line must be at least 1." : checkedLine.message);
      }
      const checkedEnd = validatePositiveInt(
        data.end_line,
        "Selection end line must be at least the start line.",
        false,
      );
      if (!checkedEnd.ok) return err(400, "invalid_input", checkedEnd.message);
      if (checkedEnd.value !== null && checkedEnd.value < checkedLine.value) {
        return err(400, "invalid_input", "Selection end line must be at least the start line.");
      }
      const checkedExcerpt = validateOptionalText(data.excerpt, "Selection excerpt", MAX_EXCERPT_CHARS);
      if (!checkedExcerpt.ok) return err(400, "invalid_input", checkedExcerpt.message);
      const checkedDiagnostic = validateOptionalText(data.diagnostic, "Diagnostic message", MAX_NOTE_CHARS);
      if (!checkedDiagnostic.ok) return err(400, "invalid_input", checkedDiagnostic.message);
      const checkedPrompt = validateOptionalText(data.prompt, "Prompt", MAX_NOTE_CHARS);
      if (!checkedPrompt.ok) return err(400, "invalid_input", checkedPrompt.message);
      if (!state.available) {
        return err(400, "invalid_input", IDE_UNAVAILABLE_REASON);
      }
      handoffLog.push({
        thread_id: checkedThread.value,
        project_id: checkedProject.value,
        path: checkedPath.value,
        line: checkedLine.value,
        end_line: checkedEnd.value,
        excerpt: checkedExcerpt.value,
        language: checkedLanguage.value,
        diagnostic: checkedDiagnostic.value,
        prompt: checkedPrompt.value,
      });
      return { status: 204 };
    }

    return null;
  }

  return {
    reset,
    setAvailable,
    status: snapshot,
    handoffs: (): readonly IdeSelectionHandoff[] => handoffLog,
    lastHandoff: (): IdeSelectionHandoff | null => handoffLog.at(-1) ?? null,
    handle,
  };
}

export type IdeMock = ReturnType<typeof createIdeMock>;

const instances = new WeakMap<MockContext, IdeMock>();

export function ideMockFor(ctx: MockContext): IdeMock {
  let instance = instances.get(ctx);
  if (!instance) {
    instance = createIdeMock();
    instances.set(ctx, instance);
  }
  return instance;
}

export function resetIdeMock(ctx: MockContext): void {
  instances.get(ctx)?.reset();
}
