import { StrictMode } from "react";
import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";
import { Dialog } from "./Dialog";

it("closes a footerless dialog by its Close button or a tap on the backdrop, and a dialog with a footer has no Close", async () => {
  const onClose = vi.fn();
  const { unmount } = render(<Dialog title="Sent files" onClose={onClose}>body</Dialog>);
  await userEvent.click(screen.getByRole("button", { name: "Close" }));
  expect(onClose).toHaveBeenCalledTimes(1);
  // The backdrop reports the dialog itself as the target; the content does not.
  fireEvent.click(screen.getByText("body"));
  expect(onClose).toHaveBeenCalledTimes(1);
  fireEvent.click(screen.getByRole("dialog"));
  expect(onClose).toHaveBeenCalledTimes(2);
  unmount();

  const kept = vi.fn();
  render(<Dialog title="Sure?" onClose={kept} footer={<button type="button">Cancel</button>}>body</Dialog>);
  expect(screen.queryByRole("button", { name: "Close" })).toBeNull();
  fireEvent.click(screen.getByRole("dialog"));
  expect(kept).not.toHaveBeenCalled();
});

it("a footerless dialog with a text field ignores a backdrop tap but still closes by Close and Escape", async () => {
  const onClose = vi.fn();
  render(<Dialog title="Switch branch" onClose={onClose}><input aria-label="Branch" /></Dialog>);
  fireEvent.click(screen.getByRole("dialog"));
  expect(onClose).not.toHaveBeenCalled();
  await userEvent.click(screen.getByRole("button", { name: "Close" }));
  expect(onClose).toHaveBeenCalledTimes(1);
  fireEvent(screen.getByRole("dialog"), new Event("cancel", { cancelable: true }));
  expect(onClose).toHaveBeenCalledTimes(2);
});

it("a footerless dialog with only a checkbox still closes on a backdrop tap", () => {
  const onClose = vi.fn();
  render(<Dialog title="Pick" onClose={onClose}><input type="checkbox" aria-label="Yes" /></Dialog>);
  fireEvent.click(screen.getByRole("dialog"));
  expect(onClose).toHaveBeenCalledTimes(1);
});

it("Escape (the dialog's cancel) closes footerless and footer dialogs alike, but not while a write is in flight", () => {
  const cancel = () => fireEvent(screen.getByRole("dialog"), new Event("cancel", { cancelable: true }));
  const onClose = vi.fn();
  const { rerender } = render(<Dialog title="Sent files" onClose={onClose}>body</Dialog>);
  cancel();
  rerender(<Dialog title="Sent files" onClose={onClose} footer={<button type="button">Cancel</button>}>body</Dialog>);
  cancel();
  expect(onClose).toHaveBeenCalledTimes(2);
  rerender(<Dialog title="Sent files" onClose={onClose} busy>body</Dialog>);
  cancel();
  expect(onClose).toHaveBeenCalledTimes(2);
});

it("passes dialog attributes through and lets aria-label name it", () => {
  render(
    <Dialog title="Details" aria-label="Connect example" aria-modal="true" data-connect-dialog onClose={() => undefined}>
      body
    </Dialog>,
  );
  const dialog = screen.getByRole("dialog", { name: "Connect example" });
  expect(dialog).toHaveAttribute("aria-modal", "true");
  expect(dialog).toHaveAttribute("data-connect-dialog");
});

it("does not fire a synthetic blur on the auto-focused first field under React StrictMode", () => {
  const onBlur = vi.fn();
  render(
    <StrictMode>
      <Dialog title="New scheduled task" onClose={() => undefined} footer={<button type="button">Cancel</button>}>
        <input aria-label="Name" onBlur={onBlur} />
      </Dialog>
    </StrictMode>,
  );
  expect(screen.getByRole("textbox", { name: "Name" })).toHaveFocus();
  expect(onBlur).not.toHaveBeenCalled();
});

