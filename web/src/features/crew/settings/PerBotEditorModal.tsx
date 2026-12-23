import { useId, useState } from "react";
import { request } from "../../../api/client";
import type { EngineModels, ModelInfo, ScheduledTask } from "../../../api/types";
import type { BotSelectionView } from "../../../generated/BotSelectionView";
import { useAsync } from "../../../lib/useAsync";
import { navigate } from "../../../product/state/route";
import { useUi, type BotEditorPrefs, type BotPermissionMode } from "../../../product/state/ui";
import { Dialog } from "../../../ui/Dialog";
import { NativeButton, NativeSelect, ToggleSwitch } from "../../../ui/native";
import { BotAvatarPicker, normalizeBotSilhouette, resolveBotColor } from "../bot-faces";
import { toCanonicalBotRole } from "../home/botRole";
import { toWireProvider } from "../home/crewProfileCodec";
import { defaultEffortForModel, type CrewRoleConfig } from "../home/crewProfileStore";
import { CrewModelPicker } from "../home/picker/CrewModelPicker";
import { CrewEffortSelect } from "../home/selection/CrewEffortSelect";
import type { CrewSelectionEffortOverrides } from "../home/selection/crewSelection";
import "./perBotEditor.css";

const DEFAULT_BOT_PREFS: BotEditorPrefs = { systemInstructions: "", voiceName: "sage", voiceSpeed: 1.0, voiceLanguage: "auto", permissionMode: "inherit", attachedRoutines: [] };
const VOICE_OPTIONS = [{ value: "sage", label: "Sage — Warm & calm" }, { value: "cove", label: "Cove — Crisp & clear" }, { value: "juniper", label: "Juniper — Bright & steady" }, { value: "ember", label: "Ember — Low & focused" }, { value: "vale", label: "Vale — Neutral studio" }, { value: "breeze", label: "Breeze — Light & fast" }] as const;
const VOICE_LANGUAGE_OPTIONS = [{ value: "auto", label: "Auto-detect" }, { value: "en", label: "English" }, { value: "es", label: "Español" }, { value: "fr", label: "Français" }, { value: "de", label: "Deutsch" }, { value: "ja", label: "日本語" }, { value: "zh", label: "中文" }, { value: "vi", label: "Tiếng Việt" }, { value: "ko", label: "한국어" }] as const;
const PERMISSION_OPTIONS: readonly { value: BotPermissionMode; label: string }[] = [{ value: "inherit", label: "Inherit workspace default" }, { value: "supervised", label: "Supervised" }, { value: "auto_edits", label: "Auto-accept edits" }, { value: "auto", label: "Auto" }, { value: "full_access", label: "Full access" }];

export interface PerBotEditorModalProps {
  role: CrewRoleConfig; providerChoices: readonly string[]; byEngine: Record<string, EngineModels>;
  liveModelsFor: (provider: string) => readonly ModelInfo[] | undefined;
  selectionView?: BotSelectionView; selectionEfforts?: CrewSelectionEffortOverrides;
  onUpdateRole: (id: string, patch: Partial<CrewRoleConfig>) => void; onEffortChange?: (id: string, effortId: string | null) => void; onClose: () => void;
}

