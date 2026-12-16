import {
  ANTIGRAVITY_AUTH_METHODS,
  validAuthMethod,
  validGcpLocation,
  validGcpProject,
  validServerUrl,
} from "../providerInstanceData";

export type ProviderSpecificDraft = {
  serverUrl: string;
  authMethod: string;
  gcpProject: string;
  gcpLocation: string;
  launchArgs: string;
};

export function InstanceProviderFields({
  driverId,
  isNative,
  draft,
  onChange,
  disabled,
}: {
  driverId: string;
  isNative: boolean;
  draft: ProviderSpecificDraft;
  onChange(patch: Partial<ProviderSpecificDraft>): void;
  disabled?: boolean;
}) {
  const showOpenCode = driverId === "opencode";
  const showAntigravity = driverId === "antigravity";
  const serverUrlOk = validServerUrl(draft.serverUrl);
  const authMethodOk = validAuthMethod(draft.authMethod);
  const gcpProjectOk = validGcpProject(draft.gcpProject);
  const gcpLocationOk = validGcpLocation(draft.gcpLocation);

  const authOptions = draft.authMethod && !ANTIGRAVITY_AUTH_METHODS.some((opt) => opt.value === draft.authMethod)
    ? [...ANTIGRAVITY_AUTH_METHODS, { value: draft.authMethod, label: draft.authMethod }]
    : ANTIGRAVITY_AUTH_METHODS;

  return (
    <>
      {!isNative ? (
        <div className="fld">
          <label htmlFor="instance-launch-args">Launch arguments</label>
          <input
            id="instance-launch-args"
            className="mono"
            value={draft.launchArgs}
            spellCheck={false}
            disabled={disabled}
            onChange={(event) => onChange({ launchArgs: event.target.value })}
          />
          <small className="hint">Extra launch flags appended after command arguments.</small>
        </div>
      ) : null}

      {showOpenCode ? (
        <div className={serverUrlOk ? "fld" : "fld error"}>
          <label htmlFor="instance-server-url">Server URL</label>
          <input
            id="instance-server-url"
            className="mono"
            placeholder="https://opencode.internal:4096"
            value={draft.serverUrl}
            spellCheck={false}
            disabled={disabled}
            aria-invalid={!serverUrlOk ? true : undefined}
            onChange={(event) => onChange({ serverUrl: event.target.value })}
          />
          {serverUrlOk ? (
            <small className="hint">Optional external OpenCode server (<code>http://</code> or <code>https://</code>, no embedded credentials).</small>
          ) : (
            <small className="err" role="alert">Use an http:// or https:// URL without embedded credentials.</small>
          )}
        </div>
      ) : null}

      {showAntigravity ? (
        <section className="inst-section" aria-label="Antigravity connection">
          <div className="inst-section-head">
            <div>
              <span className="inst-section-title">Authentication &amp; GCP</span>
              <small className="inst-section-hint">Optional overrides for Enterprise or Vertex AI setups.</small>
            </div>
          </div>
          <div className={authMethodOk ? "fld" : "fld error"}>
            <label htmlFor="instance-auth-method">Auth method</label>
            <select
              id="instance-auth-method"
              className="inst-select"
              value={draft.authMethod}
              disabled={disabled}
              onChange={(event) => onChange({ authMethod: event.target.value })}
            >
              {authOptions.map((option) => (
                <option key={option.value} value={option.value}>{option.label}</option>
              ))}
            </select>
            {!authMethodOk ? <small className="err" role="alert">Use lowercase letters, digits, hyphens, or underscores.</small> : null}
          </div>
          <div className="inst-two-col">
            <div className={gcpProjectOk ? "fld" : "fld error"}>
              <label htmlFor="instance-gcp-project">GCP project</label>
              <input
                id="instance-gcp-project"
                className="mono"
                placeholder="my-gcp-project"
                value={draft.gcpProject}
                spellCheck={false}
                disabled={disabled}
                aria-invalid={!gcpProjectOk ? true : undefined}
                onChange={(event) => onChange({ gcpProject: event.target.value })}
              />
              {!gcpProjectOk ? <small className="err" role="alert">Invalid GCP project ID.</small> : null}
            </div>
            <div className={gcpLocationOk ? "fld" : "fld error"}>
              <label htmlFor="instance-gcp-location">GCP location</label>
              <input
                id="instance-gcp-location"
                className="mono"
                placeholder="us-central1"
                value={draft.gcpLocation}
                spellCheck={false}
                disabled={disabled}
                aria-invalid={!gcpLocationOk ? true : undefined}
                onChange={(event) => onChange({ gcpLocation: event.target.value })}
              />
              {!gcpLocationOk ? <small className="err" role="alert">Invalid GCP location.</small> : null}
            </div>
          </div>
        </section>
      ) : null}
    </>
  );
}
