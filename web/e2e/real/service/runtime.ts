import type { ChildProcess } from "node:child_process";
import { rmSync } from "node:fs";
import { createInterface } from "node:readline";
import { setImmediate } from "node:timers/promises";

/**
 * Deletes a run's temp directory once its processes have exited. Windows can still hold the service's
 * workspace busy or report it nonempty during teardown. Retry both on Windows, but only leave a
 * persistently busy directory to the OS. A persistently nonempty directory still fails the run.
 */
async function removeRunDir(dir: string) {
  const deadline = process.platform === "win32" ? Date.now() + 10_000 : 0;
  for (;;) {
    try {
      rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 });
      return;
    } catch (error) {
      const code = (error as NodeJS.ErrnoException).code;
      if (process.platform !== "win32" || (code !== "EBUSY" && code !== "ENOTEMPTY")) throw error;
      if (Date.now() >= deadline) {
        if (code === "ENOTEMPTY") throw error;
        return;
      }
      await new Promise((done) => setTimeout(done, 250));
    }
  }
}

/** Never include the ready line in an error. It contains private credentials. */
export function parseReady(line: string) {
  let ready: { url?: unknown; token?: unknown; person_key?: unknown } | null;
  try {
    ready = JSON.parse(line);
  } catch {
    ready = null;
  }
  if (!ready || typeof ready.url !== "string" || !URL.canParse(ready.url) ||
    typeof ready.token !== "string" || !ready.token ||
    (ready.person_key !== undefined && typeof ready.person_key !== "string")) {
    throw new Error("Invalid orbynd ready line");
  }
  return { url: ready.url, token: ready.token, person_key: ready.person_key };
}

async function stopChild(child: ChildProcess, parentStdin: boolean, startup: boolean) {
  if (child.pid === undefined) return;
  if (child.signalCode === "SIGKILL") throw new Error(`Process ${child.pid} was killed before cleanup`);
  if (child.exitCode !== null || child.signalCode !== null) return;
  let escalate: NodeJS.Timeout | undefined;
  let deadline: NodeJS.Timeout | undefined;
  try {
    await new Promise<void>((resolve, reject) => {
      let forced = false;
      child.once("exit", (_, signal) => {
        if (forced || signal === "SIGKILL") reject(new Error(`Process ${child.pid} was forcibly stopped`));
        else resolve();
      });
      // Only bound failed startup. A running service drains each run and Crew end task
      // before closing terminals and previews, so normal shutdown has no fixed deadline.
      if (startup) {
        escalate = setTimeout(() => { forced = child.kill("SIGKILL"); }, 5000);
        deadline = setTimeout(() => reject(new Error(`Process ${child.pid} did not stop`)), 10_000);
      }
      if (parentStdin && child.stdin) child.stdin.end();
      else child.kill("SIGTERM");
    });
  } finally {
    clearTimeout(escalate);
    clearTimeout(deadline);
  }
}

/** Own the profile and each child from spawn through the final stop, including failed startup. */
export class ServiceRuntime {
  readonly dir: string;
  private readonly children = new Map<ChildProcess, boolean>();
  private startup = new AbortController();
  private restarting?: "draining" | "starting";
  private stopping?: Promise<void>;

  constructor(dir: string) {
    this.dir = dir;
  }

  async ready(child: ChildProcess, name: string, parentStdin = false, accepts = (_line: string) => true) {
    this.children.set(child, parentStdin);
    const startup = this.startup;
    const { signal } = startup;
    const fail = (error: Error) => startup.abort(error);
    child.on("error", fail);
    child.once("exit", (code, reason) => fail(new Error(`${name} exited with ${reason ?? code}`)));
    child.stdin?.on("error", fail);
    const output = child.stdout;
    if (!output) throw new Error(`${name} has no output`);
    output.on("error", fail);
    signal.throwIfAborted();
    const lines = createInterface({ input: output });
    const timeout = setTimeout(() => fail(new Error(`${name} startup timed out`)), 20_000);
    try {
      return await new Promise<string>((resolve, reject) => {
        signal.addEventListener("abort", () => reject(signal.reason), { once: true });
        lines.once("error", fail);
        lines.once("close", () => reject(new Error(`${name} closed startup output`)));
        lines.on("line", (line) => { if (accepts(line)) resolve(line); });
      });
    } finally {
      clearTimeout(timeout);
      lines.close();
      // The desktop shell may continue to receive messages after readiness.
      output.resume();
    }
  }

  async checkRunning() {
    // Git setup blocks the event loop. Leave the current poll phase, then allow
    // one full poll for exits queued while Git ran before handing off the service.
    await setImmediate();
    await setImmediate();
    this.startup.signal.throwIfAborted();
  }

  /** Replace only the owned, pipe-controlled daemon. The profile remains owned until stop(). */
  async restart<T extends ChildProcess>(child: T, launch: () => T) {
    if (this.stopping || this.restarting || this.children.size !== 1 || !this.children.get(child)) {
      throw new Error("Restart requires one running parent-controlled service");
    }
    this.restarting = "draining";
    try {
      this.startup.signal.throwIfAborted();
      await stopChild(child, true, false);
      if (this.stopping) throw new Error("Service stopped during restart");
      if (child.exitCode !== 0 || child.signalCode !== null) throw new Error("Service did not exit cleanly before restart");
      this.children.delete(child);
      this.restarting = "starting";
      this.startup = new AbortController();
      const replacement = launch();
      const ready = parseReady(await this.ready(replacement, "orbynd", true));
      await this.checkRunning();
      if (this.stopping) throw new Error("Service stopped during restart");
      return { replacement, ready };
    } catch (error) {
      try {
        await this.stop("startup");
      } catch (cleanup) {
        throw new AggregateError([error, cleanup], "Service restart and cleanup failed", { cause: cleanup });
      }
      throw error;
    } finally {
      this.restarting = undefined;
    }
  }

  stop(phase: "startup" | "normal" = "normal") {
    return this.stopping ??= this.cleanup(phase === "startup" || this.restarting === "starting");
  }

  private async cleanup(startup: boolean) {
    const results = await Promise.allSettled([...this.children].map(([child, stdin]) => stopChild(child, stdin, startup)));
    const errors = results.filter((result) => result.status === "rejected").map((result) => result.reason);
    if (errors.length) throw new AggregateError(errors, `Shutdown incomplete. Preserved service profile at ${this.dir}`);
    await removeRunDir(this.dir);
  }
}
