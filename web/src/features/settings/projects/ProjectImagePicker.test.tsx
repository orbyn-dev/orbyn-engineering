import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState, type ComponentProps } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../api/client";
import { api } from "../api";
import type { ProjectImageSearchResult } from "../../../generated/ProjectImageSearchResult";
import { ProjectImagePicker } from "./ProjectImagePicker";

const input = {
  scope: { selection: { kind: "checkout" as const, group_key: "g1", project_id: "p1" } },
  membership_version: "v1",
  project_id: "p1",
  project_path: "/one",
};
const result = (entries: ProjectImageSearchResult["entries"]): ProjectImageSearchResult => ({
  project_id: "p1", project_path: "/one", membership_version: "v1", entries, truncated: false,
});
const entries = [
  { path: "src/mark.svg", name: "mark.svg" },
  { path: "assets/logo.png", name: "logo.png" },
];
const picker = (props: Partial<ComponentProps<typeof ProjectImagePicker>> = {}) => (
  <ProjectImagePicker input={input} projectName="One" onClose={() => {}} onSelect={() => {}} {...props} />
);

beforeEach(() => { vi.restoreAllMocks(); });
afterEach(() => { vi.restoreAllMocks(); vi.unstubAllGlobals(); });

it("searches when it opens and shows the project's image files", async () => {
  const search = vi.spyOn(api, "searchProjectImages").mockResolvedValue(result(entries));
  render(picker());
  const dialog = await screen.findByRole("dialog", { name: "Choose project icon" });
  const option = await within(dialog).findByRole("option", { name: /mark\.svg/ });
  expect(option).toBeVisible();
  expect(within(dialog).getByRole("group", { name: "One" })).toBeVisible();
  expect(within(dialog).getByText("assets/logo.png")).toBeVisible();
  expect(search).toHaveBeenCalledWith({ scope: input.scope, membership_version: "v1", query: "" }, expect.any(AbortSignal));
  expect(within(dialog).getByRole("combobox", { name: "Search image files" })).toHaveFocus();
  expect(within(dialog).getByRole("listbox", { name: "Project image files" })).toHaveAttribute("aria-busy", "false");
});

it("shows the search lifecycle and the empty states", async () => {
  let resolve!: (value: ProjectImageSearchResult) => void;
  const search = vi.spyOn(api, "searchProjectImages").mockImplementation(() => new Promise((done) => { resolve = done; }));
  render(picker());
  expect(screen.getByText("Indexing project files…")).toBeVisible();
  resolve(result([]));
  expect(await screen.findByText("No image files found.")).toBeVisible();
  const user = userEvent.setup();
  await user.type(screen.getByRole("combobox", { name: "Search image files" }), "logo");
  expect(search).toHaveBeenLastCalledWith(expect.objectContaining({ query: "logo" }), expect.any(AbortSignal));
  expect(screen.getByText("Searching project files…")).toBeVisible();
  resolve(result([]));
  expect(await screen.findByText("No matching image files.")).toBeVisible();
});

it("keeps an error or a reply for another project out of the list", async () => {
  const search = vi.spyOn(api, "searchProjectImages").mockRejectedValueOnce(new ApiFailure("search_failed", "The project files changed.", 500));
  const first = render(picker());
  expect(await screen.findByRole("alert")).toHaveTextContent("The project files changed.");
  first.unmount();

  search.mockResolvedValueOnce({ ...result(entries), project_path: "/elsewhere" });
  render(picker());
  expect(await screen.findByRole("alert")).toHaveTextContent("This project is no longer available.");
  expect(screen.queryByRole("option")).toBeNull();
});

it("ignores a late reply for a query the person has moved past and aborts it", async () => {
  const signals: AbortSignal[] = [];
  const replies: ((value: ProjectImageSearchResult) => void)[] = [];
  vi.spyOn(api, "searchProjectImages").mockImplementation((_query, signal) => {
    if (signal) signals.push(signal);
    return new Promise((done) => replies.push(done));
  });
  render(picker());
  const user = userEvent.setup();
  await user.type(screen.getByRole("combobox", { name: "Search image files" }), "l");
  expect(signals).toHaveLength(2);
  expect(signals[0]?.aborted).toBe(true);
  replies[0]!(result(entries));
  await waitFor(() => expect(screen.getByText("Searching project files…")).toBeVisible());
  replies[1]!(result([entries[1]!]));
  expect(await screen.findByRole("option", { name: /logo\.png/ })).toBeVisible();
  expect(screen.queryByRole("option", { name: /mark\.svg/ })).toBeNull();
});

it("walks the files with the arrow keys and selects one once with Enter", async () => {
  vi.spyOn(api, "searchProjectImages").mockResolvedValue(result(entries));
  const onSelect = vi.fn();
  render(picker({ onSelect }));
  const list = await screen.findByRole("listbox", { name: "Project image files" });
  const options = within(list).getAllByRole("option");
  expect(options[0]).toHaveAttribute("aria-selected", "true");
  const search = screen.getByRole("combobox", { name: "Search image files" });
  await userEvent.setup().keyboard("{ArrowDown}");
  expect(options[1]).toHaveAttribute("aria-selected", "true");
  expect(search).toHaveAttribute("aria-activedescendant", options[1]?.id);
  await userEvent.keyboard("{Enter}");
  expect(onSelect).toHaveBeenCalledWith("assets/logo.png");
  await userEvent.keyboard("{Enter}");
  expect(onSelect).toHaveBeenCalledTimes(1);
});

