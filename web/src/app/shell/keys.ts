import { acceptsCommand, inCode } from "./navigation/surface";
import { useCallback, useEffect, useRef } from "react";
import { api, setSlowRequestHandler } from "../../api/client";
import { canSendPersonKey } from "../../api/personKey";
import { inDesktopApp, zoomKeyAction } from "../../api/shell";
// eslint-disable-next-line architecture/boundaries -- direct subpath avoids pulling the full workspace barrel into initial boot
import { releaseUndoShortcut, undoHasShortcut, undoLatest, useUndoNotice } from "../../features/workspace/sidebar/threadUndo";
import { isMacClient } from "../../lib/platform";
import { AWAKE } from "../../lib/dataRefresh";
import { sameJson, useAsync, type LoadContext } from "../../lib/useAsync";
import { navigate, parseRoute, type Route } from "../../product/state/route";
import { useRecentThreads } from "../../product/state/navigation/recentThreads";
import { useUi } from "../../product/state/ui";
// eslint-disable-next-line architecture/boundaries -- direct subpath avoids pulling voice overlay/crew barrels into initial boot
import { DEFAULT_VOICE_HOTKEY, matchesVoiceHotkey } from "../../features/voice/api/voiceBridge";
// eslint-disable-next-line architecture/boundaries -- direct subpath avoids pulling voice overlay/crew barrels into initial boot
import { useDictationStore } from "../../features/voice/state/dictationStore";
// eslint-disable-next-line architecture/boundaries -- keep the voice runtime lazy
import { isNativeVoiceHotkeyRegistered, useVoiceStore } from "../../features/voice/state/voiceStore";
import { FALLBACK_RULES, actionIdFromCommand, actionShortcutAllowed, isReservedCloseEvent, matchesKey, notifyKeybindingsReloaded, ruleMatches, runHandlers, setActiveKeybindingRules, setTerminalRules, useCommand, whenHolds, type WhenContext } from "../../product/shell/shortcuts";
import { SCREEN_SHARE_PRIVACY_SHORTCUT } from "../../lib/privacy/screenSharePrivacy";
import { PANEL_KEYS, editing, openThread, runShellCommand } from "./commands";

function keyContext(route: Route): WhenContext {
  const active = document.activeElement;
  const ui = useUi.getState();
  return {
    terminalFocus: active?.closest(".terminal-drawer-body, .code-pty") != null,
    previewFocus: active?.closest("[data-preview]") != null,
    composerFocus: active?.closest(".composer") != null,
    editableFocus: editing(active),
    dialogOpen: document.querySelector('dialog[open], [aria-modal="true"]') !== null,
    rightPanelOpen: ui.panelOpen === true,
    usagePageOpen: route.name === "usage",
    turnRunning: openThread(route)?.active_run != null,
    draftRoute: route.name === "new" || route.name === "home",
  };
}

/** The undo shortcut outranks everything while its notice shows. */
function undoKey(event: KeyboardEvent): boolean {
  const mod = isMacClient() ? event.metaKey : event.ctrlKey;
  const key = event.key.toLowerCase();
  if (!mod) {
    if (!["shift", "meta", "control", "alt"].includes(key)) releaseUndoShortcut();
    return false;
  }
  if (key !== "z" || event.shiftKey || event.altKey) return false;
  if (useUndoNotice.getState().notice && (undoHasShortcut() || !editing(event.target))) {
    event.preventDefault();
    void undoLatest();
    return true;
  }
  return false;
}

const SLOW_TOAST_GAP_MS = 60_000;
const KEYBINDINGS_MOUNT_DEDUPE_MS = 2_000;
type KeybindingsData = Awaited<ReturnType<typeof api.keybindings>>;

interface KeybindingsCache {
  fn: typeof api.keybindings;
  fetchRef: typeof globalThis.fetch;
  inFlight: Promise<KeybindingsData> | null;
  data: KeybindingsData | null;
  fetchedAt: number;
}

let keybindingsCache: KeybindingsCache | null = null;
let reloadBurst = false;

export function invalidateKeybindingsCache(coalesce = false): void {
  if (coalesce && reloadBurst) return;
  keybindingsCache = null;
  if (coalesce) {
    reloadBurst = true;
    queueMicrotask(() => { reloadBurst = false; });
  }
}

function raceAbort<T>(promise: Promise<T>, signal?: AbortSignal): Promise<T> {
  if (!signal) return promise;
  if (signal.aborted) return Promise.reject(new DOMException("Aborted", "AbortError"));
  return new Promise<T>((resolve, reject) => {
    const onAbort = () => reject(new DOMException("Aborted", "AbortError"));
    signal.addEventListener("abort", onAbort, { once: true });
    promise.then(
      (value) => { signal.removeEventListener("abort", onAbort); resolve(value); },
      (error) => { signal.removeEventListener("abort", onAbort); reject(error); },
    );
  });
}

