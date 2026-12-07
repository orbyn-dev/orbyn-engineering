import { render, screen } from "@testing-library/react";
import { expect, it } from "vitest";
import { PanelEmpty } from "./PanelEmpty";

it("explorer-non-git: says Not a Git repository and greys out Changes for a folder outside Git; Memory and Terminal stay enabled", () => {
  render(<PanelEmpty onOpen={() => undefined} gitless />);
  expect(screen.getByRole("heading", { name: "No tabs open" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Changes" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "Memory" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "Terminal" })).toBeEnabled();
  expect(screen.getByText("Not a Git repository.")).toBeInTheDocument();
});

it("offers Changes, Memory, and Terminal with concise Pass 582 copy for a repository", () => {
  render(<PanelEmpty onOpen={() => undefined} />);
  expect(screen.getByRole("heading", { name: "No tabs open" })).toBeInTheDocument();
  expect(screen.queryByText(/Add a tab with \+/)).toBeNull();
  expect(screen.getByRole("button", { name: "Changes" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "Memory" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "Terminal" })).toBeEnabled();
  expect(screen.queryByText("Not a Git repository.")).toBeNull();
});
