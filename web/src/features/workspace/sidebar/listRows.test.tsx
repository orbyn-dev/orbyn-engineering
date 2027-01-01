import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Project } from "../../../api/types";
import { useConnection } from "../../../product/state/connection";
import { DRAFT_KEY, useDraftStore } from "../../../product/state/draftStore";
import { useUi } from "../../../product/state/ui";
import {
  DragBoundary,
  DraftRow,
  DropPlaceholder,
  EmptyProjectRow,
  FolderHeader,
  Group,
} from "./listRows";
import { undoLatest, useUndoNotice } from "./threadUndo";

const project = (over: Partial<Project> = {}): Project => ({
  id: "p1",
  name: "Alpha",
  path: "/code/alpha",
  trusted: true,
  is_git: true,
  created_at: "2026-01-01T00:00:00Z",
  managed: false,
  scratch: false,
  ...over,
});

const setDraft = (text: string, ignored: File[] = []) => {
  useUi.setState({ drafts: { [DRAFT_KEY]: text }, draftProject: "p1" });
  useDraftStore.setState({ files: ignored });
};

beforeEach(() => {
  useConnection.setState({ crewPreview: false });
  useUi.setState({ drafts: {}, draftProject: null, groups: {} });
  useDraftStore.setState(useDraftStore.getInitialState(), true);
});

describe("EmptyProjectRow", () => {
  it("opens a trusted project and shows a quiet 0 count without inline empty copy", () => {
    const view = render(<EmptyProjectRow project={project()} />);
    const link = screen.getByRole("link", { name: "Open Alpha" });
    expect(link).toHaveAttribute("href", "#/projects/p1");
    expect(link).toHaveTextContent("Alpha");
    expect(within(link).getByLabelText("0 threads")).toHaveTextContent("0");
    expect(screen.queryByText("No threads yet")).toBeNull();
    expect(view.container.querySelector(".project-monogram")).not.toBeNull();
    expect(screen.queryByText("Not trusted")).toBeNull();
  });

  it("sends an untrusted project to trust review and stacks Not trusted below the name", () => {
    const view = render(<EmptyProjectRow project={project({ trusted: false })} />);
    const link = screen.getByRole("link", { name: "Review trust for Alpha" });
    expect(link).toHaveAttribute("href", "#/trust/p1");
    expect(link).toHaveAttribute("data-untrusted", "true");
    const stack = link.querySelector(".empty-project-text");
    expect(stack).not.toBeNull();
    expect(within(stack as HTMLElement).getByText("Alpha")).toHaveClass("thread-row-title");
    expect(within(stack as HTMLElement).getByText("Not trusted")).toBeVisible();
    expect(within(link).queryByText("No threads yet")).toBeNull();
    expect(view.container.querySelector(".row-status.tone-warn")).not.toBeNull();
  });
});

