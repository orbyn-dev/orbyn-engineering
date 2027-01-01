import { ChevronRight, Plus, Trash2 } from "lucide-react";
import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { canSendPersonKey } from "../../../../api/personKey";
import type { ForgeHostAccount } from "../../../../generated/ForgeHostAccount";
import type { ForgeIdentityRule } from "../../../../generated/ForgeIdentityRule";
import type { ForgeIdentityScope } from "../../../../generated/ForgeIdentityScope";
import type { ForgeStatus } from "../../../../generated/ForgeStatus";
import { toFailure, useAsync } from "../../../../lib/useAsync";
import { NativeButton, NativeSelect, type NativeSelectOption } from "../../../../ui/native";
import { forgeIdentityEndpoints } from "../../api";
import "../../rows/advancedGroup.css";
import "../../../../product/ui/forge-identity/forgeIdentityBanner.css";
import "./forgeIdentityRules.css";

/** Returns structured host accounts directly when the backend supplies them (even when empty), failing closed. */
export function extractGitHubHostAccounts(forges?: ForgeStatus[]): ForgeHostAccount[] {
  const github = forges?.find((forge) => forge.id === "github");
  if (!github) return [];
  if (github.host_accounts !== undefined) return github.host_accounts;
  return github.accounts.map((account, index) => ({
    host: "github.com",
    account,
    active: index === 0,
    available: true,
  }));
}

function accountOptionsFor(accounts: ForgeHostAccount[], currentAccount?: string): NativeSelectOption[] {
  const seen = new Set<string>();
  const options: NativeSelectOption[] = [];
  for (const entry of accounts) {
    if (seen.has(entry.account)) continue;
    seen.add(entry.account);
    options.push({
      value: entry.account,
      label: entry.available ? `@${entry.account}` : `@${entry.account} (unavailable)`,
      description: entry.active ? "Active CLI account" : entry.available ? "Signed in" : "Logged out or revoked",
      disabled: !entry.available,
    });
  }
  if (currentAccount && !seen.has(currentAccount)) {
    options.unshift({
      value: currentAccount,
      label: `@${currentAccount} (unavailable)`,
      description: "Logged out or revoked",
      disabled: true,
    });
  }
  return options;
}

