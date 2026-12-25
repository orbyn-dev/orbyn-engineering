import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { FALLBACK_RULES } from "../../product/shell/shortcuts";
import {
  getScreenSharePrivacy,
  maskSensitiveDisplayText,
  SCREEN_SHARE_PRIVACY_EVENT,
  SCREEN_SHARE_PRIVACY_SHORTCUT,
  SCREEN_SHARE_PRIVACY_STORAGE_KEY,
  setScreenSharePrivacy,
  subscribeScreenSharePrivacy,
  toggleScreenSharePrivacy,
} from "./screenSharePrivacy";

beforeEach(() => {
  window.localStorage.clear();
  setScreenSharePrivacy(false);
});

afterEach(() => {
  vi.restoreAllMocks();
  window.localStorage.clear();
  setScreenSharePrivacy(false);
});

describe("screenSharePrivacy store", () => {
  it("persists state in localStorage and syncs the document root attribute", () => {
    expect(getScreenSharePrivacy()).toBe(false);
    expect(document.documentElement.getAttribute("data-privacy-mode")).toBeNull();

    expect(setScreenSharePrivacy(true)).toBe(true);
    expect(getScreenSharePrivacy()).toBe(true);
    expect(window.localStorage.getItem(SCREEN_SHARE_PRIVACY_STORAGE_KEY)).toBe("on");
    expect(document.documentElement.getAttribute("data-privacy-mode")).toBe("on");

    expect(toggleScreenSharePrivacy()).toBe(false);
    expect(getScreenSharePrivacy()).toBe(false);
    expect(window.localStorage.getItem(SCREEN_SHARE_PRIVACY_STORAGE_KEY)).toBeNull();
    expect(document.documentElement.getAttribute("data-privacy-mode")).toBeNull();
  });

  it("does not fail open when localStorage.setItem throws while getItem returns null", () => {
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new DOMException("QuotaExceededError", "QuotaExceededError");
    });
    vi.spyOn(Storage.prototype, "getItem").mockReturnValue(null);

    expect(setScreenSharePrivacy(true)).toBe(true);
    expect(getScreenSharePrivacy()).toBe(true);
    expect(document.documentElement.getAttribute("data-privacy-mode")).toBe("on");
  });

  it("synchronizes across components via CustomEvent and localStorage storage events only", () => {
    const listener = vi.fn();
    const rawEventListener = vi.fn();
    const unsub = subscribeScreenSharePrivacy(listener);
    window.addEventListener(SCREEN_SHARE_PRIVACY_EVENT, rawEventListener);

    try {
      setScreenSharePrivacy(true);
      expect(listener).toHaveBeenCalledWith(true);
      expect(rawEventListener).toHaveBeenCalledTimes(1);

      // Ignore storage events coming from sessionStorage.
      window.dispatchEvent(
        new StorageEvent("storage", {
          key: SCREEN_SHARE_PRIVACY_STORAGE_KEY,
          newValue: null,
          storageArea: window.sessionStorage,
        }),
      );
      expect(listener).toHaveBeenCalledTimes(1);

      window.localStorage.removeItem(SCREEN_SHARE_PRIVACY_STORAGE_KEY);
      window.dispatchEvent(
        new StorageEvent("storage", {
          key: SCREEN_SHARE_PRIVACY_STORAGE_KEY,
          newValue: null,
          storageArea: window.localStorage,
        }),
      );
      expect(listener).toHaveBeenLastCalledWith(false);
      expect(document.documentElement.getAttribute("data-privacy-mode")).toBeNull();
    } finally {
      unsub();
      window.removeEventListener(SCREEN_SHARE_PRIVACY_EVENT, rawEventListener);
    }
  });

  it("uses a non-conflicting fallback keyboard shortcut", () => {
    const privacyRules = FALLBACK_RULES.filter((rule) => rule.command === "privacy.toggle");
    expect(privacyRules).toHaveLength(1);
    expect(privacyRules[0]?.key).toBe(SCREEN_SHARE_PRIVACY_SHORTCUT);

    const sameKey = FALLBACK_RULES.filter((rule) => rule.key === SCREEN_SHARE_PRIVACY_SHORTCUT);
    expect(sameKey).toHaveLength(1);
  });
});

