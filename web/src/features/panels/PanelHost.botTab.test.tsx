import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Thread } from "../../api/types";
import { useConnection } from "../../product/state/connection";
import { botTabId, DRAFT_LAYOUT, RIGHT_TAB_IDS, SESSION_TAB, useUi } from "../../product/state/ui";
import { PanelHost } from "./PanelHost";

const THREAD: Thread = {
  id: "t-bot-tab",
  project_id: "p-1",
  title: "Bot tab host test",
  engine: "claude",
  model: "sonnet-4-6",
  cwd: "/repo",
  worktree: null,
  skill_profile: null,
  scratch: false,
  created_at: "2026-12-08T00:00:00Z",
  updated_at: "2026-12-08T00:00:00Z",
  active_run: null,
  last_run_state: null,
};

describe("PanelHost bot:<botId> tabs", () => {
  beforeEach(() => {
    useUi.getState().setLayoutKey(DRAFT_LAYOUT);
    useUi.setState({
      layouts: {},
      panelOpen: true,
      panelTab: "diff",
      panelTabOrder: [...RIGHT_TAB_IDS],
      panelTabsClosed: RIGHT_TAB_IDS.filter((id) => id !== "diff"),
    });
  });

  it("renders a bot:<botId> tab with custom meta, flush tabpanel body, and closes cleanly via its × button", async () => {
    const user = userEvent.setup();
    const tabId = botTabId("research");
    useUi.getState().openPanelTab(tabId);

    const onReturn = vi.fn();
    render(
      <PanelHost
        thread={THREAD}
        mode="docked"
        closing={false}
        moves={false}
        maximized={false}
        botTabMeta={(botId) =>
          botId === "research"
            ? { label: "Researcher", icon: <span data-testid="bot-tab-icon">R</span> }
            : null
        }
        renderBotTab={(botId) => <div data-testid={`bot-body-${botId}`}>Session for {botId}</div>}
        onToggleMaximize={() => undefined}
        onReturn={onReturn}
      />,
    );

    const tab = screen.getByRole("tab", { name: "Researcher" });
    expect(tab).toHaveAttribute("aria-selected", "true");
    expect(within(tab).getByTestId("bot-tab-icon")).toBeInTheDocument();

    const tabpanel = screen.getByRole("tabpanel");
    expect(tabpanel).toHaveAttribute("data-flush", "true");
    expect(within(tabpanel).getByTestId("bot-body-research")).toHaveTextContent("Session for research");

    await user.click(screen.getByRole("button", { name: "Close Researcher" }));
    expect(screen.queryByRole("tab", { name: "Researcher" })).toBeNull();
    expect(useUi.getState().panelTabOrder).not.toContain(tabId);
    expect(useUi.getState().panelTab).toBe("diff");
  });

  it("UX-542: moves focus to the selected worker tab when Open conversation leaves Session, without stealing external focus", async () => {
    const user = userEvent.setup();
    useConnection.setState({ crewPreview: true });
    useUi.setState({
      panelOpen: true,
      panelTab: SESSION_TAB,
      panelTabOrder: [...RIGHT_TAB_IDS, SESSION_TAB],
      panelTabsClosed: [...RIGHT_TAB_IDS],
    });

    render(
      <>
        <button type="button">Main thread control</button>
        <PanelHost
          thread={THREAD}
          mode="docked"
          closing={false}
          moves={false}
          maximized={false}
          botTabMeta={(botId) => (botId === "builder" ? { label: "Builder", icon: null } : null)}
          renderSessionPanel={() => (
            <button
              type="button"
              onClick={() => useUi.getState().openPanelTab(botTabId("builder"))}
            >
              Open conversation
            </button>
          )}
          renderBotTab={(botId) => <div data-testid={`bot-body-${botId}`}>Worker {botId}</div>}
          onToggleMaximize={() => undefined}
          onReturn={() => undefined}
        />
      </>,
    );

    const openConversation = screen.getByRole("button", { name: "Open conversation" });
    openConversation.focus();
    await user.keyboard("{Enter}");

    const builderTab = await screen.findByRole("tab", { name: "Builder" });
    expect(builderTab).toHaveAttribute("aria-selected", "true");
    expect(builderTab).toHaveFocus();

    // Switching tabs from outside the panel must not steal deliberate external focus.
    const outside = screen.getByRole("button", { name: "Main thread control" });
    outside.focus();
    act(() => {
      useUi.getState().openPanelTab(SESSION_TAB);
    });
    expect(outside).toHaveFocus();
  });
});
