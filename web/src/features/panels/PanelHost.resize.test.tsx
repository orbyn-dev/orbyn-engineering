import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../api/client";
import type { Thread } from "../../api/types";
import { fileTabId, useUi } from "../../product/state/ui";
import { installMockFetch, setViewportWidth } from "../../test-support";
import { WithFilePanel } from "./FilePanel";
import { PanelHost, PanelResizer } from "./PanelHost";
import { useEditorSessions } from "./editor/editorSessions";

beforeEach(() => {
  Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: 1400 });
  useUi.setState({ panelWidth: null });
  Object.assign(Element.prototype, { setPointerCapture: vi.fn(), releasePointerCapture: vi.fn(), hasPointerCapture: () => true });
});

afterEach(() => {
  cleanup();
  Reflect.deleteProperty(Element.prototype, "setPointerCapture");
  Reflect.deleteProperty(Element.prototype, "releasePointerCapture");
  Reflect.deleteProperty(Element.prototype, "hasPointerCapture");
  delete document.documentElement.dataset.resizing;
  vi.restoreAllMocks();
});

function setup(drawer = false) {
  const view = render(<div data-testid="panel"><PanelResizer drawer={drawer} /></div>);
  const panel = screen.getByTestId("panel");
  vi.spyOn(panel, "getBoundingClientRect").mockImplementation(() => ({ right: 1200, width: Number.parseFloat(panel.style.width) || 500 }) as DOMRect);
  return { ...view, panel, handle: screen.getByRole("separator", { name: "Resize panel" }) };
}

it("prevents selection and saves the bounded width on pointer up", () => {
  const { panel, handle } = setup();
  const down = new PointerEvent("pointerdown", { bubbles: true, cancelable: true, pointerId: 1, button: 0 });
  fireEvent(handle, down);
  expect(down.defaultPrevented).toBe(true);
  fireEvent.pointerMove(handle, { pointerId: 1, clientX: 0 });
  expect(panel.style.width).toBe("840px");
  fireEvent.pointerUp(handle, { pointerId: 1 });
  expect(useUi.getState().panelWidth).toBe(840);
  expect(handle.releasePointerCapture).toHaveBeenCalledWith(1);
  fireEvent.pointerMove(handle, { pointerId: 1, clientX: 1000 });
  expect(panel.style.width).toBe("840px");
});

it("ignores non-primary buttons and other pointers", () => {
  const { panel, handle } = setup();
  fireEvent.pointerDown(handle, { pointerId: 1, button: 2 });
  expect(handle.setPointerCapture).not.toHaveBeenCalled();
  fireEvent.pointerDown(handle, { pointerId: 2, button: 0 });
  fireEvent.pointerDown(handle, { pointerId: 3, button: 0 });
  expect(handle.setPointerCapture).toHaveBeenCalledExactlyOnceWith(2);
  fireEvent.pointerMove(handle, { pointerId: 3, clientX: 1000 });
  expect(panel.style.width).toBe("");
  fireEvent.pointerMove(handle, { pointerId: 2, clientX: 1000 });
  expect(panel.style.width).toBe("320px");
});

it.each(["pointerCancel", "lostPointerCapture"] as const)("ends a drag on %s", (eventName) => {
  const { panel, handle } = setup();
  fireEvent.pointerDown(handle, { pointerId: 1, button: 0 });
  fireEvent.pointerMove(handle, { pointerId: 1, clientX: 600 });
  fireEvent[eventName](handle, { pointerId: 1 });
  expect(useUi.getState().panelWidth).toBe(600);
  fireEvent.pointerMove(handle, { pointerId: 1, clientX: 1000 });
  expect(panel.style.width).toBe("600px");
});

it("releases capture when unmounted and keeps the double-click reset to 380 px", () => {
  const { unmount, handle } = setup();
  useUi.setState({ panelWidth: 600 });
  fireEvent.doubleClick(handle);
  expect(useUi.getState().panelWidth).toBe(380);
  fireEvent.pointerDown(handle, { pointerId: 1, button: 0 });
  unmount();
  expect(handle.releasePointerCapture).toHaveBeenCalledWith(1);
});

it.each([false, true])("restores only a drag-owned width when the divider unmounts (parent changed: %s)", (parentChanged) => {
  const { rerender, panel, handle } = setup();
  panel.style.width = "450px";
  fireEvent.pointerDown(handle, { pointerId: 1, button: 0 });
  fireEvent.pointerMove(handle, { pointerId: 1, clientX: 600 });
  if (parentChanged) panel.style.width = "";
  rerender(<div data-testid="panel" />);
  expect(panel.style.width).toBe(parentChanged ? "" : "450px");
});

