import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Route } from "../../product/state/route";
import { fileTabId, useUi } from "../../product/state/ui";
import { IdeModeSwitch } from "./IdeModeSwitch";
import { useIdeMode } from "./ideModeStore";
import { IdeWorkspace } from "./IdeWorkspace";

const layoutState = { current: "wide" as "phone" | "small" | "medium" | "wide" | "xwide" };

vi.mock("../../lib/useLayout", () => ({
  useLayoutWidth: () => layoutState.current,
}));

vi.mock("../workspace", () => ({
  Explorer: ({ embedded }: { embedded?: boolean }) => (
    <div data-testid="mock-explorer" data-embedded={embedded ? "true" : "false"}>
      Explorer content
    </div>
  ),
}));

vi.mock("../panels", () => ({
  FileTab: ({ id, threadId }: { id: string; threadId: string | null }) => (
    <div data-testid="mock-file-tab" data-id={id} data-thread={threadId ?? ""}>
      File body {id}
    </div>
  ),
  TerminalDrawerBody: ({ threadId, embedded, onClose }: { threadId: string; embedded?: boolean; onClose(): void }) => (
    <div data-testid="mock-terminal" data-thread={threadId} data-embedded={embedded ? "true" : "false"}>
      <button type="button" onClick={onClose}>
        Close terminal
      </button>
    </div>
  ),
}));

function Harness({ route }: { route: Route }) {
  const ideStatus = useIdeMode((state) => state.status);
  const localMode = useIdeMode((state) => state.localMode);
  const localDock = useIdeMode((state) => state.localDock);
  const toggleDock = useIdeMode((state) => state.toggleDock);
  const integratedIde = Boolean(!ideStatus?.available && localMode === "ide");

  return (
    <div>
      <IdeModeSwitch />
      <IdeWorkspace active={integratedIde} route={route} dock={localDock} onToggleDock={toggleDock}>
        <main id="main" data-testid="live-main">
          Live thread content
        </main>
      </IdeWorkspace>
    </div>
  );
}

