import {
  AlertTriangle,
  ChevronRight,
  FileSearch,
  FolderOpen,
  Loader2,
  Lock,
  ShieldAlert,
  ShieldQuestion,
  X,
} from "lucide-react";
import "../../../styles/toolcalls.css";
import "../../../styles/tools.css";
import {
  useCallback,
  useEffect,
  useId,
  useRef,
  useState,
  type DragEvent,
  type FormEvent,
} from "react";
import { ApiFailure } from "../../../api/client";
import { isAbortError } from "../../../lib/useAsync";
import { NarrowBack } from "../../../product/ui/states";
import { Button, Pill, type PillTone } from "../../../ui/controls";
import {
  hasDesktopBridge,
  inspectArtifact,
  resolveLocalArtifactPick,
  type ArtifactInspection,
  type ArtifactSigningStatus,
  type PickLocalArtifactResult,
} from "./inspectApi";
import "./inspect.css";

export interface InspectArtifactPageProps {
  /** Optional desktop file picker override (defaults to the Tauri desktop bridge when present). */
  onPickFile?: () => Promise<string | PickLocalArtifactResult | null>;
  /** Optional callback invoked after Close clears in-memory state. */
  onClose?: () => void;
}

interface InspectErrorState {
  title: string;
  detail: string;
  desktopRequired: boolean;
}

type InspectViewState =
  | { kind: "empty" }
  | { kind: "loading" }
  | { kind: "result"; data: ArtifactInspection };

const SUPPORTED_FORMATS_TEXT = "Mach-O, ELF, PE, ZIP packages";
const DESKTOP_REQUIRED_TITLE = "Requires local desktop access";
const DESKTOP_REQUIRED_DETAIL =
  "Inspect artifact reads metadata from a file on this device only. No upload fallback is available.";

/** Formats a byte count into a human-readable size alongside exact bytes when scaled. */
export function formatByteSize(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return "0 bytes";
  if (bytes < 1024) return `${bytes.toLocaleString()} bytes`;
  const units = ["KiB", "MiB", "GiB", "TiB"];
  let value = bytes;
  let unitIndex = -1;
  while (value >= 1024 && unitIndex < units.length - 1) {
    value /= 1024;
    unitIndex += 1;
  }
  const formatted = value >= 100 ? value.toFixed(0) : value.toFixed(1);
  return `${formatted} ${units[unitIndex]} (${bytes.toLocaleString()} bytes)`;
}

function signingPillTone(status: ArtifactSigningStatus): PillTone {
  switch (status) {
    case "present_unverified":
      return "warn";
    case "not_found":
      return "neutral";
    case "unknown":
      return "warn";
  }
}

function mapInspectFailure(caught: unknown): InspectErrorState {
  if (caught instanceof ApiFailure) {
    if (caught.code === "desktop_required" || (caught.status === 403 && caught.code === "person_required")) {
      return {
        title: DESKTOP_REQUIRED_TITLE,
        detail: DESKTOP_REQUIRED_DETAIL,
        desktopRequired: true,
      };
    }
    if (caught.code === "file_too_large") {
      return {
        title: "File exceeds inspection limit",
        detail: caught.message || "This file is larger than the local inspection limit.",
        desktopRequired: false,
      };
    }
    return {
      title: "Couldn’t inspect file",
      detail: caught.message || "The selected file could not be read.",
      desktopRequired: false,
    };
  }
  return {
    title: "Couldn’t inspect file",
    detail: "The selected file could not be read.",
    desktopRequired: false,
  };
}

/**
 * Local, read-only artifact metadata inspector (`t-inspect-empty` and `t-inspect`).
 * Never executes, uploads, or persists file contents or full paths.
 */