describe("DraftRow", () => {
  it("draws nothing on the new or home screens, or for an empty draft", () => {
    setDraft("Something to send");
    const newView = render(<DraftRow route={{ name: "new", projectId: "p1" }} />);
    expect(newView.container).toBeEmptyDOMElement();
    newView.unmount();

    const homeView = render(<DraftRow route={{ name: "home" }} />);
    expect(homeView.container).toBeEmptyDOMElement();
    homeView.unmount();

    setDraft("   ");
    const emptyView = render(<DraftRow route={{ name: "thread", id: "t1" }} />);
    expect(emptyView.container).toBeEmptyDOMElement();
  });

  it("shows the first line of the unsent draft and opens it for its project", () => {
    setDraft("First line\nSecond line");
    render(<DraftRow route={{ name: "thread", id: "t1" }} />);
    const link = screen.getByRole("link");
    expect(link).toHaveAttribute("href", "#/new/p1");
    expect(within(link).getByText("First line")).toBeVisible();
    expect(within(link).queryByText("Second line")).toBeNull();
    expect(within(link).getByText("Unsent")).toBeVisible();
    expect(within(link).getByRole("button", { name: "Discard draft" })).toBeVisible();
  });

  it("counts files when the draft has no words", () => {
    setDraft("", [new File(["a"], "a.txt"), new File(["b"], "b.txt")]);
    render(<DraftRow route={{ name: "thread", id: "t1" }} />);
    const link = screen.getByRole("link");
    expect(link).toHaveAttribute("href", "#/new/p1");
    expect(within(link).getByText("2 files")).toBeVisible();
  });

  it("opens a draft with no project at the plain new-thread address", () => {
    useUi.setState({ drafts: { [DRAFT_KEY]: "No project yet" }, draftProject: null });
    render(<DraftRow route={{ name: "thread", id: "t1" }} />);
    expect(screen.getByRole("link")).toHaveAttribute("href", "#/new");
  });

  it("discards the draft and its files, and the undo puts both back", async () => {
    await act(async () => {
      await undoLatest();
    });
    const file = new File(["x"], "x.txt");
    setDraft("Keep these words", [file]);
    const linkClick = vi.fn();
    render(<div onClick={linkClick}><DraftRow route={{ name: "thread", id: "t1" }} /></div>);
    fireEvent.click(screen.getByRole("button", { name: "Discard draft" }));
    expect(linkClick).not.toHaveBeenCalled();
    expect(useUi.getState().drafts[DRAFT_KEY]).toBeUndefined();
    expect(useDraftStore.getState().files).toEqual([]);
    expect(useUndoNotice.getState().notice).toEqual({ action: "Discarded", count: 1 });

    await act(async () => {
      await undoLatest();
    });
    expect(useUi.getState().drafts[DRAFT_KEY]).toBe("Keep these words");
    expect(useDraftStore.getState().files).toEqual([file]);
    expect(useUndoNotice.getState().notice).toBeNull();
  });
});

describe("Group", () => {
  it("expands and collapses through the remembered fold", () => {
    const view = render(
      <Group id="g" label="Active" count={3} defaultOpen={false}>
        <li>row one</li>
      </Group>,
    );
    const head = screen.getByRole("button", { name: /Active/ });
    expect(head).toHaveAttribute("aria-expanded", "false");
    expect(head).toHaveTextContent("3");
    expect(view.container.querySelector(".group")).toHaveAttribute("data-drop-section", "none");
    expect(useUi.getState().groups.g).toBeUndefined();

    fireEvent.click(head);
    expect(useUi.getState().groups.g).toBe(true);
    expect(head).toHaveAttribute("aria-expanded", "true");
    fireEvent.click(head);
    expect(useUi.getState().groups.g).toBe(false);
    expect(head).toHaveAttribute("aria-expanded", "false");
  });

  it("uses a saved fold over the default, and forces a group open without forgetting the choice", () => {
    useUi.setState({ groups: { g: false } });
    const saved = render(
      <Group id="g" label="Active" count={1} defaultOpen>
        <li>row one</li>
      </Group>,
    );
    expect(screen.getByRole("button", { name: /Active/ })).toHaveAttribute("aria-expanded", "false");
    saved.unmount();

    useUi.setState({ groups: {} });
    const forced = render(
      <Group id="g" label="Settled" count={2} defaultOpen={false} dropSection="settled" forceOpen>
        <li>row two</li>
      </Group>,
    );
    const head = screen.getByRole("button", { name: /Settled/ });
    expect(head).toHaveAttribute("aria-expanded", "true");
    expect(forced.container.querySelector(".group")).toHaveAttribute("data-drop-section", "settled");
    expect(screen.getByText("row two")).toBeVisible();
    fireEvent.click(head);
    expect(useUi.getState().groups.g).toBe(true);
    expect(head).toHaveAttribute("aria-expanded", "true");
  });
});

