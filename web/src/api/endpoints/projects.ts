import { request } from "./transport.ts";
import type { ChangeProjectIcon } from "../../generated/ChangeProjectIcon";
import type { ChangeProjectImage } from "../../generated/ChangeProjectImage";
import type { ChooseProjectImage } from "../../generated/ChooseProjectImage";
import type { ProjectIconResource } from "../../generated/ProjectIconResource";
import type { ProjectImageSearchResult } from "../../generated/ProjectImageSearchResult";
import type { RenameSelectedProjects } from "../../generated/RenameSelectedProjects";
import type { RepositoryStarStatus } from "../../generated/RepositoryStarStatus";
import type { SearchProjectImages } from "../../generated/SearchProjectImages";
import type {
  CloneJob,
  FsListing,
  LibraryUpdateResult,
  Project,
  ProjectRemoval,
  PublishProject,
  WorkspaceSetup,
  WorkspaceStatus,
} from "../types";

const q = encodeURIComponent;

export const projectEndpoints = {
  repositoryStar: (signal?: AbortSignal) =>
    request<RepositoryStarStatus>("GET", "/api/source-control/repository-star", undefined, signal),
  workspace: (signal?: AbortSignal, refresh = false) =>
    request<WorkspaceStatus>("GET", `/api/workspace${refresh ? "?refresh=1" : ""}`, undefined, signal),
  setupWorkspace: (body: WorkspaceSetup) =>
    request<WorkspaceStatus>("POST", "/api/workspace/setup", body),
  updateLibrary: (apply: boolean) =>
    request<LibraryUpdateResult>("POST", "/api/workspace/update", { apply }),
  rollbackLibrary: () => request<LibraryUpdateResult>("POST", "/api/workspace/rollback"),
  createProject: (name: string, path?: string) =>
    request<Project>("POST", "/api/projects/create", { name, readme: true, ...(path ? { path } : {}) }),
  addProject: (path: string) => request<Project>("POST", "/api/projects/add", { path }),
  renameSelectedProjects: (change: RenameSelectedProjects) => request<Project[]>("POST", "/api/settings/projects/rename", change),
  changeProjectIcon: (change: ChangeProjectIcon) => request<Project[]>("POST", "/api/settings/projects/icon", change),
  changeProjectImage: (change: ChangeProjectImage) => request<Project[]>("POST", "/api/settings/projects/image", change),
  /** Opens the desktop app's image dialog; `undefined` means the person cancelled. */
  chooseProjectImage: (change: ChooseProjectImage) =>
    request<Project[] | undefined>("POST", "/api/settings/projects/image/choose", change),
  searchProjectImages: (query: SearchProjectImages, signal?: AbortSignal) =>
    request<ProjectImageSearchResult>("POST", "/api/settings/projects/image-search", query, signal),
  projectIconResource: (id: string, signal?: AbortSignal) =>
    request<ProjectIconResource>("GET", `/api/projects/${encodeURIComponent(id)}/icon/resource`, undefined, signal),
  clones: (signal?: AbortSignal) => request<CloneJob[]>("GET", "/api/clones", undefined, signal),
  startClone: (url: string) => request<CloneJob>("POST", "/api/clones", { url }),
  cancelClone: (id: string) => request<void>("POST", `/api/clones/${q(id)}/cancel`),
  retryClone: (id: string) => request<CloneJob>("POST", `/api/clones/${q(id)}/retry`),
  removeProject: (id: string, confirm: boolean) =>
    request<ProjectRemoval>("DELETE", `/api/projects/${q(id)}${confirm ? "?confirm=true" : ""}`),
  projects: (signal?: AbortSignal) => request<Project[]>("GET", "/api/projects", undefined, signal),
  trustProject: (id: string) => request<Project>("POST", `/api/projects/${q(id)}/trust`),
  /** Starts Git in an added project's folder; the service refuses one that is untrusted, already a repository or gone. */
  initProjectGit: (id: string) => request<Project>("POST", `/api/projects/${q(id)}/git/init`),
  browse: (path: string | null, signal?: AbortSignal) =>
    request<FsListing>("GET", `/api/fs/browse${path ? `?path=${q(path)}` : ""}`, undefined, signal),
  publishProject: (projectId: string, body: PublishProject) =>
    request<void>("POST", `/api/projects/${q(projectId)}/publish`, body),
};
