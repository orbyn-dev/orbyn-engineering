import { useEffect, useRef, useState } from "react";
import type { Project } from "../../../api/types";
import type { ProjectIconOverride } from "../../../generated/ProjectIconOverride";
import { toFailure } from "../../../lib/useAsync";
import { routeHref } from "../../../product/state/route";
import { ProjectIconPicker } from "../../../product/ui/ProjectIconPicker";
import { ProjectIconVisual } from "../../../product/ui/ProjectIconVisual";
import { NativeButton } from "../../../ui/native";
import { Dialog } from "../../../ui/Dialog";
import type { RepoRow } from "../../repos";
import { api } from "../api";
import { dropTrailingSlash, expandHome } from "./pathInput";
import { PUBLISH_OFFERED, primaryRepoOf, useGitHubSignedIn, writeNewProjectIcon } from "./newProjectCreation";
import "../addProject.css";

const FIELD_ID = "add-project-new-field";
const ERROR_ID = `${FIELD_ID}-error`;

/** The icon's name as the row says it, while the icon itself draws beside it. */
function iconLabel(icon: ProjectIconOverride): string {
  if (icon.kind === "emoji") return icon.emoji;
  if (icon.kind === "monogram") return icon.text;
  return icon.name.split("-").map((word) => word.charAt(0).toUpperCase() + word.slice(1)).join(" ");
}

/**
 * The New project dialog. The icon and the private-publish choice belong to this dialog only, not to Clone. A chosen icon is
 * staged here and written after the project exists; a checked publish opens the existing Publish dialog on its repository step
 * and never publishes by itself. When a write after the create fails, the project is already real: it is added exactly as a
 * created project is, and this dialog stays to say what failed (and for the Publish repo read, to say where to publish later
 * and why it could not open) until Done leaves the flow.
 */
