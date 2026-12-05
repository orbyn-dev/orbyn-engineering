import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import type { EngineStatus } from "../../api/types";
import { installMockFetch } from "../../test-support";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { WelcomePage } from "./WelcomePage";

const engine = (patch: Partial<EngineStatus>) =>
  ({ id: "claude", name: "Claude Code", tier: "managed", installed: true, auth: "logged_in", version: "2.1.318", sign_in_command: "claude login", ...patch }) as EngineStatus;

beforeEach(() => {
  installMockFetch();
  useUi.setState({ toasts: [], palette: null });
  window.location.hash = "";
  // No project and no thread: the first run, before there is anything to set up.
  useWorkspace.setState({
    engines: { data: [engine({})], loading: false, error: null },
    projects: { data: [], loading: false, error: null },
    threads: {},
    managed: { data: null, loading: false, error: null },
  } as never);
});

describe("the Welcome page's app data notice", () => {
  it("offers the notice before a project or a thread exists", () => {
    render(<WelcomePage />);
    expect(screen.getByRole("button", { name: "Read the app data notice" })).toBeVisible();
    expect(screen.queryByText(/APPROVED AS AN APP DATA-HANDLING NOTICE/)).toBeNull();
  });

  it("names the notice in its visible text, so the name matches what is on screen", () => {
    render(<WelcomePage />);
    const read = screen.getByRole("button", { name: "Read the app data notice" });
    // The label prop carries the visible text, so the words a screen reader announces and the words drawn on
    // the button are the same; the accessible name itself is unchanged.
    expect(read).toHaveAccessibleName(read.textContent ?? "");
  });

  it("opens the document on the welcome screen, so it reads without leaving setup", async () => {
    const user = userEvent.setup();
    render(<WelcomePage />);
    const read = screen.getByRole("button", { name: "Read the app data notice" });
    expect(read).toHaveAttribute("aria-expanded", "false");
    await user.click(read);
    expect(screen.getByRole("button", { name: "Hide the app data notice" })).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByText(/APPROVED AS AN APP DATA-HANDLING NOTICE/)).toBeVisible();
    expect(screen.getByText(/WHAT THE APP REQUESTS WITHOUT ASKING/)).toBeVisible();
  });

  it("opens from the keyboard", async () => {
    const user = userEvent.setup();
    render(<WelcomePage />);
    screen.getByRole("button", { name: "Read the app data notice" }).focus();
    await user.keyboard("{Enter}");
    expect(screen.getByText(/OPEN TELEMETRY EXPORT \(OPTIONAL\)/)).toBeVisible();
  });
});
