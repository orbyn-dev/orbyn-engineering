/** Settings → Providers → Behavior: requested/sent/confirmed readback, Default vs Off, variants, prompt modifiers and per-model exclusions (frames provider-behavior, provider-behavior-variant, provider-antigravity-behavior, provider-claude, provider-pi). */
import { useState } from "react";
import type { EngineStatus, ModelInfo, ModelOption } from "../../../../../api/types";
import type { ModelSelection } from "../../../../../generated/ModelSelection";
import type { ProviderInstanceRecord } from "../../providerInstanceData";
import { effortOption, useEngineModels } from "../../../../../product/state/modelStore";
import { useEngineCapabilities } from "../../../../../product/engines/readiness";
import { NativeButton } from "../../../../../ui/native";
import { Callout, Facts, SummaryStrip, TonePill } from "../providerReadinessUi";
import {
  authText, familyOf, formatProbeTime, relativeFrom, useInstanceSecretKeys, type MatrixEntry, type ReadinessRecord, type StatusTone,
} from "../providerWorkspaceData";

export interface BehaviorAreaProps {
  engine: EngineStatus;
  engines: readonly EngineStatus[];
  instances: readonly ProviderInstanceRecord[];
  matrix: MatrixEntry | null;
  record: ReadinessRecord | null;
  onOpenModels(): void;
  onRefreshModels(accountId: string): void;
  onOpenShared(): void;
  onOpenStates(): void;
}

interface ControlRow {
  key: string;
  label: string;
  offered: string;
  requested: string;
  sent: string;
  confirmed: { tone: StatusTone; label: string };
  applies: string;
  note?: string;
}

function findReasoningOption(model: ModelInfo | null, matrix: MatrixEntry | null): ModelOption | null {
  if (!model) return null;
  const declaredId = matrix?.reasoning.option_id;
  if (declaredId) {
    const exact = model.options.find((option) => option.id === declaredId);
    if (exact) return exact;
  }
  return model.options.find((option) =>
    option.id === "effort"
    || /(effort|thinking|thought|reasoning|variant)/i.test(option.id)
    || /(effort|thinking|thought|reasoning|variant)/i.test(option.label)) ?? null;
}

function rawRequest(remembered: ModelSelection | null | undefined, declaredId: string | undefined, modelOption: ModelOption | null): string | null {
  if (!remembered) return null;
  const options = remembered.options ?? {};
  const candidates: (string | undefined)[] = [];
  if (declaredId) candidates.push(options[declaredId]);
  if (modelOption) candidates.push(options[modelOption.id]);
  if (declaredId === "effort" || modelOption?.id === "effort") candidates.push(remembered.effort);
  candidates.push(remembered.effort);
  return candidates.find((value): value is string => typeof value === "string" && value !== "") ?? null;
}

function readbackState(matrix: MatrixEntry | null, declaredOptionId: string | undefined, hasValues: boolean, hasRequest: boolean): { tone: StatusTone; label: string } {
  if (!hasRequest) return { tone: "muted", label: "Not checked" };
  const readback = matrix?.readback ?? "none";
  if (readback === "none") return { tone: "muted", label: "Not checked" };
  if (readback === "unconfirmed") return { tone: "wait", label: "Unconfirmed" };
  if (declaredOptionId === undefined || !hasValues) return { tone: "wait", label: "Unconfirmed" };
  return { tone: "good", label: "Confirmed" };
}

function reasoningRow(matrix: MatrixEntry | null, model: ModelInfo | null, remembered: ModelSelection | null): ControlRow {
  const reasoning = matrix?.reasoning;
  const modelOption = findReasoningOption(model, matrix);
  const controlValues = modelOption && modelOption.values.length > 0 ? modelOption.values : reasoning?.values ?? [];
  const declaredValues = reasoning?.values ?? [];
  const offeredIds = controlValues.map((value) => value.id);
  const labelOf = (id: string) => controlValues.find((value) => value.id === id)?.label ?? declaredValues.find((value) => value.id === id)?.label ?? id;
  const declaredId = reasoning?.option_id;
  const payloadId = declaredId ?? modelOption?.id ?? "effort";
  const requestedId = rawRequest(remembered, declaredId, modelOption);
  const namedVariant = reasoning?.kind === "named_variant";
  const requestedOffered = requestedId !== null && offeredIds.includes(requestedId);
  let sent: string;
  let confirmed: { tone: StatusTone; label: string };
  if (requestedId === null) {
    sent = "Default (omitted or sentinel)";
    confirmed = { tone: "muted", label: "Not checked" };
  } else if (requestedOffered) {
    sent = `${payloadId}=${requestedId}`;
    confirmed = readbackState(matrix, declaredId, controlValues.length > 0, true);
  } else if (namedVariant) {
    sent = `${payloadId}=${requestedId}`;
    confirmed = { tone: "wait", label: "Unconfirmed" };
  } else {
    sent = "Not sent — replacement requested";
    confirmed = { tone: "muted", label: "Not checked" };
  }
  const label = reasoning?.label || modelOption?.label || "Reasoning effort";
  const offered = ["Default", ...controlValues.map((value) => value.label)];
  const advertised = controlValues.find((value) => value.default) ?? null;
  return {
    key: "reasoning",
    label,
    offered: offered.join(", "),
    requested: requestedId === null ? "Default" : requestedOffered ? labelOf(requestedId) : `${labelOf(requestedId)} (not offered)`,
    sent,
    confirmed,
    applies: "Next turn",
    ...(advertised ? { note: `Advertised default: ${advertised.label}` } : {}),
  };
}