function loadKeybindings(signal: AbortSignal, context: LoadContext): Promise<KeybindingsData> {
  if (signal?.aborted) return Promise.reject(new DOMException("Aborted", "AbortError"));
  const fn = api.keybindings;
  const fetchRef = globalThis.fetch;
  if (context.force || !keybindingsCache || keybindingsCache.fn !== fn || keybindingsCache.fetchRef !== fetchRef) {
    keybindingsCache = { fn, fetchRef, inFlight: null, data: null, fetchedAt: 0 };
  }
  const cache = keybindingsCache;
  if (!context.force && !context.background && cache.data !== null && Date.now() - cache.fetchedAt < KEYBINDINGS_MOUNT_DEDUPE_MS) {
    return Promise.resolve(cache.data);
  }
  if (!cache.inFlight) {
    const pending: Promise<KeybindingsData> = fn().then(
      (data) => {
        if (keybindingsCache === cache && cache.inFlight === pending) {
          cache.data = data;
          cache.fetchedAt = Date.now();
          cache.inFlight = null;
        }
        return data;
      },
      (error) => {
        if (keybindingsCache === cache && cache.inFlight === pending) cache.inFlight = null;
        throw error;
      },
    );
    cache.inFlight = pending;
  }
  return raceAbort(cache.inFlight, signal);
}

/** Says so when the service is slow, once a minute at most. */
function useSlowRequestToast() {
  useEffect(() => {
    let last = 0;
    setSlowRequestHandler(() => {
      if (Date.now() - last < SLOW_TOAST_GAP_MS) return;
      last = Date.now();
      useUi.getState().pushToast("The Orbyn service is taking a while to answer.");
    });
    return () => setSlowRequestHandler(() => undefined);
  }, []);
}

