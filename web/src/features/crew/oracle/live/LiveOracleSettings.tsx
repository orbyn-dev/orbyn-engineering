import { useState } from "react";
import { NETWORK_ERROR, type ApiFailure } from "../../../../api/client";
import type { Project } from "../../../../api/types";
import type { OracleRunnerKind } from "../../../../generated/OracleRunnerKind";
import type { OracleState } from "../../../../generated/OracleState";
import { toFailure } from "../../../../lib/useAsync";
import { navigate } from "../../../../product/state/route";
import { ErrorState, Loading } from "../../../../product/ui/states";
import { useNarrow } from "../../board/useWidth";
import { Frame } from "../../shared/Frame";
import { useCrewHref } from "../../shared/nav";
import { Ic } from "../../shared/parts";
import { oracleApi } from "../api";
import { useOracleState } from "./useOracle";

type Draft = {
  enabled: boolean;
  runner_kind: OracleRunnerKind;
  engine_id: string;
  tool_command: string;
  gate_enabled: boolean;
  rounds: number;
};

function saveFailure(failure: ApiFailure): string {
  return failure.code === NETWORK_ERROR
    ? "Check that the Orbyn service is running. Your changes are still here, and nothing was saved."
    : failure.message;
}

function runnerLabel(state: OracleState): string {
  if (state.runner_kind === "second_engine") {
    if (!state.engine_id) return "Another engine · Auto";
    const match = state.available_engines.find((e) => e.id === state.engine_id);
    return match ? `Another engine · ${match.name}` : `Another engine · ${state.engine_id}`;
  }
  return state.tool_command ? `Mutation / property runner · ${state.tool_command}` : "Mutation runner · Auto by language";
}

function RoundsStepper({ rounds, set }: { rounds: number; set(rounds: number): void }) {
  const step = (by: number) => set(Math.max(0, Math.min(5, rounds + by)));
  return (
    <span className="cx-stepper">
      <button type="button" className="cx-ghost" aria-label="One round fewer" disabled={rounds <= 0} onClick={() => step(-1)}>
        <Ic n="minus" sm />
      </button>
      <span
        className="cx-sv"
        role="spinbutton"
        tabIndex={0}
        aria-label="Strengthening rounds"
        aria-valuenow={rounds}
        aria-valuemin={0}
        aria-valuemax={5}
        onKeyDown={(event) => {
          const by = event.key === "ArrowUp" ? 1 : event.key === "ArrowDown" ? -1 : 0;
          if (by === 0) return;
          event.preventDefault();
          step(by);
        }}
      >
        {rounds}
      </span>
      <button type="button" className="cx-ghost" aria-label="One round more" disabled={rounds >= 5} onClick={() => step(1)}>
        <Ic n="plus" sm />
      </button>
      <span className="cx-unit">rounds</span>
    </span>
  );
}

