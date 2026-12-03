import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, expect, it } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { useUi } from "../../../product/state/ui";
import { Toasts } from "../../../product/ui/Toasts";
import { installMockFetch } from "../../../test-support";
import { auditA11y } from "../../crew/shared/a11yAudit.test-support";
import { KeybindingsSection } from "./Keybindings";

/** The structural audit over Remove shortcut: the open row menu, then the page with its Not set row and the Undo toast. */
let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
  useUi.setState({ toasts: [] });
});

it("passes the audit with the row menu open, and with the Not set row and the Undo toast", async () => {
  mock.setKeybindings({
    path: "keys.json", issues: [], conflicts: [],
    rules: [
      { key: "mod+b", command: "sidebar.toggle", when: null, remove: false, custom: false, default_keys: ["mod+b"] },
      { key: "mod+j", command: "terminal.toggle", when: null, remove: false, custom: false, default_keys: ["mod+j"] },
    ],
  });
  const { container } = render(<><KeybindingsSection /><Toasts /></>);
  fireEvent.click(await screen.findByRole("button", { name: "More for Toggle sidebar" }));
  const menu = await screen.findByRole("menu", { name: "Keybinding actions" });
  expect(auditA11y(document.body)).toEqual([]);
  fireEvent.click(within(menu).getByRole("menuitem", { name: "Remove shortcut" }));
  expect(await screen.findByRole("button", { name: "Undo" })).toBeVisible();
  await waitFor(() => expect(screen.getByText("Not set")).toBeVisible());
  expect(auditA11y(container)).toEqual([]);
  expect(auditA11y(document.body)).toEqual([]);
});
