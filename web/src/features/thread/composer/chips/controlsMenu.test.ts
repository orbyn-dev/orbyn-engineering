import { describe, expect, it, vi } from "vitest";
import type { Thread } from "../../../../api/types";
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
  it("omits any Profile submenu while preserving Model, Effort, Access, and Traits", () => {
    const openAt = vi.fn();
    const items = controlsMenuItems({
      ...baseInput(),
      effortShown: true,
      effortLevel: { label: "High" },
      traits: { openAt },
    });

    expect(items.map((item) => item.label)).toEqual([
      "claude-opus",
      "Effort: High",
      "Permissions: Supervised",
    ]);
    expect(items.map((item) => item.label)).not.toContain("Profile");

    const effortBtn = document.createElement("button");
    effortBtn.setAttribute("data-effort-trigger", "");
    document.body.appendChild(effortBtn);
    try {
      items[1]?.onSelect?.();
      expect(openAt).toHaveBeenCalledWith(effortBtn, false);
      items[2]?.onSelect?.();
      expect(openAt).toHaveBeenCalledWith(effortBtn, true);
    } finally {
      effortBtn.remove();
    }
  });

  it("omits Effort when effortShown is false and omits Permissions when unmanaged", () => {
    const items = controlsMenuItems({
      ...baseInput(),
      unmanaged: true,
    });
    expect(items.map((item) => item.label)).toEqual(["claude-opus"]);
    expect(items.map((item) => item.label)).not.toContain("Profile");
  });

  it("includes Explore consequences and Counterexamples when folded at tight widths, and omits primary items when includePrimary is false", () => {
    const items = controlsMenuItems({
      ...baseInput(),
      hasFutures: true,
      hasCounterexamples: true,
    });
    expect(items.map((item) => item.label)).toEqual([
      "claude-opus",
      "Permissions: Supervised",
      "Explore consequences",
      "Counterexamples",
    ]);

    const bar = document.createElement("div");
    const futuresBtn = document.createElement("button");
    futuresBtn.setAttribute("aria-label", "Explore consequences");
    const futuresClick = vi.fn();
    futuresBtn.addEventListener("click", futuresClick);
    const ceBtn = document.createElement("button");
    ceBtn.setAttribute("aria-label", "Counterexamples");
    const ceClick = vi.fn();
    ceBtn.addEventListener("click", ceClick);
    bar.append(futuresBtn, ceBtn);

    const crewOnly = controlsMenuItems({
      ...baseInput(),
      includePrimary: false,
      hasFutures: true,
      hasCounterexamples: true,
      container: bar,
    });
    expect(crewOnly.map((item) => item.label)).toEqual([
      "Explore consequences",
      "Counterexamples",
    ]);
    crewOnly[0]?.onSelect?.();
    crewOnly[1]?.onSelect?.();
    expect(futuresClick).toHaveBeenCalledTimes(1);
    expect(ceClick).toHaveBeenCalledTimes(1);
  });
});
