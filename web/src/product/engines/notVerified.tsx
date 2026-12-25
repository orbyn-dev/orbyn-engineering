import { useEffect, useState } from "react";
import "../../styles/model-picker.css";
import { request } from "../../api/client";
import type { EngineStatus } from "../../api/types";
import type { ProviderList } from "../../generated/ProviderList";

/**
 * The ids the service's provider list labels Not verified. Read only while an ACP engine is listed; a failed read leaves the
 * set empty, so the word is never drawn on a guess. Shared by the engine picker, the Welcome page and the thread header.
 */
export function useNotVerified(engines: readonly EngineStatus[]): ReadonlySet<string> {
  const wanted = engines.some((engine) => engine.tier === "acp");
  const [ids, setIds] = useState<ReadonlySet<string>>(() => new Set());
  useEffect(() => {
    if (!wanted) return;
    const controller = new AbortController();
    request<ProviderList>("GET", "/api/providers", undefined, controller.signal)
      .then((list) => setIds(new Set(list.providers.filter((entry) => entry.labels.includes("not_verified")).map((entry) => entry.id))))
      .catch(() => undefined);
    return () => controller.abort();
  }, [wanted]);
  return ids;
}

/** The word beside an engine's name, after Unmanaged: a pill with the picker's words. */
export function NotVerifiedLabel({ show, id }: { show: boolean; id?: string }) {
  return show ? <span id={id} className="pill not-verified-label">Not verified</span> : null;
}

/** The id the picker group's `aria-describedby` points at, so the word reaches a screen reader though the heading is hidden from it. */
export const notVerifiedId = (engine: string): string => `not-verified-${engine}`;
