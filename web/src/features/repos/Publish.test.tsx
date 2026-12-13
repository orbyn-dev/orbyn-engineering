import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { createReposMock, repoFixtures } from "../../../mock/repos";
import { RepositoriesSection } from "./RepositoriesSection";
import * as routes from "./api";
import * as access from "../../api/forgeAccess";
import { ApiFailure, api } from "../../api/client";
import { setReposApi } from "./api";

afterEach(() => { setReposApi(null); vi.restoreAllMocks(); });

const primaryMock = () =>
  createReposMock({ repositories: [{ ...repoFixtures()[1]!, primary: true }] });

const open = async (mock = primaryMock(), linked = false) => {
  const primaryPublish = vi.spyOn(api, "publishProject").mockResolvedValue();
  if (!linked) vi.spyOn(access, "checkRepositoryAccess").mockResolvedValue({
    forge: "github", host: "https://github.com", repository: "orbyn-dev/orbyn-planner", account: null,
    readable: false, problem: null, mapping: "auto", can_map: false, origin_id: "checked",
  });
  setReposApi(mock);
  render(<RepositoriesSection projectId={linked ? "p1" : "orbyn-planner"} projectName="orbyn" />);
  const user = userEvent.setup();
  const row = (await screen.findByText("orbyn-planner")).closest("li") as HTMLElement;
  await user.click(within(row).getByRole("button", { name: "Actions for orbyn-planner" }));
  await user.click(await screen.findByRole("menuitem", { name: "Publish repository…" }));
  return { mock, primaryPublish, user, dialog: await screen.findByRole("dialog", { name: "Publish repository" }) };
};
const toStepTwo = async (user: ReturnType<typeof userEvent.setup>, dialog: HTMLElement) => {
  await user.click(within(dialog).getByRole("radio", { name: /GitHub/ }));
  await user.click(within(dialog).getByRole("button", { name: "Next" }));
  expect(within(dialog).getByRole("button", { name: "Publish" })).toBeDisabled();
  await user.type(within(dialog).getByRole("textbox", { name: "Repository" }), "orbyn-dev/orbyn-planner");
};

it("step 1 offers primary providers, Next stays off before selection and nothing is written", async () => {
  const { mock, user, dialog } = await open();
  expect(within(dialog).getByText("Step 1 of 3 · Provider")).toBeVisible();
  expect(within(dialog).getByText("Uses the gh sign-in on this computer")).toBeVisible();
  expect(within(dialog).getByText("Setup Required")).toBeVisible();
  expect(within(dialog).getByRole("radio", { name: /GitLab/ })).toBeDisabled();
  for (const name of [/Azure DevOps/, /Forgejo/]) expect(within(dialog).getByRole("radio", { name })).toBeEnabled();
  expect(within(dialog).getByRole("button", { name: "Next" })).toBeDisabled();
  await user.click(within(dialog).getByRole("radio", { name: /GitHub/ }));
  expect(within(dialog).getByRole("button", { name: "Next" })).toBeEnabled();
  await user.click(within(dialog).getByRole("button", { name: "Next" }));
  expect(within(dialog).getByText("Step 2 of 3 · Repository")).toBeVisible();
  expect(mock.writes).toEqual([]);
});

it("step 2 names the folder and the branch pushed, Back returns to the provider, and Publish writes once with the choices", async () => {
  const { primaryPublish, user, dialog } = await open();
  await toStepTwo(user, dialog);
  expect(within(dialog).getByRole("textbox", { name: "Repository" })).toHaveValue("orbyn-dev/orbyn-planner");
  expect(within(dialog).getByText("~/Documents/Github/orbyn-planner")).toBeVisible();
  expect(within(dialog).getByText("feat/calendar")).toBeVisible();
  expect(within(dialog).getByRole("radio", { name: /Private/ })).toBeChecked();
  expect(within(dialog).getByText("Only invited people")).toBeVisible();
  await user.click(within(dialog).getByRole("button", { name: "Back" }));
  expect(within(dialog).getByText("Step 1 of 3 · Provider")).toBeVisible();
  await user.click(within(dialog).getByRole("button", { name: "Next" }));
  const field = within(dialog).getByRole("textbox", { name: "Repository" });
  await user.clear(field);
  await user.type(field, "not a name");
  expect(within(dialog).getByRole("button", { name: "Publish" })).toBeDisabled();
  await user.clear(field);
  await user.type(field, "orbyn-dev/planner");
  await user.click(within(dialog).getByRole("radio", { name: /Public/ }));
  expect(within(dialog).queryByText("Advanced")).toBeNull();
  await user.dblClick(within(dialog).getByRole("button", { name: "Publish" }));
  await waitFor(() => expect(primaryPublish).toHaveBeenCalledExactlyOnceWith("orbyn-planner", { forge: "github", name: "orbyn-dev/planner", private: false }));
});

