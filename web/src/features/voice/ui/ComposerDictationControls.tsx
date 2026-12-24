import { Check, Mic, Square, X } from "lucide-react";
import { useCallback, useEffect, useId, useRef, type JSX, type PointerEvent as ReactPointerEvent } from "react";
import { useDictationStore } from "../state/dictationStore";
import { useLiveVoiceCallStore } from "../state/liveVoiceCallStore";
import { useVoiceStore } from "../state/voiceStore";
import "./voiceDuplex.css";

export const DICTATION_HOLD_MS = 300;
const LEVEL_BARS = [0, 1, 2, 3, 4] as const;

export const isMacPlatform = (): boolean =>
  typeof navigator !== "undefined" && /mac/i.test(navigator.platform || navigator.userAgent);

export const dictateShortcutInfo = (): { label: string; keys: readonly string[] } =>
  isMacPlatform() ? { label: "⌘D", keys: ["⌘", "D"] } : { label: "Ctrl+D", keys: ["Ctrl", "D"] };

export function matchesDictateShortcut(event: KeyboardEvent): boolean {
  if (event.isComposing || event.altKey || event.shiftKey) return false;
  if (event.key.toLowerCase() !== "d" && event.code !== "KeyD") return false;
  return isMacPlatform() ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey;
}

export interface ComposerDictateButtonProps {
  threadId: string;
  disabled?: boolean;
  onInsertTranscript: (text: string) => void;
}

