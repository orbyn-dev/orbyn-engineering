import { fireEvent, render, screen } from "@testing-library/react";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { NativeSelect, type NativeSelectOption } from "../index";

const THEME_OPTIONS: NativeSelectOption[] = [
  { value: "none", label: "None" },
  { value: "soft", label: "Soft" },
  { value: "dim", label: "Dim" },
  { value: "dusk", label: "Dusk" },
  { value: "mist", label: "Mist" },
];

const SHORTCUT_OPTIONS: NativeSelectOption[] = [
  { value: "queues", label: "Queues the message" },
  { value: "steers", label: "Steers the running turn" },
  { value: "disabled-opt", label: "Legacy mode", disabled: true },
  { value: "asks", label: "Asks before sending" },
];

describe("NativeSelect stationary-pointer guard (UX-612 & UX-617)", () => {
  it("keeps focus on a non-first selected option when opened via keyboard under a stationary pointer (UX-612)", () => {
    render(
      <NativeSelect
        options={SHORTCUT_OPTIONS}
        value="steers"
        onChange={vi.fn()}
        ariaLabel="Enter while running"
      />,
    );

    const trigger = screen.getByRole("button", { name: "Enter while running" });
    fireEvent.pointerMove(trigger, { clientX: 160, clientY: 200 });
    trigger.focus();
    // Keyboard activation on a <button> dispatches click with (0, 0); must not clobber pointer baseline.
    fireEvent.click(trigger);

    const firstRow = screen.getByRole("option", { name: "Queues the message" });
    const selectedRow = screen.getByRole("option", { name: "Steers the running turn" });
    expect(document.activeElement).toBe(selectedRow);

    // Synthetic hover/move events emitted when the popover appears beneath the stationary pointer
    fireEvent.pointerEnter(firstRow, { clientX: 160, clientY: 200 });
    fireEvent.mouseEnter(firstRow, { clientX: 160, clientY: 200 });
    fireEvent.mouseMove(firstRow, { clientX: 160, clientY: 200 });

    expect(document.activeElement).toBe(selectedRow);
    expect(selectedRow).toHaveAttribute("tabindex", "0");
    expect(firstRow).toHaveAttribute("tabindex", "-1");
  });

  it("keeps focus on a non-first selected option on initial mount without prior pointermove when stationary enter fires", () => {
    render(
      <NativeSelect
        options={SHORTCUT_OPTIONS}
        value="asks"
        onChange={vi.fn()}
        ariaLabel="Enter while running"
      />,
    );

    const trigger = screen.getByRole("button", { name: "Enter while running" });
    trigger.focus();
    fireEvent.click(trigger);

    const firstRow = screen.getByRole("option", { name: "Queues the message" });
    const selectedRow = screen.getByRole("option", { name: "Asks before sending" });
    expect(document.activeElement).toBe(selectedRow);

    fireEvent.pointerEnter(firstRow, { clientX: 160, clientY: 200 });
    fireEvent.mouseEnter(firstRow, { clientX: 160, clientY: 200 });
    fireEvent.mouseMove(firstRow, { clientX: 160, clientY: 200 });

    expect(document.activeElement).toBe(selectedRow);
  });

  it("keeps focus on a non-first selected option when opened by pointer click over the trigger (UX-612)", () => {
    render(
      <dialog open>
        <NativeSelect
          options={SHORTCUT_OPTIONS}
          value="steers"
          onChange={vi.fn()}
          ariaLabel="Send shortcut"
        />
      </dialog>,
    );

    const trigger = screen.getByRole("button", { name: "Send shortcut" });
    fireEvent.pointerDown(trigger, { clientX: 160, clientY: 220 });
    fireEvent.click(trigger, { clientX: 160, clientY: 220 });

    const firstRow = screen.getByRole("option", { name: "Queues the message" });
    const selectedRow = screen.getByRole("option", { name: "Steers the running turn" });
    expect(document.activeElement).toBe(selectedRow);

    fireEvent.pointerEnter(firstRow, { clientX: 160, clientY: 220 });
    fireEvent.mouseEnter(firstRow, { clientX: 160, clientY: 220 });
    fireEvent.pointerMove(firstRow, { clientX: 160, clientY: 220 });

    expect(document.activeElement).toBe(selectedRow);
  });

  it("preserves ArrowUp/ArrowDown trigger opening targets despite stationary pointer over another row", () => {
    const { unmount } = render(
      <NativeSelect
        options={THEME_OPTIONS}
        value="dim"
        onChange={vi.fn()}
        ariaLabel="Default theme"
      />,
    );

    const trigger = screen.getByRole("button", { name: "Default theme" });
    fireEvent.pointerMove(trigger, { clientX: 160, clientY: 200 });
    fireEvent.keyDown(trigger, { key: "ArrowUp" });

    const noneRow = screen.getByRole("option", { name: "None" });
    const mistRow = screen.getByRole("option", { name: "Mist" });
    expect(document.activeElement).toBe(mistRow);

    fireEvent.mouseEnter(noneRow, { clientX: 160, clientY: 200 });
    expect(document.activeElement).toBe(mistRow);
    unmount();

    render(
      <NativeSelect
        options={THEME_OPTIONS}
        value="dim"
        onChange={vi.fn()}
        ariaLabel="Default theme"
      />,
    );
    const trigger2 = screen.getByRole("button", { name: "Default theme" });
    fireEvent.pointerMove(trigger2, { clientX: 160, clientY: 200 });
    fireEvent.keyDown(trigger2, { key: "ArrowDown" });

    const noneRow2 = screen.getByRole("option", { name: "None" });
    const mistRow2 = screen.getByRole("option", { name: "Mist" });
    expect(document.activeElement).toBe(noneRow2);

    fireEvent.mouseEnter(mistRow2, { clientX: 160, clientY: 200 });
    expect(document.activeElement).toBe(noneRow2);
  });

  it("keeps Home -> ArrowUp -> ArrowDown wrap-around in control when scroll fires hover at the same coordinates (UX-617)", () => {
    render(
      <NativeSelect
        options={THEME_OPTIONS}
        value="soft"
        onChange={vi.fn()}
        ariaLabel="Default theme"
      />,
    );

    const trigger = screen.getByRole("button", { name: "Default theme" });
    fireEvent.pointerDown(trigger, { clientX: 160, clientY: 240 });
    fireEvent.click(trigger, { clientX: 160, clientY: 240 });

    const listbox = screen.getByRole("listbox", { name: "Default theme" });
    const noneRow = screen.getByRole("option", { name: "None" });
    const dimRow = screen.getByRole("option", { name: "Dim" });
    const duskRow = screen.getByRole("option", { name: "Dusk" });
    const mistRow = screen.getByRole("option", { name: "Mist" });

    // Home -> None
    fireEvent.keyDown(listbox, { key: "Home" });
    expect(document.activeElement).toBe(noneRow);

    // ArrowUp wraps to Mist; simulate list scroll placing Dim/Dusk under the stationary pointer
    fireEvent.keyDown(listbox, { key: "ArrowUp" });
    expect(document.activeElement).toBe(mistRow);
    fireEvent.scroll(listbox);
    fireEvent.pointerEnter(dimRow, { clientX: 160, clientY: 240 });
    fireEvent.mouseEnter(dimRow, { clientX: 160, clientY: 240 });
    fireEvent.mouseMove(duskRow, { clientX: 160, clientY: 240 });
    expect(document.activeElement).toBe(mistRow);

    // ArrowDown must wrap from Mist -> None (not Dim -> Dusk)
    fireEvent.keyDown(listbox, { key: "ArrowDown" });
    expect(document.activeElement).toBe(noneRow);
  });

  it("moves active focus on genuine pointer movement while ignoring sub-threshold jitter and disabled options", () => {
    render(
      <NativeSelect
        options={SHORTCUT_OPTIONS}
        value="queues"
        onChange={vi.fn()}
        ariaLabel="Enter while running"
      />,
    );

    const trigger = screen.getByRole("button", { name: "Enter while running" });
    fireEvent.pointerDown(trigger, { clientX: 160, clientY: 200 });
    fireEvent.click(trigger, { clientX: 160, clientY: 200 });

    const queuesRow = screen.getByRole("option", { name: "Queues the message" });
    const steersRow = screen.getByRole("option", { name: "Steers the running turn" });
    const disabledRow = screen.getByRole("option", { name: "Legacy mode" });
    const asksRow = screen.getByRole("option", { name: "Asks before sending" });

    expect(document.activeElement).toBe(queuesRow);

    // 1px jitter stays guarded
    fireEvent.pointerMove(steersRow, { clientX: 161, clientY: 200 });
    expect(document.activeElement).toBe(queuesRow);

    // Genuine movement across disabled option unlocks guard without focusing disabled option
    fireEvent.pointerMove(disabledRow, { clientX: 160, clientY: 260 });
    expect(document.activeElement).toBe(queuesRow);

    // Genuine movement onto enabled option focuses it
    fireEvent.pointerMove(asksRow, { clientX: 160, clientY: 296 });
    expect(document.activeElement).toBe(asksRow);

    // Subsequent hover onto another enabled option updates active focus
    fireEvent.mouseEnter(steersRow, { clientX: 160, clientY: 236 });
    expect(document.activeElement).toBe(steersRow);

    // Keyboard navigation re-arms the guard at the latest pointer position
    const listbox = screen.getByRole("listbox", { name: "Enter while running" });
    fireEvent.keyDown(listbox, { key: "ArrowDown" }); // skips disabledRow -> asksRow
    expect(document.activeElement).toBe(asksRow);

    fireEvent.mouseEnter(steersRow, { clientX: 160, clientY: 236 });
    expect(document.activeElement).toBe(asksRow);
  });

  it("preserves saved value and returns focus to trigger on Escape after keyboard and pointer interaction", () => {
    function Harness() {
      const [val, setVal] = useState("steers");
      return (
        <NativeSelect
          options={SHORTCUT_OPTIONS}
          value={val}
          onChange={setVal}
          ariaLabel="Enter while running"
        />
      );
    }

    render(<Harness />);
    const trigger = screen.getByRole("button", { name: "Enter while running" });
    fireEvent.pointerDown(trigger, { clientX: 160, clientY: 200 });
    fireEvent.click(trigger, { clientX: 160, clientY: 200 });

    const listbox = screen.getByRole("listbox", { name: "Enter while running" });
    const asksRow = screen.getByRole("option", { name: "Asks before sending" });
    fireEvent.pointerMove(asksRow, { clientX: 160, clientY: 296 });
    expect(document.activeElement).toBe(asksRow);

    fireEvent.keyDown(listbox, { key: "Escape" });
    expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
    expect(trigger).toHaveTextContent("Steers the running turn");
    expect(document.activeElement).toBe(trigger);
  });
});
