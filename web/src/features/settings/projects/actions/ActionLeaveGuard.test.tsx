import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";
import { navigate } from "../../../../product/state/route";
import { ActionLeaveGuard } from "./ActionLeaveGuard";

it("keeps an action draft on Cancel and resumes only the confirmed destination", async () => {
  const user = userEvent.setup();
  const discard = vi.fn();
  window.history.replaceState(null, "", "#/settings/projects");
  render(<ActionLeaveGuard busy={false} discard={discard} />);
  act(() => navigate({ name: "settings", section: "chat" }));
  await user.click(screen.getByRole("button", { name: "Cancel" }));
  expect(window.location.hash).toBe("#/settings/projects");
  expect(discard).not.toHaveBeenCalled();
  act(() => navigate({ name: "settings", section: "appearance" }));
  await user.click(screen.getByRole("button", { name: "Discard" }));
  expect(discard).toHaveBeenCalledOnce();
  expect(window.location.hash).toBe("#/settings/appearance");
});
