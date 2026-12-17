/** Settings → Providers → Behavior: live requested/sent/confirmed readback, account-default writes, role defaults and provider-specific controls (frames provider-behavior, provider-behavior-variant, provider-antigravity-behavior, provider-claude, provider-pi). */
import { useEffect, useRef, useState } from "react";
import type { EngineStatus } from "../../../../../api/types";
import type { ProviderBehaviorView } from "../../../../../generated/ProviderBehaviorView";
import type { SetProviderBehavior } from "../../../../../generated/SetProviderBehavior";
import { useAsync } from "../../../../../lib/useAsync";
import { effortOption, useEngineModels } from "../../../../../product/state/modelStore";
import { useEngineCapabilities } from "../../../../../product/engines/readiness";
import { useWorkspace } from "../../../../../product/state/workspace";
import { NativeButton } from "../../../../../ui/native";
import { ApiFailure, api } from "../../../api";
import { Callout, Facts, SummaryStrip, TonePill } from "../providerReadinessUi";
import { authText, familyOf, formatProbeTime, relativeFrom, useInstanceSecretKeys, type MatrixEntry, type ReadinessRecord } from "../providerWorkspaceData";
import { useDraftValue } from "../state/providerDrafts";
import { NativePolicySection, nativePolicyOf, type NativePolicyView } from "./providerNativePolicy";
import { RoleDefaults } from "./providerRoleDefaults";
import {
  buildRows, labelOf, offeredLabels, optionsForModel, otherRowsOf, reasoningRowOf,
} from "./providerBehaviorModel";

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
  onOpenConfig(): void;
}

type ProviderInstanceRecord = { id: string; name?: string; server_url?: string; base_url?: string; endpoint_origin?: string };

interface BehaviorDraft { modelChoice: string; effortChoice: string; optionChoices: Record<string, string> }

const NO_PROJECTS: readonly { id: string; name: string }[] = [];

const LAYER_LABEL: Record<string, string> = {
  turn_override: "Turn override",
  pinned_assignment: "Pinned assignment",
  project_role: "Project role",
  account_default: "Account default",
  harness_default: "Harness default",
};

