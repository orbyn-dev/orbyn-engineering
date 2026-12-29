import { useEffect, useMemo, useRef } from "react";
import { api } from "../../../api/client";
import { canSendPersonKey } from "../../../api/personKey";
import type { Approval, JsonValue } from "../../../api/types";
import { isRecord } from "../../../lib/storage";
import { toFailure } from "../../../lib/useAsync";
import { useWorkspace } from "../../../product/state/workspace";
import { useComputerControlStore } from "../../computer";
import {
  LIVE_PILL_ACTION_EVENT,
  emitLivePillSync,
  invokeLivePillHide,
  invokeLivePillShow,
  listenLivePillEvent,
  type LivePillActionPayload,
  type LivePillApprovalItem,
} from "../../live-pill";
import { useDictationStore } from "../state/dictationStore";
import { useLiveVoiceUiStore } from "../state/liveVoiceUiStore";
import { useVoiceStore } from "../state/voiceStore";

export interface LivePillCoordinatorProps {
  threadId?: string;
}

function readString(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  return trimmed.length > 0 ? trimmed : null;
}

function isLivePillAction(value: unknown): value is LivePillActionPayload {
  return isRecord(value) && typeof value.kind === "string";
}

function isMainDocumentHidden(): boolean {
  return typeof document !== "undefined" && document.visibilityState === "hidden";
}

/** Projects a pending `kind === "computer"` Approval into the compact floating pill payload. */
export function toPillApprovalItem(approval: Approval): LivePillApprovalItem {
  const detail: JsonValue = approval.detail;
  const record = isRecord(detail) ? detail : null;
  const nestedArgs = record && isRecord(record.args) ? record.args : null;
  const targetObj =
    record && isRecord(record.target_app)
      ? record.target_app
      : nestedArgs && isRecord(nestedArgs.target_app)
        ? nestedArgs.target_app
        : null;
  const targetStr = readString(record?.target_app) ?? readString(nestedArgs?.target_app);
  const appId =
    readString(record?.app_id) ??
    readString(nestedArgs?.app_id) ??
    readString(targetObj?.app_id) ??
    targetStr;
  const bundleOrAumid =
    readString(record?.bundle_or_aumid) ?? readString(targetObj?.bundle_or_aumid) ?? appId;
  const appName =
    readString(record?.display_name) ?? readString(targetObj?.display_name) ?? appId ?? "Desktop app";
  const action = readString(record?.action);
  const target = readString(record?.target) ?? readString(nestedArgs?.target) ?? targetStr;
  const actionSummary = [action, target].filter(Boolean).join(" · ") || approval.summary;

  return {
    id: approval.id,
    appName,
    appId,
    bundleOrAumid,
    actionSummary,
  };
}

/**
 * Always-mounted `"main"` window coordinator for the native floating `live-pill`.
 * Owns all voice capture and Computer Use approval mutations so the pill stays a thin UI surface
 * with zero split-brain across route transitions.
 */
