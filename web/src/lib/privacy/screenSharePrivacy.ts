import { useEffect, useState } from "react";

export const SCREEN_SHARE_PRIVACY_STORAGE_KEY = "orbyn.screenSharePrivacy";
export const SCREEN_SHARE_PRIVACY_EVENT = "orbyn:screen-share-privacy-change";
export const SCREEN_SHARE_PRIVACY_SHORTCUT = "mod+alt+p";

let fallbackEnabled = false;
let storageWriteFailed = false;

function readPersistedPrivacy(): boolean | null {
  if (typeof window === "undefined") return null;
  try {
    const raw = window.localStorage.getItem(SCREEN_SHARE_PRIVACY_STORAGE_KEY);
    if (raw === null) return false;
    return raw === "on" || raw === "true" || raw === "1";
  } catch {
    return null;
  }
}

export function getScreenSharePrivacy(): boolean {
  if (storageWriteFailed) return fallbackEnabled;
  const persisted = readPersistedPrivacy();
  if (persisted !== null) {
    fallbackEnabled = persisted;
    return persisted;
  }
  return fallbackEnabled;
}

export function syncPrivacyModeRootAttribute(enabled: boolean): void {
  if (typeof document === "undefined") return;
  if (enabled) {
    document.documentElement.setAttribute("data-privacy-mode", "on");
  } else {
    document.documentElement.removeAttribute("data-privacy-mode");
  }
}

export function setScreenSharePrivacy(enabled: boolean): boolean {
  fallbackEnabled = enabled;
  if (typeof window !== "undefined") {
    try {
      if (enabled) {
        window.localStorage.setItem(SCREEN_SHARE_PRIVACY_STORAGE_KEY, "on");
      } else {
        window.localStorage.removeItem(SCREEN_SHARE_PRIVACY_STORAGE_KEY);
      }
      storageWriteFailed = false;
    } catch {
      storageWriteFailed = true;
    }
  }
  syncPrivacyModeRootAttribute(enabled);
  if (typeof window !== "undefined") {
    window.dispatchEvent(
      new CustomEvent<{ enabled: boolean }>(SCREEN_SHARE_PRIVACY_EVENT, {
        detail: { enabled },
      }),
    );
  }
  return enabled;
}

export function toggleScreenSharePrivacy(): boolean {
  return setScreenSharePrivacy(!getScreenSharePrivacy());
}

export function subscribeScreenSharePrivacy(
  listener: (enabled: boolean) => void,
): () => void {
  if (typeof window === "undefined") return () => {};

  const onPrivacyEvent = (event: Event) => {
    const detail = (event as CustomEvent<{ enabled?: boolean }>).detail;
    const next = typeof detail?.enabled === "boolean" ? detail.enabled : getScreenSharePrivacy();
    fallbackEnabled = next;
    syncPrivacyModeRootAttribute(next);
    listener(next);
  };

  const onStorage = (event: StorageEvent) => {
    if (event.storageArea && event.storageArea !== window.localStorage) return;
    if (event.key !== null && event.key !== SCREEN_SHARE_PRIVACY_STORAGE_KEY) return;
    storageWriteFailed = false;
    const next = getScreenSharePrivacy();
    syncPrivacyModeRootAttribute(next);
    listener(next);
  };

  window.addEventListener(SCREEN_SHARE_PRIVACY_EVENT, onPrivacyEvent);
  window.addEventListener("storage", onStorage);
  return () => {
    window.removeEventListener(SCREEN_SHARE_PRIVACY_EVENT, onPrivacyEvent);
    window.removeEventListener("storage", onStorage);
  };
}

export function useScreenSharePrivacy() {
  const [enabled, setEnabledState] = useState<boolean>(() => getScreenSharePrivacy());

  useEffect(() => {
    const current = getScreenSharePrivacy();
    syncPrivacyModeRootAttribute(current);
    setEnabledState(current);
    return subscribeScreenSharePrivacy(setEnabledState);
  }, []);

  return {
    enabled,
    setEnabled: setScreenSharePrivacy,
    toggle: toggleScreenSharePrivacy,
  };
}