function Body({
  state,
  project,
  apply,
}: {
  state: OracleState;
  project: string;
  apply(saved: OracleState): void;
}) {
  const [draft, setDraft] = useState<Draft | null>(null);
  const [saving, setSaving] = useState(false);
  const [failure, setFailure] = useState<ApiFailure | null>(null);
  const href = useCrewHref();

  const open = () => {
    setFailure(null);
    setDraft({
      enabled: state.enabled,
      runner_kind: state.runner_kind,
      engine_id: state.engine_id ?? "",
      tool_command: state.tool_command ?? "",
      gate_enabled: state.gate_enabled,
      rounds: state.rounds,
    });
  };

  const cancel = () => {
    setFailure(null);
    setDraft(null);
  };

  const send = () => {
    if (!draft || saving) return;
    const values = draft;
    setSaving(true);
    setFailure(null);
    void oracleApi
      .saveSettings({
        project,
        enabled: values.enabled,
        runner_kind: values.runner_kind,
        engine_id: values.runner_kind === "second_engine" && values.engine_id.trim() ? values.engine_id.trim() : null,
        tool_command: values.runner_kind === "mutation_runner" && values.tool_command.trim() ? values.tool_command.trim() : null,
        gate_enabled: values.gate_enabled,
        rounds: values.rounds,
      })
      .then((saved) => {
        setSaving(false);
        setDraft(null);
        apply(saved);
      })
      .catch((error: unknown) => {
        setSaving(false);
        setFailure(toFailure(error));
      });
  };

  const missing =
    state.enabled &&
    (state.status_label === "Oracle tool not installed" || (state.status_label === "Not measured" && Boolean(state.setup_hint)));

  return (
    <>
      {failure ? (
        <div className="cx-cwbn cx-red" style={{ margin: "0", alignItems: "flex-start" }} role="alert">
          <Ic n="alert" sm style={{ marginTop: "1px", color: "var(--color-danger)" }} />
          <span className="cx-why">
            <b>Can’t save independent oracle settings</b>
            <span>{saveFailure(failure)}</span>
          </span>
          <span className="cx-acts">
            <button type="button" className="cx-ghost" disabled={saving} onClick={send}>
              Try again
            </button>
          </span>
        </div>
      ) : null}

      {missing ? (
        <div className="cx-cwbn" style={{ margin: "0" }} role="status">
          <Ic n="info" sm />
          <span>
            <b>{state.status_label}.</b>
            {state.setup_hint ? ` ${state.setup_hint}` : " Install the configured tool or sign in to a second engine; until then, runs read Not measured."}
          </span>
        </div>
      ) : null}

      <div>
        <div className="cx-setrow">
          <div>
            <b>Independent oracle</b>
            <small>
              Opt-in per-project check layer (Off by default). Runs read-only after author checks pass; never changes code or installs tools.
            </small>
          </div>
          {draft ? (
            <label className="cx-toggle">
              <input
                type="checkbox"
                role="switch"
                checked={draft.enabled}
                onChange={(event) => setDraft({ ...draft, enabled: event.target.checked })}
              />
              <span>{draft.enabled ? "On" : "Off"}</span>
            </label>
          ) : (
            <span style={{ display: "flex", gap: "10px", alignItems: "center", flexWrap: "wrap" }}>
              <span className="cx-sv">{state.status_label}</span>
              <button type="button" className="cx-ghost cx-sm" onClick={open}>
                {state.settings_saved ? "Change settings" : "Configure"}
              </button>
            </span>
          )}
        </div>

        <div className="cx-setrow">
          <div>
            <b>Oracle runner</b>
            <small>
              Use a second distinct engine blind to the builder’s code, or a mutation / property test runner for the project’s language.
            </small>
          </div>
          {draft ? (
            <div className="cx-choices" role="radiogroup" aria-label="Oracle runner">
              {([
                ["mutation_runner", "Mutation / property runner"],
                ["second_engine", "Second distinct engine"],
              ] as const).map(([value, label]) => (
                <label className="cx-choice" key={value}>
                  <input
                    type="radio"
                    name="crew-oracle-runner"
                    value={value}
                    checked={draft.runner_kind === value}
                    onChange={() => setDraft({ ...draft, runner_kind: value })}
                  />
                  {label}
                </label>
              ))}
            </div>
          ) : (
            <span className="cx-sv">{runnerLabel(state)}</span>
          )}
        </div>

        {draft && draft.runner_kind === "second_engine" ? (
          <div className="cx-setrow">
            <div>
              <b>Author engine</b>
              <small>Auto picks another signed-in engine (different vendor when available), or pick one engine explicitly.</small>
            </div>
            <select
              aria-label="Author engine"
              className="cx-sv"
              value={draft.engine_id}
              onChange={(event) => setDraft({ ...draft, engine_id: event.target.value })}
            >
              <option value="">Auto (distinct engine)</option>
              {state.available_engines.map((engine) => (
                <option key={engine.id} value={engine.id}>
                  {`${engine.name}${engine.signed_in ? "" : " (not signed in)"}`}
                </option>
              ))}
            </select>
          </div>
        ) : null}

        {draft && draft.runner_kind === "mutation_runner" ? (
          <div className="cx-setrow">
            <div>
              <b>Runner command (optional)</b>
              <small>Leave blank to use the language’s mutation tool (cargo-mutants, Stryker, mutmut), or give a property test command.</small>
            </div>
            <input
              type="text"
              aria-label="Runner command"
              className="cx-sv"
              placeholder="Auto by language"
              value={draft.tool_command}
              onChange={(event) => setDraft({ ...draft, tool_command: event.target.value })}
            />
          </div>
        ) : null}

        <div className="cx-setrow">
          <div>
            <b>Merge gating</b>
            <small>
              Block merge on surviving mutants or failures only when the touched area is on Full or On. Areas on Off still ask you as before.
            </small>
          </div>
          {draft ? (
            <label className="cx-toggle">
              <input
                type="checkbox"
                role="switch"
                checked={draft.gate_enabled}
                onChange={(event) => setDraft({ ...draft, gate_enabled: event.target.checked })}
              />
              <span>Block merge when gating enabled</span>
            </label>
          ) : (
            <span className="cx-sv cx-ro">
              {state.gate_enabled ? "Blocks merge on Full or On" : "Report only"}
            </span>
          )}
        </div>

        <div className="cx-setrow">
          <div>
            <b>If the gate fails</b>
            <small>The key goes back to its author to be strengthened. After the last round Crew asks you.</small>
          </div>
          {draft ? (
            <RoundsStepper rounds={draft.rounds} set={(rounds) => setDraft({ ...draft, rounds })} />
          ) : (
            <span className="cx-sv">{`${state.rounds} ${state.rounds === 1 ? "round" : "rounds"}`}</span>
          )}
        </div>

        <div className="cx-setrow">
          <div>
            <b>What the author is given</b>
            <small>
              The brief and the contract facts. Never given: the builder’s code, notes, messages, or worktree.
            </small>
          </div>
          <span className="cx-sv cx-ro">Brief and contract facts</span>
        </div>
      </div>

      {draft ? (
        <div className="cx-editfoot">
          <span className="cx-hint">Nothing is sent until you press Save.</span>
          <span className="cx-acts">
            <button type="button" className="cx-ghost" disabled={saving} onClick={cancel}>
              Cancel
            </button>
            <button type="button" className="cx-btn" disabled={saving} onClick={send}>
              Save
            </button>
          </span>
        </div>
      ) : null}

      <div className="cx-fbx">
        <h6 aria-level={4}>Mutation tools in this project</h6>
        <p>Crew runs a tool installed in the project and never installs one for you. A missing tool reads “Oracle tool not installed”.</p>
        <div className="cx-t15plan" style={{ gridTemplateColumns: "minmax(0,1fr) minmax(0,1.2fr) minmax(0,1.4fr)" }}>
          <div className="cx-h">Language</div>
          <div className="cx-h">Tool</div>
          <div className="cx-h">In this project</div>
          {state.tools.flatMap((tool, index) => [
            <div key={`${index}-l`}>{tool.language}</div>,
            <div key={`${index}-t`}>{tool.tool_name}</div>,
            <div key={`${index}-s`}>
              {tool.status === "installed" && tool.version ? `Installed · ${tool.version}` : tool.message}
              {tool.setup_hint ? ` · ${tool.setup_hint}` : ""}
            </div>,
          ])}
        </div>
      </div>

      <div className="cx-t13row" style={{ justifyContent: "space-between", alignItems: "center" }}>
        <a
          className="cx-ghost cx-sm"
          href={href({ page: "oracle-report", project })}
          onClick={(event) => {
            event.preventDefault();
            navigate({ name: "settings", section: "crew", crewPage: "oracle-report", repo: project });
          }}
        >
          Open oracle report
        </a>
      </div>

      <p style={{ margin: "2px 0 0", display: "flex", gap: "6px", alignItems: "flex-start", color: "var(--color-muted)", fontSize: "12px", lineHeight: 1.45 }}>
        <Ic n="info" sm />
        <span>Workers run as you, with your machine’s permissions.</span>
      </p>
    </>
  );
}