it("does not save a drag into a different thread layout", () => {
  const { panel, handle } = setup();
  fireEvent.pointerDown(handle, { pointerId: 1, button: 0 });
  fireEvent.pointerMove(handle, { pointerId: 1, clientX: 600 });
  act(() => useUi.setState({ layoutKey: "another-thread" }));
  fireEvent.pointerUp(handle, { pointerId: 1 });
  expect(useUi.getState().panelWidth).toBeNull();
  // The destination has no saved width, so the panel shows the default it renders with.
  expect(panel.style.width).toBe("380px");
});

it("leaves a drawer's width to its stylesheet when the destination has no saved width", () => {
  const { panel, handle } = setup(true);
  fireEvent.pointerDown(handle, { pointerId: 1, button: 0 });
  fireEvent.pointerMove(handle, { pointerId: 1, clientX: 600 });
  act(() => useUi.setState({ layoutKey: "another-thread" }));
  fireEvent.pointerUp(handle, { pointerId: 1 });
  expect(panel.style.width).toBe("");
});

it("restores the destination width if the pointer ends before layout cleanup", () => {
  const { panel, handle } = setup();
  fireEvent.pointerDown(handle, { pointerId: 1, button: 0 });
  fireEvent.pointerMove(handle, { pointerId: 1, clientX: 600 });
  act(() => {
    useUi.setState({ layoutKey: "another-thread", panelWidth: 640 });
    fireEvent.pointerUp(handle, { pointerId: 1 });
  });
  expect(useUi.getState().panelWidth).toBe(640);
  expect(panel.style.width).toBe("640px");
});

it("makes the whole page unselectable for the length of the drag", () => {
  const { handle } = setup();
  expect(document.documentElement.dataset.resizing).toBeUndefined();
  fireEvent.pointerDown(handle, { pointerId: 1, button: 0 });
  expect(document.documentElement.dataset.resizing).toBe("panel");
  fireEvent.pointerMove(handle, { pointerId: 1, clientX: 600 });
  expect(document.documentElement.dataset.resizing).toBe("panel");
  fireEvent.pointerUp(handle, { pointerId: 1 });
  expect(document.documentElement.dataset.resizing).toBeUndefined();
});

it("takes the unselectable mark off when the drag is cut short", () => {
  const { unmount, handle } = setup();
  fireEvent.pointerDown(handle, { pointerId: 1, button: 0 });
  fireEvent.pointerCancel(handle, { pointerId: 1 });
  expect(document.documentElement.dataset.resizing).toBeUndefined();
  fireEvent.pointerDown(handle, { pointerId: 1, button: 0 });
  unmount();
  expect(document.documentElement.dataset.resizing).toBeUndefined();
});

it("writes the width on the panel only, leaving the composer lane to the column", () => {
  const view = render(
    <div className="thread-stage">
      <div className="composer-lane" data-testid="composer-lane">
        <textarea aria-label="Message" />
      </div>
      <aside data-testid="panel" style={{ width: 520 }}>
        <PanelResizer />
      </aside>
    </div>,
  );
  const panel = screen.getByTestId("panel");
  vi.spyOn(panel, "getBoundingClientRect").mockImplementation(() => ({ right: 1200, width: Number.parseFloat(panel.style.width) || 520 }) as DOMRect);
  const lane = screen.getByTestId("composer-lane");
  const handle = screen.getByRole("separator", { name: "Resize panel" });
  fireEvent.pointerDown(handle, { pointerId: 1, button: 0 });
  fireEvent.pointerMove(handle, { pointerId: 1, clientX: 600 });
  fireEvent.pointerUp(handle, { pointerId: 1 });
  expect(panel.style.width).toBe("600px");
  // The composer keeps the width its column gives it: a drag never writes a width, a reserve or padding on it.
  expect(lane.getAttribute("style")).toBeNull();
  expect(lane.querySelector("textarea")?.getAttribute("style")).toBeNull();
  expect(view.container.querySelector(".thread-stage")?.getAttribute("style")).toBeNull();
});

