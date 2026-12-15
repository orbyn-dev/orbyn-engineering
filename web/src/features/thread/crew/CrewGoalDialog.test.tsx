import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";
import { CrewGoalDialog } from "./CrewGoalDialog";

it("submits a four-line, local-only goal by default and preserves the form after refusal", async () => {
  const user = userEvent.setup();
  const props = { bots: [], busy: false, blocked: null, error: null, onStart: vi.fn(), onClose: vi.fn() };
  const { rerender } = render(<CrewGoalDialog {...props} />);
  const submit = screen.getByRole("button", { name: "Start goal" });
  expect(submit).toBeDisabled();
  await user.type(screen.getByLabelText("Objective"), "Fix export");
  await user.type(screen.getByLabelText("Acceptance checks"), "Test midnight{Enter}and noon");
  await user.click(submit);
  expect(props.onStart).toHaveBeenCalledExactlyOnceWith("Run as a Crew goal\nObjective: Fix export\nAcceptance: Test midnight and noon\nDelivery: patch");
  rerender(<CrewGoalDialog {...props} error="Full Autopilot is required." />);
  expect(screen.getByRole("alert")).toHaveTextContent("Full Autopilot");
  expect(screen.getByLabelText("Objective")).toHaveValue("Fix export");
  await user.click(screen.getByLabelText("Delivery"));
  await user.click(screen.getByRole("option", { name: "Open a pull request" }));
  await user.click(submit);
  expect(props.onStart).toHaveBeenLastCalledWith(expect.stringMatching(/Delivery: pr$/));
  rerender(<CrewGoalDialog {...props} blocked="The thread is busy." />);
  expect(submit).toBeDisabled();
});
