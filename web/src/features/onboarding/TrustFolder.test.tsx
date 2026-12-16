import { ApiFailure } from "../../api/client";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { Project } from "../../generated/Project";
import { useConnection } from "../../product/state/connection";
import { useWorkspace } from "../../product/state/workspace";
import { TrustFolder } from "./TrustFolder";

// Trusting is a `Person` route, so only a page that holds the person key may ask. The key comes from the desktop shell's
// bridge, or from the dev preview's fixed key (api/personKey.ts); this decides which of those pages the test draws.
let canTrust = true;
vi.mock("../../api/personKey", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../api/personKey")>()),
  canSendPersonKey: () => canTrust,
}));

const folder: Project = {
  id: "p-new",
  name: "vendor-sdk-with-a-rather-long-repository-name-for-layout",
  path: "/Users/dev/code/clients/acme/vendor-sdk-with-a-rather-long-repository-name-for-layout",
  trusted: false,
  is_git: false,
  created_at: "2026-10-31T09:00:00Z",
  managed: false,
  scratch: false,
};

beforeEach(() => {
  canTrust = true;
  useWorkspace.setState({ projects: { data: [folder], error: null, loading: false } });
});
afterEach(() => {
  vi.unstubAllGlobals();
  window.location.hash = "";
});

it("offers Trust folder where the page can send the person key, and trusts the one folder", async () => {
  const sent: string[] = [];
  vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
    sent.push(`${init?.method ?? "GET"} ${String(url).replace(/^.*\/api/, "/api")}`);
    return new Response(JSON.stringify({ ...folder, trusted: true }), { status: 200, headers: { "content-type": "application/json" } });
  });
  render(<TrustFolder projectId={folder.id} threadId={null} />);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Trust folder" }));
  await waitFor(() => expect(sent).toEqual(["POST /api/projects/p-new/trust"]));
});

it("in a browser tab says the desktop app is needed, offers no Trust folder, keeps the way out, and sends nothing", async () => {
  canTrust = false;
  const sent: string[] = [];
  vi.stubGlobal("fetch", async (url: string, init?: RequestInit) => {
    sent.push(`${init?.method ?? "GET"} ${String(url)}`);
    return new Response("{}", { status: 200, headers: { "content-type": "application/json" } });
  });
  render(<TrustFolder projectId={folder.id} threadId={null} />);

  // The path is still the person's to read, and the folder stays untrusted.
  expect(await screen.findByText("Path")).toBeVisible();
  expect(screen.getByText("~/code/clients/acme/vendor-sdk-with-a-rather-long-repository-name-for-layout")).toBeVisible();
  // No control that the service would refuse with `403 desktop_required`.
  expect(screen.queryByRole("button", { name: "Trust folder" })).toBeNull();
  // What it says instead, before the person can click anything.
  expect(screen.getByText("Trusting a folder needs the Orbyn desktop app.")).toBeVisible();
  // The way out works here, so the page is not a dead end.
  expect(screen.getByRole("link", { name: "Don’t trust" })).toBeVisible();
  expect(sent).toEqual([]);
});

it("trust: the page asks Trust orbyn-engine?, warns what agents may do, shows the Path and offers Don’t trust and Trust folder", () => {
  useWorkspace.setState({
    projects: { data: [{ ...folder, id: "trust-frame", name: "orbyn-engine", path: "/Users/dev/Documents/Github/orbyn-engine" }], error: null, loading: false },
  });
  render(<TrustFolder projectId="trust-frame" threadId={null} />);
  const card = screen.getByRole("group", { name: "Trust orbyn-engine?" });
  expect(within(card).getByRole("heading", { name: "Trust orbyn-engine?" })).toBeVisible();
  expect(within(card).getByText("Agents can run and edit here. Trust folders you know.")).toBeVisible();
  expect(within(card).getByText("Path")).toBeVisible();
  expect(within(card).getByText("~/Documents/Github/orbyn-engine")).toBeVisible();
  expect(within(card).getByRole("link", { name: "Don’t trust" })).toBeVisible();
  expect(within(card).getByRole("button", { name: "Trust folder" })).toBeEnabled();
});

it("retries a failed project read and offers a way back for a removed folder", async () => {
  const user = userEvent.setup();
  const retry = vi.fn(async () => {
    useWorkspace.setState({ projects: { data: [], loading: false, error: null } });
  });
  useWorkspace.setState({ projects: { data: null, loading: false, error: new ApiFailure("network", "Offline", 0) }, refreshProjects: retry });
  render(<TrustFolder projectId="gone" threadId={null} />);
  expect(screen.getByRole("alert")).toHaveTextContent("Couldn’t load this project");
  await user.click(screen.getByRole("button", { name: "Retry" }));
  expect(retry).toHaveBeenCalledTimes(1);
  expect(screen.getByText("Project not found")).toBeVisible();
  expect(screen.getByRole("link", { name: "Back to workspace" })).toHaveAttribute("href", "#/");
});

it("keeps a way out while the local service is unavailable", () => {
  useConnection.setState({ serviceDown: true });
  const view = render(<TrustFolder projectId={folder.id} threadId={null} />);
  try {
    expect(screen.getByRole("button", { name: "Trust folder" })).toBeDisabled();
    expect(screen.getByRole("link", { name: "Don’t trust" })).toHaveAttribute("href", "#/");
    expect(screen.getByRole("status")).toHaveTextContent("Reconnect");
  } finally {
    view.unmount();
    useConnection.setState({ serviceDown: false });
  }
});
