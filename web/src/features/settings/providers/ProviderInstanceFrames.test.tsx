import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type { EngineStatus } from "../../../api/types";
import { installMockFetch } from "../../../test-support";
import { InstanceEditor } from "./ProviderInstances";

/** The provider instance dialog as the Engineer designs draw it (frames s-x-instance-editor, s-x-instance-editor-args, s-x-instance-editor-error). */
beforeEach(() => {
  installMockFetch();
});

const engine = (patch: Partial<EngineStatus>): EngineStatus => ({
  id: "claude", name: "Claude Code", tier: "native", installed: true, path: "/opt/homebrew/bin/claude", version: "2.1.318", auth: "logged_in",
  latest: null, support: "tested", update_command: null, sign_in_command: null, updating: false, problem: null, capabilities: {}, ...patch,
} as unknown as EngineStatus);
const engines = [engine({}), engine({ id: "goose", name: "Goose", tier: "acp", version: "1.4.0", path: "/opt/homebrew/bin/goose" })];
const store = (instances: { id: string; driver: string; name?: string; program?: string; args?: string[] }[]) =>
  ({ raw: instances, instances, disabled: false, error: null, conflict: false, save: vi.fn(async () => null), reload: vi.fn() }) as never;

it("s-x-instance-editor: a Claude instance edits its name, colour, binary path and auto-compact window, with Cancel and Save", async () => {
  const user = userEvent.setup();
  const instance = { id: "personal", driver: "claude", name: "Personal", program: "/opt/homebrew/bin/claude", enabled: true };
  render(<InstanceEditor store={store([instance])} engines={engines} instance={instance} onClose={() => undefined} />);
  const dialog = screen.getByRole("dialog", { name: "Edit Claude Code · Personal" });
  expect(within(dialog).getByRole("textbox", { name: "Display name" })).toHaveValue("Personal");
  expect(within(dialog).getByRole("group", { name: "Colour" })).toBeVisible();
  const path = within(dialog).getByRole("textbox", { name: "Binary path" });
  expect(path).toHaveValue("/opt/homebrew/bin/claude");
  await user.click(path);
  await user.tab();
  expect(await within(dialog).findByText("Found. Version 2.1.318.")).toBeVisible();
  expect(within(dialog).getByRole("textbox", { name: "Auto-compact window" })).toHaveAttribute("placeholder", "Default");
  expect(within(dialog).getByText("100,000 to 1,000,000 tokens. Empty uses Claude’s default.")).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Cancel" })).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Save" })).toBeVisible();
});

it("s-x-instance-editor-args: an instance that runs as a command also has Arguments, added after the command every time", () => {
  const instance = { id: "goose", driver: "goose", name: "Goose", program: "/opt/homebrew/bin/goose", args: ["acp"], enabled: true };
  render(<InstanceEditor store={store([instance])} engines={engines} instance={instance} onClose={() => undefined} />);
  const dialog = screen.getByRole("dialog", { name: "Edit Goose · Goose" });
  expect(within(dialog).getByRole("textbox", { name: "Display name" })).toHaveValue("Goose");
  expect(within(dialog).getByRole("group", { name: "Colour" })).toBeVisible();
  // The design labels the path field Binary path; the app calls it Executable for an ACP agent.
  expect(within(dialog).getByRole("textbox", { name: "Executable" })).toHaveValue("/opt/homebrew/bin/goose");
  expect(within(dialog).getByRole("textbox", { name: "Arguments" })).toHaveValue("acp");
  expect(within(dialog).getByText("Added after the command every time.")).toBeVisible();
  expect(within(dialog).queryByRole("textbox", { name: "Auto-compact window" })).toBeNull();
  expect(within(dialog).getByRole("button", { name: "Cancel" })).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Save" })).toBeVisible();
});

it("s-x-instance-editor-error: a binary path with no file says so under the field and keeps Save off", async () => {
  const user = userEvent.setup();
  const instance = { id: "personal", driver: "claude", name: "Personal", program: "/opt/homebrew/bin/claude", enabled: true };
  render(<InstanceEditor store={store([instance])} engines={engines} instance={instance} onClose={() => undefined} />);
  const dialog = screen.getByRole("dialog", { name: "Edit Claude Code · Personal" });
  const path = within(dialog).getByRole("textbox", { name: "Binary path" });
  await user.clear(path);
  await user.type(path, "/opt/homebrew/bin/claud");
  await user.tab();
  expect(await within(dialog).findByText("No file at this path.")).toBeVisible();
  expect(path).toBeInvalid();
  expect(within(dialog).getByRole("button", { name: "Save" })).toBeDisabled();
  expect(within(dialog).getByText("100,000 to 1,000,000 tokens. Empty uses Claude’s default.")).toBeVisible();
});
