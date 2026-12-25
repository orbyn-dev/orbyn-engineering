import { Download } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { api } from "../../../api/client";
import type { VoiceModelPackStatus } from "../../../api/types";
import { Button } from "../../../ui/controls";
import { StatusPill } from "../../../ui/native";

const SMART_TURN_PACK_ID = "smart-turn-v3-int8";
const errMsg = (e: unknown, fallback: string) => (e instanceof Error && e.message ? e.message : fallback);

export function VoiceModelPacksSection() {
  const [packs, setPacks] = useState<VoiceModelPackStatus[] | null>(null);
  const [detector, setDetector] = useState<string | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [downloadingId, setDownloadingId] = useState<string | null>(null);
  const [downloadError, setDownloadError] = useState<string | null>(null);

  const loadPacks = useCallback(async (signal?: AbortSignal) => {
    setLoadError(null);
    try {
      const res = await api.voiceModels(signal);
      if (signal?.aborted) return;
      setPacks(res.packs);
      setDetector(res.active_turn_detector);
    } catch (e) {
      if (!signal?.aborted) setLoadError(errMsg(e, "Couldn’t load local voice packs."));
    }
  }, []);

  useEffect(() => {
    const ac = new AbortController();
    void loadPacks(ac.signal);
    return () => ac.abort();
  }, [loadPacks]);

  const handleDownload = async (packId: string) => {
    setDownloadingId(packId);
    setDownloadError(null);
    try {
      const res = await api.downloadVoiceModel(packId);
      setPacks(res.packs);
      setDetector(res.active_turn_detector);
    } catch (e) {
      setDownloadError(errMsg(e, "Voice pack download failed."));
    } finally {
      setDownloadingId(null);
    }
  };

  const optionalPacks = (packs ?? []).filter((p) => !p.required).sort((a, b) => (a.id === SMART_TURN_PACK_ID ? -1 : b.id === SMART_TURN_PACK_ID ? 1 : 0));
  const detectorLabel = detector === "smart_turn_v3_onnx" ? "Turn detector: Smart Turn v3" : detector === "heuristic" ? "Turn detector: Heuristic" : loadError ? "Turn detector: Unavailable" : "Turn detector: Checking…";
  const detectorTone = detector === "smart_turn_v3_onnx" ? "done" : loadError && detector === null ? "failed" : "idle";

  return (
    <section className="plugins-detail-card" aria-label="Optional local voice packs">
      <div className="plugins-card-head"><h2>Optional local voice packs</h2><StatusPill tone={detectorTone} label={detectorLabel} /></div>
      {loadError ? <div className="plugins-banner plugins-banner-err" role="alert"><span>{loadError}</span><Button small onClick={() => void loadPacks()}>Retry</Button></div> : null}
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
              {!pack.installed ? <Button small tone="primary" icon={<Download size={13} aria-hidden />} busy={busy} disabled={downloadingId !== null} aria-label={`Download ${title}`} onClick={() => void handleDownload(pack.id)}>{busy ? "Downloading…" : "Download"}</Button> : null}
            </div>
          </div>
        );
      })}
    </section>
  );
}
