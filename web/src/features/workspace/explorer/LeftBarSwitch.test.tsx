import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { DEFAULT_SIDEBAR_WIDTH, useUi } from "../../../product/state/ui";
import { setViewportWidth } from "../../../test-support";
import { LeftBarSwitch } from "./LeftBarSwitch";

describe("LeftBarSwitch", () => {
  beforeEach(() => {
    useUi.setState({ leftBarView: "threads", sidebarWidth: DEFAULT_SIDEBAR_WIDTH });
  });

  afterEach(() => {
    cleanup();
  });

  it("keeps text labels on phone (390px) even when sidebarWidth is narrower than the desktop icon threshold", () => {
    setViewportWidth(390);
    useUi.setState({ sidebarWidth: 180 });
    render(<LeftBarSwitch />);

    const tablist = screen.getByRole("tablist", { name: "Left bar view" });
    expect(tablist).not.toHaveAttribute("data-narrow");
    expect(screen.getByRole("tab", { name: "Threads" })).toHaveTextContent("Threads");
    expect(screen.getByRole("tab", { name: "Files" })).toHaveTextContent("Files");
  });

  it("switches to icon-only tabs on desktop when sidebarWidth is below 204px", () => {
    setViewportWidth(1200);
    useUi.setState({ sidebarWidth: 180 });
    render(<LeftBarSwitch />);

    const tablist = screen.getByRole("tablist", { name: "Left bar view" });
    expect(tablist).toHaveAttribute("data-narrow", "true");
    expect(screen.getByRole("tab", { name: "Threads" })).toHaveTextContent("");
    expect(screen.getByRole("tab", { name: "Files" })).toHaveTextContent("");
  });
});