/** Per-Bot Editor modal: avatar, system instructions, model & effort, voice, permissions, and routines. */
export function PerBotEditorModal({ role, providerChoices, byEngine, liveModelsFor, selectionView, selectionEfforts, onUpdateRole, onEffortChange, onClose }: PerBotEditorModalProps) {
  const savedMap = useUi((state) => state.botCustomizations);
  const setPrefs = useUi((state) => state.setPrefs);
  const existing = savedMap[role.id] ?? DEFAULT_BOT_PREFS;
  const [instructions, setInstructions] = useState(existing.systemInstructions);
  const [voiceName, setVoiceName] = useState(existing.voiceName);
  const [voiceSpeed, setVoiceSpeed] = useState(existing.voiceSpeed);
  const [voiceLanguage, setVoiceLanguage] = useState(existing.voiceLanguage);
  const [permissionMode, setPermissionMode] = useState<BotPermissionMode>(existing.permissionMode);
  const [attachedRoutines, setAttachedRoutines] = useState<string[]>(existing.attachedRoutines);
  const [instructionsId, speedId] = [useId(), useId()];
  const tasks = useAsync("per-bot-routines", (signal) => request<ScheduledTask[]>("GET", "/api/tasks", undefined, signal), { keep: true });
  const roleLabel = role.name || role.role;
  const canonicalRole = toCanonicalBotRole(role.role);
  const roleShape = normalizeBotSilhouette(role.savedFace?.face_shape, canonicalRole);
  const roleColor = resolveBotColor(role.savedFace?.face_color, canonicalRole);
  const providerOptions = providerChoices.includes(role.provider) ? providerChoices : [role.provider, ...providerChoices];
  const toggleRoutine = (taskId: string, on: boolean) => setAttachedRoutines((prev) => (on ? [...new Set([...prev, taskId])] : prev.filter((id) => id !== taskId)));
  const saveAndClose = () => {
    setPrefs({ botCustomizations: { ...savedMap, [role.id]: { systemInstructions: instructions.trim(), voiceName, voiceSpeed, voiceLanguage, permissionMode, attachedRoutines } } });
    onClose();
  };

  return (
    <Dialog title={`Per-Bot Editor · ${roleLabel}`} className="per-bot-dialog" data-per-bot-editor="true" showClose onClose={onClose}
      footer={<><NativeButton size="sm" variant="ghost" onClick={onClose}>Cancel</NativeButton><NativeButton size="sm" variant="primary" onClick={saveAndClose}>Save bot</NativeButton></>}>
      <div className="per-bot-editor-body">
        <section className="per-bot-section" aria-label="Avatar">
          <h3>Avatar</h3>
          <BotAvatarPicker role={canonicalRole} botName={roleLabel} shape={roleShape} color={roleColor.id ?? roleColor.bg} faceStyle={role.faceStyle} animated={false}
            onChange={({ face_shape, face_color, faceStyle }) => onUpdateRole(role.id, { ...(faceStyle ? { faceStyle } : {}), savedFace: { face_shape, face_color } })}
            onStyleChange={(faceStyle) => onUpdateRole(role.id, { faceStyle })} />
        </section>
        <section className="per-bot-section" aria-label="System instructions">
          <label htmlFor={instructionsId} className="per-bot-label">System instructions &amp; personality</label>
          <textarea id={instructionsId} className="per-bot-textarea" rows={3} placeholder="e.g. Keep diffs focused, explain trade-offs briefly, and run targeted tests before handoff." value={instructions} onChange={(e) => setInstructions(e.target.value)} />
        </section>
        <section className="per-bot-section per-bot-grid2" aria-label="Model and effort">
          <div className="per-bot-field">
            <span className="per-bot-label">Model</span>
            <CrewModelPicker provider={role.provider} model={role.model} providerOptions={providerOptions} liveModelsFor={liveModelsFor} ariaLabel={`Editor model for ${roleLabel}`} wrapperClassName="crew-model-combo" compact
              onSelect={(p, m) => onUpdateRole(role.id, { provider: p, model: m, effort: defaultEffortForModel(p, m, role.effort, byEngine[toWireProvider(p)]) })} />
          </div>
          <div className="per-bot-field">
            <span className="per-bot-label">Effort</span>
            <CrewEffortSelect role={role} view={selectionView} overrides={selectionEfforts} byEngine={byEngine} liveModelsFor={liveModelsFor} className="crew-table-select" ariaLabel={`Editor effort for ${roleLabel}`} onUpdateRole={onUpdateRole} onEffortChange={onEffortChange} selectionEnabled={selectionView !== undefined} />
          </div>
        </section>
        <section className="per-bot-section" aria-label="Voice preferences">
          <h3>Voice &amp; speech</h3>
          <div className="per-bot-grid3">
            <div className="per-bot-field"><span className="per-bot-label">Voice</span><NativeSelect ariaLabel={`Voice for ${roleLabel}`} value={voiceName} options={VOICE_OPTIONS} onChange={setVoiceName} /></div>
            <div className="per-bot-field"><label htmlFor={speedId} className="per-bot-label">Speed ({voiceSpeed.toFixed(2).replace(/0$/, "")}x)</label><input id={speedId} type="range" min={0.75} max={1.5} step={0.05} aria-label={`Voice speed for ${roleLabel}`} value={voiceSpeed} onChange={(e) => setVoiceSpeed(Number(e.target.value))} /></div>
            <div className="per-bot-field"><span className="per-bot-label">Language</span><NativeSelect ariaLabel={`Voice language for ${roleLabel}`} value={voiceLanguage} options={VOICE_LANGUAGE_OPTIONS} onChange={setVoiceLanguage} /></div>
          </div>
        </section>
        <section className="per-bot-section" aria-label="Per-bot permissions">
          <div className="per-bot-field"><span className="per-bot-label">Per-bot permissions</span><NativeSelect ariaLabel={`Permissions for ${roleLabel}`} value={permissionMode} options={PERMISSION_OPTIONS} onChange={(v) => setPermissionMode(v as BotPermissionMode)} /></div>
        </section>
        <section className="per-bot-section" aria-label="Attached routines">
          <div className="per-bot-section-head"><h3>Attached routines</h3><NativeButton size="sm" variant="secondary" onClick={() => { saveAndClose(); navigate({ name: "tasks" }); }}>Create a routine</NativeButton></div>
          {tasks.data && tasks.data.length > 0 ? (
            <div className="per-bot-routines-list">
              {tasks.data.map((task) => <div key={task.id} className="per-bot-routine-row"><span>{task.name}</span><ToggleSwitch className="crew-table-toggle" label={`Attach routine ${task.name}`} checked={attachedRoutines.includes(task.id)} onChange={(checked) => toggleRoutine(task.id, checked)} /></div>)}
            </div>
          ) : <p className="crew-setting-desc">No routines yet. Create a routine to run scheduled checks with {roleLabel}.</p>}
        </section>
      </div>
    </Dialog>
  );
}
