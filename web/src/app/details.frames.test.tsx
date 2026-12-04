import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it } from "vitest";
import { installMockFetch, setViewportWidth } from "../test-support";
import { useUi } from "../product/state/ui";
import "./routeScreens.test-support";
import { App } from "./App";

beforeEach(() => {
  installMockFetch();
  useUi.getState().setPrefs({ welcomeDone: true });
  useUi.setState({ panelOpen: false, terminalOpen: false, workspaceLayout: "reading" });
  window.location.hash = "#/threads/t-done";
});

it("thread-details-reading: in the Reading layout Details opens the card as a popover, filled while open, with the card's rows", async () => {
  setViewportWidth(1400);
  const user = userEvent.setup();
  const { container } = render(<App />);
  const button = await screen.findByRole("button", { name: "Details" }, { timeout: 8000 });
  expect(button).toHaveAttribute("aria-pressed", "false");
  expect(screen.getByRole("button", { name: "Git" })).toBeVisible();
  await user.click(button);
  expect(button).toHaveAttribute("aria-pressed", "true");
  const card = await screen.findByRole("dialog", { name: "Thread details" });
  // The card is a popover under the button, not a tab of the side panel.
  expect(container.querySelector(".details-popover")).toContainElement(card);
  expect(screen.queryByRole("complementary", { name: "Thread context" })).toBeNull();
  const labels = [...card.querySelectorAll(".dl")].map((label) => label.textContent ?? "");
  for (const label of ["Changes", "Pull requests", "Limits"]) expect(labels).toContain(label);
  expect(within(card).getByText("Limits").closest(".drow")).toHaveTextContent("Not reported");
});
