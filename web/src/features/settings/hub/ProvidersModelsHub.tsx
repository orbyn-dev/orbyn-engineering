import { SettingsJumps } from "../nav/SettingsJumps";
import { useEffect, useState } from "react";
import { useRoute } from "../../../product/state/route";
import { AdvancedGroup } from "../rows/AdvancedGroup";
import { OrbynHarnessPage } from "../harness/OrbynHarnessPage";
import { SourceControlSection } from "../sections/SourceControlSection";
import { ProvidersSection } from "../providers/Providers";

const GIT_ROW_RE = /^(writing-style|pr-templates|coauthor-attribution|automatic-pull|merge-method|open-pull-request-links-here|poll-pull-requests|review-guides|start-from-origin|submodules|branch-|automatic-worktree-cleanup|delete-settled-worktrees|repository-access|issue-trackers)/;

/** Consolidated Providers & Models tab: single Default model, built-in Orbyn Harness, external providers, and Git & PRs. */
export function ProvidersModelsHub() {
  const route = useRoute();
  const [inSubView, setInSubView] = useState(false);
  const gitTabRequested =
    route.name === "settings"
    && (
      route.section === "source-control"
      || (route.section === "providers"
        && (route.tab !== undefined || (route.row !== undefined && GIT_ROW_RE.test(route.row))))
    );
  const gitOpenSignal = gitTabRequested && route.name === "settings"
    ? `${route.section}:${route.tab ?? ""}:${route.row ?? ""}`
    : null;
  const shouldScrollGit = gitTabRequested && !inSubView && route.name === "settings" && route.row === undefined;

  useEffect(() => {
    if (!shouldScrollGit) return;
    const frame = requestAnimationFrame(() => {
      const target = document.getElementById("providers-git-prs");
      if (!target) return;
      const active = document.activeElement;
      if (active && target.contains(active)) return;
      target.scrollIntoView?.({ block: "start" });
      target.focus({ preventScroll: true });
      target.setAttribute("data-focus-kept", "true");
      target.addEventListener("blur", () => target.removeAttribute("data-focus-kept"), { once: true });
    });
    return () => cancelAnimationFrame(frame);
  }, [shouldScrollGit, gitOpenSignal]);

  return (
    <>
      {!inSubView ? <SettingsJumps section="providers" /> : null}
      <ProvidersSection onSubViewChange={setInSubView} />
      {!inSubView ? (
        <>
          <OrbynHarnessPage embedded />
          <AdvancedGroup
            id="providers-git-prs"
            label="Git, pull requests & accounts"
            summary="Commit style, PR templates, worktrees, repository access and issue trackers"
            defaultOpen={gitTabRequested}
            openSignal={gitOpenSignal}
          >
            <SourceControlSection initialTab={route.name === "settings" ? route.tab : undefined} />
          </AdvancedGroup>
        </>
      ) : null}
    </>
  );
}
