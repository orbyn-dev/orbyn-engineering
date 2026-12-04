import { act, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { ExplorerRow } from "./ExplorerRow";
import type { Row } from "./model";

afterEach(() => vi.useRealTimers());

const loading: Row = { key: "loading:x", kind: "loading", depth: 3, projectId: "p", label: "Loading files", level: { worktreeId: "w", path: "" } };
const handlers = { onActivate: () => undefined, onMenu: () => undefined, onFocus: () => undefined };

it("explorer-loading: shows nothing for a read that finishes within 400 ms, then quiet placeholder rows with no motion", () => {
  vi.useFakeTimers();
  const { container } = render(<ExplorerRow row={loading} selected={false} focusable={false} menuOpen={false} drag={null} move={false} moving={false} dropTarget={false} handlers={handlers} />);
  // The label is read at once; nothing is drawn yet.
  expect(screen.getByRole("treeitem", { name: "Loading files" })).toBeInTheDocument();
  expect(container.querySelector(".x2sk")).toBeNull();
  act(() => void vi.advanceTimersByTime(399));
  expect(container.querySelector(".x2sk")).toBeNull();
  act(() => void vi.advanceTimersByTime(1));
  expect(container.querySelectorAll(".x2sk")).toHaveLength(2);
});

const file = (change: Row["change"]): Row => ({ key: "f", kind: "file", depth: 3, projectId: "p", label: "a.ts", path: "a.ts", change });

it("draws M A D R U at the right of a file", () => {
  for (const [change, letter] of [["modified", "M"], ["added", "A"], ["deleted", "D"], ["renamed", "R"], ["untracked", "U"]] as const) {
    const { unmount } = render(<ExplorerRow row={file(change)} selected={false} focusable={false} menuOpen={false} drag={null} move={false} moving={false} dropTarget={false} handlers={handlers} />);
    expect(screen.getByText(letter)).toBeInTheDocument();
    unmount();
  }
});

it("draws a conflict as a bold ! in neutral ink on a tinted row, and a deleted file struck through", () => {
  const { unmount } = render(<ExplorerRow row={file("conflicted")} selected={false} focusable={false} menuOpen={false} drag={null} move={false} moving={false} dropTarget={false} handlers={handlers} />);
  expect(screen.getByText("!")).toHaveClass("xg-bang");
  expect(screen.getByRole("treeitem")).toHaveClass("xg-c");
  expect(screen.getByRole("treeitem")).toHaveAccessibleName("a.ts, Conflicted");
  unmount();
  render(<ExplorerRow row={file("deleted")} selected={false} focusable={false} menuOpen={false} drag={null} move={false} moving={false} dropTarget={false} handlers={handlers} />);
  expect(screen.getByRole("treeitem")).toHaveClass("xg-d");
  expect(screen.getByText("D")).toBeInTheDocument();
});

const draw = (row: Row) => render(<ExplorerRow row={row} selected={false} focusable={false} menuOpen={false} drag={null} move={false} moving={false} dropTarget={false} handlers={handlers} />);

it("explorer-narrow: a file name gives way in the middle so its last seven characters stay, with its change letter and full name kept", () => {
  const { container, unmount } = draw({ key: "f1", kind: "file", depth: 3, projectId: "p", label: "redirect.ts", path: "auth/redirect.ts", change: "modified" });
  expect(container.querySelector(".nm-head")?.textContent).toBe("redi");
  expect(container.querySelector(".nm-tail")?.textContent).toBe("rect.ts");
  // The row is read whole, with its change, and the tooltip shows the full name; the letter stays at the right edge.
  expect(screen.getByRole("treeitem")).toHaveAccessibleName("redirect.ts, Modified");
  expect(screen.getByRole("treeitem")).toHaveAttribute("title", "redirect.ts");
  expect(screen.getByRole("treeitem").lastElementChild).toHaveTextContent("M");
  unmount();
  const second = draw({ key: "f2", kind: "file", depth: 3, projectId: "p", label: "redirect.test.ts", path: "auth/redirect.test.ts", change: "modified" });
  expect(second.container.querySelector(".nm-head")?.textContent).toBe("redirect.");
  expect(second.container.querySelector(".nm-tail")?.textContent).toBe("test.ts");
});

it("explorer-narrow: a folder name is not split in the middle, and below 8 levels the indent stops growing and the tooltip names the folder", () => {
  const folder = draw({ key: "d", kind: "dir", depth: 3, projectId: "p", label: "authentication-helpers", path: "auth/authentication-helpers", open: false });
  expect(folder.container.querySelector(".nm-mid")).toBeNull();
  expect(folder.container.querySelector(".nm")?.textContent).toBe("authentication-helpers");
  folder.unmount();
  const deep = draw({ key: "deep", kind: "dir", depth: 12, projectId: "p", label: "i", path: "a/b/c/d/e/f/g/h/i", open: false });
  expect(screen.getByRole("treeitem").style.getPropertyValue("--d")).toBe("8");
  expect(screen.getByRole("treeitem")).toHaveAttribute("title", "i · a › b › c › d › e › f › g › h › i");
  deep.unmount();
  draw({ key: "shallow", kind: "dir", depth: 2, projectId: "p", label: "auth", path: "auth", open: false });
  expect(screen.getByRole("treeitem").style.getPropertyValue("--d")).toBe("2");
  expect(screen.getByRole("treeitem")).toHaveAttribute("title", "auth");
});
