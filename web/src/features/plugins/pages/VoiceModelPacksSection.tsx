import { Download } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { api } from "../../../api/client";
import type { VoiceModelPackStatus } from "../../../api/types";
import { Button } from "../../../ui/controls";
import { StatusPill } from "../../../ui/native";
import { useRetryRecoveryFocus } from "../ui/useRetryRecoveryFocus";

const SMART_TURN_PACK_ID = "smart-turn-v3-int8";
const errMsg = (e: unknown, fallback: string) => (e instanceof Error && e.message ? e.message : fallback);

export function VoiceModelPacksSection() {
  const [packs, setPacks] = useState<VoiceModelPackStatus[] | null>(null);
  const [detector, setDetector] = useState<string | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [packsRefreshing, setPacksRefreshing] = useState(false);
  const [downloadingId, setDownloadingId] = useState<string | null>(null);
  const [downloadError, setDownloadError] = useState<string | null>(null);
  const sectionRef = useRef<HTMLElement>(null);
  const headingRef = useRef<HTMLHeadingElement>(null);
  const downloadBtnRefs = useRef(new Map<string, HTMLButtonElement>());
  const pendingFocusRef = useRef<{ fallbackIds: string[] } | null>(null);

  const loadPacks = useCallback(async (signal?: AbortSignal) => {
    setPacksRefreshing(true);
    try {
      const res = await api.voiceModels(signal);
      if (signal?.aborted) return;
      setLoadError(null);
      setPacks(res.packs);
      setDetector(res.active_turn_detector);
    } catch (e) {
      if (!signal?.aborted) setLoadError(errMsg(e, "Couldn’t load local voice packs."));
    } finally {
      if (!signal?.aborted) setPacksRefreshing(false);
    }
  }, []);

  const packsRetry = useRetryRecoveryFocus({ isError: Boolean(loadError), refreshing: packsRefreshing, containerRef: sectionRef, fallbackRef: headingRef });

  useEffect(() => {
    const ac = new AbortController();
    void loadPacks(ac.signal);
    return () => ac.abort();
  }, [loadPacks]);

  const optionalPacks = (packs ?? []).filter((p) => !p.required).sort((a, b) => (a.id === SMART_TURN_PACK_ID ? -1 : b.id === SMART_TURN_PACK_ID ? 1 : 0));

  useEffect(() => {
    const pending = pendingFocusRef.current;
    if (!pending || downloadingId !== null) return;
    pendingFocusRef.current = null;
    for (const id of pending.fallbackIds) {
      const nextBtn = downloadBtnRefs.current.get(id);
      if (nextBtn && !nextBtn.disabled) {
        nextBtn.focus();
        return;
      }
    }
    document.querySelector<HTMLElement>("[data-page-title]")?.focus();
  }, [packs, downloadingId]);

  const handleDownload = async (packId: string) => {
    const active = document.activeElement;
    const btn = downloadBtnRefs.current.get(packId);
    const hadFocus = !active || active === document.body || active === document.documentElement || active === btn;
    const currentIndex = optionalPacks.findIndex((p) => p.id === packId);
    const fallbackIds = [
      ...optionalPacks.slice(currentIndex + 1).filter((p) => !p.installed).map((p) => p.id),
      ...optionalPacks.slice(0, Math.max(0, currentIndex)).filter((p) => !p.installed).map((p) => p.id),
    ];
    setDownloadingId(packId);
    setDownloadError(null);
    try {
      const res = await api.downloadVoiceModel(packId);
      const nowActive = document.activeElement;
      const stillHere = !nowActive || nowActive === document.body || nowActive === document.documentElement || nowActive === btn;
      if (hadFocus && stillHere && res.packs.some((p) => p.id === packId && p.installed)) {
        pendingFocusRef.current = { fallbackIds };
      }
      setPacks(res.packs);
      setDetector(res.active_turn_detector);
    } catch (e) {
      const nowActive = document.activeElement;
      if (hadFocus && (!nowActive || nowActive === document.body || nowActive === document.documentElement)) {
        pendingFocusRef.current = { fallbackIds: [packId] };
      }
      setDownloadError(errMsg(e, "Voice pack download failed."));
    } finally {
      setDownloadingId(null);
    }
  };

  const detectorLabel = detector === "smart_turn_v3_onnx" ? "Turn detector: Smart Turn v3" : detector === "heuristic" ? "Turn detector: Heuristic" : loadError ? "Turn detector: Unavailable" : "Turn detector: Checking…";
  const detectorTone = detector === "smart_turn_v3_onnx" ? "done" : loadError && detector === null ? "failed" : "idle";

  return (
    <section ref={sectionRef} className="plugins-detail-card" aria-label="Optional local voice packs">
      <div className="plugins-card-head"><h2 ref={headingRef} tabIndex={-1}>Optional local voice packs</h2><StatusPill tone={detectorTone} label={detectorLabel} /></div>
      {loadError ? <div className="plugins-banner plugins-banner-err" role="alert"><span>{loadError}</span><Button small {...packsRetry.buttonProps("local voice packs", loadPacks)} /></div> : null}
      {downloadError ? <div className="plugins-banner plugins-banner-err" role="alert"><span>{downloadError}</span></div> : null}
      {packs === null && !loadError ? <p className="field-hint">Checking installed voice packs…</p> : null}
      {optionalPacks.map((pack) => {
        const title = pack.id === SMART_TURN_PACK_ID ? `Smart Turn v3 (~${pack.approx_size_mb} MB)` : `${pack.name} (~${pack.approx_size_mb} MB)`;
        const busy = downloadingId === pack.id;
        return (
          <div key={pack.id} className="plugins-grant-row">
            <div><strong>{title}</strong><p className="field-hint">{pack.description}</p></div>
            <div className="plugins-grant-actions">
              <StatusPill tone={pack.installed ? "done" : "idle"} label={pack.installed ? "Installed" : "Available"} />
              {!pack.installed ? (
                <Button
                  ref={(node) => {
                    if (node) downloadBtnRefs.current.set(pack.id, node);
                    else downloadBtnRefs.current.delete(pack.id);
                  }}
                  small
                  tone="primary"
                  icon={<Download size={13} aria-hidden />}
                  busy={busy}
                  disabled={downloadingId !== null}
                  aria-label={busy ? `Downloading… ${title}` : `Download ${title}`}
                  onClick={() => void handleDownload(pack.id)}
                >
                  {busy ? "Downloading…" : "Download"}
                </Button>
              ) : null}
            </div>
          </div>
        );
      })}
    </section>
  );
}
