import { useRef, useState } from "react";
import type { AddTaskCheckBody } from "../../../generated/AddTaskCheckBody";
import type { CheckKind } from "../../../generated/CheckKind";
import type { FlowRunAddedCheck } from "../../../generated/FlowRunAddedCheck";
import { toFailure } from "../../../lib/useAsync";
import { Dialog } from "../../../ui/Dialog";
import { Button, Field } from "../../../ui/controls";
import { flowApi } from "../flow/live/api";
import "./runpage.css";

interface Props {
  taskId: string;
  title?: string;
  onSaved(check: FlowRunAddedCheck): void;
  onClose(): void;
}

const CHECK_KINDS: readonly { value: CheckKind; label: string }[] = [
  { value: "command", label: "Command" },
  { value: "test", label: "Test" },
  { value: "lint", label: "Lint" },
  { value: "typecheck", label: "Typecheck" },
  { value: "custom_script", label: "Custom script" },
  { value: "file_scope", label: "File scope" },
  { value: "diff_size", label: "Diff size" },
  { value: "schema", label: "Schema" },
  { value: "http_probe", label: "HTTP probe" },
  { value: "preview", label: "Preview" },
  { value: "screenshot_only", label: "Screenshot only" },
  { value: "accessibility_audit", label: "Accessibility audit" },
  { value: "performance_budget", label: "Performance budget" },
  { value: "visual_compare", label: "Visual compare" },
  { value: "secret_scan", label: "Secret scan" },
  { value: "licence_scan", label: "Licence scan" },
  { value: "repo_required", label: "Repo required" },
  { value: "manual", label: "Manual" },
];

const BUDGET_METRICS = ["total_bytes", "js_bytes", "dom_nodes", "lcp_ms"] as const;
type AuditImpact = "" | "minor" | "moderate" | "serious" | "critical";

const isRunKind = (kind: CheckKind): boolean =>
  kind === "command" || kind === "test" || kind === "lint" || kind === "typecheck" || kind === "custom_script";

const isPageKind = (kind: CheckKind): boolean =>
  kind === "screenshot_only" || kind === "accessibility_audit";

const isNamedKind = (kind: CheckKind): boolean =>
  kind === "repo_required" || kind === "manual";

