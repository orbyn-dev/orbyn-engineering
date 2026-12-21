import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import { installMockFetch } from "../../../test-support";
import { preferenceWrites } from "../../settings/rows/preferenceWrites.test-support";
import { SettingsScopeProvider } from "../../settings/rows/SettingsScopeContext";
import { ThreadsSection } from "../../settings/pages/Threads";

beforeEach(() => {
  installMockFetch();
  window.location.hash = "";
});

describe("Settings › Threads › Context handoff controls", () => {
  it("renders Handoff token budget (1K–64K, default 16K) and Auto-rotate toggle (default On) and persists updates", async () => {
    const user = userEvent.setup();

    render(
      <SettingsScopeProvider section="threads">
        <ThreadsSection />
      </SettingsScopeProvider>,
    );

    const budgetInput = await screen.findByRole("spinbutton", { name: "Handoff token budget" });
    expect(budgetInput).toHaveValue(16000);

    const preset = screen.getByRole("button", { name: "Handoff token budget preset" });
    expect(preset).toHaveTextContent("16K (default)");

    const autoRotate = screen.getByRole("switch", { name: "Auto-rotate session when context is full" });
    expect(autoRotate).toBeChecked();

    await user.click(preset);
    await user.click(within(screen.getByRole("listbox", { name: "Handoff token budget preset" })).getByRole("option", { name: "32K" }));
    await waitFor(() => expect(preferenceWrites()).toHaveLength(1));
    expect(preferenceWrites()[0]?.edits).toEqual({ context_handoff_token_cap: { op: "set", value: 32000 } });

    const reloadedBudgetInput = await waitFor(() => {
      const input = screen.getByRole("spinbutton", { name: "Handoff token budget" });
      expect(input).toBeEnabled();
      expect(input).toHaveValue(32000);
      return input;
    });

    await user.clear(reloadedBudgetInput);
    await user.type(reloadedBudgetInput, "99999");
    fireEvent.blur(reloadedBudgetInput);
    await waitFor(() => expect(preferenceWrites()).toHaveLength(2));
    expect(preferenceWrites()[1]?.edits).toEqual({ context_handoff_token_cap: { op: "set", value: 64000 } });

    const autoRotateReloaded = await waitFor(() => {
      const input = screen.getByRole("spinbutton", { name: "Handoff token budget" });
      expect(input).toBeEnabled();
      expect(input).toHaveValue(64000);
      const sw = screen.getByRole("switch", { name: "Auto-rotate session when context is full" });
      expect(sw).toBeEnabled();
      return sw;
    });

    await user.click(autoRotateReloaded);
    await waitFor(() => expect(preferenceWrites()).toHaveLength(3));
    expect(preferenceWrites()[2]?.edits).toEqual({ context_handoff_auto_rotate: { op: "set", value: false } });
    await waitFor(() => expect(screen.getByRole("switch", { name: "Auto-rotate session when context is full" })).not.toBeChecked());
  });
});
