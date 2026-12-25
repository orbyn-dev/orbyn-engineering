import { expect, type Page } from "@playwright/test";
import type { ChildProcess } from "node:child_process";
import { once } from "node:events";
import { createInterface } from "node:readline";
import { openPanelTab, type Service } from "../service";

/** Resolves with the first stdout line from `child` matching `accepts`, or rejects on exit/timeout. */
export function firstLine(child: ChildProcess, accepts: (line: string) => boolean): Promise<string> {
  return new Promise((done, fail) => {
    if (!child.stdout) return fail(new Error("No startup stream"));
    const lines = createInterface({ input: child.stdout });
    const timer = setTimeout(() => finish(new Error("Startup timed out")), 20_000);
    const exited = () => finish(new Error("Process exited before ready"));
    const finish = (error?: Error, line?: string) => {
      clearTimeout(timer);
      lines.close();
      child.off("error", finish);
      child.off("exit", exited);
      if (error) fail(error);
      else done(line ?? "");
    };
    child.once("error", finish);
    child.once("exit", exited);
    lines.on("line", (line) => {
      if (accepts(line)) finish(undefined, line);
    });
  });
}

/** Gracefully stops `child` (closing stdin or sending SIGTERM, escalating to SIGKILL after 5s). */
export async function stopChild(child: ChildProcess) {
  if (child.pid === undefined || child.exitCode !== null || child.signalCode !== null) return;
  const ended = once(child, "exit");
  if (child.stdin) child.stdin.end();
  else child.kill("SIGTERM");
  const timer = setTimeout(() => child.kill("SIGKILL"), 5000);
  let deadline: NodeJS.Timeout | undefined;
  try {
    await Promise.race([
      ended,
      new Promise<never>((_, fail) => {
        deadline = setTimeout(() => fail(new Error(`Process ${child.pid} did not stop`)), 10_000);
      }),
    ]);
  } finally {
    clearTimeout(timer);
    clearTimeout(deadline);
  }
}

export const serviceToken = (service: Service) => new URL(service.page).searchParams.get("token") ?? "";

/** Sends an authenticated request directly to `service` and returns its HTTP status code. */
export async function serviceStatus(service: Service, method: string, path: string, body?: unknown): Promise<number> {
  const response = await fetch(`${service.url}${path}`, {
    method,
    headers: {
      Authorization: `Bearer ${serviceToken(service)}`,
      ...(body === undefined ? {} : { "Content-Type": "application/json" }),
    },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  return response.status;
}

/** Navigates to `threadId` and opens the Library side-panel tab, waiting until its tablist is visible. */
export async function openLibraryPanel(page: Page, servicePage: string, threadId: string) {
  await page.goto(`${servicePage}#/threads/${threadId}`);
  const panel = await openPanelTab(page, "Library");
  const library = panel.getByRole("region", { name: "Library" });
  await expect(library).toBeVisible({ timeout: 15_000 });
  await expect(library.getByRole("tablist", { name: "Library" })).toBeVisible();
  return library;
}

/**
 * Intercepts the first matching `(method, urlPattern)` request, fetches the real upstream response,
 * resolves `written`, and holds fulfillment until `release()` is called.
 */
export async function holdFirstRoute(page: Page, urlPattern: string, method: string) {
  let release = () => {};
  let committed = () => {};
  const held = new Promise<void>((resolve) => {
    release = resolve;
  });
  const written = new Promise<void>((resolve) => {
    committed = resolve;
  });
  let first = true;
  await page.route(urlPattern, async (route) => {
    if (route.request().method() !== method || !first) {
      await route.continue();
      return;
    }
    first = false;
    const response = await route.fetch();
    committed();
    await held;
    await route.fulfill({ response });
  });
  return { written, release };
}
