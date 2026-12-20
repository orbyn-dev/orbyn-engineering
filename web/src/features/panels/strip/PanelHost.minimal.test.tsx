import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import type { Thread } from "../../../api/types";
import { useConnection } from "../../../product/state/connection";
import { RIGHT_TAB_IDS, useUi } from "../../../product/state/ui";
import { installMockFetch } from "../../../test-support";
import { PanelHost } from "../PanelHost";

const thread = { id: "thread-1", engine: "claude" } as Thread;
let mock: ReturnType<typeof installMockFetch>;
const host = (mode: "docked" | "sheet" = "docked", onReturn = () => {}) => render(<PanelHost thread={thread} mode={mode} closing={false} moves={false} maximized={false} onToggleMaximize={() => {}} onReturn={onReturn} />);

beforeEach(() => {
  mock = installMockFetch();
  vi.spyOn(api, "diff").mockResolvedValue([]);
  vi.spyOn(api, "keybindings").mockResolvedValue({ rules: [], issues: [] } as never);
  useConnection.setState({ offline: false, serviceDown: false, crewPreview: false });
  useUi.setState({ panelOpen: true, panelTab: null, terminalOpen: false, panelTabOrder: [...RIGHT_TAB_IDS], panelTabsClosed: ["terminal", "tools", "devices"] });
});
afterEach(() => { vi.restoreAllMocks(); vi.unstubAllGlobals(); });

it("shows the Open a tab heading and all 8 built-in tabs in the merged order, with Crew before Devices", async () => {
  mock.reset("crew");
  useConnection.setState({ crewPreview: true });
  const user = userEvent.setup();
  host();
  await user.click(screen.getByRole("button", { name: "Open a tab" }));
  const menu = await screen.findByRole("menu", { name: "Open a tab" });
  expect(within(menu).getByText("Open a tab")).toBeInTheDocument();
  const labels = within(menu).getAllByRole("menuitem").map((item) => item.getAttribute("data-label"));
  expect(labels.slice(0, 8)).toEqual(["Changes", "Terminal", "Browser", "Review", "Activity", "Tools", "Crew", "Devices"]);
  expect(labels.slice(8)).toEqual(["Session", "Open file…"]);
});

it("keeps the desktop strip controls, and on the phone sheet drops Back to thread and the strip menu for Close only", async () => {
  const onReturn = vi.fn();
  const desktop = host("docked", onReturn);
  expect(screen.getByRole("button", { name: "Tab menu" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Maximise panel" })).toBeInTheDocument();
  desktop.unmount();
  host("sheet", onReturn);
  expect(screen.queryByRole("button", { name: "Back to thread" })).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Tab menu" })).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Maximise panel" })).not.toBeInTheDocument();
  expect(screen.getByRole("tab", { name: "Changes" })).toHaveAttribute("aria-selected", "true");
  await userEvent.setup().click(screen.getByRole("button", { name: "Close side panel" }));
  expect(onReturn).toHaveBeenCalledTimes(1);
});
