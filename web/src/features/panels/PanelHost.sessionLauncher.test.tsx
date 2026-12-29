import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../api/client";
import type { Thread } from "../../api/types";
import { useConnection } from "../../product/state/connection";
import { RIGHT_TAB_IDS, SESSION_TAB, useUi } from "../../product/state/ui";
import { installMockFetch } from "../../test-support";
import { PanelHost } from "./PanelHost";

const thread = { id: "thread-1", engine: "claude" } as Thread;

beforeEach(() => {
  installMockFetch().reset("crew");
  vi.spyOn(api, "diff").mockResolvedValue([]);
  vi.spyOn(api, "keybindings").mockResolvedValue({ rules: [], issues: [] } as never);
  useConnection.setState({ offline: false, serviceDown: false, crewPreview: true });
  useUi.setState({
    panelOpen: true,
    panelTab: null,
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

describe("PanelHost Session launcher", () => {
  it("lists Session in the + launcher and reopens the closed Session tab", async () => {
    const user = userEvent.setup();
    render(
      <PanelHost
        thread={thread}
        mode="docked"
        closing={false}
        moves={false}
        maximized={false}
        onToggleMaximize={() => {}}
        onReturn={() => {}}
        renderSessionPanel={() => <div>Thread session body</div>}
      />,
    );
    await user.click(screen.getByRole("button", { name: "Open a tab" }));
    const item = await screen.findByRole("menuitem", { name: /^Session/ });
    await user.click(item);
    expect(useUi.getState().panelTab).toBe(SESSION_TAB);
    expect(useUi.getState().panelTabOrder).toContain(SESSION_TAB);
    expect(await screen.findByText("Thread session body")).toBeInTheDocument();
  });

  it("UX-553: focuses the phone sheet heading when opened from Session details inside the hidden thread", () => {
    useUi.setState({ panelTab: SESSION_TAB, panelTabOrder: [SESSION_TAB] });
    const { rerender } = render(
      <div className="thread-layout">
        <div className="thread-main">
          <button type="button">Session details</button>
        </div>
      </div>,
    );
    screen.getByRole("button", { name: "Session details" }).focus();
    rerender(
      <div className="thread-layout">
        <div className="thread-main" hidden>
          <button type="button">Session details</button>
        </div>
        <PanelHost
          thread={thread}
          mode="sheet"
          closing={false}
          moves={false}
          maximized={false}
          onToggleMaximize={() => {}}
          onReturn={() => {}}
          renderSessionPanel={() => <div>Thread session body</div>}
        />
      </div>,
    );
    const heading = document.querySelector<HTMLElement>(".context > h1[tabindex='-1']");
    expect(heading).not.toBeNull();
    expect(heading).toHaveFocus();
  });
});
