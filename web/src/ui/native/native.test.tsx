import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { DisclosureRow, PaneSplitter, StatusPill, UsageMeter, type StatusPillTone } from "./index";

describe("DisclosureRow", () => {
  it("toggles uncontrolled visibility and wires aria-expanded / aria-controls", () => {
    const onOpenChange = vi.fn();
    render(
      <DisclosureRow
        title="Changed files"
        count={4}
        meta="2m ago"
        action={<button type="button">Stage all</button>}
        onOpenChange={onOpenChange}
      >
        <div>Diff content</div>
      </DisclosureRow>,
    );

    const trigger = screen.getByRole("button", { name: /Changed files/i });
    const panelId = trigger.getAttribute("aria-controls");
    expect(panelId).toBeTruthy();
    const panel = document.getElementById(panelId!);
    expect(trigger).toHaveAttribute("aria-expanded", "false");
    expect(panel).toHaveAttribute("hidden");
    expect(screen.getByText("4")).toBeInTheDocument();
    expect(screen.getByText("2m ago")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Stage all" }));
    expect(trigger).toHaveAttribute("aria-expanded", "false");
    expect(onOpenChange).not.toHaveBeenCalled();

    fireEvent.click(trigger);
    expect(trigger).toHaveAttribute("aria-expanded", "true");
    expect(panel).not.toHaveAttribute("hidden");
    expect(onOpenChange).toHaveBeenCalledWith(true);

    fireEvent.click(trigger);
    expect(trigger).toHaveAttribute("aria-expanded", "false");
    expect(panel).toHaveAttribute("hidden");
    expect(onOpenChange).toHaveBeenLastCalledWith(false);
  });

  it("supports controlled open state and defaultOpen", () => {
    const onOpenChange = vi.fn();
    const { rerender } = render(
      <DisclosureRow title="Controlled" open={false} onOpenChange={onOpenChange}>
        <span>Body</span>
      </DisclosureRow>,
    );

    const trigger = screen.getByRole("button", { name: "Controlled" });
    expect(trigger).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(trigger);
    expect(onOpenChange).toHaveBeenCalledWith(true);
    expect(trigger).toHaveAttribute("aria-expanded", "false");

    rerender(
      <DisclosureRow title="Controlled" open onOpenChange={onOpenChange}>
        <span>Body</span>
      </DisclosureRow>,
    );
    expect(trigger).toHaveAttribute("aria-expanded", "true");
  });

  it("renders expanded initially when defaultOpen is true", () => {
    render(
      <DisclosureRow title="Initially open" defaultOpen>
        <span>Expanded body</span>
      </DisclosureRow>,
    );

    const trigger = screen.getByRole("button", { name: "Initially open" });
    const panel = document.getElementById(trigger.getAttribute("aria-controls")!);
    expect(trigger).toHaveAttribute("aria-expanded", "true");
    expect(panel).not.toHaveAttribute("hidden");
    expect(screen.getByText("Expanded body")).toBeVisible();
  });
});

describe("StatusPill", () => {
  it.each<[StatusPillTone, "dot" | "check" | "none"]>([
    ["working", "dot"],
    ["done", "check"],
    ["waiting", "dot"],
    ["failed", "dot"],
    ["purple", "dot"],
    ["preview", "none"],
    ["idle", "none"],
  ])("renders %s tone with %s indicator", (tone, indicator) => {
    const { container } = render(<StatusPill tone={tone} label={`Status ${tone}`} className="custom-pill" />);
    const pill = container.querySelector<HTMLElement>(".native-status-pill");
    expect(pill).toHaveAttribute("data-tone", tone);
    expect(pill).toHaveClass(`native-status-pill-${tone}`, "custom-pill");
    expect(screen.getByText(`Status ${tone}`)).toBeInTheDocument();
    expect(container.querySelector(".native-status-pill-dot") !== null).toBe(indicator === "dot");
    expect(container.querySelector("svg.native-status-pill-icon") !== null).toBe(indicator === "check");
  });
});

describe("UsageMeter", () => {
  it("clamps values to 0-100 and applies normal, warn (>=80), and danger (>=95) tones", () => {
    const { rerender, container } = render(
      <UsageMeter value={42} label="Context" valueLabel="42%" sublabel="42k / 100k tokens" />,
    );

    const bar = screen.getByRole("progressbar", { name: "Context" });
    expect(bar).toHaveAttribute("aria-valuenow", "42");
    expect(bar).toHaveAttribute("aria-valuemin", "0");
    expect(bar).toHaveAttribute("aria-valuemax", "100");
    expect(bar).toHaveAttribute("data-tone", "normal");
    expect(container.querySelector(".native-usage-meter-fill")).toHaveStyle({ width: "42%" });
    expect(screen.getByText("42k / 100k tokens")).toBeInTheDocument();

    rerender(<UsageMeter value={80} label="Context" />);
    expect(bar).toHaveAttribute("data-tone", "warn");
    expect(container.querySelector(".native-usage-meter-fill")).toHaveClass("native-usage-meter-fill-warn");

    rerender(<UsageMeter value={95} label="Context" />);
    expect(bar).toHaveAttribute("data-tone", "danger");
    expect(container.querySelector(".native-usage-meter-fill")).toHaveClass("native-usage-meter-fill-danger");

    rerender(<UsageMeter value={140} label="Context" />);
    expect(bar).toHaveAttribute("aria-valuenow", "100");
    expect(bar).toHaveAttribute("data-tone", "danger");
    expect(container.querySelector(".native-usage-meter-fill")).toHaveStyle({ width: "100%" });

    rerender(<UsageMeter value={-12} label="Context" />);
    expect(bar).toHaveAttribute("aria-valuenow", "0");
    expect(bar).toHaveAttribute("data-tone", "normal");
    expect(container.querySelector(".native-usage-meter-fill")).toHaveStyle({ width: "0%" });
  });
});

describe("PaneSplitter", () => {
  it("resizes via pointer drag and keyboard arrows (including Shift large step)", () => {
    const onDelta = vi.fn();
    const onResizeEnd = vi.fn();
    render(
      <PaneSplitter
        orientation="vertical"
        label="Resize sidebar"
        onDelta={onDelta}
        onResizeEnd={onResizeEnd}
      />,
    );

    const sep = screen.getByRole("separator", { name: "Resize sidebar" });
    expect(sep).toHaveAttribute("aria-orientation", "vertical");
    expect(sep).toHaveAttribute("tabindex", "0");

    const capture = vi.fn();
    const release = vi.fn();
    sep.setPointerCapture = capture;
    sep.hasPointerCapture = () => true;
    sep.releasePointerCapture = release;

    fireEvent.pointerDown(sep, { button: 0, pointerId: 1, clientX: 200 });
    expect(capture).toHaveBeenCalledWith(1);
    expect(sep).toHaveAttribute("data-dragging", "true");

    fireEvent.pointerMove(sep, { pointerId: 1, clientX: 224 });
    fireEvent.pointerMove(sep, { pointerId: 1, clientX: 214 });
    expect(onDelta).toHaveBeenNthCalledWith(1, 24);
    expect(onDelta).toHaveBeenNthCalledWith(2, -10);

    fireEvent.pointerUp(sep, { pointerId: 1, clientX: 214 });
    expect(release).toHaveBeenCalledWith(1);
    expect(sep).not.toHaveAttribute("data-dragging");
    expect(onResizeEnd).toHaveBeenCalledTimes(1);

    onDelta.mockClear();
    onResizeEnd.mockClear();

    fireEvent.keyDown(sep, { key: "ArrowRight" });
    fireEvent.keyDown(sep, { key: "ArrowLeft", shiftKey: true });
    fireEvent.keyDown(sep, { key: "ArrowUp" });
    expect(onDelta).toHaveBeenNthCalledWith(1, 16);
    expect(onDelta).toHaveBeenNthCalledWith(2, -48);
    expect(onDelta).toHaveBeenCalledTimes(2);
    expect(onResizeEnd).toHaveBeenCalledTimes(2);
  });

  it("handles horizontal pointer drag and Up/Down keyboard arrows", () => {
    const onDelta = vi.fn();
    const onResizeEnd = vi.fn();
    render(
      <PaneSplitter
        orientation="horizontal"
        label="Resize terminal"
        step={10}
        largeStep={30}
        onDelta={onDelta}
        onResizeEnd={onResizeEnd}
      />,
    );

    const sep = screen.getByRole("separator", { name: "Resize terminal" });
    expect(sep).toHaveAttribute("aria-orientation", "horizontal");

    fireEvent.pointerDown(sep, { button: 0, pointerId: 2, clientY: 100 });
    fireEvent.pointerMove(sep, { pointerId: 2, clientY: 135 });
    fireEvent.pointerCancel(sep, { pointerId: 2, clientY: 135 });
    expect(onDelta).toHaveBeenCalledWith(35);
    expect(onResizeEnd).toHaveBeenCalledTimes(1);

    onDelta.mockClear();
    fireEvent.keyDown(sep, { key: "ArrowUp" });
    fireEvent.keyDown(sep, { key: "ArrowDown", shiftKey: true });
    fireEvent.keyDown(sep, { key: "ArrowLeft" });
    expect(onDelta).toHaveBeenNthCalledWith(1, -10);
    expect(onDelta).toHaveBeenNthCalledWith(2, 30);
    expect(onDelta).toHaveBeenCalledTimes(2);
  });
});
