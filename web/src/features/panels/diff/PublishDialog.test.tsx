import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import type { ForgeStatus, Project, Thread, WorkspaceStatus } from "../../../api/types";
import { useWorkspace } from "../../../product/state/workspace";
import * as panels from "../api";
import { PublishDialog } from "./PublishDialog";

afterEach(() => {
  useWorkspace.setState({ projects: useWorkspace.getInitialState().projects, managed: useWorkspace.getInitialState().managed });
  vi.restoreAllMocks();
});

const HOST_LABELS: Record<string, string> = { github: "GitHub", gitlab: "GitLab", azure: "Azure DevOps", forgejo: "Forgejo" };
function setup(forge: string, accounts: string[] = []) {
  const status = { id: forge, name: forge, enabled: true, installed: true, signed_in: true, program: forge === "azure" ? "az" : "gt", accounts, version: null, problem: null } satisfies ForgeStatus;
  vi.spyOn(panels, "publicationHosts").mockResolvedValue([status]);
  const publish = vi.spyOn(panels.api, "publishProject").mockResolvedValue();
  render(<PublishDialog thread={{ project_id: "p" } as Thread} onClose={vi.fn()} />);
  chooseHost(forge);
  fill("Repository name", "app");
  return publish;
}
function chooseHost(forge: string) {
  fireEvent.click(screen.getByLabelText("Host"));
  fireEvent.click(screen.getByRole("option", { name: HOST_LABELS[forge] ?? forge }));
}
function fill(label: string, value: string) {
  fireEvent.change(screen.getByLabelText(label), { target: { value } });
}
const submit = () => screen.getByRole("button", { name: "Publish" });

it("requires fresh public-project consent after every change of Azure destination", async () => {
  const publish = setup("azure");
  fill("Organization URL", "https://dev.azure.com/org");
  fill("Project", "Docs");
  await waitFor(() => expect(submit()).toBeEnabled());
  const consent = screen.getByLabelText("Allow publishing to a public project");
  expect(consent).not.toBeChecked();
  fireEvent.click(consent);
  fill("Project", "Tools");
  expect(consent).not.toBeChecked();
  fireEvent.click(consent);
  fill("Organization URL", "https://dev.azure.com.example.org/org");
  expect(consent).not.toBeChecked();
  expect(submit()).toBeDisabled();
  fill("Organization URL", "https://dev.azure.com/org");
  fireEvent.click(submit());
  expect(publish).toHaveBeenCalledWith("p", { forge: "azure", host_url: "https://dev.azure.com/org", project: "Tools", name: "app", private: true });
});

it("binds Forgejo ownership to one active account on the exact HTTPS mount", async () => {
  const publish = setup("forgejo", ["ada @ https://code.example.org/tools", "sam @ https://code.example.org"]);
  fill("Host URL", "http://code.example.org/tools");
  expect(submit()).toBeDisabled();
  fill("Host URL", "https://code.example.org/another");
  expect(submit()).toBeDisabled();
  fill("Host URL", "https://code.example.org/tools/");
  expect(await screen.findByText("Publish as ada")).toBeVisible();
  fireEvent.click(submit());
  expect(publish).toHaveBeenCalledWith("p", { forge: "forgejo", host_url: "https://code.example.org/tools", owner: "ada", name: "app", private: true });
});

it("does not carry host fields or public visibility across providers", async () => {
  const publish = setup("azure");
  fill("Organization URL", "https://dev.azure.com/org");
  fill("Project", "Docs");
  fireEvent.click(screen.getByLabelText("Allow publishing to a public project"));
  chooseHost("github");
  fireEvent.click(submit());
  expect(publish).toHaveBeenCalledWith("p", { name: "app", private: true });
});

it("identifies the project root folder and branch, notes worktree divergence, and retires if target changes", () => {
  useWorkspace.setState({
    projects: { data: [{ id: "p", name: "Root App", path: "/repos/root-app", trusted: true, is_git: true } as Project], loading: false, error: null },
    managed: { data: { configured: true, default_url: "", library: null, targets: [{ project_id: "p", path: "/repos/root-app", git_root: "/repos/root-app", revision: null, branch: "main", dirty: false, worktrees: [], instructions: [], same_name_skills: [], problem: null }] } as WorkspaceStatus, loading: false, error: null },
  });
  const onClose = vi.fn();
  const publish = vi.spyOn(panels.api, "publishProject").mockResolvedValue();
  const view = render(<PublishDialog thread={{ id: "t1", project_id: "p", cwd: "/wt/t1", worktree: { path: "/wt/t1", branch: "feat/wt" } } as Thread} onClose={onClose} />);
  const source = within(screen.getByRole("group", { name: "Publish source" }));
  expect(source.getByText("Root App")).toBeVisible();
  expect(source.getByText("/repos/root-app")).toBeVisible();
  expect(source.getByText("main")).toBeVisible();
  expect(screen.getByRole("note")).toHaveTextContent("Publishes the project root checkout on main, not this thread's worktree on feat/wt.");

  view.rerender(<PublishDialog thread={{ id: "t1", project_id: "p", cwd: "/wt/t1" } as Thread} source={{ name: "Root App", path: "/repos/root-app", rootBranch: "main", threadBranch: null, multiRepo: true }} onClose={onClose} />);
  expect(screen.getByRole("note")).toHaveTextContent("Publishes the project root checkout on main, not this thread's worktree.");

  view.rerender(<PublishDialog thread={{ id: "t1", project_id: "other", cwd: "/wt/t1" } as Thread} onClose={onClose} />);
  expect(onClose).toHaveBeenCalledOnce();
  expect(screen.getByRole("button", { name: "Publish" })).toBeDisabled();
  expect(publish).not.toHaveBeenCalled();
});
