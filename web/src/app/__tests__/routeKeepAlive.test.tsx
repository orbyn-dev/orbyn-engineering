import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it } from "vitest";
import type { MockApi } from "../../../mock/api";
import { useUi } from "../../product/state/ui";
import { installMockFetch } from "../../test-support";
import "../routeScreens.test-support";
import { App } from "../App";

let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
  useUi.setState({ projectFolders: true });
  useUi.getState().setPrefs({ welcomeDone: true });
});

const visit = (hash: string) => {
  act(() => {
    window.history.replaceState(null, "", hash);
    window.dispatchEvent(new HashChangeEvent("hashchange"));
  });
};

it("keeps the open ThreadView draft and CrewSurface DOM alive while switching Chat and Inbox", async () => {
  mock.reset("crew");
  window.location.hash = "#/threads/t-approval";
  render(<App />);
  const message = await screen.findByRole("textbox", { name: /^Message / });
  const user = userEvent.setup();
  await user.type(message, "unsent draft");
  const threadRoot = message.closest(".thread-layout");
  expect(threadRoot).not.toBeNull();
  expect(message).toHaveValue("unsent draft");

  visit("#/crew/inbox");
  const inboxTitle = await screen.findByRole("heading", { name: "Inbox" });
  expect(inboxTitle).toBeVisible();
  await waitFor(() => expect(inboxTitle).toHaveFocus());
  expect(screen.queryByRole("textbox", { name: /^Message / })).toBeNull();
  expect(message.closest("[hidden]")).not.toBeNull();
  const inboxRoot = inboxTitle.closest(".ch-root");
  expect(inboxRoot).not.toBeNull();

  visit("#/threads/t-approval");
  const back = await screen.findByRole("textbox", { name: /^Message / });
  expect(back).toBe(message);
  expect(back).toHaveValue("unsent draft");
  expect(back.closest(".thread-layout")).toBe(threadRoot);
  expect(back.closest("[hidden]")).toBeNull();
  expect(screen.queryByRole("heading", { name: "Inbox" })).toBeNull();
  expect(await screen.findByRole("button", { name: "Show side panel" })).toBeVisible();

  visit("#/crew/inbox");
  const returnedTitle = await screen.findByRole("heading", { name: "Inbox" });
  expect(returnedTitle).toBeVisible();
  expect(returnedTitle.closest(".ch-root")).toBe(inboxRoot);
});

it("keeps the Inbox filter and scroll while a chat opens between visits", async () => {
  mock.reset("crew-held-account");
  visit("#/crew/inbox");
  render(<App />);
  const list = await screen.findByRole("list", { name: "Needs you" });
  expect(list).toBeVisible();
  const user = userEvent.setup();
  const filters = await screen.findByRole("group", { name: "Filter the inbox" });
  const approvals = within(filters).getByRole("button", { name: /^Approvals/ });
  await user.click(approvals);
  expect(approvals).toHaveAttribute("aria-pressed", "true");
  const main = document.getElementById("main")!;
  const scroller = main.querySelector<HTMLElement>(".ch-body-flush")!;
  main.scrollTop = 180;
  scroller.scrollTop = 240;
  act(() => {
    main.dispatchEvent(new Event("scroll"));
    scroller.dispatchEvent(new Event("scroll"));
  });

  visit("#/threads/t-approval");
  await screen.findByRole("textbox", { name: /^Message / });
  visit("#/crew/inbox");
  const returnedList = await screen.findByRole("list", { name: "Needs you" });
  expect(returnedList).toBeVisible();
  // A detached filter or scroll container can still hold its old values after a remount.
  const returnedFilters = screen.getByRole("group", { name: "Filter the inbox" });
  expect(returnedFilters).toBe(filters);
  expect(within(returnedFilters).getByRole("button", { name: /^Approvals/ })).toHaveAttribute("aria-pressed", "true");
  expect(returnedList.closest("#main")).toBe(main);
  expect(returnedList.closest(".ch-body-flush")).toBe(scroller);
  await waitFor(() => expect(main.scrollTop).toBe(180));
  expect(scroller.scrollTop).toBe(240);
});
