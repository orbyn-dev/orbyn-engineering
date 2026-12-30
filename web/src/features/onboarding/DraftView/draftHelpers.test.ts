// @vitest-environment node
import { describe, expect, it, vi } from "vitest";
import { branchNameSeed, checkoutMenuItems } from "./draftHelpers";

describe("the draft's branch-name seed", () => {
  it("normalizes the typed goal and cuts it at 50 characters plus an ellipsis", () => {
    expect(branchNameSeed("  Add   the login\ntimeout  ")).toBe("Add the login timeout");
    expect(branchNameSeed("Short goal")).toBe("Short goal");
    expect(branchNameSeed("x".repeat(50))).toBe("x".repeat(50));
    expect(branchNameSeed("x".repeat(60))).toBe(`${"x".repeat(50)}...`);
    expect(Array.from(branchNameSeed("🎉".repeat(60)))).toHaveLength(53);
  });
});

describe("checkoutMenuItems", () => {
  const earlier = ["approval-timeout", "fix-login", "perf-sweep"];
  const selectedLabels = (items: ReturnType<typeof checkoutMenuItems>) =>
    items.filter((item) => item.selected).map((item) => item.label);

  it("marks a single item current for current checkout, new worktree, and reused worktrees with or without a matching recent entry", () => {
    const setWorktree = vi.fn();
    const setReused = vi.fn();

    expect(selectedLabels(checkoutMenuItems({ worktree: null, reused: null, earlier, setWorktree, setReused }))).toEqual(["Current checkout"]);
    expect(selectedLabels(checkoutMenuItems({ worktree: "", reused: null, earlier, setWorktree, setReused }))).toEqual(["New worktree"]);
    expect(selectedLabels(checkoutMenuItems({ worktree: "", reused: "approval-timeout", earlier, setWorktree, setReused }))).toEqual(["New worktree"]);

    const matched = checkoutMenuItems({ worktree: "approval-timeout", reused: "approval-timeout", earlier, setWorktree, setReused });
    expect(selectedLabels(matched)).toEqual(["This worktree: approval-timeout"]);
    expect(matched.map((item) => item.label)).toEqual(["Current checkout", "This worktree: approval-timeout", "New worktree", "fix-login", "perf-sweep"]);
    expect(matched.find((item) => item.label === "fix-login")?.separatorBefore).toBe(true);

    const longPurpose = "audit-very-long-purpose-very-long-purpose-very-long-purpose-demo";
    const longMatched = checkoutMenuItems({ worktree: longPurpose, reused: longPurpose, earlier: [longPurpose, "fix-login"], setWorktree, setReused });
    expect(selectedLabels(longMatched)).toEqual([`This worktree: ${longPurpose}`]);
    expect(longMatched.map((item) => item.label)).toEqual(["Current checkout", `This worktree: ${longPurpose}`, "New worktree", "fix-login"]);

    const unmatched = checkoutMenuItems({ worktree: "older-worktree", reused: "older-worktree", earlier, setWorktree, setReused });
    expect(selectedLabels(unmatched)).toEqual(["This worktree: older-worktree"]);
    expect(unmatched.map((item) => item.label)).toEqual(["Current checkout", "This worktree: older-worktree", "New worktree", "approval-timeout", "fix-login", "perf-sweep"]);

    unmatched.find((item) => item.label === "fix-login")?.onSelect?.();
    expect(setWorktree).toHaveBeenCalledWith("fix-login");
    expect(setReused).toHaveBeenCalledWith("fix-login");

    matched.find((item) => item.label === "Current checkout")?.onSelect?.();
    expect(setWorktree).toHaveBeenCalledWith(null);
    expect(setReused).toHaveBeenCalledWith(null);
  });
});
