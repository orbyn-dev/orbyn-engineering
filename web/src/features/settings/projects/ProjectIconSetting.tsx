import { ChevronDown, RotateCcw } from "lucide-react";
import { useLayoutEffect, useRef, useState } from "react";
import { api } from "../api";
import type { Project } from "../../../api/types";
import type { ProjectIconOverride } from "../../../generated/ProjectIconOverride";
import type { ProjectScopeCatalog } from "../../../generated/ProjectScopeCatalog";
import type { ProjectScopeCheckout } from "../../../generated/ProjectScopeCheckout";
import type { ProjectScopesQuery } from "../../../generated/ProjectScopesQuery";
import { invalidateProjectImages } from "../../../product/projects/projectImages";
import { toFailure, useAsync } from "../../../lib/useAsync";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { ProjectBadge } from "../../../product/ui/badges";
import { SettingRow } from "../rows/SettingRow";
import { Button, IconButton } from "../../../ui/controls";
import { Menu } from "../../../ui/Menu";
import { ProjectIconPicker } from "../../../product/ui/ProjectIconPicker";
import { Presence } from "../../../ui/Presence";
import { ProjectImagePicker, type ProjectImagePickerScope } from "./ProjectImagePicker";

/** How the service names a copy of an image chosen outside the project. */
const hasRevision = (member: ProjectScopeCheckout) => iconRevision(member.metadata_revision) !== null;
// Display freshness never changes a dialog's frozen catalog write baseline.
function iconRevision(value: unknown): bigint | null {
  if (typeof value !== "string" || value.length > 19 || !/^(0|[1-9][0-9]*)$/.test(value)) return null;
  const revision = BigInt(value);
  return revision <= 9223372036854775807n ? revision : null;
}
function newestIconMetadata(member: ProjectScopeCheckout, candidates: Project[]) {
  let shown: Pick<Project, "project_icon" | "favicon_path" | "metadata_revision"> = member;
  let revision = iconRevision(member.metadata_revision);
  if (member.path === null) return shown;
  for (const candidate of candidates) {
    if (candidate.id !== member.project_id || candidate.path !== member.path) continue;
    const next = iconRevision(candidate.metadata_revision);
    if (next !== null && (revision === null || next > revision)) {
      shown = candidate;
      revision = next;
    }
  }
  return shown;
}
function observed(catalog: ProjectScopeCatalog, members: ProjectScopeCheckout[]) {
  return { source: catalog, membership: catalog.version, revisions: Object.fromEntries(members.map((member) => [member.project_id, member.metadata_revision!])) };
}

