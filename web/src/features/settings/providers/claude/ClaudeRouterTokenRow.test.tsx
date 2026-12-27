import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import * as claudeAuthApi from "./claudeAuthApi";
import { ClaudeRouterTokenRow } from "./ClaudeRouterTokenRow";

afterEach(() => {
  vi.restoreAllMocks();
});

it("focuses the token input on edit open and restores focus to the primary button on cancel, save, and clear", async () => {
  vi.spyOn(claudeAuthApi, "getClaudeRouterTokenStatus").mockResolvedValue({ saved: false });
  vi.spyOn(claudeAuthApi, "saveClaudeRouterToken").mockResolvedValue({ saved: true });
  vi.spyOn(claudeAuthApi, "deleteClaudeRouterToken").mockResolvedValue({ saved: false });

  const user = userEvent.setup();
  render(<ClaudeRouterTokenRow engineId="claude" />);

  const setBtn = await screen.findByRole("button", { name: "Set token" });
  await waitFor(() => expect(setBtn).toBeEnabled());

  // Open editor -> password input gets focus.
  await user.click(setBtn);
  const input = screen.getByLabelText("Router auth token");
  expect(input).toHaveFocus();

  // Cancel -> primary button regains focus.
  await user.click(screen.getByRole("button", { name: "Cancel" }));
  expect(screen.getByRole("button", { name: "Set token" })).toHaveFocus();

  // Open editor -> save -> Replace token regains focus.
  await user.click(screen.getByRole("button", { name: "Set token" }));
  const inputAgain = screen.getByLabelText("Router auth token");
  expect(inputAgain).toHaveFocus();
  await user.type(inputAgain, "sk-router-secret");
  await user.click(screen.getByRole("button", { name: "Save token" }));

  const replaceBtn = await screen.findByRole("button", { name: "Replace token" });
  expect(replaceBtn).toHaveFocus();

  // Clear token -> Set token regains focus.
  await user.click(screen.getByRole("button", { name: "Clear token" }));
  const restoredSetBtn = await screen.findByRole("button", { name: "Set token" });
  expect(restoredSetBtn).toHaveFocus();
});

it("does not steal focus from an external control when an async save finishes", async () => {
  let resolveSave!: (value: claudeAuthApi.ClaudeRouterTokenStatus) => void;
  const savePending = new Promise<claudeAuthApi.ClaudeRouterTokenStatus>((resolve) => {
    resolveSave = resolve;
  });
  vi.spyOn(claudeAuthApi, "getClaudeRouterTokenStatus").mockResolvedValue({ saved: false });
  vi.spyOn(claudeAuthApi, "saveClaudeRouterToken").mockReturnValue(savePending);

  const user = userEvent.setup();
  render(
    <>
      <ClaudeRouterTokenRow engineId="claude" />
      <button type="button">External control</button>
    </>,
  );

  const setBtn = await screen.findByRole("button", { name: "Set token" });
  await waitFor(() => expect(setBtn).toBeEnabled());
  await user.click(setBtn);
  await user.type(screen.getByLabelText("Router auth token"), "sk-router-secret");
  await user.click(screen.getByRole("button", { name: "Save token" }));

  const external = screen.getByRole("button", { name: "External control" });
  external.focus();
  expect(external).toHaveFocus();

  await act(async () => {
    resolveSave({ saved: true });
    await savePending;
  });

  await screen.findByRole("button", { name: "Replace token" });
  expect(external).toHaveFocus();
});
