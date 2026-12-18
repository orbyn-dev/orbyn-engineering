import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { RepositoryAccess } from "./RepositoryAccess";
import type { RepositoryForgeAccess } from "../../../generated/RepositoryForgeAccess";

const project = { id: "p", name: "billing", trusted: true, is_git: true };
const second = { ...project, id: "second+copy", name: "invoice" };
const props = { project, offline: false, scanning: false };
const azure: RepositoryForgeAccess = {
  account: null, forge: "azure", can_map: false, mapping: "auto", origin_id: "checked",
  host: "https://dev.azure.com/example", repository: "Engineering/invoice", readable: true, problem: null,
};
const custom = {
  ...azure, forge: "github", can_map: true, readable: false, host: "https://git.example.org/team",
  repository: "ada/invoice", problem: "If this repository uses Forgejo, choose Forgejo for this origin.",
};
const mapped = { ...custom, origin_id: "updated", forge: "forgejo", mapping: "forgejo", account: "ada", readable: true, problem: null };
const check = () => screen.findByRole("button", { name: "Check access" });

function service(...replies: (Response | Promise<Response>)[]) {
  const calls: { url: string; method?: string; body: unknown }[] = [];
  vi.stubGlobal("fetch", vi.fn(async (url: string, init: RequestInit) => {
    if (url === "/api/projects/p/repos") return Response.json({ repositories: [project, second] });
    calls.push({ url, method: init.method, body: init.body ? JSON.parse(String(init.body)) : null });
    return replies.shift();
  }));
  return calls;
}

afterEach(() => { vi.unstubAllGlobals(); vi.restoreAllMocks(); });

it("checks the selected repository on demand and never substitutes a CLI login for an Azure viewer", async () => {
  const user = userEvent.setup();
  const requests = service(Response.json(azure));
  const view = render(<RepositoryAccess {...props} />);
  const picker = await screen.findByRole("button", { name: "Repository" });
  expect(requests).toHaveLength(0);
  await user.click(picker);
  await user.click(screen.getByRole("option", { name: second.name }));
  expect(picker).toHaveFocus();
  await user.tab();
  expect(await check()).toHaveFocus();
  await user.keyboard("{Enter}");
  expect(await screen.findByText("Read access verified")).toBeVisible();
  expect(screen.getByText("Azure DevOps · Account unavailable")).toBeVisible();
  expect(screen.queryByText("Use Forgejo")).toBeNull();
  expect(requests).toEqual([{ method: "GET", url: "/api/projects/p/forge-access?repo_id=second%2Bcopy", body: null }]);
  view.rerender(<RepositoryAccess {...props} scanning />);
  expect(screen.queryByText("Read access verified")).toBeNull();
  expect(screen.queryByRole("button", { name: "Check access" })).toBeNull();
});

it("sets and removes a custom Forgejo mapping only for the checked origin and keeps focus on the action", async () => {
  const user = userEvent.setup();
  const calls = service(Response.json(custom), Response.json(mapped), Response.json(custom));
  render(<RepositoryAccess {...props} />);
  await user.click(await check());
  expect(await screen.findByText(custom.problem)).toBeVisible();
  expect(screen.getByText("https://git.example.org/team/ada/invoice")).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Use Forgejo" }));
  expect(await screen.findByText("Forgejo · ada")).toBeVisible();
  expect(screen.getByText("Forgejo · This machine only")).toBeVisible();
  expect(screen.getByRole("button", { name: "Use automatic detection" })).toHaveFocus();
  await user.keyboard("{Enter}");
  expect(await screen.findByText(custom.problem)).toBeVisible();
  expect(calls.slice(1)).toEqual(["forgejo", "auto"].map((mapping, i) => ({
    url: "/api/projects/p/forge-access", method: "PUT", body: { mapping, origin_id: i ? "updated" : "checked" },
  })));
});

