import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../../api/client";
import { api } from "../../api";
import { InstanceSecretsSection } from "./InstanceSecretsSection";

const keyField = () => screen.getByRole("textbox", { name: "Secret key name" }) as HTMLInputElement;
const valField = () => screen.getByLabelText("Secret value") as HTMLInputElement;
const btn = (name: string) => screen.getByRole("button", { name });
const rmBtn = (key: string) => btn(`Remove secret ${key}`);
const rmGroup = (key: string) => screen.getByRole("group", { name: `Confirm removing secret ${key}` });
const owGroup = (key: string) => screen.getByRole("group", { name: `Confirm replacing secret ${key}` });
const escEvent = () => new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true });

function setupSecrets(initialKeys: string[] = ["MOCK_SLOT"], instanceId = "audit-instance", autoRender = true) {
  vi.stubGlobal("fetch", vi.fn(async () => { throw new Error("No transport permitted"); }));
  const list = vi.spyOn(api, "instanceSecretKeys").mockResolvedValue({ available: true, keys: initialKeys });
  const remove = vi.spyOn(api, "removeInstanceSecret").mockImplementation(async (_id, key) => ({
    available: true,
    keys: initialKeys.filter((k) => k !== key),
  }));
  const save = vi.spyOn(api, "saveInstanceSecret").mockImplementation(async (_id, key) => ({
    available: true,
    keys: initialKeys.includes(key) ? initialKeys : [...initialKeys, key],
  }));
  const view = autoRender ? render(<InstanceSecretsSection instanceId={instanceId} isCreate={false} />) : null;
  return { list, remove, save, user: userEvent.setup(), view };
}

async function fillAndAdd(user: ReturnType<typeof userEvent.setup>, key: string, value: string) {
  await user.clear(keyField());
  await user.type(keyField(), key);
  await user.type(valField(), value);
  await user.click(btn("Add secret"));
}

describe("InstanceSecretsSection keychain error handling", () => {
  afterEach(() => { vi.restoreAllMocks(); vi.unstubAllGlobals(); });

  it("renders distinct keychain_access_denied vs keychain_blocked messages and never echoes the secret", async () => {
    vi.spyOn(api, "instanceSecretKeys").mockResolvedValue({ available: true, keys: [] });
    const saveSpy = vi.spyOn(api, "saveInstanceSecret");
    const user = userEvent.setup();
    const secret = "sk-ds-instance-ACL+secret/1234";

    render(<InstanceSecretsSection instanceId="deepseek-work" isCreate={false} />);
    await user.type(await screen.findByRole("textbox", { name: "Secret key name" }), "DEEPSEEK_API_KEY");
    const valueInput = valField();

    await user.type(valueInput, secret);
    saveSpy.mockRejectedValueOnce(new ApiFailure("keychain_access_denied", `macOS refused access near ${secret}`, 409));
    await user.click(btn("Add secret"));
    expect(await screen.findByRole("alert")).toHaveTextContent("macOS refused this build access to the saved keychain item. Re-enter and save the key, or allow Orbyn in Keychain Access.");
    expect(screen.getByRole("alert").textContent).not.toContain(secret);
    expect(valueInput.value).toBe("");

    await user.type(valueInput, secret);
    saveSpy.mockRejectedValueOnce(new ApiFailure("keychain_blocked", `locked near ${encodeURIComponent(secret)}`, 409));
    await user.click(btn("Add secret"));
    expect(await screen.findByRole("alert")).toHaveTextContent("The OS keychain is locked or refused access. Unlock it, then try again.");
    expect(screen.getByRole("alert").textContent).not.toContain(encodeURIComponent(secret));

    await user.type(valueInput, secret);
    saveSpy.mockRejectedValueOnce(new ApiFailure("keychain_failed", `Could not store ${btoa(secret)}`, 503));
    await user.click(btn("Add secret"));
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not store [removed]");
    expect(screen.getByRole("alert").textContent).not.toContain(btoa(secret));

    await user.type(valueInput, secret);
    saveSpy.mockRejectedValueOnce(new Error(`Unexpected failure for ${secret}`));
    await user.click(btn("Add secret"));
    expect(await screen.findByRole("alert")).toHaveTextContent("Something went wrong.");
    expect(screen.getByRole("alert").textContent).not.toContain(secret);
  });
});

