import { ArrowUp } from "lucide-react";
import { ComposerDictateButton, ComposerStartVoiceButton } from "../../../voice";

export interface DraftComposerActionsProps {
  scopeId: string; showVoiceStart: boolean; dictateDisabled: boolean; voiceStartDisabled?: boolean;
  pasteBlocked: boolean; sendDisabled: boolean;
  onInsertTranscript: (text: string) => void;
  onStartVoice?: () => void | Promise<void>;
}

/** Right-side DraftView actions: Dictate (⌘D) + Start voice chat waveform morphing into ↑ Send. */
export function DraftComposerActions({ scopeId, showVoiceStart, dictateDisabled, voiceStartDisabled = false, pasteBlocked, sendDisabled, onInsertTranscript, onStartVoice }: DraftComposerActionsProps) {
  return (
    <span className="draft-composer-actions">
      <ComposerDictateButton threadId={scopeId} disabled={dictateDisabled} onInsertTranscript={onInsertTranscript} />
      {showVoiceStart ? <ComposerStartVoiceButton disabled={dictateDisabled || voiceStartDisabled} onStartCall={onStartVoice} /> : (
        <button type="submit" className="send-btn" data-composer-action="send" aria-label={pasteBlocked ? "Send blocked until keys reviewed" : "Send"} title={pasteBlocked ? "Review keys before sending" : undefined} disabled={sendDisabled}><ArrowUp size={16} aria-hidden /></button>
      )}
    </span>
  );
}
