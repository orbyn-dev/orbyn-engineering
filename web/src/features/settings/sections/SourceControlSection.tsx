import { useCallback, useEffect, useId, useRef, useState } from "react";
import { navigate, useRoute, type SourceControlTab } from "../../../product/state/route";
import { tabKeys } from "../../../ui/tabKeys";
import { ForgesTab } from "./source-control/ForgesTab";
import { GitPrsTab } from "./source-control/GitPrsTab";
import { WorktreesTab } from "./source-control/WorktreesTab";
import "./source-control/sourceControlTabs.css";

const TABS: readonly { id: SourceControlTab; label: string }[] = [
  { id: "git-prs", label: "Git & PRs" },
  { id: "worktrees", label: "Worktrees" },
  { id: "forges", label: "Forges & Accounts" },
];

const WORKTREES_ROW_RE = /^(start-from-origin|submodules|branch-|automatic-worktree-cleanup|delete-settled-worktrees)/;
const FORGES_ROW_RE = /^(repository-access|issue-trackers)$/;

function tabForRow(row?: string): SourceControlTab | undefined {
  if (!row) return undefined;
  if (FORGES_ROW_RE.test(row)) return "forges";
  if (WORKTREES_ROW_RE.test(row)) return "worktrees";
  return undefined;
}

export function SourceControlSection({ initialTab }: { initialTab?: SourceControlTab } = {}) {
  const route = useRoute();
  const isSourceControlRoute = route.name === "settings" && (route.section === "providers" || route.section === "source-control");
  const routeTab = isSourceControlRoute ? route.tab : undefined;
  const routeRow = isSourceControlRoute ? route.row : undefined;
  const [activeTab, setActiveTab] = useState<SourceControlTab>(initialTab ?? routeTab ?? tabForRow(routeRow) ?? "git-prs");
  const baseId = useId();
  const gitPrsRef = useRef<HTMLDivElement | null>(null);
  const worktreesRef = useRef<HTMLDivElement | null>(null);
  const forgesRef = useRef<HTMLDivElement | null>(null);
  const prevRouteKey = useRef(`${routeTab ?? ""}|${routeRow ?? ""}`);

  useEffect(() => {
    if (!isSourceControlRoute) return;
    const nextKey = `${routeTab ?? ""}|${routeRow ?? ""}`;
    if (nextKey !== prevRouteKey.current) {
      prevRouteKey.current = nextKey;
      const rowTab = tabForRow(routeRow);
      if (routeTab) setActiveTab(routeTab);
      else if (rowTab) setActiveTab(rowTab);
      else if (!routeRow) setActiveTab("git-prs");
    }
  }, [isSourceControlRoute, routeTab, routeRow]);

  const selectTab = useCallback((next: SourceControlTab, syncRoute = true) => {
    setActiveTab(next);
    if (syncRoute && route.name === "settings" && (route.section === "providers" || route.section === "source-control")) {
      navigate({
        name: "settings",
        section: route.section,
        ...(next === "git-prs" ? {} : { tab: next }),
      });
    }
  }, [route]);

  // Auto-switch to the tab holding a setting revealed via Settings Search or deep link.
  useEffect(() => {
    const panels: readonly [HTMLDivElement | null, SourceControlTab][] = [
      [gitPrsRef.current, "git-prs"],
      [worktreesRef.current, "worktrees"],
      [forgesRef.current, "forges"],
    ];
    const cleanups = panels.map(([node, tab]) => {
      if (!node) return () => undefined;
      const onReveal = () => setActiveTab(tab);
      node.addEventListener("reveal-setting", onReveal);
      return () => node.removeEventListener("reveal-setting", onReveal);
    });
    return () => { for (const clean of cleanups) clean(); };
  }, []);

  return (
    <>
      <div
        className="sc-tabs"
        role="tablist"
        aria-label="Git & Pull Requests sections"
        onKeyDown={(event) => tabKeys(event, (at) => selectTab(TABS[at]?.id ?? "git-prs"))}
      >
        {TABS.map((tab) => {
          const selected = activeTab === tab.id;
          return (
            <button
              key={tab.id}
              type="button"
              role="tab"
              className="sc-tab"
              id={`${baseId}-tab-${tab.id}`}
              aria-selected={selected}
              aria-controls={`${baseId}-panel-${tab.id}`}
              tabIndex={selected ? 0 : -1}
              onClick={() => selectTab(tab.id)}
            >
              {tab.label}
            </button>
          );
        })}
      </div>

      <div
        ref={gitPrsRef}
        role="tabpanel"
        className="sc-tabpanel"
        id={`${baseId}-panel-git-prs`}
        aria-labelledby={`${baseId}-tab-git-prs`}
        hidden={activeTab !== "git-prs"}
      >
        <GitPrsTab />
      </div>

      <div
        ref={worktreesRef}
        role="tabpanel"
        className="sc-tabpanel"
        id={`${baseId}-panel-worktrees`}
        aria-labelledby={`${baseId}-tab-worktrees`}
        hidden={activeTab !== "worktrees"}
      >
        <WorktreesTab />
      </div>

      <div
        ref={forgesRef}
        role="tabpanel"
        className="sc-tabpanel"
        id={`${baseId}-panel-forges`}
        aria-labelledby={`${baseId}-tab-forges`}
        hidden={activeTab !== "forges"}
      >
        <ForgesTab />
      </div>
    </>
  );
}
