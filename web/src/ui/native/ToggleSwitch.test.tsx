import { fireEvent, render, screen } from "@testing-library/react";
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
});
