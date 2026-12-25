// @vitest-environment node
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

const DIR = join(process.cwd(), "src/features/crew/bot-faces");
const cssText = [
  readFileSync(join(DIR, "botFaces.css"), "utf8"),
  readFileSync(join(DIR, "botFacesReactions.css"), "utf8"),
].join("\n");

describe("botFaces.css animation and token rules", () => {
  it("defines only GPU-composited transform and opacity inside @keyframes", () => {
    const keyframeBlocks = [...cssText.matchAll(/@keyframes\s+([a-z0-9-]+)\s*\{([\s\S]*?\})\s*\}/gi)];
    // Check the exact motion inventory, including the replacement for the old waiting loops.
    const expected = [
      "type", "look", "halo-think", "bob", "halo-work", "dot-pulse", "compact", "spin",
      "scan", "tilt", "sheen", "crown", "visor", "accent", "eye-focus", "halo-compact",
      "halo-wait", "think-dot",
      "rx-assigned", "rx-assigned-eyes", "rx-reading", "rx-reading-eyes",
      "rx-building", "rx-building-eyes", "rx-waiting", "rx-waiting-eyes",
      "rx-handoff-send", "rx-handoff-send-eyes", "rx-handoff-receive", "rx-handoff-receive-eyes",
      "rx-handoff-send-down", "rx-handoff-send-down-eyes",
      "rx-verified", "rx-verified-eyes", "rx-verified-smile", "rx-failure", "rx-halo",
    ];
    expect(keyframeBlocks.map((match) => match[1]).sort()).toEqual(expected.map((name) => `bf-${name}`).sort());
    for (const [, name, body = ""] of keyframeBlocks) {
      const properties = [...body.matchAll(/([a-z-]+)\s*:/gi)].map((m) => m[1]!.toLowerCase());
      expect(properties.length, name).toBeGreaterThan(0);
      for (const prop of properties) {
        expect(["transform", "opacity"], `${name} uses ${prop}`).toContain(prop);
      }
    }
  });

  it("matches the Pass 618 reaction timings, easing and static alternatives", () => {
    const timings: Record<string, [number, string]> = {
      assigned: [320, "cubic-bezier(0.22, 1, 0.36, 1)"],
      reading: [600, "cubic-bezier(0.4, 0, 0.2, 1)"],
      building: [480, "cubic-bezier(0.4, 0, 0.2, 1)"],
      waiting: [350, "cubic-bezier(0.22, 1, 0.36, 1)"],
      handoff: [420, "cubic-bezier(0.22, 1, 0.36, 1)"],
      verified: [700, "cubic-bezier(0.22, 1, 0.36, 1)"],
      failure: [180, "ease-out"],
    };
    for (const [kind, [ms, easing]] of Object.entries(timings)) {
      expect(cssText).toContain(`[data-reaction="${kind}"]`);
      expect(cssText).toContain(`--bf-rx-duration: ${ms}ms`);
      expect(cssText).toContain(`--bf-rx-ease: ${easing}`);
    }
    for (const kind of ["assigned", "reading", "building", "waiting", "verified"]) {
      expect(cssText).toContain(`[data-reaction-static="${kind}"]`);
    }
    expect(cssText).toMatch(/@media\s*\(prefers-reduced-motion:\s*no-preference\)[\s\S]*\[data-reaction="assigned"\]/);
    expect(cssText).toMatch(/\[data-anim-mode="expressive"\]\[data-reaction\]/);
    // Pass 619: reading leans 2° subtle / 4° expressive with a 2 px shift, and handoff follows layout.
    expect(cssText).toContain("--bf-rx-lean: 2deg");
    expect(cssText).toContain("--bf-rx-shift: 2px");
    expect(cssText).toMatch(/\[data-anim-mode="expressive"\]\[data-reaction="reading"\]\s*\{\s*--bf-rx-lean:\s*4deg/);
    expect(cssText).toContain('data-reaction-direction="down"');
    expect(cssText).toContain("bf-rx-handoff-send-down");
  });

  it("halts animations under [data-animated='false'], prefers-reduced-motion: reduce, and keeps failed static", () => {
    const faintToken = ["--color", "faint"].join("-");
    expect(cssText).toMatch(/@media\s*\(prefers-reduced-motion:\s*reduce\)[\s\S]*animation:\s*none\s*!important/);
    expect(cssText).toMatch(/@media\s*\(prefers-reduced-motion:\s*reduce\)[\s\S]*transition:\s*none\s*!important/);
    expect(cssText).toContain('[data-animated="false"]');
    expect(cssText).toContain('[data-anim-mode="off"]');
    expect(cssText).toContain('[data-anim-mode="expressive"]');
    expect(cssText).toContain(".bf-shell");
    expect(cssText).toContain(".bf-sheen");
    expect(cssText).toContain(".bf-eye-l");
    expect(cssText).not.toMatch(/\[data-state="failed"\][^}]*animation:\s*bf-/);
    expect(cssText).not.toMatch(/#[0-9a-f]{3,8}\b/i);
    expect(cssText).not.toContain(faintToken);
    expect(cssText).not.toContain(".bfp-");
    expect(cssText).not.toContain("--bf-eye");
    // 16px/24px compact avatars must not be killed with animation: none !important.
    expect(cssText).not.toMatch(/\[data-size="16"\][^}]*animation:\s*none\s*!important/);
    expect(cssText).not.toMatch(/\[data-compact="true"\][^}]*animation:\s*none\s*!important/);
  });
});