export function useGlobalKeys(route: Route) {
  useSlowRequestToast();
  const pendingSilentRef = useRef(false);
  const lastLoadSilentRef = useRef(false);
  const loadKeymap = useCallback((signal: AbortSignal, context: LoadContext) => {
    const silent = !context.background && pendingSilentRef.current;
    if (!context.background) pendingSilentRef.current = false;
    return loadKeybindings(signal, context).then((data) => {
      if (!signal.aborted) lastLoadSilentRef.current = silent;
      return data;
    });
  }, []);
  const keymap = useAsync("keybindings", loadKeymap, {
    refreshOn: (what) => what === AWAKE,
    equal: sameJson,
  });
  const reload = keymap.reload;
  useCommand("keybindings.reload", (source) => {
    pendingSilentRef.current = source === "silent";
    invalidateKeybindingsCache(true);
    void reload();
  });
  const rules = keymap.data?.rules ?? FALLBACK_RULES;
  useEffect(() => {
    setActiveKeybindingRules(keymap.data?.rules ?? null);
    setTerminalRules(rules, () => keyContext(parseRoute(window.location.hash)));
    return () => { setActiveKeybindingRules(null); setTerminalRules([]); };
  }, [keymap.data, rules]);
  const pushToast = useUi((state) => state.pushToast);
  const seenFile = useRef<string | null>(null);
  useEffect(() => {
    const data = keymap.data;
    if (!data) return;
    const signature = JSON.stringify([data.rules, data.issues]);
    const changed = seenFile.current !== null && signature !== seenFile.current;
    if (data.issues.length > 0 && signature !== seenFile.current) pushToast(`The keybindings file has a problem. ${data.issues[0] ?? ""}`);
    else if (changed && !lastLoadSilentRef.current) pushToast("Keybindings reloaded");
    seenFile.current = signature;
    if (changed && !lastLoadSilentRef.current) notifyKeybindingsReloaded(data);
  }, [keymap.data, pushToast]);
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      const code = inCode();
      const actionAllowed = () => !code && actionShortcutAllowed(event, keyContext(route));
      if (event.key === "Escape" && !event.defaultPrevented) {
        if (actionAllowed()) {
          for (const rule of [...rules].reverse()) {
            if (!rule.remove && actionIdFromCommand(rule.command) !== null && matchesKey(rule.key, event)
              && whenHolds(rule.when, keyContext(route)) && (runHandlers(rule.command) || runHandlers("projectActions.pending", rule.command))) {
              event.preventDefault(); return;
            }
          }
        }
        const live = ":not([data-closing]):not([inert])";
        if (!code && !event.isComposing && route.name === "thread" &&
          !document.querySelector(`dialog[open], [aria-modal='true'], [data-menu-root]${live}, [data-popover-root]${live}`)) {
          const { panelOpen, closePanel } = useUi.getState();
          if (panelOpen === true) closePanel();
        }
        return;
      }
      if (!code && undoKey(event)) return;
      const zoom = inDesktopApp() ? zoomKeyAction(event) : null;
      if (zoom) {
        event.preventDefault();
        api.shellAction(zoom).catch(() => undefined);
        return;
      }
      // A focused surface that took the key, like the model picker's number jumps, keeps it.
      if (event.defaultPrevented) return;
      if (!code && !event.isComposing && event.ctrlKey && !event.metaKey && !event.altKey && event.key === "Tab") {
        const context = keyContext(route);
        if (!useRecentThreads.getState().open && !context.dialogOpen && !document.querySelector('[aria-modal="true"]')) {
          event.preventDefault();
          useRecentThreads.getState().openSwitcher(event.shiftKey ? -1 : 1);
          return;
        }
      }
      const modified = event.metaKey || event.ctrlKey || event.altKey || /^F\d+$/.test(event.key);
      if (modified || actionAllowed()) {
        const context = keyContext(route);
        // The last rule wins, so the file overrides a default.
        for (const rule of [...rules].reverse()) {
          if (!acceptsCommand(rule.command)) continue;
          const action = actionIdFromCommand(rule.command) !== null;
          if ((!modified && !action) || (action && !actionAllowed())) continue;
          if (rule.remove || !ruleMatches(rule.key, event, inDesktopApp()) || !whenHolds(rule.when, context)) continue;
          // Main composer commands are bound to the page thread, even when a side draft has focus.
          if (document.activeElement?.closest("[data-side-chat]") &&
              (rule.command.startsWith("composer.") || rule.command === "modelPicker.toggle" ||
                rule.command === "thread.stop" || rule.command === "thread.editQueuedMessage" ||
                rule.command === "thread.steerQueuedMessage")) {
            event.preventDefault();
            return;
          }
          if (runHandlers(rule.command) || (action && runHandlers("projectActions.pending", rule.command)) || runShellCommand(rule.command, route)) {
            event.preventDefault();
            return;
          }
        }
      }
      // Nothing took it, but the desktop window still must not close on it.
      if (inDesktopApp() && isReservedCloseEvent(event)) {
        event.preventDefault();
        return;
      }
      if (!rules.some((rule) => rule.command === "ide.toggleMode") && matchesKey("mod+alt+e", event)) {
        if (runShellCommand("ide.toggleMode", route)) event.preventDefault();
        return;
      }
      if (!rules.some((rule) => rule.command === "privacy.toggle") && matchesKey(SCREEN_SHARE_PRIVACY_SHORTCUT, event)) {
        if (runShellCommand("privacy.toggle", route)) event.preventDefault();
        return;
      }
      if (!rules.some((rule) => rule.command === "settings.open") && matchesKey("mod+,", event)) {
        const context = keyContext(route);
        if (!context.terminalFocus && !context.dialogOpen && runShellCommand("settings.open", route)) {
          event.preventDefault();
        }
        return;
      }
      if (code) return;
      if (!rules.some((rule) => rule.command === "focus.toggle") && !keyContext(route).previewFocus && matchesKey("mod+alt+f", event)) {
        if (runShellCommand("focus.toggle", route)) event.preventDefault();
        return;
      }
      const digit = /^Digit([1-9])$/.exec(event.code);
      if (digit && (event.metaKey || event.ctrlKey) && !event.shiftKey && !event.altKey) {
        if (runShellCommand(`thread.jump.${digit[1]}`, route)) event.preventDefault();
        return;
      }
      const voiceState = useVoiceStore.getState();
      if (
        !event.repeat &&
        !useDictationStore.getState().active &&
        voiceState.voiceEnabled &&
        voiceState.modelReady &&
        !isNativeVoiceHotkeyRegistered() &&
        canSendPersonKey() &&
        matchesVoiceHotkey(event, voiceState.hotkey || DEFAULT_VOICE_HOTKEY)
      ) {
        // Let VoiceRuntime handle the press and release before shell fallbacks.
        if (voiceState.voiceMode === "push_to_talk") return;
        event.preventDefault();
        void voiceState.togglePill(route.name === "thread" ? route.id : undefined);
        return;
      }
      if (!event.altKey || event.metaKey || event.ctrlKey || event.shiftKey) return;
      if (event.code === "KeyN") {
        event.preventDefault();
        navigate({ name: "new", projectId: null });
      } else if (route.name === "thread" && PANEL_KEYS[event.code]) {
        event.preventDefault();
        useUi.getState().togglePanel(PANEL_KEYS[event.code] ?? "diff");
      }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [route, rules]);
}
