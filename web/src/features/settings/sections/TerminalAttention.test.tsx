import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it } from "vitest";
import { installMockFetch } from "../../../test-support";
import { GeneralSection } from "./GeneralSection";
import { sentEdits } from "../rows/preferenceWrites.test-support";

beforeEach(() => {
  installMockFetch();
  window.location.hash = "";
});

it("shows Terminal agents waiting for you directly under Notifications without the quiet-time knob", async () => {
  render(<GeneralSection />);
  expect(await screen.findByText("Terminal agents waiting for you", { selector: ".setting-line-title" })).toBeVisible();
  expect(screen.queryByLabelText("Quiet time before it counts as waiting")).toBeNull();
});

it("saves the switch under its own key", async () => {
  const user = userEvent.setup();
  render(<GeneralSection />);
  await user.click(await screen.findByRole("switch", { name: "Terminal agents waiting for you" }));
  await waitFor(() => expect(sentEdits()).toEqual([{ terminal_attention_enabled: { op: "set", value: false } }]));
});
