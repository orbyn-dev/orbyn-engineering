import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it } from "vitest";
import type { Thread } from "../../../../api/types";
import { useWorkspace } from "../../../../product/state/workspace";
import { useUi } from "../../../../product/state/ui";
import { installMockFetch } from "../../../../test-support";
import { Explorer } from "../Explorer";
import { ExplorerRow, ThreadStatus } from "../ExplorerRow";
import type { Row } from "../model";
import { useExplorer } from "../store";

const handlers = { onActivate: () => undefined, onMenu: () => undefined, onFocus: () => undefined };

beforeEach(() => {
  useExplorer.getState().reset();
  installMockFetch();
  useUi.setState({
    projectFolders: true,
    panelOpen: false,
    panelTab: null,
    leftBarView: "files",
    explorerOpen: {},
    sidebarWidth: 224,
  });
});

afterEach(() => {
  cleanup();
});

it("renders borderless StatusPill badges for Read-only, Locked, Missing, and Failed states", () => {
  const rows: Row[] = [
    { key: "w1", kind: "worktree", depth: 2, projectId: "p", label: "branch-ro", open: true, badge: "Read-only" },
    { key: "w2", kind: "worktree", depth: 2, projectId: "p", label: "branch-lk", open: true, badge: "Locked" },
    { key: "w3", kind: "worktree", depth: 2, projectId: "p", label: "branch-ms", open: false, missing: true, badge: "Missing" },
  ];

  for (const r of rows) {
    const { container, unmount } = render(
      <ExplorerRow
        row={r}
        selected={false}
        focusable={false}
        menuOpen={false}
        drag={null}
        move={false}
        moving={false}
        dropTarget={false}
        handlers={handlers}
      />,
    );
    const pill = container.querySelector(".native-status-pill");
    expect(pill).not.toBeNull();
    expect(pill).toHaveTextContent(r.badge!);
    unmount();
  }

  const failedThread = {
    id: "t-fail",
    project_id: "p1",
    title: "Broken build",
    active_run: null,
    last_run_state: "failed",
    lifecycle: null,
  } as unknown as Thread;
  const { container } = render(<ThreadStatus thread={failedThread} />);
  const failPill = container.querySelector(".native-status-pill");
  expect(failPill).toHaveAttribute("data-tone", "failed");
  expect(failPill).toHaveTextContent("Failed");
});

it("renders 1px Lucide Folder / FolderOpen and FileCode2 icons on directory and file rows", () => {
  const closedDir: Row = { key: "d1", kind: "dir", depth: 3, projectId: "p", label: "src", path: "src", open: false };
  const openDir: Row = { key: "d2", kind: "dir", depth: 3, projectId: "p", label: "src", path: "src", open: true };
  const fileRow: Row = { key: "f1", kind: "file", depth: 4, projectId: "p", label: "index.ts", path: "src/index.ts" };

  const closed = render(
    <ExplorerRow row={closedDir} selected={false} focusable={false} menuOpen={false} drag={null} move={false} moving={false} dropTarget={false} handlers={handlers} />,
  );
  expect(closed.container.querySelector("svg.ic")).toHaveAttribute("stroke-width", "1");
  expect(closed.container.querySelector("svg.ic")).toHaveClass("lucide-folder");
  closed.unmount();

  const opened = render(
    <ExplorerRow row={openDir} selected={false} focusable={false} menuOpen={false} drag={null} move={false} moving={false} dropTarget={false} handlers={handlers} />,
  );
  expect(opened.container.querySelector("svg.ic")).toHaveAttribute("stroke-width", "1");
  expect(opened.container.querySelector("svg.ic")).toHaveClass("lucide-folder-open");
  opened.unmount();

  const file = render(
    <ExplorerRow row={fileRow} selected={false} focusable={false} menuOpen={false} drag={null} move={false} moving={false} dropTarget={false} handlers={handlers} />,
  );
  expect(file.container.querySelector("svg.ic")).toHaveAttribute("stroke-width", "1");
  expect(file.container.querySelector("svg.ic")).toHaveClass("lucide-file-code-2");
});

it("uses SearchPill in Explorer with Clear search button and NativeButton toolbar controls", async () => {
  const user = userEvent.setup();
  useWorkspace.setState({
    projects: {
      data: [{ id: "p-app", name: "app", path: "/app" }] as never,
      error: null,
      loading: false,
    },
  });

  const { container } = render(<Explorer route={{ name: "home" }} />);
  expect(container.querySelector(".native-search-pill")).not.toBeNull();
  expect(screen.getByRole("button", { name: "Collapse all" })).toHaveClass("native-btn");
  expect(screen.getByRole("button", { name: "Refresh" })).toHaveClass("native-btn");

  const search = screen.getByRole("searchbox", { name: "Filter files in this worktree" });
  await user.type(search, "abc");
  const clearBtn = screen.getByRole("button", { name: "Clear search" });
  await user.click(clearBtn);
  expect(search).toHaveValue("");
  expect(search).toHaveFocus();
});
