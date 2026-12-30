import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { ApiFailure, api as client } from "../../../api/client";
import { pullsApi } from "../../../api/pulls";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { setReposApi } from "../../repos";
import { NewProjectDialog } from "./NewProjectDialog";
import { openNewProjectDialog as openNew } from "./tests/test-support";

let mock: MockApi;

beforeEach(() => {
  mock = installMockFetch();
  setReposApi(null);
});
afterEach(() => {
  setReposApi(null);
  vi.restoreAllMocks();
});

it("draws the Icon row and Create project, withholds the publish row, and still creates the project", async () => {
  // The shared mock answers GitHub signed in, so the publish row would be drawn if publishing were offered.
  expect((mock.handle("GET", "/api/forges").body as { id: string; signed_in: boolean }[])
    .find((forge) => forge.id === "github")?.signed_in).toBe(true);
  const forges = vi.spyOn(pullsApi, "forges");
  const onClose = vi.fn();
  const { user, dialog } = await openNew(onClose);
  // Wait until the signed-in answer has been applied, then check what the dialog draws.
  await waitFor(() => expect(forges).toHaveBeenCalled());
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();
  });
  expect(within(dialog).getByText("Icon")).toBeVisible();
  expect(within(dialog).getByText("Automatic")).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Create project" })).toBeVisible();
  expect(within(dialog).queryByRole("checkbox", { name: "Publish to GitHub as a private repository" })).toBeNull();
  expect(within(dialog).queryByText(/private repository/i)).toBeNull();
  await user.type(within(dialog).getByLabelText("Name"), "no-publish");
  await user.click(within(dialog).getByRole("button", { name: "Create project" }));
  await waitFor(() => expect(onClose).toHaveBeenCalled());
});

async function chooseRocket(user: ReturnType<typeof userEvent.setup>, dialog: HTMLElement) {
  await user.click(within(dialog).getByRole("button", { name: "Choose project icon" }));
  const picker = await screen.findByRole("dialog", { name: "Choose project icon" });
  await user.click(within(picker).getByRole("button", { name: "Emoji" }));
  await user.click(within(picker).getByRole("button", { name: "Rocket" }));
  await user.click(within(picker).getByRole("button", { name: "Save icon" }));
  await waitFor(() => expect(screen.queryByRole("dialog", { name: "Choose project icon" })).toBeNull());
}

/**
 * Reproduces Chromium's pre-removal blur right before React detaches a focused control:
 * `target.isConnected === true`, `document.activeElement === document.body`, `relatedTarget === null`.
 */
function installChromiumPreRemovalBlur(observed: Array<{ isConnected: boolean; activeElement: Element | null; relatedTarget: EventTarget | null }>) {
  const origRemoveChild = Node.prototype.removeChild;
  vi.spyOn(Node.prototype, "removeChild").mockImplementation(function <T extends Node>(this: Node, child: T): T {
    const active = document.activeElement;
    const childNode: Node = child;
    if (active instanceof HTMLElement && active.isConnected && (childNode === active || childNode.contains(active))) {
      const record = (event: FocusEvent) => {
        observed.push({
          isConnected: active.isConnected,
          activeElement: document.activeElement,
          relatedTarget: event.relatedTarget,
        });
      };
      active.addEventListener("blur", record, { once: true });
      const wasDisabled = "disabled" in active && Boolean((active as HTMLButtonElement).disabled);
      if (wasDisabled) (active as HTMLButtonElement).disabled = false;
      active.blur();
      if (wasDisabled) (active as HTMLButtonElement).disabled = true;
      active.removeEventListener("blur", record);
    }
    return origRemoveChild.call(this, child) as T;
  });
}

it("UX-689: moves focus to Done on icon failure under default flags, survives pre-removal blur, and closes via Done without repeated creation", async () => {
  const hasFocusSpy = vi.spyOn(document, "hasFocus").mockReturnValue(false);
  try {
    expect(document.hasFocus()).toBe(false);
    const preRemovalBlurs: Array<{ isConnected: boolean; activeElement: Element | null; relatedTarget: EventTarget | null }> = [];
    installChromiumPreRemovalBlur(preRemovalBlurs);
    const createSpy = vi.spyOn(client, "createProject");
    mock.fail("/api/settings/projects/icon", 1, 500, "icon_failed", "The icon could not be saved.");

    const onClose = vi.fn();
    const { user, dialog } = await openNew(onClose);
    await chooseRocket(user, dialog);
    await user.type(within(dialog).getByLabelText("Name"), "icon-fail-default");
    await user.click(within(dialog).getByRole("button", { name: "Create project" }));

    const alert = await within(dialog).findByRole("alert");
    expect(alert).toHaveTextContent("The project was created, but its icon could not be saved. The icon could not be saved.");
    const doneButton = within(dialog).getByRole("button", { name: "Done" });
    expect(doneButton).toHaveFocus();
    expect(preRemovalBlurs.some((entry) => entry.isConnected && entry.activeElement === document.body && entry.relatedTarget === null)).toBe(true);
    expect(createSpy).toHaveBeenCalledTimes(1);
    expect(onClose).not.toHaveBeenCalled();

    await user.keyboard("{Enter}");
    expect(onClose).toHaveBeenCalledTimes(1);
    expect(createSpy).toHaveBeenCalledTimes(1);
    expect(useWorkspace.getState().projects.data?.some((project) => project.name === "icon-fail-default")).toBe(true);
  } finally {
    hasFocusSpy.mockRestore();
  }
});

