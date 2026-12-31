import { useChiefAnnouncements } from "./useChiefAnnouncements";
import { ChiefHandoff } from "./ChiefHandoff";
import { ChevronDown, Hand, Mic, MicOff, PhoneOff, RotateCcw, SlidersHorizontal } from "lucide-react";
import { useEffect, useRef, useState, type CSSProperties, type JSX } from "react";
import type { BotFace, resolveConfiguredBotAvatar, useCrewProfiles } from "../../crew";
import { botStateForLiveCall, formatVoiceSpeed, useLiveVoiceCallStore, type LiveCallStatus } from "../state/liveVoiceCallStore";
import { runHandlers } from "../../../product/shell/shortcuts";
import { switchLiveCallToDictation } from "../state/dictationStore";
import { useVoiceStore } from "../state/voiceStore";
import { ChiefChatChooser } from "./ChiefChatChooser";
import { VoicePickerPopover } from "./VoicePickerPopover";
import "./voiceDuplex.css";

function returnToVoiceButton(target: EventTarget | null) {
  if (!(target instanceof HTMLElement) || document.activeElement !== target || !target.closest(".lvo-overlay")) return;
  const form = target.closest("form");
  (form?.querySelector<HTMLButtonElement>('[data-composer-action="voice"]:not(:disabled)') ??
    form?.querySelector<HTMLTextAreaElement>("textarea:not(:disabled)"))?.focus();
}

function formatElapsedTimer(totalSeconds: number): string {
  const safe = Number.isFinite(totalSeconds) && totalSeconds > 0 ? Math.floor(totalSeconds) : 0;
  const minutes = Math.floor(safe / 60);
  const seconds = safe % 60;
  return `${minutes}:${seconds < 10 ? "0" : ""}${seconds}`;
}

interface CrewOverlayApi {
  BotFace: typeof BotFace;
  resolveConfiguredBotAvatar: typeof resolveConfiguredBotAvatar;
  useCrewProfiles: typeof useCrewProfiles;
}

export interface LiveVoiceCallOverlayProps {
  threadId?: string;
  projectId?: string;
}

const WAVE_BARS = [0, 1, 2, 3, 4] as const;
const DOUBLE_ESC_WINDOW_MS = 1000;

function statusCopy(status: LiveCallStatus, micMuted: boolean): { label: string; tone: "good" | "wait" | "bad" | "idle" } {
  if (status === "error") return { label: "Voice unavailable", tone: "bad" };
  if (micMuted) return { label: "Full-duplex · Muted", tone: "idle" };
  if (status === "connecting") return { label: "Connecting…", tone: "wait" };
  if (status === "waiting_for_more") return { label: "Full-duplex · Listening…", tone: "good" };
  if (status === "thinking") return { label: "Full-duplex · Thinking…", tone: "wait" };
  if (status === "working_in_background") return { label: "Full-duplex · Working in background", tone: "wait" };
  if (status === "speaking") return { label: "Full-duplex · Speaking", tone: "good" };
  return { label: "Full-duplex streaming · Listening", tone: "good" };
}

function canInterruptStatus(status: LiveCallStatus, micMuted: boolean): boolean {
  return !micMuted && (status === "speaking" || status === "thinking");
}

function isEditable(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  return target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.tagName === "SELECT" || target.isContentEditable;
}

const OPEN_POPUP_SELECTOR =
  "dialog[open], [aria-modal='true'], [data-menu-root], [data-popover-root], [role='dialog']:not(.sidebar-drawer)";

function isLiveOverlayElement(element: Element): boolean {
  return element.closest("[data-closing], [inert], [hidden], [aria-hidden='true']") === null;
}

function hasOpenPopupOrDialog(target: EventTarget | null): boolean {
  for (const element of document.querySelectorAll(OPEN_POPUP_SELECTOR)) {
    if (isLiveOverlayElement(element)) return true;
  }
  if (!(target instanceof Element)) return false;
  const popup = target.closest("[role='menu'], [role='listbox']");
  return popup !== null && isLiveOverlayElement(popup);
}

