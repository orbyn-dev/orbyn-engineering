/**
 * The messages an imported thread had before it was imported (parity K36). The read is Local and answers `null` for a thread that
 * was not imported, so the screen draws nothing; every other failure reaches the screen, which keeps the thread usable. The route is
 * written in docs/attachments-transcripts.md; the mock lives in web/mock/earlier.ts and is installed only by the dev preview.
 */
import { ApiFailure, request } from "../../../api/client";
import { loadDevMock } from "../../../product/devMocks";
import type { EarlierMessage } from "../../../generated/EarlierMessage";
import type { EarlierPage } from "../../../generated/EarlierPage";

export type { EarlierMessage, EarlierPage };

export interface EarlierApi {
  /**
   * The last page, or the page before `before`. Resolves `null` for a thread that was not imported. Rejects with `history_unreadable`
   * when the provider's history has moved, changed or is too new, and with `bad_cursor` when the page cursor is stale.
   */
  read(threadId: string, page: { before?: string }, signal: AbortSignal): Promise<EarlierPage | null>;
}

export function parseEarlierPage(value: unknown): EarlierPage | null {
  if (typeof value !== "object" || value === null || Array.isArray(value)) return null;
  const raw = value as Record<string, unknown>;
  if (
    typeof raw.source !== "string" ||
    typeof raw.total !== "number" ||
    !Number.isInteger(raw.total) ||
    raw.total < 0 ||
    typeof raw.imported_at !== "string" ||
    (raw.next_before !== null && typeof raw.next_before !== "string") ||
    !Array.isArray(raw.messages)
  ) {
    return null;
  }
  const messages: EarlierMessage[] = [];
  for (const item of raw.messages) {
    if (typeof item !== "object" || item === null || Array.isArray(item)) return null;
    const message = item as Record<string, unknown>;
    if (typeof message.role !== "string" || typeof message.text !== "string") return null;
    messages.push({ role: message.role, text: message.text });
  }
  return {
    source: raw.source,
    total: raw.total,
    imported_at: raw.imported_at,
    next_before: raw.next_before,
    messages,
  };
}

const real: EarlierApi = {
  async read(threadId, page, signal) {
    const before = page.before === undefined ? "" : `?before=${encodeURIComponent(page.before)}`;
    try {
      const payload = await request<unknown>(
        "GET",
        `/api/threads/${encodeURIComponent(threadId)}/earlier${before}`,
        undefined,
        signal,
      );
      const parsed = parseEarlierPage(payload);
      if (parsed === null) {
        throw new ApiFailure("invalid_response", "The earlier messages response could not be read.", 200);
      }
      return parsed;
    } catch (failure) {
      // Not imported, or a service that does not have this route yet: both mean there is nothing to draw.
      if (failure instanceof ApiFailure && failure.status === 404) return null;
      throw failure;
    }
  },
};

let current: EarlierApi = real;

export const earlierApi = (): EarlierApi => current;

/** Tests and the dev-only preview install a client here; `null` puts the real client back. */
export function setEarlierApi(next: EarlierApi | null): void {
  current = next ?? real;
}

if (__ORBYN_PREVIEWS__ && typeof location !== "undefined" && location.hash.startsWith("#/preview/earlier")) {
  void loadDevMock<{ createEarlierMock(options: { delayMs: number }): EarlierApi }>("earlier").then((module) => {
    if (module) setEarlierApi(module.createEarlierMock({ delayMs: 400 }));
  });
}
