import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";
import { SignIn } from "../SignIn";

it("reveals and conceals the access key without submitting or losing the value", async () => {
  const user = userEvent.setup();
  const signedIn = vi.fn();
  render(<SignIn onSignedIn={signedIn} />);
  const field = await screen.findByLabelText("Access key");
  expect(field).toHaveAttribute("type", "password");
  await user.type(field, "wrong");
  await user.tab();
  expect(screen.getByRole("button", { name: "Show access key" })).toHaveFocus();
  await user.keyboard("{Enter}");
  expect(field).toHaveAttribute("type", "text");
  await user.click(screen.getByRole("button", { name: "Hide access key" }));
  expect(field).toHaveAttribute("type", "password");
  expect(field).toHaveValue("wrong");
  expect(signedIn).not.toHaveBeenCalled();
});
