import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useWorkspace } from "../../../../product/state/workspace";
import * as crewShell from "../../../crew/shell";
import { installCrewShell } from "../../crewShell";
import { ThreadRow } from "../ThreadRow";
import { makeSidebarProject, makeSidebarThread } from "./test-support";

installCrewShell(crewShell);

const actions = {
  onClick: vi.fn(), onPressStart: vi.fn(), onActionPress: vi.fn(), onMenu: vi.fn(),
  onSettle: vi.fn(), onUnsettle: vi.fn(), onSnooze: vi.fn(), onWake: vi.fn(),
  onUnpin: vi.fn(), onRowFocus: vi.fn(), onFiles: vi.fn(), onDismissWoke: vi.fn(),
};

const renderRow = (drawer = false) => {
  const row = (
    <ul>
      <ThreadRow thread={makeSidebarThread()} section="active" selected={false} multiline={false}
        multiSelected={false} focusable dragging={false} highlighted={false} verb={null} actions={actions} />
    </ul>
  );
  return render(drawer ? <div className="shell" data-drawer="open"><div className="sidebar-drawer" role="dialog" aria-modal="true">{row}</div></div> : row);
};

beforeEach(() => useWorkspace.setState({ projects: { data: [makeSidebarProject()], error: null, loading: false }, approvals: { data: [], error: null, loading: false } }));
afterEach(() => { cleanup(); vi.useRealTimers(); });

it("UX-535: Escape dismisses the desktop hover card, keeps row focus, suppresses reopen until re-entry, and preserves phone drawer Escape", () => {
  vi.useFakeTimers();
  const view = renderRow(false);
  const link = screen.getByRole("link");
  const origMatches = link.matches.bind(link);
  vi.spyOn(link, "matches").mockImplementation((sel) => (sel === ":focus-visible" ? true : origMatches(sel)));

  link.focus();
  fireEvent.focus(link);
  act(() => { vi.advanceTimersByTime(200); });
  expect(screen.getByRole("tooltip")).toHaveTextContent("Fix login");

  const docEscape = vi.fn();
  document.addEventListener("keydown", docEscape);
  fireEvent.keyDown(link, { key: "Escape" });
  document.removeEventListener("keydown", docEscape);
  expect(screen.queryByRole("tooltip")).toBeNull();
  expect(link).toHaveFocus();
  expect(docEscape).not.toHaveBeenCalled();

  // Suppressed while focus stays, reopens on next focus or hover entry.
  act(() => { vi.advanceTimersByTime(300); });
  expect(screen.queryByRole("tooltip")).toBeNull();
  fireEvent.blur(link);
  fireEvent.focus(link);
  act(() => { vi.advanceTimersByTime(200); });
  expect(screen.getByRole("tooltip")).toBeVisible();

  fireEvent.pointerLeave(link);
  fireEvent.pointerEnter(link, { pointerType: "mouse" });
  act(() => { vi.advanceTimersByTime(200); });
  expect(screen.getByRole("tooltip")).toBeVisible();
  fireEvent.keyDown(document, { key: "Escape" });
  expect(screen.queryByRole("tooltip")).toBeNull();
  fireEvent.pointerLeave(link);
  fireEvent.pointerEnter(link, { pointerType: "mouse" });
  act(() => { vi.advanceTimersByTime(200); });
  expect(screen.getByRole("tooltip")).toBeVisible();
  view.unmount();

  // Phone drawer: Escape closes the tooltip and lets the drawer handler receive Escape.
  const drawerEscape = vi.fn();
  const drawerLink = renderRow(true).getByRole("link");
  fireEvent.pointerEnter(drawerLink, { pointerType: "mouse" });
  act(() => { vi.advanceTimersByTime(200); });
  expect(screen.getByRole("tooltip")).toBeVisible();
  document.addEventListener("keydown", drawerEscape);
  fireEvent.keyDown(drawerLink, { key: "Escape" });
  document.removeEventListener("keydown", drawerEscape);
  expect(screen.queryByRole("tooltip")).toBeNull();
  expect(drawerEscape).toHaveBeenCalledOnce();
});
