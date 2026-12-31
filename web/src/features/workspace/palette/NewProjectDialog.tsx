import { useEffect, useLayoutEffect, useRef, useState } from "react";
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

function canFocusButton(button: HTMLButtonElement | null): button is HTMLButtonElement {
  return Boolean(button && button.isConnected && !button.disabled && !button.closest("[inert], [hidden]"));
}

function isFocusDropped(active: Element | null): boolean {
  return !active || active === document.body || active === document.documentElement || !active.isConnected;
}

/**
 * Moves focus to Done when creation transitions to its post-creation completion or warning state
 * and the original form actions unmount, surviving Chromium's pre-removal blur while never
 * stealing focus if the user deliberately moved outside the dialog.
 */
function useCompletionFocus(hasCreated: boolean) {
  const formRef = useRef<HTMLFormElement>(null);
  const doneRef = useRef<HTMLButtonElement>(null);
  const dialogOwnedFocusRef = useRef(false);
  const blurPendingTargetRef = useRef<Element | null>(null);
  const blurCheckSeqRef = useRef(0);
  const windowBlurredRef = useRef(false);
  const insidePointerActiveRef = useRef(false);
  const wasCreatedRef = useRef(false);

  const dialog = formRef.current?.closest("dialog") ?? doneRef.current?.closest("dialog") ?? null;
  const pendingBlurTarget = blurPendingTargetRef.current;
  if (
    !wasCreatedRef.current &&
    pendingBlurTarget &&
    pendingBlurTarget.isConnected &&
    !pendingBlurTarget.matches(":disabled") &&
    !windowBlurredRef.current &&
    document.activeElement !== pendingBlurTarget &&
    !(document.activeElement instanceof Node && dialog?.contains(document.activeElement))
  ) {
    dialogOwnedFocusRef.current = false;
    blurPendingTargetRef.current = null;
  }

  useLayoutEffect(() => {
    const currentDialog = formRef.current?.closest("dialog") ?? doneRef.current?.closest("dialog") ?? null;
    const wasCreated = wasCreatedRef.current;
    wasCreatedRef.current = hasCreated;

    if (hasCreated) {
      const ownedFocusBeforeTransition = dialogOwnedFocusRef.current;
      dialogOwnedFocusRef.current = false;
      blurPendingTargetRef.current = null;
      blurCheckSeqRef.current += 1;
      windowBlurredRef.current = false;
      insidePointerActiveRef.current = false;

      if (!wasCreated) {
        const active = document.activeElement;
        const focusDropped = isFocusDropped(active);
        const activeInDialog = Boolean(active && currentDialog && currentDialog.contains(active));
        const doneButton = doneRef.current;
        if (
          canFocusButton(doneButton) &&
          active !== doneButton &&
          ((focusDropped && ownedFocusBeforeTransition) || activeInDialog)
        ) {
          doneButton.focus({ preventScroll: true });
        }
      }
      return;
    }

    if (!currentDialog) return;
    let disposed = false;
    windowBlurredRef.current = false;
    insidePointerActiveRef.current = false;
    const clearPendingBlur = () => {
      blurCheckSeqRef.current += 1;
      blurPendingTargetRef.current = null;
    };
    const active = document.activeElement;
    dialogOwnedFocusRef.current = Boolean(active && currentDialog.contains(active));

    const onWindowBlur = () => {
      windowBlurredRef.current = true;
      insidePointerActiveRef.current = false;
    };
    const onWindowFocus = () => {
      windowBlurredRef.current = false;
    };
    const onFocusIn = (event: FocusEvent) => {
      windowBlurredRef.current = false;
      insidePointerActiveRef.current = false;
      clearPendingBlur();
      const target = event.target;
      dialogOwnedFocusRef.current = target instanceof Node && currentDialog.contains(target);
    };
    const onPointerDown = (event: PointerEvent) => {
      if (event.isPrimary === false) return;
      const target = event.target;
      const inside = target instanceof Node && currentDialog.contains(target);
      if (inside) {
        if (target !== currentDialog && (event.pointerType === "touch" || event.button === 0)) {
          insidePointerActiveRef.current = true;
          clearPendingBlur();
          dialogOwnedFocusRef.current = true;
        }
        return;
      }
      if (event.button !== 0 || event.pointerType === "touch") return;
      insidePointerActiveRef.current = false;
      if (document.activeElement instanceof Node && currentDialog.contains(document.activeElement)) return;
      clearPendingBlur();
      dialogOwnedFocusRef.current = false;
    };
    const clearInsidePointer = () => {
      insidePointerActiveRef.current = false;
    };
    const onBlur = (event: FocusEvent) => {
      const target = event.target;
      const next = event.relatedTarget;
      if (next instanceof Node) {
        if (currentDialog.contains(next)) return;
        clearPendingBlur();
        dialogOwnedFocusRef.current = false;
        return;
      }
      if (insidePointerActiveRef.current || !dialogOwnedFocusRef.current || !(target instanceof Element)) return;
      if (!target.isConnected || target.matches(":disabled") || windowBlurredRef.current || document.activeElement === target) {
        return;
      }
      // Chromium emits blur on a focused control with relatedTarget=null, isConnected=true,
      // and activeElement=body right before detaching it during React commitDeletionEffects.
      // Defer clearing via microtask so unmount-triggered blur preserves ownership for
      // useLayoutEffect, while a real .blur() on a mounted enabled control clears it.
      const token = ++blurCheckSeqRef.current;
      blurPendingTargetRef.current = target;
      queueMicrotask(() => {
        if (disposed || blurCheckSeqRef.current !== token) return;
        if (blurPendingTargetRef.current === target) {
          blurPendingTargetRef.current = null;
        }
        if (
          target.isConnected &&
          !target.matches(":disabled") &&
          !windowBlurredRef.current &&
          document.activeElement !== target &&
          !(document.activeElement instanceof Node && currentDialog.contains(document.activeElement))
        ) {
          dialogOwnedFocusRef.current = false;
        }
      });
    };

    window.addEventListener("blur", onWindowBlur);
    window.addEventListener("focus", onWindowFocus);
    document.addEventListener("focusin", onFocusIn, true);
    document.addEventListener("pointerdown", onPointerDown, true);
    document.addEventListener("pointerup", clearInsidePointer, true);
    document.addEventListener("pointercancel", clearInsidePointer, true);
    document.addEventListener("click", clearInsidePointer);
    currentDialog.addEventListener("blur", onBlur, true);
    return () => {
      disposed = true;
      insidePointerActiveRef.current = false;
      clearPendingBlur();
      window.removeEventListener("blur", onWindowBlur);
      window.removeEventListener("focus", onWindowFocus);
      document.removeEventListener("focusin", onFocusIn, true);
      document.removeEventListener("pointerdown", onPointerDown, true);
      document.removeEventListener("pointerup", clearInsidePointer, true);
      document.removeEventListener("pointercancel", clearInsidePointer, true);
      document.removeEventListener("click", clearInsidePointer);
      currentDialog.removeEventListener("blur", onBlur, true);
    };
  }, [hasCreated]);

  const markButtonActivation = () => {
    if (hasCreated) return;
    blurCheckSeqRef.current += 1;
    blurPendingTargetRef.current = null;
    dialogOwnedFocusRef.current = true;
  };

  return { formRef, doneRef, markButtonActivation };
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
  const { formRef, doneRef, markButtonActivation } = useCompletionFocus(created !== null);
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
          <NativeButton ref={doneRef} variant="primary" data-dialog-focus onClick={done}>Done</NativeButton>
        ) : (
          <>
            <NativeButton onClick={onCancel} disabled={busy}>Cancel</NativeButton>
            <NativeButton
              variant="primary"
              busy={busy}
              disabled={!name.trim()}
              onClick={() => {
                markButtonActivation();
                void create();
              }}
            >
              {publish ? "Create and publish…" : "Create project"}
            </NativeButton>
          </>
        )}
      >
        <form
          ref={formRef}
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