it("discards a stale origin on conflict and requires a fresh check before another write", async () => {
  const user = userEvent.setup();
  const calls = service(Response.json(custom), Response.json({ code: "settings_conflict", message: "Changed." }, { status: 409 }));
  render(<RepositoryAccess {...props} />);
  await user.click(await check());
  await user.click(await screen.findByRole("button", { name: "Use Forgejo" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("The origin changed. Check access again.");
  expect(await check()).toHaveFocus();
  expect(screen.queryByText("Host for this origin")).toBeNull();
  expect(calls).toHaveLength(2);
});

it("refuses to imply access after a permission failure and allows an explicit retry", async () => {
  const user = userEvent.setup();
  service(Response.json({ code: "forbidden", message: "Access denied." }, { status: 403 }), Response.json(azure));
  render(<RepositoryAccess {...props} />);
  await user.click(await check());
  expect(await screen.findByRole("alert")).toHaveTextContent("Access denied.");
  expect(screen.queryByText("Read access verified")).toBeNull();
  await user.click(await check());
  expect(await screen.findByText("Read access verified")).toBeVisible();
});

it("ignores late responses from a previous repository and prevents duplicate probes", async () => {
  const user = userEvent.setup();
  let finish!: (res: Response) => void;
  const requests = service(new Promise<Response>((resolve) => { finish = resolve; }), Response.json(azure));
  render(<RepositoryAccess {...props} />);
  await user.dblClick(await check());
  expect(await screen.findByText("Checking access…")).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Repository" }));
  await user.click(screen.getByRole("option", { name: second.name }));
  await user.click(await check());
  await waitFor(() => expect(requests).toHaveLength(2));
  await act(async () => finish(Response.json(mapped)));
  expect(await screen.findByText("Azure DevOps · Account unavailable")).toBeVisible();
  expect(screen.queryByText("Forgejo · ada")).toBeNull();
});

it("keeps access unavailable offline or without trust, and hides the section without one selected project", () => {
  const requests = service();
  const view = render(<RepositoryAccess {...props} offline />);
  expect(screen.getByText(/Reconnect to check/)).toBeVisible();
  view.rerender(<RepositoryAccess {...props} project={undefined} />);
  expect(screen.queryByRole("region", { name: "Repository access" })).toBeNull();
  expect(screen.queryByText(/Select one project/)).toBeNull();
  view.rerender(<RepositoryAccess {...props} project={{ ...project, trusted: false }} />);
  expect(screen.getByText(/Trust this project/)).toBeVisible();
  expect(screen.queryByRole("button")).toBeNull();
  expect(requests).toHaveLength(0);
});


it("drops the previous check when Forgejo is turned off and only allows resetting an existing mapping", async () => {
  const user = userEvent.setup();
  const off = { readable: false, problem: "Forgejo is turned off in Settings > Source control." };
  service(Response.json(mapped), Response.json({ ...mapped, ...off }), Response.json({ ...custom, ...off }));
  const view = render(<RepositoryAccess {...props} />);
  await user.click(await check());
  expect(await screen.findByText("Read access verified")).toBeVisible();
  view.rerender(<RepositoryAccess {...props} forgejoOff />);
  expect(screen.queryByText("Read access verified")).toBeNull();
  expect(screen.queryByText("Host for this origin")).toBeNull();
  await user.click(await check());
  await user.click(await screen.findByRole("button", { name: "Use automatic detection" }));
  expect(await screen.findByRole("button", { name: "Use Forgejo" })).toBeDisabled();
});

it("clears the checked origin when a repository disappears or loses trust during a rescan", async () => {
  const user = userEvent.setup();
  let folders = [project, second];
  vi.stubGlobal("fetch", vi.fn(async (url: string) =>
    Response.json(url.endsWith("/repos") ? { repositories: folders } : mapped)));
  const view = render(<RepositoryAccess {...props} />);
  await user.click(await screen.findByRole("button", { name: "Repository" }));
  await user.click(screen.getByRole("option", { name: second.name }));
  await user.click(await check());
  expect(await screen.findByText("Read access verified")).toBeVisible();
  folders = [{ ...project, trusted: false }];
  view.rerender(<RepositoryAccess {...props} scanning />);
  view.rerender(<RepositoryAccess {...props} />);
  expect(await check()).toBeDisabled();
  expect(screen.queryByText("Use automatic detection")).toBeNull();
  expect(screen.queryByText("Read access verified")).toBeNull();
  expect(screen.getByText(/Trust this repository/)).toBeVisible();
});

it("does not offer a person-only probe in a plain browser tab", () => {
  vi.stubGlobal("__ORBYN_PREVIEWS__", false);
  delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  const calls = service();
  render(<RepositoryAccess {...props} />);
  expect(screen.getByText(/Open the desktop app/)).toBeVisible();
  expect(screen.queryByRole("button")).toBeNull();
  expect(calls).toHaveLength(0);
});