describe("overlay scrim, reading drawer width, and Escape close", () => {
  const thread = { id: "thread-1", engine: "claude" } as Thread;
  const FILE = fileTabId({ kind: "thread", path: "notes.md" });

  beforeEach(() => {
    installMockFetch();
    vi.spyOn(api, "diff").mockResolvedValue([]);
    vi.spyOn(api, "keybindings").mockResolvedValue({ rules: [], issues: [] } as never);
    useUi.setState({
      panelOpen: true,
      panelTab: "diff",
      panelTabOrder: ["diff", "browser", "activity", FILE],
      panelTabsClosed: [],
      panelWidth: 540,
      workspaceLayout: "console",
    });
  });

  afterEach(() => {
    useUi.setState({ workspaceLayout: "console", panelWidth: null });
  });

  it("renders a button scrim immediately before overlay PanelHost and omits it when docked, sheet, or maximized", async () => {
    const user = userEvent.setup();
    const onReturn = vi.fn();
    const view = render(
      <PanelHost thread={thread} mode="overlay" closing={false} moves={false} maximized={false} onToggleMaximize={() => {}} onReturn={onReturn} />,
    );
    const scrim = view.container.querySelector<HTMLButtonElement>("button.context-scrim");
    const aside = screen.getByRole("complementary", { name: "Thread context" });
    expect(scrim).not.toBeNull();
    expect(scrim).toHaveAttribute("type", "button");
    expect(scrim).toHaveAttribute("tabindex", "-1");
    expect(scrim).toHaveAttribute("aria-label", "Dismiss side panel");
    expect(scrim?.nextElementSibling).toBe(aside);

    await user.click(scrim!);
    expect(onReturn).toHaveBeenCalledTimes(1);

    view.rerender(
      <PanelHost thread={thread} mode="overlay" closing={false} moves={false} maximized={true} onToggleMaximize={() => {}} onReturn={onReturn} />,
    );
    expect(view.container.querySelector(".context-scrim")).toBeNull();

    view.rerender(
      <PanelHost thread={thread} mode="docked" closing={false} moves={false} maximized={false} onToggleMaximize={() => {}} onReturn={onReturn} />,
    );
    expect(view.container.querySelector(".context-scrim")).toBeNull();
  });

  it("hides the duplicate file title and Read-only pill while a preview tab is locked", async () => {
    const user = userEvent.setup();
    useEditorSessions.setState({ sessions: {}, locked: {} });
    useEditorSessions.getState().lock("thread-1", FILE, true);
    render(
      <PanelHost thread={thread} mode="docked" closing={false} moves={false} maximized={false} onToggleMaximize={() => {}} onReturn={() => {}} />,
    );
    await user.click(screen.getByRole("tab", { name: "notes.md" }));
    expect(document.querySelector(".ctx-title b")).toBeNull();
    expect(screen.queryByText("Read-only")).toBeNull();
    useEditorSessions.getState().lock("thread-1", FILE, false);
  });

  it("omits inline width and PanelResizer on reading-mode docked drawers in both PanelHost and WithFilePanel", () => {
    useUi.setState({ workspaceLayout: "reading", panelWidth: 540 });
    const hostView = render(
      <PanelHost thread={thread} mode="docked" closing={false} moves={false} maximized={false} onToggleMaximize={() => {}} onReturn={() => {}} />,
    );
    const aside = screen.getByRole("complementary", { name: "Thread context" });
    expect(aside.style.width).toBe("");
    expect(screen.queryByRole("separator", { name: "Resize panel" })).toBeNull();
    hostView.unmount();

    setViewportWidth(1200);
    useUi.setState({ workspaceLayout: "reading", panelOpen: true, panelTab: FILE, panelWidth: 540 });
    const fileView = render(
      <WithFilePanel>
        <div>Home content</div>
      </WithFilePanel>,
    );
    const filesAside = screen.getByRole("complementary", { name: "Files" });
    expect(filesAside.style.width).toBe("");
    expect(screen.queryByRole("separator", { name: "Resize panel" })).toBeNull();
    fileView.unmount();

    // Non-reading docked panel and reading overlay still render the resizer.
    useUi.setState({ workspaceLayout: "console", panelWidth: 540 });
    render(
      <PanelHost thread={thread} mode="docked" closing={false} moves={false} maximized={false} onToggleMaximize={() => {}} onReturn={() => {}} />,
    );
    expect(screen.getByRole("separator", { name: "Resize panel" })).toBeInTheDocument();
  });

  it("renders the overlay scrim and closes on scrim click or Escape in WithFilePanel", async () => {
    const user = userEvent.setup();
    setViewportWidth(800);
    useUi.setState({ panelOpen: true, panelTab: FILE });
    const view = render(
      <WithFilePanel>
        <div>Home content</div>
      </WithFilePanel>,
    );
    const scrim = view.container.querySelector<HTMLButtonElement>("button.context-scrim");
    const aside = screen.getByRole("complementary", { name: "Files" });
    expect(scrim).not.toBeNull();
    expect(scrim?.nextElementSibling).toBe(aside);
    expect(aside).toHaveAttribute("data-mode", "overlay");

    await user.click(scrim!);
    expect(useUi.getState().panelOpen).toBe(false);

    act(() => useUi.setState({ panelOpen: true, panelTab: FILE }));
    await user.keyboard("{Escape}");
    await waitFor(() => expect(useUi.getState().panelOpen).toBe(false));
  });
});