export function LivePillCoordinator({ threadId }: LivePillCoordinatorProps = {}) {
  const voiceEnabled = useVoiceStore((state) => state.voiceEnabled);
  const modelReady = useVoiceStore((state) => state.modelReady);
  const phase = useVoiceStore((state) => state.phase);
  const paused = useVoiceStore((state) => state.paused);
  const vadActive = useVoiceStore((state) => state.vadActive);
  const partialText = useVoiceStore((state) => state.partialText);
  const finalText = useVoiceStore((state) => state.finalText);
  const activeSessionId = useVoiceStore((state) => state.activeSessionId);
  const hotkey = useVoiceStore((state) => state.hotkey);

  const micMuted = useLiveVoiceUiStore((state) => state.micMuted);
  const speakerMuted = useLiveVoiceUiStore((state) => state.speakerMuted);
  const handedOffToPill = useLiveVoiceUiStore((state) => state.handedOffToPill);
  const mainWindowFocused = useLiveVoiceUiStore((state) => state.mainWindowFocused);
  const sessionStartedAt = useLiveVoiceUiStore((state) => state.sessionStartedAt);

  const computerVisible = useComputerControlStore((state) => state.visible);
  const computerPaused = useComputerControlStore((state) => state.pausedByHuman);
  const computerAppName = useComputerControlStore((state) => state.activeAppName);
  const pauseReason = useComputerControlStore((state) => state.pauseReason);

  const approvals = useWorkspace((state) => state.approvals.data);
  const pendingApproval = useMemo(() => {
    const match = approvals?.find(
      (item) => item.kind === "computer" && item.state === "pending",
    );
    return match ? toPillApprovalItem(match) : null;
  }, [approvals]);

  const threadIdRef = useRef(threadId);
  threadIdRef.current = threadId;

  const shownComputerKeyRef = useRef<string | null>(null);
  const autoShownComputerPillRef = useRef(false);

  const isLiveVoice = voiceEnabled && modelReady && (phase !== "idle" || paused || micMuted);
  const isConfirmedLiveVoice =
    isLiveVoice && (activeSessionId !== null || paused || micMuted || phase !== "listening");
  const needsComputerPill = pendingApproval !== null || computerVisible || computerPaused;
  const computerPillKey = needsComputerPill
    ? `${pendingApproval?.id ?? ""}|${computerVisible ? "1" : "0"}|${computerPaused ? "1" : "0"}`
    : null;
  const isUnfocused = !mainWindowFocused || isMainDocumentHidden();

  // Sync voice, computer control, and pending computer approval state to `"live-pill"`.
  useEffect(() => {
    const shouldSync =
      handedOffToPill || pendingApproval !== null || computerPaused || computerVisible;
    if (!shouldSync) return;

    const elapsedSec =
      sessionStartedAt !== null
        ? Math.max(0, Math.floor((Date.now() - sessionStartedAt) / 1000))
        : 0;
    const mode =
      pendingApproval !== null || computerPaused
        ? "approval"
        : isLiveVoice
          ? "voice"
          : "ready";

    void emitLivePillSync({
      mode,
      shortcut: hotkey,
      voicePhase: phase,
      voiceMuted: micMuted || paused,
      speakerMuted,
      voiceElapsedSec: elapsedSec,
      voiceCaption: partialText || finalText || "",
      vadActive,
      computerActive: computerVisible || pendingApproval !== null,
      computerPaused,
      computerAppName,
      pauseReason,
      pendingApproval,
      decisionError: null,
    });
  }, [
    handedOffToPill,
    isLiveVoice,
    hotkey,
    phase,
    micMuted,
    paused,
    speakerMuted,
    sessionStartedAt,
    partialText,
    finalText,
    vadActive,
    computerVisible,
    computerPaused,
    computerAppName,
    pauseReason,
    pendingApproval,
  ]);

  // Keep `"live-pill://action"` listener alive across all routes in `"main"`.
  useEffect(() => {
    return listenLivePillEvent(LIVE_PILL_ACTION_EVENT, (payload) => {
      if (!isLivePillAction(payload)) return;
      const voice = useVoiceStore.getState();
      const ui = useLiveVoiceUiStore.getState();
      const computer = useComputerControlStore.getState();

      // Native pill events can arrive after the composer takes ownership.
      if ((!voice.autoDeliver || useDictationStore.getState().active) && (
        payload.kind === "voice_start" || payload.kind === "voice_end" || payload.kind === "voice_toggle_mute"
      )) return;

      switch (payload.kind) {
        case "voice_start": {
          ui.setMicMuted(false);
          ui.ensureSessionStarted(Date.now());
          void voice.startListening(threadIdRef.current);
          break;
        }
        case "voice_end": {
          ui.clearSession();
          void voice.stopListening({ send: false, cancel: true });
          void voice.closePill();
          void invokeLivePillHide();
          break;
        }
        case "voice_toggle_mute": {
          ui.setMicMuted(payload.muted);
          if (payload.muted) {
            void voice.pause();
          } else {
            void voice.startListening(threadIdRef.current);
          }
          break;
        }
        case "speaker_toggle_mute": {
          ui.setSpeakerMuted(payload.muted);
          break;
        }
        case "dock_in_app":
        case "dismiss": {
          autoShownComputerPillRef.current = false;
          ui.dockInApp();
          void invokeLivePillHide();
          break;
        }
        case "control_computer": {
          computer.setActiveApp({ appName: computer.activeAppName ?? "Desktop session" });
          void invokeLivePillShow({ mode: "approval" });
          break;
        }
        case "computer_pause": {
          void computer.pause("Paused from floating pill");
          break;
        }
        case "computer_resume": {
          void computer.resume();
          break;
        }
        case "computer_panic_stop": {
          void computer.stopPanic(true);
          break;
        }
        case "approval_decide": {
          void (async () => {
            if (!canSendPersonKey()) {
              void emitLivePillSync({
                decisionError: "Open the desktop app to approve computer actions.",
              });
              return;
            }
            const allow = payload.decision !== "reject";
            const remember = payload.decision === "always_allow";
            const grantDecision =
              payload.decision === "allow_once" || payload.decision === "always_allow"
                ? payload.decision
                : undefined;

            const workspace = useWorkspace.getState();
            const existing = workspace.approvals.data?.find((a) => a.id === payload.approvalId);
            const fallbackItem = existing ? toPillApprovalItem(existing) : null;
            const appId = payload.appId ?? fallbackItem?.appId ?? null;
            const bundleOrAumid =
              payload.bundleOrAumid ?? fallbackItem?.bundleOrAumid ?? appId;
            const displayName =
              payload.displayName ?? fallbackItem?.appName ?? appId ?? "Desktop app";

            try {
              if (allow && grantDecision && appId) {
                await api.upsertComputerGrant({
                  app_id: appId,
                  bundle_or_aumid: bundleOrAumid ?? appId,
                  display_name: displayName,
                  decision: grantDecision,
                });
              }
              const decided = await api.decideApproval(payload.approvalId, allow, remember);
              workspace.putReceipt(decided);
              const nextPending =
                useWorkspace
                  .getState()
                  .approvals.data?.find(
                    (item) =>
                      item.id !== payload.approvalId &&
                      item.kind === "computer" &&
                      item.state === "pending",
                  ) ?? null;
              void emitLivePillSync({
                pendingApproval: nextPending ? toPillApprovalItem(nextPending) : null,
                decisionError: null,
              });
            } catch (failure: unknown) {
              const known = toFailure(failure);
              if (known.code === "already_decided") {
                void workspace.refreshApprovals();
                void emitLivePillSync({
                  pendingApproval: null,
                  decisionError: null,
                });
              } else {
                void emitLivePillSync({
                  decisionError: `${known.message} Try again.`,
                });
              }
            }
          })();
          break;
        }
      }
    });
  }, []);

  // Pop out the floating pill when Computer Use approval arrives or automation starts while unfocused.
  useEffect(() => {
    if (!computerPillKey) {
      shownComputerKeyRef.current = null;
      autoShownComputerPillRef.current = false;
      return;
    }
    if (isUnfocused && shownComputerKeyRef.current !== computerPillKey) {
      shownComputerKeyRef.current = computerPillKey;
      autoShownComputerPillRef.current = true;
      void invokeLivePillShow({ mode: "approval" });
    }
  }, [computerPillKey, isUnfocused]);

  // If voice is confirmed active while `"main"` is already unfocused, pop out cleanly.
  useEffect(() => {
    if (!isConfirmedLiveVoice || !isUnfocused) return;
    const ui = useLiveVoiceUiStore.getState();
    if (!ui.handedOffToPill && !ui.manualHandoffPending) {
      ui.handOffToPill(true);
      void invokeLivePillShow({ mode: "voice" });
    }
  }, [isConfirmedLiveVoice, isUnfocused]);

  // Single source of truth for main <-> floating-pill auto-handoff on blur/focus/visibilitychange.
  useEffect(() => {
    const handleLeaveMain = () => {
      const ui = useLiveVoiceUiStore.getState();
      ui.setMainWindowFocused(false);
      if (needsComputerPill) {
        shownComputerKeyRef.current = computerPillKey;
        autoShownComputerPillRef.current = true;
        void invokeLivePillShow({ mode: "approval" });
        return;
      }
      if (!isLiveVoice) return;
      if (!ui.handedOffToPill && !ui.manualHandoffPending) {
        ui.handOffToPill(true);
        void invokeLivePillShow({ mode: "voice" });
      }
    };

    const handleReturnToMain = () => {
      const ui = useLiveVoiceUiStore.getState();
      ui.setMainWindowFocused(true);
      shownComputerKeyRef.current = null;
      if (ui.manualHandoffPending) {
        ui.cancelManualPopOut();
      }
      const shouldHideVoice = ui.handedOffToPill && ui.autoHandedOff;
      const shouldHideComputer =
        autoShownComputerPillRef.current && (!ui.handedOffToPill || ui.autoHandedOff);
      if (shouldHideVoice) {
        ui.dockInApp();
      }
      if (shouldHideComputer) {
        autoShownComputerPillRef.current = false;
      }
      if (shouldHideVoice || shouldHideComputer) {
        void invokeLivePillHide();
      }
    };

    const onVisibilityChange = () => {
      if (document.visibilityState === "hidden") {
        handleLeaveMain();
      } else {
        handleReturnToMain();
      }
    };

    window.addEventListener("blur", handleLeaveMain);
    window.addEventListener("focus", handleReturnToMain);
    document.addEventListener("visibilitychange", onVisibilityChange);
    return () => {
      window.removeEventListener("blur", handleLeaveMain);
      window.removeEventListener("focus", handleReturnToMain);
      document.removeEventListener("visibilitychange", onVisibilityChange);
    };
  }, [isLiveVoice, needsComputerPill, computerPillKey]);

  return null;
}
