import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import type { ForgeStatus, Thread } from "../../../api/types";
import * as panels from "../api";
import { PublishDialog } from "./PublishDialog";

afterEach(() => vi.restoreAllMocks());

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
