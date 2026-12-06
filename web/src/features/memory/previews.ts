export const MEMORY_FRAMES = ["t-memory", "t-memory-detail", "t-memory-forget", "t-memory-states"] as const;
export type MemoryFrameId = (typeof MEMORY_FRAMES)[number];

/**
 * Dev-only preview route (`#/preview/memory/<frame>` or `#/preview/memory?frame=<frame>`).
 * In production builds `__ORBYN_PREVIEWS__` is false so Vite drops the frame names and preview chunk.
 */
export function memoryPreviewRoute(hash: string): MemoryFrameId | null {
  if (!__ORBYN_PREVIEWS__) return null;
  const frames: readonly string[] = ["t-memory", "t-memory-detail", "t-memory-forget", "t-memory-states"];
  const pathMatch = /^#\/preview\/memory\/([a-z0-9-]+)(?:\?.*)?$/.exec(hash);
  if (pathMatch?.[1] && frames.includes(pathMatch[1])) return pathMatch[1] as MemoryFrameId;
  if (hash === "#/preview/memory" || hash.startsWith("#/preview/memory?")) {
    const query = hash.split("?")[1] ?? "";
    const frame = new URLSearchParams(query).get("frame") ?? "t-memory";
    return frames.includes(frame) ? (frame as MemoryFrameId) : "t-memory";
  }
  return null;
}
