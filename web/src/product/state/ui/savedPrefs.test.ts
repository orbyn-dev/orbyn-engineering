import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { PREFS_KEY, defaults } from "./defaults";
import { pendingLegacyModelPrefs, savedPrefs } from "./savedPrefs";

const ALL_TRUE = {
  questions: true,
  approvals: true,
  blockedMerges: true,
  failingWatch: true,
  dailyDigest: true,
};

const putPrefs = (value: unknown) => localStorage.setItem(PREFS_KEY, JSON.stringify(value));

beforeEach(() => {
  localStorage.clear();
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("savedPrefs crewNotificationTriggers", () => {
  it("defaults all 5 triggers to true when storage is empty or predates the field", () => {
    expect(defaults.crewNotificationTriggers).toEqual(ALL_TRUE);
    expect(savedPrefs().crewNotificationTriggers).toEqual(ALL_TRUE);

    putPrefs({ crewNotifications: false });
    expect(savedPrefs().crewNotificationTriggers).toEqual(ALL_TRUE);
  });

  it("merges partial crewNotificationTriggers objects and defaults missing keys to true", () => {
    putPrefs({ crewNotificationTriggers: { questions: false, dailyDigest: false } });
    expect(savedPrefs().crewNotificationTriggers).toEqual({
      questions: false,
      approvals: true,
      blockedMerges: true,
      failingWatch: true,
      dailyDigest: false,
    });
  });

  it.each([null, "invalid", 123, ["questions"], true])(
    "falls back to all true when saved crewNotificationTriggers is non-object (%j)",
    (corrupt) => {
      putPrefs({ crewNotificationTriggers: corrupt });
      expect(savedPrefs().crewNotificationTriggers).toEqual(ALL_TRUE);
    },
  );

  it("replaces non-boolean trigger values with true while preserving valid booleans", () => {
    putPrefs({
      crewNotificationTriggers: {
        questions: "false",
        approvals: 0,
        blockedMerges: null,
        failingWatch: false,
        dailyDigest: { enabled: false },
      },
    });
    expect(savedPrefs().crewNotificationTriggers).toEqual({
      questions: true,
      approvals: true,
      blockedMerges: true,
      failingWatch: false,
      dailyDigest: true,
    });
  });

  it("persists full crewNotificationTriggers through setPrefs and restores them on reload", async () => {
    const custom = {
      questions: false,
      approvals: true,
      blockedMerges: false,
      failingWatch: true,
      dailyDigest: false,
    };
    vi.resetModules();
    const first = (await import("./index")).useUi;
    first.getState().setPrefs({ crewNotificationTriggers: custom });

    const stored = JSON.parse(localStorage.getItem(PREFS_KEY) ?? "{}") as { crewNotificationTriggers?: unknown };
    expect(stored.crewNotificationTriggers).toEqual(custom);

    vi.resetModules();
    const reloaded = (await import("./index")).useUi;
    expect(reloaded.getState().crewNotificationTriggers).toEqual(custom);
  });
});

it("strips legacy browser-local model lists from prefs and keeps them for the service migration", () => {
  localStorage.setItem("orbyn.prefs.migrated", "1");
  putPrefs({ theme: "dark", modelHidden: ["codex:a", "codex:a", 4, ""], modelOrder: ["codex:b", null] });
  const saved = savedPrefs();
  expect("modelHidden" in saved).toBe(false);
  expect("modelOrder" in saved).toBe(false);
  expect(pendingLegacyModelPrefs()).toEqual({ hidden: ["codex:a"], order: ["codex:b"] });
  expect(JSON.parse(localStorage.getItem(PREFS_KEY)!)).toEqual({ theme: "dark" });
});

it("cleans old browser recents in storage even after the preferences migration ran", () => {
  localStorage.setItem("orbyn.prefs.migrated", "1");
  putPrefs({ theme: "dark", recentUrls: [
    "http://localhost:3010/output?session=test#secret", "http://localhost:3010/output",
    "https://user:pass@example.com/private", "file:///private", null,
  ] });
  expect(savedPrefs().recentUrls).toEqual(["http://localhost:3010/output"]);
  expect(JSON.parse(localStorage.getItem(PREFS_KEY)!)).toEqual({ theme: "dark", recentUrls: ["http://localhost:3010/output"] });
});

describe("Point & Chat / Quick Launcher shortcut-split upgrade migration", () => {
  it("repairs a saved WebKit nonbreaking space without changing the Point and Chat modifiers", () => {
    const shortcut = { ...defaults.snapshotShortcut, key: "\u00a0", shift: true };
    putPrefs({ snapshotShortcut: shortcut });
    expect(savedPrefs().snapshotShortcut).toEqual({ ...shortcut, key: " " });
  });

  it("migrates legacy defaults (Alt+Space QL, Cmd+Shift+9 Snap Shot, snapshotEnabled:false) once", () => {
    putPrefs({
      quickLauncherShortcut: { kind: "chord", key: " ", mod: false, shift: false, alt: true, ctrl: false },
      snapshotShortcut: { kind: "chord", key: "9", mod: true, shift: true, alt: false, ctrl: false },
      snapshotEnabled: false,
    });
    const migrated = savedPrefs();
    expect(migrated.quickLauncherShortcut).toEqual({ kind: "chord", key: "k", mod: true, shift: true, alt: false, ctrl: false });
    expect(migrated.snapshotShortcut).toEqual({ kind: "chord", key: " ", mod: false, shift: false, alt: true, ctrl: false });
    expect(migrated.snapshotEnabled).toBe(true);

    // After the one-time migration ran, explicit user overrides stay preserved across reloads.
    putPrefs({
      quickLauncherShortcut: { kind: "chord", key: " ", mod: false, shift: false, alt: true, ctrl: false },
      snapshotShortcut: { kind: "chord", key: "9", mod: true, shift: true, alt: false, ctrl: false },
      snapshotEnabled: false,
    });
    const preserved = savedPrefs();
    expect(preserved.quickLauncherShortcut).toEqual({ kind: "chord", key: " ", mod: false, shift: false, alt: true, ctrl: false });
    expect(preserved.snapshotShortcut).toEqual({ kind: "chord", key: "9", mod: true, shift: true, alt: false, ctrl: false });
    expect(preserved.snapshotEnabled).toBe(false);
  });

  it("keeps the launcher off a custom Point & Chat chord from before the launcher existed", () => {
    const custom = { ...defaults.quickLauncherShortcut, key: "K" };
    putPrefs({ snapshotEnabled: true, snapshotShortcut: custom });

    const migrated = savedPrefs();
    expect(migrated.snapshotShortcut).toEqual(custom);
    expect(migrated.quickLauncherShortcut).toEqual({ kind: "chord", key: " ", mod: false, shift: false, alt: true, ctrl: false });
    const reloaded = savedPrefs();
    expect(reloaded.quickLauncherShortcut).toEqual(migrated.quickLauncherShortcut);
    expect(reloaded.snapshotShortcut).toEqual(custom);
  });

  it("repairs a marked profile missing the launcher without replaying migrations or overriding explicit choices", () => {
    localStorage.setItem("orbyn.prefs.migrated", "1");
    localStorage.setItem("orbyn.prefs.shortcutSplit.v1", "1");
    const custom = { ...defaults.quickLauncherShortcut, key: "K" };
    const original = { snapshotShortcut: custom, snapshotEnabled: false, projectFolders: false };
    putPrefs(original);
    const writes = vi.spyOn(Storage.prototype, "setItem");

    const repaired = savedPrefs();
    expect(repaired.quickLauncherShortcut).toEqual(defaults.snapshotShortcut);
    expect(JSON.parse(localStorage.getItem(PREFS_KEY)!)).toEqual({ ...original, quickLauncherShortcut: defaults.snapshotShortcut });
    expect(writes.mock.calls.map(([key]) => key)).toEqual([PREFS_KEY]);
    expect(savedPrefs().quickLauncherShortcut).toEqual(repaired.quickLauncherShortcut);
    expect(writes).toHaveBeenCalledTimes(1);

    putPrefs({ ...original, quickLauncherShortcut: defaults.quickLauncherShortcut });
    expect(savedPrefs().quickLauncherShortcut).toEqual(defaults.quickLauncherShortcut);
    expect(writes).toHaveBeenCalledTimes(2);
  });

  it("leaves fresh defaults and explicitly saved launcher shortcuts alone", () => {
    expect(savedPrefs().quickLauncherShortcut).toEqual(defaults.quickLauncherShortcut);
    localStorage.clear();
    const chosen = { ...defaults.quickLauncherShortcut, key: "g" };
    putPrefs({ snapshotShortcut: defaults.quickLauncherShortcut, quickLauncherShortcut: chosen });
    expect(savedPrefs().quickLauncherShortcut).toEqual(chosen);
  });

  it("preserves custom user chords and avoids introducing a collision during migration", () => {
    putPrefs({
      quickLauncherShortcut: { kind: "chord", key: "g", mod: false, shift: false, alt: true, ctrl: false },
      snapshotShortcut: { kind: "chord", key: "9", mod: true, shift: true, alt: false, ctrl: false },
    });
    const customQl = savedPrefs();
    expect(customQl.quickLauncherShortcut).toEqual({ kind: "chord", key: "g", mod: false, shift: false, alt: true, ctrl: false });
    expect(customQl.snapshotShortcut).toEqual({ kind: "chord", key: " ", mod: false, shift: false, alt: true, ctrl: false });

    // If the user explicitly bound Snap Shot to Cmd+Shift+K (even uppercase "K"), do not migrate Quick Launcher onto it.
    localStorage.clear();
    putPrefs({
      quickLauncherShortcut: { kind: "chord", key: " ", mod: false, shift: false, alt: true, ctrl: false },
      snapshotShortcut: { kind: "chord", key: "K", mod: true, shift: true, alt: false, ctrl: false },
    });
    const noCollision = savedPrefs();
    expect(noCollision.quickLauncherShortcut).toEqual({ kind: "chord", key: " ", mod: false, shift: false, alt: true, ctrl: false });
    expect(noCollision.snapshotShortcut).toEqual({ kind: "chord", key: "K", mod: true, shift: true, alt: false, ctrl: false });
  });
});
