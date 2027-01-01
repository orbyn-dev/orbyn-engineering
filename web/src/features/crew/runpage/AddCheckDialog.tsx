import { useEffect, useId, useLayoutEffect, useRef, useState, type ChangeEvent } from "react";
import type { AddTaskCheckBody } from "../../../generated/AddTaskCheckBody";
import type { CheckKind } from "../../../generated/CheckKind";
import type { FlowRunAddedCheck } from "../../../generated/FlowRunAddedCheck";
import { toFailure } from "../../../lib/useAsync";
import { Dialog } from "../../../ui/Dialog";
import { Button, Field } from "../../../ui/controls";
import { NativeSelect, type NativeSelectOption } from "../../../ui/native";
import { flowApi } from "../flow/live/api";
import { FieldValidationError, parseOptionalInt, revealFieldInDialogBody, type CheckFieldKey } from "./add-check/addCheckFocus";
import { BUDGET_METRICS, BUDGET_METRIC_OPTIONS, CHECK_KINDS, IMPACT_OPTIONS, isNamedKind, isPageKind, isRunKind, type AuditImpact } from "./add-check/checkKindOptions";
import "./runpage.css";

interface Props {
  taskId: string;
  title?: string;
  onSaved(check: FlowRunAddedCheck): void;
  onClose(): void;
}

/**
 * Single-confirmation modal to save a new persistent check definition on a closed task (`orbyn-designs#894`).
 * Never calls `/rerun-checks` or `/prove-head`.
 */
