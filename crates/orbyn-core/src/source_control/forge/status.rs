//! `Core` status helpers delegating to [`orbyn_scm::forge`].

impl crate::app::Core {
    /// A fixed, read-only product-repository check through the person's own CLI.
    /// Missing sign-in and unavailable tools are not a reason to interrupt a send.
    pub async fn repository_star_status(&self) -> orbyn_contracts::RepositoryStarStatus {
        super::repository_star_status(&self.config.data_dir).await
    }

    /// The signed-in person's starred GitHub repositories through their own CLI. This
    /// is the same `/user/starred` resource the fixed star check reads, one page of
    /// it. A missing tool, a signed-out login or a failed read is `unavailable`,
    /// never an empty list.
    pub async fn starred_repositories(&self) -> orbyn_contracts::StarredRepositories {
        super::starred_repositories(&self.config.data_dir).await
    }
}
