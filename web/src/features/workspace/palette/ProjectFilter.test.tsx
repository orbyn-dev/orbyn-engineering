import { act, fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import type { Project } from "../../../api/types";
import { updateStatus } from "../../../../mock/fixtures/workspace";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { UpdatePill } from "../app-chrome/Updates";
import { CustomSnoozeDialog } from "../sidebar/threadMenu";
import { popupPlace, POPUP_HEIGHT, POPUP_WIDTH, ProjectFilter } from "./ProjectFilter";

const window1280 = { width: 1280, height: 800 };

const project = (id: string, name: string): Project => ({
  id,
  name,
  path: `/code/${id}`,
  trusted: true,
  is_git: true,
  created_at: "2026-01-01T00:00:00Z",
  managed: false,
  scratch: false,
});

const alpha = project("p1", "Alpha");
const beta = project("p2", "Beta");

/** jsdom boxes are all zeroes; these tests give the trigger the place a browser would. */
const rect = (left: number, bottom: number): DOMRect => ({
  left,
  right: left + 20,
  top: bottom - 20,
  bottom,
  width: 20,
  height: 20,
  x: left,
  y: bottom - 20,
  toJSON: () => ({}),
});

const option = (name: string) => screen.getByRole("option", { name });

/** Opens the filter from its trigger and returns both halves the keyboard and the pointer use. */
function open() {
  const trigger = screen.getByRole("button", { name: /filter chats by project/i });
  trigger.getBoundingClientRect = () => rect(100, 100);
  fireEvent.click(trigger);
  return { trigger, input: screen.getByRole("combobox", { name: "Search projects" }) };
}

describe("popupPlace", () => {
  it("opens under the trigger, left edges aligned", () => {
    expect(popupPlace({ left: 173, bottom: 112 }, window1280)).toEqual({ left: 173, top: 116 });
  });
  it("keeps the popup inside the window sideways, never flush at x=0", () => {
    expect(popupPlace({ left: 1200, bottom: 100 }, window1280).left).toBe(1280 - POPUP_WIDTH - 8);
    expect(popupPlace({ left: -50, bottom: 100 }, window1280).left).toBe(8);
  });
  it("keeps it inside the window vertically too", () => {
    expect(popupPlace({ left: 100, bottom: 790 }, window1280).top).toBe(800 - POPUP_HEIGHT - 8);
    expect(popupPlace({ left: 100, bottom: -40 }, window1280).top).toBe(8);
  });
});

describe("ProjectFilter", () => {
  beforeEach(() => useUi.setState({ projectFilter: [] }));

  it("names the scoped projects on its trigger with the visible label first (WCAG 2.5.3) and draws up to two badges", () => {
    const { container } = render(<ProjectFilter projects={[alpha, beta]} />);
    const empty = screen.getByRole("button", { name: "Projects, filter chats by project" });
    expect(empty).toHaveTextContent("Projects");
    expect(empty.getAttribute("aria-label")?.startsWith(empty.textContent?.trim() ?? "")).toBe(true);
    expect(empty).toHaveAttribute("title", "Projects, filter chats by project");
    expect(empty).toHaveAttribute("aria-expanded", "false");
    expect(container.querySelector(".filter-stack")).toBeNull();
    expect(container.querySelector(".project-monogram")).toBeNull();

    act(() => useUi.setState({ projectFilter: ["p1"] }));
    const one = screen.getByRole("button", { name: "Alpha, filter chats by project" });
    expect(one).toHaveTextContent("Alpha");
    expect(one.getAttribute("aria-label")?.startsWith("Alpha")).toBe(true);
    expect(one).toHaveAttribute("title", "Alpha, filter chats by project");
    expect(container.querySelectorAll(".project-monogram")).toHaveLength(1);

    act(() => useUi.setState({ projectFilter: ["p1", "p2"] }));
    const multi = screen.getByRole("button", { name: "2 projects, filter chats by project: Alpha, Beta" });
    expect(multi).toBeVisible();
    expect(multi).toHaveTextContent("2 projects");
    expect(multi.getAttribute("aria-label")?.startsWith("2 projects")).toBe(true);
    expect(multi).toHaveAttribute("title", "2 projects, filter chats by project: Alpha, Beta");
    expect(container.querySelectorAll(".filter-stack .project-monogram")).toHaveLength(2);
  });

  it("opens under its trigger with All projects selected, and filters as it is typed", () => {
    render(<ProjectFilter projects={[alpha, beta]} />);
    const { trigger, input } = open();
    expect(trigger).toHaveAttribute("aria-expanded", "true");
    expect(input).toHaveFocus();
    expect(input).toHaveAttribute("placeholder", "Search projects...");
    const popup = document.querySelector<HTMLElement>(".filter-popup");
    expect(popup?.style.left).toBe("100px");
    expect(popup?.style.top).toBe("104px");
    const listbox = screen.getByRole("listbox", { name: "Projects" });
    expect(listbox).toHaveAttribute("aria-multiselectable", "true");
    expect(input).toHaveAttribute("aria-expanded", "true");
    expect(input).toHaveAttribute("aria-controls", listbox.id);
    expect(input).toHaveAttribute("aria-activedescendant", option("All projects").id);
    expect(screen.getAllByRole("option")).toHaveLength(3);
    expect(option("All projects")).toHaveAttribute("aria-selected", "true");
    expect(option("Alpha")).toHaveAttribute("aria-selected", "false");
    expect(option("Beta")).toHaveAttribute("aria-selected", "false");
    expect(option("Alpha").querySelector("button")).toBeNull();

    fireEvent.change(input, { target: { value: "  BETA  " } });
    expect(option("Beta")).toBeVisible();
    expect(screen.queryByRole("option", { name: "Alpha" })).toBeNull();
    expect(screen.queryByRole("option", { name: "All projects" })).toBeNull();
    fireEvent.change(input, { target: { value: "nothing" } });
    expect(screen.getByText("No matching projects.")).toBeVisible();
    expect(screen.queryAllByRole("option")).toHaveLength(0);
    fireEvent.change(input, { target: { value: "" } });
    expect(option("All projects")).toBeVisible();
    expect(screen.getAllByRole("option")).toHaveLength(3);
  });

  it("moves the active row with the arrows, clamps at both ends, and picks one on Enter", () => {
    render(<ProjectFilter projects={[alpha, beta]} />);
    const { input } = open();
    const active = () => screen.getAllByRole("option").find((item) => item.hasAttribute("data-active"));

    fireEvent.keyDown(input, { key: "ArrowUp" });
    expect(active()).toHaveTextContent("All projects");
    fireEvent.keyDown(input, { key: "ArrowDown" });
    expect(active()).toHaveTextContent("Alpha");
    fireEvent.keyDown(input, { key: "ArrowDown" });
    expect(active()).toHaveTextContent("Beta");
    const prevented = new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true, cancelable: true });
    fireEvent(input, prevented);
    expect(prevented.defaultPrevented).toBe(true);
    expect(active()).toHaveTextContent("Beta");

    fireEvent.keyDown(input, { key: "Enter" });
    expect(useUi.getState().projectFilter).toEqual(["p2"]);
    expect(screen.queryByRole("listbox", { name: "Projects" })).toBeNull();
  });

  it("adds and removes one project with Shift+Enter, keeping the popup open", () => {
    render(<ProjectFilter projects={[alpha, beta]} />);
    const { input } = open();
    fireEvent.keyDown(input, { key: "ArrowDown" });
    fireEvent.keyDown(input, { key: "Enter", shiftKey: true });
    expect(useUi.getState().projectFilter).toEqual(["p1"]);
    expect(screen.getByRole("listbox", { name: "Projects" })).toBeVisible();
    expect(option("Alpha")).toHaveAttribute("aria-selected", "true");

    fireEvent.keyDown(input, { key: "Enter", shiftKey: true });
    expect(useUi.getState().projectFilter).toEqual([]);
    expect(screen.getByRole("listbox", { name: "Projects" })).toBeVisible();
    expect(option("Alpha")).toHaveAttribute("aria-selected", "false");
  });

  it("does not duplicate Skills or Memory footer links in the project filter popup (UX-069)", () => {
    render(<ProjectFilter projects={[alpha, beta]} />);
    open();
    expect(screen.queryByRole("button", { name: "Skills" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Memory" })).toBeNull();
  });

  it("clears the filter from All projects", () => {
    useUi.setState({ projectFilter: ["p2"] });
    render(<ProjectFilter projects={[alpha, beta]} />);
    const { input } = open();
    expect(option("All projects")).toHaveAttribute("aria-selected", "false");
    expect(option("Beta")).toHaveAttribute("aria-selected", "true");
    fireEvent.keyDown(input, { key: "Enter" });
    expect(useUi.getState().projectFilter).toEqual([]);
    expect(screen.queryByRole("listbox", { name: "Projects" })).toBeNull();
  });

  it("opens project settings from a row, with the menu key, and leaves All projects alone", () => {
    render(<ProjectFilter projects={[alpha, beta]} />);
    const { input } = open();
    fireEvent.keyDown(input, { key: "F10", shiftKey: true });
    expect(window.location.hash).toBe("");
    expect(screen.getByRole("listbox", { name: "Projects" })).toBeVisible();

    fireEvent.keyDown(input, { key: "ArrowDown" });
    const context = new MouseEvent("contextmenu", { bubbles: true, cancelable: true });
    fireEvent(option("Alpha"), context);
    expect(context.defaultPrevented).toBe(true);
    expect(window.location.hash).toBe("#/settings/projects");
    expect(screen.queryByRole("listbox", { name: "Projects" })).toBeNull();
  });

  it("opens project settings from Shift+F10 and from the row's settings button", () => {
    useUi.setState({ projectFilter: ["p2"] });
    render(<ProjectFilter projects={[alpha, beta]} />);
    const first = open();
    fireEvent.keyDown(first.input, { key: "ArrowDown" });
    fireEvent.keyDown(first.input, { key: "F10", shiftKey: true });
    expect(window.location.hash).toBe("#/settings/projects");

    window.location.hash = "";
    const second = open();
    fireEvent.click(screen.getByTitle("Project settings for Alpha"));
    expect(window.location.hash).toBe("#/settings/projects");
    expect(useUi.getState().projectFilter).toEqual(["p2"]);
    expect(screen.queryByRole("listbox", { name: "Projects" })).toBeNull();
    expect(second.trigger).toHaveAttribute("aria-expanded", "false");
  });

  it("closes from its trigger too", () => {
    render(<ProjectFilter projects={[alpha, beta]} />);
    const { trigger } = open();
    fireEvent.click(trigger);
    expect(screen.queryByRole("listbox", { name: "Projects" })).toBeNull();
    expect(trigger).toHaveAttribute("aria-expanded", "false");
  });

  it("closes on Escape and returns focus to its trigger", () => {
    render(<ProjectFilter projects={[alpha, beta]} />);
    const { trigger, input } = open();
    fireEvent.keyDown(input, { key: "Escape" });
    expect(screen.queryByRole("listbox", { name: "Projects" })).toBeNull();
    expect(trigger).toHaveAttribute("aria-expanded", "false");
    expect(trigger).toHaveFocus();
  });

  it("draws only All projects when there are no projects, and says when a search matches none", () => {
    render(<ProjectFilter projects={[]} />);
    const { input } = open();
    expect(screen.getAllByRole("option")).toHaveLength(1);
    expect(option("All projects")).toHaveAttribute("aria-selected", "true");
    fireEvent.change(input, { target: { value: "alpha" } });
    expect(screen.getByText("No matching projects.")).toBeVisible();
  });

  it("follows its trigger when the window is resized or anything scrolls", () => {
    const projects = [{ id: "p1", name: "alpha", path: "/a" }] as unknown as Project[];
    render(<ProjectFilter projects={projects} />);
    const trigger = screen.getByRole("button", { name: /filter chats by project/i });
    let bottom = 100;
    trigger.getBoundingClientRect = () => rect(50, bottom);
    fireEvent.click(trigger);
    const popup = () => document.querySelector(".filter-popup") as HTMLElement;
    expect(popup().style.top).toBe("104px");
    bottom = 240;
    act(() => void window.dispatchEvent(new Event("resize")));
    expect(popup().style.top).toBe("244px");
    bottom = 340;
    act(() => void window.dispatchEvent(new Event("scroll")));
    expect(popup().style.top).toBe("344px");
  });

  it("wires roving tabIndex/tabKeys on CustomSnoozeDialog and restores focus on UpdatePill dismissal", () => {
    const { unmount } = render(<CustomSnoozeDialog threads={[]} onClose={() => undefined} />);
    const timeTab = screen.getByRole("tab", { name: "Date and time" });
    const durationTab = screen.getByRole("tab", { name: "Duration" });
    expect(timeTab).toHaveAttribute("tabindex", "0");
    expect(durationTab).toHaveAttribute("tabindex", "-1");
    timeTab.focus();
    fireEvent.keyDown(timeTab, { key: "ArrowRight" });
    expect(durationTab).toHaveFocus();
    expect(durationTab).toHaveAttribute("aria-selected", "true");
    unmount();

    const base = updateStatus(0);
    useWorkspace.setState({
      updates: { data: { ...base, engines: [], library: { ...base.library, behind: 0, incoming: [] }, app: { ...base.app, latest: null, can_apply: false } }, error: null, loading: false },
      updateRun: { running: false, steps: [{ target: "library", label: "Skills library", state: "failed", error: "boom" }], error: null },
    });
    render(<div><UpdatePill /><button type="button">Settings</button></div>);
    const dismiss = screen.getByRole("button", { name: "Dismiss update failure" });
    dismiss.focus();
    fireEvent.click(dismiss);
    expect(screen.getByRole("button", { name: "Settings" })).toHaveFocus();
    useWorkspace.setState({ updates: { data: null, error: null, loading: false }, updateRun: null });
  });
});
