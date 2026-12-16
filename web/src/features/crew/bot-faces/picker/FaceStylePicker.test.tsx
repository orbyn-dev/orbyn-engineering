import { useState } from "react";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { useUi } from "../../../../product/state/ui";
import { BOT_FACE_STYLES } from "../styles/meta";
import { BotFaceStyleButton } from "./BotFaceStyleButton";
import { FaceStylePicker } from "./FaceStylePicker";

const pickerCss = readFileSync(
  join(process.cwd(), "src/features/crew/bot-faces/picker/faceStylePicker.css"),
  "utf8",
);

beforeEach(() => {
  useUi.setState({ botAnimations: true, botAnimMode: "subtle", botFaceStyle: "mochi" });
});

describe("FaceStylePicker", () => {
  it("renders all 8 Baby-Founder styles as live SVG radio tiles with radiogroup semantics", () => {
    const onChange = vi.fn();
    render(<FaceStylePicker value="mochi" onChange={onChange} previewRole="builder" />);

    const group = screen.getByRole("radiogroup", { name: "Bot face style" });
    expect(group).toBeInTheDocument();

    const radios = screen.getAllByRole("radio");
    expect(radios).toHaveLength(8);

    for (const meta of BOT_FACE_STYLES) {
      const tile = screen.getByRole("radio", { name: meta.label });
      expect(tile).toHaveAttribute("aria-checked", meta.id === "mochi" ? "true" : "false");
      const faceRoot = tile.querySelector(".bf-root");
      expect(faceRoot).toHaveAttribute("data-face-style", meta.id);
      expect(faceRoot).toHaveAttribute("data-role", "builder");
      expect(tile.querySelector("svg")).not.toBeNull();
    }
  });

  it("supports click selection and roving arrow-key navigation across all 8 tiles", () => {
    const onChange = vi.fn();
    render(<FaceStylePicker value="mochi" onChange={onChange} />);

    fireEvent.click(screen.getByRole("radio", { name: "Doodle" }));
    expect(onChange).toHaveBeenCalledWith("doodle");

    const mochiTile = screen.getByRole("radio", { name: "Mochi" });
    mochiTile.focus();
    expect(mochiTile).toHaveFocus();

    fireEvent.keyDown(mochiTile, { key: "ArrowRight" });
    expect(screen.getByRole("radio", { name: "Baby Boss" })).toHaveFocus();
    expect(onChange).toHaveBeenCalledWith("baby_boss");

    fireEvent.keyDown(screen.getByRole("radio", { name: "Baby Boss" }), { key: "ArrowDown" });
    expect(screen.getByRole("radio", { name: "Doodle" })).toHaveFocus();
    expect(onChange).toHaveBeenCalledWith("doodle");

    fireEvent.keyDown(screen.getByRole("radio", { name: "Doodle" }), { key: "ArrowLeft" });
    expect(screen.getByRole("radio", { name: "Coffee Hoodie" })).toHaveFocus();
    expect(onChange).toHaveBeenCalledWith("coffee_hoodie");

    fireEvent.keyDown(screen.getByRole("radio", { name: "Coffee Hoodie" }), { key: "ArrowUp" });
    expect(screen.getByRole("radio", { name: "Mochi" })).toHaveFocus();
    expect(onChange).toHaveBeenCalledWith("mochi");
  });
});

