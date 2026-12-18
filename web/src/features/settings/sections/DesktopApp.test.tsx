import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure, api } from "../../../api/client";
import { shellChanged } from "../../../api/shell";
import type { ShellStatus } from "../../../api/types";
import { useUi } from "../../../product/state/ui";
import { DesktopApp } from "./DesktopApp";

type Facts = ShellStatus["facts"];
const status = (attached: boolean, facts: Facts): ShellStatus =>
  ({ attached, windows: attached ? 1 : 0, facts, background: { paused: false, rule: null, profile: "balanced" } }) as ShellStatus;
const toasts = () => useUi.getState().toasts.map((toast) => toast.text);

beforeEach(() => {
  useUi.setState({ toasts: [] });
});
afterEach(() => vi.restoreAllMocks());

describe("DesktopApp", () => {
  it("shows nothing on a plain server", async () => {
    const read = vi.spyOn(api, "shell").mockResolvedValue(status(false, { cli: null, permissions: [] }));
    const { container } = render(<DesktopApp />);
    await waitFor(() => expect(read).toHaveBeenCalled());
    expect(container).toBeEmptyDOMElement();
  });

  it("s-x-general-desktop: offers to install a command line tool that is missing, and runs the action", async () => {
    vi.spyOn(api, "shell").mockResolvedValue(status(true, { cli: { path: "/usr/local/bin/orbyn", installed: false, folder: null, on_path: null }, permissions: [] }));
    const run = vi.spyOn(api, "shellAction").mockResolvedValue(undefined);
    render(<DesktopApp />);
    expect(await screen.findByText("Not installed. Installs orbyn into /usr/local/bin/orbyn.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Install" }));
    expect(run).toHaveBeenCalledWith("install_cli");
    expect(screen.queryByText(/macOS asks the first time a thread needs one/)).not.toBeInTheDocument();
  });

  it("does not show macOS guidance for unknown permissions", async () => {
    vi.spyOn(api, "shell").mockResolvedValue(status(true, {
      cli: { path: "orbyn.exe", installed: true, folder: null, on_path: null },
      permissions: [{ id: "camera", granted: false }],
    }));
    render(<DesktopApp />);
    expect(await screen.findByText(/Installed at/)).toBeInTheDocument();
    expect(screen.queryByText(/macOS asks the first time a thread needs one/)).not.toBeInTheDocument();
  });

  it("offers to remove an installed command line tool", async () => {
    vi.spyOn(api, "shell").mockResolvedValue(status(true, { cli: { path: "/opt/orbyn", installed: true, folder: null, on_path: null }, permissions: [] }));
    const run = vi.spyOn(api, "shellAction").mockResolvedValue(undefined);
    render(<DesktopApp />);
    await userEvent.click(await screen.findByRole("button", { name: "Remove" }));
    expect(screen.getByText("Installed at /opt/orbyn.")).toBeInTheDocument();
    expect(run).toHaveBeenCalledWith("remove_cli");
  });

  it("tells the person when the installed command's folder is not on their PATH", async () => {
    vi.spyOn(api, "shell").mockResolvedValue(
      status(true, { cli: { path: "/h/.local/bin/orbyn", installed: true, folder: "/h/.local/bin", on_path: false }, permissions: [] }),
    );
    render(<DesktopApp />);
    expect(await screen.findByText("Installed at /h/.local/bin/orbyn.")).toBeInTheDocument();
    expect(
      screen.getByText("/h/.local/bin isn't on PATH. Add it and open a new terminal."),
    ).toBeInTheDocument();
  });

  it("says nothing about PATH when the folder is on it", async () => {
    vi.spyOn(api, "shell").mockResolvedValue(
      status(true, { cli: { path: "/h/.local/bin/orbyn", installed: true, folder: "/h/.local/bin", on_path: true }, permissions: [] }),
    );
    render(<DesktopApp />);
    expect(await screen.findByText("Installed at /h/.local/bin/orbyn.")).toBeInTheDocument();
    expect(screen.queryByText(/isn't on your PATH/)).not.toBeInTheDocument();
  });

  it("says nothing about PATH when the shell did not report it", async () => {
    vi.spyOn(api, "shell").mockResolvedValue(
      status(true, { cli: { path: "/h/.local/bin/orbyn", installed: true, folder: null, on_path: null }, permissions: [] }),
    );
    render(<DesktopApp />);
    expect(await screen.findByText("Installed at /h/.local/bin/orbyn.")).toBeInTheDocument();
    expect(screen.queryByText(/isn't on your PATH/)).not.toBeInTheDocument();
  });

  it("says nothing about PATH for a command that is not installed", async () => {
    vi.spyOn(api, "shell").mockResolvedValue(
      status(true, { cli: { path: "/h/.local/bin/orbyn", installed: false, folder: "/h/.local/bin", on_path: false }, permissions: [] }),
    );
    render(<DesktopApp />);
    expect(await screen.findByText(/^Not installed/)).toBeInTheDocument();
    expect(screen.queryByText(/isn't on your PATH/)).not.toBeInTheDocument();
  });

  it("shows no command line row when the shell reports none", async () => {
    vi.spyOn(api, "shell").mockResolvedValue(status(true, { cli: null, permissions: [{ id: "accessibility", granted: true }] }));
    render(<DesktopApp />);
    expect(await screen.findByText("Granted")).toBeInTheDocument();
    expect(screen.queryByText(/macOS asks the first time a thread needs one/)).not.toBeInTheDocument();
    expect(screen.queryByText("Command line tool")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Install|Remove/ })).not.toBeInTheDocument();
  });

  it("s-x-general-desktop: opens System Settings for a permission that is not granted, and skips an unknown one", async () => {
    vi.spyOn(api, "shell").mockResolvedValue(
      status(true, {
        cli: null,
        permissions: [
          { id: "screen_recording", granted: false },
          { id: "accessibility", granted: true },
          { id: "camera", granted: false },
        ],
      }),
    );
    const run = vi.spyOn(api, "shellAction").mockResolvedValue(undefined);
    render(<DesktopApp />);
    expect(await screen.findByText("Needed to capture the screen for a thread.")).toBeInTheDocument();
    expect(screen.getByText("Not granted")).toBeInTheDocument();
    expect(screen.queryByText(/macOS asks the first time a thread needs one/)).not.toBeInTheDocument();
    expect(screen.getByText("Granted by macOS")).toBeInTheDocument();
    expect(screen.getAllByRole("button", { name: "Open System Settings" })).toHaveLength(1);
    expect(screen.queryByText("camera")).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Open System Settings" }));
    expect(run).toHaveBeenCalledWith("open_screen_recording_settings");
  });

  it("opens the accessibility pane for an ungranted accessibility permission", async () => {
    vi.spyOn(api, "shell").mockResolvedValue(status(true, { cli: null, permissions: [{ id: "accessibility", granted: false }] }));
    const run = vi.spyOn(api, "shellAction").mockResolvedValue(undefined);
    render(<DesktopApp />);
    expect(await screen.findByText("Not granted")).toBeInTheDocument();
    expect(screen.queryByText("Not granted.")).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Open System Settings" }));
    expect(run).toHaveBeenCalledWith("open_accessibility_settings");
  });

  it("tells the person when the shell refuses an action", async () => {
    vi.spyOn(api, "shell").mockResolvedValue(status(true, { cli: { path: "/opt/orbyn", installed: false, folder: null, on_path: null }, permissions: [] }));
    vi.spyOn(api, "shellAction").mockRejectedValue(new ApiFailure("denied", "Permission denied.", 403));
    render(<DesktopApp />);
    await userEvent.click(await screen.findByRole("button", { name: "Install" }));
    await waitFor(() => expect(toasts()).toEqual(["Permission denied."]));
  });

  it("reads the shell again, past any read in flight, when the shell says it changed", async () => {
    const read = vi
      .spyOn(api, "shell")
      .mockResolvedValueOnce(status(true, { cli: { path: "/opt/orbyn", installed: false, folder: null, on_path: null }, permissions: [] }))
      .mockResolvedValue(status(true, { cli: { path: "/opt/orbyn", installed: true, folder: null, on_path: null }, permissions: [] }));
    render(<DesktopApp />);
    expect(await screen.findByRole("button", { name: "Install" })).toBeInTheDocument();
    act(() => shellChanged());
    expect(await screen.findByRole("button", { name: "Remove" })).toBeInTheDocument();
    expect(read).toHaveBeenLastCalledWith(expect.anything(), true);
  });
});
