import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createLibraryMock, libraryFixtures } from "../../../mock/library";
import { ApplyEnvSetDialog } from "./ApplyEnvSetDialog";
import { ItemForm } from "./ItemForm";
import { EnvSetPage } from "./Pages";
import { ValueForm } from "./ValueForm";
import { setLibraryApi } from "./api";
import type { EnvSet } from "./contract";

afterEach(() => { setLibraryApi(null); vi.restoreAllMocks(); });
const SET = "01je0000000000000000000001";
const SECRET = "hunter2-Zq9!";

const field = () => screen.getByLabelText(/Value for API_TOKEN/) as HTMLInputElement;
const mount = (done = vi.fn(), cancel = vi.fn(), planned = vi.fn()) => { render(<ValueForm setId={SET} keyName="API_TOKEN" replacing={false} onDone={done} onPlanned={planned} onCancel={cancel} />); return { done, cancel, planned }; };

it("is a password field that opts out of password managers, autofill and spellcheck, and has no name", () => {
  mount();
  const input = field();
  expect(input.type).toBe("password");
  expect(input).toHaveAttribute("autocomplete", "new-password");
  expect(input).toHaveAttribute("data-1p-ignore", "true");
  expect(input).toHaveAttribute("data-lpignore", "true");
  expect(input).toHaveAttribute("data-bwignore", "true");
  expect(input).toHaveAttribute("data-form-type", "other");
  expect(input).toHaveAttribute("spellcheck", "false");
  expect(input.hasAttribute("name")).toBe(false);
  expect(input.maxLength).toBe(8192);
});

it("is uncontrolled: the typed text is in the DOM only, never as a value attribute, and Save needs text", async () => {
  mount();
  const user = userEvent.setup();
  expect(screen.getByRole("button", { name: "Save value" })).toBeDisabled();
  await user.type(field(), SECRET);
  expect(field().value).toBe(SECRET);
  expect(field().getAttribute("value")).toBeNull();
  expect(screen.getByRole("button", { name: "Save value" })).toBeEnabled();
  expect(document.body.innerHTML).not.toContain(SECRET);
});

it("clears the field before the request leaves, sends the value once in the body, and echoes nothing", async () => {
  const mock = createLibraryMock({ delayMs: 30 });
  setLibraryApi(mock);
  const { done } = mount();
  const user = userEvent.setup();
  await user.type(field(), SECRET);
  await user.click(screen.getByRole("button", { name: "Save value" }));
  expect(field().value).toBe("");
  await waitFor(() => expect(done).toHaveBeenCalledTimes(1));
  expect(mock.writes).toEqual([`key:${SET}:API_TOKEN`]);
  expect(mock.vault.get(`${SET}/API_TOKEN`)).toBe(SECRET);
  expect(mock.lastKeyBody()).toBe(JSON.stringify({ value: SECRET }));
  expect(document.body.innerHTML).not.toContain(SECRET);
  expect(mock.writes.join()).not.toContain(SECRET);
});

it("does one write for a double click and a repeated Enter", async () => {
  const mock = createLibraryMock({ delayMs: 40 });
  setLibraryApi(mock);
  mount();
  const user = userEvent.setup();
  await user.type(field(), SECRET);
  const save = screen.getByRole("button", { name: "Save value" });
  fireEvent.click(save);
  fireEvent.click(save);
  fireEvent.submit(field().closest("form")!);
  await waitFor(() => expect(mock.writes).toHaveLength(1));
  // Real wait: asserts that nothing more happens after a pause; there is no event to wait for.
  await new Promise((resolve) => setTimeout(resolve, 80));
  expect(mock.writes).toHaveLength(1);
});

it("never writes the value to storage, the URL or the console", async () => {
  const mock = createLibraryMock();
  setLibraryApi(mock);
  const logs = [vi.spyOn(console, "log"), vi.spyOn(console, "warn"), vi.spyOn(console, "error"), vi.spyOn(console, "info")];
  const setItem = vi.spyOn(Storage.prototype, "setItem");
  const before = location.href;
  const { done } = mount();
  const user = userEvent.setup();
  await user.type(field(), SECRET);
  await user.click(screen.getByRole("button", { name: "Save value" }));
  await waitFor(() => expect(done).toHaveBeenCalled());
  expect(setItem).not.toHaveBeenCalled();
  expect(location.href).toBe(before);
  for (const log of logs) expect(JSON.stringify(log.mock.calls)).not.toContain(SECRET);
});

