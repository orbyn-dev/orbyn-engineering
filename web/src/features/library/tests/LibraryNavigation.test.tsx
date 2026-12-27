import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it } from "vitest";
import { createLibraryMock } from "../../../../mock/library";
import { LibraryPanel } from "../LibraryPanel";
import { setLibraryApi } from "../api";

afterEach(() => { setLibraryApi(null); });

it("moves between sources by keyboard and keeps actions outside the tab list", async () => {
  setLibraryApi(createLibraryMock());
  const user = userEvent.setup();
  render(<LibraryPanel threadId="t1" typeIntoTerminal={() => false} />);
  await screen.findByRole("tablist", { name: "Library" });
  const tabs = screen.getByRole("tablist", { name: "Library" });
  const repo = within(tabs).getByRole("tab", { name: /^From repo/ });
  expect(within(tabs).queryByRole("button")).toBeNull();
  repo.focus();
  await user.keyboard("{ArrowRight}");
  const personalTab = within(tabs).getByRole("tab", { name: /^Personal/ });
  expect(personalTab).toHaveFocus();
  expect(personalTab).toHaveAttribute("aria-selected", "true");
  expect(screen.getByRole("tabpanel", { name: /^Personal/ })).toHaveTextContent("Workflows · 2");
  await user.keyboard("{Home}");
  expect(repo).toHaveFocus();
  expect(repo).toHaveAttribute("aria-selected", "true");
});

it.each([
  ["Add value", "Value for API_TOKEN"],
  ["Replace value", "New value for API_BASE"],
])("focuses the inline password field when opening %s with the keyboard", async (action, label) => {
  const mock = createLibraryMock();
  setLibraryApi(mock);
  const user = userEvent.setup();
  render(<LibraryPanel threadId="t1" typeIntoTerminal={() => false} />);
  await user.click(await screen.findByRole("tab", { name: /^Personal/ }));
  await user.click(await screen.findByRole("button", { name: /^work-laptop/ }));
  screen.getByRole("button", { name: action }).focus();
  await user.keyboard("{Enter}");

  const field = screen.getByLabelText(label);
  expect(field).toHaveFocus();
  await user.tab();
  expect(screen.getByRole("button", { name: "Cancel" })).toHaveFocus();
  await user.tab({ shift: true });
  expect(field).toHaveFocus();
  expect(mock.writes).toEqual([]);
});