export function ProjectIconSetting({ query, catalog, members, projectName, disabled, loading, reload }: {
  query: ProjectScopesQuery;
  catalog: ProjectScopeCatalog;
  members: ProjectScopeCheckout[];
  projectName: string;
  disabled: boolean;
  loading: boolean;
  reload(): void;
}) {
  const [dialog, setDialog] = useState<{ baseline: ReturnType<typeof observed>; current: ProjectIconOverride | null; rebase: boolean; reloadSource: ProjectScopeCatalog | null } | null>(null);
  const [imageDialog, setImageDialog] = useState<{ baseline: ReturnType<typeof observed>; input: ProjectImagePickerScope; projectName: string } | null>(null);
  const [menu, setMenu] = useState<{ x: number; y: number; trigger: HTMLElement } | null>(null);
  const closingByTrigger = useRef(false);
  const [saving, setSaving] = useState(false);
  const [committed, setCommitted] = useState<{ source: ProjectScopeCatalog; projects: Project[] } | null>(null);
  const mounted = useRef(true);
  const pending = useRef(false);
  const putProject = useWorkspace((state) => state.putProject);
  const projects = useWorkspace((state) => state.projects.data);
  const pushToast = useUi((state) => state.pushToast);
  const writable = !disabled && members.length > 0 && members.every(hasRevision);
  useLayoutEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  useLayoutEffect(() => {
    if (!writable) return;
    setDialog((previous) => previous?.rebase && previous.reloadSource !== null && previous.reloadSource !== catalog
      ? { ...previous, baseline: observed(catalog, members), rebase: false, reloadSource: null } : previous);
  }, [catalog, members, writable]);
  const candidates = [...(committed?.projects ?? []), ...(projects ?? [])];
  const shown = members.map((member) => newestIconMetadata(member, candidates));
  const current = shown[0];
  const icon = current?.project_icon ?? null;
  const description = "Emoji, an icon or your own image";
  // The native dialog lives in the desktop app; a browser on a plain server has none.
  const shell = useAsync("project-icon-shell", (signal) => api.shell(signal), { keep: true });
  const desktop = shell.data?.attached === true;
  const representative = projects?.find((project) => project.id === members[0]?.project_id);
  const preview = representative && current ? { ...representative, project_icon: current.project_icon, favicon_path: current.favicon_path, metadata_revision: current.metadata_revision } : representative;
  const change = async (next: ProjectIconOverride | null, baseline: ReturnType<typeof observed>) => {
    if (!writable || pending.current) return;
    pending.current = true; setSaving(true);
    let refresh = false;
    try {
      const rows = await api.changeProjectIcon({ scope: query, membership_version: baseline.membership, expected_revisions: baseline.revisions, icon: next });
      if (mounted.current) {
        for (const project of rows) putProject(project);
        setCommitted({ source: catalog, projects: rows });
        refresh = true;
      }
    } catch (error) {
      if (mounted.current && toFailure(error).status === 409) {
        setDialog((previous) => previous ? { ...previous, rebase: true, reloadSource: null } : previous);
      }
      throw error;
    } finally {
      pending.current = false;
      if (mounted.current) setSaving(false);
      // Read failure is independent of a known committed metadata change.
      if (refresh && mounted.current) reload();
    }
  };
  const chooseFromComputer = async () => {
    if (!writable || pending.current) return;
    const baseline = observed(catalog, members);
    pending.current = true; setSaving(true);
    let refresh = false;
    try {
      const rows = await api.chooseProjectImage({ scope: query, membership_version: baseline.membership, expected_revisions: baseline.revisions });
      if (rows && mounted.current) {
        for (const project of rows) { invalidateProjectImages(project.id); putProject(project); }
        setCommitted({ source: catalog, projects: rows });
        refresh = true;
      }
    } catch (error) {
      if (mounted.current) {
        pushToast(toFailure(error).message);
        if (toFailure(error).status === 409) refresh = true;
      }
    } finally {
      pending.current = false;
      if (mounted.current) setSaving(false);
      if (refresh && mounted.current) reload();
    }
  };
  const changeImage = async (path: string, selection: NonNullable<typeof imageDialog>) => {
    if (pending.current) return;
    pending.current = true; setSaving(true);
    let refresh = false;
    try {
      const rows = await api.changeProjectImage({ scope: selection.input.scope, membership_version: selection.baseline.membership,
        expected_revisions: selection.baseline.revisions, path });
      if (mounted.current) {
        for (const project of rows) { invalidateProjectImages(project.id); putProject(project); }
        setCommitted({ source: catalog, projects: rows });
        refresh = true;
      }
    } catch (error) {
      if (mounted.current) {
        pushToast(toFailure(error).message);
        if (toFailure(error).status === 409) refresh = true;
      }
    } finally {
      pending.current = false;
      if (mounted.current) setSaving(false);
      if (refresh && mounted.current) reload();
    }
  };
  return <>
    <SettingRow title="Project icon" description={description} actions={shown.some((member) => member.project_icon || member.favicon_path) ?
      <div className="setting-inheritance-actions">
        <IconButton label="Reset project icon" disabled={!writable || saving} onClick={() => {
          void change(null, observed(catalog, members)).catch((error: unknown) => { if (mounted.current) pushToast(toFailure(error).message); });
        }}><RotateCcw size={12} aria-hidden /></IconButton>
      </div> : undefined}>
      <div className="project-icon-control"><ProjectBadge name={projectName} project={preview} />
        <Button
          small
          aria-haspopup="menu"
          aria-expanded={menu !== null}
          disabled={!writable || saving}
          icon={<ChevronDown size={13} aria-hidden />}
          onPointerDown={() => {
            closingByTrigger.current = menu !== null;
          }}
          onClick={(event) => {
            if (closingByTrigger.current) {
              closingByTrigger.current = false;
              return;
            }
            const trigger = event.currentTarget;
            const box = trigger.getBoundingClientRect();
            setMenu((previous) => (previous ? null : { x: box.left, y: box.bottom + 4, trigger }));
          }}
        >
          Change icon…
        </Button>
      </div>
    </SettingRow>
    <Presence>
      {menu ? (
        <Menu
          x={menu.x}
          y={menu.y}
          trigger={menu.trigger}
          label="Change project icon"
          onClose={() => setMenu(null)}
          items={[
            {
              label: "Icon, emoji, or monogram…",
              onSelect: () => setDialog({ baseline: observed(catalog, members), current: icon, rebase: false, reloadSource: null }),
            },
            {
              label: "Image from project…",
              disabled: !members[0]?.path,
              onSelect: () => {
                const member = members[0];
                if (!member?.path) return;
                const baseline = observed(catalog, members);
                setImageDialog({ baseline, projectName, input: { scope: query, membership_version: baseline.membership, project_id: member.project_id, project_path: member.path } });
              },
            },
            ...(desktop ? [{
              label: "Image from computer…",
              onSelect: () => { void chooseFromComputer(); },
            }] : []),
          ]}
        />
      ) : null}
    </Presence>
    <Presence>{imageDialog ? <ProjectImagePicker input={imageDialog.input} projectName={imageDialog.projectName} onClose={() => setImageDialog(null)} onSelect={(path) => {
      const selection = imageDialog;
      setImageDialog(null);
      void changeImage(path, selection);
    }} /> : null}</Presence>
    {dialog ? <ProjectIconPicker current={dialog.current} projectName={projectName} disabled={!writable || dialog.rebase}
      onClose={() => setDialog(null)} reloadPending={loading} onReload={dialog.rebase ? () => {
        setDialog((previous) => previous ? { ...previous, reloadSource: catalog } : previous);
        reload();
      } : undefined} onSave={(next) => change(next, dialog.baseline)} /> : null}
  </>;
}