export function ForgeIdentityRules({
  forges,
  offline,
  rulesVersion = 0,
  onRulesChanged,
}: {
  forges?: ForgeStatus[];
  offline: boolean;
  rulesVersion?: number;
  onRulesChanged?: () => void;
}) {
  const rulesState = useAsync("forge-identity-rules", (signal) => forgeIdentityEndpoints.forgeIdentityRules(signal));
  const [busyKey, setBusyKey] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);
  const [newScope, setNewScope] = useState<Extract<ForgeIdentityScope, "owner" | "repository">>("owner");
  const [newHost, setNewHost] = useState("github.com");
  const [newTarget, setNewTarget] = useState("");
  const [newAccount, setNewAccount] = useState("");
  const seenVersion = useRef(rulesVersion);
  const mountedRef = useRef(true);
  const inFlightRef = useRef(false);
  const addTargetInputRef = useRef<HTMLInputElement>(null);
  const latestDraftRef = useRef({ adding, scope: newScope, host: newHost, target: newTarget, account: newAccount });
  const canMutate = canSendPersonKey();

  useEffect(() => {
    mountedRef.current = true;
    return () => {
      mountedRef.current = false;
    };
  }, []);

  useLayoutEffect(() => {
    latestDraftRef.current = { adding, scope: newScope, host: newHost, target: newTarget, account: newAccount };
  });

  useEffect(() => {
    if (seenVersion.current !== rulesVersion) {
      seenVersion.current = rulesVersion;
      rulesState.reload();
    }
  }, [rulesVersion, rulesState]);

  const hostAccounts = useMemo(() => extractGitHubHostAccounts(forges), [forges]);
  const hosts = useMemo(() => {
    const set = new Set<string>();
    for (const entry of hostAccounts) set.add(entry.host);
    for (const rule of rulesState.data ?? []) {
      if (rule.provider === "github") set.add(rule.host);
    }
    if (set.size === 0) set.add("github.com");
    return [...set].sort();
  }, [hostAccounts, rulesState.data]);

  const rules = useMemo(
    () => (rulesState.data ?? []).filter((rule) => rule.provider === "github"),
    [rulesState.data],
  );

  const scopedRules = useMemo(
    () =>
      rules
        .filter((rule) => rule.scope !== "host_default")
        .sort((a, b) => (a.scope === b.scope ? a.target.localeCompare(b.target) : a.scope === "owner" ? -1 : 1)),
    [rules],
  );

  const accountsForHost = (host: string) => hostAccounts.filter((entry) => entry.host === host);
  const isAvailable = (host: string, account: string) =>
    accountsForHost(host).some((entry) => entry.account === account && entry.available);

  const saveRule = async (
    key: string,
    body: { host: string; scope: ForgeIdentityScope; target: string; account: string },
  ): Promise<boolean> => {
    if (!canMutate || offline || busyKey || inFlightRef.current) return false;
    inFlightRef.current = true;
    setBusyKey(key);
    setError(null);
    try {
      await forgeIdentityEndpoints.upsertForgeIdentityRule({ provider: "github", ...body });
      if (!mountedRef.current) return false;
      rulesState.reload();
      onRulesChanged?.();
      return true;
    } catch (cause) {
      if (mountedRef.current) {
        setError(toFailure(cause).message);
      }
      return false;
    } finally {
      inFlightRef.current = false;
      if (mountedRef.current) {
        setBusyKey(null);
      }
    }
  };

  const removeRule = async (rule: ForgeIdentityRule, index: number, trigger: HTMLButtonElement) => {
    if (!canMutate || offline || busyKey || inFlightRef.current) return;
    inFlightRef.current = true;
    if (trigger.contains(document.activeElement)) pendingRemoveFocus.current = { id: rule.id, index };
    setBusyKey(rule.id);
    setError(null);
    try {
      await forgeIdentityEndpoints.deleteForgeIdentityRule(rule.id);
      if (!mountedRef.current) return;
      rulesState.reload();
      onRulesChanged?.();
    } catch (cause) {
      if (pendingRemoveFocus.current?.id === rule.id) pendingRemoveFocus.current = null;
      if (mountedRef.current) {
        setError(toFailure(cause).message);
      }
    } finally {
      inFlightRef.current = false;
      if (mountedRef.current) {
        setBusyKey(null);
      }
    }
  };

  const openAddForm = () => {
    if (!canMutate || offline || busyKey !== null || inFlightRef.current) return;
    if (adding) {
      addTargetInputRef.current?.focus({ preventScroll: true });
      return;
    }
    const defaultHost = hosts[0] ?? "github.com";
    const firstAvailable = accountsForHost(defaultHost).find((entry) => entry.available)?.account ?? "";
    setNewHost(defaultHost);
    setNewAccount(firstAvailable);
    setNewTarget("");
    setError(null);
    setAdding(true);
  };

  const submitAdd = async (trigger: HTMLButtonElement) => {
    if (!canMutate || offline || busyKey !== null || inFlightRef.current) return;
    const target = newTarget.trim();
    if (!target || !newAccount) {
      setError("Enter a target and choose an account.");
      return;
    }
    const submitted = {
      scope: newScope,
      host: newHost,
      target: newTarget,
      account: newAccount,
    };
    pendingAddCloseFocus.current = trigger.contains(document.activeElement);
    const saved = await saveRule("add", {
      host: submitted.host,
      scope: submitted.scope,
      target,
      account: submitted.account,
    });
    if (!mountedRef.current) return;
    if (saved) {
      const current = latestDraftRef.current;
      const unchanged =
        current.adding &&
        current.scope === submitted.scope &&
        current.host === submitted.host &&
        current.target === submitted.target &&
        current.account === submitted.account;
      if (unchanged) {
        setAdding(false);
        setNewTarget("");
      } else {
        pendingAddCloseFocus.current = false;
      }
    } else {
      pendingAddCloseFocus.current = false;
    }
  };

  const availableForNewHost = accountsForHost(newHost).filter((entry) => entry.available);
  const savingAdd = busyKey === "add";
  const controlsDisabled = !canMutate || offline || busyKey !== null;
  const anyBlocked = rules.some((rule) => !isAvailable(rule.host, rule.account));
  const shouldAutoExpand = hostAccounts.length > 1 || scopedRules.length > 0 || anyBlocked || adding;
  const [userOpen, setUserOpen] = useState<boolean | null>(null);
  const open = userOpen ?? shouldAutoExpand;
  const bodyId = useId();
  const summaryId = useId();
  const rootRef = useRef<HTMLDivElement | null>(null);
  const toggleBtnRef = useRef<HTMLButtonElement>(null);
  const addRuleBtnRef = useRef<HTMLButtonElement>(null);
  const removeBtnRefs = useRef<Map<string, HTMLButtonElement>>(new Map());
  const pendingAddCloseFocus = useRef(false);
  const pendingRemoveFocus = useRef<{ id: string; index: number } | null>(null);

  useEffect(() => {
    if (adding || busyKey !== null || !pendingAddCloseFocus.current) return;
    pendingAddCloseFocus.current = false;
    const active = document.activeElement;
    if (active === null || active === document.body || active === document.documentElement) {
      (open && !addRuleBtnRef.current?.disabled ? addRuleBtnRef.current : toggleBtnRef.current)?.focus({ preventScroll: true });
    }
  }, [adding, busyKey, open]);

  useEffect(() => {
    const pending = pendingRemoveFocus.current;
    if (!pending || busyKey !== null || scopedRules.some((rule) => rule.id === pending.id)) return;
    pendingRemoveFocus.current = null;
    const active = document.activeElement;
    if (active !== null && active !== document.body && active !== document.documentElement) return;
    const nextRule = scopedRules[Math.min(pending.index, scopedRules.length - 1)];
    if (nextRule) removeBtnRefs.current.get(nextRule.id)?.focus({ preventScroll: true });
    else (open && !addRuleBtnRef.current?.disabled ? addRuleBtnRef.current : toggleBtnRef.current)?.focus({ preventScroll: true });
  }, [scopedRules, busyKey, open]);

  useEffect(() => {
    const node = rootRef.current;
    if (!node) return;
    const onReveal = () => setUserOpen(true);
    node.addEventListener("reveal-setting", onReveal);
    return () => node.removeEventListener("reveal-setting", onReveal);
  }, []);

  const disclosureSummary = scopedRules.length > 0
    ? `${scopedRules.length} custom ${scopedRules.length === 1 ? "rule" : "rules"} · ${hosts.join(", ")}`
    : hostAccounts.length === 1
      ? `@${hostAccounts[0]!.account} · no custom rules`
      : hostAccounts.length > 1
        ? `${hostAccounts.length} accounts · ${hosts.join(", ")}`
        : "No custom rules";

  return (
    <div ref={rootRef} className="set-adv" id="source-control-github-account-rules" tabIndex={-1}>
      <button
        ref={toggleBtnRef}
        type="button"
        className="set-adv-toggle"
        aria-label="GitHub account rules"
        aria-describedby={summaryId}
        aria-expanded={open}
        aria-controls={bodyId}
        onClick={() => setUserOpen(!open)}
      >
        <ChevronRight size={14} aria-hidden className="set-adv-chevron" data-open={open || undefined} />
        <span className="set-adv-label">GitHub account rules</span>
        <span id={summaryId} className="set-adv-summary">{disclosureSummary}</span>
      </button>
      <div id={bodyId} className="set-adv-body" hidden={!open}>
        <section
          className="fi-rules-section"
          role="region"
          aria-label="GitHub account rules"
          data-github-identity-rules="active"
        >
          <div className="fi-rules-head">
            <div className="fi-rules-title">
              <p className="fi-rules-sub">
                Precedence: Repository override → Org/Owner rule → Host default.
              </p>
            </div>
            <NativeButton
              ref={addRuleBtnRef}
              size="sm"
              disabled={controlsDisabled || hostAccounts.every((entry) => !entry.available)}
              icon={<Plus size={13} strokeWidth={1.75} aria-hidden />}
              onClick={openAddForm}
            >
              Add rule
            </NativeButton>
          </div>

      {!canMutate ? (
        <p className="fi-rules-sub" role="status">Open the desktop app to edit account rules.</p>
      ) : null}

      {error ? <p className="fi-rule-alert" role="alert">{error}</p> : null}

      {adding && canMutate ? (
        <div className="fi-add-form" role="region" aria-label="Add GitHub account rule">
          <div className="fi-add-grid">
            <div className="fi-add-field">
              <span>Scope</span>
              <NativeSelect
                ariaLabel="Rule scope"
                value={newScope}
                disabled={savingAdd}
                options={[
                  { value: "owner", label: "Org / Owner" },
                  { value: "repository", label: "Repository" },
                ]}
                onChange={(val) => setNewScope(val as "owner" | "repository")}
              />
            </div>
            {hosts.length > 1 ? (
              <div className="fi-add-field">
                <span>Host</span>
                <NativeSelect
                  ariaLabel="Rule host"
                  value={newHost}
                  disabled={savingAdd}
                  options={hosts.map((host) => ({ value: host, label: host }))}
                  onChange={(host) => {
                    setNewHost(host);
                    setNewAccount(accountsForHost(host).find((entry) => entry.available)?.account ?? "");
                  }}
                />
              </div>
            ) : null}
            <label className="fi-add-field">
              <span>{newScope === "owner" ? "Org or owner" : "Repository (owner/repo)"}</span>
              <input
                ref={addTargetInputRef}
                type="text"
                value={newTarget}
                disabled={savingAdd}
                placeholder={newScope === "owner" ? "team" : "team/a"}
                onChange={(event) => setNewTarget(event.target.value)}
              />
            </label>
            <div className="fi-add-field">
              <span>Account</span>
              <NativeSelect
                ariaLabel="Rule account"
                value={newAccount}
                disabled={savingAdd}
                placeholder="Choose account…"
                options={accountOptionsFor(availableForNewHost)}
                onChange={setNewAccount}
              />
            </div>
          </div>
          <div className="fi-add-actions">
            <NativeButton size="sm" onClick={(event) => { pendingAddCloseFocus.current = event.currentTarget.contains(document.activeElement); setAdding(false); }} disabled={savingAdd}>
              Cancel
            </NativeButton>
            <NativeButton
              size="sm"
              variant="primary"
              busy={savingAdd}
              focusableWhenBusy
              disabled={offline || (busyKey !== null && !savingAdd) || !newTarget.trim() || !newAccount}
              onClick={(event) => void submitAdd(event.currentTarget)}
            >
              Save rule
            </NativeButton>
          </div>
        </div>
      ) : null}

      {rulesState.status === "loading" && !rulesState.data ? (
        <p className="fi-rules-sub" role="status">Loading account rules…</p>
      ) : rulesState.status === "error" ? (
        <p className="fi-rule-alert" role="alert">Couldn’t load account rules. {rulesState.error.message}</p>
      ) : (
        <ul className="fi-rules-list" aria-label="GitHub identity resolution rules">
          {hosts.map((host) => {
            const defaultRule = rules.find((rule) => rule.scope === "host_default" && rule.host === host);
            const accounts = accountsForHost(host);
            const blocked = Boolean(defaultRule && !isAvailable(host, defaultRule.account));
            const options = accountOptionsFor(accounts, defaultRule?.account);
            return (
              <li
                key={`host:${host}`}
                className="fi-rule-item"
                data-rule-scope="host-default"
                data-identity-status={blocked ? "blocked" : "ready"}
              >
                <div className="fi-rule-top">
                  <div className="fi-rule-meta">
                    <strong>Host default</strong>
                    <span className="fi-rule-target">{host} · fallback when no org or repo rule matches</span>
                  </div>
                  {blocked ? (
                    <span className="fi-pill fi-pill-blocked" role="alert" data-identity-status="blocked">
                      Unavailable
                    </span>
                  ) : defaultRule ? (
                    <span className="fi-pill fi-pill-ready" data-identity-status="ready">
                      Verified
                    </span>
                  ) : null}
                </div>
                <div className="fi-rule-controls">
                  <div className="fi-rule-select-wrap">
                    <NativeSelect
                      ariaLabel={`Host default account for ${host}`}
                      value={defaultRule?.account ?? ""}
                      placeholder="Select host default account…"
                      disabled={controlsDisabled || options.length === 0}
                      options={options}
                      onChange={(account) =>
                        void saveRule(`host:${host}`, { host, scope: "host_default", target: "*", account })
                      }
                    />
                  </div>
                </div>
                {blocked && defaultRule ? (
                  <p className="fi-rule-alert" role="alert">
                    Pinned account @{defaultRule.account} is unavailable (logged out or revoked). Choose an active account or sign back in.
                  </p>
                ) : null}
              </li>
            );
          })}

          {scopedRules.map((rule, index) => {
            const accounts = accountsForHost(rule.host);
            const blocked = !isAvailable(rule.host, rule.account);
            const options = accountOptionsFor(accounts, rule.account);
            const scopeLabel = rule.scope === "owner" ? "Org/Owner rule" : "Repository rule";
            const targetDisplay = rule.scope === "owner" ? `${rule.host}/${rule.target}/*` : `${rule.host}/${rule.target}`;
            return (
              <li
                key={rule.id}
                className="fi-rule-item"
                data-rule-scope={rule.scope === "owner" ? "org-owner" : "repository-override"}
                data-identity-status={blocked ? "blocked" : "ready"}
              >
                <div className="fi-rule-top">
                  <div className="fi-rule-meta">
                    <strong>{scopeLabel}</strong>
                    <span className="fi-rule-target">{targetDisplay}</span>
                  </div>
                  {blocked ? (
                    <span className="fi-pill fi-pill-blocked" role="alert" data-identity-status="blocked">
                      Unavailable
                    </span>
                  ) : (
                    <span className="fi-pill fi-pill-ready" data-identity-status="ready">
                      Verified
                    </span>
                  )}
                </div>
                <div className="fi-rule-controls">
                  <div className="fi-rule-select-wrap">
                    <NativeSelect
                      ariaLabel={`${scopeLabel} account for ${rule.host}/${rule.target}`}
                      value={rule.account}
                      disabled={controlsDisabled}
                      options={options}
                      onChange={(account) =>
                        void saveRule(rule.id, { host: rule.host, scope: rule.scope, target: rule.target, account })
                      }
                    />
                  </div>
                  <NativeButton
                    ref={(el) => { if (el) removeBtnRefs.current.set(rule.id, el); else removeBtnRefs.current.delete(rule.id); }}
                    size="sm"
                    disabled={controlsDisabled}
                    icon={<Trash2 size={13} strokeWidth={1.6} aria-hidden />}
                    onClick={(event) => void removeRule(rule, index, event.currentTarget)}
                    aria-label={`Remove rule for ${rule.target}`}
                  >
                    Remove
                  </NativeButton>
                </div>
                {blocked ? (
                  <p className="fi-rule-alert" role="alert">
                    Pinned account @{rule.account} is unavailable (logged out or revoked). Re-authenticate or switch accounts.
                  </p>
                ) : null}
              </li>
            );
          })}
        </ul>
      )}
        </section>
      </div>
    </div>
  );
}