/** Secondary mic button supporting tap (< 300ms) toggle, hold (>= 300ms) push-to-talk, and ⌘D / Ctrl+D. */
export function ComposerDictateButton({ threadId, disabled = false, onInsertTranscript }: ComposerDictateButtonProps): JSX.Element {
  const tooltipId = useId();
  const active = useDictationStore((s) => s.active && s.threadId === threadId);
  const mode = useDictationStore((s) => s.mode);
  const liveCallActive = useLiveVoiceCallStore((s) => s.active);
  const startDictation = useDictationStore((s) => s.startDictation);
  const promoteToHold = useDictationStore((s) => s.promoteToHold);
  const stopDictation = useDictationStore((s) => s.stopDictation);
  const effectiveDisabled = disabled || liveCallActive;

  const onInsertRef = useRef(onInsertTranscript);
  onInsertRef.current = onInsertTranscript;
  const disabledRef = useRef(effectiveDisabled);
  disabledRef.current = effectiveDisabled;

  const btnRef = useRef<HTMLButtonElement>(null);
  const pDownAt = useRef<number | null>(null);
  const pStopOnUp = useRef(false);
  const pTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const skipClick = useRef(false);
  const kDownAt = useRef<number | null>(null);
  const kIgnoreUp = useRef(false);
  const kTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  const clearTimer = useCallback((ref: { current: ReturnType<typeof setTimeout> | null }) => {
    if (ref.current !== null) { clearTimeout(ref.current); ref.current = null; }
  }, []);

  useEffect(() => {
    const finishPointer = (event: PointerEvent) => {
      if (pDownAt.current === null && !pStopOnUp.current) return;
      clearTimer(pTimer);
      const stopNow = pStopOnUp.current;
      const downAt = pDownAt.current;
      pDownAt.current = null;
      pStopOnUp.current = false;
      if (!(event.target instanceof Node && btnRef.current?.contains(event.target))) {
        skipClick.current = false;
      }
      if (stopNow || (downAt !== null && Date.now() - downAt >= DICTATION_HOLD_MS)) stopDictation(onInsertRef.current);
    };
    window.addEventListener("pointerup", finishPointer);
    window.addEventListener("pointercancel", finishPointer);
    return () => {
      clearTimer(pTimer);
      pDownAt.current = null;
      pStopOnUp.current = false;
      skipClick.current = false;
      window.removeEventListener("pointerup", finishPointer);
      window.removeEventListener("pointercancel", finishPointer);
    };
  }, [clearTimer, stopDictation, threadId]);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || disabledRef.current || !matchesDictateShortcut(event)) return;
      if (document.querySelector('dialog[open], [aria-modal="true"]')) return;
      const store = useDictationStore.getState();
      const dictationActiveHere = store.active && store.threadId === threadId;
      const composerFocused = document.activeElement?.closest(".composer") != null;
      if (!dictationActiveHere && !composerFocused) return;

      event.preventDefault();
      event.stopImmediatePropagation();
      if (event.repeat || kDownAt.current !== null || kIgnoreUp.current) return;
      if (dictationActiveHere) {
        kIgnoreUp.current = true;
        store.stopDictation(onInsertRef.current);
        return;
      }
      kIgnoreUp.current = false;
      kDownAt.current = Date.now();
      store.startDictation(threadId, "toggle");
      clearTimer(kTimer);
      kTimer.current = setTimeout(() => {
        kTimer.current = null;
        if (kDownAt.current !== null) useDictationStore.getState().promoteToHold();
      }, DICTATION_HOLD_MS);
    };
    const onKeyUp = (event: KeyboardEvent) => {
      if (event.key.toLowerCase() !== "d" && event.code !== "KeyD" && event.key !== "Meta" && event.key !== "Control") return;
      if (kIgnoreUp.current) { kIgnoreUp.current = false; return; }
      if (kDownAt.current === null) return;
      const elapsed = Date.now() - kDownAt.current;
      kDownAt.current = null;
      clearTimer(kTimer);
      if (elapsed >= DICTATION_HOLD_MS) useDictationStore.getState().stopDictation(onInsertRef.current);
    };
    const onBlur = () => {
      clearTimer(kTimer);
      if (kDownAt.current !== null) {
        kDownAt.current = null;
        if (useDictationStore.getState().mode === "hold") useDictationStore.getState().stopDictation(onInsertRef.current);
      }
      kIgnoreUp.current = false;
    };
    document.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("keyup", onKeyUp);
    window.addEventListener("blur", onBlur);
    return () => {
      clearTimer(kTimer);
      kDownAt.current = null;
      kIgnoreUp.current = false;
      document.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("keyup", onKeyUp);
      window.removeEventListener("blur", onBlur);
    };
  }, [clearTimer, threadId]);

  const shortcut = dictateShortcutInfo();
  const tooltipText = `Click or hold ${shortcut.label} to dictate`;
  const ariaLabel = active ? (mode === "hold" ? "Release to finish dictation" : "Stop dictation") : tooltipText;

  const handlePointerDown = (event: ReactPointerEvent<HTMLButtonElement>) => {
    if (effectiveDisabled || event.button !== 0) return;
    skipClick.current = true;
    if (active) { pStopOnUp.current = true; pDownAt.current = null; return; }
    pStopOnUp.current = false;
    pDownAt.current = Date.now();
    startDictation(threadId, "toggle");
    clearTimer(pTimer);
    pTimer.current = setTimeout(() => { pTimer.current = null; if (pDownAt.current !== null) promoteToHold(); }, DICTATION_HOLD_MS);
  };

  const handleClick = () => {
    if (skipClick.current) { skipClick.current = false; return; }
    if (effectiveDisabled) return;
    if (active) stopDictation(onInsertRef.current);
    else startDictation(threadId, "toggle");
  };

  return (
    <span className="dictate-btn-wrap">
      <button
        ref={btnRef}
        type="button" className="dictate-mic-btn" aria-label={ariaLabel} aria-pressed={active} aria-describedby={tooltipId}
        title={tooltipText} data-dictating={active ? "true" : "false"} data-dictate-mode={active ? mode : "idle"}
        data-testid="composer-dictate-btn" disabled={effectiveDisabled} onPointerDown={handlePointerDown} onClick={handleClick}
      >
        {active ? <Square size={11} fill="currentColor" aria-hidden /> : <Mic size={15} aria-hidden />}
      </button>
      <span id={tooltipId} className="dictate-tooltip" role="tooltip">
        <span>Click or hold</span>
        <span className="dictate-kbd-group" aria-hidden="true">
          {shortcut.keys.map((key) => <kbd key={key} className="dictate-kbd">{key}</kbd>)}
        </span>
        <span>to dictate</span>
      </span>
    </span>
  );
}

