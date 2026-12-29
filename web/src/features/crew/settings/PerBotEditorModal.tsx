import { useId, useMemo, useState } from "react";
import { api } from "../../../api/client";
import type { EngineModels, ModelInfo } from "../../../api/types";
import type { BotSelectionView } from "../../../generated/BotSelectionView";
import { useAsync } from "../../../lib/useAsync";
import { navigate } from "../../../product/state/route";
import { useUi, type BotEditorPrefs } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { CURATED_VOICE_PRESETS } from "../../../product/voice/voiceCatalog";
import { Dialog } from "../../../ui/Dialog";
import { NativeButton, NativeSelect } from "../../../ui/native";
import { BotAvatarPicker, normalizeBotSilhouette, resolveBotColor } from "../bot-faces";
import { toCanonicalBotRole } from "../home/botRole";
import { toWireProvider } from "../home/crewProfileCodec";
import { defaultEffortForModel, type CrewRoleConfig } from "../home/crewProfileStore";
import { CrewModelPicker } from "../home/picker/CrewModelPicker";
import { reviewerOnlyBlockedReason } from "../home/picker/crewModelPickerModel";
import { CrewEffortSelect } from "../home/selection/CrewEffortSelect";
import type { CrewSelectionEffortOverrides } from "../home/selection/crewSelection";
import "./perBotEditor.css";

const LIVE_VOICE_PREFS_KEY = "orbyn.voice.duplex.prefs";
const DEFAULT_BOT_PREFS: BotEditorPrefs = { systemInstructions: "", voiceName: "sage", voiceSpeed: 1.0, voiceLanguage: "auto", permissionMode: "inherit", attachedRoutines: [] };
const VOICE_LANGUAGE_OPTIONS = [{ value: "auto", label: "Auto-detect" }, { value: "en", label: "English" }, { value: "vi", label: "Vietnamese" }, { value: "ja", label: "Japanese" }, { value: "es", label: "Spanish" }, { value: "fr", label: "French" }, { value: "de", label: "German" }, { value: "ko", label: "Korean" }, { value: "zh", label: "Chinese" }] as const;
const readLiveVoicePrefs = (): { voiceId?: string; speed?: number; language?: string } => { try { const p = JSON.parse(window.localStorage.getItem(LIVE_VOICE_PREFS_KEY) || "null") as Record<string, unknown> | null; return p && typeof p === "object" ? { voiceId: typeof p.voiceId === "string" ? p.voiceId : undefined, speed: typeof p.speed === "number" && Number.isFinite(p.speed) ? p.speed : undefined, language: typeof p.language === "string" ? p.language : undefined } : {}; } catch { return {}; } };
const publishLiveVoicePrefs = (prefs: { voiceId: string; speed: number; language: string }) => { try { window.localStorage.setItem(LIVE_VOICE_PREFS_KEY, JSON.stringify(prefs)); } catch { /* ignore */ } window.dispatchEvent(new CustomEvent("orbyn:live-voice-prefs", { detail: prefs })); };

export interface PerBotEditorModalProps {
  role: CrewRoleConfig; providerChoices: readonly string[]; byEngine: Record<string, EngineModels>;
  liveModelsFor: (provider: string) => readonly ModelInfo[] | undefined;
  selectionView?: BotSelectionView; selectionEfforts?: CrewSelectionEffortOverrides;
  onUpdateRole: (id: string, patch: Partial<CrewRoleConfig>) => void; onEffortChange?: (id: string, effortId: string | null) => void; onClose: () => void;
}