describe("InstanceSecretsSection write-only safeguards", () => {
  afterEach(() => { vi.restoreAllMocks(); vi.unstubAllGlobals(); });

  it("requires confirmation before removing via Enter or click and restores focus on Escape or Cancel", async () => {
    const { remove, user } = setupSecrets(["MOCK_SLOT"]);
    const trigger = await screen.findByRole("button", { name: "Remove secret MOCK_SLOT" });
    trigger.focus();
    await user.keyboard("{Enter}");
    expect(remove).not.toHaveBeenCalled();

    const group = rmGroup("MOCK_SLOT");
    expect(group).toHaveTextContent("audit-instance");
    expect(within(group).getByRole("button", { name: "Cancel" })).toHaveFocus();

    await user.keyboard("{Escape}");
    expect(remove).not.toHaveBeenCalled();
    expect(screen.queryByRole("group", { name: "Confirm removing secret MOCK_SLOT" })).toBeNull();
    expect(rmBtn("MOCK_SLOT")).toHaveFocus();

    await user.click(rmBtn("MOCK_SLOT"));
    expect(remove).not.toHaveBeenCalled();
    expect(btn("Cancel")).toHaveFocus();
    await user.click(btn("Cancel"));
    expect(remove).not.toHaveBeenCalled();
    expect(rmBtn("MOCK_SLOT")).toHaveFocus();
  });

  it("removes only after confirmation, guards rapid double-click, and advances focus", async () => {
    const { remove, user } = setupSecrets(["FIRST_KEY", "SECOND_KEY"]);
    let resolveFirst!: (v: { available: boolean; keys: string[] }) => void;
    remove.mockImplementationOnce(() => new Promise((r) => { resolveFirst = r; })).mockResolvedValueOnce({ available: true, keys: [] });

    await user.click(await screen.findByRole("button", { name: "Remove secret FIRST_KEY" }));
    expect(remove).not.toHaveBeenCalled();
    fireEvent.click(btn("Remove secret"));
    fireEvent.click(btn("Remove secret"));
    expect(remove).toHaveBeenCalledTimes(1);
    expect(remove).toHaveBeenCalledWith("audit-instance", "FIRST_KEY");

    resolveFirst({ available: true, keys: ["SECOND_KEY"] });
    await waitFor(() => expect(screen.queryByRole("button", { name: "Remove secret FIRST_KEY" })).toBeNull());
    expect(rmBtn("SECOND_KEY")).toHaveFocus();

    await user.click(rmBtn("SECOND_KEY"));
    await user.click(btn("Remove secret"));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Remove secret SECOND_KEY" })).toBeNull());
    expect(keyField()).toHaveFocus();
  });

  it("restores focus to Cancel on remove failure and blocks Escape while busy", async () => {
    const { remove, user } = setupSecrets(["MOCK_SLOT"]);
    let rejectRemove!: (reason: unknown) => void;
    remove.mockImplementationOnce(() => new Promise((_, reject) => { rejectRemove = reject; }));

    await user.click(await screen.findByRole("button", { name: "Remove secret MOCK_SLOT" }));
    await user.click(btn("Remove secret"));
    expect(within(rmGroup("MOCK_SLOT")).getByRole("button", { name: "Remove secret" })).toBeDisabled();

    const esc = escEvent();
    document.dispatchEvent(esc);
    expect(esc.defaultPrevented).toBe(true);
    expect(rmGroup("MOCK_SLOT")).toBeVisible();

    rejectRemove(new ApiFailure("keychain_blocked", "locked", 409));
    expect(await screen.findByRole("alert")).toHaveTextContent("The OS keychain is locked or refused access. Unlock it, then try again.");
    expect(rmBtn("MOCK_SLOT")).toBeVisible();
    await waitFor(() => expect(btn("Cancel")).toHaveFocus());
    await user.click(btn("Cancel"));
    expect(rmBtn("MOCK_SLOT")).toHaveFocus();
  });

  it("guards Add secret overwrite, restores focus on Cancel/Escape, and allows new keys directly", async () => {
    const { save, user } = setupSecrets(["MOCK_SLOT"]);
    await screen.findByRole("button", { name: "Remove secret MOCK_SLOT" });
    await fillAndAdd(user, "MOCK_SLOT", "synthetic-placeholder");
    expect(save).not.toHaveBeenCalled();
    expect(owGroup("MOCK_SLOT")).toHaveTextContent("audit-instance");
    expect(within(owGroup("MOCK_SLOT")).getByRole("button", { name: "Cancel" })).toHaveFocus();

    await user.keyboard("{Escape}");
    expect(save).not.toHaveBeenCalled();
    expect(btn("Add secret")).toHaveFocus();

    await user.click(btn("Add secret"));
    await user.click(btn("Cancel"));
    expect(save).not.toHaveBeenCalled();
    expect(btn("Add secret")).toHaveFocus();

    await user.clear(keyField());
    await user.type(keyField(), "NEW_SLOT");
    await user.click(btn("Add secret"));
    expect(save).toHaveBeenCalledWith("audit-instance", "NEW_SLOT", "synthetic-placeholder");
    await waitFor(() => expect(keyField()).toHaveValue(""));
  });

  it("focuses keyInput on overwrite success and valueInput on scrubbed overwrite failure", async () => {
    const { save, user } = setupSecrets(["MOCK_SLOT"]);
    await screen.findByRole("button", { name: "Remove secret MOCK_SLOT" });
    await fillAndAdd(user, "MOCK_SLOT", "sk-replace-1");
    expect(save).not.toHaveBeenCalled();
    await user.click(btn("Replace secret"));
    expect(save).toHaveBeenCalledWith("audit-instance", "MOCK_SLOT", "sk-replace-1");
    await waitFor(() => expect(keyField()).toHaveValue(""));
    expect(keyField()).toHaveFocus();

    save.mockRejectedValueOnce(new ApiFailure("keychain_failed", "Write failed for sk-replace-fail-2", 503));
    await fillAndAdd(user, "MOCK_SLOT", "sk-replace-fail-2");
    await user.click(btn("Replace secret"));

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Write failed for [removed]");
    expect(alert.textContent).not.toContain("sk-replace-fail-2");
    expect(valField().value).toBe("");
    expect(valField()).toHaveFocus();
  });

  it("handles whitespace/case edge cases and dismisses stale overwrite confirm on key or value edits", async () => {
    const { save, user } = setupSecrets(["MOCK_SLOT", "legacy_lower"]);
    await screen.findByRole("button", { name: "Remove secret MOCK_SLOT" });
    await user.type(keyField(), "  MOCK_SLOT  ");
    await user.type(valField(), "synthetic-trimmed");
    expect(screen.getByText(/already has a saved secret/i)).toBeVisible();
    await user.click(btn("Add secret"));
    expect(save).not.toHaveBeenCalled();
    await user.click(btn("Replace secret"));
    expect(save).toHaveBeenCalledWith("audit-instance", "MOCK_SLOT", "synthetic-trimmed");
    await waitFor(() => expect(keyField()).toHaveValue(""));

    await fillAndAdd(user, "LEGACY_LOWER", "synthetic-case");
    expect(owGroup("LEGACY_LOWER")).toBeVisible();
    await user.type(valField(), "2");
    expect(screen.queryByRole("group", { name: /Confirm replacing/i })).toBeNull();

    await user.click(btn("Add secret"));
    expect(owGroup("LEGACY_LOWER")).toBeVisible();
    await user.clear(keyField());
    await user.type(keyField(), "mock_slot");
    expect(screen.queryByRole("group", { name: /Confirm replacing/i })).toBeNull();
    expect(keyField()).toHaveAttribute("aria-invalid", "true");
    expect(btn("Add secret")).toBeDisabled();
  });

  it("prevents Escape default and bubbling inside an outer open dialog", async () => {
    setupSecrets(["MOCK_SLOT"], "audit-instance", false);
    const outerCancel = vi.fn();
    const outerKeyDown = vi.fn();
    const user = userEvent.setup();
    render(
      <dialog open onCancel={outerCancel} onKeyDown={outerKeyDown}>
        <InstanceSecretsSection instanceId="audit-instance" isCreate={false} />
      </dialog>,
    );
    const trigger = await screen.findByRole("button", { name: "Remove secret MOCK_SLOT" });
    trigger.focus();
    await user.keyboard("{Enter}");
    expect(rmGroup("MOCK_SLOT")).toBeVisible();
    outerKeyDown.mockClear();
    outerCancel.mockClear();

    const esc = escEvent();
    document.dispatchEvent(esc);
    expect(esc.defaultPrevented).toBe(true);
    await waitFor(() => expect(screen.queryByRole("group", { name: "Confirm removing secret MOCK_SLOT" })).toBeNull());
    expect(trigger).toHaveFocus();
    expect(outerCancel).not.toHaveBeenCalled();
    expect(outerKeyDown).not.toHaveBeenCalled();
  });

  it("requires overwrite confirm when keys failed to load and resets state when instanceId changes", async () => {
    const { list, save, user } = setupSecrets(["A_KEY"], "instance-a", false);
    let resolveA!: (v: { available: boolean; keys: string[] }) => void;
    list
      .mockRejectedValueOnce(new ApiFailure("keychain_access_denied", "denied", 409))
      .mockImplementationOnce(() => new Promise((r) => { resolveA = r; }))
      .mockResolvedValueOnce({ available: true, keys: ["B_KEY"] });

    const view = render(<InstanceSecretsSection instanceId="instance-a" isCreate={false} />);
    expect(await screen.findByRole("alert")).toHaveTextContent("macOS refused");
    await fillAndAdd(user, "A_KEY", "val-a");
    expect(save).not.toHaveBeenCalled();
    expect(owGroup("A_KEY")).toHaveTextContent("could not be verified");

    view.rerender(<InstanceSecretsSection instanceId="instance-a2" isCreate={false} />);
    view.rerender(<InstanceSecretsSection instanceId="instance-b" isCreate={false} />);
    resolveA({ available: true, keys: ["STALE_KEY"] });
    expect(await screen.findByRole("button", { name: "Remove secret B_KEY" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Remove secret STALE_KEY" })).toBeNull();
    expect(screen.queryByRole("group", { name: /Confirm/i })).toBeNull();
    expect(keyField()).toHaveValue("");
    expect(valField()).toHaveValue("");
  });
});
