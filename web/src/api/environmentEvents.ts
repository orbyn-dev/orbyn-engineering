import type { EnvironmentTheme } from "../generated/EnvironmentTheme";
import { authHeaders } from "./client";
import { serviceUrl } from "./origin";
import { SseParser } from "./sse";
import { followTopic } from "./streamHub";

const RETRY_MS = 3000;

/**
 * Follows the theme the environment publishes, so a theme set from the command line
 * reaches an open window. Returns a stop function.
 */
export function followEnvironmentTheme(onTheme: (theme: EnvironmentTheme) => void): () => void {
  return followTopic(
    "environment",
    { frames: (themes) => themes.forEach((theme) => onTheme(theme as EnvironmentTheme)), status: () => undefined, closed: () => undefined },
    () => followEnvironmentThemeOnItsOwn(onTheme),
  );
}

/** The theme stream of a service that has no shared stream: one connection of its own. */
function followEnvironmentThemeOnItsOwn(onTheme: (theme: EnvironmentTheme) => void): () => void {
  const controller = new AbortController();
  let timer: ReturnType<typeof setTimeout> | undefined;

  const connect = async () => {
    try {
      const response = await fetch(serviceUrl("/api/environment/events"), {
        signal: controller.signal,
        credentials: "same-origin",
        headers: { ...authHeaders(), Accept: "text/event-stream" },
      });
      if (!response.ok || !response.body) throw new Error("no stream");
      const parser = new SseParser();
      const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
      for (;;) {
        const { value, done } = await reader.read();
        if (done) break;
        for (const data of parser.push(value)) {
          try {
            onTheme(JSON.parse(data) as EnvironmentTheme);
          } catch {
            // A frame this version can't read carries nothing for it.
          }
        }
      }
    } catch {
      // Retried below, unless this stream was stopped.
    }
    if (!controller.signal.aborted) timer = setTimeout(() => void connect(), RETRY_MS);
  };

  void connect();
  return () => {
    controller.abort();
    if (timer !== undefined) clearTimeout(timer);
  };
}