export function BehaviorArea({ engine, engines, instances, matrix, record, onOpenModels, onRefreshModels, onOpenShared, onOpenStates, onOpenConfig }: BehaviorAreaProps) {
  const family = familyOf(engine);
  const instanceEngines = engines.filter((entry) => entry.instance_of === family);
  const showBase = instanceEngines.length === 0 || (engine.account !== null && engine.account !== undefined && !instanceEngines.some((entry) => entry.account === engine.account));
  const accounts = [...(showBase ? [engine] : []), ...instanceEngines];
  // The chosen account, project, layer preview and unsent editor/role drafts survive Recheck, Recheck all, model refresh,
  // window refocus and tab or page switches inside Settings → Providers.
  const [storedAccount, setSelectedId] = useDraftValue<string>(`behavior-account:${engine.id}`, accounts[0]?.id ?? engine.id);
  const selectedId = accounts.some((entry) => entry.id === storedAccount) ? storedAccount : accounts[0]?.id ?? engine.id;
  const account = accounts.find((entry) => entry.id === selectedId) ?? accounts[0] ?? engine;
  const instance = instances.find((entry) => entry.id === account.id) ?? null;
  const accountName = instance?.name ?? account.name;
  const models = useEngineModels(account.id);
  const baseModels = useEngineModels(engine.id);
  const { entry: accountEntry } = useEngineCapabilities(account.id);
  const effectiveMatrix = accountEntry ?? matrix;
  const keys = useInstanceSecretKeys(instance?.id ?? null);
  const list = models?.models ?? [];
  const workspaceProjects = useWorkspace((state) => state.projects.data);
  const projects = workspaceProjects ?? NO_PROJECTS;
  const [storedProject, setProjectId] = useDraftValue<string>(`behavior-project:${engine.id}`, "");
  const projectId = storedProject !== "" && projects.some((project) => project.id === storedProject) ? storedProject : "";
  const [roleFocus, setRoleFocus] = useDraftValue<string>(`behavior-role:${engine.id}`, "");
  useEffect(() => { if (projectId === "" && projects.length > 0) setProjectId(projects[0]!.id); }, [projects, projectId, setProjectId]);
  const editorRef = useRef<HTMLDivElement | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [busy, setBusy] = useState<"save" | "clear" | null>(null);
  const [modelChoice, setModelChoice] = useState("");
  const [effortChoice, setEffortChoice] = useState("default");
  const [optionChoices, setOptionChoices] = useState<Record<string, string>>({});
  const [storedDraft, setStoredDraft] = useDraftValue<BehaviorDraft | null>(`behavior-editor:${engine.id}:${account.id}`, null);
  const persistDraft = (next: BehaviorDraft) => {
    setModelChoice(next.modelChoice);
    setEffortChoice(next.effortChoice);
    setOptionChoices(next.optionChoices);
    setStoredDraft(next);
  };

  const query = {
    ...(account.id !== engine.id ? { account: account.id } : {}),
    ...(projectId ? { project_id: projectId } : {}),
    ...(roleFocus ? { role: roleFocus } : {}),
  };
  const behavior = useAsync<ProviderBehaviorView>(
    `provider-behavior:${engine.id}:${account.id}:${projectId}:${roleFocus}`,
    (signal) => api.providerBehavior(engine.id, query, signal),
    { fresh: true },
  );
  const view = behavior.data;
  const rows = view ? buildRows(view, effectiveMatrix, models) : [];
  const reasoningRow = reasoningRowOf(rows);
  const otherRows = otherRowsOf(rows);
  const readback = view?.readback ?? effectiveMatrix?.readback ?? "none";
  const readbackOverride = (readback === "confirmed" && effectiveMatrix?.reasoning.kind === "enumeration" && effectiveMatrix.reasoning.option_id === undefined && Boolean(reasoningRow));
  const readbackText = readback === "none" ? "none declared" : readbackOverride ? "not confirmed by the provider" : readback === "confirmed" ? "declared by the capability matrix" : "not confirmed by the provider";
  const currentModel = list.find((model) => model.id === view?.model) ?? list.find((model) => model.is_default) ?? list[0] ?? null;
  const modelLabel = currentModel?.label ?? view?.model ?? "No model selected";
  const unavailable = view?.saved_unavailable ?? [];
  const firstBad = unavailable[0];
  const badRow = firstBad ? rows.find((row) => row.key === firstBad.option || (firstBad.option === "effort" && row.key !== "model" && row.key !== "service_tier")) ?? null : null;
  const badLabels = badRow ? offeredLabels(badRow.raw, models, view?.model, effectiveMatrix).labels : {};
  const badLabel = firstBad ? labelOf(firstBad.value, badLabels) : "";
  const savedMissingTitle = firstBad ? (firstBad.option === "model" ? `Saved model ${badLabel} isn’t in the model list` : `Saved choice ${badLabel} isn’t offered for ${modelLabel}`) : "";
  const anyUnconfirmed = rows.some((row) => row.confirmed.label === "Unconfirmed");
  const offersOff = rows.some((row) => row.offeredIds.includes("off"));
  const isVariant = effectiveMatrix?.reasoning.kind === "named_variant";
  const variantValue = isVariant ? (reasoningRow?.invalidSaved ?? (reasoningRow?.requestedRaw && !reasoningRow.offeredIds.includes(reasoningRow.requestedRaw) ? reasoningRow.requestedRaw : "") ?? "") : "";
  const missing = effectiveMatrix?.missing ?? [];
  // The role table marks the applied role when the behavior view reports its saved selection as unavailable.
  const projectRoleLayer = view?.layers.find((layer) => layer.layer === "project_role");
  const replacementRole = projectRoleLayer?.applied && unavailable.length > 0 ? roleFocus || null : null;
  const roleCaps = record?.role_capabilities ?? null;
  const roleFit = roleCaps ? (roleCaps.follow_up && roleCaps.steer && roleCaps.stop && roleCaps.resume && roleCaps.skills ? "Chat · Chief · Crew roles" : "Chat only") : "Unknown";
  const offers = reasonRowOffers();

  function reasonRowOffers() {
    const offeredModels = rows.find((row) => row.key === "model")?.offeredIds ?? [];
    const offeredEffort = reasoningRow ? offeredLabels(reasoningRow.raw, models, modelChoice || view?.model, effectiveMatrix) : { ids: [], labels: {} };
    return { offeredModels, effortIds: offeredEffort.ids, effortLabels: offeredEffort.labels as Record<string, string> };
  }

  // Start the account-default editor from the saved default when it is offered; otherwise from the effective model and Default.
  useEffect(() => {
    if (!view || rows.length === 0) return;
    if (storedDraft) {
      setModelChoice(storedDraft.modelChoice);
      setEffortChoice(storedDraft.effortChoice);
      setOptionChoices(storedDraft.optionChoices);
      return;
    }
    const offeredModels = rows.find((row) => row.key === "model")?.offeredIds ?? [];
    const requestedModel = view.options.find((option) => option.id === "model")?.requested;
    const initialModel = requestedModel && offeredModels.includes(requestedModel) ? requestedModel : (view.model && offeredModels.includes(view.model) ? view.model : offeredModels[0] ?? "");
    setModelChoice(initialModel);
    const reasoning = reasoningRowOf(rows);
    const offeredEffort = reasoning ? optionsForModel(reasoning, models, initialModel, effectiveMatrix).ids : [];
    const requestedEffort = reasoning?.requestedRaw ?? null;
    setEffortChoice(reasoning && requestedEffort && offeredEffort.includes(requestedEffort) && !reasoning.invalidSaved ? requestedEffort : "default");
    const next: Record<string, string> = {};
    for (const row of otherRowsOf(rows)) {
      const offered = optionsForModel(row, models, initialModel, effectiveMatrix).ids;
      const requested = row.requestedRaw;
      next[row.key] = requested && offered.includes(requested) && !row.invalidSaved ? requested : "default";
    }
    setOptionChoices(next);
    // Re-seed only when there is no unsent draft and the saved default or the layer changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [view?.generation, view?.selection.model, view?.selection.effort?.id, selectedId, roleFocus, storedDraft]);

  useEffect(() => { setError(null); setNotice(null); }, [selectedId, roleFocus, projectId]);

  const reloadView = async (): Promise<void> => {
    try {
      const fresh = await api.providerBehavior(engine.id, query);
      behavior.setData(fresh);
    } catch {
      // Keep the last good view; the error message explains the failed write.
    }
  };

  const saveDefault = async () => {
    if (!view) return;
    setBusy("save");
    setError(null);
    setNotice(null);
    const options: Record<string, string> = {};
    for (const row of otherRows) {
      const value = optionChoices[row.key];
      if (value && value !== "default") options[row.key] = value;
    }
    const body: SetProviderBehavior = { model: modelChoice === "" ? "default" : modelChoice, effort: effortChoice, options, expected_generation: view.generation };
    if (account.id !== engine.id) body.account = account.id;
    try {
      await api.setProviderBehavior(engine.id, body);
      await reloadView();
      setStoredDraft(null);
      const modelText = list.find((model) => model.id === modelChoice)?.label ?? modelChoice;
      setNotice(`Account default saved for ${accountName}: ${modelText}${effortChoice !== "default" ? ` · ${labelOf(effortChoice, offers.effortLabels)}` : " · effort Default"}.`);
    } catch (failure) {
      const apiFailure = failure instanceof ApiFailure ? failure : null;
      if (apiFailure?.code === "model_generation_stale") {
        await reloadView();
        setError("The saved model choice changed since it was read. The new view is shown; review it and save again.");
      } else setError(apiFailure?.message ?? "The account default could not be saved.");
    } finally {
      setBusy(null);
    }
  };

  const clearDefault = async () => {
    setBusy("clear");
    setError(null);
    setNotice(null);
    try {
      await api.clearProviderBehavior(engine.id, account.id !== engine.id ? account.id : undefined);
      await reloadView();
      setStoredDraft(null);
      setNotice("Account default cleared; the harness default applies again.");
    } catch (failure) {
      setError(failure instanceof ApiFailure ? failure.message : "The account default could not be cleared.");
    } finally {
      setBusy(null);
    }
  };

  const chooseModel = (next: string) => {
    persistDraft({ modelChoice: next, effortChoice: "default", optionChoices: Object.fromEntries(otherRows.map((row) => [row.key, "default"])) });
  };

  const focusEditor = () => {
    const root = editorRef.current;
    if (!root) return;
    root.scrollIntoView?.({ block: "nearest" });
    root.querySelector<HTMLElement>("select, input")?.focus();
  };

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
        <span>Effective model <b>{modelLabel}</b></span>
        <span>Readback <b>{readbackText}</b></span>
      </SummaryStrip>
      {behavior.status === "error" && !view ? (
        <Callout title="Couldn't read behavior" tone="alert" role="alert" actions={<NativeButton size="sm" onClick={() => behavior.reload()}>Retry</NativeButton>}>
          <p>{behavior.error?.message ?? "The service did not answer."}</p>
        </Callout>
      ) : null}
      {behavior.status === "loading" && !view ? <p className="pw-muted" role="status">Reading behavior…</p> : null}
      {view ? (
        <>
          {behavior.error ? <p className="pw-error" role="alert">{behavior.error.message}</p> : null}
          <Facts items={[
            ["Effective selection", `${modelLabel}${view.selection.effort?.id ? ` · ${view.selection.effort.id}` : " · effort Default"}${Object.entries(view.selection.options ?? {}).map(([key, value]) => ` · ${key}=${value}`).join("")}`],
            ["Saved account default", view.generation === "none" ? "None — harness default applies" : `generation ${view.generation}`],
            ["Readback", readbackText],
            ["Applies", "Next turn (a turn override applies now when no run is active)"],
            ["Role fit", roleFit],
          ]} />
          {family === "claude" ? (
            <Facts items={[
              ["Active login", authText(account, record)],
              ["Backend", instance?.base_url ? "Anthropic-compatible router" : "Anthropic API via Claude Code"],
              ["Model alias", currentModel?.label ?? "Not reported"],
              ["Resolved model", currentModel?.id ?? "Not reported"],
              ["Effective source", "Claude Code’s own settings; precedence is not read by Orbyn"],
              ["Environment overrides", "Not reported by the service"],
              ["Last read", models ? `${formatProbeTime(models.checked_at)} · ${models.source === "engine" ? "live" : models.source}` : "Not read yet"],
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

          <NativePolicySection
            policy={nativePolicyOf(view as ProviderBehaviorView & { native_policy?: NativePolicyView | null })}
            accountName={view.account ? accountName : undefined}
            onOpenConfig={onOpenConfig}
          />

          <h3 className="pw-h">Requested, sent and confirmed</h3>
          <div className="pw-table-wrap">
            <table className="pw-table pw-behavior-table" aria-label="Requested, sent and confirmed values">
              <thead>
                <tr><th scope="col">Control</th><th scope="col">Requested</th><th scope="col">Sent</th><th scope="col">Confirmed</th><th scope="col">Offered</th><th scope="col">Applies</th></tr>
              </thead>
              <tbody>
                {rows.map((row) => (
                  <tr key={row.key}>
                    <th scope="row"><b>{row.label}</b><small>{row.key}</small></th>
                    <td>{row.requested}</td>
                    <td><code className="pw-code">{row.sent}</code></td>
                    <td><TonePill tone={row.confirmed.tone} label={row.confirmed.label} /></td>
                    <td><small>Offered: {row.offeredText}{row.note ? ` · ${row.note}` : ""}</small></td>
                    <td>{row.applies}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
          <p className="pw-muted">
            Requested is the saved Orbyn-only account default; Sent and Confirmed come from the last actual turn for this connection and stay
            absent until a turn has run. Confirmed follows the engine’s declared readback; Unconfirmed means the provider did not report the
            applied value. {view.notes && view.notes.length > 0 ? `Service notes: ${view.notes.join(" ")}` : ""}
          </p>

          <h3 className="pw-h">Selection layers</h3>
          <div className="pw-table-wrap">
            <table className="pw-table pw-behavior-table" aria-label="Selection layers">
              <thead>
                <tr><th scope="col">Layer</th><th scope="col">Applied</th><th scope="col">Selection</th><th scope="col">Note</th></tr>
              </thead>
              <tbody>
                {view.layers.map((layer) => (
                  <tr key={layer.layer}>
                    <th scope="row"><b>{LAYER_LABEL[layer.layer] ?? layer.layer}</b></th>
                    <td><TonePill tone={layer.applied ? "good" : "muted"} label={layer.applied ? "Applied" : "Not applied"} /></td>
                    <td>{layer.selection ? `${layer.selection.model || "no model"}${layer.selection.effort?.id ? ` · ${layer.selection.effort.id}` : ""}` : "—"}</td>
                    <td>{layer.note ?? "—"}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>

          {unavailable.length > 0 ? (
            <Callout
              title={savedMissingTitle}
              tone="warn"
              actions={<>
                <NativeButton size="sm" variant="primary" onClick={focusEditor}>Choose a replacement</NativeButton>
                <NativeButton size="sm" onClick={onOpenModels}>See thinking map</NativeButton>
              </>}
            >
              <p>
                <TonePill tone="wait" label="Replacement required" /> {badLabel} stays preserved and visible; Orbyn does not downgrade it to
                another level and the service never silently falls back to the harness default. Choose an offered value below (or move to a model
                that offers it) and save; the choice is kept until you change it.
                {unavailable.length > 1 ? ` Also unavailable: ${unavailable.slice(1).map((bad) => `${bad.option} ${bad.value}`).join(", ")}.` : ""}
              </p>
            </Callout>
          ) : null}
          {unavailable.length === 0 && (list.length > 1 || (effectiveMatrix?.reasoning.values?.length ?? 0) > 0) ? (
            <Callout title="Model switch invalidates effort">
              <p>
                Switching models recomputes the offered values before anything is sent. A changed model drops the saved effort and options
                unless new ones are stated; a higher layer replaces all three, so a model switch never inherits a lower layer’s effort.
              </p>
            </Callout>
          ) : null}
          {anyUnconfirmed ? (
            <Callout title="Unconfirmed is a visible state, not a failure" tone="warn">
              <p>
                The provider did not report the applied value, so the value stays visible and reads Unconfirmed. A saved value the current model
                no longer offers is also shown Unconfirmed rather than claimed as applied. Orbyn re-reads model controls after a model change and
                discards stale responses.
              </p>
            </Callout>
          ) : null}
          {offersOff ? (
            <Callout title="Default and Off are different">
              <p>
                Default clears the saved value (or sends the advertised default sentinel). Off sends the explicit disabled value. The selector
                keeps them separate, and explicit Off is never collapsed into Default.
              </p>
            </Callout>
          ) : null}

          <h3 className="pw-h">Account default</h3>
          <div className="pw-box" ref={editorRef}>
            <b>Orbyn-only account default for {accountName}</b>
            <p>
              Saves only Orbyn’s own default for this connection; provider files stay untouched. A changed model drops the saved effort and
              options unless you state new ones here. Effort Default clears it; Off stays explicit. The next turn uses the saved default
              unless a higher layer (turn override, pinned assignment or project role) applies.
            </p>
            <div className="pw-inline-form">
              <label className="pw-field" htmlFor="pw-behavior-model">
                Account default model
                <select id="pw-behavior-model" value={modelChoice} disabled={busy !== null} onChange={(event) => chooseModel(event.target.value)}>
                  {offers.offeredModels.map((id) => <option key={id} value={id}>{list.find((model) => model.id === id)?.label ?? id}</option>)}
                </select>
              </label>
              {reasoningRow ? (
                <label className="pw-field" htmlFor="pw-behavior-effort">
                  Account default {reasoningRow.label.toLowerCase()}
                  <select id="pw-behavior-effort" value={effortChoice} disabled={busy !== null} onChange={(event) => persistDraft({ modelChoice, effortChoice: event.target.value, optionChoices })}>
                    <option value="default">Default</option>
                    {offers.effortIds.map((id) => <option key={id} value={id}>{labelOf(id, offers.effortLabels)}</option>)}
                  </select>
                </label>
              ) : null}
              {otherRows.map((row) => {
                const offered = optionsForModel(row, models, modelChoice, effectiveMatrix);
                return (
                  <label className="pw-field" key={row.key} htmlFor={`pw-behavior-${row.key.replace(/[^a-z0-9]/gi, "-")}`}>
                    Account default {row.label.toLowerCase()}
                    <select
                      id={`pw-behavior-${row.key.replace(/[^a-z0-9]/gi, "-")}`}
                      value={optionChoices[row.key] ?? "default"}
                      disabled={busy !== null}
                      onChange={(event) => persistDraft({ modelChoice, effortChoice, optionChoices: { ...optionChoices, [row.key]: event.target.value } })}
                    >
                      <option value="default">Default</option>
                      {offered.ids.map((id) => <option key={id} value={id}>{labelOf(id, offered.labels)}</option>)}
                    </select>
                  </label>
                );
              })}
              <NativeButton size="sm" variant="primary" busy={busy === "save"} disabled={busy !== null || modelChoice === ""} onClick={() => void saveDefault()}>Save account default</NativeButton>
              <NativeButton size="sm" busy={busy === "clear"} disabled={busy !== null || view.generation === "none"} onClick={() => void clearDefault()}>Clear account default</NativeButton>
            </div>
            {view.generation === "none" ? <p className="pw-muted">No Orbyn-only account default is saved; the harness default applies.</p> : null}
          </div>
          {error ? <Callout title="Account default wasn’t saved" tone="alert" role="alert"><p>{error}</p></Callout> : null}
          {notice ? <Callout title="Account default updated" tone="ok"><p>{notice}</p></Callout> : null}

          {isVariant ? (
            <>
              <div className="pw-inline-form">
                <label className="pw-field">
                  <span>Custom variant ID</span>
                  <input value={variantValue} readOnly placeholder="team-review" aria-describedby="pw-variant-note" />
                </label>
                <NativeButton size="sm" variant="primary" disabled aria-describedby="pw-variant-note">Save variant</NativeButton>
                <NativeButton size="sm" disabled aria-describedby="pw-variant-note">Remove custom variant</NativeButton>
              </div>
              <p className="pw-muted" id="pw-variant-note">
                Custom variant IDs are preserved and shown, and an endpoint may ignore one. This model’s offered variants are listed below; the
                account-default editor can save only offered variants, so a custom variant saved outside the list stays read-only here until replaced.
              </p>
            </>
          ) : null}
          {family === "antigravity" ? (
            <>
              <Callout title="A CLI command is not an ACP option" tone="warn">
                <p>
                  The CLI’s effort command does not establish that the ACP option applies. ACP returns no stable option id, so Orbyn shows
                  Unconfirmed even after a turn and re-reads after the next turn. It never presents the CLI value as confirmed.
                </p>
              </Callout>
              <Callout title="Effort is scoped to the current model" tone="warn" actions={<NativeButton size="sm" onClick={onOpenModels}>Review models</NativeButton>}>
                <p>
                  Switching models recomputes the offered values before anything is sent. A saved value the new model does not offer stays preserved
                  and asks for a replacement before sending. Effort refreshes after every model switch.
                </p>
              </Callout>
              <Callout title="What this adapter does not declare">
                <p>
                  Antigravity exposes no provider-native MCP or tool controls through this ACP option. Orbyn shows what it can verify and does not
                  copy controls from another engine. Quota appears in Limits only where the provider reports it.
                </p>
              </Callout>
            </>
          ) : null}
          {family === "codex" ? (
            <Callout title="Advertised defaults are never overridden">
              <p>
                A model’s default effort is the advertised default from its model list. The value sent is the one chosen; the advertised default is
                sent as the default sentinel, never a hard-coded Medium.
              </p>
            </Callout>
          ) : null}
          {isVariant ? (
            <>
              <Callout title="Controls and prices belong to the account" tone="warn" actions={<NativeButton size="sm" onClick={onOpenModels}>Compare accounts</NativeButton>}>
                <p>
                  On another account the same model ID can offer different variants, context and prices. Switching accounts does not copy a variant
                  or tier. Prices are not reported by the service in this view.
                </p>
              </Callout>
              <Callout title="Variant is not effort">
                <p>
                  Where the model also exposes a reasoning effort, that control stays separate from the variant and the service tier. Each field has
                  its own requested, sent, confirmed and applies value.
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
                  ultracode and ultrathink are prompt text and never appear as a confirmed effort or variant. Orbyn never injects them from a saved
                  setting; they reach a model only when a person types them in a prompt.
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
                  Changing the provider or model re-reads the offered thinking values before anything is sent. A saved choice that the new pair does
                  not offer is preserved visibly until replaced; stale model responses are discarded.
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
              Effort is a provider-native enumeration. A thinking toggle, numeric budget, variant or service tier appears only where the model
              declares it. Permissions, MCP and tool controls appear only when the provider supports them. Not offered by this adapter:{" "}
              {missing.length > 0 ? missing.join(", ") : "none listed"}.
              {effectiveMatrix?.unverified ? " This capability row has no tested runtime version; its controls are declared, not verified." : ""}
            </p>
          </Callout>
          <RoleDefaults
            family={family}
            engineId={engine.id}
            providerLabel={engine.name}
            models={baseModels}
            projects={projects}
            projectId={projectId}
            onProjectChange={setProjectId}
            roleFocus={roleFocus}
            onRoleFocus={setRoleFocus}
            replacementRole={replacementRole}
            onChanged={() => { void reloadView(); }}
          />
        </>
      ) : null}
    </div>
  );
}