describe("IdeWorkspace", () => {
  beforeEach(() => {
    layoutState.current = "wide";
    useIdeMode.setState({
      status: {
        available: false,
        mode: "ade",
        dock: "docked",
        host: null,
        project_id: null,
        worktree_path: null,
        active_file: null,
        reason: "IDE mode needs the Orbyn desktop IDE shell.",
      },
      localMode: "ade",
      localDock: "docked",
      busy: false,
    });
    useUi.setState({ panelTabOrder: ["diff", "terminal"], panelTab: "diff", panelOpen: false });
  });

  afterEach(() => {
    cleanup();
  });

  it("opens integrated IDE workspace immediately without unavailable banner and preserves <main> DOM identity across ADE -> IDE -> ADE", () => {
    const { container } = render(<Harness route={{ name: "thread", id: "t-1" }} />);

    const mainInitial = screen.getByTestId("live-main");
    expect(container.querySelector(".ide-stage")).toHaveAttribute("data-ide-active", "false");

    fireEvent.click(screen.getByRole("button", { name: "IDE" }));

    expect(screen.queryByRole("status")).toBeNull();
    expect(container.querySelector(".ide-stage")).toHaveAttribute("data-ide-active", "true");
    expect(screen.getByTestId("mock-explorer")).toHaveAttribute("data-embedded", "true");
    expect(screen.getByText("Select a file from Explorer to open it here.")).toBeInTheDocument();
    expect(screen.getByTestId("mock-terminal")).toHaveAttribute("data-thread", "t-1");
    expect(screen.getByTestId("live-main")).toBe(mainInitial);

    // Zero inline shortcut badges inside buttons.
    for (const button of container.querySelectorAll("button")) {
      expect(button.textContent).not.toContain("⌘");
      expect(button.textContent).not.toContain("Ctrl");
      expect(button.querySelector("kbd")).toBeNull();
    }

    // Toggling Thread dock hides via CSS without unmounting <main>.
    fireEvent.click(screen.getByRole("button", { name: "Thread" }));
    expect(container.querySelector(".ide-thread-pane")).toHaveAttribute("data-ide-thread-hidden", "true");
    expect(screen.getByTestId("live-main")).toBe(mainInitial);

    // Returning to ADE preserves the exact same <main> DOM node.
    fireEvent.click(screen.getByRole("button", { name: "ADE" }));
    expect(container.querySelector(".ide-stage")).toHaveAttribute("data-ide-active", "false");
    expect(screen.getByTestId("live-main")).toBe(mainInitial);
  });

  it("renders multi-file tabs from useUi, switches active tab, and closes tabs", () => {
    const readmeTab = fileTabId({ kind: "thread", path: "README.md" });
    const appTab = fileTabId({ kind: "thread", path: "src/App.tsx" });
    useIdeMode.setState({ localMode: "ide" });
    useUi.setState({ panelTabOrder: ["diff", readmeTab, appTab], panelTab: readmeTab, panelOpen: true });

    render(<Harness route={{ name: "thread", id: "t-1" }} />);

    expect(screen.getByRole("tab", { name: "README.md" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByTestId("mock-file-tab")).toHaveAttribute("data-id", readmeTab);

    fireEvent.click(screen.getByRole("tab", { name: "App.tsx" }));
    expect(screen.getByRole("tab", { name: "App.tsx" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByTestId("mock-file-tab")).toHaveAttribute("data-id", appTab);

    fireEvent.click(screen.getByRole("button", { name: "Close App.tsx" }));
    expect(screen.queryByRole("tab", { name: "App.tsx" })).toBeNull();
    expect(screen.getByRole("tab", { name: "README.md" })).toHaveAttribute("aria-selected", "true");
  });

  it("returns cleanly to the empty editor state after closing the last file tab", () => {
    const readmeTab = fileTabId({ kind: "thread", path: "README.md" });
    useIdeMode.setState({ localMode: "ide" });
    useUi.setState({ panelTabOrder: ["diff", readmeTab], panelTab: readmeTab, panelOpen: true });

    render(<Harness route={{ name: "thread", id: "t-1" }} />);

    expect(screen.getByRole("tab", { name: "README.md" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByTestId("mock-file-tab")).toHaveAttribute("data-id", readmeTab);

    fireEvent.click(screen.getByRole("button", { name: "Close README.md" }));
    expect(screen.queryByRole("tab", { name: "README.md" })).toBeNull();
    expect(screen.queryByTestId("mock-file-tab")).toBeNull();
    expect(screen.getByText("Select a file from Explorer to open it here.")).toBeInTheDocument();
  });

  it("shows integrated terminal prompt when no thread is open", () => {
    useIdeMode.setState({ localMode: "ide" });
    render(<Harness route={{ name: "home" }} />);

    expect(screen.getByText("Open a thread to start an integrated terminal.")).toBeInTheDocument();
  });

  it("renders 4-tab switcher in narrow layout while keeping <main> mounted", () => {
    layoutState.current = "small";
    const { container } = render(<Harness route={{ name: "thread", id: "t-1" }} />);
    const mainInitial = screen.getByTestId("live-main");

    fireEvent.click(screen.getByRole("button", { name: "IDE" }));

    expect(container.querySelector(".ide-stage")).toHaveAttribute("data-ide-narrow", "true");
    expect(screen.getByRole("tab", { name: "Explorer" })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "Editor" })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "Terminal" })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "Thread" })).toBeInTheDocument();
    expect(screen.getByTestId("live-main")).toBe(mainInitial);

    fireEvent.click(screen.getByRole("tab", { name: "Explorer" }));
    expect(screen.getByTestId("mock-explorer")).toBeInTheDocument();
    expect(screen.getByTestId("live-main")).toBe(mainInitial);

    // Opening a file while in narrow Explorer switches to Editor automatically.
    act(() => {
      useUi.getState().openFileTab({ kind: "thread", path: "README.md" });
    });
    expect(screen.getByRole("tab", { name: "Editor" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByTestId("mock-file-tab")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("tab", { name: "Thread" }));
    expect(container.querySelector(".ide-thread-pane")).not.toHaveAttribute("data-ide-thread-hidden");
    expect(screen.getByTestId("live-main")).toBe(mainInitial);
  });
});