it("restores focus to the opener on unmount and does not steal focus from a newly opened second dialog", async () => {
  const opener = document.createElement("button");
  opener.textContent = "Open modal";
  document.body.append(opener);
  try {
    opener.focus();
    const first = render(
      <Dialog title="First" onClose={() => undefined} footer={<button type="button">Cancel</button>}>
        <input aria-label="First field" />
      </Dialog>,
    );
    expect(screen.getByRole("textbox", { name: "First field" })).toHaveFocus();
    first.unmount();
    await Promise.resolve();
    expect(opener).toHaveFocus();

    const second = render(
      <Dialog title="Alpha" onClose={() => undefined} footer={<button type="button">Cancel</button>}>
        <input aria-label="Alpha field" />
      </Dialog>,
    );
    second.unmount();
    const third = render(
      <Dialog title="Beta" onClose={() => undefined} footer={<button type="button">Cancel</button>}>
        <input aria-label="Beta field" />
      </Dialog>,
    );
    await Promise.resolve();
    expect(screen.getByRole("textbox", { name: "Beta field" })).toHaveFocus();
    third.unmount();
  } finally {
    opener.remove();
  }
});

it("syncs --ui-scale from root zoom on open and resize even without applyTheme", () => {
  const root = document.documentElement;
  const prevZoom = root.style.getPropertyValue("zoom");
  const prevScale = root.style.getPropertyValue("--ui-scale");
  try {
    root.style.setProperty("zoom", "1.25");
    root.style.removeProperty("--ui-scale");
    const { unmount } = render(
      <Dialog title="Scaled" onClose={() => undefined} footer={<button type="button">Cancel</button>}>
        <input aria-label="Title" />
      </Dialog>,
    );
    expect(root.style.getPropertyValue("--ui-scale")).toBe("1.25");

    root.style.setProperty("zoom", "150%");
    fireEvent(window, new Event("resize"));
    expect(root.style.getPropertyValue("--ui-scale")).toBe("1.5");

    root.style.removeProperty("zoom");
    fireEvent(window, new Event("resize"));
    expect(root.style.getPropertyValue("--ui-scale")).toBe("1");
    unmount();
  } finally {
    if (prevZoom) root.style.setProperty("zoom", prevZoom);
    else root.style.removeProperty("zoom");
    if (prevScale) root.style.setProperty("--ui-scale", prevScale);
    else root.style.removeProperty("--ui-scale");
  }
});

it("wraps Tab and Shift+Tab between body controls and footer actions and restores opener focus on Escape", async () => {
  const opener = document.createElement("button");
  opener.textContent = "New issue";
  document.body.append(opener);
  const onClose = vi.fn();
  try {
    opener.focus();
    const user = userEvent.setup();
    const { rerender } = render(
      <Dialog
        title="New issue"
        onClose={onClose}
        footer={
          <>
            <button type="button">Cancel</button>
            <button type="button">Create issue</button>
          </>
        }
      >
        <input aria-label="Title" data-dialog-focus />
        <textarea aria-label="Description" />
      </Dialog>,
    );
    const title = screen.getByRole("textbox", { name: "Title" });
    const description = screen.getByRole("textbox", { name: "Description" });
    const cancel = screen.getByRole("button", { name: "Cancel" });
    const create = screen.getByRole("button", { name: "Create issue" });

    expect(title).toHaveFocus();
    await user.tab();
    expect(description).toHaveFocus();
    await user.tab();
    expect(cancel).toHaveFocus();
    await user.tab();
    expect(create).toHaveFocus();
    await user.tab();
    expect(title).toHaveFocus();
    await user.tab({ shift: true });
    expect(create).toHaveFocus();

    fireEvent(screen.getByRole("dialog"), new Event("cancel", { cancelable: true }));
    expect(onClose).toHaveBeenCalledTimes(1);
    rerender(<div />);
    await Promise.resolve();
    expect(opener).toHaveFocus();
  } finally {
    opener.remove();
  }
});
