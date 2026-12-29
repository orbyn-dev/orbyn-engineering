import { Check, Mic, Pause, Play, Square, X } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type MouseEvent, type JSX, type PointerEvent as ReactPointerEvent } from "react";
import type { KeybindingRule } from "../../../../api/types";
import { isMacClient } from "../../../../lib/platform";
import { commandShortcutLabel } from "../../../../product/shell/shortcutLabels";
import { FALLBACK_RULES, getActiveKeybindingRules, matchesKey, resolveActiveCommandChord, useShortcuts } from "../../../../product/shell/shortcuts";
import { useDictationStore } from "../../state/dictationStore";
import { useLiveVoiceCallStore } from "../../state/liveVoiceCallStore";
import { useVoiceStore } from "../../state/voiceStore";
import "../voiceDuplex.css";

export const DICTATION_HOLD_MS = 300;
const LEVEL_BARS = [0, 1, 2, 3, 4] as const;

const isEditable = (el: Element | null) => el instanceof HTMLElement && (el.matches("input, textarea, select") || el.isContentEditable || (el.hasAttribute("contenteditable") && el.getAttribute("contenteditable") !== "false"));

function hasPreservedDictationError(store: ReturnType<typeof useDictationStore.getState>, threadId: string): boolean {
  return !store.active && store.threadId === threadId && Boolean(store.error) && Boolean(store.interimText.trim() || store.committedPrefix.trim());
}

export function dictateShortcutInfo(rules?: readonly KeybindingRule[] | null): { label: string; keys: readonly string[] } | null {
  const mac = isMacClient(), label = commandShortcutLabel("composer.dictate", rules === undefined ? getActiveKeybindingRules() : rules, mac);
  if (!label) return null;
  const match = mac ? /^([\u2318\u2303\u2325\u21e7]+)\s*(.+)$/.exec(label) : null;
  return { label, keys: mac ? (match ? [...Array.from(match[1] ?? ""), match[2] ?? ""] : [label]) : label.split(/\+(?=.)/) };
}

export function matchesDictateShortcut(event: KeyboardEvent, rules?: readonly KeybindingRule[] | null): boolean {
  const active = rules === undefined ? getActiveKeybindingRules() : rules;
  const chord = resolveActiveCommandChord(active ?? FALLBACK_RULES, "composer.dictate");
  // WebKit may report an IME processing key before isComposing becomes true.
  return !event.isComposing && event.keyCode !== 229 && chord !== null && matchesKey(chord, event);
}

export interface ComposerDictateButtonProps {
  threadId: string;
  disabled?: boolean;
  onInsertTranscript: (text: string) => void;
}