export interface ComposerDictationBarProps {
  threadId: string;
  onInsertTranscript: (text: string) => void;
}

/** Calm inline audio level bars + live interim transcript rendered inside the composer box while dictating. */
export function ComposerDictationBar({ threadId, onInsertTranscript }: ComposerDictationBarProps): JSX.Element | null {
  const active = useDictationStore((s) => s.active && s.threadId === threadId);
  const mode = useDictationStore((s) => s.mode);
  const interimText = useDictationStore((s) => s.interimText);
  const dictationError = useDictationStore((s) => s.error);
  const usedVoiceStore = useDictationStore((s) => s.usedVoiceStore);
  const stopDictation = useDictationStore((s) => s.stopDictation);
  const cancelDictation = useDictationStore((s) => s.cancelDictation);
  const liveCallActive = useLiveVoiceCallStore((s) => s.active);
  const voicePartial = useVoiceStore((s) => s.partialText);
  const voiceFinal = useVoiceStore((s) => s.finalText);
  const voiceError = useVoiceStore((s) => s.error);
  const vadActive = useVoiceStore((s) => s.vadActive);

  if (!active || liveCallActive) return null;
  const shortcut = dictateShortcutInfo();
  const displayError = dictationError || (usedVoiceStore ? voiceError : null);
  const transcript = interimText.trim() || (usedVoiceStore ? voicePartial.trim() || voiceFinal.trim() : "");
  const hint = mode === "hold" ? `Release ${shortcut.label} to insert…` : `Listening… tap mic or ${shortcut.label} to insert`;

  return (
    <div className="dictate-inline-bar" role="status" aria-live="polite" aria-label="Dictation active" data-testid="composer-dictation-bar" data-dictate-mode={mode}>
      <span className="dictate-levels" data-active={!displayError && (vadActive || Boolean(transcript)) ? "true" : "listening"} aria-hidden="true">
        {LEVEL_BARS.map((idx) => <i key={idx} />)}
      </span>
      <span className={displayError ? "dictate-inline-text dictate-inline-error" : "dictate-inline-text"} role={displayError ? "alert" : undefined}>
        {displayError ?? (transcript || hint)}
      </span>
      <span className="dictate-inline-actions">
        <button type="button" className="dictate-inline-action dictate-inline-done" aria-label="Insert dictation" title="Insert dictation" onClick={() => stopDictation(onInsertTranscript)}>
          <Check size={13} aria-hidden /><span>Done</span>
        </button>
        <button type="button" className="dictate-inline-action" aria-label="Cancel dictation" title="Cancel dictation" onClick={cancelDictation}>
          <X size={13} aria-hidden />
        </button>
      </span>
    </div>
  );
}

export interface ComposerStartVoiceButtonProps {
  threadId?: string;
  disabled?: boolean;
}

/** Primary circular "Start voice chat" waveform button shown when the composer is empty. */
export function ComposerStartVoiceButton({ threadId, disabled = false }: ComposerStartVoiceButtonProps): JSX.Element {
  const callActive = useLiveVoiceCallStore((s) => s.active && (!threadId || !s.threadId || s.threadId === threadId));
  const startCall = useLiveVoiceCallStore((s) => s.startCall);
  const stopCall = useLiveVoiceCallStore((s) => s.stopCall);
  const label = callActive ? "End voice chat" : "Start voice chat";

  return (
    <button
      type="button" className="send-btn voice-start-btn" aria-label={label} title={label} aria-pressed={callActive}
      data-composer-action="voice" data-active={callActive ? "true" : "false"} data-testid="composer-start-voice-btn"
      disabled={disabled} onClick={() => { if (callActive) void stopCall(); else void startCall(threadId ? { threadId } : undefined); }}
    >
      <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
        <path d="M4 12v0M8 8v8M12 5v14M16 8v8M20 12v0" />
      </svg>
    </button>
  );
}