export function NewProjectDialog({ base, home, onCancel, onAdd, onFinish, onDone, onPublish }: {
  base: string | null;
  home: string | null;
  onCancel(): void;
  /** Adds the project to the workspace, without leaving the flow. */
  onAdd(project: Project): void;
  /** Adds the project and leaves the flow as Create project always has. */
  onFinish(project: Project): void;
  /** Leaves the flow for a project added earlier, when a failure kept the dialog open. */
  onDone(project: Project): void;
  /** Adds the project, then opens Publish on its primary repository. */
  onPublish(project: Project, repo: RepoRow): void;
}) {
  const [name, setName] = useState("");
  const [icon, setIcon] = useState<ProjectIconOverride | null>(null);
  const [publish, setPublish] = useState(false);
  const [picker, setPicker] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [created, setCreated] = useState<{ project: Project; message: string; alert: boolean } | null>(null);
  const signedIn = useGitHubSignedIn();
  const mounted = useRef(true);
  const running = useRef(false);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const create = async () => {
    const text = name.trim();
    if (!text || running.current || created !== null) return;
    running.current = true;
    setBusy(true);
    setError(null);
    // With a base directory chosen the folder is made there; without one the service picks.
    const path = base && home ? `${dropTrailingSlash(expandHome(base, home))}/${text}` : undefined;
    let project: Project;
    try {
      project = await api.createProject(text, path);
    } catch (failure) {
      running.current = false;
      if (!mounted.current) return;
      setError(toFailure(failure).message);
      setBusy(false);
      return;
    }
    let shown = project;
    let iconFailure: string | null = null;
    if (icon !== null) {
      try {
        shown = await writeNewProjectIcon(project, icon);
      } catch (failure) {
        iconFailure = toFailure(failure).message;
      }
    }
    if (!mounted.current) return;
    if (iconFailure !== null) {
      // The project exists; only its icon did not take. Add it exactly as finish does and keep the failure readable here.
      onAdd(shown);
      setCreated({ project: shown, message: `The project was created, but its icon could not be saved. ${iconFailure}`, alert: true });
      running.current = false;
      setBusy(false);
      return;
    }
    if (publish) {
      try {
        const repo = await primaryRepoOf(shown.id);
        if (!mounted.current) return;
        running.current = false;
        setBusy(false);
        onPublish(shown, repo);
        return;
      } catch (failure) {
        if (!mounted.current) return;
        onAdd(shown);
        setCreated({
          project: shown,
          message: `The project was created. Publish it later from Repositories. ${toFailure(failure).message}`,
          alert: false,
        });
        running.current = false;
        setBusy(false);
        return;
      }
    }
    running.current = false;
    setBusy(false);
    onFinish(shown);
  };

  const done = () => {
    if (created !== null) onDone(created.project);
  };
  const close = () => {
    if (created !== null) done();
    else onCancel();
  };

  return (
    <>
      <Dialog
        title="New project"
        onClose={close}
        busy={busy}
        className="add-project-dialog"
        footer={created !== null ? (
          <NativeButton variant="primary" data-dialog-focus onClick={done}>Done</NativeButton>
        ) : (
          <>
            <NativeButton onClick={onCancel} disabled={busy}>Cancel</NativeButton>
            <NativeButton variant="primary" busy={busy} disabled={!name.trim()} onClick={() => void create()}>
              {publish ? "Create and publish…" : "Create project"}
            </NativeButton>
          </>
        )}
      >
        <form
          className="add-project-form"
          onSubmit={(event) => {
            event.preventDefault();
            void create();
          }}
        >
          <label htmlFor={FIELD_ID}>Name</label>
          <input
            id={FIELD_ID}
            className="dialog-field"
            data-dialog-focus
            value={name}
            disabled={busy || created !== null}
            autoComplete="off"
            spellCheck={false}
            autoCapitalize="off"
            autoCorrect="off"
            aria-invalid={error ? true : undefined}
            aria-describedby={error ? ERROR_ID : undefined}
            onChange={(event) => {
              setName(event.target.value);
              if (error !== null) setError(null);
            }}
          />
          {error ? (
            <p id={ERROR_ID} className="field-error" role="alert">
              {error}
            </p>
          ) : null}
          {created !== null ? (
            created.alert ? <p className="field-error" role="alert">{created.message}</p>
              : <p className="add-project-note" role="status">{created.message}</p>
          ) : (
            <>
              {base ? (
                <span className="add-project-note">
                  Created in <span className="mono">{base}</span>, your base directory.{" "}
                  <a
                    className="add-project-link"
                    href={routeHref({ name: "settings", section: "general" })}
                    aria-disabled={busy || undefined}
                    onClick={(event) => {
                      if (busy) {
                        event.preventDefault();
                        return;
                      }
                      onCancel();
                    }}
                  >
                    Change
                  </a>
                </span>
              ) : null}
              <div className="add-project-row">
                <span className="add-project-row-label">Icon</span>
                <span className="add-project-row-control">
                  {icon ? <ProjectIconVisual icon={icon} size={16} /> : null}
                  <span className="add-project-icon-name">{icon ? iconLabel(icon) : "Automatic"}</span>
                  <NativeButton size="sm" disabled={busy} aria-label={icon ? "Change project icon" : "Choose project icon"} onClick={() => setPicker(true)}>
                    {icon ? "Change" : "Choose"}
                  </NativeButton>
                </span>
              </div>
              {PUBLISH_OFFERED && signedIn ? (
                <label className="check add-project-publish">
                  <input type="checkbox" checked={publish} disabled={busy} onChange={(event) => setPublish(event.target.checked)} />
                  Publish to GitHub as a private repository
                </label>
              ) : null}
              <span className="add-project-note">Creates a folder with a README and a first commit, so worktrees work.</span>
            </>
          )}
        </form>
      </Dialog>
      {picker ? (
        <ProjectIconPicker
          current={icon}
          projectName={name.trim() || "Project"}
          disabled={busy || created !== null}
          onClose={() => setPicker(false)}
          onSave={async (next) => {
            setIcon(next);
          }}
        />
      ) : null}
    </>
  );
}
