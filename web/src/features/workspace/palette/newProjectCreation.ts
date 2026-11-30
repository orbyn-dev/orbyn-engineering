import { ApiFailure } from "../../../api/client";
import type { Project } from "../../../api/types";
import type { ProjectIconOverride } from "../../../generated/ProjectIconOverride";
import { topics } from "../../../lib/dataRefresh";
import { useAsync } from "../../../lib/useAsync";
import { reposApi, type RepoRow } from "../../repos";
import { api, pullsApi, queryProjectScopes } from "../api";

/**
 * Whether the New project dialog offers private publishing. It is offered only once the service's publish_repo can complete
 * (today it answers 422 unsupported), so the row is absent until then; flip it when publishing is built.
 */
export const PUBLISH_OFFERED = false;

/** The GitHub forge as the pull requests page reads it: signed in is what shows the publish choice, and nothing here reads a credential. */
export function useGitHubSignedIn(): boolean {
  const forges = useAsync("pulls:forges", (signal) => pullsApi.forges(signal), { refreshOn: topics("forges") });
  return forges.status === "ready" && forges.data.some((forge) => forge.id === "github" && forge.signed_in);
}

/**
 * Writes the icon chosen in the New project dialog to the project that was just created, through the same settings call
 * `ProjectIconSetting` uses. The read supplies the fence the settings write needs: the new project's group key, the catalog
 * version and its metadata revision. A project missing from that read is a failure, not a silent skip.
 */
export async function writeNewProjectIcon(project: Project, icon: ProjectIconOverride): Promise<Project> {
  const catalog = await queryProjectScopes({});
  const group = catalog.groups.find((entry) => entry.members.some((member) => member.project_id === project.id));
  const member = group?.members.find((entry) => entry.project_id === project.id);
  if (!group || !member?.metadata_revision) {
    throw new ApiFailure("project_icon_unavailable", "The new project was not in the project list yet.", 0);
  }
  const rows = await api.changeProjectIcon({
    scope: { selection: { kind: "checkout", group_key: group.key, project_id: project.id } },
    membership_version: catalog.version,
    expected_revisions: { [project.id]: member.metadata_revision },
    icon,
  });
  return rows.find((row) => row.id === project.id) ?? project;
}

/** The new project's own repository, which is what Publish takes. `null` from the service (no repository routes) is a failure here. */
export async function primaryRepoOf(projectId: string): Promise<RepoRow> {
  const view = await reposApi().list(projectId);
  const repo = view?.repositories.find((row) => row.primary) ?? view?.repositories.find((row) => row.id === projectId);
  if (!repo) throw new ApiFailure("repo_missing", "The project's repository was not listed yet.", 404);
  return repo;
}