/**
 * Live Settings › Crew › Independent oracle page (`#/settings/crew/oracle`).
 */
export function LiveOracleSettings({
  project,
  name,
  projects,
  onPick,
}: {
  project: string;
  name: string;
  projects: readonly Project[];
  onPick(id: string): void;
}) {
  const read = useOracleState(project);
  const [ref, narrow] = useNarrow();
  const state = read.data;
  return (
    <Frame sheet live>
      <div ref={ref} className={`cx-cwsheet${narrow ? " cx-narrow" : ""}`} style={{ maxWidth: "760px" }}>
        <div style={{ display: "flex", alignItems: "center", gap: "10px", flexWrap: "wrap" }}>
          <h3 style={{ margin: "0", fontSize: "16px", fontWeight: 500, color: "var(--color-text)" }}>
            Crew › Independent oracle
            <span className="cx-cwpv">Preview</span>
          </h3>
          {projects.length > 1 ? (
            <select
              aria-label="Project"
              className="cx-sv"
              style={{ marginLeft: "auto" }}
              value={project}
              onChange={(event) => onPick(event.target.value)}
            >
              {projects.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name}
                </option>
              ))}
            </select>
          ) : (
            <span className="cx-t10sel" style={{ marginLeft: "auto" }}>
              <Ic n="folder" sm />
              {name}
            </span>
          )}
        </div>
        <p style={{ margin: "0", color: "var(--color-muted)", fontSize: "13px", lineHeight: 1.5 }}>
          A check written by the engine that built the change can pass because both made the same mistake. Opt in per project to run a distinct engine or mutation runner read-only after author checks pass.
        </p>
        {read.status === "loading" ? <Loading label="Reading independent oracle settings" rows={3} /> : null}
        {read.status === "error" ? (
          <ErrorState title="Can’t read independent oracle" failure={read.error} onRetry={() => void read.reload()} />
        ) : null}
        {state && read.status === "ready" ? (
          <Body state={state} project={project} apply={(saved) => read.setData(saved)} />
        ) : null}
      </div>
    </Frame>
  );
}
