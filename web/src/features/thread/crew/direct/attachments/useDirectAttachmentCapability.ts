/** W2's direct-attachment capability read for the chosen bot, with an optional test/preview override. */
import { useEffect, useState } from "react";
import { getDirectAttachmentCapabilities } from "./directAttachmentApi";
import type { DirectAttachmentCapabilities } from "./directAttachmentContract";

export function useDirectAttachmentCapability(
  threadId: string,
  botId: string,
  /** undefined fetches the route; null means unknown; an object is the explicit override. */
  override: DirectAttachmentCapabilities | null | undefined,
): DirectAttachmentCapabilities | null {
  const [capability, setCapability] = useState<DirectAttachmentCapabilities | null>(override ?? null);
  useEffect(() => {
    if (override !== undefined) {
      setCapability(override);
      return;
    }
    let cancelled = false;
    void getDirectAttachmentCapabilities(threadId, botId).then(
      (next) => { if (!cancelled) setCapability(next); },
      () => { if (!cancelled) setCapability(null); },
    );
    return () => { cancelled = true; };
  }, [override, botId, threadId]);
  return capability;
}