function serviceTierRow(matrix: MatrixEntry | null, model: ModelInfo | null, remembered: ModelSelection | null): ControlRow | null {
  const declared = matrix?.service_tier ?? null;
  const modelOption = model?.options.find((option) => option.id === "service_tier") ?? null;
  if (!declared && !modelOption) return null;
  const controlValues = modelOption && modelOption.values.length > 0 ? modelOption.values : declared?.values ?? [];
  const offeredIds = controlValues.map((value) => value.id);
  const requestedId = remembered?.options?.service_tier ?? null;
  const requestedOffered = requestedId !== null && offeredIds.includes(requestedId);
  const declaredId = declared?.option_id ?? (modelOption ? "service_tier" : undefined);
  let sent: string;
  let confirmed: { tone: StatusTone; label: string };
  if (requestedId === null) {
    sent = "Default (Standard)";
    confirmed = { tone: "muted", label: "Not checked" };
  } else if (requestedOffered) {
    sent = `service_tier=${requestedId}`;
    confirmed = readbackState(matrix, declaredId, controlValues.length > 0, true);
  } else {
    sent = "Not sent — replacement requested";
    confirmed = { tone: "muted", label: "Not checked" };
  }
  return {
    key: "service_tier",
    label: "Service tier",
    offered: ["Default", ...controlValues.map((value) => value.label)].join(", "),
    requested: requestedId === null ? "Default" : requestedOffered ? (controlValues.find((value) => value.id === requestedId)?.label ?? requestedId) : `${requestedId} (not offered)`,
    sent,
    confirmed,
    applies: "Next turn",
    note: "Separate field, never part of the variant or effort.",
  };
}

