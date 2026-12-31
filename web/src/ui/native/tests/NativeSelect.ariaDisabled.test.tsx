import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { createRef } from "react";
import { describe, expect, it, vi } from "vitest";
import { NativeSelect, type NativeSelectOption } from "../index";

const OPTIONS: readonly NativeSelectOption[] = [
  { value: "dictation", label: "Dictation" },
  { value: "push_to_talk", label: "Push to talk" },
];

describe("NativeSelect ariaDisabled", () => {
  it("keeps the trigger focusable and forwards ref and aria-busy while blocking pointer and keyboard open", async () => {
    const user = userEvent.setup();
    const triggerRef = createRef<HTMLButtonElement>();
    const onChange = vi.fn();

    render(
      <NativeSelect
        ref={triggerRef}
        options={OPTIONS}
        value="dictation"
        onChange={onChange}
        ariaLabel="Voice mode"
        ariaDisabled
        aria-busy
      />,
    );

    const trigger = screen.getByRole("button", { name: "Voice mode" });
    expect(triggerRef.current).toBe(trigger);
    expect(trigger).not.toBeDisabled();
    expect(trigger).toHaveAttribute("aria-disabled", "true");
    expect(trigger).toHaveAttribute("aria-busy", "true");

    trigger.focus();
    expect(document.activeElement).toBe(trigger);

    await user.click(trigger);
    expect(screen.queryByRole("listbox")).not.toBeInTheDocument();

    trigger.focus();
    await user.keyboard(" ");
    await user.keyboard("{Enter}");
    fireEvent.keyDown(trigger, { key: "ArrowDown" });
    fireEvent.keyDown(trigger, { key: "ArrowUp" });
    expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
    expect(onChange).not.toHaveBeenCalled();
  });

  it("dismisses an open listbox and restores focus to the trigger when ariaDisabled becomes true", () => {
    const { rerender } = render(
      <NativeSelect
        options={OPTIONS}
        value="dictation"
        onChange={vi.fn()}
        ariaLabel="Voice mode"
      />,
    );

    const trigger = screen.getByRole("button", { name: "Voice mode" });
    fireEvent.click(trigger);
    expect(screen.getByRole("listbox", { name: "Voice mode" })).toBeInTheDocument();

    rerender(
      <NativeSelect
        options={OPTIONS}
        value="dictation"
        onChange={vi.fn()}
        ariaLabel="Voice mode"
        ariaDisabled
      />,
    );

    expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
    expect(trigger).toHaveAttribute("aria-disabled", "true");
    expect(document.activeElement).toBe(trigger);
  });
});
