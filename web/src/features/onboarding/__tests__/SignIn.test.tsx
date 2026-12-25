import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { SignIn } from "../SignIn";

describe("SignIn", () => {
  it("toggles access key visibility with accessible labels and aria-pressed state", async () => {
    const user = userEvent.setup();
    render(<SignIn onSignedIn={vi.fn()} />);

    const input = screen.getByLabelText("Access key");
    expect(input).toHaveAttribute("type", "password");
    expect(input).toHaveAttribute("placeholder", "Paste access key");
    expect(input.closest(".sign-in-key-field")).not.toBeNull();

    const toggle = screen.getByRole("button", { name: "Show access key" });
    expect(toggle).toHaveAttribute("aria-pressed", "false");

    await user.click(toggle);
    expect(input).toHaveAttribute("type", "text");
    const hideToggle = screen.getByRole("button", { name: "Hide access key" });
    expect(hideToggle).toHaveAttribute("aria-pressed", "true");

    await user.click(hideToggle);
    expect(input).toHaveAttribute("type", "password");
    expect(screen.getByRole("button", { name: "Show access key" })).toHaveAttribute("aria-pressed", "false");
  });
});
