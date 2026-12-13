import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it } from "vitest";
import { api } from "../api/client";
import { useUi } from "../product/state/ui";
import { installMockFetch } from "../test-support";
import { wireWrites } from "../wire.test-support";
import "./routeScreens.test-support";
import { App } from "./App";

it("keeps the project picked inside an unsent draft through a 401 and service sign-in", async () => {
  const mock = installMockFetch();
  const user = userEvent.setup();
  window.location.hash = "#/new/p-app";
  useUi.getState().setPrefs({ welcomeDone: true });
  render(<App />);
  const heading = await screen.findByRole("heading", { name: /What should we build in/ });
  await user.click(within(heading).getByRole("button"));
  await user.click(await screen.findByRole("option", { name: /marketing-site/ }));
  await user.type(screen.getByRole("textbox", { name: "Message" }), "Keep the invoice draft");
  expect(useUi.getState().draftProject).toBe("p-site");
  mock.reset("remote");
  await act(async () => { await api.info().catch(() => undefined); });
  await user.type(await screen.findByLabelText("Access key"), "orbyn-demo-key");
  await user.click(screen.getByRole("button", { name: "Sign in" }));
  await waitFor(() => expect(screen.getByRole("heading", { name: /What should we build in/ })).toHaveTextContent("marketing-site"));
  expect(screen.getByRole("textbox", { name: "Message" })).toHaveValue("Keep the invoice draft");
  expect(wireWrites().filter((call) => call.path === "/api/threads")).toEqual([]);
});
