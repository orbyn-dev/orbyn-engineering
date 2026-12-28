import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { EngineStatus } from "../../../api/types";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { WelcomeWizard } from "../WelcomeWizard";

const readyEngine = (): EngineStatus => ({
  id: "claude", name: "Claude", tier: "managed", installed: true, auth: "logged_in", version: "2.1.0",
  manual_hint: "npm install -g claude", sign_in_command: "claude login",
  capabilities: { permission_modes: ["supervised", "auto_edits", "auto", "full_access"] },
}) as unknown as EngineStatus;

beforeEach(() => {
  installMockFetch();
  useUi.getState().setPrefs({ welcomeDone: false });
  useUi.getState().setWelcomeStep(0);
});
afterEach(() => vi.unstubAllGlobals());

it("moves focus to the step heading across WelcomeWizard transitions without stealing initial or external focus", async () => {
  const user = userEvent.setup();
  useWorkspace.setState({ engines: { data: [readyEngine()], error: null, loading: false } });
  render(<><button type="button">Outside control</button><WelcomeWizard onClose={() => undefined} /></>);

  const onboardHeading = screen.getByRole("heading", { name: "Chief of Staff" });
  expect(onboardHeading).toHaveAttribute("tabindex", "-1");
  expect(onboardHeading).not.toHaveFocus();

  await user.click(screen.getByRole("button", { name: "Create my own" }));
  expect(screen.getByRole("heading", { name: "Connect an agent" })).toHaveFocus();
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(screen.getByRole("heading", { name: "Add a project" })).toHaveFocus();
  await user.click(screen.getByRole("button", { name: "Skip for now" }));
  expect(screen.getByRole("heading", { name: "Choose how agents ask" })).toHaveFocus();
  await user.click(screen.getByRole("button", { name: "Back" }));
  expect(screen.getByRole("heading", { name: "Add a project" })).toHaveFocus();
  await user.click(screen.getByRole("button", { name: "Back" }));
  expect(screen.getByRole("heading", { name: "Connect an agent" })).toHaveFocus();
  await user.click(screen.getByRole("button", { name: "Back" }));
  expect(screen.getByRole("heading", { name: "Chief of Staff" })).toHaveFocus();

  const outside = screen.getByRole("button", { name: "Outside control" });
  outside.focus();
  act(() => { useUi.getState().setWelcomeStep(1); });
  expect(screen.getByRole("heading", { name: "Connect an agent" })).toBeInTheDocument();
  expect(outside).toHaveFocus();
});
