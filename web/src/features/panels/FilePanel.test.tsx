import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { fileTabId, useUi } from "../../product/state/ui";
import { WithFilePanel } from "./FilePanel";

const layoutState = { current: "wide" as "phone" | "small" | "medium" | "wide" | "xwide" };

vi.mock("../../lib/useLayout", () => ({
  useLayoutWidth: () => layoutState.current,
  panelOverlays: (layout: string) => layout === "small" || layout === "medium",
}));

vi.mock("./files/FileTab", () => ({
  FileTab: ({ id }: { id: string }) => <div data-testid="file-panel-tab" data-id={id} />,
}));

describe("WithFilePanel integrated IDE suppression", () => {
  beforeEach(() => {
    layoutState.current = "wide";
    useUi.setState({
      ideIntegrated: false,
      panelOpen: false,
      panelTabOrder: ["diff"],
      panelTab: "diff",
    });
  });

  afterEach(() => {
    useUi.getState().setIdeIntegrated(false);
    cleanup();
  });

  it("keeps children visible and does not mount the side file panel when ideIntegrated is true, even on phone", () => {
    const readmeTab = fileTabId({ kind: "thread", path: "README.md" });
    layoutState.current = "phone";
    useUi.setState({
      ideIntegrated: false,
      panelOpen: true,
      panelTabOrder: ["diff", readmeTab],
      panelTab: readmeTab,
    });

    const { container } = render(
      <WithFilePanel>
        <div data-testid="page-child">Page content</div>
      </WithFilePanel>,
    );

    // Baseline ADE mode on phone: .thread-main is hidden under the sheet and FileTab mounts.
    expect(container.querySelector(".thread-main")).toHaveAttribute("hidden");
    expect(screen.getByTestId("file-panel-tab")).toBeInTheDocument();

    // Turning on integrated IDE mode suppresses the side panel and restores visible children.
    act(() => {
      useUi.getState().setIdeIntegrated(true);
    });

    expect(screen.queryByTestId("file-panel-tab")).toBeNull();
    expect(container.querySelector("aside.context")).toBeNull();
    expect(container.querySelector(".thread-main[hidden]")).toBeNull();
    expect(screen.getByTestId("page-child")).toBeVisible();
  });
});
