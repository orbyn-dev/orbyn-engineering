import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import { useConnection } from "../../../../product/state/connection";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { wireWrites } from "../../../../wire.test-support";
import { ProvidersSection } from "../Providers";

/** Chosen executable: GET/PUT/DELETE /api/engines/{id}/executable, validation, expected_current conflict and DeepSeek override. */
let mock: MockApi;
beforeEach(async () => {
  mock = installMockFetch();
  mock.reset("providers");
  useConnection.setState({ offline: false });
  await useWorkspace.getState().refreshEngines();
});
afterEach(() => {
  useConnection.setState({ offline: false });
});

const openProvider = async (user: ReturnType<typeof userEvent.setup>, name: string) => {
  const table = await screen.findByRole("table", { name: "Providers" });
  await user.click(within(table).getByRole("button", { name: `Open ${name}` }));
  await screen.findByRole("heading", { level: 2, name });
  await user.click(await screen.findByRole("tab", { name: "Advanced" }));
  return screen.findByRole("tabpanel");
};

describe("chosen executable", () => {
  it("provider-executable: Locate saves a chosen path with validation, reports the override, and Use default clears it", async () => {
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Antigravity");
    await waitFor(() => expect(screen.getAllByText("Sign in required").length).toBeGreaterThan(0));

    await user.click(screen.getAllByRole("button", { name: "Locate executable" })[0]!);
    const dialog = await screen.findByRole("dialog", { name: "Locate executable" });
    expect(within(dialog).getByText(/~\/\.local\/bin\/agy/)).toBeVisible();
    expect(within(dialog).getByText("No override")).toBeVisible();
    const input = within(dialog).getByRole("textbox", { name: "Executable path" });
    await user.clear(input);
    await user.type(input, "/Users/dev/bin/agy-custom");
    await user.click(within(dialog).getByRole("button", { name: "Save executable" }));
    expect(await within(dialog).findByText("Executable saved")).toBeVisible();
    expect(within(dialog).getByText("Executable found")).toBeVisible();
    const put = wireWrites().find((call) => call.method === "PUT" && call.path === "/api/engines/antigravity/executable");
    expect(put?.body).toEqual({ path: "/Users/dev/bin/agy-custom" });

    await user.click(within(dialog).getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.getByText("Using a chosen executable")).toBeVisible());
    expect(screen.getAllByText(/agy-custom/).length).toBeGreaterThan(0);
    // The provider and readiness now read the chosen path.
    await waitFor(() => expect(wireWrites().some((call) => call.path === "/api/engines/antigravity/executable")).toBe(true));

    await user.click(screen.getByRole("button", { name: "Change executable" }));
    const again = await screen.findByRole("dialog", { name: "Locate executable" });
    expect(within(again).getByText("Chosen override")).toBeVisible();
    await user.click(within(again).getByRole("button", { name: "Use default" }));
    await waitFor(() => expect(within(again).getByText("No override")).toBeVisible());
    expect(wireWrites().some((call) => call.method === "DELETE" && call.path === "/api/engines/antigravity/executable")).toBe(true);
    await user.click(within(again).getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByText("Using a chosen executable")).toBeNull());
  });

  it("provider-executable-missing: a broken override is named in Runtime and replaced with expected_current", async () => {
    mock.reset("providers-executable-missing");
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Codex");
    expect(await screen.findByText("Chosen executable isn’t usable")).toBeVisible();
    expect(screen.getAllByText(/old-codex/).length).toBeGreaterThan(0);
    expect(screen.getAllByText(/No executable exists at \/Users\/dev\/bin\/old-codex\./).length).toBeGreaterThan(0);
    await waitFor(() => expect(screen.getAllByText("Not ready").length).toBeGreaterThan(0));

    await user.click(screen.getAllByRole("button", { name: "Locate executable" })[0]!);
    const dialog = await screen.findByRole("dialog", { name: "Locate executable" });
    expect(within(dialog).getByText("Missing")).toBeVisible();
    const input = within(dialog).getByRole("textbox", { name: "Executable path" });
    expect(input).toHaveValue("/Users/dev/bin/old-codex");
    await user.clear(input);
    await user.type(input, "/opt/homebrew/bin/codex");
    await user.click(within(dialog).getByRole("button", { name: "Save executable" }));
    expect(await within(dialog).findByText("Executable saved")).toBeVisible();
    const put = wireWrites().find((call) => call.method === "PUT" && call.path === "/api/engines/codex/executable");
    expect(put?.body).toEqual({ path: "/opt/homebrew/bin/codex", expected_current: "/Users/dev/bin/old-codex" });
    await user.click(within(dialog).getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.getByText("Using a chosen executable")).toBeVisible());
    await waitFor(() => expect(screen.getAllByText("Ready").length).toBeGreaterThan(0));
  });

  it("provider-executable: a 409 executable_conflict is shown, reloads the view and a second save succeeds", async () => {
    mock.reset("providers-executable-conflict");
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "Antigravity");
    await user.click((await screen.findAllByRole("button", { name: "Locate executable" }))[0]!);
    const dialog = await screen.findByRole("dialog", { name: "Locate executable" });
    const input = within(dialog).getByRole("textbox", { name: "Executable path" });
    await user.clear(input);
    await user.type(input, "/Users/dev/bin/agy-custom");
    await user.click(within(dialog).getByRole("button", { name: "Save executable" }));
    expect(await within(dialog).findByText(/Another window changed the chosen executable/)).toBeVisible();
    expect(within(dialog).queryByText("Executable saved")).toBeNull();
    await user.click(within(dialog).getByRole("button", { name: "Save executable" }));
    expect(await within(dialog).findByText("Executable saved")).toBeVisible();
    expect(wireWrites().filter((call) => call.method === "PUT" && call.path === "/api/engines/antigravity/executable")).toHaveLength(2);
  });

  it("provider-executable: DeepSeek uses the standard external executable override and notice", async () => {
    const saved = mock.handle("PUT", "/api/engines/deepseek/executable", { path: "/usr/local/bin/dsh" });
    expect(saved.status).toBe(200);
    expect((saved.body as { runtime?: { source?: string } }).runtime?.source).toBe("external");
    expect((saved.body as { override_path?: string }).override_path).toBe("/usr/local/bin/dsh");
    expect((saved.body as { validation?: string }).validation).toBe("ok");
    await useWorkspace.getState().refreshEngines();
    const user = userEvent.setup();
    render(<ProvidersSection />);
    await openProvider(user, "DeepSeek Harness");
    await waitFor(() => expect(screen.getAllByText("Ready").length).toBeGreaterThan(0));
    expect(await screen.findByText("Using a chosen executable")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Locate executable" })).toBeNull();
    expect(screen.queryByText("Chosen executable isn’t usable")).toBeNull();
    await user.click(screen.getByRole("button", { name: "Change executable" }));
    const dialog = await screen.findByRole("dialog", { name: "Locate executable" });
    expect(within(dialog).getByText(/External executable/)).toBeVisible();
  });
});