it("step 3 says the repository was published and links to it; Done closes", async () => {
  const { user, dialog } = await open();
  await toStepTwo(user, dialog);
  await user.click(within(dialog).getByRole("button", { name: "Publish" }));
  expect(await within(dialog).findByText("Repository published")).toBeVisible();
  expect(within(dialog).getByText("Step 3 of 3 · Summary")).toBeVisible();
  expect(within(dialog).getByText("feat/calendar is now live on GitHub.")).toBeVisible();
  const link = within(dialog).getByRole("link", { name: "Open on GitHub" });
  expect(link).toHaveAttribute("href", "https://github.com/orbyn-dev/orbyn-planner");
  expect(link).toHaveAttribute("rel", expect.stringContaining("noopener"));
  await user.click(within(dialog).getByRole("button", { name: "Done" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
});

it("keeps the primary GitHub wizard payload separate from linked provider requests", async () => {
  const { mock, primaryPublish, user, dialog } = await open();
  await toStepTwo(user, dialog);
  await user.click(within(dialog).getByRole("button", { name: "Publish" }));
  await within(dialog).findByText("Repository published");
  expect(primaryPublish).toHaveBeenCalledExactlyOnceWith("orbyn-planner", { forge: "github", name: "orbyn-dev/orbyn-planner", private: true });
  expect(mock.writes).toEqual([]);
});

it("a failure says Publish failed with the host's message on step 2, and Publish can be pressed again", async () => {
  const { primaryPublish, user, dialog } = await open();
  await toStepTwo(user, dialog);
  primaryPublish.mockRejectedValueOnce(new ApiFailure("internal", "The service could not do that.", 500));
  await user.click(within(dialog).getByRole("button", { name: "Publish" }));
  expect(await within(dialog).findByRole("alert")).toHaveTextContent("Publish failed. The service could not do that.");
  expect(within(dialog).getByText("Step 2 of 3 · Repository")).toBeVisible();
  await user.click(within(dialog).getByRole("button", { name: "Publish" }));
  expect(await within(dialog).findByText("Repository published")).toBeVisible();
  expect(primaryPublish).toHaveBeenCalledTimes(2);
});

it("shows a hostile repository name as text", async () => {
  const rows = repoFixtures().map((row) => (row.id === "orbyn-planner" ? { ...row, name: "<img src=x onerror=alert(1)>" } : row));
  setReposApi(createReposMock({ repositories: rows }));
  render(<RepositoriesSection projectId="p1" projectName="orbyn" />);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Actions for <img src=x onerror=alert(1)>" }));
  await user.click(await screen.findByRole("menuitem", { name: "Publish repository…" }));
  await screen.findByRole("dialog", { name: "Publish repository" });
  expect(document.querySelector("img")).toBeNull();
});

it("shows the service's 422 unsupported message without a Planned pill: not a success, not an error, and no second try", async () => {
  const { primaryPublish, user, dialog } = await open();
  primaryPublish.mockRejectedValueOnce(new ApiFailure("unsupported", "Publishing a repository arrives in a later update.", 422));
  await toStepTwo(user, dialog);
  await user.click(within(dialog).getByRole("button", { name: "Publish" }));
  expect(await within(dialog).findByText(/Publishing a repository arrives in a later update\./)).toBeVisible();
  expect(within(dialog).queryByText("Planned")).toBeNull();
  expect(within(dialog).queryByText("Repository published")).toBeNull();
  expect(within(dialog).queryByRole("alert")).toBeNull();
  expect(within(dialog).getByText("Step 2 of 3 · Repository")).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Publish" })).toBeDisabled();
  expect(primaryPublish).toHaveBeenCalledTimes(1);
  await user.click(within(dialog).getByRole("button", { name: "Back" }));
  expect(within(dialog).queryByText(/Publishing a repository arrives in a later update\./)).toBeNull();
});

const instance = "https://code.example.org/team";
async function linked(azure = false, mismatch = false) {
  const mock = createReposMock({ publish: "works" });
  const publish = vi.spyOn(mock, "publish");
  const forge = azure ? "azure" : "forgejo";
  const host = azure ? "https://dev.azure.com/example" : instance;
  vi.spyOn(routes, "publicationHosts").mockResolvedValue([{
    id: forge, name: forge, program: azure ? "az" : "gt", enabled: true, signed_in: true, installed: true,
    version: null, problem: null, accounts: ["ada @ " + host],
  }]);
  const read = vi.spyOn(access, "checkRepositoryAccess").mockResolvedValue({
    forge, host: mismatch ? "https://unexpected.example" : host, repository: (azure ? "Project A" : "ada") + "/orbyn-planner",
    account: "ada", readable: true, problem: null, origin_id: "a", mapping: "auto", can_map: false,
  });
  const { user, dialog } = await open(mock, true);
  const ui = within(dialog);
  for (const name of [/GitHub/, /GitLab/]) expect(ui.getByRole("radio", { name })).toBeDisabled();
  await user.click(ui.getByRole("radio", { name: azure ? /Azure DevOps/ : /Forgejo/ }));
  await user.click(ui.getByRole("button", { name: "Next" }));
  const submit = ui.getByRole("button", { name: "Publish" });
  expect(submit).toBeDisabled();
  expect(ui.getByLabelText(azure ? "Organization URL" : "Host URL")).toHaveFocus();
  await user.type(ui.getByLabelText(azure ? "Organization URL" : "Host URL"), host);
  if (azure) await user.type(ui.getByLabelText("Project"), "Project A");
  await waitFor(() => expect(submit).toBeEnabled());
  return { user, ui, publish, submit, read };
}

it("publishes only the selected linked checkout with the verified Forgejo owner, then links to the matching instance", async () => {
  const { user, ui, publish, submit, read } = await linked();
  expect(ui.getByText("Publish as ada")).toBeVisible();
  expect(ui.getByText("feat/calendar")).toBeVisible();
  await user.dblClick(submit);
  expect(await ui.findByText("feat/calendar is now live on Forgejo.")).toBeVisible();
  expect(publish).toHaveBeenCalledExactlyOnceWith("p1", "orbyn-planner", {
    forge: "forgejo", host_url: instance, owner: "ada", name: "orbyn-planner", private: true, expected_branch: "feat/calendar",
  });
  expect(read).toHaveBeenCalledWith("p1", "orbyn-planner");
  expect(ui.getByRole("link", { name: "Open on Forgejo" })).toHaveAttribute("href", instance + "/ada/orbyn-planner");
});

it("clears public consent when the Azure project changes, sends no Forgejo fields and links to the verified Git repository", async () => {
  const { user, ui, publish, submit } = await linked(true);
  const consent = ui.getByRole("checkbox", { name: "Allow publishing to a public project" });
  await user.click(consent);
  await user.type(ui.getByLabelText("Project"), "X{Backspace}");
  expect(consent).not.toBeChecked();
  await user.click(submit);
  expect(await ui.findByRole("link", { name: "Open on Azure DevOps" })).toHaveAttribute("href", "https://dev.azure.com/example/Project%20A/_git/orbyn-planner");
  expect(publish).toHaveBeenCalledExactlyOnceWith("p1", "orbyn-planner", {
    forge: "azure", host_url: "https://dev.azure.com/example", project: "Project A", name: "orbyn-planner", private: true, expected_branch: "feat/calendar",
  });
});

it("omits a mismatched readback link without offering a second publication", async () => {
  const { user, ui, publish, submit } = await linked(false, true);
  await user.click(submit);
  expect(await ui.findByText("Repository published")).toBeVisible();
  expect(ui.queryByRole("link")).toBeNull();
  expect(ui.queryByRole("button", { name: "Publish" })).toBeNull();
  expect(publish).toHaveBeenCalledTimes(1);
});

it("keeps a branch-change refusal on step two without offering a success link", async () => {
  const { user, ui, publish, submit } = await linked();
  publish.mockRejectedValueOnce(new ApiFailure("invalid_input", "The selected branch changed. Refresh the repository before publishing.", 400));
  await user.click(submit);
  expect(await ui.findByRole("alert")).toHaveTextContent("The selected branch changed. Refresh the repository before publishing.");
  expect(publish).toHaveBeenCalledTimes(1);
  expect(ui.queryByRole("link")).toBeNull();
});