function parseOptionalInt(raw: string, label: string, min = 0): number | undefined {
  const trimmed = raw.trim();
  if (trimmed === "") return undefined;
  if (!/^\d+$/.test(trimmed)) throw new Error(`${label} must be a whole number.`);
  const parsed = Number(trimmed);
  if (!Number.isSafeInteger(parsed) || parsed < min) {
    throw new Error(`${label} must be at least ${min}.`);
  }
  return parsed;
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
  const [error, setError] = useState<string | null>(null);
  const submittingRef = useRef(false);

  const buildParams = (): AddTaskCheckBody["params"] => {
    if (isRunKind(kind)) {
      const cmd = runCommand.trim();
      if (cmd === "") throw new Error("Command is required.");
      const exitCode = parseOptionalInt(expectExit, "Expected exit code", 0);
      return exitCode !== undefined ? { run: cmd, expect_exit: exitCode } : { run: cmd };
    }
    if (kind === "file_scope") {
      const only = onlyPatterns
        .split(/[\n,]/)
        .map((part) => part.trim())
        .filter((part) => part !== "");
      if (only.length === 0) throw new Error("Enter at least one path pattern.");
      return { only };
    }
    if (kind === "diff_size") {
      const files = parseOptionalInt(maxFiles, "Max files", 1);
      const lines = parseOptionalInt(maxLines, "Max lines", 1);
      if (files === undefined && lines === undefined) {
        throw new Error("Set max files or max lines.");
      }
      const out: Record<string, number> = {};
      if (files !== undefined) out.max_files = files;
      if (lines !== undefined) out.max_lines = lines;
      return out;
    }
    if (kind === "schema") {
      const s = schemaPath.trim();
      const i = instancePath.trim();
      if (s === "" || i === "") throw new Error("Schema path and instance path are required.");
      return { schema: s, instance: i };
    }
    if (kind === "http_probe") {
      const target = url.trim();
      if (target === "") throw new Error("Loopback URL is required.");
      const status = parseOptionalInt(expectStatus, "Expected status", 100);
      if (status === undefined || status > 599) {
        throw new Error("Expected status must be between 100 and 599.");
      }
      return { url: target, expect_status: status };
    }
    if (kind === "preview") {
      const serve = serveCommand.trim();
      const target = url.trim();
      if (serve === "" || target === "") throw new Error("Serve command and loopback URL are required.");
      return screenshot ? { serve, url: target, screenshot: true } : { serve, url: target };
    }
    if (isPageKind(kind)) {
      const target = url.trim();
      if (target === "") throw new Error("Loopback URL is required.");
      const out: Record<string, string | boolean> = { url: target };
      if (screenshot) out.screenshot = true;
      if (kind === "accessibility_audit" && impact !== "") out.impact = impact;
      return out;
    }
    if (kind === "visual_compare") {
      const f = frame.trim();
      const b = baseline.trim();
      const serve = serveCommand.trim();
      const target = url.trim();
      if (f === "" || b === "" || serve === "" || target === "") {
        throw new Error("Frame, baseline PNG, serve command, and loopback URL are required.");
      }
      const tol = parseOptionalInt(tolerancePermille, "Tolerance", 0);
      return tol !== undefined
        ? { frame: f, baseline: b, serve, url: target, tolerance_permille: tol }
        : { frame: f, baseline: b, serve, url: target };
    }
    if (kind === "performance_budget") {
      const serve = serveCommand.trim();
      const target = url.trim();
      if (serve === "" || target === "") throw new Error("Serve command and loopback URL are required.");
      const max = parseOptionalInt(budgetMax, "Max value", 1);
      if (max === undefined) throw new Error("Max value must be at least 1.");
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

  const submit = async () => {
    if (submittingRef.current || busy) return;
    const trimmedProves = proves.trim();
    if (trimmedProves === "") {
      setError("Describe what this check should prove.");
      return;
    }
    let params: AddTaskCheckBody["params"];
    try {
      params = buildParams();
    } catch (validationError) {
      setError(validationError instanceof Error ? validationError.message : "Invalid check parameters.");
      return;
    }
    const body: AddTaskCheckBody = {
      kind,
      proves: trimmedProves,
      does_not_prove: doesNotProve.trim() !== "" ? doesNotProve.trim() : null,
      params,
    };
    submittingRef.current = true;
    setBusy(true);
    setError(null);
    try {
      const saved = await flowApi.addTaskCheck(taskId, body);
      onSaved(saved);
    } catch (failure) {
      setError(toFailure(failure).message);
      setBusy(false);
      submittingRef.current = false;
    }
  };

  return (
    <Dialog
      title={title}
      className="rp-dialog"
      busy={busy}
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose} disabled={busy}>
            Cancel
          </Button>
          <Button tone="primary" busy={busy} disabled={busy} onClick={() => void submit()}>
            Save check
          </Button>
        </>
      }
    >
      <div className="rp-add-check-form">
        <Field label="What should it prove?">
          {(props) => (
            <input
              {...props}
              type="text"
              data-dialog-focus
              value={proves}
              placeholder="e.g. Rejects external redirect targets in next"
              onChange={(event) => setProves(event.target.value)}
            />
          )}
        </Field>
        <Field label="Check kind">
          {(props) => (
            <select
              {...props}
              value={kind}
              onChange={(event) => {
                setKind(event.target.value as CheckKind);
                setError(null);
              }}
            >
              {CHECK_KINDS.map((one) => (
                <option key={one.value} value={one.value}>
                  {one.label}
                </option>
              ))}
            </select>
          )}
        </Field>

        {isRunKind(kind) ? (
          <div className="rp-add-check-row">
            <Field label="Command">
              {(props) => (
                <input
                  {...props}
                  type="text"
                  value={runCommand}
                  placeholder="e.g. npm test"
                  onChange={(event) => setRunCommand(event.target.value)}
                />
              )}
            </Field>
            <Field label="Expected exit code (optional)">
              {(props) => (
                <input
                  {...props}
                  type="number"
                  min={0}
                  value={expectExit}
                  placeholder="0"
                  onChange={(event) => setExpectExit(event.target.value)}
                />
              )}
            </Field>
          </div>
        ) : null}

        {kind === "file_scope" ? (
          <Field label="Allowed path patterns" hint="Comma-separated repository paths or dir/** globs">
            {(props) => (
              <input
                {...props}
                type="text"
                value={onlyPatterns}
                placeholder="src/**, tests/**"
                onChange={(event) => setOnlyPatterns(event.target.value)}
              />
            )}
          </Field>
        ) : null}

        {kind === "diff_size" ? (
          <div className="rp-add-check-row">
            <Field label="Max files (optional)">
              {(props) => (
                <input
                  {...props}
                  type="number"
                  min={1}
                  value={maxFiles}
                  onChange={(event) => setMaxFiles(event.target.value)}
                />
              )}
            </Field>
            <Field label="Max lines (optional)">
              {(props) => (
                <input
                  {...props}
                  type="number"
                  min={1}
                  value={maxLines}
                  onChange={(event) => setMaxLines(event.target.value)}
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
                  {...props}
                  type="text"
                  value={schemaPath}
                  placeholder="schemas/check.json"
                  onChange={(event) => setSchemaPath(event.target.value)}
                />
              )}
            </Field>
            <Field label="Instance path">
              {(props) => (
                <input
                  {...props}
                  type="text"
                  value={instancePath}
                  placeholder="fixtures/sample.json"
                  onChange={(event) => setInstancePath(event.target.value)}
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
                  {...props}
                  type="text"
                  value={url}
                  onChange={(event) => setUrl(event.target.value)}
                />
              )}
            </Field>
            <Field label="Expected status">
              {(props) => (
                <input
                  {...props}
                  type="number"
                  min={100}
                  max={599}
                  value={expectStatus}
                  onChange={(event) => setExpectStatus(event.target.value)}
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
                  {...props}
                  type="text"
                  value={serveCommand}
                  placeholder="npm run preview"
                  onChange={(event) => setServeCommand(event.target.value)}
                />
              )}
            </Field>
            <Field label="Loopback URL">
              {(props) => (
                <input
                  {...props}
                  type="text"
                  value={url}
                  onChange={(event) => setUrl(event.target.value)}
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
                  {...props}
                  type="text"
                  value={url}
                  onChange={(event) => setUrl(event.target.value)}
                />
              )}
            </Field>
            {kind === "accessibility_audit" ? (
              <Field label="Minimum impact">
                {(props) => (
                  <select
                    {...props}
                    value={impact}
                    onChange={(event) => setImpact(event.target.value as AuditImpact)}
                  >
                    <option value="">Serious (default)</option>
                    <option value="minor">Minor</option>
                    <option value="moderate">Moderate</option>
                    <option value="serious">Serious</option>
                    <option value="critical">Critical</option>
                  </select>
                )}
              </Field>
            ) : null}
          </>
        ) : null}

        {kind === "preview" || isPageKind(kind) ? (
          <label className="rp-add-check-inline">
            <input
              type="checkbox"
              checked={screenshot}
              onChange={(event) => setScreenshot(event.target.checked)}
            />
            Capture screenshot
          </label>
        ) : null}

        {kind === "visual_compare" ? (
          <div className="rp-add-check-row">
            <Field label="Frame name">
              {(props) => (
                <input
                  {...props}
                  type="text"
                  value={frame}
                  placeholder="login-page"
                  onChange={(event) => setFrame(event.target.value)}
                />
              )}
            </Field>
            <Field label="Baseline PNG path">
              {(props) => (
                <input
                  {...props}
                  type="text"
                  value={baseline}
                  placeholder="tests/baselines/login.png"
                  onChange={(event) => setBaseline(event.target.value)}
                />
              )}
            </Field>
            <Field label="Tolerance (permille, optional)">
              {(props) => (
                <input
                  {...props}
                  type="number"
                  min={0}
                  max={1}
                  value={tolerancePermille}
                  placeholder="1"
                  onChange={(event) => setTolerancePermille(event.target.value)}
                />
              )}
            </Field>
          </div>
        ) : null}

        {kind === "performance_budget" ? (
          <div className="rp-add-check-row">
            <Field label="Metric">
              {(props) => (
                <select
                  {...props}
                  value={metric}
                  onChange={(event) => setMetric(event.target.value as (typeof BUDGET_METRICS)[number])}
                >
                  {BUDGET_METRICS.map((m) => (
                    <option key={m} value={m}>
                      {m}
                    </option>
                  ))}
                </select>
              )}
            </Field>
            <Field label="Max value">
              {(props) => (
                <input
                  {...props}
                  type="number"
                  min={1}
                  value={budgetMax}
                  onChange={(event) => setBudgetMax(event.target.value)}
                />
              )}
            </Field>
          </div>
        ) : null}

        {isNamedKind(kind) ? (
          <div className="rp-add-check-row">
            <Field label="Check name (optional)">
              {(props) => (
                <input
                  {...props}
                  type="text"
                  value={namedName}
                  onChange={(event) => setNamedName(event.target.value)}
                />
              )}
            </Field>
            <Field label="Note (optional)">
              {(props) => (
                <input
                  {...props}
                  type="text"
                  value={namedNote}
                  onChange={(event) => setNamedNote(event.target.value)}
                />
              )}
            </Field>
          </div>
        ) : null}

        {kind === "secret_scan" || kind === "licence_scan" ? (
          <p className="rp-muted">No extra parameters required for this check kind.</p>
        ) : null}

        <Field label="What does it not prove? (optional)">
          {(props) => (
            <input
              {...props}
              type="text"
              value={doesNotProve}
              placeholder="Optional scope limitation"
              onChange={(event) => setDoesNotProve(event.target.value)}
            />
          )}
        </Field>

        <p className="rp-muted">Saves this persistent check definition without re-running the closed task.</p>
        {error ? (
          <p className="rp-verify-bad" role="alert">
            {error}
          </p>
        ) : null}
      </div>
    </Dialog>
  );
}
