// Front door: the only module other features import from repos.
export { RepositoriesSection } from "./RepositoriesSection";
export { PublishDialog } from "./Publish";
export { NewThreadDialog } from "./NewThreadDialog";
export { RepoList, ReposChip } from "./ReposChip";
export { RepoGitMenu } from "./RepoGitMenu";
export { reposApi, setReposApi, useRepos, useThreadRepos } from "./api";
export { groupByRepo, plain } from "./model";
export type { ReposApi, RepoRow, ReposView, ThreadRepo } from "./contract";
export { chooseRepo, repoChoiceLabels, RepoChooser, repoLabel, threadPrimaryRepoId, threadWireRepoId, usePickedRepo, useRepoChoice, type RepoChoice, type RepoChoiceLabel } from "./choice";
export { TrustRepo } from "./TrustRepo";
export { TrustOffer } from "./TrustOffer";
export { canPickFolder, pickFolder } from "./folder";
export { usePublishDestination } from "./PublishDestination";