describe("maskSensitiveDisplayText", () => {
  it("masks macOS, Linux, and Windows user home paths while preserving trailing punctuation and line numbers", () => {
    expect(maskSensitiveDisplayText("Opened /Users/alice/Documents/secret.txt")).toBe(
      "Opened /Users/[REDACTED]/Documents/secret.txt",
    );
    expect(maskSensitiveDisplayText("See (/Users/alice) and /Users/alice:42 and /Users/alice.smith/app.")).toBe(
      "See (/Users/[REDACTED]) and /Users/[REDACTED]:42 and /Users/[REDACTED]/app.",
    );
    expect(maskSensitiveDisplayText("See /Users/alice.")).toBe("See /Users/[REDACTED].");
    expect(maskSensitiveDisplayText("Repo at /home/bob/work/orbyn")).toBe(
      "Repo at /home/[REDACTED]/work/orbyn",
    );
    expect(maskSensitiveDisplayText("Config C:\\Users\\alice\\AppData\\config.json")).toBe(
      "Config C:\\Users\\[REDACTED]\\AppData\\config.json",
    );
    expect(maskSensitiveDisplayText("Path D:/Users/bob/projects/app")).toBe(
      "Path D:/Users/[REDACTED]/projects/app",
    );
  });

  it("masks API tokens including ghr_ and Bearer base64 padding", () => {
    expect(maskSensitiveDisplayText("key=sk-ant-api03-1234567890abcdef")).toBe(
      "key=[REDACTED_TOKEN]",
    );
    expect(maskSensitiveDisplayText("token=ghp_1234567890abcdefghij123456")).toBe(
      "token=[REDACTED_TOKEN]",
    );
    expect(maskSensitiveDisplayText("refresh=ghr_1234567890abcdefghij123456")).toBe(
      "refresh=[REDACTED_TOKEN]",
    );
    expect(maskSensitiveDisplayText("slack=xoxb-1234567890-abcdef12345")).toBe(
      "slack=[REDACTED_TOKEN]",
    );
    expect(maskSensitiveDisplayText("aws=AKIAIOSFODNN7EXAMPLE")).toBe(
      "aws=[REDACTED_TOKEN]",
    );
    expect(maskSensitiveDisplayText("Authorization: Bearer dGVzdC10b2tlbi12YWx1ZQ==")).toBe(
      "Authorization: Bearer [REDACTED_TOKEN]",
    );
  });

  it("masks sensitive URL query tokens and authority credentials including @ in passwords", () => {
    expect(
      maskSensitiveDisplayText(
        "Visit https://api.example.com/v1/items?token=secret123&page=2&api_key=xyz789#top.",
      ),
    ).toBe("Visit https://api.example.com/v1/items?token=[REDACTED]&page=2&api_key=[REDACTED]#top.");

    expect(
      maskSensitiveDisplayText("Clone https://alice:p@ss@git.example.com/org/repo.git"),
    ).toBe("Clone https://[REDACTED]@git.example.com/org/repo.git");
  });

  it("masks email addresses, respects enabled=false, and avoids ReDoS on pathological input", () => {
    const sample = "Contact alice.dev+ops@example.com for /Users/alice/app";
    expect(maskSensitiveDisplayText(sample, true)).toBe(
      "Contact [REDACTED_EMAIL] for /Users/[REDACTED]/app",
    );
    expect(maskSensitiveDisplayText(sample, false)).toBe(sample);
    expect(maskSensitiveDisplayText("")).toBe("");

    const pathological = "a.".repeat(25_000) + "!";
    const start = performance.now();
    expect(maskSensitiveDisplayText(pathological)).toBe(pathological);
    expect(performance.now() - start).toBeLessThan(200);
  });
});