/** Secondary mic button supporting tap (< 300ms) toggle, hold (>= 300ms) push-to-talk, and ⌘D / Ctrl+D. */
export function ComposerDictateButton({ threadId, disabled = false, onInsertTranscript }: ComposerDictateButtonProps): JSX.Element {
  const active = useDictationStore((s) => s.active && s.threadId === threadId);
  const paused = useDictationStore((s) => s.paused);
  const mode = useDictationStore((s) => s.mode);
  const hasSalvageable = useDictationStore((s) => hasPreservedDictationError(s, threadId));
  const liveCallActive = useLiveVoiceCallStore((s) => s.active);
  const startDictation = useDictationStore((s) => s.startDictation);
  const promoteToHold = useDictationStore((s) => s.promoteToHold);
  const stopDictation = useDictationStore((s) => s.stopDictation);
  const effectiveDisabled = disabled || liveCallActive;

  const rules = useShortcuts();
  const onInsertRef = useRef(onInsertTranscript);
  onInsertRef.current = onInsertTranscript;
  const disabledRef = useRef(effectiveDisabled);
  disabledRef.current = effectiveDisabled;

  const btnRef = useRef<HTMLButtonElement>(null);
  const [keyboardStart, setKeyboardStart] = useState<string | null>(null);
  const starting = useDictationStore(s => s.threadId === threadId && s.starting);
  const failed = useDictationStore(s => s.threadId === threadId && Boolean(s.error));
  useLayoutEffect(() => {
    if (!keyboardStart || starting) return;
    setKeyboardStart(null);
    const button = btnRef.current;
    if (keyboardStart !== threadId || !button || document.activeElement !== button) return;
    if (failed || active) {
      const target = failed ? "[data-dictation-cancel]" : ".orbyn-dictation-pause";
      button.form?.querySelector<HTMLButtonElement>(target)?.focus();
    }
  }, [active, failed, keyboardStart, starting, threadId]);
  const pDownAt = useRef<number | null>(null);
  const pStopOnUp = useRef(false);
  const pTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const skipClick = useRef(false);
  const kDownAt = useRef<number | null>(null);
  const kDownKey = useRef<{ key: string; code: string } | null>(null);
  const kIgnoreUp = useRef(false);
  const kTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  const clearTimer = useCallback((ref: { current: ReturnType<typeof setTimeout> | null }) => {
    if (ref.current !== null) { clearTimeout(ref.current); ref.current = null; }
  }, []);

  // A release belongs to the recording that failed. Only a new action may
  // insert its preserved text, even if the key or pointer is still down.
  useEffect(() => useDictationStore.subscribe((next, previous) => {
    if (next.threadId !== threadId || !next.error || next.error === previous.error) return;
    clearTimer(pTimer);
    clearTimer(kTimer);
    pDownAt.current = null;
    pStopOnUp.current = false;
    kDownAt.current = null;
  }), [threadId, clearTimer]);

  useEffect(() => {
    const finishPointer = (event: PointerEvent) => {
      if (pDownAt.current === null && !pStopOnUp.current && !skipClick.current) return;
      clearTimer(pTimer);
      const stopNow = pStopOnUp.current;
      const downAt = pDownAt.current;
      pDownAt.current = null;
      pStopOnUp.current = false;
      if (event.type === "pointercancel" || !(event.target instanceof Node && btnRef.current?.contains(event.target))) {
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
      const btn = btnRef.current, activeEl = document.activeElement;
      if (event.defaultPrevented || disabledRef.current || !btn || btn.closest("[hidden], [inert]") != null || !matchesDictateShortcut(event)) return;
      if (document.querySelector('dialog[open], [aria-modal="true"]') || activeEl?.closest(".terminal-drawer-body") != null) return;
      const store = useDictationStore.getState();
      const dictationActiveHere = store.active && store.threadId === threadId;
      const salvageableHere = hasPreservedDictationError(store, threadId);
      const composerEl = btn.closest(".composer"), inThisComposer = composerEl != null && activeEl != null && composerEl.contains(activeEl);
      if (!dictationActiveHere && !salvageableHere && !inThisComposer && isEditable(activeEl)) return;

      event.preventDefault();
      event.stopImmediatePropagation();
      if (event.repeat || kDownAt.current !== null || kIgnoreUp.current) return;
      if (dictationActiveHere || salvageableHere) {
        kIgnoreUp.current = true;
        store.stopDictation(onInsertRef.current);
        return;
      }
      if (!inThisComposer) composerEl?.querySelector<HTMLTextAreaElement>("textarea")?.focus();
      kIgnoreUp.current = false;
      kDownAt.current = Date.now();
      kDownKey.current = { key: event.key.toLowerCase(), code: event.code };
      store.startDictation(threadId, "toggle");
      clearTimer(kTimer);
      kTimer.current = setTimeout(() => {
        kTimer.current = null;
        if (kDownAt.current !== null) useDictationStore.getState().promoteToHold();
      }, DICTATION_HOLD_MS);
    };
    const onKeyUp = (event: KeyboardEvent) => {
      const pressed = kDownKey.current;
      const isMod = ["Meta", "Control", "Alt", "Shift"].includes(event.key);
      if (!isMod && !(pressed && (event.key.toLowerCase() === pressed.key || (pressed.code && event.code === pressed.code))) && !kIgnoreUp.current) return;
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

  const shortcut = dictateShortcutInfo(rules);
  const idleTooltipText = shortcut ? `Click or hold ${shortcut.label} to dictate` : "Click or hold to dictate";
  const activeHold = active && mode === "hold" && !paused;
  const tooltipText = active
    ? (activeHold ? "Release to finish dictation" : "Stop dictation and insert")
    : hasSalvageable
      ? "Finish dictation"
      : idleTooltipText;
  const ariaLabel = tooltipText;

  const handlePointerDown = (event: ReactPointerEvent<HTMLButtonElement>) => {
    if (effectiveDisabled || event.button !== 0) return;
    skipClick.current = true;
    if (active || hasSalvageable) { pStopOnUp.current = true; pDownAt.current = null; return; }
    pStopOnUp.current = false;
    pDownAt.current = Date.now();
    startDictation(threadId, "toggle");
    clearTimer(pTimer);
    pTimer.current = setTimeout(() => { pTimer.current = null; if (pDownAt.current !== null) promoteToHold(); }, DICTATION_HOLD_MS);
  };

  const handleClick = (event: MouseEvent<HTMLButtonElement>) => {
    // A long hold can end without a click. Never consume the next keyboard activation.
    if (skipClick.current) {
      skipClick.current = false;
      if (event.detail !== 0) return;
    }
    if (effectiveDisabled) return;
    if (active || hasSalvageable) stopDictation(onInsertRef.current);
    else {
      setKeyboardStart(event.detail === 0 ? threadId : null);
      startDictation(threadId, "toggle");
    }
  };

  return (
    <span className="dictate-btn-wrap">
      <button
        ref={btnRef} onBlur={() => setKeyboardStart(null)}
        type="button" className="dictate-mic-btn" aria-label={ariaLabel} aria-pressed={active}
        title={tooltipText} data-dictating={active ? "true" : "false"} data-dictate-mode={active ? mode : "idle"}
        data-testid="composer-dictate-btn" disabled={effectiveDisabled} onPointerDown={handlePointerDown} onClick={handleClick}
      >
        {active ? <Square size={11} fill="currentColor" aria-hidden /> : <Mic size={15} aria-hidden />}
      </button>
      <span className="dictate-tooltip" role="tooltip">
        {active || hasSalvageable ? (
          <span>{tooltipText}</span>
        ) : (
          <>
            <span>Click or hold</span>
            {shortcut ? <span className="dictate-kbd-group" aria-hidden="true">{shortcut.keys.map((key) => <kbd key={key} className="dictate-kbd">{key}</kbd>)}</span> : null}
            <span>to dictate</span>
          </>
        )}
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
  const threadMatches = useDictationStore((s) => s.threadId === threadId);
  const active = useDictationStore((s) => s.active && s.threadId === threadId);
  const paused = useDictationStore((s) => s.paused);
  const mode = useDictationStore((s) => s.mode);
  const committedPrefix = useDictationStore((s) => s.committedPrefix);
  const interimText = useDictationStore((s) => s.interimText);
  const dictationError = useDictationStore((s) => s.error);
  const usedVoiceStore = useDictationStore((s) => s.usedVoiceStore);
  const starting = useDictationStore((s) => s.starting);
  const pauseDictation = useDictationStore((s) => s.pauseDictation);
  const resumeDictation = useDictationStore((s) => s.resumeDictation);
  const stopDictation = useDictationStore((s) => s.stopDictation);
  const cancelDictation = useDictationStore((s) => s.cancelDictation);
  const liveCallActive = useLiveVoiceCallStore((s) => s.active);
  const voicePartial = useVoiceStore((s) => s.partialText);
  const voiceFinal = useVoiceStore((s) => s.finalText);
  const voiceError = useVoiceStore((s) => s.error);
  const vadActive = useVoiceStore((s) => s.vadActive);
  const rules = useShortcuts();

  const scopedError = threadMatches ? dictationError : null;
  const isPaused = active && paused;
  const displayError = scopedError || (active && usedVoiceStore && !isPaused ? voiceError : null);
  const actions = useRef<HTMLSpanElement>(null);
  const lostFocus = useRef<{ done: boolean; container: Element | null } | null>(null);
  const trackAction = useCallback((button: HTMLButtonElement | null) => {
    if (!button) return;
    return () => {
      if (document.activeElement === button) {
        lostFocus.current = {
          done: button.classList.contains("dictate-inline-done"),
          container: button.form ?? button.closest(".composer"),
        };
      }
    };
  }, []);
  useLayoutEffect(() => {
    // Follow only a dictation action that held focus when removed (error hides
    // Pause/Done, or Done/Cancel unmounts the bar), never stealing external focus.
    const lost = lostFocus.current;
    lostFocus.current = null;
    if (!lost || document.activeElement !== document.body) return;
    if (actions.current) {
      actions.current.querySelector<HTMLButtonElement>("button")?.focus();
      return;
    }
    if (!lost.container) return;
    const target = lost.done
      ? lost.container.querySelector<HTMLElement>("textarea:not(:disabled)") ?? lost.container.querySelector<HTMLElement>(".dictate-mic-btn:not(:disabled)")
      : lost.container.querySelector<HTMLElement>(".dictate-mic-btn:not(:disabled)") ?? lost.container.querySelector<HTMLElement>("textarea:not(:disabled)");
    target?.focus();
  });
  if ((!active && !scopedError) || liveCallActive) return null;

  const shortcut = dictateShortcutInfo(rules);
  const liveVoiceText = active && usedVoiceStore && !isPaused ? voicePartial.trim() || voiceFinal.trim() : "";
  const transcript = (threadMatches ? interimText.trim() : "") || liveVoiceText || (threadMatches ? committedPrefix.trim() : "");
  const levelState = displayError
    ? "error"
    : !active || isPaused || starting
      ? "paused"
      : (usedVoiceStore && vadActive) || Boolean(transcript)
        ? "true"
        : "listening";
  const hint = isPaused
    ? (shortcut ? `Click Resume to continue, or Done / ${shortcut.label} to insert` : "Click Resume to continue, or Done to insert")
    : mode === "hold"
      ? (shortcut ? `Release ${shortcut.label} to insert…` : "Release to insert…")
      : (shortcut ? `Listening… click stop or ${shortcut.label} to insert` : "Listening… click stop to insert");
  const barLabel = displayError ? "Dictation error" : isPaused ? "Dictation paused" : "Dictation active";

  return (
    <div
      className="dictate-inline-bar orbyn-dictation-bar"
      role="region"
      aria-label={barLabel}
      data-testid="composer-dictation-bar"
      data-dictate-mode={mode}
      data-dictate-paused={isPaused ? "true" : "false"}
    >
      <span className="dictate-levels orbyn-dictation-levels" data-active={levelState} data-testid="dictation-levels" aria-hidden="true">
        {LEVEL_BARS.map((idx) => <i key={idx} />)}
      </span>
      {isPaused ? (
        <span className="orbyn-dictation-status-pill" data-testid="dictation-paused-badge">
          Paused
        </span>
      ) : null}
      <span className="orbyn-dictation-content">
        {transcript || (!displayError && active) ? (
          <span
            className={transcript ? "dictate-inline-text orbyn-dictation-transcript" : "dictate-inline-text"}
            role={displayError ? undefined : "status"}
            aria-live={displayError ? undefined : "polite"}
            data-testid="dictation-transcript"
          >
            {starting && !displayError ? "Starting microphone…" : transcript || hint}
          </span>
        ) : null}
        {displayError ? (
          <span className="dictate-inline-text dictate-inline-error orbyn-dictation-error" role="alert">
            {displayError}
          </span>
        ) : null}
      </span>
      <span ref={actions} className="dictate-inline-actions">
        {active && !starting && !displayError ? (
          <button
            type="button"
            ref={trackAction}
            className={isPaused ? "dictate-inline-action orbyn-dictation-resume" : "dictate-inline-action orbyn-dictation-pause"}
            aria-label={isPaused ? "Resume dictation" : "Pause dictation"}
            title={isPaused ? "Resume dictation" : "Pause dictation"}
            data-paused={isPaused ? "true" : "false"}
            data-testid="dictation-pause-btn"
            onClick={isPaused ? resumeDictation : pauseDictation}
          >
            {isPaused ? <Play size={11} fill="currentColor" aria-hidden /> : <Pause size={12} aria-hidden />}
            <span>{isPaused ? "Resume" : "Pause"}</span>
          </button>
        ) : null}
        {(active && !displayError) || transcript ? (
          <button
            type="button"
            ref={trackAction}
            className="dictate-inline-action dictate-inline-done"
            aria-label="Done, insert dictation"
            title="Done, insert dictation"
            onClick={() => stopDictation(onInsertTranscript)}
          >
            <Check size={13} aria-hidden /><span>Done</span>
          </button>
        ) : null}
        <button
          type="button"
          ref={trackAction}
          className="dictate-inline-action"
          data-dictation-cancel
          aria-label="Cancel dictation"
          title="Cancel dictation"
          onClick={cancelDictation}
        >
          <X size={13} aria-hidden />
        </button>
      </span>
    </div>
  );
}

export interface ComposerStartVoiceButtonProps {
  threadId?: string;
  disabled?: boolean;
  onStartCall?: () => void | Promise<void>;
}

/** Primary circular "Start voice chat" waveform button shown when the composer is empty. */
export function ComposerStartVoiceButton({ threadId, disabled = false, onStartCall }: ComposerStartVoiceButtonProps): JSX.Element {
  const callActive = useLiveVoiceCallStore((s) => s.active && (!threadId || !s.threadId || s.threadId === threadId));
  const startCall = useLiveVoiceCallStore((s) => s.startCall);
  const stopCall = useLiveVoiceCallStore((s) => s.stopCall);
  const startingRef = useRef(false);
  const keyboardStart = useRef<HTMLButtonElement | null>(null);
  const connecting = useLiveVoiceCallStore(s => s.status === "connecting");
  useLayoutEffect(() => {
    const button = keyboardStart.current;
    if (!button || connecting) return;
    keyboardStart.current = null;
    if (callActive && document.activeElement === button) {
      const panel = (button.form ?? button.closest(".composer"))?.querySelector(".lvo-overlay");
      const retry = panel?.querySelector<HTMLButtonElement>("[data-voice-retry]");
      (retry ?? panel?.querySelector<HTMLButtonElement>("button:not(:disabled)"))?.focus();
    }
  }, [callActive, connecting, threadId]);
  const label = callActive ? "End voice chat" : "Start voice chat";

  const handleClick = (event: MouseEvent<HTMLButtonElement>) => {
    if (callActive) { void stopCall(); return; }
    if (!onStartCall) {
      keyboardStart.current = event.detail === 0 ? event.currentTarget : null;
      void startCall(threadId ? { threadId } : undefined);
      return;
    }
    if (startingRef.current) return;
    startingRef.current = true;
    keyboardStart.current = event.detail === 0 ? event.currentTarget : null;
    let result: void | Promise<void>;
    try { result = onStartCall(); } catch { startingRef.current = false; keyboardStart.current = null; return; }
    if (result && typeof (result as PromiseLike<void>).then === "function") {
      void Promise.resolve(result).catch(() => undefined).finally(() => {
        startingRef.current = false;
        if (!useLiveVoiceCallStore.getState().active) keyboardStart.current = null;
      });
    } else {
      startingRef.current = false;
      if (!useLiveVoiceCallStore.getState().active) keyboardStart.current = null;
    }
  };

  return (
    <button
      type="button" className="send-btn voice-start-btn" aria-label={label} title={label} aria-pressed={callActive}
      data-composer-action="voice" data-active={callActive ? "true" : "false"} data-testid="composer-start-voice-btn"
      disabled={disabled && !callActive} onBlur={() => { keyboardStart.current = null; }} onClick={handleClick}
    >
      <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
        <path d="M4 12v0M8 8v8M12 5v14M16 8v8M20 12v0" />
      </svg>
    </button>
  );
}
