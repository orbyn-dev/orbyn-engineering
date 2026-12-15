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
  expect(screen.getByRole("tabpanel", { name: /^Personal/ })).toHaveTextContent("Only on this computer");
  await user.keyboard("{Home}");
  expect(repo).toHaveFocus();
  expect(repo).toHaveAttribute("aria-selected", "true");
});
