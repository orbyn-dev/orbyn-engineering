import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { useUi } from "../../../../product/state/ui";
import { FoldersNotice } from "../FoldersNotice";

afterEach(() => {
  cleanup();
  useUi.setState({ foldersNotice: false });
});

it("uses canonical Chat noun and points to Display & sort instead of retired Settings › Threads (UX-068)", () => {
  useUi.setState({ foldersNotice: true });
  render(<FoldersNotice />);
  const notice = screen.getByRole("group", { name: "Chats grouped by project" });
  expect(notice).toBeVisible();
  expect(notice).toHaveTextContent("Chats are now grouped by project.");
  expect(notice).toHaveTextContent("Display & sort");
  expect(notice.textContent).not.toMatch(/Settings\s*›\s*Threads/i);
  expect(notice.textContent).not.toMatch(/\bthreads\b/i);
});