export function AddCheckDialog({ taskId, title = "Add check", onSaved, onClose }: Props) {
  const [kind, setKind] = useState<CheckKind>("command");
  const [proves, setProves] = useState("");
  const [doesNotProve, setDoesNotProve] = useState("");
  const [runCommand, setRunCommand] = useState("");
  const [expectExit, setExpectExit] = useState("");
  const [onlyPatterns, setOnlyPatterns] = useState("");
  const [maxFiles, setMaxFiles] = useState("");
  const [maxLines, setMaxLines] = useState("");
  const [schemaPath, setSchemaPath] = useState("");
  const [instancePath, setInstancePath] = useState("");
  const [url, setUrl] = useState("http://127.0.0.1:3000/");
  const [expectStatus, setExpectStatus] = useState("200");
  const [serveCommand, setServeCommand] = useState("");
  const [screenshot, setScreenshot] = useState(false);
  const [impact, setImpact] = useState<AuditImpact>("");
  const [frame, setFrame] = useState("");
  const [baseline, setBaseline] = useState("");
  const [tolerancePermille, setTolerancePermille] = useState("");
  const [metric, setMetric] = useState<(typeof BUDGET_METRICS)[number]>("total_bytes");
  const [budgetMax, setBudgetMax] = useState("100000");
  const [namedName, setNamedName] = useState("");
  const [namedNote, setNamedNote] = useState("");
  const [busy, setBusy] = useState(false);
  const [errorState, setErrorState] = useState<{ message: string; field: CheckFieldKey | null; attempt: number } | null>(null);
  const attemptRef = useRef(0);
  const submittingRef = useRef(false);
  const mountedRef = useRef(true);
  const activeTaskIdRef = useRef(taskId);
  activeTaskIdRef.current = taskId;
  const restoreSaveFocusRef = useRef(false);
  const saveBtnRef = useRef<HTMLButtonElement | null>(null);
  const fieldRefs = useRef<Partial<Record<CheckFieldKey, HTMLInputElement | null>>>({});
  const errorId = useId();
  const error = errorState?.message ?? null;
  const invalidField = errorState?.field ?? null;

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  useLayoutEffect(() => {
    if (errorState?.field) {
      restoreSaveFocusRef.current = false;
      const target = fieldRefs.current[errorState.field];
      if (target?.isConnected) {
        target.focus({ preventScroll: true });
        revealFieldInDialogBody(target);
      }
      return;
    }
    if (!busy && restoreSaveFocusRef.current) {
      restoreSaveFocusRef.current = false;
      const saveBtn = saveBtnRef.current;
      const active = document.activeElement;
      const dialogEl = saveBtn?.closest("dialog") ?? null;
      if (saveBtn?.isConnected && !saveBtn.disabled && (!active || active === document.body || active === document.documentElement || active === dialogEl || active === saveBtn)) {
        saveBtn.focus({ preventScroll: true });
      }
    }
  }, [busy, errorState?.attempt, errorState?.field]);

  const isLocked = (): boolean => submittingRef.current || busy;

  const bindField = (key: CheckFieldKey | null, props: { id: string; "aria-describedby"?: string; "aria-invalid"?: boolean }, setter: (v: string) => void) => {
    const invalid = key !== null && invalidField === key;
    return {
      ...props,
      ref: key ? (el: HTMLInputElement | null) => { fieldRefs.current[key] = el; } : undefined,
      // Lock text inputs via readOnly while saving so pending edits cannot be discarded and deliberate focus stays valid.
      readOnly: busy,
      "aria-invalid": invalid ? true : undefined,
      "aria-describedby": invalid ? [props["aria-describedby"], errorId].filter(Boolean).join(" ") : props["aria-describedby"],
      onChange: (event: ChangeEvent<HTMLInputElement>) => {
        if (isLocked()) return;
        setter(event.target.value);
        if (key) setErrorState((prev) => (prev && prev.field === key ? { ...prev, field: null } : prev));
      },
    };
  };

  const bindSelect = <T extends string>(
    props: { id: string; "aria-describedby"?: string; "aria-invalid"?: boolean },
    options: readonly NativeSelectOption[],
    value: T,
    onPick: (next: T) => void,
  ) => ({
    ...props,
    options,
    value,
    ariaDisabled: busy,
    "aria-busy": busy || undefined,
    onChange: (next: string) => { if (!isLocked()) onPick(next as T); },
  });

  const buildParams = (): AddTaskCheckBody["params"] => {
    if (isRunKind(kind)) {
      const cmd = runCommand.trim();
      if (cmd === "") throw new FieldValidationError("runCommand", "Command is required.");
      const exitCode = parseOptionalInt(expectExit, "Expected exit code", "expectExit", 0);
      return exitCode !== undefined ? { run: cmd, expect_exit: exitCode } : { run: cmd };
    }
    if (kind === "file_scope") {
      const only = onlyPatterns
        .split(/[\n,]/)
        .map((part) => part.trim())
        .filter((part) => part !== "");
      if (only.length === 0) throw new FieldValidationError("onlyPatterns", "Enter at least one path pattern.");
      return { only };
    }
    if (kind === "diff_size") {
      const files = parseOptionalInt(maxFiles, "Max files", "maxFiles", 1);
      const lines = parseOptionalInt(maxLines, "Max lines", "maxLines", 1);
      if (files === undefined && lines === undefined) {
        throw new FieldValidationError("maxFiles", "Set max files or max lines.");
      }
      const out: Record<string, number> = {};
      if (files !== undefined) out.max_files = files;
      if (lines !== undefined) out.max_lines = lines;
      return out;
    }
    if (kind === "schema") {
      const s = schemaPath.trim();
      if (s === "") throw new FieldValidationError("schemaPath", "Schema path is required.");
      const i = instancePath.trim();
      if (i === "") throw new FieldValidationError("instancePath", "Instance path is required.");
      return { schema: s, instance: i };
    }
    if (kind === "http_probe") {
      const target = url.trim();
      if (target === "") throw new FieldValidationError("url", "Loopback URL is required.");
      const status = parseOptionalInt(expectStatus, "Expected status", "expectStatus", 100);
      if (status === undefined || status > 599) {
        throw new FieldValidationError("expectStatus", "Expected status must be between 100 and 599.");
      }
      return { url: target, expect_status: status };
    }
    if (kind === "preview") {
      const serve = serveCommand.trim();
      if (serve === "") throw new FieldValidationError("serveCommand", "Serve command is required.");
      const target = url.trim();
      if (target === "") throw new FieldValidationError("url", "Loopback URL is required.");
      return screenshot ? { serve, url: target, screenshot: true } : { serve, url: target };
    }
    if (isPageKind(kind)) {
      const target = url.trim();
      if (target === "") throw new FieldValidationError("url", "Loopback URL is required.");
      const out: Record<string, string | boolean> = { url: target };
      if (screenshot) out.screenshot = true;
      if (kind === "accessibility_audit" && impact !== "") out.impact = impact;
      return out;
    }
    if (kind === "visual_compare") {
      const serve = serveCommand.trim();
      if (serve === "") throw new FieldValidationError("serveCommand", "Serve command is required.");
      const target = url.trim();
      if (target === "") throw new FieldValidationError("url", "Loopback URL is required.");
      const f = frame.trim();
      if (f === "") throw new FieldValidationError("frame", "Frame name is required.");
      const b = baseline.trim();
      if (b === "") throw new FieldValidationError("baseline", "Baseline PNG path is required.");
      const tol = parseOptionalInt(tolerancePermille, "Tolerance", "tolerancePermille", 0);
      return tol !== undefined
        ? { frame: f, baseline: b, serve, url: target, tolerance_permille: tol }
        : { frame: f, baseline: b, serve, url: target };
    }
    if (kind === "performance_budget") {
      const serve = serveCommand.trim();
      if (serve === "") throw new FieldValidationError("serveCommand", "Serve command is required.");
      const target = url.trim();
      if (target === "") throw new FieldValidationError("url", "Loopback URL is required.");
      const max = parseOptionalInt(budgetMax, "Max value", "budgetMax", 1);
      if (max === undefined) throw new FieldValidationError("budgetMax", "Max value must be at least 1.");
      return { serve, url: target, metric, max };
    }
    if (isNamedKind(kind)) {
      const out: Record<string, string> = {};
      if (namedName.trim() !== "") out.name = namedName.trim();
      if (namedNote.trim() !== "") out.note = namedNote.trim();
      return out;
    }
    return {};
  };

  const failValidation = (field: CheckFieldKey | null, message: string) => {
    attemptRef.current += 1;
    setErrorState({ message, field, attempt: attemptRef.current });
  };

  const submit = async () => {
    if (submittingRef.current || busy) return;
    restoreSaveFocusRef.current = false;
    const trimmedProves = proves.trim();
    if (trimmedProves === "") {
      failValidation("proves", "Describe what this check should prove.");
      return;
    }
    let params: AddTaskCheckBody["params"];
    try {
      params = buildParams();
    } catch (validationError) {
      failValidation(
        validationError instanceof FieldValidationError ? validationError.field : null,
        validationError instanceof Error ? validationError.message : "Invalid check parameters.",
      );
      return;
    }
    const body: AddTaskCheckBody = {
      kind,
      proves: trimmedProves,
      does_not_prove: doesNotProve.trim() !== "" ? doesNotProve.trim() : null,
      params,
    };
    const requestTaskId = taskId;
    submittingRef.current = true;
    setBusy(true);
    setErrorState(null);
    try {
      const saved = await flowApi.addTaskCheck(requestTaskId, body);
      if (!mountedRef.current) return;
      if (activeTaskIdRef.current === requestTaskId) onSaved(saved);
      else { submittingRef.current = false; setBusy(false); }
    } catch (failure) {
      if (!mountedRef.current) return;
      if (activeTaskIdRef.current === requestTaskId) {
        restoreSaveFocusRef.current = true;
        failValidation(null, toFailure(failure).message);
      }
      setBusy(false);
      submittingRef.current = false;
    }
  };

  const handleClose = () => {
    if (isLocked()) return;
    onClose();
  };

  return (
    <Dialog
      title={title}
      className="rp-dialog"
      busy={busy}
      onClose={handleClose}
      footer={
        <>
          {error ? (
            <p id={errorId} className="rp-verify-bad rp-dialog-error" role="alert">
              {error}
            </p>
          ) : null}
          <Button onClick={handleClose} disabled={busy}>
            Cancel
          </Button>
          <Button ref={saveBtnRef} tone="primary" busy={busy} onClick={() => void submit()}>
            Save check
          </Button>
        </>
      }
    >
      <div className="rp-add-check-form">
        <Field label="What should it prove?">
          {(props) => (
            <input
              {...bindField("proves", props, setProves)}
              type="text"
              data-dialog-focus
              value={proves}
              placeholder="e.g. Rejects external redirect targets in next"
            />
          )}
        </Field>
        <Field label="Check kind">
          {(props) => (
            <NativeSelect
              {...bindSelect(props, CHECK_KINDS, kind, (next) => {
                setKind(next);
                restoreSaveFocusRef.current = false;
                setErrorState(null);
              })}
            />
          )}
        </Field>

        {isRunKind(kind) ? (
          <div className="rp-add-check-row">
            <Field label="Command">
              {(props) => (
                <input
                  {...bindField("runCommand", props, setRunCommand)}
                  type="text"
                  value={runCommand}
                  placeholder="e.g. npm test"
                />
              )}
            </Field>
            <Field label="Expected exit code (optional)">
              {(props) => (
                <input
                  {...bindField("expectExit", props, setExpectExit)}
                  type="number"
                  min={0}
                  value={expectExit}
                  placeholder="0"
                />
              )}
            </Field>
          </div>
        ) : null}

        {kind === "file_scope" ? (
          <Field label="Allowed path patterns" hint="Comma-separated repository paths or dir/** globs">
            {(props) => (
              <input
                {...bindField("onlyPatterns", props, setOnlyPatterns)}
                type="text"
                value={onlyPatterns}
                placeholder="src/**, tests/**"
              />
            )}
          </Field>
        ) : null}

        {kind === "diff_size" ? (
          <div className="rp-add-check-row">
            <Field label="Max files (optional)">
              {(props) => (
                <input
                  {...bindField("maxFiles", props, setMaxFiles)}
                  type="number"
                  min={1}
                  value={maxFiles}
                />
              )}
            </Field>
            <Field label="Max lines (optional)">
              {(props) => (
                <input
                  {...bindField("maxLines", props, setMaxLines)}
                  type="number"
                  min={1}
                  value={maxLines}
                />
              )}
            </Field>
          </div>
        ) : null}

        {kind === "schema" ? (
          <div className="rp-add-check-row">
            <Field label="Schema path">
              {(props) => (
                <input
                  {...bindField("schemaPath", props, setSchemaPath)}
                  type="text"
                  value={schemaPath}
                  placeholder="schemas/check.json"
                />
              )}
            </Field>
            <Field label="Instance path">
              {(props) => (
                <input
                  {...bindField("instancePath", props, setInstancePath)}
                  type="text"
                  value={instancePath}
                  placeholder="fixtures/sample.json"
                />
              )}
            </Field>
          </div>
        ) : null}

        {kind === "http_probe" ? (
          <div className="rp-add-check-row">
            <Field label="Loopback URL">
              {(props) => (
                <input
                  {...bindField("url", props, setUrl)}
                  type="text"
                  value={url}
                />
              )}
            </Field>
            <Field label="Expected status">
              {(props) => (
                <input
                  {...bindField("expectStatus", props, setExpectStatus)}
                  type="number"
                  min={100}
                  max={599}
                  value={expectStatus}
                />
              )}
            </Field>
          </div>
        ) : null}

        {kind === "preview" || kind === "visual_compare" || kind === "performance_budget" ? (
          <div className="rp-add-check-row">
            <Field label="Serve command">
              {(props) => (
                <input
                  {...bindField("serveCommand", props, setServeCommand)}
                  type="text"
                  value={serveCommand}
                  placeholder="npm run preview"
                />
              )}
            </Field>
            <Field label="Loopback URL">
              {(props) => (
                <input
                  {...bindField("url", props, setUrl)}
                  type="text"
                  value={url}
                />
              )}
            </Field>
          </div>
        ) : null}

        {isPageKind(kind) ? (
          <>
            <Field label="Loopback URL">
              {(props) => (
                <input
                  {...bindField("url", props, setUrl)}
                  type="text"
                  value={url}
                />
              )}
            </Field>
            {kind === "accessibility_audit" ? (
              <Field label="Minimum impact">
                {(props) => <NativeSelect {...bindSelect(props, IMPACT_OPTIONS, impact, setImpact)} />}
              </Field>
            ) : null}
          </>
        ) : null}

        {kind === "preview" || isPageKind(kind) ? (
          <label className="rp-add-check-inline">
            <input
              type="checkbox"
              checked={screenshot}
              disabled={busy}
              onChange={(event) => {
                if (isLocked()) return;
                setScreenshot(event.target.checked);
              }}
            />
            Capture screenshot
          </label>
        ) : null}

        {kind === "visual_compare" ? (
          <div className="rp-add-check-row">
            <Field label="Frame name">
              {(props) => (
                <input
                  {...bindField("frame", props, setFrame)}
                  type="text"
                  value={frame}
                  placeholder="login-page"
                />
              )}
            </Field>
            <Field label="Baseline PNG path">
              {(props) => (
                <input
                  {...bindField("baseline", props, setBaseline)}
                  type="text"
                  value={baseline}
                  placeholder="tests/baselines/login.png"
                />
              )}
            </Field>
            <Field label="Tolerance (permille, optional)">
              {(props) => (
                <input
                  {...bindField("tolerancePermille", props, setTolerancePermille)}
                  type="number"
                  min={0}
                  max={1}
                  value={tolerancePermille}
                  placeholder="1"
                />
              )}
            </Field>
          </div>
        ) : null}

        {kind === "performance_budget" ? (
          <div className="rp-add-check-row">
            <Field label="Metric">
              {(props) => <NativeSelect {...bindSelect(props, BUDGET_METRIC_OPTIONS, metric, setMetric)} />}
            </Field>
            <Field label="Max value">
              {(props) => (
                <input
                  {...bindField("budgetMax", props, setBudgetMax)}
                  type="number"
                  min={1}
                  value={budgetMax}
                />
              )}
            </Field>
          </div>
        ) : null}

        {isNamedKind(kind) ? (
          <div className="rp-add-check-row">
            <Field label="Check name (optional)">
              {(props) => <input {...bindField(null, props, setNamedName)} type="text" value={namedName} />}
            </Field>
            <Field label="Note (optional)">
              {(props) => <input {...bindField(null, props, setNamedNote)} type="text" value={namedNote} />}
            </Field>
          </div>
        ) : null}

        {kind === "secret_scan" || kind === "licence_scan" ? (
          <p className="rp-muted">No extra parameters required for this check kind.</p>
        ) : null}

        <Field label="What does it not prove? (optional)">
          {(props) => (
            <input {...bindField(null, props, setDoesNotProve)} type="text" value={doesNotProve} placeholder="Optional scope limitation" />
          )}
        </Field>

        <p className="rp-muted">Saves this persistent check definition without re-running the closed task.</p>
      </div>
    </Dialog>
  );
}
