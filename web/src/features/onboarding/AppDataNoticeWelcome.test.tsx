import { render, screen } from "@testing-library/react";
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

describe("the Welcome page stays focused on projects and agents", () => {
  it("omits the app data notice disclosure (which lives in Settings > About)", () => {
    render(<WelcomePage />);
    expect(screen.queryByRole("button", { name: "Read the app data notice" })).toBeNull();
    expect(screen.queryByText(/APPROVED AS AN APP DATA-HANDLING NOTICE/)).toBeNull();
  });
});
