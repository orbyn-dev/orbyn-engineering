import { useCallback, useMemo, useRef, useState } from "react";
import { serviceSocketUrl } from "../../../../api/origin";
import { readToken } from "../../../../api/token";
import {
  matchesActiveLease,
  type WorkerPointerEvent,
  type WorkerPreviewFrame,
} from "../../../../ui/workerPreview/coordinateTransform";
import type { WorkerPreviewSubscribeParams } from "../../../../ui/workerPreview/WorkerPreviewTile";
import type { WorkerStripCard } from "./liveBoardModel";
import type { WorkerPreviewBinding } from "./WorkerStrip";

type WorkerStreamMessage =
  | { type: "frame"; frame: WorkerPreviewFrame }
  | { type: "pointer"; pointer: WorkerPointerEvent };

type LiveWorkerPreviewState = {
  frame: WorkerPreviewFrame | null;
  pointer: WorkerPointerEvent | null;
};

/**
 * Connects visual worker cards (`browser` / `guest_desktop`) with bound workspace leases
 * to `/ws/preview/{threadId}/{tabId}/worker` via WebSocket, enforcing lease isolation on
 * incoming frames and pointers and disconnecting automatically when hidden or unmounted.
 */
export function useWorkerPreviewBindings(
  threadId: string,
  workers: readonly WorkerStripCard[],
  stale: boolean,
): Readonly<Record<string, WorkerPreviewBinding>> {
  const [byBot, setByBot] = useState<Record<string, LiveWorkerPreviewState>>({});

  const createSubscribe = useCallback(
    (botId: string) =>
      ({ workspaceId, generation, surfaceId, mode }: WorkerPreviewSubscribeParams) => {
        if (stale || typeof WebSocket === "undefined") return;
        const token = readToken();
        const params = new URLSearchParams({ cadence: mode });
        if (token) params.set("token", token);
        const path = `/ws/preview/${encodeURIComponent(threadId)}/${encodeURIComponent(surfaceId)}/worker?${params.toString()}`;

        let socket: WebSocket;
        try {
          socket = new WebSocket(serviceSocketUrl(path));
        } catch {
          return;
        }

        let lastFrameSeq = 0;
        let lastPointerSeq = 0;
        const expected = { workspace_id: workspaceId, generation, surface_id: surfaceId };

        socket.onmessage = (event) => {
          let parsed: WorkerStreamMessage;
          try {
            parsed = JSON.parse(String(event.data)) as WorkerStreamMessage;
          } catch {
            return;
          }
          if (parsed.type === "frame" && parsed.frame?.meta) {
            if (
              !matchesActiveLease(expected, parsed.frame.meta) ||
              parsed.frame.meta.sequence <= lastFrameSeq
            ) {
              return;
            }
            lastFrameSeq = parsed.frame.meta.sequence;
            setByBot((prev) => ({
              ...prev,
              [botId]: {
                frame: parsed.frame,
                pointer: parsed.frame.meta.redacted ? null : (prev[botId]?.pointer ?? null),
              },
            }));
          } else if (parsed.type === "pointer" && parsed.pointer) {
            if (
              !matchesActiveLease(expected, parsed.pointer) ||
              parsed.pointer.sequence <= lastPointerSeq
            ) {
              return;
            }
            lastPointerSeq = parsed.pointer.sequence;
            setByBot((prev) => {
              const currentFrame = prev[botId]?.frame ?? null;
              if (currentFrame?.meta.redacted) {
                return prev;
              }
              return {
                ...prev,
                [botId]: {
                  frame: currentFrame,
                  pointer: parsed.pointer.phase === "clear" ? null : parsed.pointer,
                },
              };
            });
          }
        };

        return () => {
          socket.onmessage = null;
          socket.onclose = null;
          socket.onerror = null;
          try {
            socket.close();
          } catch {
            // Ignore close errors during teardown.
          }
        };
      },
    [threadId, stale],
  );

  const subscribeCacheRef = useRef<{
    key: string;
    map: Map<string, (params: WorkerPreviewSubscribeParams) => (() => void) | void>;
  }>({ key: "", map: new Map() });

  return useMemo(() => {
    const cacheKey = `${threadId}:${stale ? "1" : "0"}`;
    if (subscribeCacheRef.current.key !== cacheKey) {
      subscribeCacheRef.current = { key: cacheKey, map: new Map() };
    }
    const cache = subscribeCacheRef.current.map;
    const map: Record<string, WorkerPreviewBinding> = {};
    for (const worker of workers) {
      if (
        worker.mode === "code" ||
        !worker.workspaceId ||
        worker.generation === null ||
        !worker.previewTabId
      ) {
        continue;
      }
      let subscribe = cache.get(worker.botId);
      if (!subscribe) {
        subscribe = createSubscribe(worker.botId);
        cache.set(worker.botId, subscribe);
      }
      const live = byBot[worker.botId];
      map[worker.botId] = {
        frame: live?.frame ?? null,
        pointer: live?.pointer ?? null,
        subscribe,
      };
    }
    return map;
  }, [workers, byBot, createSubscribe, threadId, stale]);
}