describe("BotFaceStyleButton", () => {
  it("opens popover, selects a new style, closes on selection or Escape, and returns focus", () => {
    const onChange = vi.fn();
    render(
      <BotFaceStyleButton
        role="designer"
        botName="Designer"
        value="mochi"
        onChange={onChange}
      />,
    );

    const trigger = screen.getByRole("button", { name: "Change face style for Designer: Mochi" });
    expect(trigger).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByRole("dialog")).toBeNull();

    fireEvent.click(trigger);
    expect(trigger).toHaveAttribute("aria-expanded", "true");
    const dialog = screen.getByRole("dialog", { name: "Face style for Designer" });
    expect(dialog).toBeInTheDocument();
    expect(trigger).toHaveAttribute("aria-controls", dialog.id);
    expect(screen.getByRole("radio", { name: "Mochi" })).toHaveFocus();

    fireEvent.click(screen.getByRole("radio", { name: "Peek-a-Boo" }));
    expect(onChange).toHaveBeenCalledWith("peek_a_boo");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(trigger).not.toHaveAttribute("aria-controls");
    expect(trigger).toHaveFocus();

    fireEvent.click(trigger);
    expect(screen.getByRole("dialog")).toBeInTheDocument();
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(trigger).toHaveFocus();
  });

  it("keeps popover open while arrow/Home/End browsing and commits on Enter", () => {
    function Harness() {
      const [value, setValue] = useState<"mochi" | "baby_boss" | "peek_a_boo" | "cap_baby" | "coffee_hoodie" | "doodle" | "pixel" | "ahoge">("mochi");
      return <BotFaceStyleButton role="builder" botName="Builder" value={value} onChange={setValue} />;
    }
    render(<Harness />);

    const trigger = screen.getByRole("button", { name: "Change face style for Builder: Mochi" });
    fireEvent.click(trigger);
    expect(screen.getByRole("dialog")).toBeInTheDocument();

    const mochiTile = screen.getByRole("radio", { name: "Mochi" });
    fireEvent.keyDown(mochiTile, { key: "ArrowRight" });
    expect(screen.getByRole("dialog")).toBeInTheDocument();
    expect(screen.getByRole("radio", { name: "Baby Boss" })).toHaveFocus();
    expect(screen.getByRole("radio", { name: "Baby Boss" })).toHaveAttribute("aria-checked", "true");

    fireEvent.keyDown(screen.getByRole("radio", { name: "Baby Boss" }), { key: "ArrowDown" });
    expect(screen.getByRole("dialog")).toBeInTheDocument();
    expect(screen.getByRole("radio", { name: "Doodle" })).toHaveFocus();

    fireEvent.keyDown(screen.getByRole("radio", { name: "Doodle" }), { key: "End" });
    expect(screen.getByRole("dialog")).toBeInTheDocument();
    expect(screen.getByRole("radio", { name: "Ahoge" })).toHaveFocus();

    fireEvent.keyDown(screen.getByRole("radio", { name: "Ahoge" }), { key: "Home" });
    expect(screen.getByRole("dialog")).toBeInTheDocument();
    expect(screen.getByRole("radio", { name: "Mochi" })).toHaveFocus();

    fireEvent.keyDown(screen.getByRole("radio", { name: "Mochi" }), { key: "ArrowRight" });
    fireEvent.keyDown(screen.getByRole("radio", { name: "Baby Boss" }), { key: "Enter" });
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(screen.getByRole("button", { name: "Change face style for Builder: Baby Boss" })).toHaveFocus();
  });

  it("supports disabled prop and closes popover if disabled becomes true", () => {
    const { rerender } = render(
      <BotFaceStyleButton role="reviewer" botName="Reviewer" value="mochi" onChange={vi.fn()} />,
    );
    const trigger = screen.getByRole("button", { name: "Change face style for Reviewer: Mochi" });
    fireEvent.click(trigger);
    expect(screen.getByRole("dialog")).toBeInTheDocument();

    rerender(
      <BotFaceStyleButton role="reviewer" botName="Reviewer" value="mochi" onChange={vi.fn()} disabled />,
    );
    expect(trigger).toBeDisabled();
    expect(screen.queryByRole("dialog")).toBeNull();

    fireEvent.click(trigger);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("closes popover on outside pointerdown but stays open when clicking inside the portaled dialog", () => {
    const { container } = render(
      <div style={{ overflow: "hidden" }}>
        <BotFaceStyleButton role="qa" botName="QA" value="pixel" onChange={vi.fn()} />
        <button type="button">Outside</button>
      </div>,
    );

    const trigger = screen.getByRole("button", { name: "Change face style for QA: Pixel" });
    fireEvent.click(trigger);
    const dialog = screen.getByRole("dialog");
    expect(dialog.parentElement).toBe(document.body);
    expect(container.querySelector('[role="dialog"]')).toBeNull();

    fireEvent.pointerDown(dialog);
    expect(screen.getByRole("dialog")).toBeInTheDocument();

    fireEvent.pointerDown(screen.getByRole("button", { name: "Outside" }));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("positions fixed popover above trigger when bottom space is tight and clamps horizontally on resize", () => {
    const innerW = vi.spyOn(window, "innerWidth", "get").mockReturnValue(500);
    const innerH = vi.spyOn(window, "innerHeight", "get").mockReturnValue(400);
    try {
      render(<BotFaceStyleButton role="builder" botName="Builder" value="mochi" onChange={vi.fn()} />);
      const trigger = screen.getByRole("button", { name: "Change face style for Builder: Mochi" });
      vi.spyOn(trigger, "getBoundingClientRect").mockReturnValue({
        top: 320,
        bottom: 360,
        left: 420,
        right: 460,
        width: 40,
        height: 40,
        x: 420,
        y: 320,
        toJSON: () => ({}),
      });

      fireEvent.click(trigger);
      const dialog = screen.getByRole("dialog");
      // Space below (34px) < fallback height (192px): flips above (320 - 6 - 192 = 122px)
      // Clamped horizontally: maxLeft = 500 - 368 - 12 = 120px
      expect(dialog).toHaveStyle({ top: "122px", left: "120px" });

      innerW.mockReturnValue(600);
      fireEvent(window, new Event("resize"));
      expect(dialog).toHaveStyle({ left: "220px" });
    } finally {
      innerW.mockRestore();
      innerH.mockRestore();
    }
  });
});

describe("faceStylePicker.css token compliance", () => {
  it("keeps the faint step off text and uses fixed portaled sizing", () => {
    const faintToken = ["--color", "faint"].join("-");
    expect(pickerCss).not.toContain(faintToken);
    expect(pickerCss).toContain("position: fixed;");
    expect(pickerCss).toContain("min(368px, calc(100vw - 24px))");
    expect(pickerCss).toContain("font-size: 10.5px;");
    expect(pickerCss).toContain(".bf-style-btn:not(:disabled):hover");
    expect(pickerCss).toContain(".bf-style-btn:disabled");
  });
});
