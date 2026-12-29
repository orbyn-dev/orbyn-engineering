import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../../api/client";
import { api } from "../../api";
import { InstanceSecretsSection } from "./InstanceSecretsSection";

describe("InstanceSecretsSection keychain error handling", () => {
  afterEach(() => { vi.restoreAllMocks(); });

  it("renders distinct keychain_access_denied vs keychain_blocked messages and never echoes the secret", async () => {
    vi.spyOn(api, "instanceSecretKeys").mockResolvedValue({ available: true, keys: [] });
    const saveSpy = vi.spyOn(api, "saveInstanceSecret");
    const user = userEvent.setup();
    const secret = "sk-ds-instance-ACL+secret/1234";

    render(<InstanceSecretsSection instanceId="deepseek-work" isCreate={false} />);
    await user.type(await screen.findByRole("textbox", { name: "Secret key name" }), "DEEPSEEK_API_KEY");
    const valueInput = screen.getByLabelText("Secret value") as HTMLInputElement;

    await user.type(valueInput, secret);
    saveSpy.mockRejectedValueOnce(new ApiFailure("keychain_access_denied", `macOS refused access near ${secret}`, 409));
    await user.click(screen.getByRole("button", { name: "Add secret" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("macOS refused this build access to the saved keychain item. Re-enter and save the key, or allow Orbyn in Keychain Access.");
    expect(screen.getByRole("alert").textContent).not.toContain(secret);
    expect(valueInput.value).toBe("");

    await user.type(valueInput, secret);
    saveSpy.mockRejectedValueOnce(new ApiFailure("keychain_blocked", `locked near ${encodeURIComponent(secret)}`, 409));
    await user.click(screen.getByRole("button", { name: "Add secret" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("The OS keychain is locked or refused access. Unlock it, then try again.");
    expect(screen.getByRole("alert").textContent).not.toContain(encodeURIComponent(secret));

    await user.type(valueInput, secret);
    saveSpy.mockRejectedValueOnce(new ApiFailure("keychain_failed", `Could not store ${btoa(secret)}`, 503));
    await user.click(screen.getByRole("button", { name: "Add secret" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not store [removed]");
    expect(screen.getByRole("alert").textContent).not.toContain(btoa(secret));

    await user.type(valueInput, secret);
    saveSpy.mockRejectedValueOnce(new Error(`Unexpected failure for ${secret}`));
    await user.click(screen.getByRole("button", { name: "Add secret" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Something went wrong.");
    expect(screen.getByRole("alert").textContent).not.toContain(secret);
  });
});