it("shows its own words for known refusals (keychain_blocked and keychain_access_denied), and clears the field so nothing stays on screen", async () => {
  for (const [code, expected] of [
    ["keychain_blocked", "The keychain is locked or the prompt was cancelled."],
    ["keychain_access_denied", "macOS refused this build access to the saved value. Allow Orbyn in Keychain Access, then save the value again."],
  ] as const) {
    const mock = createLibraryMock();
    setLibraryApi(mock);
    mock.failNext(code, `The prompt for ${SECRET} was cancelled`);
    const done = vi.fn();
    const { unmount } = render(<ValueForm setId={SET} keyName="API_TOKEN" replacing={false} onDone={done} onPlanned={vi.fn()} onCancel={vi.fn()} />);
    const user = userEvent.setup();
    await user.type(field(), SECRET);
    await user.click(screen.getByRole("button", { name: "Save value" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(expected);
    expect(document.body.innerHTML).not.toContain(SECRET);
    expect(field().value).toBe("");
    expect(done).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "Save value" })).toBeDisabled();
    unmount();
  }
});

it("scrubs the exact and the encoded forms of the value from a service message it does not know", async () => {
  const mock = createLibraryMock();
  setLibraryApi(mock);
  const value = "pa ss/word+1";
  mock.failNext("weird_code", `bad ${value} and ${encodeURIComponent(value)} and ${btoa(value)} and ${JSON.stringify(value).slice(1, -1)}`);
  mount();
  const user = userEvent.setup();
  await user.type(field(), value);
  await user.click(screen.getByRole("button", { name: "Save value" }));
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("Couldn’t save the value.");
  for (const form of [value, encodeURIComponent(value), btoa(value)]) expect(alert.textContent).not.toContain(form);
  expect(alert.textContent).toContain("[hidden]");
});

it("shows a generic line for a failure that is not from the service", async () => {
  const mock = createLibraryMock();
  mock.setKey = async () => { throw new Error(`boom ${SECRET}`); };
  setLibraryApi(mock);
  mount();
  const user = userEvent.setup();
  await user.type(field(), SECRET);
  await user.click(screen.getByRole("button", { name: "Save value" }));
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("Something went wrong.");
  expect(alert.textContent).not.toContain(SECRET);
});

it("Cancel closes without a write", async () => {
  const mock = createLibraryMock();
  setLibraryApi(mock);
  const { cancel } = mount();
  await userEvent.setup().click(screen.getByRole("button", { name: "Cancel" }));
  expect(cancel).toHaveBeenCalled();
  expect(mock.writes).toEqual([]);
});

it("focuses the input on mount and closes on Escape without a write", async () => {
  const mock = createLibraryMock();
  setLibraryApi(mock);
  const { cancel } = mount();
  expect(document.activeElement).toBe(field());
  await userEvent.setup().keyboard("{Escape}");
  expect(cancel).toHaveBeenCalledTimes(1);
  expect(mock.writes).toEqual([]);
});

it("answers keychain_unavailable as the Planned state with the service's message, not as an error, and shows no value", async () => {
  const mock = createLibraryMock();
  setLibraryApi(mock);
  mock.failNext("keychain_unavailable", `There is no usable keychain on this computer yet, so values cannot be saved. ${SECRET}`);
  const { done, planned } = mount();
  const user = userEvent.setup();
  await user.type(field(), SECRET);
  await user.click(screen.getByRole("button", { name: "Save value" }));
  await waitFor(() => expect(planned).toHaveBeenCalledTimes(1));
  expect(planned.mock.calls[0]![0]).toContain("There is no usable keychain on this computer yet");
  expect(planned.mock.calls[0]![0]).not.toContain(SECRET);
  expect(done).not.toHaveBeenCalled();
  expect(screen.queryByRole("alert")).toBeNull();
  expect(field().value).toBe("");
});

function mountEnvSetPage(envSet: EnvSet = libraryFixtures().envSets[0]!) {
  const onChanged = vi.fn();
  const onEdit = vi.fn();
  const onDelete = vi.fn();
  const onCopy = vi.fn();
  const user = userEvent.setup();
  const rendered = render(
    <div>
      <input aria-label="Outside search" />
      <EnvSetPage
        set={envSet}
        repo={false}
        threadId="t1"
        hasThread
        onChanged={onChanged}
        onEdit={onEdit}
        onDelete={onDelete}
        onCopy={onCopy}
        busyCopy={false}
      />
    </div>,
  );
  return { user, envSet, onChanged, onEdit, onDelete, onCopy, ...rendered };
}

