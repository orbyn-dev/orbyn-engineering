use super::*;

impl RunManager {
    /// Claude reads system context at launch. Predict only an ordinary turn's
    /// workspace facts. The real turn resolves instructions, masks, handoffs and
    /// other dynamic inputs independently and must match the full launch key.
    pub(super) async fn warm_context(
        &self,
        thread: &Thread,
        root: &Path,
        checkout: &Path,
        route: &SkillRoute,
        at_checkout: bool,
        claude: bool,
    ) -> Result<(PathBuf, String)> {
        let library_thread = Path::new(&thread.cwd) == root;
        let overlay = (!library_thread)
            .then(|| self.skills.overlay_library())
            .flatten();
        if !claude {
            return Ok((
                overlay.map_or_else(|| root.to_owned(), |(dir, _)| dir),
                String::new(),
            ));
        }
        let (library, revision, dirty) = if let Some((library, revision)) = overlay {
            (library, revision, false)
        } else {
            let (revision, dirty) = self.workspace.identity().await?;
            (root.to_owned(), revision, dirty)
        };
        let target = target_root(checkout).await;
        let branch = branch_name(checkout).await;
        let head = checkout_revision(checkout).await;
        let context = run_context(&RunContext {
            library: &library,
            revision: &revision,
            dirty,
            target_root: &target,
            checkout,
            branch: branch.as_deref(),
            checkout_revision: head.as_deref(),
            runs_at_library: !at_checkout,
            library_thread,
            route,
            skill_tools: true,
            coauthor_attribution: self.coauthor_attribution_for(&thread.project_id),
            files: &[],
            handoff: None,
            crew_coordinator: None,
            computer_use: None,
        });
        Ok((library, context))
    }
}
