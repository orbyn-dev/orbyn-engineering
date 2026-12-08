import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Thread } from "../../api/types";
import { botTabId, DRAFT_LAYOUT, RIGHT_TAB_IDS, useUi } from "../../product/state/ui";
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
});
