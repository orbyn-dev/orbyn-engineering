// @vitest-environment jsdom
import { beforeEach, expect, it } from "vitest";
import { parseRoute } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { showSideChat } from "./sideChat";

beforeEach(() => {
  window.location.hash = "#/threads/parent-1";
  useUi.setState({
    panelOpen: false,
    panelTab: null,
    sideChat: null,
    panelTabOrder: ["diff", "terminal", "browser", "review", "activity", "tools", "side-chat", "crew", "devices"],
    panelTabsClosed: ["diff", "terminal", "browser", "review", "activity", "tools", "side-chat", "crew", "devices"],
  });
});

it("records the side chat id without navigating away from the main chat", () => {
  showSideChat("side-1");
  const ui = useUi.getState();
  expect(ui.sideChat).toBe("side-1");
  expect(parseRoute(window.location.hash)).toEqual({ name: "thread", id: "parent-1" });
  expect(ui.panelOpen).toBe(false);
  expect(ui.panelTabsClosed).toContain("diff");
});