export function BehaviorArea({ engine, engines, instances, matrix, record, onOpenModels, onRefreshModels, onOpenShared, onOpenStates }: BehaviorAreaProps) {
  const family = familyOf(engine);
  const instanceEngines = engines.filter((entry) => entry.instance_of === family);
  const showBase = instanceEngines.length === 0 || (engine.account !== null && engine.account !== undefined && !instanceEngines.some((entry) => entry.account === engine.account));
  const accounts = [...(showBase ? [engine] : []), ...instanceEngines];
  const [selectedId, setSelectedId] = useState(accounts[0]?.id ?? engine.id);
  const account = accounts.find((entry) => entry.id === selectedId) ?? accounts[0] ?? engine;
  const instance = instances.find((entry) => entry.id === account.id) ?? null;
  const accountName = instance?.name ?? account.name;
  const models = useEngineModels(account.id);
  const { entry: accountEntry } = useEngineCapabilities(account.id);
  const effectiveMatrix = accountEntry ?? matrix;
  const keys = useInstanceSecretKeys(instance?.id ?? null);
  const list = models?.models ?? [];
  const remembered = models?.remembered ?? null;
  const defaultModel = list.find((model) => model.is_default) ?? list[0] ?? null;
  const rememberedModel = remembered?.model ? list.find((model) => model.id === remembered.model) ?? null : null;
  const currentModel = rememberedModel ?? defaultModel;
  const savedEffort = remembered?.effort ?? remembered?.options?.effort ?? null;
  const offeredEffortIds = currentModel ? (effortOption(currentModel)?.values ?? []).map((value) => value.id) : [];
  const savedEffortMissing = savedEffort !== null && currentModel !== null && !offeredEffortIds.includes(savedEffort);
  const savedEffortLabel = savedEffort === null ? null
    : currentModel ? (effortOption(currentModel)?.values.find((value) => value.id === savedEffort)?.label ?? effectiveMatrix?.reasoning.values?.find((value) => value.id === savedEffort)?.label ?? savedEffort)
      : savedEffort;
  const modelLabel = currentModel?.label ?? remembered?.model ?? "No model selected";
  const reasoning = reasoningRow(effectiveMatrix, currentModel, remembered);
  const tier = serviceTierRow(effectiveMatrix, currentModel, remembered);
  const rows = [reasoning, ...(tier ? [tier] : [])];
  const anyUnconfirmed = rows.some((row) => row.confirmed.label === "Unconfirmed");
  const offersOff = rows.some((row) => /(^|, )Off(,|$)/.test(row.offered));
  const readbackText = effectiveMatrix === null ? "Unknown"
    : effectiveMatrix.readback === "confirmed" ? "declared by the capability matrix"
      : effectiveMatrix.readback === "unconfirmed" ? "not confirmed by the provider"
        : "none declared";
  const isVariant = effectiveMatrix?.reasoning.kind === "named_variant";
  const customVariant = isVariant && reasoning.requested.endsWith("(not offered)") ? reasoning.requested.replace(" (not offered)", "") : "";
  const missing = effectiveMatrix?.missing ?? [];
  const effectiveReasoningLabel = reasoning.label;
  const roleCaps = record?.role_capabilities ?? null;
  const roleFit = roleCaps
    ? (roleCaps.follow_up && roleCaps.steer && roleCaps.stop && roleCaps.resume && roleCaps.skills ? "Chat · Chief · Crew roles" : "Chat only")
    : "Unknown";

  return (
    <div className="pw-behavior">
      {accounts.length > 1 ? (
        <div className="pw-account-tabs" role="group" aria-label="Account">
          {accounts.map((entry) => (
            <button key={entry.id} type="button" className="pw-account-tab" aria-pressed={entry.id === account.id} onClick={() => setSelectedId(entry.id)}>
              {instances.find((candidate) => candidate.id === entry.id)?.name ?? entry.name}
            </button>
          ))}
        </div>
      ) : null}
      <SummaryStrip>
        <span>Account <b>{accountName}{account.account ? ` · ${account.account}` : ""}</b></span>
        <span>Model <b>{modelLabel}</b></span>
        <span>Readback <b>{readbackText}</b></span>
      </SummaryStrip>
      {family === "claude" ? (
        <Facts items={[
          ["Active login", authText(account, record)],
          ["Backend", instance?.base_url ? "Anthropic-compatible router" : "Anthropic API via Claude Code"],
          ["Model alias", currentModel?.label ?? "Not reported"],
          ["Resolved model", currentModel?.id ?? "Not reported"],
          ["Effective source", "Claude Code’s own settings; precedence is not read by Orbyn"],
          ["Environment overrides", "Not reported by the service"],
          ["Last read", models ? `${formatProbeTime(models.checked_at)} · ${models.source === "engine" ? "live" : models.source}` : "Not read yet"],
          ["Role fit", roleFit],
        ]} />
      ) : null}
      {family === "pi" ? (
        <Facts items={[
          ["Provider", modelLabel.includes("/") ? modelLabel.slice(0, modelLabel.indexOf("/")) : "Not reported"],
          ["Endpoint", instance?.server_url ?? engine.endpoint_origin ?? (instance?.base_url ?? "Not reported by the service")],
          ["Model", modelLabel.includes("/") ? modelLabel.slice(modelLabel.indexOf("/") + 1) : modelLabel],
          ["Pair", "Provider and model are selected together; changing one re-reads the other."],
          ["Auth reference", keys.loading ? "Checking keychain…" : keys.keys.length > 0 ? `Secret store · ${keys.keys.join(", ")}` : "Provider’s own login; no secret in Orbyn"],
          ["Last refresh", models ? `${formatProbeTime(models.checked_at)}${relativeFrom(models.checked_at) ? ` · ${relativeFrom(models.checked_at)}` : ""}` : "Not read yet"],
        ]} />
      ) : null}
      <h3 className="pw-h">{effectiveReasoningLabel}</h3>
      <div className="pw-table-wrap">
        <table className="pw-table pw-behavior-table" aria-label="Requested, sent and confirmed values">
          <thead>
            <tr>
              <th scope="col">Control</th>
              <th scope="col">Requested</th>
              <th scope="col">Sent</th>
              <th scope="col">Confirmed</th>
              <th scope="col">Applies</th>
            </tr>
          </thead>
          <tbody>
            {rows.map((row) => (
              <tr key={row.key}>
                <th scope="row">
                  <b>{row.label}</b>
                  <small>Offered: {row.offered}{row.note ? ` · ${row.note}` : ""}</small>
                </th>
                <td>{row.requested}</td>
                <td><code className="pw-code">{row.sent}</code></td>
                <td><TonePill tone={row.confirmed.tone} label={row.confirmed.label} /></td>
                <td>{row.applies}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <p className="pw-muted">
        Requested is the last saved choice from model discovery; Sent is the payload Orbyn would send on the next turn. Confirmed
        follows the engine’s declared readback support in the capability matrix; Settings does not yet read the last applied value
        from the run ledger, so a declared-confirmed readback is not a per-turn confirmation.
      </p>
      {isVariant ? (
        <>
          <div className="pw-inline-form">
            <label className="pw-field">
              <span>Custom variant ID</span>
              <input value={customVariant} readOnly placeholder="team-review" aria-describedby="pw-variant-note" />
            </label>
            <NativeButton size="sm" variant="primary" disabled aria-describedby="pw-variant-note">Save variant</NativeButton>
            <NativeButton size="sm" disabled aria-describedby="pw-variant-note">Remove custom variant</NativeButton>
          </div>
          <p className="pw-muted" id="pw-variant-note">
            Custom variant IDs are stored and sent as entered, and an endpoint may ignore one. Saving an account-default custom
            variant from Settings needs a provider-level behavior write that this service does not offer yet; the variant shown here
            is the saved choice from model discovery.
          </p>
        </>
      ) : null}
      {savedEffortMissing ? (
        <Callout
          title={`Saved choice ${savedEffortLabel ?? savedEffort} isn’t offered for ${modelLabel}`}
          tone="warn"
          actions={<>
            <NativeButton size="sm" variant="primary" onClick={onOpenModels}>Choose a replacement</NativeButton>
            <NativeButton size="sm" onClick={onOpenModels}>See thinking map</NativeButton>
          </>}
        >
          <p>
            {savedEffortLabel ?? savedEffort} stays preserved and visible. Orbyn will not downgrade it to another level, and it is not sent until you
            choose a replacement or move to a model that offers it. The choice is kept until you change it.
          </p>
        </Callout>
      ) : null}
      {!savedEffortMissing && (list.length > 1 || (effectiveMatrix?.reasoning.values?.length ?? 0) > 0) ? (
        <Callout title="Model switch invalidates effort">
          <p>
            Switching models recomputes the offered values before anything is sent. A saved value the new model does not offer stays
            visible and asks for a replacement before sending; it is never silently clamped, downgraded or sent as a different level.
          </p>
        </Callout>
      ) : null}
      {anyUnconfirmed ? (
        <Callout title="Unconfirmed is a visible state, not a failure" tone="warn">
          <p>
            The provider did not report the applied value, so the value stays visible and reads Unconfirmed. Orbyn re-reads model
            controls after a model change and discards stale responses; it does not claim a value the provider did not confirm.
          </p>
        </Callout>
      ) : null}
      {offersOff ? (
        <Callout title="Default and Off are different">
          <p>
            Default omits the value or sends the advertised default sentinel. Off sends the explicit disabled value. The selector
            keeps them as separate options, and explicit Off is never collapsed into Default.
          </p>
        </Callout>
      ) : null}
      {family === "antigravity" ? (
        <>
          <Callout title="A CLI command is not an ACP option" tone="warn">
            <p>
              The CLI’s effort command does not establish that the ACP option applies. ACP does not return the applied effort, so
              Orbyn shows Unconfirmed and re-reads after the next turn. It never presents the CLI value as confirmed.
            </p>
          </Callout>
          <Callout title="Effort is scoped to the current model" tone="warn" actions={<NativeButton size="sm" onClick={onOpenModels}>Review models</NativeButton>}>
            <p>
              Switching models recomputes the offered values before anything is sent. A saved value the new model does not offer
              stays preserved and asks for a replacement before sending. Effort refreshes after every model switch.
            </p>
          </Callout>
          <Callout title="What this adapter does not declare">
            <p>
              Antigravity exposes no provider-native MCP or tool controls through this ACP option. Orbyn shows what it can verify and
              does not copy controls from another engine. Quota appears in Limits only where the provider reports it.
            </p>
          </Callout>
        </>
      ) : null}
      {family === "codex" ? (
        <Callout title="Advertised defaults are never overridden">
          <p>
            A model’s default effort is the advertised default from its model list. The value sent is the one chosen; the advertised
            default is sent as the default sentinel, never a hard-coded Medium.
          </p>
        </Callout>
      ) : null}
      {isVariant ? (
        <>
          <Callout title="Controls and prices belong to the account" tone="warn" actions={<NativeButton size="sm" onClick={onOpenModels}>Compare accounts</NativeButton>}>
            <p>
              On another account the same model ID can offer different variants, context and prices. Switching accounts does not copy a
              variant or tier. Prices are not reported by the service in this view.
            </p>
          </Callout>
          <Callout title="Variant is not effort">
            <p>
              Where the model also exposes a reasoning effort, that control stays separate from the variant and the service tier. Each
              field has its own requested, sent, confirmed and applies value.
            </p>
          </Callout>
        </>
      ) : null}
      {family === "claude" ? (
        <>
          <h3 className="pw-h">Prompt modifiers</h3>
          <div className="pw-table-wrap">
            <table className="pw-table pw-behavior-table" aria-label="Prompt modifiers">
              <thead>
                <tr><th scope="col">Modifier</th><th scope="col">Kind</th><th scope="col">Requested</th><th scope="col">Sent</th><th scope="col">Confirmed</th></tr>
              </thead>
              <tbody>
                {["ultracode", "ultrathink"].map((modifier) => (
                  <tr key={modifier}>
                    <th scope="row"><b>{modifier}</b></th>
                    <td><b>Prompt text</b><small>Not a native setting</small></td>
                    <td>Not set</td>
                    <td>Not sent</td>
                    <td><TonePill tone="muted" label="Not reportable" /></td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
          <Callout title="Keep prompt modifiers separate from native settings" tone="warn">
            <p>
              ultracode and ultrathink are prompt text and never appear as a confirmed effort or variant. Orbyn never injects them
              from a saved setting; they reach a model only when a person types them in a prompt.
            </p>
          </Callout>
        </>
      ) : null}
      {family === "pi" ? (
        <>
          <h3 className="pw-h">Thinking for this model</h3>
          <div className="pw-table-wrap">
            <table className="pw-table pw-behavior-table" aria-label="Thinking values per model">
              <thead>
                <tr><th scope="col">Model on {modelLabel.includes("/") ? modelLabel.slice(0, modelLabel.indexOf("/")) : accountName}</th><th scope="col">Thinking values</th><th scope="col">Exclusions</th></tr>
              </thead>
              <tbody>
                {list.map((model) => {
                  const option = effortOption(model);
                  const offered = option?.values ?? [];
                  const offeredIds = new Set(offered.map((value) => value.id));
                  const declared = matrix?.reasoning.values ?? [];
                  const excluded = declared.filter((value) => !offeredIds.has(value.id)).map((value) => value.label);
                  return (
                    <tr key={model.id}>
                      <th scope="row"><b>{model.label}</b>{currentModel?.id === model.id ? <small>Current</small> : null}</th>
                      <td>{["Default", ...offered.map((value) => value.label)].join(" · ")}</td>
                      <td>{excluded.length > 0 ? `${excluded.length === 1 ? excluded[0] : excluded.slice(0, -1).join(", ") + " and " + excluded[excluded.length - 1]} excluded` : "None"}</td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
          <Callout
            title="A pair change re-reads the map"
            actions={<>
              <NativeButton size="sm" onClick={() => onRefreshModels(account.id)}>Recheck thinking map</NativeButton>
              <NativeButton size="sm" onClick={onOpenShared}>Connection binding</NativeButton>
            </>}
          >
            <p>
              Changing the provider or model re-reads the offered thinking values before anything is sent. A saved choice that the new
              pair does not offer is preserved visibly until replaced; stale model responses are discarded.
            </p>
          </Callout>
        </>
      ) : null}
      <Callout
        title="Only provider-native controls appear"
        tone="warn"
        actions={<NativeButton size="sm" onClick={onOpenStates}>Readiness states</NativeButton>}
      >
        <p>
          Effort is a provider-native enumeration. A thinking toggle, numeric budget, variant or service tier appears only where the
          model declares it. Permissions, MCP and tool controls appear only when the provider supports them. Not offered by this
          adapter: {missing.length > 0 ? missing.join(", ") : "none listed"}.
          {effectiveMatrix?.unverified ? " This capability row has no tested runtime version; its controls are declared, not verified." : ""}
        </p>
      </Callout>
    </div>
  );
}