it("UX-689: closes cleanly on Escape after icon failure without repeating creation", async () => {
  const createSpy = vi.spyOn(client, "createProject");
  mock.fail("/api/settings/projects/icon", 1, 500, "icon_failed", "The icon could not be saved.");

  const onClose = vi.fn();
  const { user, dialog } = await openNew(onClose);
  await chooseRocket(user, dialog);
  await user.type(within(dialog).getByLabelText("Name"), "icon-fail-escape");
  await user.click(within(dialog).getByRole("button", { name: "Create project" }));

  expect(await within(dialog).findByRole("alert"))
    .toHaveTextContent("The project was created, but its icon could not be saved. The icon could not be saved.");
  expect(within(dialog).getByRole("button", { name: "Done" })).toHaveFocus();
  expect(onClose).not.toHaveBeenCalled();

  fireEvent(dialog, new Event("cancel", { cancelable: true }));
  expect(onClose).toHaveBeenCalledTimes(1);
  expect(createSpy).toHaveBeenCalledTimes(1);
});

async function renderStandalone(onDone = vi.fn()) {
  const user = userEvent.setup();
  const view = render(
    <>
      <button type="button">Outside control</button>
      <NewProjectDialog base={null} home={null} onCancel={() => {}} onAdd={() => {}} onFinish={() => {}} onDone={onDone} onPublish={() => {}} />
    </>,
  );
  const dialog = await screen.findByRole("dialog", { name: "New project" });
  return { user, dialog, outside: screen.getByRole("button", { name: "Outside control" }), onDone, unmount: view.unmount };
}

function submitForm(dialog: HTMLElement) {
  const form = dialog.querySelector("form");
  expect(form).not.toBeNull();
  fireEvent.submit(form!);
}

it("UX-689: does not steal focus from an external element focused while creation is in flight", async () => {
  let rejectIcon!: (error: Error) => void;
  vi.spyOn(client, "changeProjectIcon").mockImplementation(() => new Promise((_, reject) => { rejectIcon = reject; }));
  const { user, dialog, outside, onDone } = await renderStandalone();
  await chooseRocket(user, dialog);
  await user.type(within(dialog).getByLabelText("Name"), "moved-outside");
  await user.click(within(dialog).getByRole("button", { name: "Create project" }));

  await waitFor(() => expect(within(dialog).getByRole("button", { name: "Create project" })).toBeDisabled());
  outside.focus();
  expect(outside).toHaveFocus();

  await act(async () => { rejectIcon(new ApiFailure("icon_failed", "The icon could not be saved.", 500)); });
  expect(await within(dialog).findByRole("alert"))
    .toHaveTextContent("The project was created, but its icon could not be saved. The icon could not be saved.");
  expect(within(dialog).getByRole("button", { name: "Done" })).toBeVisible();
  expect(outside).toHaveFocus();
  expect(onDone).not.toHaveBeenCalled();
});

it("UX-689: preserves deliberate programmatic blur under jsdom hasFocus=false, while recovering focus after OS window blur", async () => {
  const hasFocusSpy = vi.spyOn(document, "hasFocus").mockReturnValue(false);
  try {
    expect(document.hasFocus()).toBe(false);
    mock.fail("/api/settings/projects/icon", 2, 500, "icon_failed", "The icon could not be saved.");
    const first = await renderStandalone();
    await chooseRocket(first.user, first.dialog);
    const firstInput = within(first.dialog).getByLabelText("Name");
    await first.user.type(firstInput, "deliberate-blur");
    firstInput.focus();
    firstInput.blur();
    expect(document.activeElement).toBe(document.body);

    submitForm(first.dialog);
    expect(await within(first.dialog).findByRole("alert")).toBeVisible();
    expect(within(first.dialog).getByRole("button", { name: "Done" })).not.toHaveFocus();
    expect(document.activeElement).toBe(document.body);
    first.unmount();

    let rejectSecondIcon!: (error: Error) => void;
    vi.spyOn(client, "changeProjectIcon").mockImplementation(() => new Promise((_, reject) => { rejectSecondIcon = reject; }));
    const second = await renderStandalone();
    await chooseRocket(second.user, second.dialog);
    await second.user.type(within(second.dialog).getByLabelText("Name"), "window-blur");
    await second.user.click(within(second.dialog).getByRole("button", { name: "Create project" }));

    await waitFor(() => expect(within(second.dialog).getByRole("button", { name: "Create project" })).toBeDisabled());
    window.dispatchEvent(new Event("blur"));
    await act(async () => { rejectSecondIcon(new ApiFailure("icon_failed", "The icon could not be saved.", 500)); });

    expect(await within(second.dialog).findByRole("alert")).toBeVisible();
    expect(within(second.dialog).getByRole("button", { name: "Done" })).toHaveFocus();
  } finally {
    hasFocusSpy.mockRestore();
  }
});

