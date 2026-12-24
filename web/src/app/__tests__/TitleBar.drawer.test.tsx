import { render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import { installMockFetch } from "../../test-support";
import { TitleBar } from "../TitleBar";

describe("TitleBar mobile drawer search deduplication", () => {
  beforeEach(() => {
    installMockFetch();
  });

  it("shows Search chats in TitleBar when the mobile drawer is closed and hides it while the drawer is open", () => {
    const { rerender } = render(<TitleBar layout="phone" navShown={false} drawerNav />);
    expect(screen.getByRole("button", { name: "Search chats" })).toBeVisible();

    rerender(<TitleBar layout="phone" navShown={true} drawerNav />);
    expect(screen.queryByRole("button", { name: "Search chats" })).toBeNull();

    rerender(<TitleBar layout="small" navShown={true} drawerNav />);
    expect(screen.queryByRole("button", { name: "Search chats" })).toBeNull();

    rerender(<TitleBar layout="small" navShown={false} drawerNav />);
    expect(screen.getByRole("button", { name: "Search chats" })).toBeVisible();
  });

  it("keeps Search chats visible on Settings when navShown is true at 641–899px (Settings sidebar has no Search chats button)", () => {
    const { rerender } = render(<TitleBar layout="small" navShown={true} drawerNav settings />);
    expect(screen.getByRole("button", { name: "Search chats" })).toBeVisible();

    rerender(<TitleBar layout="phone" navShown={true} drawerNav settings />);
    expect(screen.getByRole("button", { name: "Search chats" })).toBeVisible();
  });
});
