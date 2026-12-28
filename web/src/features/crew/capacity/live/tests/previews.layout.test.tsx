import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { CapacityPausedBoard } from "../../paused-board";
import { CapacityPausedCard } from "../../paused-card";

const designCss = readFileSync(resolve(__dirname, "../../../shared/design.css"), "utf8");

describe("Crew capacity preview narrow-viewport layout (UX-429, UX-430)", () => {
  it("gives paused board lanes a minimum width with horizontal scroll while preserving 40 px rails (UX-429)", () => {
    const { container } = render(<CapacityPausedBoard />);
    expect(container.querySelector(".cx-cwboard")).not.toBeNull();
    const cols = container.querySelectorAll(".cx-cwcol:not(.cx-crail)");
    const rails = container.querySelectorAll(".cx-cwcol.cx-crail");
    expect(cols).toHaveLength(5);
    expect(rails).toHaveLength(2);
    for (const lane of ["Queued", "Routed", "Running", "Verifying", "Needs you"]) {
      expect(screen.getByText(lane)).toBeInTheDocument();
    }
    expect(designCss).toMatch(/\.cx-cwboard\{[^}]*overflow-x:auto/);
    expect(designCss).toMatch(/\.cx-cwcol\{[^}]*min-width:190px;flex:1 0 190px/);
    expect(designCss).toMatch(/\.cx-cwcol\.cx-crail\{[^}]*min-width:40px;flex:0 0 40px/);
    expect(designCss).toMatch(/\.cx-cwcard \.cx-ca\{[^}]*flex-wrap:wrap/);
  });

  it("clamps the paused task preview dialog to the viewport and wraps its footer actions (UX-430)", () => {
    const { container } = render(<CapacityPausedCard />);
    const dlg = container.querySelector(".cx-cwdlg") as HTMLElement | null;
    expect(dlg).not.toBeNull();
    expect(dlg!.style.width).toMatch(/^min\(600px,/);
    expect(dlg!.style.width).toContain("100vw");
    expect(dlg!.style.width).not.toBe("600px");
    expect(screen.getByText("Paused: your review queue is over its limit")).toBeInTheDocument();
    expect(screen.getByText("Open the Review queue")).toBeInTheDocument();
    expect(designCss).toMatch(/\.cx-cwdlg\{[^}]*max-width:min\(100%,calc\(100vw - 24px\)\)/);
    expect(designCss).toMatch(/\.cx-cwdlg \.cx-ra\{[^}]*flex-wrap:wrap/);
    expect(designCss).toMatch(/\.cx-cwov\{[^}]*padding:12px/);
  });
});