/** Sleek docked Live Voice Call overlay rendered above the composer during an active full-duplex session. */
export function LiveVoiceCallOverlay({ threadId, projectId }: LiveVoiceCallOverlayProps = {}): JSX.Element | null {
  const active = useLiveVoiceCallStore((s) => s.active);
  const activeThreadId = useLiveVoiceCallStore((s) => s.threadId);
  const registerOverlayMount = useLiveVoiceCallStore((s) => s.registerOverlayMount);
  const unresolved = useLiveVoiceCallStore(s => s.chiefChat && s.sessionId && !s.threadId ? s.error : null);
  const resume = useLiveVoiceCallStore(s => s.resumeChief);
  const missing = useLiveVoiceCallStore(s => s.missingChief);
  const visible = active && (!threadId || !activeThreadId || activeThreadId === threadId);
  const [crew, setCrew] = useState<CrewOverlayApi | null>(null);

  useEffect(() => registerOverlayMount(), [registerOverlayMount]);

  useEffect(() => {
    if (!visible || crew) return;
    let live = true;
    void import("../../crew")
      .then((mod) => {
        if (live) {
          setCrew({
            BotFace: mod.BotFace,
            resolveConfiguredBotAvatar: mod.resolveConfiguredBotAvatar,
            useCrewProfiles: mod.useCrewProfiles,
          });
        }
      })
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [visible, crew]);

  if (unresolved) return <section className="lvo-overlay" aria-label="Call status unknown">
    <p role="alert" className="lvo-caption lvo-caption-error">{unresolved}</p>
    <button type="button" className="lvo-btn" onClick={() => void useLiveVoiceCallStore.getState().stopCall()}>End call</button>
  </section>;
  if (resume && threadId) return (
    <section className="lvo-overlay" role="region" aria-label="Call paused">
      <strong>Call paused</strong>
      <p className="lvo-caption">Resume to start a new conversation here.</p>
      <div className="lvo-controls">
        <button className="lvo-btn" type="button" onClick={() => useLiveVoiceCallStore.setState({ resumeChief: false })}>End call</button>
        <button className="lvo-btn lvo-btn-primary" type="button"
          onClick={() => void useLiveVoiceCallStore.getState().startCall({ threadId })}>Resume in this chat</button>
      </div>
    </section>
  );
  if (!visible) return null;
  if (missing && threadId && projectId) return <ChiefChatChooser threadId={threadId} projectId={projectId} />;
  return <LiveVoiceCallOverlayBody threadId={threadId} projectId={projectId} crew={crew} />;
}

function LiveVoiceAvatar({
  crew,
  projectId,
  threadId,
  status,
  micMuted,
  onColor,
}: {
  crew: CrewOverlayApi;
  projectId?: string;
  threadId?: string;
  status: LiveCallStatus;
  micMuted: boolean;
  onColor: (hex: string) => void;
}) {
  const globalProfile = crew.useCrewProfiles((s) => s.global);
  const projectProfile = crew.useCrewProfiles((s) => (projectId ? s.projects[projectId] : undefined));
  const chiefAvatar = crew.resolveConfiguredBotAvatar(globalProfile, projectProfile, "chief_of_staff");
  useEffect(() => {
    onColor(chiefAvatar.colorHex);
  }, [chiefAvatar.colorHex, onColor]);
  const BotFaceView = crew.BotFace;
  return (
    <BotFaceView
      role="chief_of_staff" faceStyle={chiefAvatar.faceStyle} shape={chiefAvatar.silhouetteShape}
      color={chiefAvatar.colorHex} phaseSeed={threadId || projectId || "chief-live"}
      size={48} label="Chief of Staff live call" state={botStateForLiveCall(status, micMuted)}
    />
  );
}

function LiveVoiceCallOverlayBody({
  threadId,
  projectId,
  crew,
}: LiveVoiceCallOverlayProps & { crew: CrewOverlayApi | null }): JSX.Element {
  const [accentHex, setAccentHex] = useState("#8b7cf6");
  const status = useLiveVoiceCallStore((s) => s.status);
  const activeThreadId = useLiveVoiceCallStore((s) => s.threadId);
  const chiefChat = useLiveVoiceCallStore(s => s.chiefChat);
  const chiefTools = useLiveVoiceCallStore(s => s.chiefTools);
  const chiefModel = useLiveVoiceCallStore(s => s.chiefModel);
  const provider = useLiveVoiceCallStore((s) => s.provider);
  const micMuted = useLiveVoiceCallStore((s) => s.micMuted);
  const startedAt = useLiveVoiceCallStore((s) => s.startedAt);
  const voiceId = useLiveVoiceCallStore((s) => s.voiceId);
  const speed = useLiveVoiceCallStore((s) => s.speed);
  const catalog = useLiveVoiceCallStore((s) => s.catalog);
  const userCaption = useLiveVoiceCallStore((s) => s.userCaption);
  const assistantCaption = useLiveVoiceCallStore((s) => s.assistantCaption);
  const turnNotice = useLiveVoiceCallStore((s) => s.turnNotice);
  const error = useLiveVoiceCallStore((s) => s.error);
  const pickerOpen = useLiveVoiceCallStore((s) => s.pickerOpen);
  const startCall = useLiveVoiceCallStore((s) => s.startCall);
  const toggleMute = useLiveVoiceCallStore((s) => s.toggleMute);
  const interrupt = useLiveVoiceCallStore((s) => s.interrupt);
  const { speaking, stop: silence, enabled, available, toggle } = useChiefAnnouncements();
  const stopCall = useLiveVoiceCallStore((s) => s.stopCall);
  const setPickerOpen = useLiveVoiceCallStore((s) => s.setPickerOpen);

  const streamPartial = useVoiceStore((s) => s.partialText);
  const streamFinal = useVoiceStore((s) => s.finalText);

  const switcherRef = useRef<HTMLButtonElement>(null);
  const lastInterruptEscAtRef = useRef<number | null>(null);
  const [nowMs, setNowMs] = useState(() => Date.now());

  useEffect(() => {
    if (startedAt === null) return;
    setNowMs(Date.now());
    const id = setInterval(() => setNowMs(Date.now()), 1000);
    return () => clearInterval(id);
  }, [startedAt]);

  useEffect(() => {
    if (status === "connecting" || status === "error") {
      lastInterruptEscAtRef.current = null;
    }
  }, [status]);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.isComposing) return;
      if (event.key === "Escape") {
        const state = useLiveVoiceCallStore.getState();
        if (state.pickerOpen || hasOpenPopupOrDialog(event.target)) return;
        event.preventDefault();
        event.stopPropagation();
        event.stopImmediatePropagation();
        if (event.repeat) return;
        const now = Date.now();
        const withinDoubleEsc =
          lastInterruptEscAtRef.current !== null && now - lastInterruptEscAtRef.current <= DOUBLE_ESC_WINDOW_MS;
        if (silence()) { lastInterruptEscAtRef.current = now; return; }
        if (canInterruptStatus(state.status, state.micMuted) && !withinDoubleEsc) {
          lastInterruptEscAtRef.current = now;
          void state.interrupt();
        } else {
          lastInterruptEscAtRef.current = null;
          returnToVoiceButton(event.target);
          void state.stopCall();
        }
        return;
      }
      if (!event.repeat && !event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey && event.key.toLowerCase() === "m" && !isEditable(event.target)) {
        event.preventDefault();
        void useLiveVoiceCallStore.getState().toggleMute();
      }
    };
    document.addEventListener("keydown", onKeyDown, true);
    return () => {
      lastInterruptEscAtRef.current = null;
      document.removeEventListener("keydown", onKeyDown, true);
    };
  }, [silence]);

  const elapsedSec = startedAt !== null ? Math.max(0, Math.floor((nowMs - startedAt) / 1000)) : 0;
  const voiceName = catalog.find((entry) => entry.id === voiceId)?.name?.trim() || voiceId;
  const badge = statusCopy(status, micMuted);
  const canInterrupt = speaking || canInterruptStatus(status, micMuted);
  const waveActive = !micMuted && (status === "listening" || status === "waiting_for_more" || status === "speaking");
  const liveUserText = userCaption.trim() || streamPartial.trim() || streamFinal.trim();
  const liveAssistantText =
    assistantCaption.trim() ||
    (status === "error"
      ? "Voice connection paused — retry or end call."
      : micMuted
        ? "Microphone muted — click Mute or press M to resume."
        : status === "working_in_background"
          ? "Working in the background — keep talking anytime."
          : status === "thinking"
            ? "Thinking through your request…"
            : status === "connecting"
              ? "Connecting full-duplex voice channel…"
              : "Listening — interrupt anytime.");
  const retryThreadId = activeThreadId ?? threadId;

  return (
    <section
      className="lvo-overlay" role="region" aria-label="Live Voice Call" data-testid="live-voice-call-overlay"
      data-voice-overlay="full-duplex" data-call-status={status}
      style={{ "--lvo-bot-accent": accentHex } as CSSProperties}
    >
      <div className="lvo-top">
        <span className={`lvo-status-pill lvo-tone-${badge.tone}`} role="status" aria-live="polite">
          <i className="lvo-status-dot" aria-hidden="true" />
          <span>{badge.label}</span>
        </span>
        <span className="lvo-timer" data-testid="live-call-timer">{formatElapsedTimer(elapsedSec)}</span>
      </div>

      <div className="lvo-body">
        <div className="lvo-aura" data-active={waveActive ? "true" : "false"}>
          {crew ? (
            <LiveVoiceAvatar
              crew={crew}
              projectId={projectId}
              threadId={threadId}
              status={status}
              micMuted={micMuted}
              onColor={setAccentHex}
            />
          ) : (
            <span role="img" aria-label="Chief of Staff live call" style={{ width: 48, height: 48, borderRadius: "50%", display: "inline-block", background: "var(--lvo-bot-accent, #8b7cf6)" }} />
          )}
        </div>
        <div className="lvo-info">
          <div className="lvo-title-row">
            <strong className="lvo-title">Chief of Staff · {voiceName} ({formatVoiceSpeed(speed)})</strong>
            <span className="lvo-wave" data-active={waveActive ? "true" : "false"} aria-hidden="true">
              {WAVE_BARS.map((idx) => <i key={idx} />)}
            </span>
          </div>
          {chiefChat && <div className="lvo-title-row">
            {chiefModel && <span className="lvo-caption">Using {chiefModel} from this chat{!chiefTools && " · Conversation only"}</span>}
            <button type="button" className="lvo-btn" onClick={() => {
              runHandlers("modelPicker.toggle");
            }}>Change model in chat</button>
            {available && <button type="button" className="lvo-btn" aria-pressed={enabled}
              title="Announce blockers and completion on this device for this call" onClick={toggle}>
              Spoken updates {enabled ? "on" : "off"}
            </button>}
          </div>}
          <div className="lvo-captions" aria-live="polite">
            {error ? (
              <p className="lvo-caption lvo-caption-error" role="alert" data-testid="live-call-error">
                {error}
              </p>
            ) : null}
            {turnNotice ? (
              <p className="lvo-caption lvo-caption-notice" role="status" data-testid="live-call-turn-notice" data-notice-kind={turnNotice.kind}>
                {turnNotice.message}
              </p>
            ) : null}
            {liveUserText ? (
              <p className="lvo-caption lvo-caption-user" data-testid="live-call-user-caption">
                <span className="lvo-caption-who">You:</span>
                <span className="lvo-caption-text">{liveUserText}</span>
              </p>
            ) : null}
            {(!error || status === "error" || assistantCaption.trim()) ? (
              <p className="lvo-caption lvo-caption-assistant" data-testid="live-call-assistant-caption">
                <span className="lvo-caption-who">Assistant:</span>
                <span className="lvo-caption-text">{liveAssistantText}</span>
              </p>
            ) : null}
          </div>
        </div>
      </div>

      {chiefChat && status !== "error" && <ChiefHandoff />}
      <div className="lvo-controls">
        <button type="button" className="lvo-btn" aria-label={micMuted ? "Unmute microphone" : "Mute microphone"} aria-pressed={micMuted} onClick={() => void toggleMute()}>
          {micMuted ? <MicOff size={14} aria-hidden /> : <Mic size={14} aria-hidden />}
          <span>{micMuted ? "Unmute" : "Mute"}</span>
          <kbd className="lvo-kbd">M</kbd>
        </button>

        {canInterrupt ? (
          <button type="button" className="lvo-btn" aria-label="Interrupt assistant" onClick={() => { if (!silence()) void interrupt(); }}>
            <Hand size={14} aria-hidden />
            <span>Interrupt</span>
            <kbd className="lvo-kbd">Esc</kbd>
          </button>
        ) : null}

        <div className="lvo-switcher-wrap">
          <button ref={switcherRef} type="button" className="lvo-btn" aria-label={voiceName ? `Switch voice, current: ${voiceName}` : "Switch voice"} aria-haspopup="dialog" aria-expanded={pickerOpen} onClick={() => setPickerOpen(!pickerOpen)}>
            <SlidersHorizontal size={13} aria-hidden /><span>{voiceName}</span><ChevronDown size={13} aria-hidden />
          </button>
          <VoicePickerPopover open={pickerOpen} trigger={() => switcherRef.current} onClose={() => setPickerOpen(false)} />
        </div>

        {status === "error" && chiefChat && threadId && (
          <button type="button" className="lvo-btn" onClick={() => void switchLiveCallToDictation(threadId)}>Use dictation</button>
        )}
        {status === "error" ? (
          <button
            type="button"
            className="lvo-btn lvo-btn-primary"
            data-voice-retry
            aria-label="Retry live voice call"
            onClick={event => {
              if (event.detail === 0 && document.activeElement === event.currentTarget) {
                event.currentTarget.closest(".lvo-overlay")?.querySelector<HTMLButtonElement>(".lvo-controls button:not(:disabled)")?.focus();
              }
              void startCall({ ...(retryThreadId ? { threadId: retryThreadId } : {}), provider });
            }}
          >
            <RotateCcw size={14} aria-hidden />
            <span>Retry</span>
          </button>
        ) : null}

        <button type="button" className="lvo-btn lvo-btn-danger" aria-label="End call" onClick={event => {
          if (event.detail === 0) returnToVoiceButton(event.currentTarget);
          void stopCall();
        }}>
          <PhoneOff size={14} aria-hidden /><span>End call</span><kbd className="lvo-kbd lvo-kbd-danger">{canInterrupt ? "Esc×2" : "Esc"}</kbd>
        </button>
      </div>
    </section>
  );
}