describe("EnvSetPage inline value editor focus", () => {
  it("moves focus immediately to the value input on Add value and restores focus to Add value on Cancel", async () => {
    const { user } = mountEnvSetPage();
    const addButton = screen.getByRole("button", { name: "Add value for API_TOKEN" });
    addButton.focus();
    await user.keyboard("{Enter}");

    const input = screen.getByLabelText("Value for API_TOKEN");
    expect(document.activeElement).toBe(input);
    expect(document.activeElement).not.toBe(document.body);
    expect(screen.getByRole("button", { name: "Remove value for API_BASE" })).toBeDisabled();

    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByLabelText("Value for API_TOKEN")).toBeNull();
    expect(document.activeElement).toBe(addButton);
  });

  it("moves focus immediately to the value input on Replace value, keeps Remove value out of the focus path, and restores focus on Cancel", async () => {
    const { user } = mountEnvSetPage();
    const replaceButton = screen.getByRole("button", { name: "Replace value for API_BASE" });
    const removeButton = screen.getByRole("button", { name: "Remove value for API_BASE" });

    replaceButton.focus();
    await user.keyboard("{Enter}");

    const input = screen.getByLabelText("New value for API_BASE");
    expect(document.activeElement).toBe(input);
    expect(document.activeElement).not.toBe(document.body);
    expect(removeButton).toBeDisabled();

    // Tabbing from the value input reaches Cancel, never Remove value.
    await user.tab();
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Cancel" }));
    expect(document.activeElement).not.toBe(removeButton);

    // Shift+Tab returns to the input without landing on Remove value.
    await user.tab({ shift: true });
    expect(document.activeElement).toBe(input);
    expect(document.activeElement).not.toBe(removeButton);

    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByLabelText("New value for API_BASE")).toBeNull();
    expect(document.activeElement).toBe(replaceButton);
  });

  it("closes on Escape and restores focus to the matching opener button", async () => {
    const mock = createLibraryMock();
    setLibraryApi(mock);
    const { user } = mountEnvSetPage();

    const addButton = screen.getByRole("button", { name: "Add value for API_TOKEN" });
    await user.click(addButton);
    expect(document.activeElement).toBe(screen.getByLabelText("Value for API_TOKEN"));

    await user.keyboard("{Escape}");
    expect(screen.queryByLabelText("Value for API_TOKEN")).toBeNull();
    expect(document.activeElement).toBe(addButton);

    const replaceButton = screen.getByRole("button", { name: "Replace value for API_BASE" });
    await user.click(replaceButton);
    expect(document.activeElement).toBe(screen.getByLabelText("New value for API_BASE"));

    await user.keyboard("{Escape}");
    expect(screen.queryByLabelText("New value for API_BASE")).toBeNull();
    expect(document.activeElement).toBe(replaceButton);
    expect(mock.writes).toEqual([]);
  });

  it("allows immediate typing on open and restores focus to the opener button after saving", async () => {
    const mock = createLibraryMock();
    setLibraryApi(mock);
    const { user, onChanged } = mountEnvSetPage();

    const addButton = screen.getByRole("button", { name: "Add value for API_TOKEN" });
    await user.click(addButton);
    expect(document.activeElement).toBe(screen.getByLabelText("Value for API_TOKEN"));

    await user.keyboard("secret-value-123{Enter}");
    await waitFor(() => expect(onChanged).toHaveBeenCalledTimes(1));
    expect(screen.queryByLabelText("Value for API_TOKEN")).toBeNull();
    expect(document.activeElement).toBe(addButton);
    expect(document.activeElement).not.toBe(document.body);
  });

  it("does not steal focus when the user clicks another control during an in-flight async save", async () => {
    const mock = createLibraryMock();
    let resolveSave!: (value: { name: string; present: boolean }) => void;
    mock.setKey = () => new Promise((resolve) => { resolveSave = resolve; });
    setLibraryApi(mock);
    const { user, onChanged } = mountEnvSetPage();

    await user.click(screen.getByRole("button", { name: "Add value for API_TOKEN" }));
    await user.keyboard("secret-value-123{Enter}");

    const outsideSearch = screen.getByLabelText("Outside search");
    await user.click(outsideSearch);
    expect(document.activeElement).toBe(outsideSearch);

    resolveSave({ name: "API_TOKEN", present: true });
    await waitFor(() => expect(onChanged).toHaveBeenCalledTimes(1));
    expect(screen.queryByLabelText("Value for API_TOKEN")).toBeNull();
    expect(document.activeElement).toBe(outsideSearch);
  });

  it("restores focus cleanly on onPlanned when focus stayed in the editor", async () => {
    const mock = createLibraryMock();
    mock.failNext("keychain_unavailable", "There is no usable keychain on this computer yet.");
    setLibraryApi(mock);
    const { user, onChanged } = mountEnvSetPage();

    const addButton = screen.getByRole("button", { name: "Add value for API_TOKEN" });
    await user.click(addButton);
    await user.keyboard("secret-value-123{Enter}");

    await waitFor(() => expect(onChanged).toHaveBeenCalledTimes(1));
    expect(screen.queryByLabelText("Value for API_TOKEN")).toBeNull();
    expect(document.activeElement).toBe(addButton);
    expect(document.activeElement).not.toBe(document.body);
  });

  it("falls back to the next opener or heading when the edited key is removed before close", async () => {
    const envSet = libraryFixtures().envSets[0]!;
    const { user, rerender, onChanged, onEdit, onDelete, onCopy } = mountEnvSetPage(envSet);

    await user.click(screen.getByRole("button", { name: "Add value for API_TOKEN" }));
    expect(document.activeElement).toBe(screen.getByLabelText("Value for API_TOKEN"));

    // Remove API_TOKEN while its editor is open; API_BASE remains.
    const withoutToken: EnvSet = { ...envSet, keys: [envSet.keys[0]!] };
    rerender(
      <div>
        <input aria-label="Outside search" />
        <EnvSetPage
          set={withoutToken}
          repo={false}
          threadId="t1"
          hasThread
          onChanged={onChanged}
          onEdit={onEdit}
          onDelete={onDelete}
          onCopy={onCopy}
          busyCopy={false}
        />
      </div>,
    );

    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(document.activeElement).toBe(screen.getByRole("button", { name: "Replace value for API_BASE" }));
    expect(document.activeElement).not.toBe(document.body);

    // Now open Replace value for API_BASE, remove all keys, and cancel -> falls back to heading.
    await user.click(screen.getByRole("button", { name: "Replace value for API_BASE" }));
    const withoutAnyKeys: EnvSet = { ...envSet, keys: [] };
    rerender(
      <div>
        <input aria-label="Outside search" />
        <EnvSetPage
          set={withoutAnyKeys}
          repo={false}
          threadId="t1"
          hasThread
          onChanged={onChanged}
          onEdit={onEdit}
          onDelete={onDelete}
          onCopy={onCopy}
          busyCopy={false}
        />
      </div>,
    );

    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(document.activeElement).toBe(screen.getByRole("heading", { name: "work-laptop" }));
    expect(document.activeElement).not.toBe(document.body);
  });

  it("distinguishes keychain_access_denied from keychain_blocked when removing a saved value", async () => {
    const mock = createLibraryMock();
    setLibraryApi(mock);
    const { user } = mountEnvSetPage();

    mock.failNext("keychain_blocked");
    await user.click(screen.getByRole("button", { name: "Remove value for API_BASE" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("The keychain is locked or the prompt was cancelled. Unlock it, then try again.");

    mock.failNext("keychain_access_denied");
    await user.click(screen.getByRole("button", { name: "Remove value for API_BASE" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("macOS refused this build access to the saved value. Allow Orbyn in Keychain Access, then try again.");
  });

  it("distinguishes keychain_access_denied from keychain_blocked in ApplyEnvSetDialog without leaking secrets", async () => {
    const mock = createLibraryMock();
    mock.vault.set("01je0000000000000000000001/API_BASE", SECRET);
    setLibraryApi(mock);
    const user = userEvent.setup();
    render(<ApplyEnvSetDialog set={libraryFixtures().envSets[0]!} threadId="t1" onClose={vi.fn()} />);

    mock.failNext("keychain_access_denied", `denied ${SECRET}`);
    await user.click(screen.getByRole("button", { name: "Apply" }));
    const denied = await screen.findByRole("alert");
    expect(denied).toHaveTextContent("macOS refused this build access to the saved value. Replace the value or allow Orbyn in Keychain Access, then try again.");
    expect(denied.textContent).not.toContain(SECRET);

    mock.failNext("keychain_blocked", `blocked ${SECRET}`);
    await user.click(screen.getByRole("button", { name: "Apply" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("The keychain is locked or the prompt was cancelled. Unlock it, then try again.");
  });
});

describe("ItemForm parameter row labels and remove focus", () => {
  it("qualifies Required switches per parameter and restores focus when removing parameters", async () => {
    const user = userEvent.setup();
    const summary = (await createLibraryMock().summary())!;
    render(
      <ItemForm
        kind="workflow"
        item={null}
        library={{ summary, ...libraryFixtures() }}
        onSaved={vi.fn()}
        onReload={vi.fn()}
        onClose={vi.fn()}
      />,
    );

    const addParam = screen.getByRole("button", { name: "Add parameter" });
    await user.click(addParam);
    await user.click(addParam);

    expect(screen.getByRole("switch", { name: "Required for parameter 1" })).toBeInTheDocument();
    expect(screen.getByRole("switch", { name: "Required for parameter 2" })).toBeInTheDocument();

    const remove1 = screen.getByRole("button", { name: "Remove parameter 1" });
    remove1.focus();
    await user.click(remove1);

    const remainingRemove = screen.getByRole("button", { name: "Remove parameter 1" });
    expect(document.activeElement).toBe(remainingRemove);

    await user.click(remainingRemove);
    expect(document.activeElement).toBe(addParam);
  });
});
