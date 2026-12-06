import { describe, expect, it, vi } from "vitest";
import { profileFixtures } from "../../../../mock/profiles";
import type { Thread } from "../../../api/types";
import { profileMenuItems } from "../../profiles";
import { controlsMenuItems } from "./controlsMenu";

const thread = {
  id: "t1",
  project_id: "p1",
  title: "Thread",
  engine: "claude",
  model: "claude-opus",
  cwd: "/r",
  worktree: null,
  skill_profile: null,
  scratch: false,
  active_run: null,
  last_run_state: null,
  created_at: "",
  updated_at: "",
  lifecycle: { permission_mode: "supervised" },
} as unknown as Thread;

const baseInput = () => ({
  thread,
  model: null,
  engineName: "Claude",
  effortShown: false,
  effortLevel: null,
  busy: false,
  unmanaged: false,
  access: "supervised" as const,
  traits: { openAt: vi.fn() },
});

describe("controlsMenuItems", () => {
  it("omits Profile when profiles are unavailable, not ready, or thread is unmanaged", () => {
    expect(controlsMenuItems(baseInput()).map((item) => item.label)).not.toContain("Profile");
    expect(
      controlsMenuItems({
        ...baseInput(),
        profiles: { ready: false, busy: false, items: () => [] },
      }).map((item) => item.label),
    ).not.toContain("Profile");
    expect(
      controlsMenuItems({
        ...baseInput(),
        unmanaged: true,
        profiles: { ready: true, busy: false, items: () => [{ label: "No profile" }] },
      }).map((item) => item.label),
    ).not.toContain("Profile");
  });

  it("includes a Profile submenu with No profile, current selection mark, disabled non-startable reason, and apply callback", () => {
    const onClear = vi.fn();
    const onSelect = vi.fn();
    const fixtures = profileFixtures();
    const items = controlsMenuItems({
      ...baseInput(),
      profiles: {
        ready: true,
        busy: false,
        items: (options) =>
          profileMenuItems({
            profiles: fixtures,
            activeId: "builtin:careful",
            activeName: "Careful",
            engineName: (id) => (id === null ? "Keep the thread’s engine" : id === "codex" ? "Codex" : "Claude"),
            includeNoProfile: options?.includeNoProfile,
            onClear,
            onSelect,
          }),
      },
    });

    const profileEntry = items.find((item) => item.label === "Profile");
    expect(profileEntry).toBeDefined();
    expect(profileEntry?.disabled).toBe(false);
    const children = profileEntry?.children ?? [];
    expect(children[0]?.label).toBe("No profile");
    expect(children[0]?.selected).toBe(false);
    expect(children[0]?.leadCheck).toBe(true);

    const careful = children.find((item) => item.label === "Careful");
    expect(careful?.selected).toBe(true);
    expect(careful?.leadCheck).toBe(true);
    expect(careful?.separatorBefore).toBe(true);

    const unavailable = children.find((item) => item.label === "Codex builder");
    expect(unavailable?.disabled).toBe(true);
    expect(unavailable?.title).toContain("Codex is not installed.");

    const fast = children.find((item) => item.label === "Fast");
    fast?.onSelect?.();
    expect(onSelect).toHaveBeenCalledWith(expect.objectContaining({ id: "builtin:fast" }));

    children[0]?.onSelect?.();
    expect(onClear).toHaveBeenCalledTimes(1);
  });

  it("marks No profile selected when no profile is applied and disables Profile while busy", () => {
    const fixtures = profileFixtures();
    const items = controlsMenuItems({
      ...baseInput(),
      busy: true,
      profiles: {
        ready: true,
        busy: false,
        items: (options) =>
          profileMenuItems({
            profiles: fixtures,
            engineName: (id) => id ?? "Keep the thread’s engine",
            includeNoProfile: options?.includeNoProfile,
            onSelect: vi.fn(),
          }),
      },
    });
    const profileEntry = items.find((item) => item.label === "Profile");
    expect(profileEntry?.disabled).toBe(true);
    expect(profileEntry?.children?.[0]).toMatchObject({ label: "No profile", selected: true, leadCheck: true });
  });
});
