import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { installMockFetch } from "../../test-support";
import type { EngineStatus } from "../../api/types";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { WelcomeWizard } from "./WelcomeWizard";

const engine = (id: string, name: string, installed: boolean) =>
  ({
    id, name, tier: "managed", installed, auth: "logged_in", version: installed ? "1.0.0" : null,
    manual_hint: "", sign_in_command: `${id} login`, capabilities: { permission_modes: ["supervised"] },
  }) as unknown as EngineStatus;

const loaded = (data: EngineStatus[]) => useWorkspace.setState({ engines: { data, error: null, loading: false } });

/** The installs read answers with a vendor page for the engines named here; anything else has none. */
const PAGES: Record<string, { url: string; domain: string }> = {
  claude: { url: "https://code.claude.com/docs/en/setup", domain: "code.claude.com" },
};

beforeEach(() => {
  installMockFetch();
  const service = fetch;
  vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => {
    const match = /^\/api\/engines\/([^/]+)\/installs$/.exec(String(url));
    if (match) return new Response(JSON.stringify({ engine: match[1], outcomes: [], ...(PAGES[match[1] ?? ""] ? { vendor_page: PAGES[match[1] ?? ""] } : {}) }), { status: 200 });
    return service(url, init);
  }));
  useUi.getState().setPrefs({ welcomeDone: false });
  useUi.getState().setWelcomeStep(1);
});
afterEach(() => vi.unstubAllGlobals());

it("welcome-agents-none: none installed after the read says so, links the maker the service has a page for and shows no Not installed rows", async () => {
  loaded([engine("claude", "Claude Code", false), engine("codex", "Codex", false)]);
  render(<WelcomeWizard onClose={() => undefined} />);
  expect(screen.getByRole("heading", { name: "Connect an agent" })).toBeInTheDocument();
  expect(screen.getByText("Orbyn didn’t find an agent on this computer yet.")).toBeInTheDocument();
  expect(screen.getByRole("heading", { name: "Install one, then come back" })).toBeInTheDocument();
  expect(screen.getByText("Orbyn doesn’t install agents. Install Claude Code, Codex, or OpenCode from its vendor, then check again.")).toBeInTheDocument();
  const link = await screen.findByRole("link", { name: "Claude Code · code.claude.com" });
  expect(link).toHaveAttribute("href", "https://code.claude.com/docs/en/setup");
  expect(link).toHaveAttribute("target", "_blank");
  expect(link).toHaveAttribute("rel", "noopener noreferrer");
  // An engine the service keeps no page for is plain text: no link, no domain.
  const list = screen.getByRole("list", { name: "Where each maker explains the install" });
  expect(within(list).getByText("Codex")).toBeInTheDocument();
  expect(within(list).getAllByRole("link")).toHaveLength(1);
  expect(screen.queryByText("Example")).toBeNull();
  expect(screen.queryByText("Not installed")).toBeNull();
  expect(screen.queryByText("ACP registry")).toBeNull();
  expect(screen.queryByText("Looking for agents…")).toBeNull();
});

it("welcome-agents-none: an empty list after the read is the same state, and Continue stays enabled", () => {
  loaded([]);
  render(<WelcomeWizard onClose={() => undefined} />);
  expect(screen.getByRole("heading", { name: "Install one, then come back" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Continue" })).toBeEnabled();
  expect(screen.getAllByRole("button", { name: "Check again" })).toHaveLength(1);
});

it("welcome-agents-none: while the engines are loading only Looking for agents… shows", () => {
  useWorkspace.setState({ engines: { data: null, error: null, loading: true } });
  render(<WelcomeWizard onClose={() => undefined} />);
  expect(screen.getByText("Looking for agents…")).toBeInTheDocument();
  expect(screen.queryByRole("heading", { name: "Install one, then come back" })).toBeNull();
  expect(screen.queryByText("Orbyn didn’t find an agent on this computer yet.")).toBeNull();
});

it("welcome-agents-none: a failed read is not none found", () => {
  useWorkspace.setState({ engines: { data: null, error: { code: "x", message: "down" } as never, loading: false } });
  render(<WelcomeWizard onClose={() => undefined} />);
  expect(screen.getByText("Looking for agents…")).toBeInTheDocument();
  expect(screen.queryByRole("heading", { name: "Install one, then come back" })).toBeNull();
  expect(screen.getByRole("button", { name: "Check again" })).toBeInTheDocument();
});

it("welcome-agents-none: an installed agent keeps today's rows and the ACP registry row", () => {
  loaded([engine("claude", "Claude Code", true), engine("codex", "Codex", false)]);
  render(<WelcomeWizard onClose={() => undefined} />);
  expect(screen.getByRole("heading", { name: "Connect an agent" })).toBeInTheDocument();
  expect(screen.getByText("Not installed")).toBeInTheDocument();
  expect(screen.getByText("ACP registry")).toBeInTheDocument();
  expect(screen.queryByRole("heading", { name: "Install one, then come back" })).toBeNull();
});

it("welcome-agents-none: Check again reads the engines list once more and shows the agents when one appears", async () => {
  const user = userEvent.setup();
  loaded([engine("claude", "Claude Code", false)]);
  const refresh = vi.fn(async () => loaded([engine("claude", "Claude Code", true)]));
  useWorkspace.setState({ refreshEngines: refresh });
  render(<WelcomeWizard onClose={() => undefined} />);
  await user.click(screen.getByRole("button", { name: "Check again" }));
  expect(refresh).toHaveBeenCalledTimes(1);
  expect(await screen.findByRole("heading", { name: "Connect an agent" })).toBeInTheDocument();
  expect(screen.getByText("Claude Code")).toBeInTheDocument();
});

it("welcome-agents-none: Continue moves on to adding a project", async () => {
  const user = userEvent.setup();
  loaded([]);
  render(<WelcomeWizard onClose={() => undefined} />);
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByRole("heading", { name: "Add a project" })).toBeInTheDocument();
});

it("welcome-agents-none: a failed install-page read says so for that agent, and a refresh that failed after an empty read is not 'none found'", async () => {
  const service = fetch;
  vi.stubGlobal("fetch", vi.fn(async (url: string, init?: RequestInit) => {
    if (/^\/api\/engines\/codex\/installs$/.test(String(url))) return new Response(JSON.stringify({ code: "internal", message: "no" }), { status: 500 });
    return service(url, init);
  }));
  loaded([engine("claude", "Claude Code", false), engine("codex", "Codex", false)]);
  const view = render(<WelcomeWizard onClose={() => undefined} />);
  expect(await screen.findByText("Codex · couldn’t read its install page")).toBeInTheDocument();
  expect(await screen.findByRole("link", { name: "Claude Code · code.claude.com" })).toBeInTheDocument();
  // The earlier empty read is kept but the refresh failed: the none-found state steps aside.
  useWorkspace.setState({ engines: { data: [], error: { message: "down" } as never, loading: false } });
  view.rerender(<WelcomeWizard onClose={() => undefined} />);
  expect(screen.queryByRole("heading", { name: "Install one, then come back" })).toBeNull();
});