const URL_PATTERN = /\bhttps?:\/\/[^\s"'<>()]+/gi;
const SENSITIVE_QUERY_KEY =
  /^(?:access_token|api_?key|auth|client_secret|code|jwt|key|pass(?:wd|word)?|pwd|secret|session|sig(?:nature)?|token)$/i;

const BEARER_TOKEN_PATTERN = /\b(Bearer\s+)[A-Za-z0-9._~+/=-]{16,}/gi;
const API_TOKEN_PATTERN =
  /\b(?:sk-(?:ant-|proj-|live-|test-)?[A-Za-z0-9_-]{12,}|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|xox[baprs]-[A-Za-z0-9-]{10,}|AKIA[0-9A-Z]{16}|AIza[0-9A-Za-z_-]{20,})\b/g;
const EMAIL_PATTERN =
  /(?<![A-Za-z0-9._%+-])[A-Za-z0-9._%+-]{1,64}@[A-Za-z0-9.-]{1,253}\.[A-Za-z]{2,24}\b/g;
const POSIX_HOME_PATTERN = /(\/(?:Users|home)\/)([^/\s"'`<>|():;,!?]+)/g;
const WINDOWS_USER_BACKSLASH_PATTERN = /(\b[A-Za-z]:\\Users\\)([^\\\s"'`<>|():;,!?]+)/gi;
const WINDOWS_USER_SLASH_PATTERN = /(\b[A-Za-z]:\/Users\/)([^/\s"'`<>|():;,!?]+)/gi;

function redactHomeSegment(_match: string, prefix: string, user: string): string {
  const trailingDots = user.match(/\.+$/)?.[0] ?? "";
  return `${prefix}[REDACTED]${trailingDots}`;
}

function redactUrl(rawUrl: string): string {
  const trailing = rawUrl.match(/[.,;:!?]+$/)?.[0] ?? "";
  const candidate = trailing ? rawUrl.slice(0, -trailing.length) : rawUrl;
  let result = candidate.replace(/(https?:\/\/)[^/?#\s]+@/i, "$1[REDACTED]@");
  const queryStart = result.indexOf("?");
  if (queryStart !== -1) {
    const hashStart = result.indexOf("#", queryStart);
    const before = result.slice(0, queryStart + 1);
    const query = hashStart === -1 ? result.slice(queryStart + 1) : result.slice(queryStart + 1, hashStart);
    const hash = hashStart === -1 ? "" : result.slice(hashStart);
    const maskedQuery = query
      .split("&")
      .map((pair) => {
        const eq = pair.indexOf("=");
        if (eq === -1) return pair;
        const key = pair.slice(0, eq);
        if (SENSITIVE_QUERY_KEY.test(key)) {
          return `${key}=[REDACTED]`;
        }
        return pair;
      })
      .join("&");
    result = `${before}${maskedQuery}${hash}`;
  }
  return `${result}${trailing}`;
}

/**
 * Pure display-text redaction helper for Screen-Sharing Privacy Mode.
 * Masks macOS/Linux/Windows home paths, API tokens, URL query tokens/credentials, and emails.
 */
export function maskSensitiveDisplayText(input: string, enabled = true): string {
  if (!enabled || !input) return input;
  let masked = input.replace(URL_PATTERN, redactUrl);
  masked = masked.replace(BEARER_TOKEN_PATTERN, "$1[REDACTED_TOKEN]");
  masked = masked.replace(API_TOKEN_PATTERN, "[REDACTED_TOKEN]");
  masked = masked.replace(EMAIL_PATTERN, "[REDACTED_EMAIL]");
  masked = masked.replace(POSIX_HOME_PATTERN, redactHomeSegment);
  masked = masked.replace(WINDOWS_USER_BACKSLASH_PATTERN, redactHomeSegment);
  masked = masked.replace(WINDOWS_USER_SLASH_PATTERN, redactHomeSegment);
  return masked;
}
