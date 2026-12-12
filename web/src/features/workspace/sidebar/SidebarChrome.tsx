import { SyncFooter, useSignedInAccount } from "../../account";
import { useLayoutWidth } from "../../../lib/useLayout";
import { Brain, ChartColumn, Clock, GitPullRequest, Settings, SquarePen } from "lucide-react";
import { Fragment, useRef, useState, type ReactNode } from "react";
import { routeHref, type Route } from "../../../product/state/route";
import { useSidebarWidth } from "../../../product/shell/sidebarWidth";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { ProviderLogo, resolveProviderBrand, type ProviderBrand } from "../../../product/ui/ProviderLogo";
import { UpdatePill } from "../app-chrome/Updates";
import { CrewNavRow } from "../../crew";
import { IssuesNav } from "../../issues";
import { PullsCount } from "../../pulls";
import { SkillsNav } from "../../skills";
import { undoLabel, undoLatest, useUndoNotice } from "./threadUndo";
import "./sidebarEngines.css";

const MIN_WIDTH = 180;
const MAX_WIDTH = 420;
const clampWidth = (width: number) => Math.min(MAX_WIDTH, Math.max(MIN_WIDTH, Math.round(width)));

/** Resizes live through a CSS variable; the preference saves when the drag ends. */
export function SidebarRail() {
  const width = useSidebarWidth();
  const setWidth = useUi((state) => state.setSidebarWidth);
  const resetWidth = useUi((state) => state.resetSidebarWidth);
  const [dragging, setDragging] = useState(false);
  const latest = useRef(width);
  const preview = (next: number) =>
    document.querySelector<HTMLElement>(".shell")?.style.setProperty("--sidebar-w", `${next}px`);

  return (
    <div
      className="sidebar-rail"
      role="separator"
      aria-orientation="vertical"
      aria-label="Resize sidebar"
      aria-valuenow={width}
      aria-valuemin={MIN_WIDTH}
      aria-valuemax={MAX_WIDTH}
      tabIndex={0}
      data-dragging={dragging || undefined}
      title="Drag to resize"
      onPointerDown={(event) => {
        event.currentTarget.setPointerCapture(event.pointerId);
        latest.current = width;
        setDragging(true);
      }}
      onPointerMove={(event) => {
        if (!dragging) return;
        latest.current = clampWidth(event.clientX);
        preview(latest.current);
      }}
      onLostPointerCapture={() => {
        setDragging(false);
        setWidth(latest.current);
      }}
      onKeyDown={(event) => {
        if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
        event.preventDefault();
        setWidth(clampWidth(width + (event.key === "ArrowRight" ? 16 : -16)));
      }}
      onDoubleClick={resetWidth}
    />
  );
}

function UndoNotice() {
  const notice = useUndoNotice((state) => state.notice);
  if (!notice) return null;
  const summary = notice.count === 1 ? notice.action : `${notice.action} ${notice.count}`;
  return (
    <div className="undo-notice" role="status">
      <span>{summary},</span>
      <button type="button" onClick={() => void undoLatest()}>
        {undoLabel()}
      </button>
    </div>
  );
}

const navRows: { label: string; icon: ReactNode; route: Route; current(route: Route): boolean }[] = [
  {
    label: "New thread",
    icon: <SquarePen size={15} aria-hidden />,
    route: { name: "new", projectId: null },
    current: (route) => route.name === "new" || route.name === "home",
  },
  {
    label: "Pull requests",
    icon: <GitPullRequest size={15} aria-hidden />,
    route: { name: "pulls" },
    current: (route) => route.name === "pulls",
  },
  {
    label: "Usage",
    icon: <ChartColumn size={15} aria-hidden />,
    route: { name: "usage" },
    current: (route) => route.name === "usage",
  },
  {
    label: "Scheduled",
    icon: <Clock size={15} aria-hidden />,
    route: { name: "tasks" },
    current: (route) => route.name === "tasks" || (route.name === "settings" && route.section === "tasks"),
  },
  {
    label: "Memory",
    icon: <Brain size={15} aria-hidden />,
    route: { name: "memory" },
    current: (route) => route.name === "memory",
  },
];

function NavRow({
  label,
  icon,
  route,
  current,
}: {
  label: string;
  icon: ReactNode;
  route: Route;
  current: boolean;
}) {
  return (
    <a className="nav-row" href={routeHref(route)} aria-current={current ? "page" : undefined}>
      {icon}
      <span className="nav-row-label">{label}</span>
      {label === "Pull requests" ? <PullsCount /> : null}
    </a>
  );
}

/** The labelled places to go. Console, Ledger and Reading list them under the search row. */
export function SidebarNav({ route, ledger: _ledger }: { route: Route; ledger?: boolean }) {
  return (
    <div className="sidebar-nav">
      {navRows.map((row) => (
        <Fragment key={row.label}>
          <NavRow label={row.label} icon={row.icon} route={row.route} current={row.current(route)} />
          {row.label === "Pull requests" ? <><IssuesNav current={route.name === "issues"} /><CrewNavRow route={route} /></> : null}
        </Fragment>
      ))}
      <div className="side-label">Tools</div>
      <SkillsNav route={route} showHeader={false} />
    </div>
  );
}

export function SidebarFoot({ route }: { route: Route }) {
  const account = useSignedInAccount();
  const layout = useLayoutWidth();
  const engines = useWorkspace((state) => state.engines.data);
  const activeEngines = (engines ?? []).filter((engine) => engine.installed);
  const brands: ProviderBrand[] = [];
  for (const engine of activeEngines) {
    const brand = resolveProviderBrand(engine);
    if (!brands.includes(brand)) {
      brands.push(brand);
      if (brands.length >= 3) break;
    }
  }
  // Signed in, the footer shows the avatar, the sync status and the gear. In a narrow window the status
  // is one icon in the title bar and the footer keeps its plain Settings row.
  const synced = account !== null && layout !== "small" && layout !== "phone";
  const current = route.name === "settings" && route.section !== "tasks";
  return (
    <div className="sidebar-foot">
      <UndoNotice />
      <UpdatePill />
      {synced ? (
        <SyncFooter view={account.view} reload={account.reload} settingsCurrent={current} />
      ) : (
        <div className="sidebar-foot-row">
          <NavRow label="Settings" icon={<Settings size={15} aria-hidden />} route={{ name: "settings", section: null }} current={current} />
          {activeEngines.length > 0 ? (
            <a
              className="sidebar-engines-pill"
              href={routeHref({ name: "settings", section: "providers" })}
              aria-current={route.name === "settings" && route.section === "providers" ? "page" : undefined}
              title={`${activeEngines.map((engine) => engine.name).join(", ")} active`}
              aria-label={`${activeEngines.length} active ${activeEngines.length === 1 ? "engine" : "engines"}: ${activeEngines.map((engine) => engine.name).join(", ")}`}
            >
              <i className="sidebar-engines-dot" aria-hidden="true" />
              <span className="sidebar-engines-icons">
                {brands.map((brand) => (
                  <ProviderLogo key={brand} provider={brand} size={13} decorative />
                ))}
              </span>
              <span className="sidebar-engines-label">Engines</span>
              <span className="sidebar-engines-count">{activeEngines.length}</span>
            </a>
          ) : null}
        </div>
      )}
    </div>
  );
}