it("selects a file under the pointer and keeps the active row in step", async () => {
  vi.spyOn(api, "searchProjectImages").mockResolvedValue(result(entries));
  const onSelect = vi.fn();
  render(picker({ onSelect }));
  const options = await screen.findAllByRole("option");
  const user = userEvent.setup();
  await user.hover(options[1]!);
  expect(options[1]).toHaveAttribute("aria-selected", "true");
  await user.click(options[0]!);
  expect(onSelect).toHaveBeenCalledWith("src/mark.svg");
});

it("closes through Escape and the backdrop, but not a press inside it", async () => {
  vi.spyOn(api, "searchProjectImages").mockResolvedValue(result([]));
  const onClose = vi.fn();
  const rendered = render(picker({ onClose }));
  const dialog = await screen.findByRole("dialog", { name: "Choose project icon" });
  vi.spyOn(dialog, "getBoundingClientRect").mockReturnValue({ left: 10, top: 10, right: 100, bottom: 100 } as DOMRect);
  fireEvent.pointerDown(within(dialog).getByRole("listbox", { name: "Project image files" }), { clientX: 50, clientY: 50 });
  expect(onClose).not.toHaveBeenCalled();
  fireEvent.pointerDown(dialog, { clientX: 50, clientY: 50 });
  expect(onClose).not.toHaveBeenCalled();
  fireEvent.pointerDown(dialog, { clientX: 5, clientY: 5 });
  expect(onClose).toHaveBeenCalledTimes(1);
  fireEvent(dialog, new Event("cancel", { cancelable: true }));
  expect(onClose).toHaveBeenCalledTimes(2);
  expect(rendered.container.querySelector("dialog")).toBeInTheDocument();
});

it("returns focus to its opener, or to the page title when the opener is gone", async () => {
  vi.spyOn(api, "searchProjectImages").mockResolvedValue(result([]));
  function Opened() {
    const [open, setOpen] = useState(false);
    return <>
      <button type="button" onClick={() => setOpen(true)}>Open files</button>
      {open ? <ProjectImagePicker input={input} projectName="One" onClose={() => setOpen(false)} onSelect={() => {}} /> : null}
    </>;
  }
  const user = userEvent.setup();
  const first = render(<Opened />);
  const opener = screen.getByRole("button", { name: "Open files" });
  // jsdom has no layout: give the opener a visible offsetParent so it is the return target.
  Object.defineProperty(opener, "offsetParent", { configurable: true, get: () => document.body });
  await user.click(opener);
  fireEvent(await screen.findByRole("dialog", { name: "Choose project icon" }), new Event("cancel", { cancelable: true }));
  expect(screen.getByRole("button", { name: "Open files" })).toHaveFocus();
  first.unmount();

  function Page() {
    const [open, setOpen] = useState(true);
    return <>
      {open ? <ProjectImagePicker input={input} projectName="One" onClose={() => setOpen(false)} onSelect={() => {}} /> : null}
      <h1 data-page-title tabIndex={-1}>Page title</h1>
    </>;
  }
  render(<Page />);
  fireEvent(await screen.findByRole("dialog", { name: "Choose project icon" }), new Event("cancel", { cancelable: true }));
  expect(screen.getByRole("heading", { name: "Page title" })).toHaveFocus();
});

it("is inert and closed once Presence starts the exit", async () => {
  vi.spyOn(api, "searchProjectImages").mockResolvedValue(result([]));
  const rendered = render(picker());
  const dialog = await screen.findByRole("dialog", { name: "Choose project icon" }) as HTMLDialogElement;
  expect(dialog.open).toBe(true);
  rendered.rerender(picker({ closing: true }));
  expect(dialog.open).toBe(false);
  expect(dialog).toHaveAttribute("aria-hidden", "true");
});

it("loads a candidate preview only when it enters view and drops it on error", async () => {
  class Observer {
    static callback: IntersectionObserverCallback;
    observe = vi.fn();
    disconnect = vi.fn();
    constructor(callback: IntersectionObserverCallback) { Observer.callback = callback; }
  }
  vi.stubGlobal("IntersectionObserver", Observer);
  vi.spyOn(api, "searchProjectImages").mockResolvedValue(result([entries[0]!]));
  const rendered = render(picker());
  await screen.findByRole("option", { name: /mark\.svg/ });
  expect(rendered.container.querySelector("img")).toBeNull();
  act(() => Observer.callback([{ isIntersecting: true } as IntersectionObserverEntry], {} as IntersectionObserver));
  const image = rendered.container.querySelector("img");
  expect(image).not.toBeNull();
  expect(image?.getAttribute("src")).toContain("/api/projects/p1/images/raw?path=src%2Fmark.svg");
  fireEvent.load(image!);
  expect(image).toHaveStyle({ visibility: "visible" });
  fireEvent.error(image!);
  expect(rendered.container.querySelector("img")).toBeNull();
});
