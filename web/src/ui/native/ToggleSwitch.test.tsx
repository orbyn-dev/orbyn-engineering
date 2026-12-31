import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { createRef } from "react";
import { describe, expect, it, vi } from "vitest";
import { ToggleSwitch } from "./ToggleSwitch";

describe("ToggleSwitch", () => {
  it("renders visible label copy by default and links aria-labelledby", () => {
    const { container } = render(<ToggleSwitch checked={false} onChange={vi.fn()} label="Auto-save" description="Save on blur" />);
    const sw = screen.getByRole("switch", { name: "Auto-save" });
    expect(container.querySelector(".native-toggle-copy")).toBeInTheDocument();
    expect(sw).toHaveAttribute("aria-labelledby");
    expect(sw).toHaveAttribute("aria-describedby");
    expect(sw).not.toHaveAttribute("aria-label");
  });

  it("omits .native-toggle-copy and sets aria-label directly when hideLabel is true", () => {
    const onChange = vi.fn();
    const { container } = render(<ToggleSwitch checked onChange={onChange} label="Enable plugin" description="Ignored copy" hideLabel />);
    const sw = screen.getByRole("switch", { name: "Enable plugin" });
    expect(container.querySelector(".native-toggle-copy")).toBeNull();
    expect(sw).toHaveAttribute("aria-label", "Enable plugin");
    expect(sw).not.toHaveAttribute("aria-labelledby");
    expect(sw).not.toHaveAttribute("aria-describedby");
    fireEvent.click(sw);
    expect(onChange).toHaveBeenCalledWith(false);
  });

  it("forwards explicit ariaDescribedBy even when hideLabel is true", () => {
    render(
      <>
        <ToggleSwitch checked={false} disabled onChange={vi.fn()} label="Enable Point and Chat" ariaDescribedBy="reason-id" hideLabel />
        <span id="reason-id">Desktop app required</span>
      </>,
    );
    const sw = screen.getByRole("switch", { name: "Enable Point and Chat" });
    expect(sw).toHaveAttribute("aria-describedby", "reason-id");
    expect(sw).toHaveAccessibleDescription("Desktop app required");
  });

  it("keeps the switch focusable while blocking pointer, label, and keyboard toggles until ariaDisabled clears", async () => {
    const user = userEvent.setup();
    const switchRef = createRef<HTMLButtonElement>();
    const onChange = vi.fn();
    const { container, rerender } = render(
      <ToggleSwitch ref={switchRef} checked={false} ariaDisabled onChange={onChange} label="Streaming voice" />,
    );
    const sw = screen.getByRole("switch", { name: "Streaming voice" });
    expect(switchRef.current).toBe(sw);
    expect(sw).not.toBeDisabled();
    expect(sw).toHaveAttribute("aria-disabled", "true");
    expect(container.querySelector(".native-toggle-row")).toHaveAttribute("data-disabled", "true");

    sw.focus();
    expect(document.activeElement).toBe(sw);

    await user.click(sw);
    await user.click(screen.getByText("Streaming voice"));
    sw.focus();
    await user.keyboard(" ");
    await user.keyboard("{Enter}");
    expect(onChange).not.toHaveBeenCalled();

    rerender(<ToggleSwitch ref={switchRef} checked={false} ariaDisabled={false} onChange={onChange} label="Streaming voice" />);
    expect(sw).not.toHaveAttribute("aria-disabled");
    await user.click(sw);
    sw.focus();
    await user.keyboard(" ");
    expect(onChange).toHaveBeenCalledTimes(2);
    expect(onChange).toHaveBeenNthCalledWith(1, true);
    expect(onChange).toHaveBeenNthCalledWith(2, true);
  });
});