/** Per-Bot Editor modal: buffers avatar (including Shades), model, effort, and voice preferences until Save. */
export function PerBotEditorModal({ role, providerChoices, byEngine, liveModelsFor, selectionView, selectionEfforts, onUpdateRole, onEffortChange, onClose }: PerBotEditorModalProps) {
  const savedMap = useUi((state) => state.botCustomizations);
  const setPrefs = useUi((state) => state.setPrefs);
  const engines = useWorkspace((state) => state.engines.data);
  const isChief = role.id === "chief" || role.role === "chief";
  const existing = savedMap[role.id] ?? DEFAULT_BOT_PREFS;
  const initialLive = useMemo(() => (isChief ? readLiveVoicePrefs() : {}), [isChief]);
  const [draftRole, setDraftRole] = useState<CrewRoleConfig>(() => ({ ...role, savedFace: role.savedFace ? { ...role.savedFace } : undefined }));
  const [dirtyRole, setDirtyRole] = useState(false);
  const [draftEffortId, setDraftEffortId] = useState<string | null | undefined>(() => (selectionEfforts && role.id in selectionEfforts ? selectionEfforts[role.id] : undefined));
  const [dirtyEffort, setDirtyEffort] = useState(false);
  const initVoice = initialLive.voiceId ?? existing.voiceName, initSpeed = initialLive.speed ?? existing.voiceSpeed, initLang = initialLive.language ?? existing.voiceLanguage;
  const [voiceName, setVoiceName] = useState(initVoice), [voiceSpeed, setVoiceSpeed] = useState(initSpeed), [voiceLanguage, setVoiceLanguage] = useState(initLang);
  const voiceCatalogRes = useAsync("per-bot-voice-catalog", (signal) => (typeof api.voiceCatalog === "function" ? api.voiceCatalog(signal) : Promise.resolve({ voices: [] })), { keep: true });
  const voiceOptions = useMemo(() => {
    const live = voiceCatalogRes.data?.voices;
    const mapped = (Array.isArray(live) && live.length > 0 ? live : CURATED_VOICE_PRESETS).map((e) => ({ value: e.id, label: e.tagline ? `${e.name} — ${e.tagline}` : e.name }));
    const trimmed = voiceName.trim();
    return trimmed && !mapped.some((o) => o.value === trimmed) ? [...mapped, { value: trimmed, label: `${trimmed.charAt(0).toUpperCase() + trimmed.slice(1)} (custom)` }] : mapped;
  }, [voiceCatalogRes.data, voiceName]);
  const speedId = useId();
  const roleLabel = draftRole.name || draftRole.role;
  const canonicalRole = toCanonicalBotRole(draftRole.role);
  const roleShape = normalizeBotSilhouette(draftRole.savedFace?.face_shape, canonicalRole);
  const roleColor = resolveBotColor(draftRole.savedFace?.face_color, canonicalRole);
  const providerOptions = providerChoices.includes(draftRole.provider) ? providerChoices : [draftRole.provider, ...providerChoices];
  const providerBlockReason = reviewerOnlyBlockedReason(engines, draftRole.provider, draftRole.role);
  const patchDraftRole = (_id: string, patch: Partial<CrewRoleConfig>) => { setDraftRole((prev) => ({ ...prev, ...patch })); setDirtyRole(true); };
  const saveAndClose = () => {
    if (providerBlockReason) return;
    if (dirtyRole) onUpdateRole(role.id, { provider: draftRole.provider, model: draftRole.model, effort: draftRole.effort, faceStyle: draftRole.faceStyle, savedFace: draftRole.savedFace, sunglasses: draftRole.sunglasses });
    if (dirtyEffort && onEffortChange) onEffortChange(role.id, draftEffortId ?? null);
    const voiceChanged = voiceName !== initVoice || voiceSpeed !== initSpeed || voiceLanguage !== initLang;
    if (voiceChanged) {
      if (isChief) publishLiveVoicePrefs({ voiceId: voiceName, speed: voiceSpeed, language: voiceLanguage });
      setPrefs({ botCustomizations: { ...savedMap, [role.id]: { ...existing, voiceName, voiceSpeed, voiceLanguage } } });
    }
    onClose();
  };

  return (
    <Dialog title={`Per-Bot Editor · ${roleLabel}`} className="per-bot-dialog" data-per-bot-editor="true" showClose onClose={onClose}
      footer={<><NativeButton size="sm" variant="ghost" onClick={onClose}>Cancel</NativeButton><NativeButton size="sm" variant="primary" disabled={Boolean(providerBlockReason)} onClick={saveAndClose}>Save bot</NativeButton></>}>
      <div className="per-bot-editor-body">
        <section className="per-bot-section" aria-label="Avatar">
          <h3>Avatar</h3>
          <BotAvatarPicker role={canonicalRole} botName={roleLabel} shape={roleShape} color={roleColor.id ?? roleColor.bg} faceStyle={draftRole.faceStyle} sunglasses={draftRole.sunglasses === true} animated={false}
            onChange={({ face_shape, face_color, faceStyle }) => patchDraftRole(role.id, { ...(faceStyle ? { faceStyle } : {}), savedFace: { face_shape, face_color } })}
            onStyleChange={(faceStyle) => patchDraftRole(role.id, { faceStyle })}
            onSunglassesChange={(sunglasses) => patchDraftRole(role.id, { sunglasses })} />
        </section>
        <section className="per-bot-section per-bot-grid2" aria-label="Model and effort">
          <div className="per-bot-field">
            <span className="per-bot-label">Model</span>
            <CrewModelPicker provider={draftRole.provider} model={draftRole.model} providerOptions={providerOptions} liveModelsFor={liveModelsFor} ariaLabel={`Editor model for ${roleLabel}`} roleType={draftRole.role} wrapperClassName="crew-model-combo" compact
              onSelect={(p, m) => patchDraftRole(role.id, { provider: p, model: m, effort: defaultEffortForModel(p, m, draftRole.effort, byEngine[toWireProvider(p)]) })} />
            {providerBlockReason ? <p className="field-error" role="alert">{providerBlockReason}</p> : null}
          </div>
          <div className="per-bot-field">
            <span className="per-bot-label">Effort</span>
            <CrewEffortSelect role={draftRole} view={dirtyRole ? undefined : selectionView} overrides={draftEffortId !== undefined ? { ...selectionEfforts, [role.id]: draftEffortId } : selectionEfforts} byEngine={byEngine} liveModelsFor={liveModelsFor} className="crew-table-select" ariaLabel={`Editor effort for ${roleLabel}`} onUpdateRole={patchDraftRole} onEffortChange={(_id, effortId) => { setDraftEffortId(effortId); setDirtyEffort(true); }} selectionEnabled={selectionView !== undefined} />
          </div>
        </section>
        <section className="per-bot-section" aria-label="Voice preferences">
          <h3>Voice &amp; speech</h3>
          <p className="crew-setting-desc">{isChief ? "Synced directly with Live Voice calls and Streaming Voice." : "Saved voice default for this bot (live calls use Chief of Staff’s voice)."}</p>
          <div className="per-bot-grid3">
            <div className="per-bot-field"><span className="per-bot-label">Voice</span><NativeSelect ariaLabel={`Voice for ${roleLabel}`} value={voiceName} options={voiceOptions} onChange={setVoiceName} /></div>
            <div className="per-bot-field"><label htmlFor={speedId} className="per-bot-label">Speed ({voiceSpeed.toFixed(2).replace(/0$/, "")}x)</label><input id={speedId} type="range" min={0.75} max={1.5} step={0.05} aria-label={`Voice speed for ${roleLabel}`} value={voiceSpeed} onChange={(e) => setVoiceSpeed(Number(e.target.value))} /></div>
            <div className="per-bot-field"><span className="per-bot-label">Language</span><NativeSelect ariaLabel={`Voice language for ${roleLabel}`} value={voiceLanguage} options={VOICE_LANGUAGE_OPTIONS} onChange={setVoiceLanguage} /></div>
          </div>
        </section>
        <section className="per-bot-section" aria-label="Permissions and routines">
          <div className="per-bot-section-head"><span>Workspace access &amp; routines</span><NativeButton size="sm" variant="secondary" onClick={() => { onClose(); navigate({ name: "settings", section: "safety" }); }}>Permissions &amp; Safety</NativeButton><NativeButton size="sm" variant="secondary" onClick={() => { onClose(); navigate({ name: "tasks" }); }}>Create a routine</NativeButton></div>
        </section>
      </div>
    </Dialog>
  );
}
