import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";
import type { EngineStatus, Project } from "../../../api/types";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { NumberWithUnit } from "./GeneralSection";
import { WelcomeStepsRows } from "./WelcomeStepsRows";

function field(value: unknown, save = vi.fn()) {
  render(<NumberWithUnit value={value} unit="minutes" label="Git fetch interval" save={save} disabled={false} />);
  return { save, input: screen.getByRole("spinbutton", { name: "Git fetch interval" }) };
}

it("keeps a below-min value from being stored, whether typed or pasted", async () => {
  const user = userEvent.setup();
  const { save, input } = field(5);
  expect(input).toHaveAttribute("min", "1");

  await user.click(input);
  await user.clear(input);
  await user.type(input, "-5");
  await user.tab();
  expect(input).toHaveValue(1);
  expect(save).toHaveBeenCalledWith(1);

  save.mockClear();
  await user.click(input);
  await user.clear(input);
  await user.paste("0");
  await user.tab();
  expect(input).toHaveValue(1);
  expect(save).toHaveBeenCalledWith(1);
});

it("puts the stored value back when the field is emptied", async () => {
  const user = userEvent.setup();
  const { save, input } = field(5);

  await user.click(input);
  await user.clear(input);
  expect(input).toHaveValue(null);
  await user.tab();

  expect(input).toHaveValue(5);
  expect(save).not.toHaveBeenCalled();
});

it("clamps a value above the max it is given", async () => {
  const user = userEvent.setup();
  const save = vi.fn();
  render(<NumberWithUnit value={20} unit="seconds" label="Quiet time" save={save} disabled={false} min={10} max={120} />);
  const input = screen.getByRole("spinbutton", { name: "Quiet time" });

  await user.click(input);
  await user.clear(input);
  await user.paste("600");
  await user.tab();
  expect(input).toHaveValue(120);
  expect(save).toHaveBeenCalledWith(120);
});

it("hides WelcomeStepsRows once every onboarding step is finished", () => {
  const engine = { id: "claude", name: "Claude", installed: true, auth: "logged_in" } as unknown as EngineStatus;
  const project = { id: "p1", name: "app", path: "/Users/dev/app", scratch: false, trusted: true } as unknown as Project;
  useWorkspace.setState({ engines: { data: [engine], error: null, loading: false }, projects: { data: [project], error: null, loading: false } });
  useUi.getState().setPrefs({ welcomeDone: true, welcomeHistoryDone: true });
  const { container } = render(<WelcomeStepsRows />);
  expect(container).toBeEmptyDOMElement();
});

it("renders only the actionable Welcome steps row without a Finished steps row when steps remain", () => {
  const engine = { id: "claude", name: "Claude", installed: true, auth: "logged_in" } as unknown as EngineStatus;
  useWorkspace.setState({ engines: { data: [engine], error: null, loading: false }, projects: { data: [], error: null, loading: false } });
  useUi.getState().setPrefs({ welcomeDone: true, welcomeHistoryDone: false });
  render(<WelcomeStepsRows />);
  expect(screen.getByText("Welcome steps")).toBeVisible();
  expect(screen.getByRole("button", { name: "Continue where I left off" })).toBeVisible();
  expect(screen.queryByText("Finished steps")).toBeNull();
});
