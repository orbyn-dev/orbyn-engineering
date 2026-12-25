import { act, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import { useUi } from "../../../product/state/ui";
import { installMockFetch } from "../../../test-support";
import "../../routeScreens.test-support";
import { App } from "../../App";

beforeEach(() => {
  installMockFetch();
  useUi.setState({ projectFolders: true });
  useUi.getState().setPrefs({ welcomeDone: true });
});

describe("the legacy settings archive route", () => {
  it("opens the real archive page, canonicalises the address, and highlights Archived chats in the sidebar", async () => {
    window.location.hash = "#/settings/archive";
    render(<App />);

    expect(await screen.findByRole("heading", { name: "Archived chats" })).toBeInTheDocument();
    await waitFor(() => expect(window.location.hash).toBe("#/archive"));
    const nav = await screen.findByRole("navigation", { name: "Workspace" });
    expect(within(nav).getByRole("link", { name: "Archived chats" })).toHaveAttribute("aria-current", "page");
    expect(within(nav).getByRole("link", { name: "Settings" })).not.toHaveAttribute("aria-current");
    expect(within(nav).getAllByRole("link", { current: "page" }).map((link) => link.textContent)).toEqual(["Archived chats"]);
  });

  it.each(["#/settings/archive/", "#/settings/archive?tab=open"])("canonicalises the legacy %s address", async (hash) => {
    window.location.hash = hash;
    render(<App />);

    expect(await screen.findByRole("heading", { name: "Archived chats" })).toBeInTheDocument();
    await waitFor(() => expect(window.location.hash).toBe("#/archive"));
  });

  it("canonicalises a legacy archive address that arrives while Archive is already mounted", async () => {
    window.location.hash = "#/archive";
    render(<App />);
    expect(await screen.findByRole("heading", { name: "Archived chats" })).toBeInTheDocument();
    await act(async () => {
      window.location.hash = "#/settings/archive?from=legacy";
    });

    await waitFor(() => expect(window.location.hash).toBe("#/archive"));
    expect(screen.getByRole("heading", { name: "Archived chats" })).toBeInTheDocument();
    const nav = await screen.findByRole("navigation", { name: "Workspace" });
    expect(within(nav).getByRole("link", { name: "Archived chats" })).toHaveAttribute("aria-current", "page");
  });
});