export function InspectArtifactPage({ onPickFile, onClose }: InspectArtifactPageProps) {
  const [view, setView] = useState<InspectViewState>({ kind: "empty" });
  const [error, setError] = useState<InspectErrorState | null>(null);
  const [pathInput, setPathInput] = useState("");
  const [dragging, setDragging] = useState(false);
  const [announcement, setAnnouncement] = useState("");

  const pathInputId = useId();
  const pageRef = useRef<HTMLDivElement | null>(null);
  const pathInputRef = useRef<HTMLInputElement | null>(null);
  const restoreInputFocusRef = useRef(false);
  const abortRef = useRef<AbortController | null>(null);
  const requestSeqRef = useRef(0);
  const pickingRef = useRef(false);

  const canPickWithDesktop = Boolean(onPickFile) || hasDesktopBridge();

  const abortActiveRequest = useCallback(() => {
    requestSeqRef.current += 1;
    abortRef.current?.abort();
    abortRef.current = null;
  }, []);

  useEffect(() => {
    return () => {
      abortRef.current?.abort();
      abortRef.current = null;
    };
  }, []);

  const startInspection = useCallback(
    async (rawPath: string) => {
      const candidate = rawPath.trim();
      if (!candidate) {
        setError({
          title: "Choose a file first",
          detail: "Enter a local file path or choose a file to inspect.",
          desktopRequired: false,
        });
        setAnnouncement("Choose a file first.");
        return;
      }

      abortActiveRequest();
      const seq = requestSeqRef.current;
      const controller = new AbortController();
      abortRef.current = controller;

      setError(null);
      setView({ kind: "loading" });
      setAnnouncement("Reading metadata…");

      try {
        const result = await inspectArtifact(candidate, controller.signal);
        if (requestSeqRef.current !== seq || controller.signal.aborted) return;
        abortRef.current = null;
        setPathInput("");
        setView({ kind: "result", data: result });
        setAnnouncement(`Metadata ready for ${result.basename}.`);
      } catch (caught) {
        if (requestSeqRef.current !== seq || controller.signal.aborted || isAbortError(caught)) {
          return;
        }
        abortRef.current = null;
        const mapped = mapInspectFailure(caught);
        setView({ kind: "empty" });
        setError(mapped);
        setAnnouncement(mapped.title);
      }
    },
    [abortActiveRequest],
  );

  const handleCancel = useCallback(() => {
    abortActiveRequest();
    setView({ kind: "empty" });
    setAnnouncement("Inspection cancelled.");
    queueMicrotask(() => pathInputRef.current?.focus());
  }, [abortActiveRequest]);

  const handleChooseAnother = useCallback(() => {
    abortActiveRequest();
    setView({ kind: "empty" });
    setError(null);
    setPathInput("");
    setAnnouncement("Ready to choose another file.");
    queueMicrotask(() => pathInputRef.current?.focus());
  }, [abortActiveRequest]);

  const handleClose = useCallback(() => {
    const active = document.activeElement;
    const focusInsidePage = !active || active === document.body || Boolean(pageRef.current?.contains(active));
    abortActiveRequest();
    setView({ kind: "empty" });
    setError(null);
    setPathInput("");
    setAnnouncement("Inspection closed.");
    if (onClose) {
      onClose();
    } else if (focusInsidePage) {
      restoreInputFocusRef.current = true;
    }
  }, [abortActiveRequest, onClose]);

  useEffect(() => {
    if (view.kind !== "empty" || !restoreInputFocusRef.current) return;
    restoreInputFocusRef.current = false;
    const active = document.activeElement;
    if (!active || active === document.body || Boolean(pageRef.current?.contains(active))) {
      pathInputRef.current?.focus();
    }
  }, [view.kind]);

  const handlePickFile = useCallback(async () => {
    if (pickingRef.current) return;
    if (!onPickFile && !hasDesktopBridge()) {
      setError({ title: DESKTOP_REQUIRED_TITLE, detail: DESKTOP_REQUIRED_DETAIL, desktopRequired: true });
      setAnnouncement(DESKTOP_REQUIRED_TITLE);
      queueMicrotask(() => pathInputRef.current?.focus());
      return;
    }

    pickingRef.current = true;
    const outcome = await resolveLocalArtifactPick(onPickFile).finally(() => {
      pickingRef.current = false;
    });
    if (outcome.kind === "cancelled") return;
    if (outcome.kind === "picked") {
      void startInspection(outcome.path);
      return;
    }
    const title = outcome.kind === "unavailable" ? "File picker unavailable" : "Couldn’t open file picker";
    setError({ title, detail: outcome.message, desktopRequired: outcome.kind === "unavailable" });
    setAnnouncement(`${title}. ${outcome.message}`);
    queueMicrotask(() => pathInputRef.current?.focus());
  }, [onPickFile, startInspection]);

  const handleSubmit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    void startInspection(pathInput);
  };

  const handleDragOver = (event: DragEvent<HTMLDivElement>) => {
    event.preventDefault();
    if (!dragging) setDragging(true);
  };

  const handleDragLeave = (event: DragEvent<HTMLDivElement>) => {
    if (!event.currentTarget.contains(event.relatedTarget as Node | null)) {
      setDragging(false);
    }
  };

  const handleDrop = (event: DragEvent<HTMLDivElement>) => {
    event.preventDefault();
    setDragging(false);

    const { files, items } = event.dataTransfer;
    if (items && items.length > 1) {
      setError({
        title: "Choose one file at a time",
        detail: "Inspect artifact reads a single regular file. Drop one file instead of multiple items.",
        desktopRequired: false,
      });
      setAnnouncement("Choose one file at a time.");
      return;
    }
    if (files.length > 1) {
      setError({
        title: "Choose one file at a time",
        detail: "Inspect artifact reads a single regular file. Drop one file instead of multiple items.",
        desktopRequired: false,
      });
      setAnnouncement("Choose one file at a time.");
      return;
    }

    if (items && items.length === 1) {
      const entry = (items[0] as DataTransferItem & {
        webkitGetAsEntry?: () => { isDirectory?: boolean } | null;
      }).webkitGetAsEntry?.();
      if (entry?.isDirectory) {
        setError({
          title: "Folders cannot be inspected",
          detail: "Choose a single regular file instead of a folder.",
          desktopRequired: false,
        });
        setAnnouncement("Folders cannot be inspected.");
        return;
      }
    }

    const dropped = files[0] as (File & { path?: string }) | undefined;
    if (!dropped) return;

    // Desktop shells expose the local path on dropped File objects; browsers do not.
    if (typeof dropped.path === "string" && dropped.path.trim().length > 0) {
      void startInspection(dropped.path);
      return;
    }

    setError({
      title: DESKTOP_REQUIRED_TITLE,
      detail: DESKTOP_REQUIRED_DETAIL,
      desktopRequired: true,
    });
    setAnnouncement(DESKTOP_REQUIRED_TITLE);
  };

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      if (view.kind === "loading") {
        event.preventDefault();
        handleCancel();
      } else if (view.kind === "result") {
        event.preventDefault();
        handleClose();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [handleCancel, handleClose, view.kind]);

  return (
    <div ref={pageRef} className="inspect-page">
      <div className="inspect-sheet">
        <div className="sr-only" role="status" aria-live="polite" aria-atomic="true">
          {announcement}
        </div>

        <header className="inspect-header">
          <div className="inspect-heading-group">
            <div className="inspect-title-row">
              <NarrowBack />
              <h1 id="inspect-artifact-heading" className="inspect-title" data-page-title tabIndex={-1}>
                Inspect artifact
              </h1>
            </div>
            <p className="inspect-subtitle">
              Choose one local build. Orbyn reads its metadata on this device.
            </p>
          </div>
          {view.kind === "result" ? (
            <div className="inspect-actions">
              <Button tone="secondary" small onClick={handleChooseAnother}>
                Choose another file
              </Button>
              <Button tone="quiet" small icon={<X size={14} aria-hidden />} onClick={handleClose}>
                Close
              </Button>
            </div>
          ) : null}
        </header>

        {error ? (
          <div
            className={`inspect-banner ${error.desktopRequired ? "inspect-banner-warn" : "inspect-banner-danger"}`}
            role="alert"
          >
            <AlertTriangle size={16} className="inspect-banner-icon" aria-hidden />
            <div className="inspect-banner-body">
              <p className="inspect-banner-title">{error.title}</p>
              <p className="inspect-banner-text">{error.detail}</p>
            </div>
          </div>
        ) : null}

        {view.kind === "loading" ? (
          <section className="inspect-loading" aria-busy="true" aria-label="Reading metadata">
            <div className="inspect-loading-copy">
              <Loader2 size={16} className="spin" aria-hidden />
              <span>Reading metadata…</span>
            </div>
            <Button tone="secondary" small onClick={handleCancel}>
              Cancel
            </Button>
          </section>
        ) : null}

        {view.kind !== "result" ? (
          <section className="inspect-empty" aria-label="Choose a local file">
            <p className="inspect-formats">
              <strong>Supported formats:</strong> {SUPPORTED_FORMATS_TEXT}
            </p>

            <div
              className="inspect-dropzone"
              data-dragging={dragging ? "true" : "false"}
              onDragOver={handleDragOver}
              onDragLeave={handleDragLeave}
              onDrop={handleDrop}
              aria-label="Drop one local build here"
            >
              <FileSearch size={22} className="inspect-dropzone-icon" aria-hidden />
              <p className="inspect-dropzone-title">Drop one local build here</p>
              <p className="inspect-dropzone-hint">Read-only local metadata check.</p>
              {canPickWithDesktop ? (
                <Button
                  tone="secondary"
                  small
                  icon={<FolderOpen size={14} aria-hidden />}
                  onClick={() => void handlePickFile()}
                >
                  Choose file
                </Button>
              ) : null}
            </div>

            <form className="inspect-path-form" onSubmit={handleSubmit}>
              <label htmlFor={pathInputId} className="inspect-path-label">
                Local file path
              </label>
              <div className="inspect-path-row">
                <input
                  ref={pathInputRef}
                  id={pathInputId}
                  type="text"
                  className="inspect-path-input"
                  value={pathInput}
                  onChange={(event) => setPathInput(event.target.value)}
                  placeholder="/path/to/build"
                  autoComplete="off"
                  spellCheck={false}
                />
                <Button type="submit" tone="primary">
                  Inspect file
                </Button>
              </div>
            </form>
          </section>
        ) : null}

        {view.kind === "result" ? (
          <section className="inspect-overview" aria-label="Overview">
            <div className="inspect-card">
              <div className="inspect-card-head">
                <h2 className="inspect-card-title">Overview</h2>
              </div>

              <dl className="inspect-kv-list">
                <div className="inspect-kv-row">
                  <dt className="inspect-kv-label">File</dt>
                  <dd className="inspect-kv-value">
                    <span className="inspect-filename">{view.data.basename}</span>
                  </dd>
                </div>

                <div className="inspect-kv-row">
                  <dt className="inspect-kv-label">Size</dt>
                  <dd className="inspect-kv-value">
                    <span className="inspect-kv-main">{formatByteSize(view.data.size_bytes)}</span>
                  </dd>
                </div>

                <div className="inspect-kv-row">
                  <dt className="inspect-kv-label">Format</dt>
                  <dd className="inspect-kv-value">
                    <span className="inspect-kv-main">{view.data.format}</span>
                  </dd>
                </div>

                <div className="inspect-kv-row">
                  <dt className="inspect-kv-label">Architecture</dt>
                  <dd className="inspect-kv-value">
                    <span className="inspect-kv-main">
                      {view.data.architectures.length > 0
                        ? view.data.architectures.join(", ")
                        : "Not reported"}
                    </span>
                  </dd>
                </div>

                <div className="inspect-kv-row">
                  <dt className="inspect-kv-label">Signing</dt>
                  <dd className="inspect-kv-value">
                    <span className="inspect-signing-badge">
                      <Pill tone={signingPillTone(view.data.signing.status)}>
                        {view.data.signing.status === "unknown" ? (
                          <ShieldQuestion size={12} aria-hidden />
                        ) : (
                          <ShieldAlert size={12} aria-hidden />
                        )}
                        {view.data.signing.label}
                      </Pill>
                    </span>
                    {view.data.signing.signer ? (
                      <span className="inspect-kv-main">
                        Embedded signer metadata: {view.data.signing.signer}
                      </span>
                    ) : null}
                    <p className="inspect-trust-note">
                      Signing metadata is unverified and does not imply that this file is trusted or safe.
                    </p>
                  </dd>
                </div>
              </dl>
            </div>

            {view.data.warnings.length > 0 ? (
              <div className="inspect-warnings" aria-label="Inspection warnings">
                {view.data.warnings.map((warning) => (
                  <div key={warning} className="inspect-banner inspect-banner-warn" role="note">
                    <AlertTriangle size={16} className="inspect-banner-icon" aria-hidden />
                    <div className="inspect-banner-body">
                      <p className="inspect-banner-text">{warning}</p>
                    </div>
                  </div>
                ))}
              </div>
            ) : null}

            <details className="inspect-details">
              <summary className="inspect-details-summary">
                <ChevronRight size={13} className="inspect-details-chevron" aria-hidden />
                <Lock size={13} aria-hidden />
                <span>Inspection details</span>
              </summary>
              <dl className="inspect-details-list">
                <div>
                  <dt>Scope</dt>
                  <dd>Read-only · local header metadata (basename only; full path is not retained)</dd>
                </div>
                <div>
                  <dt>Size source</dt>
                  <dd>Local filesystem metadata</dd>
                </div>
                <div>
                  <dt>Format &amp; architecture source</dt>
                  <dd>Source: {view.data.format_source}</dd>
                </div>
                <div>
                  <dt>Signing source</dt>
                  <dd>Source: {view.data.signing.source}</dd>
                </div>
                <div>
                  <dt>Read limits</dt>
                  <dd>
                    Bounded read: up to {formatByteSize(view.data.limits.read_cap_bytes)} header inspected,{" "}
                    {formatByteSize(view.data.limits.max_bytes)} file limit.
                  </dd>
                </div>
              </dl>
            </details>
          </section>
        ) : null}
      </div>
    </div>
  );
}