describe("drag rows", () => {
  it("draws boundaries and placeholders with their section and active state", () => {
    const view = render(
      <ul>
        <DragBoundary label="Pinned" section="pinned" active={false} />
        <DragBoundary label="Active" section="active" active />
        <DropPlaceholder label="Settled" section="settled" active={false} />
        <DropPlaceholder label="Settled here" section="settled" active />
      </ul>,
    );
    const [pinned, active, settled, here] = [...view.container.querySelectorAll("li")];
    expect(pinned).toHaveTextContent("Pinned");
    expect(pinned).toHaveAttribute("data-drop-section", "pinned");
    expect(pinned).not.toHaveAttribute("data-active");
    expect(active).toHaveAttribute("data-active", "true");
    expect(settled).not.toHaveAttribute("data-active");
    expect(here).toHaveAttribute("data-active", "true");
    expect(here).toHaveAttribute("data-drop-section", "settled");
  });
});

describe("FolderHeader", () => {
  const folder = (over: Partial<Project> = {}, options: { collapsed?: boolean; count?: number; needs?: number; label?: string } = {}) => {
    const onToggle = vi.fn();
    const onMenu = vi.fn();
    const item = project(over);
    const view = render(
      <FolderHeader
        project={item}
        label={options.label ?? item.name}
        collapsed={options.collapsed ?? false}
        count={options.count ?? 0}
        needs={options.needs ?? 0}
        onToggle={onToggle}
        onMenu={onMenu}
      />,
    );
    return { view, onToggle, onMenu };
  };

  it("opens, closes and menus its folder, and links to a new thread", () => {
    const { view, onToggle, onMenu } = folder();
    const toggle = screen.getByRole("button", { name: /Alpha/ });
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    expect(toggle).toHaveTextContent("Alpha");
    expect(view.container.querySelector(".project-swatch")).not.toBeNull();
    expect(view.container.querySelector(".project-icon-visual")).toBeNull();
    expect(view.container.querySelector(".group-count")).toHaveTextContent("0");
    expect(view.container.querySelector(".folder-needs")).toBeNull();
    const plus = screen.getByRole("link", { name: "New chat in Alpha" });
    expect(plus).toHaveAttribute("href", "#/new/p1");

    fireEvent.click(toggle);
    expect(onToggle).toHaveBeenCalledTimes(1);
    const context = new MouseEvent("contextmenu", { bubbles: true, cancelable: true });
    fireEvent(toggle, context);
    expect(context.defaultPrevented).toBe(true);
    expect(onMenu).toHaveBeenCalledTimes(1);
  });

  it("shows the count whether expanded or collapsed and gates the Crew inbox link on Crew Preview", () => {
    const open = folder({}, { collapsed: false, count: 5, needs: 2 });
    expect(screen.getByRole("button", { name: /Alpha/ })).toHaveAttribute("aria-expanded", "true");
    expect(open.view.container.querySelector(".group-count")).toHaveTextContent("5");
    expect(screen.queryByRole("link", { name: "2 waiting on you in Alpha" })).toBeNull();
    expect(open.view.container.querySelector(".folder-needs .sr-only")).toHaveTextContent("2 waiting on you");
    expect(open.view.container.querySelector(".folder-needs [aria-hidden]")).toHaveTextContent("2");
    open.view.unmount();

    useConnection.setState({ crewPreview: true });
    const { view } = folder({}, { collapsed: true, count: 5, needs: 2 });
    const toggle = screen.getByRole("button", { name: /Alpha/ });
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(screen.getByRole("link", { name: "2 waiting on you in Alpha" })).toHaveAttribute("href", "#/crew/inbox?project=p1");
    expect(view.container.querySelector(".folder-needs .sr-only")).toHaveTextContent("2 waiting on you");
    expect(view.container.querySelector(".folder-needs [aria-hidden]")).toHaveTextContent("2");
    expect(view.container.querySelector(".group-count")).toHaveTextContent("5");
  });

  it("draws a structured project icon in place of the identity swatch", () => {
    const { view } = folder({ project_icon: { kind: "emoji", emoji: "🚀" } }, { label: "Rocket" });
    expect(view.container.querySelector(".project-icon-visual")).toHaveTextContent("🚀");
    expect(view.container.querySelector(".project-swatch")).toBeNull();
    expect(screen.getByRole("button", { name: /Rocket/ })).toBeVisible();
  });
});

