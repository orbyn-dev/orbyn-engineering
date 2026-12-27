import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import * as pluginsEndpoints from "../../../api/endpoints/plugins";
import * as pluginsApi from "../api";
import { BrowserProfilesPanel } from "./BrowserProfilesPanel";

describe("BrowserProfilesPanel accessibility", () => {
  afterEach(() => { vi.restoreAllMocks(); });

  it("drops trailing ellipsis from row action aria-labels while preserving visible labels", async () => {
    vi.spyOn(pluginsEndpoints, "listBrowserProfiles").mockResolvedValue([{ id: "p-1", name: "Work", in_use: false }]);
    render(<BrowserProfilesPanel />);
    expect(await screen.findByRole("button", { name: "Rename Work" })).toHaveTextContent("Rename…");
    expect(screen.getByRole("button", { name: "Clear Work" })).toHaveTextContent("Clear…");
    expect(screen.getByRole("button", { name: "Delete Work" })).toHaveTextContent("Delete…");
  });

  it("restores focus to New profile on cancel/create without stealing external focus", async () => {
    let profiles: Array<{ id: string; name: string; in_use: boolean }> = [];
    vi.spyOn(pluginsEndpoints, "listBrowserProfiles").mockImplementation(async () => [...profiles]);
    const queue: Array<(p: { id: string; name: string; in_use: boolean }) => void> = [];
    vi.spyOn(pluginsApi, "createBrowserProfile").mockImplementation(() => new Promise((resolve) => {
      queue.push((created) => { profiles = [...profiles, created]; resolve(created); });
    }));

    const user = userEvent.setup();
    render(<><button type="button">Outside</button><BrowserProfilesPanel /></>);
    await user.click(await screen.findByRole("button", { name: "New profile" }));
    await user.keyboard("{Escape}");
    expect(await screen.findByRole("button", { name: "New profile" })).toHaveFocus();

    await user.click(screen.getByRole("button", { name: "New profile" }));
    await user.type(screen.getByRole("textbox", { name: "Profile name" }), "Work");
    await user.click(screen.getByRole("button", { name: "Create" }));
    queue.shift()?.({ id: "p-1", name: "Work", in_use: false });
    expect(await screen.findByText("Work")).toBeVisible();
    await waitFor(() => expect(screen.getByRole("button", { name: "New profile" })).toHaveFocus());

    await user.click(screen.getByRole("button", { name: "New profile" }));
    await user.type(screen.getByRole("textbox", { name: "Profile name" }), "Personal");
    await user.click(screen.getByRole("button", { name: "Create" }));
    const outside = screen.getByRole("button", { name: "Outside" });
    outside.focus();
    queue.shift()?.({ id: "p-2", name: "Personal", in_use: false });
    await waitFor(() => expect(screen.getByRole("button", { name: "New profile" })).toBeVisible());
    expect(outside).toHaveFocus();
  });
});
