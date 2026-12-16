import { render, screen } from "@testing-library/react";
import { expect, it } from "vitest";
import { PanelEmpty } from "./PanelEmpty";

it("explorer-non-git: says Not a Git repository and greys out Changes for a folder outside Git; Terminal, Browser, and Activity stay enabled", () => {
  render(<PanelEmpty onOpen={() => undefined} gitless />);
  expect(screen.getByRole("heading", { name: "Open a workspace tool" })).toBeInTheDocument();
  expect(screen.getByText("Inspect changes, run commands, preview apps, or follow activity.")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Changes" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "Terminal" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "Browser" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "Activity" })).toBeEnabled();
  expect(screen.getByText("Not a Git repository.")).toBeInTheDocument();
});

it("offers Changes, Terminal, Browser, and Activity with concise copy for a repository", () => {
  render(<PanelEmpty onOpen={() => undefined} />);
  expect(screen.getByRole("heading", { name: "Open a workspace tool" })).toBeInTheDocument();
  expect(screen.getByText("Inspect changes, run commands, preview apps, or follow activity.")).toBeInTheDocument();
  expect(screen.queryByText(/Add a tab with \+/)).toBeNull();
  expect(screen.getByRole("button", { name: "Changes" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "Terminal" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "Browser" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "Activity" })).toBeEnabled();
  expect(screen.queryByText("Not a Git repository.")).toBeNull();
});