it("includes snapshot-only drafts and restores the exact project, checkout and capture on undo", async () => {
  const file = new File(["png"], "capture.png");
  const shot = { file, key: "s", captureId: "s", name: file.name, preview: "", source: null };
  setDraft("");
  useDraftStore.setState({ snapShots: [shot], reuseWorktree: "feature" });
  render(<DraftRow route={{ name: "thread", id: "t1" }} />);
  expect(screen.getByRole("link")).toHaveAttribute("href", "#/new/p1");
  fireEvent.click(screen.getByRole("button", { name: "Discard draft" }));
  expect(useDraftStore.getState()).toMatchObject({ snapShots: [], reuseWorktree: null });
  await act(async () => {
    useUi.setState({ draftProject: "p2" });
    await undoLatest();
  });
  expect(screen.getByRole("link")).toHaveAttribute("href", "#/new/p1");
  expect(useDraftStore.getState()).toMatchObject({ snapShots: [shot], reuseWorktree: "feature" });
});

describe("DraftUndoAudit", () => {
  it("recovers the latest of two consecutive draft discards with its own attachment and project", async () => {
    await act(async () => {
      await undoLatest();
    });
    useUi.setState({ drafts: {}, draftProject: null, toasts: [] });
    useDraftStore.setState(useDraftStore.getInitialState(), true);
    const first = new File(["one"], "first.txt");
    const second = new File(["two"], "second.txt");
    render(<DraftRow route={{ name: "thread", id: "test" }} />);

    for (const [text, file, projectId] of [
      ["first", first, "p1"],
      ["second", second, "p2"],
    ] as const) {
      act(() => {
        useUi.setState({ drafts: { [DRAFT_KEY]: text }, draftProject: projectId });
        useDraftStore.setState({ files: [file] });
      });
      fireEvent.click(screen.getByRole("button", { name: "Discard draft" }));
      expect(useUi.getState().drafts[DRAFT_KEY]).toBeUndefined();
      expect(useDraftStore.getState().files).toEqual([]);
      expect(useUndoNotice.getState().notice).toEqual({ action: "Discarded", count: 1 });
    }

    await act(async () => {
      await undoLatest();
    });
    expect(useUi.getState().drafts[DRAFT_KEY]).toBe("second");
    expect(useUi.getState().draftProject).toBe("p2");
    expect(useDraftStore.getState().files).toEqual([second]);
    expect(useUi.getState().toasts).toEqual([]);
    expect(useUndoNotice.getState().notice).toBeNull();
  });

  it("preserves a genuinely newer open draft after two consecutive discards", async () => {
    await act(async () => {
      await undoLatest();
    });
    useUi.setState({ drafts: {}, draftProject: null, toasts: [] });
    useDraftStore.setState(useDraftStore.getInitialState(), true);
    const newer = new File(["three"], "third.txt");
    render(<DraftRow route={{ name: "thread", id: "test" }} />);

    for (const [text, file] of [
      ["first", new File(["one"], "first.txt")],
      ["second", new File(["two"], "second.txt")],
    ] as const) {
      act(() => {
        useUi.setState({ drafts: { [DRAFT_KEY]: text }, draftProject: "p1" });
        useDraftStore.setState({ files: [file] });
      });
      fireEvent.click(screen.getByRole("button", { name: "Discard draft" }));
    }

    act(() => {
      useUi.setState({ drafts: { [DRAFT_KEY]: "third" }, draftProject: "p3" });
      useDraftStore.setState({ files: [newer] });
    });

    await act(async () => {
      await undoLatest();
    });
    expect(useUi.getState().drafts[DRAFT_KEY]).toBe("third");
    expect(useUi.getState().draftProject).toBe("p3");
    expect(useDraftStore.getState().files).toEqual([newer]);
    expect(useUi.getState().toasts.map((toast) => toast.text)).toContain("A newer draft is open. It was left unchanged.");
  });
});
