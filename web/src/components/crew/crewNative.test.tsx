import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import {
  BOT_FACE_SPECS,
  NativeBotFace,
  TeamCollabStrip,
  type BotFaceState,
  type TeamCollabBot,
} from "./index";

const ALL_STATES: readonly BotFaceState[] = [
  "idle",
  "thinking",
  "coding",
  "reviewing",
  "waiting",
  "done",
  "failed",
];

describe("NativeBotFace", () => {
  it.each(ALL_STATES)(
    "renders the %s state with canonical animation, ring, and accent tokens",
    (state) => {
      const spec = BOT_FACE_SPECS[state];
      const { container } = render(<NativeBotFace state={state} />);
      const face = container.querySelector<HTMLElement>(".crew-native-face");
      expect(face).not.toBeNull();
      expect(face).toHaveAttribute("role", "img");
      expect(face).toHaveAttribute("data-state", state);
      expect(face).toHaveAttribute("data-role", spec.defaultRole);
      expect(face).toHaveAttribute("data-animation", spec.animation);
      expect(face).toHaveAttribute("data-ring-token", spec.ringToken);
      expect(face).toHaveAttribute("data-accent-token", spec.accentToken);
      expect(face).toHaveClass(`crew-state-${state}`, `crew-role-${spec.defaultRole}`);
      expect(container.querySelector("svg.crew-native-face-svg")).not.toBeNull();
    },
  );

  it("supports explicit role overrides, CSS data-size tokens, and custom accessible labels", () => {
    render(<NativeBotFace state="coding" role="researcher" size={36} label="Researcher coding" />);
    const face = screen.getByRole("img", { name: "Researcher coding" });
    expect(face).toHaveAttribute("data-role", "researcher");
    expect(face).toHaveAttribute("data-size", "36");
    expect(face).not.toHaveAttribute("style");
    expect(face).toHaveClass("crew-role-researcher", "crew-state-coding");
  });
});

describe("TeamCollabStrip", () => {
  const bots: TeamCollabBot[] = [
    { id: "chief", name: "Chief", role: "chief", state: "idle" },
    { id: "builder", name: "Builder", role: "builder", state: "coding", statusLabel: "Coding 1:42", active: true },
    { id: "reviewer", name: "Reviewer", role: "reviewer", state: "reviewing" },
  ];

  it("renders active bots, announces handoff politely, and fires selection callback", () => {
    const onSelectBot = vi.fn();
    render(
      <TeamCollabStrip
        bots={bots}
        handoff={{ from: "Chief", to: "Builder", label: "Implement Phase 5B" }}
        onSelectBot={onSelectBot}
      />,
    );

    const region = screen.getByRole("region", { name: "Crew collaboration" });
    expect(region).toHaveAttribute("data-pinned", "true");

    const status = screen.getByRole("status");
    expect(status).toHaveAttribute("aria-live", "polite");
    expect(status).toHaveAttribute("data-handoff-from", "Chief");
    expect(status).toHaveAttribute("data-handoff-to", "Builder");
    expect(status).toHaveTextContent("Implement Phase 5B");

    expect(screen.getAllByRole("listitem")).toHaveLength(3);
    const builderButton = screen.getByRole("button", { name: /Builder.*Coding 1:42/i });
    expect(builderButton).toHaveAttribute("data-active", "true");
    expect(builderButton).toHaveAttribute("aria-pressed", "true");
    expect(builderButton.querySelector(".crew-native-face")).toHaveAttribute("aria-hidden", "true");

    fireEvent.click(builderButton);
    expect(onSelectBot).toHaveBeenCalledTimes(1);
    expect(onSelectBot).toHaveBeenCalledWith(bots[1]);
  });

  it("omits the handoff live region when no handoff is active", () => {
    render(<TeamCollabStrip bots={bots} handoff={null} />);
    expect(screen.queryByRole("status")).toBeNull();
  });
});

describe("crewNative.css invariants", () => {
  const css = readFileSync(join(process.cwd(), "src/components/crew/crewNative.css"), "utf8");

  it("contains zero hardcoded hex colours", () => {
    expect(css.match(/#[0-9a-f]{3,8}\b/gi)).toBeNull();
  });

  it("animates only GPU-composited transform and opacity inside @keyframes", () => {
    const keyframes = Array.from(css.matchAll(/@keyframes\s+[\w-]+\s*\{([\s\S]*?)\n\}/g));
    expect(keyframes.length).toBeGreaterThanOrEqual(8);
    for (const [, body = ""] of keyframes) {
      const properties = Array.from(body.matchAll(/([a-z-]+)\s*:/gi), (m) => m[1]!.toLowerCase());
      expect(properties.length).toBeGreaterThan(0);
      for (const prop of properties) {
        expect(["transform", "opacity"]).toContain(prop);
      }
    }
  });

  it("provides a prefers-reduced-motion fallback using var(--m-reduce) and disables translation", () => {
    const reducedIndex = css.indexOf("@media (prefers-reduced-motion: reduce)");
    expect(reducedIndex).toBeGreaterThan(0);
    const reducedBlock = css.slice(reducedIndex);
    expect(reducedBlock).toContain("animation: none;");
    expect(reducedBlock).toContain("transform: none;");
    expect(reducedBlock).toContain("var(--m-reduce)");
  });
});