it("UX-689: ignores right-click, touch, and non-blurring outside pointerdown while dialog keeps focus", async () => {
  let rejectIcon!: (error: Error) => void;
  vi.spyOn(client, "changeProjectIcon").mockImplementation(() => new Promise((_, reject) => { rejectIcon = reject; }));
  const { user, dialog, outside } = await renderStandalone();
  await chooseRocket(user, dialog);
  const nameInput = within(dialog).getByLabelText<HTMLInputElement>("Name");
  await user.type(nameInput, "outside-pointerdown");
  expect(nameInput).toHaveFocus();

  act(() => {
    outside.dispatchEvent(Object.assign(new MouseEvent("pointerdown", { bubbles: true, cancelable: true, button: 2 }), { pointerType: "mouse" }));
    outside.dispatchEvent(Object.assign(new MouseEvent("pointerdown", { bubbles: true, cancelable: true, button: 0 }), { pointerType: "touch" }));
    outside.dispatchEvent(Object.assign(new MouseEvent("pointerdown", { bubbles: true, cancelable: true, button: 0 }), { pointerType: "mouse" }));
  });
  expect(nameInput).toHaveFocus();

  submitForm(dialog);
  await waitFor(() => expect(nameInput).toBeDisabled());
  // Simulate Chromium blurring a newly disabled focused control to body.
  const prevDisabled = nameInput.disabled;
  nameInput.disabled = false;
  nameInput.addEventListener("blur", (event) => event.stopImmediatePropagation(), { capture: true, once: true });
  nameInput.blur();
  nameInput.disabled = prevDisabled;
  nameInput.dispatchEvent(new FocusEvent("blur", { relatedTarget: null }));
  expect(document.activeElement).toBe(document.body);

  await act(async () => { rejectIcon(new ApiFailure("icon_failed", "The icon could not be saved.", 500)); });
  expect(await within(dialog).findByRole("alert")).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Done" })).toHaveFocus();
});

it("UX-689: moves focus to Done after WebKit-style click on Create project blurs Name input before click", async () => {
  mock.fail("/api/settings/projects/icon", 1, 500, "icon_failed", "The icon could not be saved.");
  const { user, dialog } = await openNew();
  await chooseRocket(user, dialog);
  const nameInput = within(dialog).getByLabelText("Name");
  await user.type(nameInput, "webkit-click");
  expect(nameInput).toHaveFocus();

  const createButton = within(dialog).getByRole("button", { name: "Create project" });
  act(() => {
    createButton.dispatchEvent(Object.assign(new MouseEvent("pointerdown", { bubbles: true, cancelable: true, button: 0 }), { pointerType: "mouse" }));
    nameInput.blur();
  });
  expect(document.activeElement).toBe(document.body);
  await act(async () => { await Promise.resolve(); });
  act(() => {
    createButton.dispatchEvent(Object.assign(new MouseEvent("pointerup", { bubbles: true, cancelable: true, button: 0 }), { pointerType: "mouse" }));
  });
  fireEvent.click(createButton);

  expect(await within(dialog).findByRole("alert")).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Done" })).toHaveFocus();
});

it("UX-689: preserves focus ownership across OS window blur, element blur with relatedTarget=null, and window focus", async () => {
  mock.fail("/api/settings/projects/icon", 1, 500, "icon_failed", "The icon could not be saved.");
  const { user, dialog } = await openNew();
  await chooseRocket(user, dialog);
  const nameInput = within(dialog).getByLabelText("Name");
  await user.type(nameInput, "window-blur-roundtrip");
  expect(nameInput).toHaveFocus();

  act(() => {
    window.dispatchEvent(new FocusEvent("blur"));
    nameInput.blur();
  });
  expect(document.activeElement).toBe(document.body);
  await act(async () => { await Promise.resolve(); });
  act(() => { window.dispatchEvent(new FocusEvent("focus")); });
  submitForm(dialog);

  expect(await within(dialog).findByRole("alert")).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Done" })).toHaveFocus();
});
