import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import type { Thread } from "../../../api/types";
import { useConnection } from "../../../product/state/connection";
import { RIGHT_TAB_IDS, useUi } from "../../../product/state/ui";
import { installMockFetch } from "../../../test-support";
import { PanelHost } from "../PanelHost";

const thread = { id: "thread-1", engine: "claude" } as Thread;

beforeEach(() => {
  installMockFetch();
  vi.spyOn(api, "diff").mockResolvedValue([]);
  vi.spyOn(api, "keybindings").mockResolvedValue({ rules: [], issues: [] } as never);
  useConnection.setState({ offline: false, serviceDown: false, crewPreview: false });
  useUi.setState({
    panelOpen: true,
    panelTab: "diff",
    terminalOpen: false,
    palette: null,
    panelTabOrder: [...RIGHT_TAB_IDS],
    panelTabsClosed: ["terminal", "tools", "devices"],
  });
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("PanelHost visible maximize/restore button", () => {
  it("renders Maximize/Restore before Close in docked and overlay modes, toggles on click, and hides it in sheet mode", async () => {
    const user = userEvent.setup();
    const onToggleMaximize = vi.fn();
    const onReturn = vi.fn();

    const view = render(
      <PanelHost
        thread={thread}
        mode="docked"
        closing={false}
        moves={false}
        maximized={false}
        onToggleMaximize={onToggleMaximize}
        onReturn={onReturn}
      />,
    );

    const maxBtn = screen.getByRole("button", { name: "Maximise panel" });
    expect(screen.queryByRole("heading", { level: 1 })).toBeNull();
    expect(maxBtn).toBeVisible();
    expect(maxBtn).toHaveAttribute("aria-pressed", "false");
    expect(maxBtn).toHaveAttribute("title", "Maximise panel");
    const endButtons = [...(maxBtn.closest(".ctx-end")?.querySelectorAll("button") ?? [])].map((b) =>
      b.getAttribute("aria-label"),
    );
    expect(endButtons).toEqual(["Maximise panel", "Close side panel"]);

    await user.click(maxBtn);
    expect(onToggleMaximize).toHaveBeenCalledTimes(1);

    view.rerender(
      <PanelHost
        thread={thread}
        mode="docked"
        closing={false}
        moves={false}
        maximized
        onToggleMaximize={onToggleMaximize}
        onReturn={onReturn}
      />,
    );
    const restoreBtn = screen.getByRole("button", { name: "Maximise panel" });
    expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("Changes");
    expect(restoreBtn).toBeVisible();
    expect(restoreBtn).toHaveAttribute("aria-pressed", "true");
    expect(restoreBtn).toHaveAttribute("title", "Restore panel");
    await user.click(restoreBtn);
    expect(onToggleMaximize).toHaveBeenCalledTimes(2);

    view.rerender(
      <PanelHost
        thread={thread}
        mode="overlay"
        closing={false}
        moves={false}
        maximized={false}
        onToggleMaximize={onToggleMaximize}
        onReturn={onReturn}
      />,
    );
    expect(screen.getByRole("button", { name: "Maximise panel" })).toBeVisible();

    view.rerender(
      <PanelHost
        thread={thread}
        mode="sheet"
        closing={false}
        moves={false}
        maximized={false}
        onToggleMaximize={onToggleMaximize}
        onReturn={onReturn}
      />,
    );
    expect(screen.queryByRole("button", { name: "Maximise panel" })).not.toBeInTheDocument();
    expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("Changes");
    expect(screen.getByRole("button", { name: "Close side panel" })).toBeVisible();
  });
});
