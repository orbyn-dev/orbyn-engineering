import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createLibraryMock, suggestionFixtures } from "../../../../mock/library";
import { ApiFailure } from "../../../api/client";
import { useWorkspace } from "../../../product/state/workspace";
import { LibraryPanel } from "../LibraryPanel";
import { setLibraryApi } from "../api";
import type { Suggestions } from "../contract";

const typeIn = () => true;

describe("UX-458: Library repo read states", () => {
  beforeEach(() => {
    useWorkspace.setState({ threads: { t1: { id: "t1", project_id: "p1" } as never } });
  });

  afterEach(() => {
    setLibraryApi(null);
  });

  it("shows an unavailable count and never claims no team items while untrusted, and keeps Personal accessible", async () => {
    setLibraryApi(createLibraryMock({ suggestions: "untrusted" }));
    const user = userEvent.setup();
    render(<LibraryPanel threadId="t1" typeIntoTerminal={typeIn} />);

    expect(await screen.findByText(/not trusted yet, so its files are not read/)).toBeVisible();
    expect(screen.getByRole("tab", { name: "From repo · —" })).toBeVisible();
    expect(screen.queryByText("No team items in this repo")).toBeNull();

    await user.click(screen.getByRole("tab", { name: /^Personal · 4/ }));
    expect(screen.getByRole("heading", { name: "Workflows · 2" })).toBeVisible();
  });

  it("shows an unavailable count and retry on read failure, and recovers when a subsequent read succeeds", async () => {
    const mock = createLibraryMock();
    let fail = true;
    vi.spyOn(mock, "suggestions").mockImplementation(async () => {
      if (fail) throw new ApiFailure("io_error", "Disk read timed out.", 500);
      return suggestionFixtures();
    });
    setLibraryApi(mock);
    const user = userEvent.setup();
    render(<LibraryPanel threadId="t1" typeIntoTerminal={typeIn} />);

    expect(await screen.findByRole("alert")).toHaveTextContent(/Couldn’t read the repository’s files\. Disk read timed out\./);
    expect(screen.getByRole("tab", { name: "From repo · —" })).toBeVisible();
    expect(screen.queryByText("No team items in this repo")).toBeNull();

    fail = false;
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("tab", { name: "From repo · 3" })).toBeVisible();
    expect(screen.getByRole("heading", { name: "Workflows · 1" })).toBeVisible();
  });

  it("does not report zero team items while pending, and reports no team items only after a successful empty read", async () => {
    let resolveSuggestions!: (value: Suggestions) => void;
    const pending = new Promise<Suggestions>((resolve) => { resolveSuggestions = resolve; });
    const mock = createLibraryMock();
    vi.spyOn(mock, "suggestions").mockReturnValueOnce(pending);
    setLibraryApi(mock);
    render(<LibraryPanel threadId="t1" typeIntoTerminal={typeIn} />);

    expect(await screen.findByRole("status")).toHaveTextContent("Reading repository items…");
    expect(screen.getByRole("tab", { name: "From repo · —" })).toBeVisible();
    expect(screen.queryByText("No team items in this repo")).toBeNull();

    resolveSuggestions({ workflows: [], prompts: [], env_sets: [], problems: [] });
    expect(await screen.findByText("No team items in this repo")).toBeVisible();
    expect(screen.getByRole("tab", { name: "From repo · 0" })).toBeVisible();
  });
});
