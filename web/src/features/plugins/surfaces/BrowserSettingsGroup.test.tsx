import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useUi } from "../../../product/state/ui";
import { installMockFetch } from "../../../test-support";
import { preferenceWrites, sentEdits } from "../../settings/rows/preferenceWrites.test-support";
import { BrowserPluginPage } from "./BuiltinPluginPages";
import { BrowserSettingsGroup } from "./BrowserSettingsGroup";

describe("Unified Browser settings in #/plugins/browser", () => {
  beforeEach(() => {
    installMockFetch();
    useUi.setState(useUi.getInitialState(), true);
    useUi.getState().setPrefs({ linkTarget: "system", autoFloatPreview: false });
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("renders all unified Browser settings in BrowserPluginPage and saves edits", async () => {
    vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel");
    const user = userEvent.setup();
    render(<BrowserPluginPage />);

    expect(await screen.findByRole("heading", { name: "Browser settings" })).toBeVisible();
    const appearance = await screen.findByRole("radiogroup", { name: "Preview appearance" });
    await user.click(within(appearance).getByRole("radio", { name: "Dark" }));
    await waitFor(() => expect(sentEdits()).toContainEqual({ preview_appearance: { op: "set", value: "dark" } }));

    const zoom = screen.getByRole("spinbutton", { name: "Preview zoom" });
    await user.clear(zoom);
    await user.type(zoom, "1.5");
    await user.tab();
    await waitFor(() => expect(sentEdits()).toContainEqual({ preview_zoom: { op: "set", value: 1.5 } }));

    const links = screen.getByRole("radiogroup", { name: "Open links in" });
    await user.click(within(links).getByRole("radio", { name: "Browser panel" }));
    expect(useUi.getState().linkTarget).toBe("in-app");

    await user.click(screen.getByRole("switch", { name: "Open links from other apps here" }));
    await waitFor(() => expect(preferenceWrites().some((write) => "open_web_links_in_app" in write.edits)).toBe(true));

    await user.click(screen.getByRole("switch", { name: "Float pages agents open" }));
    expect(useUi.getState().autoFloatPreview).toBe(true);

    await user.click(screen.getByRole("switch", { name: "Let agents use the browser" }));
    await waitFor(() => expect(preferenceWrites().some((write) => "enable_agent_browser_access" in write.edits)).toBe(true));

    expect(screen.getByRole("heading", { name: "Browser profiles" })).toBeVisible();
  });

  it("omits Open links from other apps here on a Windows client", async () => {
    vi.spyOn(navigator, "platform", "get").mockReturnValue("Win32");
    render(<BrowserSettingsGroup />);
    expect(await screen.findByRole("switch", { name: "Let agents use the browser" })).toBeVisible();
    expect(screen.queryByRole("switch", { name: "Open links from other apps here" })).toBeNull();
  });
});
