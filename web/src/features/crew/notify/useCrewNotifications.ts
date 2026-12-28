// KC10: one desktop notification the first time an item reaches Needs you, once per wait, from the one needs-you read.
// The service is asked before a card is shown, so another window never announces the same item; the item is told even
// when Thread notifications, the permission or the window's focus keep the card from being raised. This hook never asks
// for the permission. It is mounted once by the shell and does nothing while the preference or Crew Preview is off.
import { useEffect } from "react";
import { ApiFailure, request } from "../../../api/client";
import type { NeedsYouItem } from "../../../generated/NeedsYouItem";
import type { NeedsYouNotified } from "../../../generated/NeedsYouNotified";
import type { NeedsYouRef } from "../../../generated/NeedsYouRef";
import { navigate, type Route } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useConnection } from "../../../product/state/connection";
import {
  fetchNeedsYouList,
  getRecentNeedsYouSnapshot,
  hasActiveNeedsYouSubscriber,
  NEEDS_YOU_REUSE_MS,
  startVisibilityTimeoutPoll,
  subscribeNeedsYouSnapshot,
} from "../needsyou/poll/coordinator";
import { groupNoticeOf, NEEDS_YOU_INBOX, noticeOf } from "./text";
import { isNeedsYouTriggerEnabled } from "./triggers";

/** The first read waits a little after the shell mounts, as the scheduled-task notices do. */
export const CREW_NOTIFY_FIRST_POLL_MS = 5_000;
/** How often the needs-you read is asked again. */
export const CREW_NOTIFY_POLL_MS = 30_000;
/** A burst gathers this long after its first new item, so the cards are counted whole. */
export const CREW_NOTIFY_WINDOW_MS = 10_000;
/** The service takes at most this many refs in one notify call. */
export const CREW_NOTIFY_MAX = 50;

const keyOf = (item: NeedsYouItem): string => `${item.kind}:${item.id}:${item.since}`;

export function useCrewNotifications(): void {
  const enabled = useUi((state) => state.crewNotifications);
  // The app's own info read carries the flag; a screen of its own would add a preview request to every boot.
  const preview = useConnection((state) => state.crewPreview);
  useEffect(() => {
    if (!enabled || !preview) return;
    let stopped = false;
    const asked = new Set<string>();
    const current = new Map<string, NeedsYouItem>();
    const buffered = new Map<string, { item: NeedsYouItem; ref: NeedsYouRef }>();
    let flushTimer: ReturnType<typeof setTimeout> | undefined;
    const abort = new AbortController();

    /** The card itself, only while the app is in the background and Thread notifications is on. */
    const raise = (title: string, lines: string[], tag: string, target: Route) => {
      const { threadNotifications } = useUi.getState();
      if (!threadNotifications) return;
      if (!(document.hidden || !document.hasFocus())) return;
      if (!("Notification" in window) || Notification.permission !== "granted") return;
      const card = new Notification(title, { body: lines.join("\n"), tag });
      card.onclick = () => {
        window.focus();
        navigate(target);
        card.close();
      };
    };

    /** Asks the service which buffered items this window may tell, then raises what it claimed. */
    const flush = async () => {
      flushTimer = undefined;
      if (stopped || buffered.size === 0) return;
      const triggers = useUi.getState().crewNotificationTriggers;
      const entries = [...buffered.values()].filter(({ item }) => isNeedsYouTriggerEnabled(item.kind, triggers));
      buffered.clear();
      if (entries.length === 0) return;
      // The item is offered once per wait in this session, whatever the answer or a failed call.
      for (const { item } of entries) asked.add(keyOf(item));
      const claimedKeys = new Set<string>();
      for (let at = 0; at < entries.length; at += CREW_NOTIFY_MAX) {
        const chunk = entries.slice(at, at + CREW_NOTIFY_MAX);
        try {
          const answer = await request<NeedsYouNotified>(
            "POST",
            "/api/crew/needs-you/notify",
            { items: chunk.map((entry) => entry.ref) },
            abort.signal,
          );
          for (const ref of answer.claimed) {
            const found = chunk.find((entry) => entry.item.kind === ref.kind && entry.item.id === ref.id);
            if (found) claimedKeys.add(keyOf(found.item));
          }
        } catch {
          // A failed call is told nothing: the service claimed what it answered, and this window does not ask again.
        }
      }
      // A claim is about delivery, not proof that a wait is still open.
      // Use the newest wording and visibility, even if another chunk was slow.
      const enabledNow = useUi.getState().crewNotificationTriggers;
      const claimed = [...claimedKeys].flatMap((key) => {
        const item = current.get(key);
        return item && isNeedsYouTriggerEnabled(item.kind, enabledNow) ? [item] : [];
      });
      if (stopped || claimed.length === 0) return;
      if (claimed.length >= 3) {
        const notice = groupNoticeOf(claimed);
        raise(notice.title, notice.lines, "orbyn-crew", NEEDS_YOU_INBOX);
        return;
      }
      for (const item of claimed) {
        const notice = noticeOf(item);
        raise(notice.title, notice.lines, `orbyn-crew:${item.kind}:${item.id}`, notice.target);
      }
    };

    /** Buffers the items this session has not offered yet; the first one starts the window. */
    const offer = (items: NeedsYouItem[]) => {
      const triggers = useUi.getState().crewNotificationTriggers;
      // Each successful read replaces the waiting list. A later wait may
      // reuse a task id, but the notify endpoint only accepts kind and id.
      current.clear();
      buffered.clear();
      let opened = false;
      for (const item of items) {
        if (!isNeedsYouTriggerEnabled(item.kind, triggers)) continue;
        const key = keyOf(item);
        current.set(key, item);
        if (asked.has(key)) continue;
        buffered.set(key, { item, ref: { kind: item.kind, id: item.id } });
        opened = true;
      }
      if (opened && flushTimer === undefined) {
        flushTimer = setTimeout(() => void flush(), CREW_NOTIFY_WINDOW_MS);
      }
    };

    const unsubscribeSnapshot = subscribeNeedsYouSnapshot((list) => {
      if (!stopped) offer(list.items);
    });

    const poll = async (): Promise<boolean> => {
      if (stopped) return false;
      // When `useNeedsYou` is actively mounted in a visible window, it polls `/api/crew/needs-you`
      // and broadcasts each snapshot to `subscribeNeedsYouSnapshot`; skip firing a redundant GET.
      if (hasActiveNeedsYouSubscriber()) {
        const recent = getRecentNeedsYouSnapshot(CREW_NOTIFY_POLL_MS);
        if (recent && !stopped) offer(recent.items);
        return true;
      }
      try {
        // Cache hits do not broadcast. New reads only count through the
        // subscription, which excludes responses invalidated while in flight.
        const cached = getRecentNeedsYouSnapshot(NEEDS_YOU_REUSE_MS);
        if (cached) offer(cached.items);
        else await fetchNeedsYouList(abort.signal);
      } catch (failure) {
        if (failure instanceof ApiFailure && failure.status === 404) {
          // No notify routes in this service: nothing is read, said or retried.
          stopped = true;
          return false;
        }
        // Any other failed read is ignored; the next poll tries again.
      }
      return !stopped;
    };

    const stopPoll = startVisibilityTimeoutPoll({
      initialDelayMs: CREW_NOTIFY_FIRST_POLL_MS,
      intervalMs: CREW_NOTIFY_POLL_MS,
      onTick: poll,
    });
    return () => {
      stopped = true;
      abort.abort();
      stopPoll();
      unsubscribeSnapshot();
      if (flushTimer !== undefined) clearTimeout(flushTimer);
    };
  }, [enabled, preview]);
}
