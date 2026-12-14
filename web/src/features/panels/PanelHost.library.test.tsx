import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createLibraryMock } from "../../../mock/library";
import { api } from "../../api/client";
import type { Thread } from "../../api/types";
import { useConnection } from "../../product/state/connection";
import { RIGHT_TAB_IDS, useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { installMockFetch } from "../../test-support";
import { setLibraryApi } from "../library";
import { PanelHost } from "./PanelHost";

const thread = { id: "thread-1", project_id: "p1" } as Thread;
const tabs = () => screen.getAllByRole("tab").map((tab) => tab.getAttribute("aria-label"));

beforeEach(() => {
  installMockFetch();
  vi.spyOn(api, "diff").mockResolvedValue([]);
  vi.spyOn(api, "keybindings").mockResolvedValue({ rules: [], issues: [] } as never);
  useConnection.setState({ offline: false, serviceDown: false });
  useWorkspace.setState({ threads: { "thread-1": thread } });
  useUi.setState({
    panelOpen: true,
    panelTab: null,
    terminalOpen: false,
    panelTabOrder: [...RIGHT_TAB_IDS],
    panelTabsClosed: ["terminal", "review", "tools", "crew", "devices"],
  });
});
afterEach(() => { setLibraryApi(null); vi.unstubAllGlobals(); });

const host = () => render(<PanelHost thread={thread} mode="docked" closing={false} moves={false} maximized={false} onToggleMaximize={() => {}} onReturn={() => {}} />);

it("never offers a Library tab in the right sidebar strip or + launcher even when library is offered", async () => {
  setLibraryApi(createLibraryMock());
  host();
  await act(async () => { await Promise.resolve(); });
  expect(tabs()).not.toContain("Library");
  await userEvent.setup().click(screen.getByRole("button", { name: "Open a tab" }));
  expect(screen.queryByRole("menuitem", { name: "Library" })).toBeNull();
});
