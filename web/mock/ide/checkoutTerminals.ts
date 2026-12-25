/**
 * In-memory checkout terminals store matching `crates/orbynd/src/routes/scm/checkout.rs`
 * (`/api/projects/{id}/worktrees/{worktree}/terminals*`).
 */
import type { TerminalInfo } from "../../src/generated/TerminalInfo.ts";
import type { TerminalScrollback } from "../../src/generated/TerminalScrollback.ts";
import { err, type MockResponse } from "../api/types.ts";
import type { CheckoutContext } from "./checkoutFiles.ts";

interface StoredCheckoutTerminal {
  info: TerminalInfo;
  scrollback: string;
}

const MAX_TITLE_CHARS = 80;

export function createCheckoutTerminalsStore() {
  const byCheckout = new Map<string, StoredCheckoutTerminal[]>();
  let nextId = 0;

  const checkoutKey = (ctx: CheckoutContext, repoId?: string | null) =>
    `${ctx.projectId}:${repoId || ctx.projectId}:${ctx.worktree.id}`;

  const entriesOf = (key: string) => byCheckout.get(key) ?? [];

  function list(ctx: CheckoutContext, repoId?: string | null): MockResponse {
    const entries = entriesOf(checkoutKey(ctx, repoId));
    return { status: 200, body: entries.map((entry) => structuredClone(entry.info)) };
  }

  function open(ctx: CheckoutContext, data: Record<string, unknown>, repoId?: string | null): MockResponse {
    if (!ctx.trusted) return err(403, "folder_untrusted", "Trust this folder before starting a terminal.");
    if (ctx.locked) {
      const running = ctx.worktree.threads.some((thread) => thread.running);
      return err(403, "policy_denied", running ? "This worktree has an active session." : "This checkout is read-only.");
    }
    const key = checkoutKey(ctx, repoId);
    const current = entriesOf(key);
    const splitOf = typeof data.split_of === "string" && data.split_of ? data.split_of : undefined;
    const splitTarget = splitOf ? current.find((entry) => entry.info.id === splitOf) : undefined;
    if (splitOf && !splitTarget) {
      return err(404, "not_found", "Terminal not found.");
    }
    const rawTitle = typeof data.title === "string" ? data.title.trim() : "";
    if (rawTitle.length > MAX_TITLE_CHARS) {
      return err(400, "invalid_input", `Terminal name must be at most ${MAX_TITLE_CHARS} characters.`);
    }
    nextId += 1;
    const title = rawTitle || `zsh ${current.length + 1}`;
    const info: TerminalInfo = {
      id: `ct-${nextId}`,
      thread_id: `checkout:${key}`,
      title,
      group: splitTarget?.info.group ?? `cg-${nextId}`,
      direction: typeof data.direction === "string" ? data.direction : null,
      alive: true,
      exit_code: null,
      clients: 0,
      script: null,
      created_at: new Date(Date.UTC(2026, 9, 31, 9, 0, nextId)).toISOString(),
      cwd: ctx.worktree.path,
    };
    const scrollback = `${ctx.worktree.name} (${ctx.worktree.branch ?? "detached"}) $ `;
    byCheckout.set(key, [...current, { info, scrollback }]);
    return { status: 201, body: structuredClone(info) };
  }

  function rename(
    ctx: CheckoutContext,
    terminalId: string,
    data: Record<string, unknown>,
    repoId?: string | null,
  ): MockResponse {
    const title = typeof data.title === "string" ? data.title.trim() : "";
    if (!title || title.length > MAX_TITLE_CHARS) {
      return err(400, "invalid_input", "Enter a terminal name.");
    }
    const key = checkoutKey(ctx, repoId);
    const current = entriesOf(key);
    const target = current.find((entry) => entry.info.id === terminalId);
    if (!target) return err(404, "not_found", "Terminal not found.");
    target.info = { ...target.info, title };
    return { status: 200, body: structuredClone(target.info) };
  }

  function close(ctx: CheckoutContext, terminalId: string, repoId?: string | null): MockResponse {
    const key = checkoutKey(ctx, repoId);
    const current = entriesOf(key);
    if (!current.some((entry) => entry.info.id === terminalId)) {
      return err(404, "not_found", "Terminal not found.");
    }
    byCheckout.set(
      key,
      current.filter((entry) => entry.info.id !== terminalId),
    );
    return { status: 204 };
  }

  function scrollback(ctx: CheckoutContext, terminalId: string, repoId?: string | null): MockResponse {
    const key = checkoutKey(ctx, repoId);
    const target = entriesOf(key).find((entry) => entry.info.id === terminalId);
    if (!target) return err(404, "not_found", "Terminal not found.");
    return { status: 200, body: { text: target.scrollback } satisfies TerminalScrollback };
  }

  function reset(): void {
    byCheckout.clear();
    nextId = 0;
  }

  return { list, open, rename, close, scrollback, reset };
}
