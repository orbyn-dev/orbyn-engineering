import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it } from "vitest";
import { useUi } from "../../../product/state/ui";
import { installMockFetch } from "../../../test-support";
import { ChatSection } from "./ChatSection";

/** s-x-chat-float-off and s-x-chat-float-on: the Settings > Chat row. */
beforeEach(() => {
  installMockFetch();
  window.location.hash = "";
  useUi.setState({ autoFloatPreview: false });
});

it("draws Float pages agents open off by default, with its description", async () => {
  const user = userEvent.setup();
  render(<ChatSection />);
  await user.click(screen.getByRole("button", { name: "More chat & links" }));
  const row = await screen.findByRole("switch", { name: "Float pages agents open" });
  expect(row).not.toBeChecked();
  expect(screen.getByText("Float a page over the chat instead of replacing the panel")).toBeVisible();
});

it("turns on and off with one press each and keeps the choice in the UI preferences", async () => {
  const user = userEvent.setup();
  render(<ChatSection />);
  await user.click(screen.getByRole("button", { name: "More chat & links" }));
  const row = await screen.findByRole("switch", { name: "Float pages agents open" });
  await user.click(row);
  expect(row).toBeChecked();
  expect(useUi.getState().autoFloatPreview).toBe(true);
  await user.click(row);
  expect(row).not.toBeChecked();
  expect(useUi.getState().autoFloatPreview).toBe(false);
});
